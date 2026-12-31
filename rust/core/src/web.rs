//! HTTPS requests and verified downloads.
use sha2::Digest;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

/// Encrypted only, with Windows' own certificates. No information about the user goes in any request.
pub fn agent(limit: Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    ureq::Agent::config_builder().https_only(true).timeout_connect(Some(Duration::from_secs(20))).timeout_global(Some(limit)).user_agent("DarkHub").proxy(proxy()).tls_config(tls).build().into()
}

/// The proxy chosen by hand in Windows (Settings, Network, Proxy), as browsers use it. `HTTPS_PROXY` and the others go before it.
pub fn proxy() -> Option<ureq::Proxy> {
    ureq::Proxy::try_from_env().or_else(|| {
        let k = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings").ok()?;
        let text = |n: &str| k.get_value::<String, _>(n).unwrap_or_default();
        if k.get_value::<u32, _>("ProxyEnable").ok()? == 0 { None } else { proxy_of(&text("ProxyServer"), &text("ProxyOverride")).filter(answers) }
    })
}
/// A program that was the proxy of this PC and closed without undoing the setting: it leads nowhere, and DarkHub goes direct.
fn answers(p: &ureq::Proxy) -> bool {
    let ip = if p.host().eq_ignore_ascii_case("localhost") { Some(std::net::Ipv4Addr::LOCALHOST.into()) } else { p.host().parse::<std::net::IpAddr>().ok() };
    ip.filter(std::net::IpAddr::is_loopback).is_none_or(|ip| std::net::TcpStream::connect_timeout(&(ip, p.port()).into(), Duration::from_millis(400)).is_ok())
}
/// `server` is `host:port` for everything or `http=a:1;https=b:2`; `skip` is what goes without it, such as `*.lan;<local>`.
fn proxy_of(server: &str, skip: &str) -> Option<ureq::Proxy> {
    let of = |kind: &str| server.split(';').find_map(|s| s.trim().strip_prefix(kind));
    // the one of `http=` is only for http, and may refuse the rest
    let one = if server.contains('=') { of("https=")? } else { server.trim() };
    if one.starts_with("socks") && one.contains("://") {
        return None;
    }
    let one = one.rsplit_once("://").map_or(one, |x| x.1).trim_end_matches('/');
    let (host, port) = one.rsplit_once(':').unwrap_or((one, "80"));
    // Windows never sends what is for this PC through it
    let mine = ["localhost", "127.*", "[::1]"];
    let b = ureq::Proxy::builder(ureq::ProxyProtocol::Http).host(host).port(port.parse().ok()?);
    let b = mine.into_iter().chain(skip.split(';').map(str::trim).filter(|s| !s.is_empty() && *s != "<local>")).fold(b, |b, s| b.no_proxy(s));
    b.build().ok().filter(|_| !host.is_empty())
}

/// For many small requests: the connections stay open between them.
pub fn shared() -> &'static ureq::Agent {
    static A: std::sync::LazyLock<ureq::Agent> = std::sync::LazyLock::new(|| agent(Duration::from_secs(30)));
    &A
}

pub fn get_text(url: &str) -> Result<String, String> {
    shared().get(url).call().and_then(|mut r| r.body_mut().with_config().limit(32 << 20).read_to_string()).map_err(|e| e.to_string())
}

pub fn get_json(url: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(&get_text(url)?).map_err(|e| e.to_string())
}

pub fn sha256_file(file: &Path) -> std::io::Result<String> {
    let mut h = sha2::Sha256::new();
    std::io::copy(&mut std::fs::File::open(file)?, &mut h)?;
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// For files of several GB: goes on from where it stopped when the connection drops, also after closing DarkHub.
/// Cancelling, or a file that does not match, deletes what was downloaded.
pub fn download_long(url: &str, dest: &Path, sha256: &str, max: u64, cancel: &AtomicBool, progress: impl FnMut(u64, Option<u64>)) -> Result<(), String> {
    // short requests: a connection that died in silence is noticed within two minutes
    let open = |from: u64| {
        let r = agent(Duration::from_secs(120)).get(url).header("Range", format!("bytes={from}-")).call().map_err(|e| e.to_string())?;
        let part = r.status().as_u16() == 206;
        let left = r.body().content_length();
        let start = if part { from } else { 0 };
        if part && !r.headers().get("content-range").and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with(&format!("bytes {from}-"))) {
            return Err("the server sent another part of the file".into());
        }
        Ok((start, left.map(|n| start + n), Box::new(r.into_body().into_reader()) as Box<dyn Read>))
    };
    resume(open, dest, sha256, max, cancel, progress, Duration::from_secs(3))
}

type Opened = (u64, Option<u64>, Box<dyn Read>);
/// `open(from)` gives where the data really starts, the size of the whole file and the data.
fn resume(open: impl Fn(u64) -> Result<Opened, String>, dest: &Path, sha256: &str, max: u64, cancel: &AtomicBool, mut progress: impl FnMut(u64, Option<u64>), pause: Duration) -> Result<(), String> {
    let e = |e: std::io::Error| e.to_string();
    let tmp = dest.with_added_extension("part");
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(e)?;
    }
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(&tmp).map_err(e)?;
    let mut done = f.seek(SeekFrom::End(0)).map_err(e)?;
    let mut tries = 0;
    let mut b = vec![0u8; 1 << 16];
    let stop = |f: std::fs::File, why: &str| {
        drop(f);
        let _ = std::fs::remove_file(&tmp);
        Err(why.to_string())
    };
    loop {
        if cancel.load(Relaxed) {
            return stop(f, "cancelled");
        }
        let before = done;
        let mut whole = false;
        let why = match open(done) {
            Err(x) => x,
            Ok((start, total, mut body)) => {
                if total.is_some_and(|t| t > max) {
                    return stop(f, "too large");
                }
                if start != done {
                    // this server only sends whole files
                    f.set_len(0).map_err(e)?;
                    f.rewind().map_err(e)?;
                    done = 0;
                }
                loop {
                    if cancel.load(Relaxed) {
                        return stop(f, "cancelled");
                    }
                    match body.read(&mut b) {
                        Ok(0) => {
                            whole = total.is_none_or(|t| t == done);
                            break "incomplete".into();
                        }
                        Ok(n) => {
                            // a full disk is not a connection problem: what is here stays for the next time
                            f.write_all(&b[..n]).map_err(e)?;
                            done += n as u64;
                            if done > max {
                                return stop(f, "too large");
                            }
                            progress(done, total);
                        }
                        Err(x) => break x.to_string(),
                    }
                }
            }
        };
        if whole || why.contains("416") {
            break; // 416: there is nothing after what we have
        }
        tries = if done > before { 0 } else { tries + 1 };
        if tries == 5 {
            return Err(why);
        }
        std::thread::sleep(pause * tries);
    }
    f.sync_all().map_err(e)?;
    drop(f);
    if !sha256_file(&tmp).map_err(e)?.eq_ignore_ascii_case(sha256) {
        let _ = std::fs::remove_file(&tmp);
        return Err("SHA-256".into());
    }
    std::fs::rename(&tmp, dest).map_err(e)
}

/// Downloads next to `dest` and only puts it in place when complete and, with `sha256`, identical to the published file.
/// A program must always come with its hash or have its signature checked before it runs.
pub fn download(url: &str, dest: &Path, sha256: Option<&str>, max: u64, cancel: &AtomicBool, mut progress: impl FnMut(u64, Option<u64>)) -> Result<(), String> {
    let tmp = dest.with_added_extension("part");
    let mut go = || -> Result<(), String> {
        if let Some(d) = dest.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let mut r = agent(Duration::from_secs(3600)).get(url).call().map_err(|e| e.to_string())?;
        let total = r.body().content_length();
        if total.is_some_and(|t| t > max) {
            return Err("too large".into());
        }
        let mut body = r.body_mut().with_config().limit(max).reader();
        let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        let mut h = sha2::Sha256::new();
        let mut b = vec![0u8; 1 << 16];
        let mut done = 0;
        loop {
            if cancel.load(Relaxed) {
                return Err("cancelled".into());
            }
            let n = body.read(&mut b).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            f.write_all(&b[..n]).map_err(|e| e.to_string())?;
            h.update(&b[..n]);
            done += n as u64;
            progress(done, total);
        }
        f.sync_all().map_err(|e| e.to_string())?;
        drop(f);
        if total.is_some_and(|t| t != done) {
            return Err("incomplete".into());
        }
        let got: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if sha256.is_some_and(|w| !w.eq_ignore_ascii_case(&got)) {
            return Err("SHA-256".into());
        }
        std::fs::rename(&tmp, dest).map_err(|e| e.to_string())
    };
    let r = go();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_proxy_of_windows() {
        let p = |s: &str, skip: &str| proxy_of(s, skip).map(|p| format!("{}:{}", p.host(), p.port()));
        assert_eq!(p("10.0.0.1:3128", "").as_deref(), Some("10.0.0.1:3128"));
        assert_eq!(p("http=a.lan:80;https=b.lan:8443;socks=c:1", "").as_deref(), Some("b.lan:8443"));
        assert_eq!((p("http://proxy.lan/", "").as_deref(), p("http=a:81", "").as_deref()), (Some("proxy.lan:80"), None));
        assert_eq!((p("socks=127.0.0.1:1080", ""), p("socks5://127.0.0.1:1080", ""), p("", ""), p("a:b", "")), (None, None, None, None));
        let (open, gone) = (std::net::TcpListener::bind("127.0.0.1:0").unwrap(), std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap());
        let lives = |s: String| answers(&proxy_of(&s, "").unwrap());
        assert!(lives(open.local_addr().unwrap().to_string()) && lives("proxy.lan:80".into()) && !lives(gone.to_string()) && !lives(format!("localhost:{}", gone.port())));
        let one = proxy_of("p:1", "*.lan; 192.168.*;<local>").unwrap();
        let direct = |u: &str| one.is_no_proxy(&u.parse().unwrap());
        for u in ["http://localhost:8096/", "http://127.0.0.1/", "http://nas.lan/", "http://192.168.0.9/a"] {
            assert!(direct(u), "{u}");
        }
        assert!(!direct("https://github.com/") && !direct("http://lan.example/"));
        // the name is resolved there, and not on this PC: some networks only know the names of outside in the proxy
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap();
        let asked = std::thread::spawn(move || {
            let (mut c, mut b, mut n) = (l.accept().unwrap().0, [0; 1024], 0);
            // it may come in pieces
            while !b[..n].ends_with(b"\r\n\r\n") {
                match std::io::Read::read(&mut c, &mut b[n..]).unwrap() {
                    0 => break,
                    k => n += k,
                }
            }
            _ = std::io::Write::write_all(&mut c, b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n");
            String::from_utf8_lossy(&b[..n]).into_owned()
        });
        let a: ureq::Agent = ureq::Agent::config_builder().proxy(proxy_of(&at.to_string(), "")).build().into();
        assert!(a.get("https://only.there.invalid/").call().is_err());
        let asked = asked.join().unwrap();
        assert!(asked.starts_with("CONNECT only.there.invalid:443"), "{asked:?}");
    }
    #[test]
    #[ignore = "needs the internet"]
    fn the_iso_server_goes_on_from_the_middle() {
        let page = get_text("https://darkos.darkhub.ink/releases/").unwrap();
        let iso = page.split("files/DarkOS_").nth(1).and_then(|s| s.split_once(".iso")).unwrap().0;
        let url = format!("https://darkos.darkhub.ink/files/DarkOS_{iso}.iso.sha256");
        let all = get_text(&url).unwrap();
        let sha: String = sha2::Sha256::digest(&all).iter().map(|b| format!("{b:02x}")).collect();
        let to = std::env::temp_dir().join(format!("dh-range-{}", std::process::id()));
        std::fs::write(to.with_added_extension("part"), &all[..10]).unwrap();
        let mut first = None;
        download_long(&url, &to, &sha, 1 << 20, &AtomicBool::new(false), |n, t| { first.get_or_insert((n, t)); }).unwrap();
        assert_eq!(std::fs::read_to_string(&to).unwrap(), all);
        println!("{first:?} of {}", all.len());
        std::fs::remove_file(to).unwrap();
    }
    /// Gives `n` bytes at a time and then the connection falls.
    struct Falls(Vec<u8>, usize);
    impl Read for Falls {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            if self.1 == 0 {
                return Err(std::io::Error::other("fell"));
            }
            let n = self.1.min(self.0.len()).min(b.len());
            b[..n].copy_from_slice(&self.0[..n]);
            self.0.drain(..n);
            self.1 -= n;
            Ok(n)
        }
    }
    #[test]
    fn a_long_download_goes_on_from_where_it_fell() {
        let d = std::env::temp_dir().join(format!("dh-long-{}", std::process::id()));
        let (to, part) = (d.join("x.iso"), d.join("x.iso.part"));
        let all: Vec<u8> = (0..100_000u32).map(|x| (x % 251) as u8).collect();
        let sha: String = sha2::Sha256::digest(&all).iter().map(|b| format!("{b:02x}")).collect();
        let go = AtomicBool::new(false);
        let ranges = |from: u64| Ok((from, Some(100_000), Box::new(Falls(all[from as usize..].to_vec(), 30_000)) as Box<dyn Read>));
        resume(ranges, &to, &sha, 1 << 20, &go, |_, _| {}, Duration::ZERO).unwrap();
        assert!(std::fs::read(&to).unwrap() == all && !part.exists());
        // offline: what was there stays for the next time
        std::fs::write(&part, &all[..500]).unwrap();
        assert_eq!(resume(|_| Err("offline".into()), &to, &sha, 1 << 20, &go, |_, _| {}, Duration::ZERO).unwrap_err(), "offline");
        assert_eq!(std::fs::metadata(&part).unwrap().len(), 500);
        // a server without parts starts over; old bytes do not mix in
        let whole = |_| Ok((0, Some(100_000), Box::new(std::io::Cursor::new(all.clone())) as Box<dyn Read>));
        std::fs::write(&part, b"junk").unwrap();
        resume(whole, &to, &sha, 1 << 20, &go, |_, _| {}, Duration::ZERO).unwrap();
        assert!(std::fs::read(&to).unwrap() == all);
        assert_eq!(resume(whole, &to, "00", 1 << 20, &go, |_, _| {}, Duration::ZERO).unwrap_err(), "SHA-256");
        assert_eq!(resume(whole, &to, &sha, 10, &go, |_, _| {}, Duration::ZERO).unwrap_err(), "too large");
        assert_eq!(resume(whole, &to, &sha, 1 << 20, &AtomicBool::new(true), |_, _| {}, Duration::ZERO).unwrap_err(), "cancelled");
        assert!(!part.exists());
        std::fs::remove_dir_all(d).unwrap();
    }
}
