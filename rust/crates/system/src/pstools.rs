//! The tool list of the PowerShell page: checking what the user typed, running each tool, and exporting the result.
use crate::Live;
use dh_core::proc;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

#[derive(Deserialize, Clone)]
pub struct Choice {
    pub value: String,
    pub label: String,
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Param {
    pub key: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub default: Value,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub options: Vec<Choice>,
    pub min: Option<i64>,
    pub max: Option<i64>,
    pub max_length: Option<usize>,
    #[serde(default)]
    pub required: bool,
}
#[derive(Deserialize, Clone)]
pub struct When {
    pub key: String,
    pub equals: Value,
}
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Tool {
    pub id: String,
    pub category: String,
    pub name: String,
    pub desc: String,
    #[serde(default)]
    pub params: Vec<Param>,
    #[serde(default)]
    pub admin: bool,
    pub mutating_when: Option<When>,
    #[serde(default)]
    hidden: bool,
}
#[derive(Deserialize)]
struct Schema {
    tools: Vec<Tool>,
}

pub static TOOLS: LazyLock<Vec<Tool>> = LazyLock::new(|| {
    let s: Schema = serde_json::from_str(include_str!("../assets/pstools.json")).expect("checked by the tests");
    s.tools.into_iter().filter(|t| !t.hidden).collect()
});

pub type Values = BTreeMap<String, Value>;

impl Tool {
    pub fn defaults(&self) -> Values {
        self.params.iter().map(|p| (p.key.clone(), p.default.clone())).collect()
    }
    pub fn changes(&self, v: &Values) -> bool {
        self.mutating_when.as_ref().is_some_and(|w| v.get(&w.key) == Some(&w.equals))
    }
}

/// Names of the fields that cannot be used, with why ("required", "range", "option", "path", "chars").
pub fn check(t: &Tool, v: &Values) -> Vec<(String, &'static str)> {
    t.params.iter().filter_map(|p| {
        let x = v.get(&p.key).unwrap_or(&p.default);
        let bad = match p.kind.as_str() {
            "bool" => (!x.is_boolean()).then_some("option"),
            "number" => x.as_i64().is_none_or(|n| p.min.is_some_and(|m| n < m) || p.max.is_some_and(|m| n > m)).then_some("range"),
            "select" => (!p.options.iter().any(|o| Some(o.value.as_str()) == x.as_str())).then_some("option"),
            kind => {
                let s = x.as_str().unwrap_or("").trim();
                if s.is_empty() {
                    p.required.then_some("required")
                } else if s.chars().any(char::is_control) || s.chars().count() > p.max_length.unwrap_or(400) {
                    Some("chars")
                } else if (kind == "folder" || kind == "savePath") && s != "%TEMP%" && !plain_path(s) {
                    Some("path")
                } else {
                    None
                }
            }
        };
        bad.map(|b| (p.key.clone(), b))
    }).collect()
}

/// `X:\folder`, without the parts that make a path mean something else.
fn plain_path(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/') && !s[2..].contains([':', '*', '?', '"', '<', '>', '|']) && !s.split(['\\', '/']).any(|p| p == "..")
}

/// Why old files of this folder cannot be cleaned: "system" or "onedrive".
pub fn cleaning_refused(dir: &Path) -> Option<&'static str> {
    let low = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase().replace('/', "\\").trim_end_matches('\\'));
    let d = low(&std::fs::canonicalize(dir).map(|p| PathBuf::from(p.to_string_lossy().trim_start_matches(r"\\?\"))).unwrap_or_else(|_| dir.into()));
    let var = |k: &str| std::env::var_os(k).map(|v| low(Path::new(&v)));
    let trees = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)"];
    let home = var("USERPROFILE").unwrap_or_default();
    let mut whole: Vec<PathBuf> = ["USERPROFILE", "PUBLIC", "ProgramData", "APPDATA", "LOCALAPPDATA"].iter().filter_map(|k| var(k)).collect();
    whole.extend([home.join("documents"), home.join("desktop")]);
    // the ones that were moved to another drive too; in Downloads old files are what the person wants out
    let loads = crate::realtime::downloads().map(|p| low(Path::new(&p)));
    whole.extend(crate::realtime::personal().iter().map(|p| low(p)).filter_map(|p| if Some(&p) == loads.as_ref() { p.parent().map(Into::into) } else { Some(p) }));
    let temp = var("SystemRoot").map(|r| r.join("temp"));
    if d.components().count() <= 2 && d.parent().is_none_or(|p| p.as_os_str().is_empty()) || trees.iter().filter_map(|k| var(k)).any(|t| (d.starts_with(&t) && Some(&d) != temp.as_ref()) || t.starts_with(&d)) || whole.iter().any(|w| w.starts_with(&d)) {
        return Some("system");
    }
    // deleting there also deletes in the cloud and on every PC
    let cloud = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().filter_map(|k| var(k)).any(|o| !o.as_os_str().is_empty() && (d.starts_with(&o) || o.starts_with(&d)));
    cloud.then_some("onedrive")
}

/// Where Windows puts what is deleted from this folder: (the folder's real path, the root of its drive, the largest
/// file the bin takes). None: there is no bin there, or it is off, and Windows would delete for good.
fn recycle_bin(dir: &Path) -> Option<(String, String, u64)> {
    use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW};
    use windows::core::{HSTRING, PCWSTR};
    use winreg::{RegKey, enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE}};
    let real = std::fs::canonicalize(dir).ok()?.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    let (mut root, mut guid, mut total) = ([0u16; 1024], [0u16; 64], 0);
    // SAFETY: every buffer is local and passed with its length.
    let kind = unsafe {
        GetVolumePathNameW(&HSTRING::from(&*real), &mut root).ok()?;
        let root = PCWSTR(root.as_ptr());
        GetDiskFreeSpaceExW(root, None, Some(&mut total), None).ok()?;
        let _ = GetVolumeNameForVolumeMountPointW(root, &mut guid); // a network drive has none
        GetDriveTypeW(root)
    };
    let text = |b: &[u16]| String::from_utf16_lossy(b.split(|c| *c == 0).next().unwrap_or_default());
    let guid = text(&guid);
    let key = guid.find('{').zip(guid.find('}')).and_then(|(a, b)| RegKey::predef(HKEY_CURRENT_USER).open_subkey(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{}", &guid[a..=b])).ok());
    let get = |n: &str| key.as_ref().and_then(|k| k.get_value::<u32, _>(n).ok());
    let policy = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().any(|h| RegKey::predef(h).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer").and_then(|k| k.get_value::<u32, _>("NoRecycleFiles")).is_ok_and(|v| v == 1));
    let max = get("MaxCapacity").map_or(total / 20, |m| u64::from(m) << 20); // Windows' own default is about 5%
    (kind == 3 && !policy && get("NukeOnDelete") != Some(1) && max > 0).then(|| (real, text(&root), max))
}

/// Codes of this file in words, and the ones of the whole crate.
pub fn explain(t: &dh_core::i18n::I18n, e: &str) -> String {
    match e {
        "no-bin" => t.tx("Esta pasta fica num lugar sem Lixeira (pendrive, rede) ou com a Lixeira desligada. Os arquivos seriam apagados para sempre, então o DarkHub não limpa aqui.", "This folder is in a place without a Recycle Bin (USB drive, network) or with the bin turned off. The files would be deleted for good, so DarkHub does not clean here.").into(),
        _ => crate::explain(t, e),
    }
}

pub enum Out {
    Table(Vec<Map<String, Value>>),
    Text,
    File(PathBuf),
}

fn system32(exe: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32").join(exe)
}

/// A console program with its output line by line; the exit code decides.
fn console(mut c: std::process::Command, live: &Live, ok: &[i32]) -> Result<(), String> {
    c.env_remove("__COMPAT_LAYER");
    match proc::run(c, None, Duration::from_secs(3 * 3600), &live.stop, |l| if let Some(l) = crate::winget::shown(&l) { live.line(l) }) {
        Ok(r) if r.code.is_some_and(|c| ok.contains(&c)) => Ok(()),
        Ok(r) => Err(format!("{} {}", r.code.unwrap_or(-1), r.stderr.trim())),
        Err(proc::Stop::Cancelled) => Err("cancelled".into()),
        Err(proc::Stop::Silent(e) | proc::Stop::NotStarted(e)) => Err(e),
    }
}

pub fn run(t: &Tool, v: &Values, live: &Live) -> Result<Out, String> {
    if let Some((k, e)) = check(t, v).first() {
        return Err(format!("{k}: {e}"));
    }
    let _busy = t.changes(v).then(|| proc::Busy::new("uma ferramenta do PowerShell que altera o Windows", "a PowerShell tool that changes Windows"));
    if t.admin && !dh_core::sys::elevated() {
        return Err("administrator".into());
    }
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let mut vars: Map<String, Value> = v.iter().map(|(k, x)| (k.clone(), x.as_str().map_or(x.clone(), |s| Value::String(s.trim().into())))).collect();
    let mut names = vec!["prelude"];
    if v.contains_key("folder") {
        let f = if s("folder") == "%TEMP%" { std::env::temp_dir().display().to_string().trim_end_matches('\\').to_string() } else { s("folder") };
        if !Path::new(&f).is_dir() {
            return Err("no-folder".into());
        }
        if let Some(e) = cleaning_refused(Path::new(&f)).filter(|_| t.id == "cleanOldFiles" && s("folder") != "%TEMP%") {
            return Err(e.into());
        }
        let f = if t.id == "cleanOldFiles" {
            let (real, root, max) = recycle_bin(Path::new(&f)).ok_or("no-bin")?;
            vars.insert("binRoot".into(), root.into());
            vars.insert("binMax".into(), max.into());
            real
        } else {
            f
        };
        vars.insert("folder".into(), f.into());
        vars.entry("depth").or_insert(json!(0));
        names.push("scan");
    }
    match t.id.as_str() {
        "wingetUpgrades" => {
            let l = crate::winget::list(v.get("includeUnknown") == Some(&json!(true)), &live.stop)?;
            return Ok(Out::Table(l.into_iter().map(|u| [("Name", u.name), ("Id", u.id), ("Version", u.version), ("Available", u.available)].into_iter().map(|(k, v)| (k.to_string(), Value::String(v))).collect()).collect()));
        }
        "wifiProfiles" => return Ok(Out::Table(crate::wifi::profiles()?)),
        "sfc" => {
            // sfc writes UTF-16 when its output is not a console
            let arg = if s("mode") == "scannow" { "/scannow" } else { "/verifyonly" };
            let code = format!("[Console]::OutputEncoding=[Text.Encoding]::Unicode;$o=[Console]::OpenStandardOutput();& $env:SystemRoot\\System32\\sfc.exe {arg}|%{{$b=[Text.Encoding]::UTF8.GetBytes([string]$_+\"`n\");$o.Write($b,0,$b.Length);$o.Flush()}};exit $LASTEXITCODE");
            let mut c = proc::powershell();
            c.args(["-Command", &code]);
            return console(c, live, &[0, 1]).map(|()| Out::Text);
        }
        "dism" => {
            let mut c = proc::hidden(system32("Dism.exe"));
            c.args(["/Online", "/English", "/Cleanup-Image", match s("mode").as_str() { "restore" => "/RestoreHealth", "scan" => "/ScanHealth", _ => "/CheckHealth" }]);
            return console(c, live, &[0, 3010]).map(|()| Out::Text);
        }
        "batteryReport" | "energyReport" => {
            let to = PathBuf::from(s("outputPath"));
            let mut c = proc::hidden(system32("powercfg.exe"));
            c.arg(if t.id == "batteryReport" { "/batteryreport" } else { "/energy" }).arg("/output").arg(&to);
            if t.id == "energyReport" {
                c.arg("/duration").arg(v.get("duration").and_then(Value::as_i64).unwrap_or(60).to_string());
            }
            let before = to.metadata().and_then(|m| m.modified()).ok();
            console(c, live, &[0, 1])?;
            // /energy ends with 1 when it found problems: the new file is the proof
            return if to.is_file() && to.metadata().and_then(|m| m.modified()).ok() != before { Ok(Out::File(to)) } else { Err(live.last_line()) };
        }
        id => names.push(id),
    }
    if t.id == "eventLog" || t.id == "updateHistory" || t.id == "services" {
        names.retain(|n| *n != "scan");
    }
    let mut out = String::new();
    // these say nothing until the end, and a whole drive takes a while: the user has a button to stop
    proc::ps_lines(&crate::script(&names, &Value::Object(vars)), Duration::from_secs(3 * 3600), &live.stop, |l| out += &l)?;
    let out = out.trim().trim_start_matches('\u{feff}');
    let o: Value = if out.is_empty() { Value::Null } else { serde_json::from_str(out).map_err(|e| format!("{e}: {}", out.chars().take(200).collect::<String>()))? };
    Ok(Out::Table(crate::list(&o).into_iter().filter_map(|r| match r {
        Value::Object(m) => Some(m),
        _ => None,
    }).collect()))
}

pub fn cell(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        o => o.to_string(),
    }
}

fn columns(rows: &[Map<String, Value>]) -> Vec<&String> {
    let mut c: Vec<&String> = vec![];
    for k in rows.iter().flat_map(|r| r.keys()) {
        if !c.contains(&k) {
            c.push(k);
        }
    }
    c
}

pub fn csv(rows: &[Map<String, Value>]) -> String {
    let q = |v: String, text: bool| {
        // a spreadsheet would run a text that starts like a formula
        let v = if text && v.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{v}") } else { v };
        if v.contains([',', '"', '\n', '\r', ';']) { format!("\"{}\"", v.replace('"', "\"\"")) } else { v }
    };
    let cols = columns(rows);
    let mut o = format!("\u{feff}{}\r\n", cols.iter().map(|c| q(c.to_string(), true)).collect::<Vec<_>>().join(","));
    for r in rows {
        o += &cols.iter().map(|c| r.get(*c).map_or(String::new(), |v| q(cell(v), v.is_string()))).collect::<Vec<_>>().join(",");
        o += "\r\n";
    }
    o
}

pub fn plain(rows: &[Map<String, Value>]) -> String {
    let cols = columns(rows);
    let w: Vec<usize> = cols.iter().map(|c| rows.iter().map(|r| r.get(*c).map_or(0, |v| cell(v).chars().count())).max().unwrap_or(0).max(c.chars().count())).collect();
    let line = |f: &dyn Fn(usize) -> String| (0..cols.len()).map(|i| format!("{:<w$}", f(i), w = w[i])).collect::<Vec<_>>().join("  ").trim_end().to_string() + "\r\n";
    let mut o = line(&|i| cols[i].to_string());
    for r in rows {
        o += &line(&|i| r.get(cols[i]).map_or(String::new(), cell));
    }
    o
}

// ---------- the user's own scripts

/// Runs a script the user wrote, with their rights or with the ones of DarkHub, and shows everything it prints. The text
/// goes through stdin, never a file.
pub fn custom(script: &str, pwsh: Option<&Path>, admin: bool, live: &Live) -> Result<i32, String> {
    let _busy = proc::Busy::new("um script do PowerShell", "a PowerShell script");
    let exe: PathBuf = pwsh.map_or_else(|| system32(r"WindowsPowerShell\v1.0\powershell.exe"), Into::into);
    let mut c = if admin { proc::hidden(exe) } else { proc::for_user(exe) };
    c.args([
        "-NoLogo", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command",
        "$ProgressPreference='SilentlyContinue';[Console]::OutputEncoding=New-Object Text.UTF8Encoding $false;$r=New-Object IO.StreamReader([Console]::OpenStandardInput(),[Text.Encoding]::UTF8);$s=$r.ReadToEnd();$global:LASTEXITCODE=0;try{& ([ScriptBlock]::Create($s)) *>&1|Out-String -Stream -Width 220|%{[Console]::Out.WriteLine($_);[Console]::Out.Flush()}}catch{[Console]::Out.WriteLine('ERROR: '+$_.Exception.Message);exit 1};exit $LASTEXITCODE",
    ]);
    match proc::run(c, Some(script.into()), Duration::from_secs(3 * 3600), &live.stop, |l| live.line(l.trim_end())) {
        Ok(r) => {
            r.stderr.lines().for_each(|l| live.line(l));
            Ok(r.code.unwrap_or(-1))
        }
        Err(proc::Stop::Cancelled) => Err("cancelled".into()),
        Err(proc::Stop::Silent(e) | proc::Stop::NotStarted(e)) => Err(e),
    }
}

/// The policy that counts: the first that is set, in the order Windows uses.
pub fn effective(l: &[(String, String)]) -> String {
    ["MachinePolicy", "UserPolicy", "Process", "CurrentUser", "LocalMachine"].iter().filter_map(|s| l.iter().find(|x| x.0 == *s)).map(|x| x.1.clone()).find(|p| p != "Undefined").unwrap_or_else(|| "Restricted".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tool(id: &str) -> &'static Tool {
        TOOLS.iter().find(|t| t.id == id).unwrap()
    }
    fn live() -> Live {
        Live { ctx: eframe::egui::Context::default(), text: Default::default(), stop: Default::default() }
    }
    #[test]
    fn checks_what_was_typed() {
        for t in TOOLS.iter().filter(|t| !t.params.iter().any(|p| p.required && p.default == "")) {
            assert!(check(t, &t.defaults()).is_empty(), "{}", t.id);
        }
        let t = tool("largeFiles");
        let mut v = t.defaults();
        assert_eq!(check(t, &v), [("folder".to_string(), "required")]);
        v.insert("folder".into(), json!("C:\\a\\..\\b"));
        v.insert("top".into(), json!(0));
        assert_eq!(check(t, &v).len(), 2);
        v.insert("folder".into(), json!("C:\\ok"));
        v.insert("top".into(), json!(5));
        assert!(check(t, &v).is_empty());
        let c = tool("cleanOldFiles");
        let mut v = c.defaults();
        assert!(!c.changes(&v));
        v.insert("dryRun".into(), json!(false));
        assert!(c.changes(&v));
    }
    #[test]
    fn important_folders_are_never_cleaned() {
        for d in ["C:\\", "C:\\Windows\\System32", "C:\\Users", "c:\\program files\\x"] {
            assert_eq!(cleaning_refused(Path::new(d)), Some("system"), "{d}");
        }
        assert!(cleaning_refused(Path::new(&std::env::var("USERPROFILE").unwrap())).is_some());
        assert_eq!(cleaning_refused(&std::env::temp_dir().join("some folder")), None);
        assert_eq!(cleaning_refused(Path::new("D:\\some folder")), None);
    }
    #[test]
    fn every_reading_tool_works_on_this_pc() {
        let l = live();
        for id in ["sysinfo", "startupItems", "scheduledTasks", "services", "eventLog", "envVars", "installedApps", "diskHealth", "openPorts", "updateHistory"] {
            let t = tool(id);
            match run(t, &t.defaults(), &l) {
                Ok(Out::Table(r)) => assert!(!r.is_empty() || id == "eventLog" || id == "updateHistory", "{id}"),
                Err(e) => panic!("{id}: {e}"),
                _ => panic!("{id}"),
            }
        }
    }
    #[test]
    fn file_tools_on_a_test_folder() {
        let d = std::env::temp_dir().join(format!("dh-ps [x]'{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("a.bin"), vec![7u8; 3 << 20]).unwrap();
        std::fs::write(d.join("sub").join("b.bin"), vec![7u8; 3 << 20]).unwrap();
        std::fs::write(d.join("c.txt"), "x").unwrap();
        let go = |id: &str, set: &[(&str, Value)]| {
            let t = tool(id);
            let mut v = t.defaults();
            v.insert("folder".into(), json!(d.display().to_string()));
            v.extend(set.iter().map(|(k, x)| (k.to_string(), x.clone())));
            match run(t, &v, &live()).unwrap_or_else(|e| panic!("{id}: {e}")) {
                Out::Table(r) => r,
                _ => panic!(),
            }
        };
        assert_eq!(go("largeFiles", &[("minSizeMB", json!(1))]).len(), 2);
        assert_eq!(go("largeFiles", &[("minSizeMB", json!(1)), ("exclude", json!("sub"))]).len(), 1);
        assert_eq!(go("duplicates", &[]).len(), 2);
        // the preview deletes nothing; files of today are not old
        assert_eq!(go("cleanOldFiles", &[]).len(), 0);
        assert!(d.join("a.bin").exists());
        // the preview already leaves out what the bin would not take, and what is only linked here
        let old = std::fs::File::options().write(true).open(d.join("c.txt")).unwrap();
        old.set_modified(std::time::SystemTime::now() - Duration::from_secs(400 * 86400)).unwrap();
        drop(old);
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(d.join("link")).arg(&d).output().unwrap().status.success());
        let r = go("cleanOldFiles", &[]);
        std::fs::remove_dir(d.join("link")).unwrap();
        let here: Vec<_> = r.iter().filter(|r| !cell(&r["Path"]).contains("link")).collect();
        assert!(here.len() == 1 && here[0]["Action"] == "Preview" && r.iter().all(|r| r["Action"] == if cell(&r["Path"]).contains("link") { "Skipped" } else { "Preview" }), "{r:?}");
        let (real, root, max) = recycle_bin(&d).unwrap();
        assert!(real.starts_with(&root) && max > 0);
        assert!(recycle_bin(Path::new(r"\\localhost\none")).is_none());
        let l = live();
        l.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(run(tool("services"), &tool("services").defaults(), &l).err(), Some("cancelled".into()));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn exports() {
        let r: Vec<Map<String, Value>> = vec![json!({ "a": "=1+1", "b": -5 }).as_object().unwrap().clone(), json!({ "a": "x,\"y\"" }).as_object().unwrap().clone()];
        assert_eq!(csv(&r), "\u{feff}a,b\r\n'=1+1,-5\r\n\"x,\"\"y\"\"\",\r\n");
        assert!(plain(&r).starts_with("a      b\r\n=1+1   -5\r\n"));
    }
    #[test]
    fn own_script_shows_everything_and_can_be_stopped() {
        let l = live();
        assert_eq!(custom("Write-Output 'ação'; Write-Warning 'w'; Write-Host 'h'; cmd /c exit 3", None, false, &l), Ok(3));
        let t: Vec<String> = l.text.lock().unwrap().1.iter().cloned().collect();
        assert!(t.iter().any(|x| x == "ação") && t.iter().any(|x| x == "w") && t.iter().any(|x| x == "h"), "{t:?}");
        assert_eq!(custom("throw 'no'", None, false, &l), Ok(1));
        l.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(custom("Start-Sleep 60", None, false, &l), Err("cancelled".into()));
        let p = |s: &str, v: &str| (s.to_string(), v.to_string());
        assert_eq!(effective(&[p("LocalMachine", "RemoteSigned"), p("CurrentUser", "Undefined")]), "RemoteSigned");
        assert_eq!(effective(&[]), "Restricted");
    }
}
