//! Measures DNS servers with real answers and changes the one in use.
use crate::catalog::{Want, catalog};
use crate::engine::{Engine, Outcome, Setting, Val};
use crate::win;
use std::net::{Ipv4Addr, UdpSocket};
use std::sync::{Mutex, atomic::{AtomicUsize, Ordering}};
use std::time::{Duration, Instant};

pub const OWNER: &str = "dns";
/// The Network screen changes DNS through the same journal and explains failures with the same words.
pub use crate::work::why;

/// A question for the IPv4 address of a name.
fn question(id: u16, host: &str) -> Vec<u8> {
    let mut q = vec![(id >> 8) as u8, id as u8, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for l in host.split('.') {
        q.push(l.len() as u8);
        q.extend(l.as_bytes());
    }
    q.extend([0, 0, 1, 0, 1]);
    q
}

/// Only an answer to our question, without error and with at least one record, counts.
fn answers(m: &[u8], id: u16) -> bool {
    m.len() >= 12 && u16::from_be_bytes([m[0], m[1]]) == id && m[2] & 0x80 != 0 && m[3] & 0x0f == 0 && u16::from_be_bytes([m[6], m[7]]) > 0
}

fn ask(server: Ipv4Addr, limit: Duration) -> Option<f64> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect((server, 53)).ok()?;
    let id = getrandom::u32().ok()? as u16;
    let t = Instant::now();
    s.send(&question(id, "www.google.com")).ok()?;
    let mut b = [0; 1500];
    loop {
        s.set_read_timeout(Some(limit.checked_sub(t.elapsed()).filter(|d| !d.is_zero())?)).ok()?;
        let n = s.recv(&mut b).ok()?;
        if answers(&b[..n], id) {
            return Some(t.elapsed().as_secs_f64() * 1000.0);
        }
    }
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    let m = v.len() / 2;
    if v.is_empty() { None } else if v.len() % 2 == 1 { Some(v[m]) } else { Some((v[m - 1] + v[m]) / 2.0) }
}

/// Milliseconds of each server of the catalogue, by position; `None` when it answered less than half of the time.
pub fn benchmark() -> Vec<Option<f64>> {
    let list = &catalog().dns;
    let out = Mutex::new(vec![None; list.len()]);
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| while let Some(d) = list.get(next.fetch_add(1, Ordering::Relaxed)) {
                let i = list.iter().position(|x| std::ptr::eq(x, d)).unwrap_or(0);
                let Ok(ip) = d.1.parse() else { continue };
                let limit = Duration::from_millis(1500);
                ask(ip, limit); // the first one also fills the server's own cache
                let got: Vec<f64> = (0..3).filter_map(|_| ask(ip, limit)).collect();
                if got.len() >= 2 {
                    out.lock().unwrap_or_else(std::sync::PoisonError::into_inner)[i] = median(got);
                }
            });
        }
    });
    out.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// An address that can be a DNS server: not this PC, not a group.
pub fn usable(ip: &str) -> bool {
    ip.trim().parse::<Ipv4Addr>().is_ok_and(|i| !i.is_unspecified() && !i.is_loopback() && i.octets()[0] != 0 && i.octets()[0] < 224)
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub adapter: String,
    pub servers: Vec<String>,
    /// Asked too on connections with IPv6.
    pub six: Vec<String>,
    /// The IPv6 ones are not the ones of the network.
    pub six_fixed: bool,
    pub fixed: bool,
}

pub fn state() -> Option<State> {
    let (guid, adapter) = win::primary_nic()?;
    let fixed = win::text(&format!(r"{}\{guid}", crate::catalog::INTERFACES), "NameServer").is_some_and(|s| !s.is_empty());
    let six_fixed = matches!(win::read_piece(&format!("dns:{guid}")), Ok(Some(Val::Text(v))) if v.contains(';'));
    Some(State { adapter, servers: win::dns_servers(&guid), fixed, six: win::dns_servers6(&guid), six_fixed })
}

/// The same company's IPv6 servers, as each one publishes them.
const SIX: [(&str, &str); 5] = [
    ("1.1.1.1", "2606:4700:4700::1111,2606:4700:4700::1001"),
    ("8.8.8.8", "2001:4860:4860::8888,2001:4860:4860::8844"),
    ("9.9.9.9", "2620:fe::fe,2620:fe::9"),
    ("208.67.222.222", "2620:119:35::35,2620:119:53::53"),
    ("94.140.14.14", "2a10:50c0::ad1:ff,2a10:50c0::ad2:ff"),
];

/// `six`: the connection has IPv6 servers, which would go on answering if they stayed.
pub fn want(guid: &str, servers: &[&str], six: bool) -> Want {
    let mut to = servers.join(",");
    if let Some((_, s)) = SIX.iter().find(|s| six && s.0 == servers[0]) {
        to += &format!(";{s}");
    }
    Want { on: Setting::Piece(format!("dns:{guid}")), to: Val::Text(to), usual: None }
}

/// Does one of the two answer from here? A server that closed, or a provider that lets only its own through, would leave the PC
/// without internet.
pub fn alive(servers: [&str; 2]) -> bool {
    (0..2).any(|_| servers.iter().filter_map(|s| s.trim().parse().ok()).any(|s| ask(s, Duration::from_millis(1500)).is_some()))
}

pub fn apply(e: &Engine, primary: &str, secondary: &str) -> Result<Outcome, String> {
    if !usable(primary) || !usable(secondary) {
        return Err("invalid server".into());
    }
    if !alive([primary, secondary]) {
        return Err("the server does not answer".into());
    }
    let (guid, _) = win::primary_nic().ok_or("no network adapter in use")?;
    e.apply_as(OWNER, vec![want(&guid, &[primary.trim(), secondary.trim()], !win::dns_servers6(&guid).is_empty())])
}

#[cfg(test)]
mod tests {
    use super::*;
    /// 192.0.2.x belongs to nobody (RFC 5737): nothing answers there, and nothing changes.
    #[test]
    fn a_silent_server_is_never_used() {
        let (dir, f) = (crate::engine::tests::Dir::new("silent"), crate::engine::tests::Fake::new(26100));
        let e = dir.engine(&f);
        assert_eq!(apply(&e, "192.0.2.1", "192.0.2.2").unwrap_err(), "the server does not answer");
        assert!(e.applied().is_empty());
        let t = dh_core::i18n::I18n::new(dh_core::i18n::Lang::En);
        assert!(why(&t, "the server does not answer").contains("nothing changed"));
        assert!(!catalog().dns.iter().any(|d| d.0 == "UncensoredDNS"), "closed to common DNS since 2022");
    }
    #[test]
    fn questions_and_answers() {
        let q = question(0x1234, "a.bc");
        assert_eq!(q[..2], [0x12, 0x34]);
        assert_eq!(q[12..], [1, b'a', 2, b'b', b'c', 0, 0, 1, 0, 1]);
        let mut m = q.clone();
        assert!(!answers(&m, 0x1234), "a question is not an answer");
        m[2] = 0x81;
        m[7] = 1;
        assert!(answers(&m, 0x1234) && !answers(&m, 0x1235));
        m[3] = 3;
        assert!(!answers(&m, 0x1234), "name does not exist");
        assert_eq!((median(vec![3.0, 1.0, 2.0]), median(vec![1.0, 2.0]), median(vec![])), (Some(2.0), Some(1.5), None));
        assert!(catalog().dns.iter().all(|d| usable(&d.1) && usable(&d.2)));
        assert!(SIX.iter().all(|s| catalog().dns.iter().any(|d| d.1 == s.0) && s.1.split(',').all(|i| i.parse::<std::net::Ipv6Addr>().unwrap().to_string() == i)));
        assert_eq!(want("x", &["9.9.9.9", "149.112.112.112"], true).to, Val::Text("9.9.9.9,149.112.112.112;2620:fe::fe,2620:fe::9".into()));
        assert_eq!(want("x", &["9.9.9.9", "149.112.112.112"], false).to, want("x", &["9.9.9.9", "149.112.112.112"], false).to);
        for bad in ["127.0.0.1", "0.1.1.1", "224.0.0.1", "255.255.255.255", "x", "1.1.1", "1.1.1.1;calc"] {
            assert!(!usable(bad), "{bad}");
        }
    }
    /// Asks the real servers (read only).
    #[test]
    fn measures_for_real() {
        let r = benchmark();
        println!("{:?}", catalog().dns.iter().map(|d| &d.0).zip(&r).collect::<Vec<_>>());
        println!("{:?}", state());
        assert!(r.iter().flatten().all(|ms| (0.0..1500.0).contains(ms)));
    }
}
