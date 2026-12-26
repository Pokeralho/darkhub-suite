//! Open TCP connections and listening ports, with their program, and the DNS servers of each network adapter, straight from Windows.
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket};
use std::time::{Duration, Instant};
use windows::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GAA_FLAG_SKIP_UNICAST, GetAdaptersAddresses, GetExtendedTcpTable, IP_ADAPTER_ADDRESSES_LH, IP_ADAPTER_IPV6_ENABLED, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
    TCP_TABLE_OWNER_PID_ALL,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, SOCKADDR_IN, SOCKADDR_IN6};

pub struct Conn {
    pub pid: u32,
    pub local: (IpAddr, u16),
    pub remote: (IpAddr, u16),
    pub state: &'static str,
}

const STATE: [&str; 13] = ["", "CLOSED", "LISTENING", "SYN_SENT", "SYN_RCVD", "ESTABLISHED", "FIN_WAIT1", "FIN_WAIT2", "CLOSE_WAIT", "CLOSING", "LAST_ACK", "TIME_WAIT", "DELETE_TCB"];

fn table<R: Copy>(family: u32) -> Result<Vec<R>, String> {
    let mut size = 0u32;
    let mut b: Vec<u64> = vec![];
    for _ in 0..8 {
        let r = unsafe { GetExtendedTcpTable((!b.is_empty()).then_some(b.as_mut_ptr().cast()), &mut size, false, family, TCP_TABLE_OWNER_PID_ALL, 0) };
        if r == 0 && !b.is_empty() {
            let p = b.as_ptr().cast::<u8>();
            // a count, then the rows (all fields are u32 or bytes: rows start right after it)
            let n = unsafe { *p.cast::<u32>() } as usize;
            let n = n.min((b.len() * 8 - 4) / size_of::<R>());
            return Ok((0..n).map(|i| unsafe { std::ptr::read_unaligned(p.add(4 + i * size_of::<R>()).cast::<R>()) }).collect());
        }
        if r != 122 && r != 0 {
            return Err(format!("TCP {r}"));
        }
        b = vec![0; size as usize / 8 + 64]; // connections appear between the two calls
        size = (b.len() * 8) as u32;
    }
    Err("TCP".into())
}

pub fn connections() -> Result<Vec<Conn>, String> {
    let port = |p: u32| u16::from_be(p as u16);
    let v4 = |a: u32| IpAddr::V4(Ipv4Addr::from(a.to_ne_bytes()));
    let v6 = |a: [u8; 16]| Ipv6Addr::from(a).to_canonical();
    let state = |s: u32| STATE.get(s as usize).copied().unwrap_or("");
    let mut l: Vec<Conn> = table::<MIB_TCPROW_OWNER_PID>(2)?.iter().map(|r| Conn { pid: r.dwOwningPid, local: (v4(r.dwLocalAddr), port(r.dwLocalPort)), remote: (v4(r.dwRemoteAddr), port(r.dwRemotePort)), state: state(r.dwState) }).collect();
    // a PC without IPv6 has no such table
    l.extend(table::<MIB_TCP6ROW_OWNER_PID>(23).unwrap_or_default().iter().map(|r| Conn { pid: r.dwOwningPid, local: (v6(r.ucLocalAddr), port(r.dwLocalPort)), remote: (v6(r.ucRemoteAddr), port(r.dwRemotePort)), state: state(r.dwState) }));
    Ok(l)
}

/// Ports that remote control tools of malware use by default. Listening on 8888 or 9999 is common for real programs.
pub fn odd_port(c: &Conn) -> bool {
    const P: [u16; 6] = [4444, 5555, 6666, 6667, 1337, 31337];
    (c.state == "LISTENING" && P.contains(&c.local.1)) || (c.state != "LISTENING" && P.contains(&c.remote.1))
}

/// The name of each running program, by its number.
pub fn programs() -> HashMap<u32, String> {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
    let mut s = System::new();
    s.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    s.processes().iter().map(|(p, x)| (p.as_u32(), x.name().to_string_lossy().into_owned())).collect()
}

/// A network adapter and the DNS servers Windows asks through it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Adapter {
    pub index: u32,
    /// `{GUID}`, as in the registry.
    pub guid: String,
    pub name: String,
    pub v4: Vec<String>,
    pub v6: Vec<String>,
    /// IPv6 is turned on in it.
    pub uses_v6: bool,
}

pub fn adapters() -> Result<Vec<Adapter>, String> {
    let flags = GAA_FLAG_SKIP_UNICAST | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
    let mut b = vec![0u64; 4096];
    let mut left = 4;
    loop {
        let mut size = (b.len() * 8) as u32;
        // SAFETY: `size` is the length of `b`, which is aligned for the structure
        match unsafe { GetAdaptersAddresses(0, flags, None, Some(b.as_mut_ptr().cast()), &mut size) } {
            0 => break,
            232 => return Ok(vec![]), // no adapter at all
            111 if left > 0 => b = vec![0; size as usize / 8 + 1024],
            e => return Err(windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(e)).message()),
        }
        left -= 1;
    }
    let mut l = vec![];
    let mut at = b.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    // SAFETY: Windows filled `b`, and every pointer of the list goes into it
    unsafe {
        while let Some(x) = at.as_ref() {
            let mut a = Adapter { index: x.Anonymous1.Anonymous.IfIndex, guid: x.AdapterName.to_string().unwrap_or_default(), name: x.FriendlyName.to_string().unwrap_or_default(), uses_v6: x.Anonymous2.Flags & IP_ADAPTER_IPV6_ENABLED != 0, ..Default::default() };
            let mut d = x.FirstDnsServerAddress;
            while let Some(s) = d.as_ref() {
                let p = s.Address.lpSockaddr;
                match p.as_ref().map(|p| p.sa_family) {
                    Some(AF_INET) => a.v4.push(Ipv4Addr::from((*p.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr.to_ne_bytes()).to_string()),
                    Some(AF_INET6) => {
                        let ip = Ipv6Addr::from((*p.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte);
                        // fec0:: is what Windows shows when there is no server
                        if ip.segments()[0] != 0xfec0 {
                            a.v6.push(ip.to_string());
                        }
                    }
                    _ => {}
                }
                d = s.Next;
            }
            l.push(a);
            at = x.Next;
        }
    }
    Ok(l)
}

/// Whether this DNS server finds a name from this network. Some networks only let their own one answer.
pub fn dns_answers(server: IpAddr, limit: Duration) -> bool {
    ask_dns((server, 53).into(), limit).is_some()
}
fn ask_dns(server: std::net::SocketAddr, limit: Duration) -> Option<()> {
    let mut id = [0u8; 2];
    getrandom::fill(&mut id).ok()?;
    // one question: the IPv4 address of example.com
    let q = [&id[..], &[1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 7], b"example", &[3], b"com", &[0, 0, 1, 0, 1]].concat();
    let s = UdpSocket::bind(if server.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).ok()?;
    s.connect(server).ok()?;
    let start = Instant::now();
    for _ in 0..3 {
        s.send(&q).ok()?; // a question can get lost
        let end = Instant::now() + limit / 3;
        while let Some(left) = end.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) {
            s.set_read_timeout(Some(left)).ok()?;
            let mut b = [0u8; 1500];
            // an answer to this question, without an error and with something in it
            if s.recv(&mut b).is_ok_and(|n| n >= 12 && b[..2] == id && b[2] & 0x80 != 0 && b[3] & 0x0f == 0 && b[7] > 0) {
                return Some(());
            }
        }
        if start.elapsed() >= limit {
            break;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_server_that_answers_counts() {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = s.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let mut b = [0u8; 600];
            // the first question gets an error, the second one an answer
            for refused in [true, false] {
                let (n, from) = s.recv_from(&mut b).unwrap();
                let mut a = b[..n].to_vec();
                a[2] |= 0x80;
                if refused { a[3] = 5 } else { a[7] = 1 }
                s.send_to(&a, from).unwrap();
            }
        });
        assert!(ask_dns(at, Duration::from_secs(3)).is_some());
        t.join().unwrap();
        let silent = UdpSocket::bind("127.0.0.1:0").unwrap();
        assert!(ask_dns(silent.local_addr().unwrap(), Duration::from_millis(200)).is_none());
    }
    #[test]
    fn programs_have_names() {
        assert!(programs().get(&std::process::id()).is_some_and(|n| n.to_lowercase().ends_with(".exe")));
    }
    #[test]
    fn finds_our_own_connection() {
        let s = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = s.local_addr().unwrap();
        let c = std::net::TcpStream::connect(addr).unwrap();
        let l = connections().unwrap();
        let me = std::process::id();
        assert!(l.iter().any(|x| x.pid == me && x.state == "LISTENING" && x.local == (addr.ip(), addr.port())));
        assert!(l.iter().any(|x| x.pid == me && x.state == "ESTABLISHED" && x.remote == (addr.ip(), addr.port()) && x.local.1 == c.local_addr().unwrap().port()));
    }
}
