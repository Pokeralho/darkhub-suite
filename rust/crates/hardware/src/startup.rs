//! What starts with Windows. Run keys and the Startup folders are switched the way Task Manager does it
//! (StartupApproved), logon tasks through the Task Scheduler, services between automatic and manual (never disabled:
//! they can still start on demand). Every change is written down before it is made, so it can be undone.
use serde::{Deserialize, Serialize};
use windows::Win32::System::Services::{SERVICE_AUTO_START, SERVICE_DEMAND_START};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, STGM_READ};
use windows::Win32::System::TaskScheduler::{IExecAction, IRegisteredTask, ITaskFolder, ITaskService, TASK_ACTION_EXEC, TASK_ENUM_HIDDEN, TASK_TRIGGER_BOOT, TASK_TRIGGER_LOGON, TaskScheduler};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, Interface};
use winreg::enums::{KEY_READ, KEY_SET_VALUE, KEY_WOW64_64KEY, RegType};
use winreg::{RegKey, RegValue};
use crate::undo;
use dh_optimizer::win::expand;

const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Kind {
    Run,
    Folder,
    Task,
    Service,
    /// Startup task of a Store app. Only Windows switches these: they are shown, never changed.
    Store,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    /// For people: what the program calls itself, when it says.
    pub name: String,
    /// Who made it, from its own file; empty when it does not say.
    pub maker: String,
    /// What identifies it: value or file name, full path of the task, or service name.
    pub key: String,
    pub command: String,
    /// The program behind the command, with shortcuts followed.
    pub exe: String,
    /// When it was switched off (Unix ms), if Windows wrote it down.
    pub off_since: Option<i64>,
    pub enabled: bool,
    /// Applies to every user of the PC: changing it needs administrator.
    pub machine: bool,
    /// StartupApproved subkey; empty for tasks and services.
    pub sub: &'static str,
    /// Part of Windows itself.
    pub system: bool,
}

/// No value means enabled; an odd first byte means disabled, and bytes 4 to 11 say since when.
pub fn decode(b: &[u8]) -> (bool, Option<i64>) {
    if b.first().is_none_or(|x| x & 1 == 0) {
        return (true, None);
    }
    let ft = b.get(4..12).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap_or_default()));
    (false, (ft > 0).then(|| (ft / 10_000) as i64 - 11_644_473_600_000))
}

/// 12 bytes: the state, then the FILETIME of when it was switched off.
pub fn encode(enabled: bool, unix_ms: i64) -> [u8; 12] {
    let mut o = [0; 12];
    o[0] = if enabled { 2 } else { 3 };
    if !enabled {
        o[4..].copy_from_slice(&(((unix_ms + 11_644_473_600_000) * 10_000) as u64).to_le_bytes());
    }
    o
}

fn approved(machine: bool, sub: &str, name: &str) -> (bool, Option<i64>) {
    undo::key(machine, &format!(r"{APPROVED}\{sub}"), KEY_READ | KEY_WOW64_64KEY).and_then(|k| k.get_raw_value(name)).map_or((true, None), |v| decode(&v.bytes))
}

fn part_of_windows(command: &str) -> bool {
    let s = command.to_lowercase();
    [r"\windows\system32\", r"%windir%\", r"%systemroot%\", r"\windows\syswow64\", r"\windows\servicing\", r"\windows defender\", "securityhealth"].iter().any(|k| s.contains(k))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Care {
    Security,
    /// Comes with the driver of a device.
    Driver,
    System,
}
impl Item {
    /// Security software and Windows' own parts get a stronger question.
    pub fn care(&self) -> Option<Care> {
        let s = format!("{} {} {} {}", self.name, self.key, self.exe, self.maker).to_lowercase();
        // whole words: short names such as "eset" also appear inside others (OneDriveSetup)
        let word = |w: &str| s.split(|c: char| !c.is_ascii_alphanumeric()).any(|x| x == w);
        let has = |l: &[&str]| l.iter().any(|k| s.contains(k));
        if has(&["securityhealth", "windows defender", "msmpeng", "antivirus", "kaspersky", "egui.exe", "bitdefender", "malwarebytes", "norton", "sophos", "avast", "mcafee", "avira", "trend micro", "webroot", "f-secure", "withsecure", "emsisoft", "comodo", "panda security", "quick heal", "crowdstrike", "sentinelone", "zonealarm"]) || word("eset") || word("avg") || word("avgui") {
            Some(Care::Security)
        } else if has(&[r"\driverstore\", r"\system32\drivers\"]) {
            Some(Care::Driver)
        } else if has(&[r"\windows\system32\", r"%windir%\system32\", r"%systemroot%\system32\", "microsoft windows", "ctfmon", "explorer.exe"]) || self.system {
            Some(Care::System)
        } else {
            None
        }
    }
    /// Without these Windows does not work, or not safely.
    pub fn essential(&self) -> bool {
        const KEEP: &str = " rpcss dcomlaunch rpceptmapper lsm samss eventlog winmgmt plugplay power profsvc schedule themes wuauserv windefend mpssvc bfe cryptsvc trustedinstaller bits audiosrv audioendpointbuilder dhcp dnscache nlasvc netman lanmanworkstation lanmanserver sens shellhwdetection tabletinputservice usermanager gpsvc sysmain wscsvc securityhealthservice sppsvc timebrokersvc coremessagingregistrar brokerinfrastructure systemeventsbroker staterepository textinputmanagementservice camsvc keyiso vaultsvc wlansvc wcmsvc nsi ";
        self.kind == Kind::Service && KEEP.contains(&format!(" {} ", self.key.to_lowercase()))
    }
}

/// Program of a command line: the quoted path, or the shortest start that ends like a program.
fn program(command: &str) -> String {
    let c = command.trim();
    if let Some(q) = c.strip_prefix('"') {
        return q.split('"').next().unwrap_or("").into();
    }
    let low = c.to_ascii_lowercase();
    let end = [".exe", ".bat", ".cmd", ".com", ".lnk", ".vbs", ".ps1"].iter().flat_map(|e| low.match_indices(e).map(|(i, e)| i + e.len())).filter(|i| low[*i..].chars().next().is_none_or(char::is_whitespace)).min();
    end.map_or_else(|| c.split_whitespace().next().unwrap_or(""), |i| &c[..i]).into()
}
fn file_name(p: &str) -> String {
    p.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase()
}

/// Path without the drive, which the boot log may write as `\Device\HarddiskVolume3`.
fn on_disk(p: &str) -> String {
    let p = expand(p).replace('/', r"\").to_lowercase();
    let p = p.strip_prefix(r"\??\").unwrap_or(&p);
    if let Some(r) = p.strip_prefix(r"\device\harddiskvolume") {
        return r.trim_start_matches(|c: char| c.is_ascii_digit()).into();
    }
    if let Some(r) = p.strip_prefix(r"\systemroot") {
        return format!(r"\windows{r}");
    }
    if p.get(1..2) == Some(":") { p[2..].into() } else { p.into() }
}
/// Programs that run other people's code: their name and their delay say nothing about the item.
fn host(exe: &str) -> bool {
    let n = file_name(exe);
    ["svchost", "rundll32", "regsvr32", "dllhost", "taskhostw", "conhost", "cmd", "powershell", "pwsh", "wscript", "cscript", "mshta", "msiexec"].contains(&n.strip_suffix(".exe").unwrap_or(&n))
}

/// What the program calls itself and who made it, from its own file; empty when it does not say.
fn about(exe: &str) -> (Option<String>, String) {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    // Update.exe (Discord, Slack...) is the same program for all of them; a network path could take long to answer
    if host(exe) || file_name(exe) == "update.exe" || exe.starts_with(r"\\") {
        return Default::default();
    }
    let f = windows::core::HSTRING::from(expand(exe));
    unsafe {
        let n = GetFileVersionInfoSizeW(&f, None);
        let mut b = vec![0u8; n as usize];
        if n == 0 || GetFileVersionInfoW(&f, None, n, b.as_mut_ptr().cast()).is_err() {
            return Default::default();
        }
        let get = |k: &str| {
            let (mut p, mut l) = (std::ptr::null_mut(), 0u32);
            (VerQueryValueW(b.as_ptr().cast(), &windows::core::HSTRING::from(k), &mut p, &mut l).as_bool() && !p.is_null()).then_some((p, l as usize))
        };
        let Some((p, _)) = get(r"\VarFileInfo\Translation").filter(|t| t.1 >= 4) else { return Default::default() };
        let [lang, page] = p.cast::<[u16; 2]>().read_unaligned();
        let text = |k: &str| {
            let (p, l) = get(&format!(r"\StringFileInfo\{lang:04x}{page:04x}\{k}"))?;
            let s: Vec<u16> = (0..l).map(|i| p.cast::<u16>().add(i).read_unaligned()).take_while(|c| *c != 0).collect();
            Some(String::from_utf16_lossy(&s).trim().to_string()).filter(|s| !s.is_empty())
        };
        (text("FileDescription"), text("CompanyName").unwrap_or_default())
    }
}
/// Text behind "@file.dll,-123" or "@{package?ms-resource:...}"; after a ";" comes the text to use when that fails.
fn resource(s: &str) -> Option<String> {
    if !s.starts_with('@') {
        return Some(s.to_string()).filter(|s| !s.is_empty());
    }
    let mut b = [0u16; 512];
    let ok = unsafe { windows::Win32::UI::Shell::SHLoadIndirectString(&windows::core::HSTRING::from(s), &mut b, None) }.is_ok();
    let text = String::from_utf16_lossy(b.split(|c| *c == 0).next().unwrap_or(&[])).trim().to_string();
    if ok && !text.is_empty() && !text.starts_with('@') { Some(text) } else { s.split_once(';').map(|x| x.1.to_string()).filter(|s| !s.is_empty()) }
}

/// Where a shortcut points. COM must be on in this thread.
fn shortcut(file: &str) -> Option<String> {
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    unsafe {
        let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_ALL).ok()?;
        l.cast::<IPersistFile>().ok()?.Load(&windows::core::HSTRING::from(file), STGM_READ).ok()?;
        let mut b = [0u16; 1024];
        l.GetPath(&mut b, std::ptr::null_mut(), 0).ok()?;
        let s = String::from_utf16_lossy(&b).trim_end_matches('\0').to_string();
        (!s.is_empty()).then_some(s)
    }
}

struct Com;
impl Com {
    fn new() -> Self {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        Com
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

/// The items of some kinds; the services also with the ones that were moved to manual here, which Windows no longer counts as
/// automatic. An error only when the Task Scheduler could not be read.
pub fn list(kinds: &[Kind]) -> Result<Vec<Item>, String> {
    let _com = Com::new();
    let mut out = vec![];
    let has = |k| kinds.contains(&k);
    if has(Kind::Run) {
        out.extend(run());
    }
    if has(Kind::Folder) {
        out.extend(folders());
    }
    if has(Kind::Store) {
        out.extend(store());
    }
    if has(Kind::Service) {
        let off: Vec<String> = history().into_iter().filter(|h| h.kind == Kind::Service).map(|h| h.key).collect();
        out.extend(services(&off));
    }
    if has(Kind::Task) {
        out.extend(tasks().map_err(|e| e.to_string())?);
    }
    for i in &mut out {
        if i.maker.is_empty() {
            i.maker = about(&i.exe).1;
        }
    }
    Ok(out)
}
/// The parts of the page, one thread for each.
pub const PARTS: [&[Kind]; 3] = [&[Kind::Run, Kind::Folder, Kind::Store], &[Kind::Service], &[Kind::Task]];

fn run() -> Vec<Item> {
    let mut out = vec![];
    for (machine, key, sub) in [(false, r"Software\Microsoft\Windows\CurrentVersion\Run", "Run"), (true, r"Software\Microsoft\Windows\CurrentVersion\Run", "Run"), (true, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run", "Run32")] {
        let Ok(k) = undo::key(machine, key, KEY_READ | KEY_WOW64_64KEY) else { continue };
        for name in k.enum_values().flatten().map(|v| v.0).filter(|n| !n.is_empty()) {
            let command: String = k.get_value(&name).unwrap_or_default();
            let (enabled, off_since) = approved(machine, sub, &name);
            let (told, maker) = about(&program(&command));
            out.push(Item { kind: Kind::Run, enabled, off_since, system: part_of_windows(&command), name: told.unwrap_or(name.clone()), maker, exe: program(&command), command, machine, sub, key: name });
        }
    }
    out
}
fn folders() -> Vec<Item> {
    let mut out = vec![];
    for (machine, base) in [(false, "%APPDATA%"), (true, "%ProgramData%")] {
        for f in std::fs::read_dir(expand(&format!(r"{base}\Microsoft\Windows\Start Menu\Programs\Startup"))).into_iter().flatten().flatten().filter(|f| f.file_type().is_ok_and(|t| t.is_file())) {
            let name = f.file_name().to_string_lossy().into_owned();
            if !name.eq_ignore_ascii_case("desktop.ini") {
                let (enabled, off_since) = approved(machine, "StartupFolder", &name);
                let file = f.path().display().to_string();
                let exe = if name.to_lowercase().ends_with(".lnk") { shortcut(&file) } else { None }.unwrap_or(file);
                let (told, maker) = about(&exe);
                out.push(Item { kind: Kind::Folder, enabled, off_since, command: exe.clone(), name: told.unwrap_or(name.clone()), maker, exe, machine, sub: "StartupFolder", system: false, key: name });
            }
        }
    }
    out
}

/// "ms-resource:AppName" of a package, written the way `resource` reads.
fn package_text(full: &str, s: &str) -> String {
    match s.strip_prefix("ms-resource:") {
        Some(r) if r.starts_with('/') => format!("@{{{full}?{s}}}"),
        // without a place it is in the main table of the package
        Some(r) => format!("@{{{full}?ms-resource://{}/{}{r}}}", full.split('_').next().unwrap_or(""), if r.contains('/') { "" } else { "Resources/" }),
        None => s.into(),
    }
}
fn store() -> Vec<Item> {
    const MODEL: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel";
    let (Ok(data), Ok(installed)) = (undo::key(false, &format!(r"{MODEL}\SystemAppData"), KEY_READ), undo::key(false, &format!(r"{MODEL}\Repository\Packages"), KEY_READ)) else { return vec![] };
    let packages: Vec<String> = installed.enum_keys().flatten().collect();
    let mut out = vec![];
    for family in data.enum_keys().flatten() {
        // Name_Publisher here, Name_1.0.0.0_x64__Publisher there; what is not there was uninstalled
        let Some(full) = family.rsplit_once('_').and_then(|(n, id)| packages.iter().find(|p| p.starts_with(&format!("{n}_")) && p.ends_with(&format!("_{id}")))) else { continue };
        let Ok(k) = data.open_subkey(&family) else { continue };
        for task in k.enum_keys().flatten() {
            let Some(state) = k.open_subkey(&task).ok().and_then(|k| k.get_value::<u32, _>("State").ok()) else { continue };
            let name = installed.open_subkey(full).ok().and_then(|k| k.get_value::<String, _>("DisplayName").ok()).and_then(|d| resource(&package_text(full, &d))).unwrap_or_else(|| family.clone());
            // StartupTaskState: 0 off, 1 off by the user, 2 on, 3 off by policy, 4 on by policy
            out.push(Item { kind: Kind::Store, name, maker: "Microsoft Store".into(), key: format!(r"{family}\{task}"), command: task, exe: String::new(), off_since: None, enabled: matches!(state, 2 | 4), machine: false, sub: "", system: false });
        }
    }
    out
}

fn services(off: &[String]) -> Vec<Item> {
    let Ok(root) = undo::key(true, r"SYSTEM\CurrentControlSet\Services", KEY_READ) else { return vec![] };
    root.enum_keys().flatten().filter_map(|n| {
        let k = root.open_subkey_with_flags(&n, KEY_READ).ok()?;
        // 0x10 / 0x20: real services, not drivers; Start 2 = automatic, 3 = manual
        let start = k.get_value::<u32, _>("Start").ok()?;
        // 0x80: the copy each session makes of a per-user service. It refuses changes; the original is in the list too
        let kind = k.get_value::<u32, _>("Type").ok()?;
        if (start != 2 && !(start == 3 && off.contains(&n))) || kind & 0x30 == 0 || kind & 0x80 != 0 {
            return None;
        }
        let command: String = k.get_value("ImagePath").unwrap_or_default();
        let name = k.get_value::<String, _>("DisplayName").ok().and_then(|d| resource(&d)).unwrap_or_else(|| n.clone());
        let name = name.strip_suffix(&format!(" ({n})")).map(Into::into).unwrap_or(name); // "Google Updater Service (GoogleUpdaterService160.0)"
        Some(Item { kind: Kind::Service, enabled: start == 2, off_since: None, system: part_of_windows(&command), exe: program(&command), command, machine: true, sub: "", key: n, name, maker: String::new() })
    }).collect()
}

/// The two tasks of DarkHub have the account in their name: the program, and the desktop with its bar.
fn ours(task: &str) -> Option<&'static str> {
    let rest = task.strip_prefix("DarkHub Autostart")?;
    Some(if rest.starts_with(" Desk") { "DarkHub Desk" } else { "DarkHub" })
}

fn tasks() -> windows::core::Result<Vec<Item>> {
    /// `None`: it does not start with Windows.
    fn one(t: &IRegisteredTask) -> windows::core::Result<Option<Item>> {
        unsafe {
            let d = t.Definition()?;
            let tr = d.Triggers()?;
            let mut n = 0;
            tr.Count(&mut n)?;
            let at_start = (1..=n).any(|i| {
                let mut ty = Default::default();
                tr.get_Item(i).and_then(|t| t.Type(&mut ty)).is_ok() && (ty == TASK_TRIGGER_LOGON || ty == TASK_TRIGGER_BOOT)
            });
            if !at_start {
                return Ok(None);
            }
            let mut command = String::new();
            if let Ok(a) = d.Actions().and_then(|a| a.get_Item(1)) {
                let mut ty = Default::default();
                if a.Type(&mut ty).is_ok() && ty == TASK_ACTION_EXEC {
                    let e: IExecAction = a.cast()?;
                    let (mut p, mut g) = (BSTR::new(), BSTR::new());
                    e.Path(&mut p)?;
                    e.Arguments(&mut g)?;
                    command = format!("{p} {g}").trim().to_string();
                }
            }
            let path = t.Path()?.to_string();
            let name = t.Name()?.to_string();
            let (name, maker) = ours(&name).map_or_else(|| (name.clone(), String::new()), |n| (n.into(), "DarkHub".into()));
            Ok(Some(Item { kind: Kind::Task, name, enabled: t.Enabled()?.as_bool(), off_since: None, system: path.starts_with(r"\Microsoft\"), exe: program(&command), command, machine: true, sub: "", key: path, maker }))
        }
    }
    /// A task or a folder that cannot be read does not hide the others.
    fn walk(f: &ITaskFolder, out: &mut Vec<Item>) {
        unsafe {
            if let Ok(l) = f.GetTasks(TASK_ENUM_HIDDEN.0) {
                out.extend((1..=l.Count().unwrap_or(0)).filter_map(|i| l.get_Item(&VARIANT::from(i)).and_then(|t| one(&t)).ok().flatten()));
            }
            if let Ok(l) = f.GetFolders(0) {
                (1..=l.Count().unwrap_or(0)).filter_map(|i| l.get_Item(&VARIANT::from(i)).ok()).for_each(|f| walk(&f, out));
            }
        }
    }
    unsafe {
        let root = scheduler()?.GetFolder(&BSTR::from("\\"))?;
        root.GetTasks(TASK_ENUM_HIDDEN.0)?;
        let mut out = vec![];
        walk(&root, &mut out);
        Ok(out)
    }
}

unsafe fn scheduler() -> windows::core::Result<ITaskService> {
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_ALL)?;
        let e = VARIANT::default();
        s.Connect(&e, &e, &e, &e)?;
        Ok(s)
    }
}

/// One change made here, newest first in the file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// Unix ms.
    pub at: i64,
    pub kind: Kind,
    pub name: String,
    key: String,
    machine: bool,
    sub: String,
    pub from: bool,
    pub to: bool,
    /// The service was "automatic (delayed)": switching it back on restores that too.
    #[serde(default)]
    delayed: bool,
}

pub fn history() -> Vec<Change> {
    if dh_core::settings::data_dir().join("startup-history.json").exists() {
        return dh_core::settings::load("startup-history");
    }
    let old = std::fs::read(dh_core::settings::electron_dir().join("startup-history.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
    old.map(|v| from_electron(&v)).unwrap_or_default()
}

fn from_electron(v: &serde_json::Value) -> Vec<Change> {
    v.as_array().into_iter().flatten().filter_map(|e| {
        let i = &e["item"];
        let s = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
        let kind = match i["kind"].as_str()? { "run" => Kind::Run, "folder" => Kind::Folder, "task" => Kind::Task, "service" => Kind::Service, _ => return None };
        let key = i["key"].as_str()?;
        Some(Change {
            at: e["at"].as_f64()? as i64,
            kind,
            name: s(&e["name"]),
            key: if kind == Kind::Task { format!("{}{key}", s(&i["taskPath"])) } else { key.into() },
            machine: i["scope"] == "machine",
            sub: s(&i["sub"]),
            from: e["from"].as_bool()?,
            to: e["to"].as_bool()?,
            delayed: false,
        })
    }).collect()
}

impl Item {
    pub fn can_change(&self) -> bool {
        self.kind != Kind::Store && !(self.enabled && self.essential())
    }
    /// Its program on the disk, to show it in its folder.
    pub fn file(&self) -> Option<std::path::PathBuf> {
        let f = expand(&self.exe);
        (f.get(1..3) == Some(r":\")).then(|| f.into())
    }
    /// What `set` needs to find it again.
    pub fn id(&self) -> (Kind, bool, &'static str, String) {
        (self.kind, self.machine, self.sub, self.key.clone())
    }
}

#[derive(Debug, PartialEq)]
pub enum Refused {
    /// Not in the list any more.
    Gone,
    Essential,
    Failed(String),
}

/// Switches one item, after finding it again in a fresh list, and checks the result. False: it was that way already.
pub fn set(kind: Kind, machine: bool, sub: &str, key: &str, enabled: bool) -> Result<bool, Refused> {
    let find = || Ok(list(&[kind]).map_err(Refused::Failed)?.into_iter().find(|i| (i.kind, i.machine, i.sub, i.key.as_str()) == (kind, machine, sub, key)));
    let i = find()?.ok_or(Refused::Gone)?;
    if i.enabled == enabled {
        return Ok(false);
    }
    if i.essential() && !enabled {
        return Err(Refused::Essential);
    }
    let failed = |e: &dyn std::fmt::Display| Refused::Failed(e.to_string());
    let mut h = history();
    let delayed = kind == Kind::Service && match enabled {
        false => undo::key(true, &format!(r"SYSTEM\CurrentControlSet\Services\{key}"), KEY_READ).and_then(|k| k.get_value::<u32, _>("DelayedAutostart")).is_ok_and(|v| v == 1),
        true => h.iter().find(|h| h.kind == kind && h.key == key && !h.to).is_some_and(|h| h.delayed),
    };
    let old = h.clone();
    h.insert(0, Change { at: chrono::Utc::now().timestamp_millis(), kind, name: i.name.clone(), key: key.into(), machine, sub: sub.into(), from: i.enabled, to: enabled, delayed });
    h.truncate(200);
    dh_core::settings::save("startup-history", &h).map_err(|e| failed(&e))?;
    let done = match kind {
        Kind::Run | Kind::Folder => {
            let (root, path) = undo::place(machine, &format!(r"{APPROVED}\{sub}"));
            write_approved(&RegKey::predef(root), &path, key, enabled).map_err(|e| failed(&e))
        }
        Kind::Task => switch_task(key, enabled).map_err(|e| failed(&e)),
        Kind::Store => Err(Refused::Failed("ms-settings:startupapps".into())), // the page has no switch for these
        Kind::Service => crate::undo::set_start(key, if enabled { SERVICE_AUTO_START } else { SERVICE_DEMAND_START }, delayed && enabled).map_err(|e| failed(&e)),
    };
    let now = find();
    let same = matches!(&now, Ok(Some(i)) if i.enabled != enabled);
    let done = done.and_then(|()| if now?.is_some_and(|i| i.enabled == enabled) { Ok(()) } else { Err(Refused::Failed("verify".into())) });
    if done.is_err() && same {
        // nothing changed: the note about it goes too. When that cannot be told the note stays, it is the way back
        dh_core::settings::save("startup-history", &old).map_err(|e| failed(&e))?;
    }
    done.map(|()| true)
}

fn switch_task(path: &str, enabled: bool) -> windows::core::Result<()> {
    let _com = Com::new();
    let (folder, name) = path.rsplit_once('\\').unwrap_or(("", path));
    unsafe {
        let f = scheduler()?.GetFolder(&BSTR::from(if folder.is_empty() { "\\" } else { folder }))?;
        f.GetTask(&BSTR::from(name))?.SetEnabled(enabled.into())
    }
}

/// One start of Windows, measured by Windows (ms).
#[derive(Clone, Debug, PartialEq)]
pub struct Boot {
    pub at: i64,
    pub total: Option<f64>,
    /// Until the desktop is ready.
    pub desktop: Option<f64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Slow {
    at: i64,
    file: String,
    ms: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Impact {
    pub average: f64,
    pub last: f64,
    pub count: usize,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Boots {
    pub boots: Vec<Boot>,
    pub slow: Vec<Slow>,
}

impl Change {
    /// It is the one that changed this item.
    pub fn of(&self, i: &Item) -> bool {
        (self.kind, self.machine, &*self.sub, &self.key) == (i.kind, i.machine, i.sub, &i.key)
    }
}

impl Boots {
    /// The delay Windows blamed on this program. Never estimated.
    pub fn impact(&self, exe: &str) -> Option<Impact> {
        let (name, path) = (file_name(exe), on_disk(exe));
        if name.is_empty() || host(exe) {
            return None;
        }
        // with only a name in the log, Update.exe could be anyone's
        let same = |f: &str| if f.contains('\\') && path.contains('\\') { on_disk(f) == path } else { file_name(f) == name && name != "update.exe" };
        let hits: Vec<&Slow> = self.slow.iter().filter(|s| same(&s.file)).collect();
        let last = hits.first()?.ms;
        Some(Impact { last, count: hits.len(), average: hits.iter().map(|h| h.ms).sum::<f64>() / hits.len() as f64 })
    }
}

/// The log is readable by administrators only.
pub fn boots() -> Result<Boots, String> {
    const SCRIPT: &str = "$ErrorActionPreference = 'Stop'
try {
  $e = @(Get-WinEvent -LogName 'Microsoft-Windows-Diagnostics-Performance/Operational' -FilterXPath '*[System[(EventID=100 or EventID=101)]]' -MaxEvents 400 | ForEach-Object {
    $x = [xml]$_.ToXml(); $d = @{}
    foreach ($n in $x.Event.EventData.Data) { $d[$n.Name] = $n.'#text' }
    [pscustomobject]@{ id = $_.Id; time = [long](($_.TimeCreated.ToUniversalTime() - [datetime]'1970-01-01').TotalMilliseconds); data = $d }
  })
} catch { if ($_.FullyQualifiedErrorId -like 'NoMatchingEventsFound*') { $e = @() } else { throw } }
ConvertTo-Json -InputObject $e -Depth 4 -Compress";
    let s = dh_core::proc::ps(SCRIPT, std::time::Duration::from_secs(60))?;
    serde_json::from_str(&s).map(|v| parse_boots(&v)).map_err(|e| e.to_string())
}

fn parse_boots(v: &serde_json::Value) -> Boots {
    let num = |v: &serde_json::Value| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok());
    let mut b = Boots::default();
    for e in v.as_array().into_iter().flatten() {
        let (d, at) = (&e["data"], num(&e["time"]).unwrap_or(0.0) as i64);
        match num(&e["id"]).unwrap_or(0.0) as u32 {
            100 => b.boots.push(Boot { at, total: num(&d["BootTime"]), desktop: num(&d["MainPathBootTime"]) }),
            101 => {
                let file = ["Path", "FileName", "Name"].iter().find_map(|k| d[k].as_str().map(str::trim).filter(|s| !s.is_empty())).unwrap_or("");
                if let Some(ms) = num(&d["DegradationTime"]) {
                    b.slow.push(Slow { at, file: file.into(), ms });
                }
            }
            _ => {}
        }
    }
    b.boots.sort_by_key(|b| -b.at);
    b.boots.truncate(30);
    b.slow.sort_by_key(|s| -s.at);
    b
}

fn write_approved(root: &RegKey, path: &str, name: &str, enabled: bool) -> std::io::Result<()> {
    let (k, _) = root.create_subkey_with_flags(path, KEY_READ | KEY_SET_VALUE | KEY_WOW64_64KEY)?;
    k.set_raw_value(name, &RegValue { bytes: encode(enabled, chrono::Utc::now().timestamp_millis()).to_vec().into(), vtype: RegType::REG_BINARY })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    /// A PC where Windows measured these delays, and three starts.
    pub fn boots_of(slow: &[(&str, f64)]) -> Boots {
        Boots { boots: [32_400.0, 41_000.0, 29_000.0].iter().enumerate().map(|(n, t)| Boot { at: 1_790_000_000_000 - n as i64 * 86_400_000, total: Some(*t), desktop: Some(t * 0.4) }).collect(), slow: slow.iter().map(|(f, ms)| Slow { at: 0, file: f.to_string(), ms: *ms }).collect() }
    }
    #[test]
    fn same_bytes_as_task_manager() {
        assert!(decode(&[]).0 && decode(&[2, 0]).0 && decode(&[6, 0]).0 && !decode(&[3, 0]).0 && !decode(&[7]).0);
        assert_eq!(decode(&encode(false, 1_700_000_000_123)), (false, Some(1_700_000_000_123)));
        assert_eq!(encode(true, 0), [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        // 1970-01-01 as FILETIME = 0x019DB1DED53E8000
        assert_eq!(encode(false, 0), [3, 0, 0, 0, 0x00, 0x80, 0x3E, 0xD5, 0xDE, 0xB1, 0x9D, 0x01]);
    }
    /// Writes in a key of its own, never in the real one.
    #[test]
    fn writes_and_reads_back() {
        let root = RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
        let path = format!(r"Software\DarkHubNativeTest{}", std::process::id());
        for on in [false, true] {
            write_approved(&root, &path, "App", on).unwrap();
            let v = root.open_subkey(&path).unwrap().get_raw_value("App").unwrap();
            assert_eq!((v.bytes.len(), decode(&v.bytes).0), (12, on));
        }
        root.delete_subkey_all(&path).unwrap();
    }
    fn item(name: &str, exe: &str) -> Item {
        Item { kind: Kind::Run, name: name.into(), maker: String::new(), key: name.into(), command: exe.into(), exe: exe.into(), off_since: None, enabled: true, machine: false, sub: "Run", system: false }
    }
    #[test]
    fn the_two_tasks_of_darkhub_are_told_apart() {
        assert_eq!(["DarkHub Autostart S-1-5-21-1", "DarkHub Autostart Desk S-1-5-21-1", "Updater"].map(ours), [Some("DarkHub"), Some("DarkHub Desk"), None]);
    }
    #[test]
    fn what_needs_care() {
        assert_eq!(item("OneDriveSetup", r"C:\Users\x\OneDrive.exe").care(), None, "eset is inside the name, not a word");
        assert_eq!(item("ESET", "egui.exe").care(), Some(Care::Security));
        assert_eq!(["ESET Updater", "AVG"].map(|n| item(n, r"C:\x\a.exe").care()), [Some(Care::Security); 2]);
        assert_eq!(item("AVG", r"C:\AVG\avgui.exe").care(), Some(Care::Security));
        assert_eq!(item("x", r"C:\Windows\System32\x.exe").care(), Some(Care::System));
        assert_eq!(item("Sound", r"C:\Windows\System32\DriverStore\FileRepository\r.inf_amd64_1\RtkAudUService64.exe").care(), Some(Care::Driver));
        // the name says nothing, the maker does
        for (name, maker) in [("PSANHost", "Panda Security, S.L."), ("uiWinMgr", "Trend Micro Inc."), ("ModuleCoreService", "McAfee, LLC")] {
            assert_eq!(Item { maker: maker.into(), ..item(name, r"C:\x\a.exe") }.care(), Some(Care::Security), "{name}");
        }
        assert_eq!(Item { maker: "Pandasoft".into(), ..item("Game", r"C:\x\a.exe") }.care(), None);
        let mut s = item("RpcSs", "svchost");
        assert!(!s.essential());
        s.kind = Kind::Service;
        assert!(s.essential() && !s.can_change());
        s.key = "Rpc".into();
        assert!(!s.essential());
    }
    #[test]
    fn programs_in_commands() {
        for (c, p) in [(r#""C:\a b\x.exe" -s"#, r"C:\a b\x.exe"), (r"C:\a b\x.exe -s y.exe", r"C:\a b\x.exe"), ("rundll32 a.dll,b", "rundll32"), ("", ""), (r"C:\x.exe.old\ação.EXE", r"C:\x.exe.old\ação.EXE")] {
            assert_eq!(program(c), p);
        }
    }
    #[test]
    fn boot_log() {
        let v = serde_json::json!([
            { "id": 101, "time": 1000, "data": { "Name": "Discord.exe", "Path": r"\Device\HarddiskVolume3\Discord\Discord.exe", "DegradationTime": "1500" } },
            { "id": 101, "time": 900, "data": { "Path": r"C:\Slack\Update.exe", "DegradationTime": "700" } },
            { "id": 101, "time": 800, "data": { "Name": "Update.exe", "DegradationTime": "9000" } },
            { "id": 101, "time": 700, "data": { "Path": r"C:\Windows\System32\svchost.exe", "DegradationTime": "9000" } },
            { "id": 101, "time": 3000, "data": { "Name": "Discord.exe", "DegradationTime": "2500" } },
            { "id": 101, "time": 4000, "data": { "Name": "no time" } },
            { "id": 100, "time": 1000, "data": { "BootTime": "30000", "MainPathBootTime": "12000" } },
            { "id": 100, "time": 2000, "data": { "BootTime": "20000" } }]);
        let b = parse_boots(&v);
        assert_eq!(b.boots[0], Boot { at: 2000, total: Some(20000.0), desktop: None });
        assert_eq!(b.impact(r"C:\Discord\discord.EXE"), Some(Impact { average: 2000.0, last: 2500.0, count: 2 }));
        assert_eq!(b.impact(r"D:\other\Discord.exe").map(|i| i.count), Some(1), "only the entry without a path");
        assert_eq!(b.impact(r"C:\Slack\Update.exe").map(|i| i.last), Some(700.0));
        assert_eq!((b.impact(r"C:\Discord\Update.exe"), b.impact(r"%SystemRoot%\System32\svchost.exe")), (None, None));
        assert_eq!((b.impact("x.exe"), b.impact("")), (None, None));
        assert_eq!(parse_boots(&serde_json::json!([])), Boots::default());
    }
    #[test]
    fn old_history() {
        let v = serde_json::json!([{ "at": 5, "name": "Up", "from": true, "to": false, "item": { "kind": "task", "key": "Up", "taskPath": "\\X\\", "scope": "machine", "sub": null } }, { "item": {} }]);
        assert_eq!(from_electron(&v), [Change { at: 5, kind: Kind::Task, name: "Up".into(), key: r"\X\Up".into(), machine: true, sub: String::new(), from: true, to: false, delayed: false }]);
    }
    #[test]
    fn names_and_paths() {
        assert_eq!(expand("%no such%a%"), "%no such%a%");
        assert_eq!(on_disk(r"%SystemRoot%\x.exe"), on_disk(r"\SystemRoot\X.exe"));
        assert_eq!(on_disk(r"\Device\HarddiskVolume12\a\B.exe"), on_disk(r"C:\A\b.exe"));
        assert_eq!((resource("Plain"), resource(""), resource("@no such.dll,-1;Fallback")), (Some("Plain".into()), None, Some("Fallback".into())));
        assert_eq!(package_text("A.B_1_x64__c", "ms-resource:Name"), "@{A.B_1_x64__c?ms-resource://A.B/Resources/Name}");
        assert_eq!(package_text("A.B_1_x64__c", "Plain"), "Plain");
        let (name, maker) = about(r"%SystemRoot%\explorer.exe");
        assert!(name.is_some() && maker.contains("Microsoft"));
        assert_eq!((about(r"C:\Windows\System32\rundll32.exe"), about(r"C:\no such.exe")), Default::default());
    }
    #[test]
    fn refuses_what_is_not_listed() {
        assert_eq!(set(Kind::Task, true, "", r"\no such task", false), Err(Refused::Gone));
    }
    #[test]
    fn lists_this_pc() {
        let l = PARTS.map(|k| {
            let t = std::time::Instant::now();
            let l = list(k).unwrap();
            println!("{k:?}: {:?}", t.elapsed());
            l
        }).concat();
        for k in [Kind::Run, Kind::Folder, Kind::Task, Kind::Service, Kind::Store] {
            println!("{k:?}: {}", l.iter().filter(|i| i.kind == k).count());
        }
        for i in l.iter().filter(|i| i.kind != Kind::Task) {
            println!("  {:?} {} = {} by {} on {} {:?}", i.kind, i.key, i.name, i.maker, i.enabled, i.care());
        }
        let bfe = l.iter().find(|i| i.key == "BFE").expect("the firewall engine is always automatic");
        assert!(bfe.name != "BFE" && !bfe.name.starts_with('@'), "{}", bfe.name);
        // the copies per session end in _ and a hexadecimal number
        assert!(!l.iter().any(|i| i.kind == Kind::Service && undo::key(true, &format!(r"SYSTEM\CurrentControlSet\Services\{}", i.key), KEY_READ).and_then(|k| k.get_value::<u32, _>("Type")).is_ok_and(|t| t & 0x80 != 0)));
        assert!(l.iter().any(|i| i.kind == Kind::Service));
        assert!(l.iter().any(|i| i.kind == Kind::Task && i.key.starts_with('\\')));
    }

    /// One item of each kind off and on, compared with what Windows itself answers.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_startup() {
        dh_core::sys::only_in_vm();
        let ask = |s: &str| dh_core::proc::ps(s, std::time::Duration::from_secs(60)).unwrap_or_else(|e| format!("ERR {e}")).trim().to_string();
        println!("{}", ask(r#"
$r='Software\Microsoft\Windows\CurrentVersion\Run'
sp HKCU:\$r DhTestUser 'C:\Windows\System32\notepad.exe /user'; sp HKLM:\$r DhTestAll '"C:\Program Files\x y\a.exe" -q'; sp HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run DhTest32 'C:\a.exe'
$w=New-Object -ComObject WScript.Shell; $l=$w.CreateShortcut((Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Startup\DhTest.lnk')); $l.TargetPath='C:\Windows\System32\calc.exe'; $l.Save()
schtasks /create /f /tn '\DhTest\T1' /tr 'notepad.exe' /sc onlogon | Out-Null
sc.exe delete DhTestSvc | Out-Null; sc.exe create DhTestSvc binPath= 'C:\Windows\System32\svchost.exe -k none' start= delayed-auto | Out-Null
'ready'"#));
        let l = PARTS.map(|k| list(k).unwrap()).concat();
        let find = |n: &str| l.iter().find(|i| i.key.rsplit('\\').next() == Some(n)).unwrap_or_else(|| panic!("{n}"));
        let approved = |hive: &str, sub: &str, n: &str| format!(r"(gp '{hive}:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{sub}').'{n}'[0]");
        for (n, look, on, off) in [
            ("DhTestUser", approved("HKCU", "Run", "DhTestUser"), "2", "3"),
            ("DhTestAll", approved("HKLM", "Run", "DhTestAll"), "2", "3"),
            ("DhTest32", approved("HKLM", "Run32", "DhTest32"), "2", "3"),
            ("DhTest.lnk", approved("HKCU", "StartupFolder", "DhTest.lnk"), "2", "3"),
            ("T1", r"(Get-ScheduledTask -TaskPath '\DhTest\' -TaskName T1).State".into(), "Ready", "Disabled"),
            ("DhTestSvc", "$s=gp HKLM:\\SYSTEM\\CurrentControlSet\\Services\\DhTestSvc; \"$($s.Start) $($s.DelayedAutostart)\"".into(), "2 1", "3 1"),
        ] {
            let i = find(n);
            assert!(i.enabled, "{i:?}");
            println!("{n} {:?} exe {} -> {}", i.kind, i.exe, ask(&look));
            set(i.kind, i.machine, i.sub, &i.key, false).unwrap();
            assert_eq!(ask(&look), off, "{n}");
            assert!(history()[0].of(i) && history()[0].from);
            assert_eq!(set(i.kind, i.machine, i.sub, &i.key, true), Ok(true));
            assert_eq!(ask(&look), on, "{n}");
            assert_eq!(set(i.kind, i.machine, i.sub, &i.key, true), Ok(false), "{n}: already on");
        }
        let e = l.iter().find(|i| i.essential()).unwrap();
        assert_eq!(set(e.kind, e.machine, e.sub, &e.key, false), Err(Refused::Essential));
        println!("{:?}", boots().map(|b| (b.boots.first().cloned(), b.slow.len())));
        ask(r"$r='Software\Microsoft\Windows\CurrentVersion\Run'; rp HKCU:\$r DhTestUser; rp HKLM:\$r DhTestAll; rp HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run DhTest32; del (Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Startup\DhTest.lnk'); schtasks /delete /f /tn '\DhTest\T1'; sc.exe delete DhTestSvc");
    }
}
