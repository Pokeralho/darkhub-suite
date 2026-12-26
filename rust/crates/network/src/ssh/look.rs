//! Is a saved server there, and what is it? Only what every SSH server says first is read: no login and no question.
use super::conn::{RT, bare};
use super::vault::Host;
use crate::lock;
use dh_core::i18n::I18n;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::{io::AsyncReadExt, net::TcpStream, sync::Semaphore, task::JoinHandle};

/// A server may block who insists: each one is asked again only after this, and only while the list is on screen.
const AGAIN: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, PartialEq)]
pub enum Seen {
    Asking,
    /// How long it took to answer, and its system when it says so.
    There(u32, Option<&'static str>),
    Silent,
}

#[derive(Default)]
pub struct Looks {
    seen: Arc<Mutex<HashMap<(String, u16), (Instant, Seen)>>>,
    tasks: Vec<JoinHandle<()>>,
    last: Option<Instant>,
}
impl Looks {
    pub fn get(&self, h: &Host) -> Option<Seen> {
        lock(&self.seen).get(&(h.hostname.clone(), h.port)).map(|s| s.1.clone())
    }
    /// Asks the servers that can be reached from here and were not asked in the last minutes. Cheap: called on every frame.
    pub fn ask(&mut self, hosts: &[Host], wake: &Arc<dyn Fn() + Send + Sync>) {
        if self.last.is_some_and(|l| l.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.last = Some(Instant::now());
        self.tasks.retain(|t| !t.is_finished());
        static FEW: Semaphore = Semaphore::const_new(8);
        for h in hosts.iter().filter(|h| h.jump_host_id.is_empty()) {
            let key = (h.hostname.clone(), h.port);
            {
                let mut seen = lock(&self.seen);
                if seen.get(&key).is_some_and(|s| s.0.elapsed() < AGAIN) {
                    continue;
                }
                // what was known stays on screen while it is asked again
                let old = seen.get(&key).map_or(Seen::Asking, |s| s.1.clone());
                seen.insert(key.clone(), (Instant::now(), old));
            }
            let (seen, wake) = (self.seen.clone(), wake.clone());
            self.tasks.push(RT.spawn(async move {
                let _one = FEW.acquire().await;
                let s = peek(&key.0, key.1).await;
                lock(&seen).insert(key, (Instant::now(), s));
                wake();
            }));
        }
    }
    /// The list left the screen.
    pub fn stop(&mut self) {
        self.tasks.drain(..).for_each(|t| t.abort());
        lock(&self.seen).retain(|_, s| s.1 != Seen::Asking);
        self.last = None;
    }
}
impl Drop for Looks {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The line with the version, which may come after others.
fn version(b: &[u8]) -> Option<String> {
    let whole = &b[..b.iter().rposition(|c| *c == b'\n')?];
    whole.split(|c| *c == b'\n').find(|l| l.starts_with(b"SSH-")).map(|l| String::from_utf8_lossy(l).trim().to_string())
}

pub async fn peek(host: &str, port: u16) -> Seen {
    let ask = async {
        for a in tokio::net::lookup_host((bare(host), port)).await.ok()? {
            let at = Instant::now();
            let Ok(mut s) = TcpStream::connect(a).await else { continue };
            let ms = at.elapsed().as_millis() as u32;
            let (mut all, mut b) = (vec![], [0; 256]);
            while all.len() < 4096 {
                match s.read(&mut b).await {
                    Ok(n) if n > 0 => all.extend_from_slice(&b[..n]),
                    _ => return None,
                }
                if let Some(v) = version(&all) {
                    return Some(Seen::There(ms, system(&v)));
                }
            }
            return None;
        }
        None
    };
    tokio::time::timeout(Duration::from_secs(4), ask).await.ok().flatten().unwrap_or(Seen::Silent)
}

/// The systems a server can have here, by the names of the Electron vault. `raspberry` is ours.
pub const SYSTEMS: [&str; 10] = ["linux", "ubuntu", "debian", "arch", "redhat", "raspberry", "windows", "macos", "freebsd", "network"];

/// What the version line gives away: `SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13`.
pub fn system(id: &str) -> Option<&'static str> {
    let id = id.to_lowercase();
    let list: [(&str, &str); 19] = [
        ("for_windows", "windows"), ("winsshd", "windows"), ("bitvise", "windows"), ("freesshd", "windows"),
        ("raspbian", "raspberry"), ("ubuntu", "ubuntu"), ("debian", "debian"), ("freebsd", "freebsd"),
        ("rosssh", "network"), ("mikrotik", "network"), ("cisco", "network"), ("huawei", "network"), ("comware", "network"), ("zyxel", "network"), ("fortissh", "network"), ("juniper", "network"), ("arista", "network"), ("dropbear", "network"), ("mpssh", "network"),
    ];
    list.iter().find(|x| id.contains(x.0)).map(|x| x.1)
}
/// The system is not known, or only in general (the Electron edition wrote "linux" on every server).
pub fn vague(os: &str) -> bool {
    matches!(os, "" | "linux" | "custom")
}
pub fn os_name(os: &str, t: &I18n) -> &'static str {
    match os {
        "linux" => "Linux",
        "ubuntu" => "Ubuntu",
        "debian" => "Debian",
        "arch" => "Arch Linux",
        "redhat" => "Red Hat",
        "raspberry" => "Raspberry Pi",
        "windows" => "Windows",
        "macos" => "macOS",
        "freebsd" => "FreeBSD",
        "network" => t.tx("Roteador ou switch", "Router or switch"),
        _ => "",
    }
}
pub fn os_icon(os: &str) -> &'static str {
    match os {
        "windows" => "AppWindow",
        "macos" => "Laptop",
        "network" => "Network",
        "raspberry" => "Chip",
        _ => "Server",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_server_says_it_is() {
        for (id, os) in [
            ("SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13.5", Some("ubuntu")),
            ("SSH-2.0-OpenSSH_9.2p1 Raspbian-2+deb12u3", Some("raspberry")),
            ("SSH-2.0-OpenSSH_for_Windows_9.5", Some("windows")),
            ("SSH-2.0-ROSSSH", Some("network")),
            ("SSH-2.0-OpenSSH_9.9", None),
        ] {
            assert_eq!(system(id), os, "{id}");
        }
        assert_eq!(version(b"Welcome\r\nSSH-2.0-x y\r\nmore").as_deref(), Some("SSH-2.0-x y"));
        assert_eq!((version(b"SSH-2.0-not whole"), version(b"HTTP/1.1 400\r\n")), (None, None));
        assert!(SYSTEMS.iter().all(|s| !os_name(s, &I18n::new(dh_core::i18n::Lang::Pt)).is_empty()));
    }

    /// One that answers, one whose door is closed, one that is something else; and nobody is asked twice.
    #[test]
    fn servers_are_asked_once_and_quietly() {
        use std::io::Write;
        let ssh = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let web = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let ports = [ssh.local_addr().unwrap().port(), web.local_addr().unwrap().port(), closed];
        let calls = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let n = calls.clone();
        std::thread::spawn(move || for s in ssh.incoming() {
            n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            s.unwrap().write_all(b"SSH-2.0-OpenSSH_9.6p1 Ubuntu-3\r\n").unwrap();
        });
        std::thread::spawn(move || for s in web.incoming() { s.unwrap().write_all(b"HTTP/1.1 400 Bad Request\r\n\r\n").unwrap() });
        let hosts: Vec<Host> = ports.iter().map(|p| Host { hostname: "127.0.0.1".into(), port: *p, ..Default::default() }).chain([Host { hostname: "127.0.0.1".into(), port: 1, jump_host_id: "j".into(), ..Default::default() }]).collect();
        let (mut l, wake): (Looks, Arc<dyn Fn() + Send + Sync>) = (Looks::default(), Arc::new(|| {}));
        for _ in 0..300 {
            l.last = None;
            l.ask(&hosts, &wake);
            if hosts[..3].iter().all(|h| l.get(h).is_some_and(|s| s != Seen::Asking)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(matches!(l.get(&hosts[0]), Some(Seen::There(_, Some("ubuntu")))), "{:?}", l.get(&hosts[0]));
        assert_eq!((l.get(&hosts[1]), l.get(&hosts[2])), (Some(Seen::Silent), Some(Seen::Silent)));
        assert_eq!(l.get(&hosts[3]), None, "behind another server: it cannot be asked from here");
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
        l.stop();
        assert!(l.get(&hosts[0]).is_some(), "what is known stays");
    }
}
