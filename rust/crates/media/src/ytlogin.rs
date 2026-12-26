//! Sign-in on YouTube with the user's own Google account, on Google's own page. The page runs in a private window that
//! leaves nothing on the disk; only the YouTube cookies stay, encrypted for this Windows user, and go to yt-dlp.
use crate::ytdlp::Fail;
use dh_core::settings::write_atomic;
use dh_core::sys;
use dh_network::web::{Go, Web};
use eframe::egui::Context;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const START: &str = "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fwww.youtube.com%2F";

fn saved(tools: &Path) -> PathBuf {
    tools.join("youtube-session.bin")
}
const OPEN: &str = "youtube-cookies";
pub fn signed(tools: &Path) -> bool {
    saved(tools).is_file()
}
/// A download cut by a crash or power loss leaves the readable copy behind.
pub fn sweep(tools: &Path) {
    for e in std::fs::read_dir(tools).into_iter().flatten().flatten().filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with(OPEN) && n.ends_with(".txt"))) {
        _ = std::fs::remove_file(e.path());
    }
}
pub fn forget(tools: &Path) -> std::io::Result<()> {
    sweep(tools);
    match std::fs::remove_file(saved(tools)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
fn keep(tools: &Path, text: &str) -> Result<(), String> {
    write_atomic(&saved(tools), &sys::protect(text.as_bytes())?).map_err(|e| e.to_string())
}

/// The names YouTube gives to somebody who is signed in.
fn has_login(text: &str) -> bool {
    let has = |n: &str| text.lines().any(|l| l.split('\t').nth(5) == Some(n));
    has("LOGIN_INFO") && (has("SAPISID") || has("__Secure-3PAPISID"))
}

/// The session as a file for yt-dlp, while it runs. yt-dlp writes there what YouTube renewed.
pub struct Lent(PathBuf, PathBuf);
impl Lent {
    pub fn file(&self) -> PathBuf {
        self.1.clone()
    }
}
pub fn lend(tools: &Path) -> Result<Option<Lent>, Fail> {
    let fail = |e: String| Fail { code: "cookies-missing", detail: e };
    let Ok(b) = std::fs::read(saved(tools)) else { return Ok(None) };
    let text = sys::unprotect(&b).map_err(fail)?;
    // a search and a download may run together: each one has its own
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let l = Lent(tools.into(), tools.join(format!("{OPEN}-{}.txt", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))));
    std::fs::write(l.file(), text).map_err(|e| fail(e.to_string()))?;
    Ok(Some(l))
}
impl Drop for Lent {
    fn drop(&mut self) {
        // signed out during the download: stays signed out
        if let Some(t) = std::fs::read_to_string(self.file()).ok().filter(|t| has_login(t) && signed(&self.0)) {
            _ = keep(&self.0, &t);
        }
        _ = std::fs::remove_file(&self.1);
    }
}

fn host(url: &str) -> &str {
    let h = url.strip_prefix("https://").unwrap_or("").split(['/', '?', '#']).next().unwrap_or("");
    h.rsplit('@').next().unwrap_or("").split(':').next().unwrap_or("")
}
/// Google and YouTube only. shortcut: a company account that signs in at the company's own site cannot finish here;
/// cookies.txt covers it.
fn stay(url: &str) -> bool {
    let h = host(url).to_ascii_lowercase();
    let is = |d: &str| h == d || h.strip_suffix(d).is_some_and(|x| x.ends_with('.'));
    // the sign-in passes by the Google of the country (accounts.google.com.br)
    let country = h.split_once("google.").is_some_and(|(a, b)| (a.is_empty() || a.ends_with('.')) && b.strip_prefix("com.").or(b.strip_prefix("co.")).unwrap_or(b).len() == 2);
    ["google.com", "youtube.com", "gstatic.com", "recaptcha.net"].iter().any(|d| is(d)) || country || url == "about:blank" || url == "about:srcdoc"
}

pub struct Login {
    pub web: Web,
    looked: Instant,
}
impl Login {
    pub fn open(ctx: &Context) -> Result<Self, String> {
        let judge = |u: &str| if stay(u) { Go::Stay } else { Go::Drop };
        Ok(Self { web: Web::open(ctx, "youtube-login", judge, |b| b.with_incognito(true).with_url(START))?, looked: Instant::now() })
    }
    /// The site on screen, to show above the page: this is where the password is typed.
    pub fn site(&self) -> String {
        self.web.view.url().map(|u| host(&u).to_string()).unwrap_or_default()
    }
    /// True when the account is in and saved.
    pub fn done(&mut self, ctx: &Context, tools: &Path) -> Result<bool, String> {
        ctx.request_repaint_after(Duration::from_secs(1));
        if self.looked.elapsed() < Duration::from_secs(1) || !self.site().ends_with("youtube.com") {
            return Ok(false);
        }
        self.looked = Instant::now();
        let all = self.web.view.cookies_for_url("https://www.youtube.com/").map_err(|e| e.to_string())?;
        let text = netscape(all.iter().map(|c| (c.domain().unwrap_or(".youtube.com"), c.path().unwrap_or("/"), c.secure() == Some(true), c.expires_datetime().map_or(0, |t| t.unix_timestamp().max(0)), c.name(), c.value())));
        if !has_login(&text) {
            return Ok(false);
        }
        keep(tools, &text).map(|()| true)
    }
}

/// The cookies.txt format.
fn netscape<'a>(all: impl Iterator<Item = (&'a str, &'a str, bool, i64, &'a str, &'a str)>) -> String {
    let mut s = String::from("# Netscape HTTP Cookie File\n");
    for (domain, path, secure, until, name, value) in all {
        if [domain, path, name, value].iter().any(|x| x.contains(['\t', '\n', '\r'])) {
            continue;
        }
        let b = |x: bool| if x { "TRUE" } else { "FALSE" };
        s += &format!("{domain}\t{}\t{path}\t{}\t{until}\t{name}\t{value}\n", b(domain.starts_with('.')), b(secure));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_google_and_youtube() {
        for u in [START, "https://www.youtube.com/", "https://accounts.google.com.br/x", "https://accounts.google.de/x", "https://accounts.google.co.uk/x", "https://www.gstatic.com/a", "about:blank"] {
            assert!(stay(u), "{u}");
        }
        for u in ["http://accounts.google.com/", "https://google.com.evil.net/", "https://evilgoogle.com/", "https://evilgoogle.de/", "https://accounts.google.com@evil.net/", "https://google.evil/", "file:///c:/x", "https://evil.net/?google.com"] {
            assert!(!stay(u), "{u}");
        }
    }

    #[test]
    fn session_is_locked_lent_renewed_and_forgotten() {
        let d = std::env::temp_dir().join(format!("dh-yt-login-{}", std::process::id()));
        let open = |d: &Path| std::fs::read_dir(d).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(OPEN));
        let c = |v| netscape([(".youtube.com", "/", true, 1_900_000_000, "LOGIN_INFO", v), (".youtube.com", "/", true, 0, "SAPISID", "s"), (".youtube.com", "/", true, 0, "bad", "a\tb")].into_iter());
        assert!(c("one").contains(".youtube.com\tTRUE\t/\tTRUE\t1900000000\tLOGIN_INFO\tone\n") && !c("one").contains("bad"));
        assert!(lend(&d).unwrap().is_none());
        keep(&d, &c("one")).unwrap();
        assert!(!std::fs::read(saved(&d)).unwrap().windows(10).any(|w| w == b"LOGIN_INFO"), "not readable on the disk");
        let l = lend(&d).unwrap().unwrap();
        std::fs::write(l.file(), c("two")).unwrap();
        drop(l);
        assert!(!open(&d));
        let l = lend(&d).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(l.file()).unwrap(), c("two"), "what YouTube renewed is kept");
        std::fs::write(l.file(), "# empty\n").unwrap();
        drop(l);
        let l = lend(&d).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(l.file()).unwrap(), c("two"), "a broken file does not end the session");
        forget(&d).unwrap();
        std::fs::write(l.file(), c("three")).unwrap();
        drop(l);
        assert!(!signed(&d) && !open(&d), "signed out in the middle of a download");
        std::fs::remove_dir_all(d).unwrap();
    }
}
