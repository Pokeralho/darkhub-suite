//! Open TCP connections and listening ports, with their program, straight from Windows.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use windows::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL};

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

#[cfg(test)]
mod tests {
    use super::*;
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
