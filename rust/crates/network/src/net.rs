//! Measurements of the network and the few changes the Network screen can make, each with its undo.
use crate::{Say, lock, say};
use dh_core::{proc, settings, web};
use dh_optimizer::catalog::Want;
use dh_optimizer::dns;
use dh_optimizer::engine::{Engine, Outcome, Setting, Val, engine};
use dh_optimizer::win;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6};

// ---------------------------------------------------------------- hosts

/// Host name, IPv4 or IPv6. Never something a program could read as an option.
pub fn clean_host(s: &str) -> Result<String, Say> {
    let h = s.trim();
    let ok = !h.is_empty() && h.len() <= 253 && h.chars().all(|c| c.is_ascii_alphanumeric() || "_.:-".contains(c)) && !h.starts_with(['-', '.']);
    ok.then(|| h.to_string()).ok_or_else(|| say!("Host inválido: use só letras, números, pontos, dois-pontos, hífen e sublinhado.", "Invalid host: use only letters, digits, dots, colons, hyphens and underscores."))
}

/// The address to test: IPv4 when there is one, as the other tools do.
pub fn resolve(host: &str) -> Result<IpAddr, Say> {
    let h = clean_host(host)?;
    let all: Vec<IpAddr> = (h.as_str(), 0).to_socket_addrs().map_err(|e| say!("Não foi possível encontrar o endereço de {}: {}", "Could not find the address of {}: {}", h, e))?.map(|a| a.ip()).collect();
    all.iter().find(|a| a.is_ipv4()).or(all.first()).copied().ok_or_else(|| say!("{} não tem endereço.", "{} has no address.", h))
}

// ---------------------------------------------------------------- ICMP

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Echo {
    Reply(f64),
    /// A router on the way answered: the time and its address.
    Hop(f64, IpAddr),
    TooBig,
    Lost,
}

struct Icmp(HANDLE);
impl Drop for Icmp {
    fn drop(&mut self) {
        unsafe {
            let _ = IcmpCloseHandle(self.0);
        }
    }
}

/// One echo request, without administrator. `ttl` and `size` as in ping -i and -l; never fragmented.
pub fn echo(ip: IpAddr, ttl: u8, size: u16, wait: Duration) -> Result<Echo, Say> {
    const OK: u32 = 0;
    const TOO_BIG: u32 = 11009;
    const TTL_EXPIRED: u32 = 11013;
    let data = vec![0x61u8; size as usize];
    let opt = IP_OPTION_INFORMATION { Ttl: ttl, Flags: 2, ..Default::default() };
    // u64 keeps the buffer aligned for the reply structures
    let mut buf = vec![0u64; (size as usize + 256) / 8 + 1];
    let (p, len, ms) = (buf.as_mut_ptr(), (buf.len() * 8) as u32, wait.as_millis() as u32);
    unsafe {
        let h = Icmp(if ip.is_ipv4() { IcmpCreateFile() } else { Icmp6CreateFile() }.map_err(|e| Say::from(e.message()))?);
        let start = Instant::now();
        let (n, status, from, rtt) = match ip {
            IpAddr::V4(a) => {
                let n = IcmpSendEcho(h.0, u32::from_ne_bytes(a.octets()), data.as_ptr().cast(), size, Some(&raw const opt), p.cast(), len, ms);
                let r = &*p.cast::<ICMP_ECHO_REPLY>();
                (n, r.Status, IpAddr::V4(Ipv4Addr::from(r.Address.to_ne_bytes())), r.RoundTripTime)
            }
            IpAddr::V6(a) => {
                let src = SOCKADDR_IN6 { sin6_family: AF_INET6, ..Default::default() };
                let mut dst = src;
                dst.sin6_addr.u.Byte = a.octets();
                let n = Icmp6SendEcho2(h.0, None, None, None, &src, &dst, data.as_ptr().cast(), size, Some(&raw const opt), p.cast(), len, ms);
                let r = std::ptr::read_unaligned(p.cast::<ICMPV6_ECHO_REPLY_LH>());
                let words = r.Address.sin6_addr;
                (n, r.Status, IpAddr::V6(words.map(u16::from_be).into()), r.RoundTripTime)
            }
        };
        // Windows counts whole milliseconds; below that the clock around the call says more
        let took = start.elapsed().as_secs_f64() * 1000.0;
        let ms = if rtt < 1 { took.min(1.0) } else { f64::from(rtt) };
        let status = if n > 0 { status } else { windows::Win32::Foundation::GetLastError().0 };
        Ok(match status {
            OK if n > 0 => Echo::Reply(ms),
            TOO_BIG => Echo::TooBig,
            TTL_EXPIRED if n > 0 => Echo::Hop(ms, from),
            _ => Echo::Lost,
        })
    }
}

/// Milliseconds of one sample; None when there was no answer.
pub fn probe(ip: IpAddr, tcp: bool) -> Result<Option<f64>, Say> {
    if tcp {
        let t = Instant::now();
        // Windows sends a lost packet again after 1 s: waiting longer would show a loss as a slow answer
        return Ok(TcpStream::connect_timeout(&SocketAddr::new(ip, 443), Duration::from_millis(900)).ok().map(|_| t.elapsed().as_secs_f64() * 1000.0));
    }
    Ok(match echo(ip, 128, 32, Duration::from_secs(1))? {
        Echo::Reply(ms) => Some(ms),
        _ => None,
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub sent: usize,
    pub got: usize,
    pub min: Option<f64>,
    pub avg: Option<f64>,
    pub median: Option<f64>,
    pub p95: Option<f64>,
    pub max: Option<f64>,
    /// Mean difference between one answer and the next.
    pub jitter: Option<f64>,
    pub loss: f64,
}

pub fn stats(samples: &[Option<f64>]) -> Stats {
    let ok: Vec<f64> = samples.iter().flatten().copied().collect();
    let mut s = ok.clone();
    s.sort_by(f64::total_cmp);
    let at = |p: f64| (!s.is_empty()).then(|| s[((p * s.len() as f64).ceil() as usize).clamp(1, s.len()) - 1]);
    let n = ok.len() as f64;
    Stats {
        sent: samples.len(),
        got: ok.len(),
        min: s.first().copied(),
        max: s.last().copied(),
        avg: (!ok.is_empty()).then(|| ok.iter().sum::<f64>() / n),
        median: at(0.5),
        p95: at(0.95),
        jitter: (ok.len() > 1).then(|| ok.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (n - 1.0)),
        loss: if samples.is_empty() { 0.0 } else { (samples.len() - ok.len()) as f64 / samples.len() as f64 * 100.0 },
    }
}

/// From 0 (great) to 3 (bad).
pub fn rank(v: f64, steps: [f64; 3]) -> usize {
    steps.iter().filter(|s| v > **s).count()
}
pub const PING: [f64; 3] = [30.0, 60.0, 100.0];
/// Above 5 ms a game stutters.
pub const JITTER: [f64; 3] = [2.0, 5.0, 15.0];
pub const LOSS: [f64; 3] = [0.0, 1.0, 2.0];

/// What the last answers say about the connection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Health {
    Reading,
    /// No adapter carries the internet.
    Off,
    /// Nothing answers; whether the router still does.
    Silent { router: bool },
    /// Only this server does not answer.
    Server,
    /// Packets get lost; whether already on the way to the router.
    Losing { home: bool },
    /// The time changes from one answer to the next.
    Shaky { home: bool },
    /// Steady; the rank of its ping.
    Fine(usize),
}
/// `there`: Windows has an adapter for the internet. `rest`: other servers answer. Oldest answer first.
pub fn health(there: bool, router: &[Option<f64>], net: &[Option<f64>], rest: bool) -> Health {
    let silent = |l: &[Option<f64>]| l.len() >= 3 && l[l.len() - 3..].iter().all(Option::is_none);
    if !there {
        return Health::Off;
    }
    if silent(net) {
        return if rest { Health::Server } else { Health::Silent { router: !router.is_empty() && !silent(router) } };
    }
    let (n, r) = (stats(net), stats(router));
    let Some(ping) = n.median else { return Health::Reading };
    // a router that never answers a ping is common, and not a fault
    // one lost answer in the first seconds is chance; two are not
    if (n.sent >= 20 || n.sent - n.got > 1) && n.loss > LOSS[2] {
        return Health::Losing { home: r.got > 0 && r.loss > LOSS[2] };
    }
    if n.got >= 10 && n.jitter.is_some_and(|j| j > JITTER[1]) {
        return Health::Shaky { home: r.jitter.is_some_and(|j| j > JITTER[1]) };
    }
    Health::Fine(rank(ping, PING))
}

/// Time to a server now: the median of three.
pub fn quick(host: &str, tcp: bool) -> Option<f64> {
    let ip = resolve(host).ok()?;
    stats(&[(); 3].map(|_| probe(ip, tcp).ok().flatten())).median
}

#[derive(Clone, Debug)]
pub struct Hop {
    pub n: u8,
    pub ip: Option<IpAddr>,
    pub ms: [Option<f64>; 3],
    pub last: bool,
}

/// Path to `ip`, one router at a time. Each hop is handed over as soon as it is known.
pub fn trace(ip: IpAddr, max: u8, cancel: &AtomicBool, mut each: impl FnMut(Hop)) -> Result<(), Say> {
    for n in 1..=max {
        // the three probes at once: a silent router costs one wait, not three
        let r: Vec<_> = std::thread::scope(|s| (0..3).map(|_| s.spawn(move || echo(ip, n, 32, Duration::from_millis(1000)))).collect::<Vec<_>>().into_iter().map(|h| h.join()).collect());
        let mut hop = Hop { n, ip: None, ms: [None; 3], last: false };
        for (i, e) in r.into_iter().enumerate() {
            match e.map_err(|_| Say::from("ICMP".to_string()))?? {
                Echo::Reply(ms) => (hop.ms[i], hop.ip, hop.last) = (Some(ms), Some(ip), true),
                Echo::Hop(ms, a) => (hop.ms[i], hop.ip) = (Some(ms), Some(a)),
                _ => {}
            }
        }
        if cancel.load(Relaxed) {
            return Ok(());
        }
        let last = hop.last;
        each(hop);
        if last {
            break;
        }
    }
    Ok(())
}

/// The hop where most of the time is added, and how much. A router that answers late by itself does not count: only what every
/// hop after it also takes.
pub fn slowest(hops: &[Hop]) -> Option<(usize, f64)> {
    let mut least = f64::INFINITY;
    let mut from: Vec<Option<f64>> = hops.iter().rev().map(|h| {
        let ms = h.ms.iter().flatten().copied().reduce(f64::min)?;
        least = least.min(ms);
        Some(least)
    }).collect();
    from.reverse();
    let mut before = 0.0;
    let added = from.into_iter().enumerate().filter_map(|(i, v)| v.map(|v| (i, v - std::mem::replace(&mut before, v))));
    added.max_by(|a, b| a.1.total_cmp(&b.1)).filter(|a| a.1 >= 5.0)
}

/// Largest payload that passes: `fits` answers for one size. None when not even the smallest does.
pub fn largest(lo: u16, hi: u16, mut fits: impl FnMut(u16) -> bool) -> Option<u16> {
    if fits(hi) {
        return Some(hi);
    }
    if !fits(lo) {
        return None;
    }
    let (mut good, mut bad) = (lo, hi);
    while bad - good > 1 {
        let mid = (good + bad) / 2;
        if fits(mid) { good = mid } else { bad = mid }
    }
    Some(good)
}

/// MTU of the path (IPv4) and how many packets it took.
pub fn mtu(host: &str) -> Result<(u16, u32), Say> {
    let ip = resolve(host)?;
    if !ip.is_ipv4() {
        return Err(say!("O teste de MTU precisa de um endereço IPv4.", "The MTU test needs an IPv4 address."));
    }
    let w = Duration::from_secs(1);
    // a lost packet must not look like one that is too big: only silence three times counts
    let mut count = 0;
    let mut fits = |size| {
        for _ in 0..3 {
            count += 1;
            match echo(ip, 128, size, w) {
                Ok(Echo::Reply(_)) => return true,
                Ok(Echo::TooBig) => return false,
                _ => {}
            }
        }
        false
    };
    if !fits(32) {
        return Err(say!("{} não respondeu ao ping. Escolha outro host.", "{} did not answer the ping. Choose another host.", host));
    }
    match largest(548, 1472, &mut fits) {
        Some(p) => Ok((p + 28, count)),
        None => Err(say!("Nenhum tamanho entre 576 e 1500 passou sem fragmentar. O caminho pode filtrar ping.", "No size from 576 to 1500 passed without fragmenting. The path may filter ping.")),
    }
}

// ---------------------------------------------------------------- ports

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Port {
    Open,
    Closed,
    Silent,
}

/// `80, 443, 8000-8010`: up to 1024 ports, in order, without repeats.
pub fn parse_ports(s: &str) -> Result<Vec<u16>, Say> {
    let bad = |x: &str| say!("Porta inválida: {} (use 1 a 65535).", "Invalid port: {} (use 1 to 65535).", x);
    let mut v = std::collections::BTreeSet::new();
    for part in s.split([',', ';', ' ', '\n']).map(str::trim).filter(|p| !p.is_empty()) {
        let one = |x: &str| x.trim().parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(|| bad(part));
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (one(a)?, one(b)?),
            None => (one(part)?, one(part)?),
        };
        if a > b {
            return Err(bad(part));
        }
        v.extend(a..=b);
        if v.len() > 1024 {
            return Err(say!("São no máximo 1024 portas por vez.", "At most 1024 ports at a time."));
        }
    }
    if v.is_empty() { Err(say!("Informe ao menos uma porta.", "Enter at least one port.")) } else { Ok(v.into_iter().collect()) }
}

/// Each port is handed over as soon as it answers, from several threads.
pub fn scan(host: &str, ports: &[u16], cancel: &AtomicBool, each: impl Fn(u16, Port) + Sync) -> Result<(), Say> {
    let ip = resolve(host)?;
    let next = AtomicU64::new(0);
    std::thread::scope(|s| {
        for _ in 0..32.min(ports.len()) {
            s.spawn(|| {
                while let Some(&p) = ports.get(next.fetch_add(1, Relaxed) as usize).filter(|_| !cancel.load(Relaxed)) {
                    let r = match TcpStream::connect_timeout(&SocketAddr::new(ip, p), Duration::from_millis(2500)) {
                        Ok(_) => Port::Open,
                        // Windows only reports a refusal after trying three times, about 2 s
                        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => Port::Closed,
                        Err(_) => Port::Silent,
                    };
                    each(p, r);
                }
            });
        }
    });
    Ok(())
}
/// What usually answers there.
pub fn service(port: u16) -> &'static str {
    const KNOWN: &[(u16, &str)] = &[
        (20, "FTP"), (21, "FTP"), (22, "SSH"), (23, "Telnet"), (25, "SMTP"), (53, "DNS"), (67, "DHCP"), (80, "HTTP"), (110, "POP3"), (135, "RPC"), (139, "NetBIOS"), (143, "IMAP"),
        (443, "HTTPS"), (445, "SMB"), (465, "SMTPS"), (554, "RTSP"), (587, "SMTP"), (631, "IPP"), (853, "DNS TLS"), (993, "IMAPS"), (995, "POP3S"), (1433, "SQL Server"), (1883, "MQTT"),
        (3000, "Web"), (3306, "MySQL"), (3389, "RDP"), (5000, "Web"), (5432, "PostgreSQL"), (5900, "VNC"), (6379, "Redis"), (7777, "Terraria / ARK"), (8000, "Web"), (8080, "HTTP"),
        (8096, "Jellyfin"), (8123, "Home Assistant"), (8443, "HTTPS"), (9100, "Printer"), (25565, "Minecraft"), (27015, "Steam / Source"), (27017, "MongoDB"), (32400, "Plex"),
    ];
    KNOWN.iter().find(|k| k.0 == port).map_or("", |k| k.1)
}

// ---------------------------------------------------------------- load: speed and bufferbloat

const CF: &str = "https://speed.cloudflare.com";

/// Keeps `n` transfers going until `stop`, counting bytes. The service refuses single downloads over 25 MB, so they are chained.
fn load(up: bool, n: usize, stop: &Arc<AtomicBool>, bytes: &Arc<AtomicU64>) -> Arc<Mutex<Option<Say>>> {
    struct Zeros(u64, Arc<AtomicBool>, Arc<AtomicU64>);
    impl Read for Zeros {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            if self.1.load(Relaxed) {
                return Err(std::io::ErrorKind::ConnectionAborted.into());
            }
            let n = (b.len() as u64).min(self.0) as usize;
            b[..n].fill(0);
            self.0 -= n as u64;
            self.2.fetch_add(n as u64, Relaxed);
            Ok(n)
        }
    }
    let err = Arc::new(Mutex::new(None));
    for _ in 0..n {
        let (stop, bytes, err) = (stop.clone(), bytes.clone(), err.clone());
        std::thread::spawn(move || {
            let a = web::agent(Duration::from_secs(60));
            while !stop.load(Relaxed) {
                let r = if up {
                    let mut z = Zeros(25_000_000, stop.clone(), bytes.clone());
                    a.post(format!("{CF}/__up")).send(ureq::SendBody::from_reader(&mut z)).map(|_| ())
                } else {
                    a.get(format!("{CF}/__down?bytes=25000000")).call().and_then(|mut r| {
                        let mut body = r.body_mut().as_reader();
                        let mut b = vec![0; 1 << 16];
                        while !stop.load(Relaxed) {
                            match body.read(&mut b)? {
                                0 => break,
                                n => bytes.fetch_add(n as u64, Relaxed),
                            };
                        }
                        Ok(())
                    })
                };
                if let Err(e) = r {
                    if !stop.load(Relaxed) {
                        *lock(&err) = Some(crate::downloads::net(e));
                    }
                    return;
                }
            }
        });
    }
    err
}

#[derive(Clone, Debug, Default)]
pub struct Speed {
    /// 0 ping, 1 download, 2 upload, 3 done.
    pub phase: u8,
    pub ping: Option<f64>,
    pub down: Option<f64>,
    pub up: Option<f64>,
}

/// Megabits per second in one direction, without the first 2 s while the connection picks up speed.
fn rate(up: bool, cancel: &AtomicBool, mut live: impl FnMut(f64)) -> Result<f64, Say> {
    let (stop, bytes) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
    let err = load(up, 4, &stop, &bytes);
    let (mut t, mut base) = (Instant::now(), 0);
    let mut mbps = 0.0;
    for i in 0..50 {
        std::thread::sleep(Duration::from_millis(200));
        if cancel.load(Relaxed) {
            stop.store(true, Relaxed);
            return Err(say!("Cancelado.", "Cancelled."));
        }
        if i == 10 {
            (t, base) = (Instant::now(), bytes.load(Relaxed));
        } else {
            mbps = (bytes.load(Relaxed) - base) as f64 * 8e-6 / t.elapsed().as_secs_f64();
            live(mbps);
        }
        // one stream less and the number would be lower than the connection
        if let Some(e) = lock(&err).clone() {
            stop.store(true, Relaxed);
            return Err(Say::new(format!("speed.cloudflare.com interrompeu o teste; o resultado não seria válido. Tente de novo em alguns minutos. {}", e.pt), format!("speed.cloudflare.com broke off the test; the result would not be valid. Try again in a few minutes. {}", e.en)));
        }
    }
    stop.store(true, Relaxed);
    if mbps < 0.01 {
        return Err(say!("speed.cloudflare.com não transferiu dados.", "speed.cloudflare.com transferred no data."));
    }
    Ok(mbps)
}

/// `live` gets every step on the way.
pub fn speed(cancel: &AtomicBool, mut live: impl FnMut(&Speed)) -> Result<Speed, Say> {
    let ip = resolve("speed.cloudflare.com")?;
    let run = |tcp| -> Result<_, Say> { Ok(stats(&(0..5).map(|_| probe(ip, tcp)).collect::<Result<Vec<_>, _>>()?).median) };
    let ping = match run(false)? {
        None => run(true)?, // ping blocked: the time to open a connection is one round trip too
        p => p,
    };
    let mut s = Speed { phase: 1, ping, ..Default::default() };
    live(&s);
    s.down = Some(rate(false, cancel, |v| live(&Speed { down: Some(v), ..s.clone() }))?);
    s.phase = 2;
    live(&s);
    s.up = Some(rate(true, cancel, |v| live(&Speed { up: Some(v), ..s.clone() }))?);
    s.phase = 3;
    Ok(s)
}

/// A finished test: seconds since 1970, milliseconds, and megabits per second down and up.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Ran {
    pub at: i64,
    pub ping: Option<f64>,
    pub down: f64,
    pub up: f64,
}
const RAN: &str = "network-speed";
/// The tests of before, the newest first.
pub fn ran() -> Vec<Ran> {
    settings::load(RAN)
}
pub fn add_ran(l: &mut Vec<Ran>, s: &Speed, at: i64) {
    let (Some(down), Some(up)) = (s.down, s.up) else { return };
    l.insert(0, Ran { at, ping: s.ping, down, up });
    l.truncate(30);
}
pub fn save_ran(l: &Vec<Ran>) {
    settings::save_later(RAN, l);
}

/// Letter for the ping added under load. Lost packets hurt a game as much as late ones, so they cap it.
pub fn grade(added: f64, lost: f64) -> &'static str {
    let delay = [5.0, 30.0, 60.0, 200.0, 400.0].iter().filter(|a| added >= **a).count();
    // one packet of the 40 can be chance
    let loss = match lost {
        l if l <= 3.0 => 0,
        l if l <= 10.0 => 2,
        l if l <= 25.0 => 3,
        _ => 5,
    };
    ["A+", "A", "B", "C", "D", "F"][delay.max(loss)]
}

#[derive(Clone, Debug)]
pub struct Bloat {
    pub idle: Stats,
    /// During downloads, then during uploads: ping and Mbps.
    pub down: (Stats, f64),
    pub up: (Stats, f64),
    /// The worse of the two.
    pub added: f64,
    pub lost: f64,
}

/// Ping at rest, then with downloads and with uploads at full speed. `live` gets each ping and in which of the three it was.
pub fn bloat(host: &str, cancel: &AtomicBool, live: impl Fn(u8, Option<f64>)) -> Result<Bloat, Say> {
    let ip = resolve(host)?;
    let sample = |phase: u8, n: usize, gap: u64| -> Result<Vec<Option<f64>>, Say> {
        let mut v = vec![];
        for _ in 0..n {
            if cancel.load(Relaxed) {
                return Err(say!("Cancelado.", "Cancelled."));
            }
            v.push(probe(ip, false)?);
            live(phase, v[v.len() - 1]);
            std::thread::sleep(Duration::from_millis(gap));
        }
        Ok(v)
    };
    let idle = stats(&sample(0, 15, 200)?);
    let Some(rest) = idle.median else { return Err(say!("{} não respondeu ao ping. Escolha outro host.", "{} did not answer the ping. Choose another host.", host)) };
    let under = |up: bool| -> Result<(Stats, f64), Say> {
        let (stop, bytes) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
        let err = load(up, 4, &stop, &bytes);
        std::thread::sleep(Duration::from_millis(1500));
        let (t, base) = (Instant::now(), bytes.load(Relaxed));
        let r = sample(1 + u8::from(up), 40, 200);
        let mbps = (bytes.load(Relaxed) - base) as f64 * 8e-6 / t.elapsed().as_secs_f64();
        stop.store(true, Relaxed);
        let r = stats(&r?);
        let e = lock(&err).clone();
        if e.is_some() || mbps < 0.1 {
            let e = e.unwrap_or_else(|| String::new().into());
            return Err(Say::new(format!("Não foi possível gerar carga: speed.cloudflare.com interrompeu a transferência. O resultado não seria válido. {}", e.pt), format!("Could not create load: speed.cloudflare.com broke off the transfer. The result would not be valid. {}", e.en)));
        }
        if r.median.is_none() {
            return Err(say!("Sob carga, {} parou de responder ao ping.", "Under load, {} stopped answering the ping.", host));
        }
        Ok((r, mbps))
    };
    let (down, up) = (under(false)?, under(true)?);
    let worst = |f: fn(&Stats) -> f64| f(&down.0).max(f(&up.0));
    Ok(Bloat { added: (worst(|s| s.median.unwrap_or(0.0)) - rest).max(0.0), lost: (worst(|s| s.loss) - idle.loss).max(0.0), idle, down, up })
}

/// Does Windows treat this connection as metered? Unknown counts as no.
pub fn metered() -> bool {
    const ASK: &str = "$null=[Windows.Networking.Connectivity.NetworkInformation,Windows.Networking.Connectivity,ContentType=WindowsRuntime];$p=[Windows.Networking.Connectivity.NetworkInformation]::GetInternetConnectionProfile();if($p){[string]$p.GetConnectionCost().NetworkCostType}";
    proc::ps(ASK, Duration::from_secs(20)).is_ok_and(|s| ["Fixed", "Variable"].contains(&s.trim()))
}

// ---------------------------------------------------------------- DNS

pub struct Dns {
    pub name: &'static str,
    pub ip: [&'static str; 2],
}
const fn dns(name: &'static str, a: &'static str, b: &'static str) -> Dns {
    Dns { name, ip: [a, b] }
}
/// Public resolvers whose operator is known. The anonymous addresses of the Electron list are left out: an unknown resolver can answer lies.
pub const DNS: &[Dns] = &[
    dns("Cloudflare", "1.1.1.1", "1.0.0.1"),
    dns("Google DNS", "8.8.8.8", "8.8.4.4"),
    dns("OpenDNS", "208.67.222.222", "208.67.220.220"),
    dns("Quad9", "9.9.9.9", "149.112.112.112"),
    dns("AdGuard DNS", "94.140.14.14", "94.140.15.15"),
    dns("Level3", "209.244.0.3", "209.244.0.4"),
    dns("UltraDNS Public", "64.6.64.6", "64.6.65.6"), // of Verisign until 2020, now DigiCert
    dns("DNS.Watch", "84.200.69.80", "84.200.70.40"),
    dns("Comodo Secure DNS", "8.26.56.26", "8.20.247.20"),
];

fn dns_query(id: u16, name: &str) -> Vec<u8> {
    let mut q = [&id.to_be_bytes()[..], &[1, 0, 0, 1, 0, 0, 0, 0, 0, 0]].concat();
    for l in name.split('.') {
        q.push(l.len() as u8);
        q.extend(l.as_bytes());
    }
    q.extend([0, 0, 1, 0, 1]);
    q
}

/// An answer to our question: same id, a response, no error, at least one record.
fn dns_answers(m: &[u8], id: u16) -> bool {
    m.len() >= 12 && m[..2] == id.to_be_bytes() && m[2] & 0x80 != 0 && m[3] & 0x0f == 0 && (m[6], m[7]) != (0, 0)
}

fn dns_time(server: &str) -> Option<f64> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect((server, 53)).ok()?;
    let mut r = [0; 2];
    getrandom::fill(&mut r).ok()?;
    let id = u16::from_be_bytes(r);
    let t = Instant::now();
    let limit = Duration::from_millis(1500);
    s.send(&dns_query(id, "www.google.com")).ok()?;
    let mut b = [0; 1500];
    loop {
        s.set_read_timeout(Some(limit.checked_sub(t.elapsed()).filter(|d| !d.is_zero())?)).ok()?;
        let n = s.recv(&mut b).ok()?;
        if dns_answers(&b[..n], id) {
            return Some(t.elapsed().as_secs_f64() * 1000.0);
        }
    }
}

/// Hands over the position in `DNS` and the median time of the first address, as each one is known. `None` when either address
/// answers less than half the time: both would be used.
pub fn dns_compare(each: impl Fn(usize, Option<f64>) + Sync) {
    let time = |ip| {
        dns_time(ip); // the first question only warms the server's cache
        stats(&[dns_time(ip), dns_time(ip), dns_time(ip)])
    };
    std::thread::scope(|s| {
        for (i, d) in DNS.iter().enumerate() {
            let each = &each;
            s.spawn(move || {
                let (one, two) = (time(d.ip[0]), time(d.ip[1]));
                each(i, one.median.filter(|_| one.got >= 2 && two.got >= 2));
            });
        }
    });
}
/// The one of the list that a connection uses now, by the servers that Windows asks.
pub fn dns_in_use(servers: &[String]) -> Option<usize> {
    let first = servers.first()?;
    DNS.iter().position(|d| d.ip.contains(&first.as_str()))
}

// ---------------------------------------------------------------- adapters

#[derive(Clone, Debug, Default)]
pub struct Adapter {
    pub guid: String,
    pub name: String,
    pub description: String,
    pub up: bool,
    /// Windows sends internet traffic through this one.
    pub main: bool,
    pub wifi: bool,
    pub mac: String,
    pub ips: Vec<String>,
    pub gateways: Vec<String>,
    pub dns: Vec<String>,
    pub dhcp: bool,
    pub mbps: f64,
    pub mtu: u32,
    pub metric: u32,
    pub signal: Option<Signal>,
}

#[derive(Clone, Debug, Default)]
pub struct Signal {
    /// Empty when Windows does not tell (it asks for the location permission).
    pub ssid: String,
    pub percent: u32,
    pub rx: f64,
    pub tx: f64,
    pub channel: Option<u32>,
    pub kind: &'static str,
}

unsafe fn address(p: *const SOCKADDR) -> Option<IpAddr> {
    unsafe {
        match (*p.as_ref()?).sa_family {
            AF_INET => Some(IpAddr::V4(Ipv4Addr::from((*p.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr.to_ne_bytes()))),
            AF_INET6 => Some(IpAddr::V6((*p.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte.into())),
            _ => None,
        }
    }
}

/// The interface that Windows would use to reach an address; `None` without a route to it.
fn best(to: IpAddr) -> Option<u32> {
    let mut n = 0;
    let r = match to {
        IpAddr::V4(ip) => unsafe { GetBestInterface(u32::from_ne_bytes(ip.octets()), &mut n) },
        IpAddr::V6(ip) => {
            let mut a = SOCKADDR_IN6 { sin6_family: AF_INET6, ..Default::default() };
            a.sin6_addr.u.Byte = ip.octets();
            unsafe { GetBestInterfaceEx((&raw const a).cast(), &mut n) }
        }
    };
    (r == 0).then_some(n)
}

pub fn adapters() -> Result<Vec<Adapter>, Say> {
    let mut size = 32 * 1024u32;
    let mut buf: Vec<u64>;
    loop {
        buf = vec![0; size as usize / 8 + 1];
        let r = unsafe { GetAdaptersAddresses(u32::from(AF_UNSPEC.0), GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST, None, Some(buf.as_mut_ptr().cast()), &mut size) };
        match r {
            0 => break,
            111 => {} // buffer too small: `size` now has the right one
            232 => return Ok(vec![]),
            e => return Err(std::io::Error::from_raw_os_error(e as i32).into()),
        }
    }
    // asks the routes, so a VPN that takes over the traffic is the one shown
    let four = best(Ipv4Addr::new(1, 1, 1, 1).into());
    // some networks only have IPv6
    let six = if four.is_none() { best(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111).into()) } else { None };
    let mut out = vec![];
    let mut p = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    macro_rules! each {
        ($first:expr, $f:expr) => {{
            let (mut v, mut q) = (vec![], $first);
            while let Some(x) = unsafe { q.as_ref() } {
                if let Some(a) = unsafe { address(x.Address.lpSockaddr) } {
                    #[allow(clippy::redundant_closure_call)]
                    v.push($f(x, a));
                }
                q = x.Next;
            }
            v
        }};
    }
    while let Some(a) = unsafe { p.as_ref() } {
        p = a.Next;
        if a.IfType == 24 {
            continue; // loopback
        }
        let up = a.OperStatus.0 == 1;
        out.push(Adapter {
            guid: unsafe { a.AdapterName.to_string() }.unwrap_or_default(),
            name: unsafe { a.FriendlyName.to_string() }.unwrap_or_default(),
            description: unsafe { a.Description.to_string() }.unwrap_or_default(),
            up,
            main: up && (four == Some(unsafe { a.Anonymous1.Anonymous.IfIndex }) || six == Some(a.Ipv6IfIndex)),
            wifi: a.IfType == 71,
            mac: a.PhysicalAddress[..(a.PhysicalAddressLength as usize).min(8)].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join("-"),
            ips: each!(a.FirstUnicastAddress, |x: &IP_ADAPTER_UNICAST_ADDRESS_LH, ip| format!("{ip}/{}", x.OnLinkPrefixLength)),
            gateways: each!(a.FirstGatewayAddress, |_, ip: IpAddr| ip.to_string()),
            dns: {
                // Windows repeats a server that both DHCP and the router announce
                let mut l: Vec<String> = vec![];
                each!(a.FirstDnsServerAddress, |_, ip: IpAddr| if !l.contains(&ip.to_string()) { l.push(ip.to_string()) });
                l
            },
            dhcp: unsafe { a.Anonymous2.Flags } & 4 != 0,
            mbps: if a.ReceiveLinkSpeed == u64::MAX { 0.0 } else { a.ReceiveLinkSpeed as f64 / 1e6 },
            mtu: if a.Mtu == u32::MAX { 0 } else { a.Mtu },
            metric: a.Ipv4Metric,
            signal: None,
        });
    }
    if out.iter().any(|a| a.wifi && a.up) {
        for (guid, s) in wifi() {
            if let Some(a) = out.iter_mut().find(|a| a.guid.eq_ignore_ascii_case(&guid)) {
                a.signal = Some(s);
            }
        }
    }
    // the one that carries the internet first
    out.sort_by_key(|a| (!a.main, !a.up, a.gateways.is_empty(), a.metric));
    Ok(out)
}

fn wifi() -> Vec<(String, Signal)> {
    let mut out = vec![];
    unsafe {
        let (mut v, mut h) = (0, HANDLE::default());
        if WlanOpenHandle(2, None, &mut v, &mut h) != 0 {
            return out;
        }
        let mut list = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) == 0 {
            let items = std::slice::from_raw_parts((&raw const (*list).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>(), (*list).dwNumberOfItems as usize);
            for i in items {
                let ask = |op| {
                    let (mut n, mut p) = (0, std::ptr::null_mut());
                    (WlanQueryInterface(h, &i.InterfaceGuid, op, None, &mut n, &mut p, None) == 0).then_some((p, n as usize))
                };
                let mut s = Signal::default();
                if let Some((p, n)) = ask(wlan_intf_opcode_channel_number) {
                    s.channel = (n >= 4).then(|| *p.cast::<u32>());
                    WlanFreeMemory(p);
                }
                if let Some((p, n)) = ask(wlan_intf_opcode_current_connection) {
                    if n >= size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
                        let a = &(*p.cast::<WLAN_CONNECTION_ATTRIBUTES>()).wlanAssociationAttributes;
                        let id = &a.dot11Ssid;
                        s.ssid = String::from_utf8_lossy(&id.ucSSID[..(id.uSSIDLength as usize).min(32)]).into_owned();
                        s.percent = a.wlanSignalQuality;
                        (s.rx, s.tx) = (f64::from(a.ulRxRate) / 1000.0, f64::from(a.ulTxRate) / 1000.0);
                        s.kind = match a.dot11PhyType.0 {
                            4 | 6 => "Wi-Fi (a/g)",
                            7 => "Wi-Fi 4 (n)",
                            8 => "Wi-Fi 5 (ac)",
                            10 => "Wi-Fi 6 (ax)",
                            11 => "Wi-Fi 7 (be)",
                            _ => "Wi-Fi",
                        };
                    }
                    WlanFreeMemory(p);
                }
                out.push((format!("{{{:?}}}", i.InterfaceGuid), s));
            }
            WlanFreeMemory(list.cast());
        }
        WlanCloseHandle(h, None);
    }
    out
}

/// The adapter that Windows uses for the internet.
pub fn main_adapter() -> Result<Adapter, Say> {
    adapters()?.into_iter().find(|a| a.main).ok_or_else(|| say!("Nenhum adaptador conectado à internet.", "No adapter is connected to the internet."))
}

// ---------------------------------------------------------------- changes, each with its undo

/// Values from before DarkHub changed them. Written before the change is made.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct Undo {
    /// Only read: DNS now goes through the Optimizer's journal, the same for both screens.
    pub dns: Option<DnsUndo>,
    /// Tweak id -> what to put back.
    pub tweaks: BTreeMap<String, Vec<Before>>,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DnsUndo {
    pub adapter: String,
    pub guid: String,
    /// Empty: automatic.
    pub servers: Vec<String>,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Before {
    pub name: String,
    pub value: String,
    /// Adapters: a name can change, this does not. Empty in older records.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub guid: String,
}
const UNDO: &str = "network-undo";
pub fn undo_file() -> Undo {
    settings::load(UNDO)
}

const PS: Duration = Duration::from_secs(120);
fn elevated() -> Result<(), Say> {
    // only a copy made for development runs without it
    dh_core::sys::elevated().then_some(()).ok_or_else(|| say!("Esta cópia do DarkHub não está como administrador.", "This copy of DarkHub is not running as administrator."))
}
fn ps(script: &str) -> Result<String, Say> {
    proc::ps(&format!("$ErrorActionPreference='Stop'\n{script}"), PS).map_err(Say::from)
}

/// The Optimizer's reasons, in both languages.
fn told(e: String) -> Say {
    use dh_core::i18n::{I18n, Lang};
    let one = |l| {
        let s = dns::why(&I18n::new(l), &e);
        let mut c = s.chars();
        c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect::<String>() + if s.ends_with('.') { "" } else { "." })
    };
    Say::new(one(Lang::Pt), one(Lang::En))
}

fn undone(r: Result<Outcome, String>) -> Result<(), Say> {
    match r.map_err(told)?.failed.pop() {
        Some((_, why)) => Err(told(why)),
        None => Ok(()),
    }
}

pub fn dns_apply(servers: [&str; 2]) -> Result<Say, Say> {
    elevated()?;
    dns::apply(engine(), servers[0], servers[1]).map_err(told)?;
    let s = dns::state().ok_or_else(|| told("no network adapter in use".into()))?;
    let done = say!("DNS aplicado e conferido em {}: {}.", "DNS applied and checked on {}: {}.", s.adapter, s.servers.join(", "));
    if s.six.is_empty() || s.six_fixed {
        return Ok(done);
    }
    let six = s.six.join(", ");
    let more = say!("Atenção: sua conexão também tem IPv6, e o Windows continua consultando os servidores IPv6 da rede ({}). Para trocar os dois, use Cloudflare, Google, Quad9, OpenDNS ou AdGuard.", "Note: your connection also has IPv6, and Windows keeps asking the network's IPv6 servers ({}). To change both, use Cloudflare, Google, Quad9, OpenDNS or AdGuard.", six);
    Ok(Say::new(format!("{} {}", done.pt, more.pt), format!("{} {}", done.en, more.en)))
}

/// The DNS saved by the previous version, unless it is what the Optimizer had set: then the Optimizer's record is the older one.
fn old_dns(u: &Undo, e: &Engine) -> Option<DnsUndo> {
    let d = u.dns.clone()?;
    let over = e.records(dns::OWNER).into_iter().any(|(on, _, want)| {
        on == Setting::Piece(format!("dns:{}", d.guid)) && matches!(&want, Val::Text(w) if w.split(';').next() == Some(d.servers.join(",").as_str()))
    });
    (!over).then_some(d)
}

/// What to write for a saved IPv4 list; the IPv6 servers stay as they are.
fn dns_value(servers: &[String], now: &str) -> String {
    let four = if servers.is_empty() { "auto".into() } else { servers.join(",") };
    now.split_once(';').map_or(four.clone(), |(_, six)| format!("{four};{six}"))
}

/// Writes one setting of the Optimizer and reads it back. An adapter that no longer exists has nothing to put back.
fn put(e: &Engine, piece: String, to: impl Fn(&str) -> String) -> Result<(), Say> {
    let on = Setting::Piece(piece);
    if !e.cat.may_touch(&on) {
        return Err(say!("O registro salvo está danificado.", "The saved record is damaged."));
    }
    let read = || match e.sys.read(std::slice::from_ref(&on)).remove(0) {
        Ok(Some(Val::Text(v))) => Ok(Some(v)),
        Ok(_) => Ok(None),
        Err(w) => Err(told(w)),
    };
    let Some(now) = read()? else { return Ok(()) };
    let to = to(&now);
    if now.eq_ignore_ascii_case(&to) {
        return Ok(());
    }
    e.sys.write(&on, Some(&Val::Text(to.clone()))).map_err(told)?;
    if read()?.is_some_and(|v| v.eq_ignore_ascii_case(&to)) { Ok(()) } else { Err(say!("O Windows não confirmou o valor anterior.", "Windows did not confirm the previous value.")) }
}

/// Gives back the DNS of every adapter changed here or in the Optimizer.
pub fn dns_restore() -> Result<Say, Say> {
    elevated()?;
    let (e, mut u) = (engine(), undo_file());
    let old = old_dns(&u, e);
    if !e.holds(dns::OWNER) && old.is_none() {
        return Err(say!("Não há DNS anterior salvo.", "There is no saved previous DNS."));
    }
    if e.holds(dns::OWNER) {
        undone(e.undo(dns::OWNER))?;
    }
    if let Some(d) = old {
        put(e, format!("dns:{}", d.guid), |now| dns_value(&d.servers, now))?;
    }
    if u.dns.take().is_some() {
        settings::save(UNDO, &u)?;
    }
    Ok(say!("DNS anterior restaurado.", "Previous DNS restored."))
}

/// What the DNS tab shows about this PC.
#[derive(Clone, Debug, Default)]
pub struct DnsNow {
    pub state: Option<dns::State>,
    /// What undoing gives back, by adapter; an empty text is automatic.
    pub undo: Vec<String>,
    /// A VPN or another adapter without a card of its own that carries the traffic, with its own DNS.
    pub other: Option<String>,
}
pub fn dns_now() -> DnsNow {
    let (e, state) = (engine(), dns::state());
    let auto = |s: String| if s == "auto" { String::new() } else { s.replace(',', ", ").replace(';', ", ") };
    let undo = match old_dns(&undo_file(), e) {
        Some(d) => vec![d.servers.join(", ")],
        None => e.records(dns::OWNER).into_iter().filter_map(|r| if let Some(Val::Text(v)) = r.1 { Some(auto(v)) } else { None }).collect(),
    };
    let other = main_adapter().ok().map(|a| a.name).filter(|n| state.as_ref().is_some_and(|s| s.adapter != *n));
    DnsNow { state, undo, other }
}

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct State {
    pub adapters: Vec<AdapterState>,
    pub tcp: Value,
    pub offload: Value,
    pub mmcss: Value,
    pub qos: Vec<Value>,
}
#[derive(Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct AdapterState {
    pub name: String,
    pub guid: String,
    pub description: String,
    pub speed: String,
    pub mtu: Value,
    pub props: BTreeMap<String, Prop>,
    pub power: String,
    pub ack: Value,
    pub nodelay: Value,
}
#[derive(Deserialize, Default, Clone, Debug)]
#[serde(default)]
pub struct Prop {
    pub value: String,
    pub display: String,
    pub valid: Vec<String>,
}

/// One value as text, `--` when it could not be read.
pub fn show(v: &Value, key: &str) -> String {
    match &v[key] {
        Value::String(s) if !s.is_empty() => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => "--".into(),
    }
}

/// ConvertTo-Json -InputObject with explicit arrays, so one adapter still comes as a list.
const STATE: &str = r"$ErrorActionPreference = 'SilentlyContinue'
$list = New-Object Collections.ArrayList
foreach ($a in @(Get-NetAdapter -Physical | Where-Object { $_.Status -eq 'Up' })) {
  $props = @{}
  $all = @(Get-NetAdapterAdvancedProperty -Name $a.Name -AllProperties)
  foreach ($k in '*InterruptModeration','*FlowControl','*EEE') {
    $p = $all | Where-Object { $_.RegistryKeyword -eq $k } | Select-Object -First 1
    if ($p) { $props[$k] = @{ value = [string]($p.RegistryValue | Select-Object -First 1); display = [string]$p.DisplayValue; valid = [string[]]@($p.ValidRegistryValues) } }
  }
  $pm = 'Unsupported'
  try { $pm = [string](Get-NetAdapterPowerManagement -Name $a.Name -ErrorAction Stop).AllowComputerToTurnOffDevice } catch {}
  $ip = Get-ItemProperty -LiteralPath ('HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\' + $a.InterfaceGuid)
  [void]$list.Add(@{ name = $a.Name; guid = [string]$a.InterfaceGuid; description = $a.InterfaceDescription; speed = [string]$a.LinkSpeed; mtu = (Get-NetIPInterface -InterfaceIndex $a.ifIndex -AddressFamily IPv4).NlMtu; props = $props; power = $pm; ack = $ip.TcpAckFrequency; nodelay = $ip.TCPNoDelay })
}
$t = Get-NetTCPSetting -SettingName InternetCustom
$o = Get-NetOffloadGlobalSetting
$mm = Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Multimedia\SystemProfile'
$qos = New-Object Collections.ArrayList
Get-NetQosPolicy | Where-Object { $_.Name -like 'DarkHub NetX *' } | ForEach-Object { [void]$qos.Add(@{ name = [string]$_.Name; app = [string]$_.AppPathName; dscp = $_.DSCPValue }) }
ConvertTo-Json -Compress -Depth 6 -InputObject @{ adapters = $list; tcp = @{ autotuning = [string]$t.AutoTuningLevelLocal; timestamps = [string]$t.Timestamps }; offload = @{ rss = [string]$o.ReceiveSideScaling; rsc = [string]$o.ReceiveSegmentCoalescing }; mmcss = @{ throttling = $mm.NetworkThrottlingIndex; responsiveness = $mm.SystemResponsiveness }; qos = $qos }";

pub fn state() -> Result<State, Say> {
    let mut s: State = serde_json::from_str(&proc::ps(STATE, Duration::from_secs(60))?).map_err(|e| e.to_string())?;
    // read the way it is written, and the way the Optimizer does
    if let Ok(Some(Val::Text(v))) = win::read_piece(ECN) {
        s.tcp["ecn"] = Value::String(v);
    }
    Ok(s)
}

/// Tweaks with a previous value to give back.
pub fn saved() -> Vec<String> {
    let mut v: Vec<String> = undo_file().tweaks.into_keys().collect();
    if engine().holds(ECN_OWNER) {
        v.push(Tweak::Ecn.id().into());
    }
    v
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tweak {
    Interrupts,
    Flow,
    Power,
    Ecn,
    Qos,
}
impl Tweak {
    pub fn id(self) -> &'static str {
        match self {
            Tweak::Interrupts => "interruptModeration",
            Tweak::Flow => "flowControl",
            Tweak::Power => "powerSaving",
            Tweak::Ecn => "ecn",
            Tweak::Qos => "qos",
        }
    }
    pub fn keyword(self) -> Option<&'static str> {
        match self {
            Tweak::Interrupts => Some("*InterruptModeration"),
            Tweak::Flow => Some("*FlowControl"),
            _ => None,
        }
    }
}

pub fn exe_ok(s: &str) -> bool {
    let s = s.trim();
    s.len() <= 100 && s.to_ascii_lowercase().strip_suffix(".exe").is_some_and(|b| !b.is_empty() && b.chars().all(|c| c.is_ascii_alphanumeric() || " _.()+-".contains(c)))
}

/// What to write (name, new value) and what was there, for `want` ("0", "Enabled", an exe...). Empty: nothing to change.
fn plan(t: Tweak, want: &str, st: &State) -> Result<(Vec<Before>, Vec<Before>), Say> {
    let b = |n: &str, v: &str| Before { name: n.into(), value: v.into(), guid: String::new() };
    let nic = |a: &AdapterState, v: &str| Before { guid: a.guid.clone(), ..b(&a.name, v) };
    let mut ops = vec![];
    match t {
        Tweak::Interrupts | Tweak::Flow => {
            for a in &st.adapters {
                if let Some(p) = t.keyword().and_then(|k| a.props.get(k)) {
                    if !p.value.is_empty() && p.value != "0" && (p.valid.is_empty() || p.valid.iter().any(|v| v == "0")) {
                        ops.push((nic(a, "0"), nic(a, &p.value)));
                    }
                }
            }
        }
        Tweak::Power => ops.extend(st.adapters.iter().filter(|a| a.power == "Enabled").map(|a| (nic(a, "Disabled"), nic(a, "Enabled")))),
        Tweak::Ecn => {} // through the Optimizer's journal: see `ecn`
        Tweak::Qos => {
            if !exe_ok(want) {
                return Err(say!("Nome de executável inválido (ex.: cs2.exe).", "Invalid program name (e.g. cs2.exe)."));
            }
            ops.push((b(&want.trim().to_lowercase(), "46"), b(&want.trim().to_lowercase(), "")));
        }
    }
    Ok(ops.into_iter().unzip())
}

/// Sets the values, each on its own, and prints `position|value` as read back or `position|!reason`.
fn script(t: Tweak, ops: &[Before]) -> String {
    let q = proc::ps_quote;
    ops.iter().enumerate().map(|(i, o)| {
        let (n, v) = (q(&o.name), q(&o.value));
        let find = if o.guid.is_empty() { format!("$_.Name -eq {n}") } else { format!("$_.InterfaceGuid -eq {}", q(&o.guid)) };
        let nic = format!("$a = Get-NetAdapter -IncludeHidden | Where-Object {{ {find} }} | Select-Object -First 1\nif (-not $a) {{ throw 'gone' }}\n$n = [WildcardPattern]::Escape($a.Name)\n");
        let work = match t {
            Tweak::Interrupts | Tweak::Flow => {
                let k = q(t.keyword().unwrap_or_default());
                format!("{nic}Set-NetAdapterAdvancedProperty -Name $n -RegistryKeyword {k} -RegistryValue {v}\n$r = (Get-NetAdapterAdvancedProperty -Name $n -AllProperties | Where-Object {{ $_.RegistryKeyword -eq {k} }} | Select-Object -First 1).RegistryValue | Select-Object -First 1\n")
            }
            Tweak::Power => format!("{nic}$m = Get-NetAdapterPowerManagement -Name $n\n$m.AllowComputerToTurnOffDevice = {v}\n$m | Set-NetAdapterPowerManagement\n$r = (Get-NetAdapterPowerManagement -Name $n).AllowComputerToTurnOffDevice\n"),
            Tweak::Ecn => String::new(),
            Tweak::Qos => {
                let p = q(&format!("DarkHub NetX {}", o.name));
                let add = if o.value.is_empty() { String::new() } else { format!("New-NetQosPolicy -Name {p} -AppPathNameMatchCondition {n} -IPProtocolMatchCondition Both -NetworkProfile All -DSCPAction {} | Out-Null\n", o.value.parse::<u8>().unwrap_or(46)) };
                format!("Get-NetQosPolicy -Name {p} -ErrorAction SilentlyContinue | Remove-NetQosPolicy -Confirm:$false\n{add}$r = (Get-NetQosPolicy -Name {p} -ErrorAction SilentlyContinue).DSCPValue\n")
            }
        };
        format!("try {{\n{work}'{i}|' + [string]$r\n}} catch {{ '{i}|!' + ($_.Exception.Message -replace '\\s+', ' ') }}\n")
    }).collect()
}

/// Positions whose value read back is not the one asked for, and why.
fn unconfirmed(out: &str, ops: &[Before]) -> Vec<(usize, String)> {
    ops.iter().enumerate().filter_map(|(i, o)| {
        let got = out.lines().find_map(|l| l.trim().strip_prefix(&format!("{i}|"))).unwrap_or("!").trim();
        (got != o.value).then(|| (i, got.strip_prefix('!').unwrap_or("").to_string()))
    }).collect()
}

/// Sets each one; returns the ones that did not go through, and that said in words.
fn write(t: Tweak, ops: &[Before]) -> Result<(), (Vec<Before>, Say)> {
    let bad = match ps(&script(t, ops)) {
        Ok(out) => unconfirmed(&out, ops),
        Err(e) => return Err((ops.to_vec(), e)),
    };
    if bad.is_empty() {
        return Ok(());
    }
    let say = |gone: &str, silent: &str| bad.iter().map(|(i, why)| format!("{} ({})", ops[*i].name, match why.as_str() { "gone" => gone, "" => silent, w => w })).collect::<Vec<_>>().join("; ");
    let text = Say::new(say("adaptador não encontrado", "o Windows não manteve o valor"), say("adapter not found", "Windows did not keep the value"));
    Err((bad.iter().map(|(i, _)| ops[*i].clone()).collect(), text))
}

const ECN: &str = "tcp:ecncapability";
const ECN_OWNER: &str = "network:ecn";

/// ECN is also part of the Optimizer's TCP item and of Ultra Low Latency. One journal for all: undoing one never takes back what
/// another set.
fn ecn(want: &str) -> Result<Say, Say> {
    if !["Enabled", "Disabled"].contains(&want) {
        return Err(say!("Valor de ECN inválido.", "Invalid ECN value."));
    }
    engine().apply_as(ECN_OWNER, vec![Want { on: Setting::Piece(ECN.into()), to: Val::Text(want.to_lowercase()), usual: None }]).map_err(told)?;
    Ok(say!("ECN aplicado e conferido.", "ECN applied and checked."))
}

fn ecn_back() -> Result<Say, Say> {
    let (e, mut u) = (engine(), undo_file());
    let old = u.tweaks.get(Tweak::Ecn.id()).and_then(|v| v.first()).cloned();
    let ours = e.holds(ECN_OWNER);
    if !ours && old.is_none() {
        return Err(say!("Não há valor anterior salvo.", "There is no saved previous value."));
    }
    if ours {
        undone(e.undo(ECN_OWNER))?;
    }
    if let Some(b) = old {
        // saved by the previous version, which did not know what the Optimizer had set
        if e.owners("").iter().any(|o| e.records(o).iter().any(|r| r.0 == Setting::Piece(ECN.into()))) {
            return Err(say!("O Otimizador ou a Latência Ultra Baixa também está usando o ECN. Desfaça lá primeiro; o valor daqui continua guardado.", "The Optimizer or Ultra Low Latency is also using ECN. Undo it there first; the value from here stays saved."));
        }
        put(e, ECN.into(), |_| b.value.to_lowercase())?;
        u.tweaks.remove(Tweak::Ecn.id());
        settings::save(UNDO, &u)?;
    }
    Ok(say!("Valor anterior restaurado e conferido.", "Previous value restored and checked."))
}

pub fn tweak(t: Tweak, want: &str) -> Result<Say, Say> {
    elevated()?;
    if t == Tweak::Ecn {
        return ecn(want);
    }
    let (ops, before) = plan(t, want, &state()?)?;
    if ops.is_empty() {
        return Ok(say!("Nada a mudar: já está assim ou o adaptador não tem essa opção.", "Nothing to change: it is already so, or the adapter does not have this option."));
    }
    let mut u = undo_file();
    remember(u.tweaks.entry(t.id().into()).or_default(), before);
    settings::save(UNDO, &u)?;
    write(t, &ops).map_err(|(_, why)| both(&why, |w| format!("Não foi aplicado em: {w}."), |w| format!("Not applied on: {w}.")))?;
    let names = ops.iter().map(|o| o.name.as_str()).collect::<Vec<_>>().join(", ");
    Ok(say!("Aplicado e conferido em: {}.", "Applied and checked on: {}.", names))
}

/// Only the oldest value of each is the original. Another card with the name of one that is gone is another card.
fn remember(saved: &mut Vec<Before>, before: Vec<Before>) {
    for b in before {
        if !saved.iter().any(|s| if s.guid.is_empty() || b.guid.is_empty() { s.name == b.name } else { s.guid == b.guid }) {
            saved.push(b);
        }
    }
}
/// Is there a card where this would still change something?
pub fn more(t: Tweak, st: &State) -> bool {
    plan(t, "", st).is_ok_and(|p| !p.0.is_empty())
}

/// Each saved value goes back on its own; what fails stays saved for another try.
pub fn untweak(t: Tweak) -> Result<Say, Say> {
    elevated()?;
    if t == Tweak::Ecn {
        return ecn_back();
    }
    let mut u = undo_file();
    let Some(ops) = u.tweaks.remove(t.id()) else { return Err(say!("Não há valor anterior salvo.", "There is no saved previous value.")) };
    let r = write(t, &ops);
    if let Err((left, _)) = &r {
        u.tweaks.insert(t.id().into(), left.clone());
    }
    settings::save(UNDO, &u)?;
    let n = ops.len();
    match r {
        Ok(()) => Ok(say!("Valor anterior restaurado e conferido.", "Previous value restored and checked.")),
        Err((left, why)) => Err(both(&why, |w| format!("{} de {n} restaurados. Não voltou em: {w}. O valor continua guardado para tentar de novo.", n - left.len()), |w| format!("{} of {n} restored. Not restored on: {w}. The value stays saved to try again.", n - left.len()))),
    }
}

/// A sentence around a text that already has both languages.
fn both(s: &Say, pt: impl Fn(&str) -> String, en: impl Fn(&str) -> String) -> Say {
    Say::new(pt(&s.pt), en(&s.en))
}

// ---------------------------------------------------------------- repairs

fn system(exe: &str, args: &[&str], limit: u64) -> Result<String, Say> {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let mut c = proc::hidden(format!(r"{root}\System32\{exe}"));
    c.args(args);
    proc::output(c, Duration::from_secs(limit)).map_err(Say::from)
}

pub fn flush_dns() -> Result<Say, Say> {
    system("ipconfig.exe", &["/flushdns"], 30).map(|_| say!("Cache de DNS limpo.", "DNS cache cleared."))
}

/// Name and GUID of the connected adapters that got an address from the router.
fn with_address(v: &[Adapter]) -> Vec<(String, String)> {
    v.iter().filter(|a| a.up && a.dhcp && a.ips.iter().any(|i| i.contains('.') && !i.starts_with("169.254."))).map(|a| (a.name.clone(), a.guid.clone())).collect()
}

const INTERFACES: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces";
const INTERFACES6: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters\Interfaces";
fn machine(key: &str) -> Option<winreg::RegKey> {
    winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(key).ok()
}

/// When the router last gave this adapter an address (seconds).
fn lease(guid: &str) -> u32 {
    machine(&format!(r"{INTERFACES}\{guid}")).and_then(|k| k.get_value("LeaseObtainedTime").ok()).unwrap_or(0)
}

/// Through Remote Desktop, losing the network means losing the PC.
fn here() -> Result<(), Say> {
    let remote = std::env::var("SESSIONNAME").is_ok_and(|s| s.to_uppercase().starts_with("RDP-"));
    if remote { Err(say!("Este PC está sendo usado pela Área de Trabalho Remota. Faça isto estando na frente dele: a conexão pode não voltar sozinha.", "This PC is being used through Remote Desktop. Do this sitting at it: the connection may not come back by itself.")) } else { Ok(()) }
}

/// Success is every adapter with an address given after the request: ipconfig also fails for the ones that are just unplugged,
/// and a refused request leaves the old address in place.
pub fn renew_ip() -> Result<Say, Say> {
    here()?;
    let _busy = proc::Busy::new("a renovação do endereço IP, e o PC pode ficar sem internet", "the IP address renewal, and the PC may be left without internet");
    let before: Vec<_> = with_address(&adapters()?).into_iter().map(|(n, g)| { let l = lease(&g); (n, g, l) }).collect();
    if before.is_empty() {
        return Err(say!("Nenhum adaptador conectado recebe endereço automático (DHCP).", "No connected adapter gets its address automatically (DHCP)."));
    }
    let mut said = system("ipconfig.exe", &["/release"], 30).err();
    let (mut old, mut none) = (vec![], vec![]);
    for _ in 0..2 {
        // DHCP retries for about a minute before giving up
        said = system("ipconfig.exe", &["/renew"], 100).err().or(said);
        let now = with_address(&adapters()?);
        (old, none) = (vec![], vec![]);
        for (n, g, l) in &before {
            if !now.iter().any(|x| x.1 == *g) { none.push(n.as_str()) } else if lease(g) <= *l { old.push(n.as_str()) }
        }
        if old.is_empty() && none.is_empty() {
            return Ok(say!("Endereço renovado em: {}.", "Address renewed on: {}.", before.iter().map(|b| b.0.as_str()).collect::<Vec<_>>().join(", ")));
        }
    }
    if !none.is_empty() {
        return Err(say!("Sem endereço IP depois da renovação: {}. Confira o cabo ou o roteador e tente de novo.", "No IP address after renewing: {}. Check the cable or the router and try again.", none.join(", ")));
    }
    let why = said.unwrap_or_else(|| Say::new("", ""));
    let names = old.join(", ");
    Err(both(&why, |w| format!("Nada foi renovado em {names}: o endereço continua o mesmo de antes. {}", w.trim()), |w| format!("Nothing was renewed on {names}: the address is still the one from before. {}", w.trim())))
}

const VPN: &[&str] = &["tap-windows", "wintun", "wireguard", "anyconnect", "openvpn", "fortinet", "forticlient", "pangp", "globalprotect", "juniper", "pulse secure", "ivanti", "sonicwall", "check point", "zscaler", "nordlynx", "protonvpn", "tailscale", "zerotier", "hamachi", "cloudflare warp", "secure client"];

/// Why the reset must not run now.
pub fn reset_plan(adapters: &[Adapter]) -> Result<(), Say> {
    let vpn: Vec<_> = adapters.iter().filter(|a| a.up && VPN.iter().any(|v| format!("{} {}", a.name, a.description).to_lowercase().contains(v))).map(|a| a.name.as_str()).collect();
    if vpn.is_empty() { Ok(()) } else { Err(say!("Há uma VPN ligada ({}). Desconecte e tente de novo.", "A VPN is on ({}). Disconnect it and try again.", vpn.join(", "))) }
}

/// Is this list from the registry something the user typed? Windows leaves empty texts and 0.0.0.0 behind.
fn typed(dhcp: Option<u32>, ips: &[String], dns: &str) -> bool {
    !dns.trim().is_empty() || dhcp == Some(0) && ips.iter().any(|i| !i.is_empty() && i != "0.0.0.0")
}

/// Every adapter of this PC with an address or DNS typed by hand, connected or not: a reset would erase them all.
fn by_hand() -> Result<Vec<String>, Say> {
    let mut out: Vec<String> = vec![];
    for path in [INTERFACES, INTERFACES6] {
        let all = machine(path).ok_or_else(|| say!("Não foi possível ler os endereços configurados à mão, então nada foi redefinido.", "Could not read the addresses typed by hand, so nothing was reset."))?;
        for g in all.enum_keys().flatten() {
            let Ok(k) = all.open_subkey(&g) else { continue };
            if !typed(k.get_value("EnableDHCP").ok(), &k.get_value::<Vec<String>, _>("IPAddress").unwrap_or_default(), &k.get_value::<String, _>("NameServer").unwrap_or_default()) {
                continue;
            }
            // without a name the adapter was removed
            let name = machine(&format!(r"SYSTEM\CurrentControlSet\Control\Network\{{4D36E972-E325-11CE-BFC1-08002BE10318}}\{g}\Connection")).and_then(|k| k.get_value::<String, _>("Name").ok());
            // Hyper-V and WSL make these two again at every start
            if let Some(n) = name.filter(|n| !n.starts_with("vEthernet (Default Switch") && !n.starts_with("vEthernet (WSL") && !out.contains(n)) {
                out.push(n);
            }
        }
    }
    Ok(out)
}

/// `netsh winsock reset`, and `int ip reset` when nothing typed by hand would be lost. Cannot be undone; needs a restart.
pub fn reset_stack() -> Result<Say, Say> {
    elevated()?;
    here()?;
    reset_plan(&adapters()?)?;
    let hand = by_hand()?;
    let _busy = proc::Busy::new("a redefinição da rede", "the network reset");
    // routes and addresses as they are now: `netsh -f` can read this file
    let file = settings::data_dir().join("network-before-reset.txt");
    let dump = ps(r"& ([Environment]::SystemDirectory + '\netsh.exe') -c interface dump")?;
    settings::write_atomic(&file, dump.as_bytes())?;
    let file = file.display();
    system("netsh.exe", &["winsock", "reset"], 60)?;
    if !hand.is_empty() {
        return Ok(say!("Winsock redefinido. O TCP/IP foi mantido, porque há endereço ou DNS configurado à mão em: {}. Reinicie o Windows para concluir.", "Winsock reset. TCP/IP was kept because an address or DNS was typed by hand on: {}. Restart Windows to finish.", hand.join(", ")));
    }
    match system("netsh.exe", &["int", "ip", "reset"], 60) {
        Ok(_) => Ok(say!("Winsock e TCP/IP redefinidos. Reinicie o Windows para concluir. A configuração anterior ficou em {}.", "Winsock and TCP/IP reset. Restart Windows to finish. The previous settings are in {}.", file)),
        // common: this command reports failure when a single protected key refuses, with everything else done
        Err(_) => Err(say!("Winsock redefinido, mas o Windows recusou parte da redefinição do TCP/IP. Isso é comum e costuma bastar: reinicie e veja se a internet voltou. A configuração anterior ficou em {}.", "Winsock reset, but Windows refused part of the TCP/IP reset. This is common and usually enough: restart and see whether the internet is back. The previous settings are in {}.", file)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const HERE: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    #[test]
    fn hosts_and_ports() {
        assert_eq!(clean_host(" 1.1.1.1 ").unwrap(), "1.1.1.1");
        for bad in ["-t", "", "a b", "a&b", "x/../y", ".a", "\"a"] {
            assert!(clean_host(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_ports("443, 80 8000-8002,80").unwrap(), [80, 443, 8000, 8001, 8002]);
        for bad in ["", "0", "65536", "9-1", "abc", "1-65535"] {
            assert!(parse_ports(bad).is_err(), "{bad}");
        }
    }
    #[test]
    fn numbers() {
        let s = stats(&[Some(10.0), None, Some(14.0), Some(12.0)]);
        assert_eq!((s.min, s.max, s.avg, s.jitter, s.loss, s.median), (Some(10.0), Some(14.0), Some(12.0), Some(3.0), 25.0, Some(12.0)));
        assert_eq!(stats(&[]).loss, 0.0);
        assert_eq!(stats(&[None]).loss, 100.0);
        assert_eq!(largest(548, 1472, |s| s <= 1464), Some(1464));
        assert_eq!(largest(548, 1472, |_| true), Some(1472));
        assert_eq!(largest(548, 1472, |_| false), None);
        assert_eq!((grade(0.0, 0.0), grade(30.0, 2.5), grade(500.0, 0.0), grade(1.0, 8.0), grade(70.0, 5.0), grade(0.0, 50.0)), ("A+", "B", "F", "B", "C", "F"));
    }
    #[test]
    fn the_connection_in_one_word() {
        let l = |v: &[f64], n: usize| v.iter().cycle().take(n).map(|x| (*x > 0.0).then_some(*x)).collect::<Vec<_>>();
        let home = l(&[1.0], 60);
        for (router, net, rest, want) in [
            (home.clone(), l(&[18.0, 19.0], 60), false, Health::Fine(0)),
            (home.clone(), l(&[150.0], 60), false, Health::Fine(3)),
            // a router that never answers is not a fault
            (l(&[0.0], 60), l(&[18.0], 60), false, Health::Fine(0)),
            (home.clone(), l(&[18.0, 0.0, 0.0, 0.0], 60), false, Health::Silent { router: true }),
            (l(&[1.0, 0.0, 0.0, 0.0], 60), l(&[0.0], 3), false, Health::Silent { router: false }),
            (home.clone(), l(&[0.0], 5), true, Health::Server),
            (home.clone(), l(&[0.0, 18.0, 18.0, 18.0, 18.0], 60), false, Health::Losing { home: false }),
            (l(&[0.0, 1.0, 1.0], 60), l(&[0.0, 18.0, 18.0, 18.0, 18.0], 60), false, Health::Losing { home: true }),
            (home.clone(), l(&[18.0, 40.0], 60), false, Health::Shaky { home: false }),
            (l(&[1.0, 30.0], 60), l(&[18.0, 40.0], 60), false, Health::Shaky { home: true }),
            // one lost answer among the first ones says nothing yet
            (vec![], l(&[18.0, 0.0, 18.0], 3), false, Health::Fine(0)),
            (home.clone(), l(&[18.0, 18.0, 18.0, 0.0], 8), false, Health::Losing { home: false }),
            (vec![], vec![], false, Health::Reading),
        ] {
            assert_eq!(health(true, &router, &net, rest), want, "{router:?} {net:?}");
        }
        assert_eq!(health(false, &home, &home, false), Health::Off);
        assert_eq!([0.0, 0.5, 2.0, 2.1].map(|v| rank(v, LOSS)), [0, 1, 2, 3]);
    }
    #[test]
    fn the_hop_that_adds_the_time() {
        let hops = |v: &[f64]| v.iter().enumerate().map(|(i, ms)| Hop { n: i as u8 + 1, ip: None, ms: [(*ms > 0.0).then_some(*ms), None, None], last: false }).collect::<Vec<_>>();
        // the third one is only slow to answer by itself; the way gets longer at the fifth
        assert_eq!(slowest(&hops(&[1.0, 8.0, 90.0, 9.0, 40.0, 0.0, 42.0])), Some((4, 31.0)));
        assert_eq!((slowest(&hops(&[1.0, 2.0, 3.0])), slowest(&[])), (None, None));
    }
    #[test]
    fn tests_of_speed_are_kept() {
        let mut l = vec![];
        for n in 0..40 {
            add_ran(&mut l, &Speed { phase: 3, ping: None, down: Some(f64::from(n)), up: Some(1.0) }, i64::from(n));
        }
        add_ran(&mut l, &Speed { down: Some(1.0), ..Default::default() }, 99);
        assert_eq!((l.len(), l[0].at, l[29].at), (30, 39, 10), "the newest first, and never one that was cut short");
        assert_eq!(serde_json::from_str::<Vec<Ran>>(&serde_json::to_string(&l).unwrap()).unwrap(), l);
    }
    #[test]
    fn the_dns_in_use_is_found_in_the_list() {
        // neither answers on both addresses: UncensoredDNS on none, Hurricane Electric only on the first
        assert!(!DNS.iter().any(|d| ["UncensoredDNS", "Hurricane Electric"].contains(&d.name)));
        assert!(told("the server does not answer".into()).en.contains("nothing changed"));
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!((dns_in_use(&l(&["8.8.4.4", "8.8.8.8"])), dns_in_use(&l(&["192.168.0.1", "1.1.1.1"])), dns_in_use(&[])), (Some(1), None, None));
        assert!(DNS.iter().all(|d| d.ip.iter().all(|i| dns::usable(i))));
        assert_eq!((service(443), service(4)), ("HTTPS", ""));
    }
    /// Without an IPv4 route the IPv6 one is asked, and both speak of the same interfaces.
    #[test]
    fn the_way_out_is_found_by_ipv6_too() {
        let (four, six) = (best(HERE), best("::1".parse().unwrap()));
        assert!(four.is_some() && four == six, "{four:?} {six:?}");
        assert_eq!(best("203.0.113.1".parse().unwrap()).is_some(), best("1.1.1.1".parse().unwrap()).is_some());
    }
    #[test]
    fn local_echo_and_ports() {
        assert!(matches!(echo(HERE, 64, 32, Duration::from_secs(1)), Ok(Echo::Reply(ms)) if ms < 50.0));
        assert!(matches!(echo("::1".parse().unwrap(), 64, 32, Duration::from_secs(1)), Ok(Echo::Reply(_))));
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let p = l.local_addr().unwrap().port();
        let free = { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() };
        let r = Mutex::new(vec![]);
        scan("127.0.0.1", &[p, free], &AtomicBool::new(false), |p, k| lock(&r).push((p, k))).unwrap();
        let r = lock(&r);
        assert!(r.contains(&(p, Port::Open)) && !r.contains(&(free, Port::Open)) && r.len() == 2);
        let mut hops = vec![];
        trace(HERE, 5, &AtomicBool::new(false), |h| hops.push(h)).unwrap();
        assert!(hops.len() == 1 && hops[0].last);
    }
    #[test]
    fn dns_packets() {
        let q = dns_query(0x1234, "a.bc");
        assert_eq!(q, [0x12, 0x34, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 1, b'a', 2, b'b', b'c', 0, 0, 1, 0, 1]);
        let ok = [0x12, 0x34, 0x81, 0x80, 0, 1, 0, 1, 0, 0, 0, 0];
        assert!(dns_answers(&ok, 0x1234) && !dns_answers(&ok, 1) && !dns_answers(&ok[..5], 0x1234));
        assert!(!dns_answers(&[0x12, 0x34, 0x81, 0x83, 0, 1, 0, 1, 0, 0, 0, 0], 0x1234), "NXDOMAIN");
    }
    fn st() -> State {
        serde_json::from_str(r#"{"adapters":[{"name":"Ether'net","guid":"{G}","props":{"*InterruptModeration":{"value":"1","valid":["0","1"]},"*FlowControl":{"value":"3","valid":["1","3"]}},"power":"Enabled"}],"tcp":{"ecn":"Disabled"}}"#).unwrap()
    }
    #[test]
    fn changes_are_planned_and_reversible() {
        let (ops, before) = plan(Tweak::Interrupts, "", &st()).unwrap();
        assert_eq!((ops[0].value.as_str(), before[0].value.as_str()), ("0", "1"));
        assert!(plan(Tweak::Flow, "", &st()).unwrap().0.is_empty(), "the driver does not accept 0");
        assert!(ecn("x; calc").is_err() && plan(Tweak::Qos, "a;b.exe", &st()).is_err() && plan(Tweak::Qos, "CS2.exe", &st()).is_ok());
        assert!(script(Tweak::Interrupts, &ops).contains("InterfaceGuid -eq '{G}'"));
        assert_eq!(unconfirmed("0|1\n", &ops), [(0, String::new())]);
        assert!(unconfirmed("noise\n0|0\r\n", &ops).is_empty());
        // records of the previous version only have the name; one that fails does not stop the next
        let old: Vec<Before> = serde_json::from_str(r#"[{"name":"Ether'net","value":"1"},{"name":"B","value":"3"}]"#).unwrap();
        assert!(script(Tweak::Flow, &old).contains("$_.Name -eq 'Ether''net'"));
        assert_eq!(unconfirmed("0|!gone\n1|3\n", &old), [(0, "gone".to_string())]);
        // another card with the name of one that is gone keeps its own value; the first value of a card stays
        let kept = |guid: &str, value: &str| Before { name: "Ethernet".into(), value: value.into(), guid: guid.into() };
        let mut v = vec![kept("{A}", "1")];
        remember(&mut v, vec![kept("{A}", "0"), kept("{B}", "3")]);
        assert_eq!(v.iter().map(|b| (b.guid.as_str(), b.value.as_str())).collect::<Vec<_>>(), [("{A}", "1"), ("{B}", "3")]);
        remember(&mut v, vec![kept("", "9")]);
        assert!(v.len() == 2 && more(Tweak::Interrupts, &st()) && !more(Tweak::Flow, &st()));
        let (_, b) = plan(Tweak::Qos, "cs2.exe", &st()).unwrap();
        assert!(!script(Tweak::Qos, &b).contains("New-NetQosPolicy"), "undo only removes");
        for t in [Tweak::Interrupts, Tweak::Power, Tweak::Qos] {
            // only parsed, never run
            proc::ps(&format!("[void][ScriptBlock]::Create({})", proc::ps_quote(&script(t, &old))), PS).unwrap();
        }
        assert_eq!((dns_value(&[], "1.1.1.1,1.0.0.1;2606::1"), dns_value(&["9.9.9.9".into()], "auto")), ("auto;2606::1".into(), "9.9.9.9".to_string()));
    }
    #[test]
    fn reset_protects_what_was_typed_by_hand() {
        let a = |name: &str| Adapter { name: name.into(), up: true, ..Default::default() };
        assert!(reset_plan(&[a("Ethernet")]).is_ok() && reset_plan(&[a("Tailscale")]).is_err());
        assert!(typed(Some(0), &["192.168.0.5".into()], "") && typed(Some(1), &[], "1.1.1.1"));
        assert!(!typed(Some(1), &["192.168.0.5".into()], "") && !typed(Some(0), &["0.0.0.0".into()], " ") && !typed(None, &[], ""));
        println!("typed by hand here: {:?}", by_hand().unwrap());
    }
    /// Reads this PC and compares with PowerShell.
    #[test]
    fn adapters_match_windows() {
        let v = adapters().unwrap();
        let ps = proc::ps("(Get-CimInstance Win32_NetworkAdapterConfiguration -Filter 'IPEnabled=TRUE').SettingID", PS).unwrap();
        for id in ps.lines().filter(|l| l.starts_with('{')) {
            assert!(v.iter().any(|a| a.guid.eq_ignore_ascii_case(id.trim())), "{id} missing");
        }
        assert!(v.iter().filter(|a| a.main).count() <= 1 && v.iter().position(|a| a.main).unwrap_or(0) == 0);
        println!("{:?} metered {}", state().unwrap().tcp, metered());
    }
    /// Uses the internet: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn internet() {
        let ip = resolve("one.one.one.one").unwrap();
        println!("ping {:?}", probe(ip, false));
        println!("tcp {:?}", probe(ip, true));
        println!("no such name {:?}", resolve("nao-existe.invalid"));
        scan("one.one.one.one", &[53, 443, 81], &AtomicBool::new(false), |p, k| println!("port {p} {k:?}")).unwrap();
        trace(ip, 20, &AtomicBool::new(false), |h| println!("{h:?}")).unwrap();
        println!("mtu {:?}", mtu("1.1.1.1"));
        dns_compare(|i, ms| println!("dns {} {ms:?}", DNS[i].name));
        println!("{:#?}", adapters().unwrap());
        println!("{:#?}", state());
        // `speed` and `bloat` also send data out, and tests never upload
        println!("steam {:?}", quick("api.steampowered.com", true));
    }
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_dns_and_tweaks_go_and_come_back() {
        dh_core::sys::only_in_vm();
        // the same settings, read by Windows' own tools
        let look = || ps(r"$a = (Get-NetAdapter -Physical | ? Status -eq Up | select -First 1).Name
netsh interface ipv4 show dnsservers name=$a
Get-NetAdapterAdvancedProperty -Name $a -AllProperties | ? RegistryKeyword -in '*InterruptModeration','*FlowControl' | % { $_.RegistryKeyword + '=' + $_.RegistryValue }
'power=' + (Get-NetAdapterPowerManagement -Name $a -EA 0).AllowComputerToTurnOffDevice
netsh interface tcp show supplemental internetcustom | sls 'ECN|Congestionamento Expl' | % { $_.Line }
(Get-NetQosPolicy -EA 0 | % Name) -join ','").unwrap();
        let settle = || for _ in 0..30 {
            if main_adapter().is_ok_and(|a| a.dhcp && with_address(&[a]).len() == 1) { return }
            std::thread::sleep(Duration::from_secs(1)); // changing the adapter restarts it
        };
        println!("{:#?}", state().unwrap());
        let before = look();
        println!("BEFORE\n{before}");
        println!("{:?}", dns_apply(["1.1.1.1", "1.0.0.1"]).unwrap());
        println!("{:?}", dns_apply(["9.9.9.9", "149.112.112.112"]).unwrap());
        assert!(look().contains("9.9.9.9") && !look().contains("1.1.1.1"));
        println!("{:?} {:?}", resolve("example.com").unwrap(), dns_restore().unwrap());
        assert_eq!(look(), before);
        assert!(dns_restore().is_err());
        for (t, w) in [(Tweak::Interrupts, "0"), (Tweak::Flow, "0"), (Tweak::Power, "Disabled"), (Tweak::Ecn, "Enabled"), (Tweak::Ecn, "Disabled"), (Tweak::Qos, "dhgame.exe")] {
            let r = tweak(t, w);
            settle();
            let now = look();
            println!("{t:?} {w} {r:?} changed={}", now != before);
            for (a, b) in before.lines().zip(now.lines()).filter(|(a, b)| a != b) {
                println!("   {a} -> {b}");
            }
            if saved().iter().any(|s| s == t.id()) {
                println!("   back: {:?}", untweak(t));
                settle();
                assert_eq!(look(), before, "{t:?}");
            }
        }
    }
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_records_of_the_previous_version_and_of_the_optimizer() {
        dh_core::sys::only_in_vm();
        let e = engine();
        let a = main_adapter().unwrap();
        let piece = format!("dns:{}", a.guid);
        let now = |p: &str| win::read_piece(p).unwrap();
        let before = (now(&piece), now(ECN));
        // 1. what the previous version left: DNS set, its own record, no journal
        put(e, piece.clone(), |_| "8.8.8.8,8.8.4.4".into()).unwrap();
        settings::save(UNDO, &Undo { dns: Some(DnsUndo { adapter: a.name.clone(), guid: a.guid.clone(), servers: vec![] }), ..Default::default() }).unwrap();
        println!("{:?}\n{:?}", dns_apply(["1.1.1.1", "1.0.0.1"]).unwrap(), dns_now());
        dns_restore().unwrap();
        assert_eq!(now(&piece), before.0);
        // 2. set in the Optimizer, undone here
        dns::apply(e, "9.9.9.9", "149.112.112.112").unwrap();
        dns_apply(["1.1.1.1", "1.0.0.1"]).unwrap();
        dns_restore().unwrap();
        assert_eq!(now(&piece), before.0);
        // 3. ECN: here, then the Optimizer; undoing here must not touch what the Optimizer set
        tweak(Tweak::Ecn, "Enabled").unwrap();
        e.apply_as("test", vec![Want { on: Setting::Piece(ECN.into()), to: Val::Text("disabled".into()), usual: None }]).unwrap();
        assert!(untweak(Tweak::Ecn).is_err());
        e.undo("test").unwrap();
        assert_eq!(now(ECN), before.1);
        // 4. one adapter gone: the other goes back and only the missing one stays saved
        let gone = Before { name: "Gone".into(), value: "1".into(), guid: "{00000000-0000-0000-0000-000000000000}".into() };
        settings::save(UNDO, &Undo { tweaks: BTreeMap::from([("qos".into(), vec![Before { name: "x.exe".into(), value: String::new(), guid: String::new() }]), ("flowControl".into(), vec![gone.clone()])]), ..Default::default() }).unwrap();
        println!("{:?} {:?}", untweak(Tweak::Qos), untweak(Tweak::Flow));
        assert_eq!(undo_file().tweaks, BTreeMap::from([("flowControl".to_string(), vec![gone])]));
    }
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_repairs() {
        dh_core::sys::only_in_vm();
        println!("{:?}", flush_dns().unwrap());
        println!("{:?}", renew_ip().unwrap());
        println!("{:?}", resolve("example.com").unwrap());
        println!("{:?}", reset_stack()); // Windows often refuses a part of it, and the answer says so
        assert!(settings::data_dir().join("network-before-reset.txt").is_file());
    }
}
