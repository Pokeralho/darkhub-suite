//! Sign-in on YouTube with the user's own Google account, on Google's own page. The YouTube cookies stay, encrypted for this
//! Windows user, and go to yt-dlp. YouTube ends such a copy within hours or days, while the browser it came from stays signed
//! in: its profile stays too, and a new copy comes from it without anybody typing anything (`Login::renew`).
use crate::ytdlp::Fail;
use dh_core::settings::write_atomic;
use dh_core::sys;
use dh_network::web::{Go, Web};
use eframe::egui::Context;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const START: &str = "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fwww.youtube.com%2F";
/// A page of YouTube that runs nothing. An open page of theirs goes on renewing the session, which ends the copy taken from it:
/// the copy is taken here, as yt-dlp advises.
const QUIET: &str = "https://www.youtube.com/robots.txt";
const PROFILE: &str = "youtube-login";
/// Nobody is signed in any more.
pub const OUT: &str = "signed-out";

fn saved(tools: &Path) -> PathBuf {
    tools.join("youtube-login.bin")
}
/// YouTube does not take the copy any more.
fn over(tools: &Path) -> PathBuf {
    tools.join("youtube-login.ended")
}
pub fn ended(tools: &Path) -> bool {
    over(tools).is_file()
}
/// What yt-dlp says when YouTube answers a signed-in request by clearing the login.
pub fn says_ended(stderr: &str) -> bool {
    stderr.contains("cookies are no longer valid")
}
/// The browser lets go of its files a moment after it closes. Moved first: one that was opened again meanwhile loses nothing.
fn drop_profile(web: &Path) {
    let (d, gone) = (web.join(PROFILE), web.join("youtube-login.gone"));
    for _ in 0..20 {
        _ = std::fs::remove_dir_all(&gone);
        if !d.exists() || std::fs::rename(&d, &gone).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    _ = std::fs::remove_dir_all(&gone);
}
const OPEN: &str = "youtube-cookies";
pub fn signed(tools: &Path) -> bool {
    saved(tools).is_file()
}
/// A download cut by a crash or power loss leaves the readable copy behind, and a sign-out its browser.
pub fn tidy(tools: &Path) {
    sweep(tools);
    // up to 1.2.3, without what is needed to renew it
    _ = std::fs::remove_file(tools.join("youtube-session.bin"));
    if !signed(tools) {
        drop_profile(&dh_core::settings::data_dir().join("web"));
    }
}
fn sweep(tools: &Path) {
    for e in std::fs::read_dir(tools).into_iter().flatten().flatten().filter(|e| e.file_name().to_str().is_some_and(|n| n.starts_with(OPEN) && n.ends_with(".txt"))) {
        _ = std::fs::remove_file(e.path());
    }
}
pub fn forget(tools: &Path) -> std::io::Result<()> {
    sweep(tools);
    _ = std::fs::remove_file(over(tools));
    match std::fs::remove_file(saved(tools)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
fn keep(tools: &Path, text: &str) -> Result<(), String> {
    write_atomic(&saved(tools), &sys::protect(text.as_bytes())?).map_err(|e| e.to_string())
}
/// A new copy, from the browser.
fn take(tools: &Path, text: &str) -> Result<(), String> {
    keep(tools, text)?;
    _ = std::fs::remove_file(over(tools));
    Ok(())
}

/// The names YouTube gives to somebody who is signed in.
fn has_login(text: &str) -> bool {
    let has = |n: &str| text.lines().any(|l| l.split('\t').nth(5) == Some(n));
    has("LOGIN_INFO") && (has("SAPISID") || has("__Secure-3PAPISID"))
}

/// What YouTube changes when it renews a session. A copy with the same ones would end the same way.
fn marks(text: &str) -> Vec<String> {
    let mut l: Vec<String> = text.lines().filter(|l| l.split('\t').nth(5).is_some_and(|n| ["LOGIN_INFO", "__Secure-1PSIDTS", "__Secure-3PSIDTS"].contains(&n))).filter_map(|l| l.splitn(6, '\t').last().map(Into::into)).collect();
    l.sort();
    l.dedup();
    l
}

/// The session as a file for yt-dlp, while it runs. yt-dlp writes there what YouTube renewed.
pub struct Lent {
    tools: PathBuf,
    file: PathBuf,
    from: Vec<u8>,
}
impl Lent {
    pub fn file(&self) -> PathBuf {
        self.file.clone()
    }
    /// The one on the disk is still the one that was lent: no sign-out, sign-in or renewal in the meantime.
    fn same(&self) -> bool {
        std::fs::read(saved(&self.tools)).is_ok_and(|b| b == self.from)
    }
    pub fn end(&self) {
        if self.same() {
            _ = std::fs::write(over(&self.tools), b"");
        }
    }
}
pub fn lend(tools: &Path) -> Result<Option<Lent>, Fail> {
    let fail = |e: String| Fail { code: "cookies-missing", detail: e };
    let Ok(b) = std::fs::read(saved(tools)) else { return Ok(None) };
    let text = sys::unprotect(&b).map_err(fail)?;
    // a search and a download may run together: each one has its own
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let l = Lent { tools: tools.into(), file: tools.join(format!("{OPEN}-{}.txt", N.fetch_add(1, std::sync::atomic::Ordering::Relaxed))), from: b };
    std::fs::write(l.file(), text).map_err(|e| fail(e.to_string()))?;
    Ok(Some(l))
}
impl Drop for Lent {
    fn drop(&mut self) {
        // signed out during the download: stays signed out; a newer one stays too
        if let Some(t) = std::fs::read_to_string(&self.file).ok().filter(|t| has_login(t) && !ended(&self.tools) && self.same()) {
            _ = keep(&self.tools, &t);
        }
        _ = std::fs::remove_file(&self.file);
    }
}

/// What a search read, as a file for yt-dlp, while it runs. Its addresses may be of the account: `sweep` takes it too.
pub struct Known(pub PathBuf);
pub fn known(tools: &Path, text: &str) -> Option<Known> {
    let k = Known(tools.join(format!("{OPEN}-known.txt")));
    std::fs::write(&k.0, text).is_ok().then_some(k)
}
impl Drop for Known {
    fn drop(&mut self) {
        _ = std::fs::remove_file(&self.0);
    }
}

pub fn host(url: &str) -> &str {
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
    /// On the page that runs nothing.
    quiet: bool,
    /// The page opened, and what is in it was read.
    seen: bool,
    /// Out of sight, until when, and what the copy that ended had.
    renew: Option<(Instant, Vec<String>)>,
}
impl Login {
    pub fn open(ctx: &Context) -> Result<Self, String> {
        Self::at(ctx, START, None)
    }
    /// The same page, not shown, where the account still is. Without a better copy there, it ends with `OUT`; without an answer
    /// of YouTube, with another error.
    pub fn renew(ctx: &Context, tools: &Path) -> Result<Self, String> {
        let old = std::fs::read(saved(tools)).ok().and_then(|b| sys::unprotect(&b).ok()).map(|b| marks(&String::from_utf8_lossy(&b))).unwrap_or_default();
        Self::at(ctx, "https://www.youtube.com/", Some((Instant::now() + Duration::from_secs(25), old)))
    }
    fn at(ctx: &Context, url: &str, renew: Option<(Instant, Vec<String>)>) -> Result<Self, String> {
        let judge = |u: &str| if stay(u) { Go::Stay } else { Go::Drop };
        Ok(Self { web: Web::open(ctx, PROFILE, judge, |b| b.with_url(url))?, looked: Instant::now(), quiet: false, seen: false, renew })
    }
    /// The site on screen, to show above the page: this is where the password is typed.
    pub fn site(&self) -> String {
        self.web.view.url().map(|u| host(&u).to_string()).unwrap_or_default()
    }
    /// True when the account is in and saved.
    pub fn done(&mut self, ctx: &Context, tools: &Path) -> Result<bool, String> {
        ctx.request_repaint_after(Duration::from_secs(1));
        if self.renew.as_ref().is_some_and(|r| Instant::now() > r.0) {
            return Err(if self.seen { OUT } else { "youtube.com" }.into());
        }
        if self.looked.elapsed() < Duration::from_secs(1) || self.web.loading() || !self.site().ends_with("youtube.com") {
            return Ok(false);
        }
        self.looked = Instant::now();
        let all = self.web.view.cookies_for_url("https://www.youtube.com/").map_err(|e| e.to_string())?;
        let text = netscape(all.iter().map(|c| (c.domain().unwrap_or(".youtube.com"), c.path().unwrap_or("/"), c.secure() == Some(true), c.expires_datetime().map_or(0, |t| t.unix_timestamp().max(0)), c.name(), c.value())));
        self.seen = true;
        if !has_login(&text) || self.renew.as_ref().is_some_and(|r| r.1 == marks(&text)) {
            return Ok(false);
        }
        if !self.quiet {
            self.quiet = true;
            self.web.load(QUIET);
            return Ok(false);
        }
        take(tools, &text).map(|()| true)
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
        // WebView2 gives ".youtube.com" without its dot: yt-dlp would put what YouTube renews next to the old ones, and send both
        let domain = if domain == "youtube.com" { ".youtube.com" } else { domain };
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
        assert!(c("one").contains("\n.youtube.com\tTRUE\t/\tTRUE\t1900000000\tLOGIN_INFO\tone\n") && !c("one").contains("bad"));
        assert!(netscape([("youtube.com", "/", true, 0, "SAPISID", "s")].into_iter()).contains("\n.youtube.com\tTRUE\t"), "with its dot again");
        assert!(marks(&c("one")) != marks(&c("two")) && marks(&c("one")).len() == 1);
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
        // the browser of an account that left leaves too
        std::fs::create_dir_all(d.join(PROFILE).join("EBWebView")).unwrap();
        drop_profile(&d);
        assert!(!d.join(PROFILE).exists() && !d.join("youtube-login.gone").exists());
        // one that YouTube ended is not written over, and a new copy takes its place
        assert!(says_ended("WARNING: [youtube] The provided YouTube account cookies are no longer valid. They have likely been rotated"));
        l.end();
        std::fs::write(l.file(), c("late")).unwrap();
        drop(l);
        assert!(ended(&d) && signed(&d));
        let old = lend(&d).unwrap().unwrap();
        take(&d, &c("new")).unwrap();
        old.end();
        std::fs::write(old.file(), c("older")).unwrap();
        drop(old);
        assert!(!ended(&d), "the one that ended was the other");
        let l = lend(&d).unwrap().unwrap();
        assert_eq!(std::fs::read_to_string(l.file()).unwrap(), c("new"));
        forget(&d).unwrap();
        std::fs::write(l.file(), c("three")).unwrap();
        drop(l);
        assert!(!signed(&d) && !open(&d), "signed out in the middle of a download");
        std::fs::remove_dir_all(d).unwrap();
    }
}
