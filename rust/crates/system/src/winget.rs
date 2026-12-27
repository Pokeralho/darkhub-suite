//! Installing and updating programs: winget, the publisher's own installer when the catalogue is behind, and the
//! Storytold programs from GitHub. Nothing downloaded here runs before its hash or signature is checked.
use crate::stage;
use dh_core::{i18n::I18n, proc, settings, sys, web};
use regex::Regex;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Silent installers of large programs say nothing for a long time; the screens show how long it has been and let the user stop.
const SILENCE: Duration = Duration::from_secs(6 * 3600);

/// Closing DarkHub in the middle asks first: the installer would be cut.
fn busy() -> proc::Busy {
    proc::Busy::long("a instalação de programas", "the installation of programs")
}

const AGREE: [&str; 2] = ["--accept-source-agreements", "--disable-interactivity"];

/// winget.exe itself. As administrator the alias in the user's folder is not trusted: the real file is under
/// Program Files\WindowsApps, where only Windows writes.
pub fn exe() -> Option<PathBuf> {
    if !sys::elevated() {
        return sys::on_path("winget.exe");
    }
    static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Microsoft\.DesktopAppInstaller_(\d+)\.(\d+)\.(\d+)\.(\d+)_x64__8wekyb3d8bbwe$").expect("fixed"));
    let k = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).open_subkey(r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages").ok()?;
    let mut l: Vec<(Vec<u32>, String)> = k.enum_keys().flatten().filter_map(|n| Some((NAME.captures(&n)?.iter().skip(1).filter_map(|m| m?.as_str().parse().ok()).collect(), n))).collect();
    l.sort();
    let base = PathBuf::from(std::env::var_os("ProgramFiles")?).join("WindowsApps");
    l.into_iter().rev().map(|(_, n)| base.join(n).join("winget.exe")).find(|p| p.is_file())
}

/// With the rights of DarkHub, or with those of the person.
fn command(person: bool) -> Result<std::process::Command, String> {
    let exe = exe().ok_or("winget-missing")?;
    Ok(if person { proc::for_user(exe) } else { proc::hidden(exe) })
}

/// The part of a line a terminal would still show, or None for spinners and progress bars.
pub fn shown(line: &str) -> Option<String> {
    let l: String = line.trim_end_matches('\r').rsplit('\r').next().unwrap_or("").chars().filter(|c| *c != '\0').collect();
    let t = l.trim();
    let noise = t.is_empty() || t.chars().all(|c| "-\\|/█▒░ ".contains(c)) || t.contains(['█', '▒']);
    (!noise).then(|| t.to_string())
}

/// Runs winget: exit code and everything it said.
fn run(args: &[&str], silence: Duration, stop: &AtomicBool, line: &mut dyn FnMut(String)) -> Result<(i32, String), String> {
    run_as(false, args, silence, stop, line)
}
fn run_as(person: bool, args: &[&str], silence: Duration, stop: &AtomicBool, line: &mut dyn FnMut(String)) -> Result<(i32, String), String> {
    let mut c = command(person)?;
    c.args(args);
    let mut all = String::new();
    let r = proc::run(c, None, silence, stop, |l| {
        all += &l;
        all.push('\n');
        if let Some(l) = shown(&l) {
            line(l);
        }
    });
    match r {
        Ok(r) => Ok((r.code.unwrap_or(-1), all)),
        Err(proc::Stop::Cancelled) => Err("cancelled".into()),
        Err(proc::Stop::Silent(e)) => Err(format!("timeout {e}")),
        Err(proc::Stop::NotStarted(e)) => Err(e),
    }
}

/// The program refuses an administrator, and DarkHub always is one.
const NO_ADMIN: i32 = 0x8A15_0056_u32 as i32;
/// `go(false)` as administrator, and once more as the person (`go(true)`) when the program refuses that.
fn twice(line: &mut dyn FnMut(String), mut go: impl FnMut(bool, &mut dyn FnMut(String)) -> Result<(i32, String), String>) -> Result<(i32, String), String> {
    let first = go(false, line)?;
    if first.0 != NO_ADMIN {
        return Ok(first);
    }
    line(I18n::new(settings::lang()).tx("Este programa não aceita administrador. Instalando com a sua conta.", "This program refuses administrator. Installing it with your account.").into());
    go(true, line)
}

// ---------- what is here

/// Ids of the programs that winget finds on this PC. It needs some fifteen seconds for that.
pub fn there() -> Result<Vec<String>, String> {
    let d = stage::Dir::new()?;
    let f = d.path().join("there.json");
    let mut c = command(false)?;
    proc::gentle(&mut c).args(["export", "--source", "winget", AGREE[1], "-o"]).arg(&f);
    let said = proc::output(c, Duration::from_secs(120)); // it also complains about each program that it does not know
    let b = std::fs::read(&f).map_err(|e| said.err().unwrap_or(e.to_string()))?;
    serde_json::from_slice(settings::no_bom(&b)).map(|v| exported(&v)).map_err(|e| e.to_string())
}
fn exported(v: &serde_json::Value) -> Vec<String> {
    let all = |v: &serde_json::Value, k: &str| v[k].as_array().cloned().unwrap_or_default();
    all(v, "Sources").iter().flat_map(|s| all(s, "Packages")).filter_map(|p| Some(p["PackageIdentifier"].as_str()?.into())).collect()
}

// ---------- updates

#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub name: String,
    pub id: String,
    pub version: String,
    pub available: String,
}

/// winget has no machine format for lists. The header changes with the language, so columns are found by position.
fn table(out: &str) -> Vec<Update> {
    let lines: Vec<Vec<char>> = out.lines().map(|l| l.trim_end().rsplit('\r').next().unwrap_or("").chars().filter(|c| *c != '\0').collect()).collect();
    let Some(sep) = lines.iter().position(|l| l.len() >= 10 && l.iter().all(|c| *c == '-')).filter(|i| *i > 0) else { return vec![] };
    let head = &lines[sep - 1];
    let starts: Vec<usize> = (0..head.len()).filter(|i| head[*i] != ' ' && (*i == 0 || head[*i - 1] == ' ')).collect();
    if starts.len() < 3 {
        return vec![];
    }
    let mut out = vec![];
    for l in &lines[sep + 1..] {
        if l.len() <= starts[1] || l[starts[1] - 1] != ' ' {
            break;
        }
        let cell = |i: usize| starts.get(i).map_or(String::new(), |a| l.iter().skip(*a).take(starts.get(i + 1).map_or(usize::MAX, |b| b - a)).collect::<String>().trim().to_string());
        let u = Update { name: cell(0), id: cell(1), version: cell(2), available: cell(3) };
        if !u.id.is_empty() && !u.id.contains(' ') {
            out.push(u);
        }
    }
    out
}

pub fn updates() -> Result<Vec<Update>, String> {
    list(false, &AtomicBool::new(false))
}

/// `unknown`: also the programs whose installed version winget cannot read.
pub fn list(unknown: bool, stop: &AtomicBool) -> Result<Vec<Update>, String> {
    let mut args = vec!["upgrade", "--source", "winget", AGREE[0], AGREE[1]];
    if unknown {
        args.push("--include-unknown");
    }
    let (code, out) = run(&args, Duration::from_secs(180), stop, &mut |_| {})?;
    let l = table(&out);
    // -1978335189: nothing to update
    if l.is_empty() && code != 0 && code != -1978335189 {
        return Err(format!("winget {code:#x}"));
    }
    Ok(l)
}

/// (updated, still waiting), counted from what winget lists afterwards; its exit code goes to the log.
pub fn update_all(stop: &AtomicBool, line: &mut dyn FnMut(String)) -> Result<(usize, usize), String> {
    let before = updates()?;
    if before.is_empty() {
        return Ok((0, 0));
    }
    let _busy = busy();
    let (code, _) = run(&["upgrade", "--all", "--source", "winget", "--silent", "--accept-package-agreements", AGREE[0], AGREE[1]], SILENCE, stop, line)?;
    if code != 0 {
        line(format!("winget {code:#010x}"));
    }
    let after = updates()?;
    let left = before.iter().filter(|b| after.iter().any(|a| a.id == b.id && a.version == b.version)).count();
    Ok((before.len() - left, left))
}

/// Updates one program. False: winget still lists the same update afterwards.
pub fn update(id: &str, stop: &AtomicBool, line: &mut dyn FnMut(String)) -> Result<bool, String> {
    if !valid_id(id) {
        return Err("invalid id".into());
    }
    let before = list(true, stop)?;
    let _busy = busy();
    let args = ["upgrade", "-e", "--id", id, "--source", "winget", "--silent", "--accept-package-agreements", "--include-unknown", AGREE[0], AGREE[1]];
    let (code, _) = twice(line, |person, line| run_as(person, &args, SILENCE, stop, line))?;
    let old = before.iter().find(|u| u.id == id).map(|u| u.version.clone());
    // "Unknown" stays on the list after updating too: there only winget itself can tell
    if old.as_ref().is_some_and(|v| !v.contains(|c: char| c.is_ascii_digit())) {
        return Ok(code == 0);
    }
    Ok(!list(true, stop)?.iter().any(|u| u.id == id && Some(&u.version) == old.as_ref()))
}

// ---------- installing

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Ok,
    Installed,
    Reboot,
    RebootFirst,
    Hash,
    Store,
    NotFound,
    Cancelled,
    /// A known reason, with what to do about it.
    Known(&'static str, &'static str),
    Failed(String),
}

impl Outcome {
    pub fn good(&self) -> bool {
        matches!(self, Self::Ok | Self::Installed | Self::Reboot)
    }
}

pub fn valid_id(id: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9.+_-]{0,127}$").expect("fixed"));
    RE.is_match(id) || github(id).is_some()
}

fn github(id: &str) -> Option<&str> {
    let n = id.strip_prefix("gh:storytold/")?;
    (!n.is_empty() && n.len() <= 40 && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())).then_some(n)
}

/// What winget's codes mean for the user (returnCodes.md of winget-cli, and Windows' own network and disk codes).
fn known(code: i32) -> Option<Outcome> {
    let (pt, en) = match code as u32 {
        0x8A15_010E => return Some(Outcome::Installed), // a newer version is there
        0x8A15_010C => return Some(Outcome::Cancelled),
        0x8A15_010D => ("Já existe outra versão instalada, e o instalador não a substitui. Desinstale a versão atual e instale de novo.", "Another version is already installed and the installer does not replace it. Uninstall the current one and install again."),
        0x8A15_0101 | 0x8A15_0103 | 0x8A15_0111 => ("O programa está aberto. Feche-o e tente de novo.", "The program is open. Close it and try again."),
        0x8A15_0102 | 0x8007_0652 => ("Outra instalação está em andamento no Windows. Espere terminar e tente de novo.", "Another installation is in progress in Windows. Wait for it to finish and try again."),
        0x8A15_0105 | 0x8007_0070 => ("Falta espaço no disco. Libere espaço e tente de novo.", "The disk is full. Free some space and try again."),
        0x8A15_0106 => ("Falta memória. Feche outros programas e tente de novo.", "There is not enough memory. Close other programs and try again."),
        0x8A15_0107 | 0x8007_2EE0..=0x8007_2F9F => ("Sem conexão com o servidor. Confira a internet e tente de novo.", "No connection to the server. Check the internet and try again."),
        0x8A15_0056 => ("Este programa não aceita administrador, e com a sua conta ele também não foi instalado.", "This program refuses administrator, and with your account it was not installed either."),
        0x8A15_0010 | 0x8A15_0113 => ("O programa não tem versão para este Windows ou processador.", "The program has no version for this Windows or processor."),
        0x8A15_010F => ("Uma política deste PC bloqueia a instalação.", "A policy on this PC blocks the installation."),
        0x8A15_0104 | 0x8A15_0110 | 0x8A15_006B => ("Um componente de que o programa precisa não foi instalado. Instale as bibliotecas desta lista e tente de novo.", "A component the program needs was not installed. Install the libraries on this list and try again."),
        0x8A15_006D => ("O serviço de instalação do Windows está ocupado. Tente de novo em alguns minutos.", "Windows' installation service is busy. Try again in a few minutes."),
        0x8007_04C7 => ("A permissão de administrador foi recusada.", "The administrator permission was refused."),
        _ => return None,
    };
    Some(Outcome::Known(pt, en))
}

fn outcome(code: i32, out: &str) -> Outcome {
    if let Some(o) = known(code) {
        return o;
    }
    match code {
        0 => Outcome::Ok,
        -1978334967 | -1978334965 => Outcome::Reboot,
        -1978334966 => Outcome::RebootFirst,
        -1978335189 | -1978335135 => Outcome::Installed,
        -1978335215 => Outcome::Hash,
        -1978335212 => Outcome::NotFound,
        _ => {
            let has = |l: &[&str]| l.iter().any(|t| out.to_lowercase().contains(&t.to_lowercase()));
            if has(&["Installer hash does not match"]) {
                Outcome::Hash
            } else if has(&["Failed when opening source", "0x8a15000f"]) && has(&["msstore"]) {
                Outcome::Store
            } else {
                Outcome::Failed(format!("{code:#010x}"))
            }
        }
    }
}

/// Installs one item. `line` gets what is happening, for the log.
pub fn install(id: &str, stop: &AtomicBool, line: &mut dyn FnMut(String)) -> Outcome {
    let _busy = busy();
    let r = if !valid_id(id) {
        Err("invalid id".into())
    } else if let Some(name) = github(id) {
        from_github(name, stop, line)
    } else {
        let source = if id.contains('.') { "winget" } else { "msstore" };
        let mut args = vec!["install", "-e", "--id", id, "--source", source, "--accept-package-agreements", "--silent", AGREE[0], AGREE[1]];
        let folder = location(id);
        if let Some(f) = &folder {
            args.extend(["--location", f]);
        }
        twice(line, |person, line| run_as(person, &args, SILENCE, stop, line)).and_then(|(code, out)| {
            Ok(match outcome(code, &out) {
                Outcome::Hash => {
                    // the publisher replaced the file and winget's catalogue still has the old hash
                    line("winget: hash; ...".into());
                    from_publisher(id, stop, line)?
                }
                o => o,
            })
        })
    };
    r.unwrap_or_else(|e| if e == "cancelled" { Outcome::Cancelled } else { Outcome::Failed(e) })
}

/// Battle.net's manifest says InstallLocationRequired: without a folder winget refuses. This is the one its own installer uses.
fn location(id: &str) -> Option<String> {
    (id == "Blizzard.BattleNet").then(|| format!(r"{}\Battle.net", std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into())))
}

fn installer_result(code: Option<i32>) -> Outcome {
    match code {
        Some(0) => Outcome::Ok,
        Some(3010 | 1641) => Outcome::Reboot,
        Some(1638) => Outcome::Installed,
        Some(1618) => outcome(0x8A15_0102_u32 as i32, ""),
        Some(112) => outcome(0x8A15_0105_u32 as i32, ""),
        c => Outcome::Failed(format!("{}", c.unwrap_or(-1))),
    }
}

fn launch(mut c: std::process::Command, stop: &AtomicBool) -> Result<Outcome, String> {
    c.env_remove("__COMPAT_LAYER");
    match proc::run(c, None, SILENCE, stop, |_| {}) {
        Ok(r) => Ok(installer_result(r.code)),
        Err(proc::Stop::Cancelled) => Err("cancelled".into()),
        Err(proc::Stop::Silent(e)) => Err(format!("timeout {e}")),
        Err(proc::Stop::NotStarted(e)) => Err(e),
    }
}

fn msi(file: &std::path::Path) -> std::process::Command {
    let mut c = proc::hidden(PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\msiexec.exe"));
    c.arg("/i").arg(file).args(["/qn", "/norestart"]);
    c
}

/// Checked download of an .msi, installed silently.
pub fn install_msi(url: &str, sha256: &str, stop: &AtomicBool, line: &mut dyn FnMut(String)) -> Result<Outcome, String> {
    if !sys::elevated() {
        return Err("administrator".into());
    }
    let _busy = busy();
    let d = stage::Dir::new()?;
    let f = d.path().join("setup.msi");
    line(url.into());
    web::download(url, &f, Some(sha256), 1 << 30, stop, |_, _| {})?;
    if !web::sha256_file(&f).map_err(|e| e.to_string())?.eq_ignore_ascii_case(sha256) {
        return Err("SHA-256".into());
    }
    launch(msi(&f), stop)
}

/// (address, SHA-256) of the Windows installer in a GitHub release.
fn asset(v: &serde_json::Value) -> Option<(String, String)> {
    let a = v["assets"].as_array()?.iter().find(|a| a["name"].as_str().is_some_and(|n| n.ends_with("-windows-x64.msi")))?;
    let url = a["browser_download_url"].as_str().filter(|u| u.starts_with("https://github.com/storytold/"))?;
    let h = a["digest"].as_str()?.strip_prefix("sha256:").filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Some((url.into(), h.into()))
}

fn from_github(name: &str, stop: &AtomicBool, line: &mut dyn FnMut(String)) -> Result<Outcome, String> {
    let v = web::get_json(&format!("https://api.github.com/repos/storytold/{name}/releases/latest"))?;
    let (url, hash) = asset(&v).ok_or("no installer with a published SHA-256")?;
    install_msi(&url, &hash, stop, line)
}

#[derive(Debug, PartialEq)]
struct Shown {
    publisher: String,
    kind: String,
    url: String,
}

fn parse_show(out: &str) -> Option<Shown> {
    let get = |names: &[&str]| {
        out.lines().find_map(|l| {
            let (k, v) = l.trim().split_once(':')?;
            names.iter().any(|n| k.trim().eq_ignore_ascii_case(n)).then(|| v.trim().to_string()).filter(|v| !v.is_empty())
        })
    };
    Some(Shown {
        publisher: get(&["Publisher", "Editor", "Fornecedor"])?,
        kind: get(&["Installer Type", "Tipo de Instalador", "Tipo do Instalador"])?.to_lowercase(),
        url: get(&["Installer Url", "URL do Instalador", "Url do Instalador"]).filter(|u| public_https(u))?,
    })
}

fn public_https(u: &str) -> bool {
    let Some(h) = u.strip_prefix("https://").and_then(|r| r.split(['/', '?', '#']).next()) else { return false };
    let h = h.split(':').next().unwrap_or("").to_lowercase();
    !h.contains('@') && h.contains('.') && !h.ends_with(".local") && !h.ends_with(".internal") && h.parse::<std::net::IpAddr>().is_err()
}

fn silent(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "inno" => &["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"],
        "nullsoft" => &["/S"],
        "burn" => &["/quiet", "/norestart"],
        "msi" | "wix" => &[],
        _ => return None,
    })
}

/// Company name without case, punctuation and legal endings.
fn company(s: &str) -> String {
    let s = s.to_lowercase();
    let w: Vec<&str> = s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    const LEGAL: [&str; 22] = ["inc", "llc", "ltd", "limited", "corp", "corporation", "gmbh", "co", "company", "sa", "srl", "bv", "ab", "ag", "oy", "as", "kg", "ug", "sas", "plc", "pty", "the"];
    w.into_iter().filter(|w| !LEGAL.contains(w)).collect()
}

/// Does the certificate belong to the publisher winget names?
fn signer_matches(subject: &str, publisher: &str) -> bool {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?:^|,\s*)(?:CN|O)=(?:"((?:[^"]|"")*)"|([^,]*))"#).expect("fixed"));
    let p = company(publisher);
    p.chars().count() >= 3 && RE.captures_iter(subject).any(|c| {
        let s = company(c.get(1).or(c.get(2)).map_or("", |m| m.as_str()));
        s == p || (p.chars().count() >= 5 && s.starts_with(&p)) || (s.chars().count() >= 5 && p.starts_with(&s))
    })
}

fn from_publisher(id: &str, stop: &AtomicBool, line: &mut dyn FnMut(String)) -> Result<Outcome, String> {
    if !sys::elevated() {
        return Ok(Outcome::Hash); // without the protected folder the checked file could be swapped
    }
    let (_, out) = run(&["show", "--id", id, "--exact", "--source", "winget", AGREE[0], AGREE[1]], Duration::from_secs(120), stop, &mut |_| {})?;
    let Some((s, args)) = parse_show(&out).and_then(|s| silent(&s.kind).map(|a| (s, a))) else { return Ok(Outcome::Hash) };
    let d = stage::Dir::new()?;
    let is_msi = matches!(s.kind.as_str(), "msi" | "wix");
    let f = d.path().join(if is_msi { "setup.msi" } else { "setup.exe" });
    line(s.url.clone());
    web::download(&s.url, &f, None, 4 << 30, stop, |_, _| {})?;
    let path = f.display().to_string();
    let sig = crate::signatures(std::slice::from_ref(&path))?;
    let ok = sig.get(&path).is_some_and(|(st, who)| st == "Valid" && signer_matches(who, &s.publisher));
    if !ok {
        return Err(format!("signature: {} / {}", s.publisher, sig.get(&path).map_or("", |x| &x.1)));
    }
    line(format!("Authenticode: {}", s.publisher));
    let c = if is_msi {
        msi(&f)
    } else {
        let mut c = proc::hidden(&f);
        c.args(args);
        c
    };
    launch(c, stop)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_the_update_list_in_any_language() {
        let t = "\r   - \r   \\ \rNome               ID              Vers\u{e3}o  Dispon\u{ed}vel Origem\n------------------------------------------------------------\nMozilla Firefox (x) Mozilla.Firefox 1.0     2.0        winget\n\u{c1}udio \u{e7}            A.B             3       4          winget\n2 atualiza\u{e7}\u{f5}es dispon\u{ed}veis.\n";
        // the header decides the columns: the first row is one character too long on purpose
        assert!(table(t).is_empty());
        let t = t.replace("Mozilla Firefox (x) ", "Mozilla Firefox (x ").replace("Mozilla Firefox (x ", "Mozilla Firefox x  ");
        let l = table(&t);
        assert_eq!(l.len(), 2, "{l:?}");
        assert_eq!((l[0].id.as_str(), l[0].available.as_str(), l[1].name.as_str(), l[1].version.as_str()), ("Mozilla.Firefox", "2.0", "\u{c1}udio \u{e7}", "3"));
        assert!(table("No installed package found matching input criteria.").is_empty());
    }
    #[test]
    fn hides_progress_and_names_results() {
        assert_eq!(shown("  \r   - \r"), None);
        assert_eq!(shown("  ██████▒▒  12 MB / 20 MB"), None);
        assert_eq!(shown("x\rFound Git [Git.Git]\r").as_deref(), Some("Found Git [Git.Git]"));
        assert_eq!(outcome(-1978335189, ""), Outcome::Installed);
        assert_eq!(outcome(1, "Installer hash does not match; "), Outcome::Hash);
        assert_eq!(outcome(5, ""), Outcome::Failed("0x00000005".into()));
        assert_eq!(installer_result(Some(3010)), Outcome::Reboot);
        assert_eq!((outcome(-1978334962, ""), outcome(-1978334964, "")), (Outcome::Installed, Outcome::Cancelled));
        // another version, full disk, no network (name not resolved), refuses administrator
        for c in [-1978334963, -1978334971, 0x8007_2EE7_u32 as i32, -1978335146] {
            assert!(matches!(outcome(c, ""), Outcome::Known(..)), "{c}");
        }
        assert!(matches!(installer_result(Some(1618)), Outcome::Known(..)));
        assert!(location("Blizzard.BattleNet").unwrap().ends_with("Battle.net") && location("Valve.Steam").is_none());
    }
    #[test]
    fn what_refuses_administrator_is_tried_as_the_person() {
        for (codes, tries, end) in [(vec![0], vec![false], 0), (vec![NO_ADMIN, 0], vec![false, true], 0), (vec![NO_ADMIN, NO_ADMIN], vec![false, true], NO_ADMIN), (vec![5], vec![false], 5)] {
            let (mut said, mut as_person, mut codes) = (vec![], vec![], codes.into_iter());
            let r = twice(&mut |l| said.push(l), |person, _| {
                as_person.push(person);
                Ok((codes.next().unwrap(), String::new()))
            });
            assert_eq!((r.unwrap().0, &as_person, said.len()), (end, &tries, tries.len() - 1));
        }
        assert!(matches!(outcome(NO_ADMIN, ""), Outcome::Known(..)));
        assert!(twice(&mut |_| (), |_, _| Err("cancelled".into())).is_err());
    }
    #[test]
    fn reads_what_winget_found() {
        let v = serde_json::json!({ "Sources": [{ "Packages": [{ "PackageIdentifier": "Git.Git" }, { "x": 1 }] }, { "Packages": [{ "PackageIdentifier": "7zip.7zip" }] }, {}] });
        assert_eq!(exported(&v), ["Git.Git", "7zip.7zip"]);
        assert!(exported(&serde_json::Value::Null).is_empty());
    }
    #[test]
    fn only_known_forms_of_ids() {
        assert!(valid_id("7zip.7zip") && valid_id("9NBLGGH4NNS1") && valid_id("gh:storytold/photocraft") && valid_id("Notepad++.Notepad++"));
        assert!(!valid_id("--all") && !valid_id("a b") && !valid_id("gh:other/x") && !valid_id("gh:storytold/../x") && !valid_id(""));
        let all: serde_json::Value = serde_json::from_str(include_str!("../assets/apps.json")).unwrap();
        for c in all.as_array().unwrap() {
            for a in c["apps"].as_array().unwrap() {
                assert!(valid_id(a["id"].as_str().unwrap()), "{a}");
            }
        }
    }
    #[test]
    fn publisher_and_certificate() {
        let s = parse_show("Found X\nPublisher: Git Project\nInstaller:\n  Installer Type: inno\n  Installer Url: https://github.com/x.exe\n").unwrap();
        assert_eq!((s.publisher.as_str(), s.kind.as_str()), ("Git Project", "inno"));
        assert!(!public_https("https://10.0.0.1/a") && !public_https("http://a.com/x") && !public_https("https://x@evil.com/a"));
        assert!(signer_matches("CN=\"Valve Corp.\", O=Valve Corp., C=US", "Valve Corporation"));
        assert!(signer_matches("CN=Discord Inc., O=Discord Inc.", "Discord Inc."));
        assert!(!signer_matches("CN=Evil LLC, O=Evil LLC", "Discord Inc.") && !signer_matches("CN=A", "A") && !signer_matches("CN=Discord Inc., O=x", ""));
        let v = serde_json::json!({"assets":[{"name":"a-windows-x64.msi","browser_download_url":"https://github.com/storytold/a/x.msi","digest":format!("sha256:{}", "a".repeat(64))}]});
        assert!(asset(&v).is_some());
        assert!(asset(&serde_json::json!({"assets":[{"name":"a-windows-x64.msi","browser_download_url":"https://github.com/storytold/a/x.msi"}]})).is_none());
    }
}
