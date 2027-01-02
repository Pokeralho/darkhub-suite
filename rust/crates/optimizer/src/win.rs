//! The real Windows behind the engine. Registry through the shared library of DarkHub.SysOps, the rest through Win32;
//! PowerShell only for what has no other door (optional components, reserved storage).
//!
//! Pieces: `power`, `cpu:<plan>:<setting>`, `service:<name>` ("start|delayed|run"), `task:<path>`, `bcd:<element>`, `lastaccess`, `hibernate`,
//! `deny:<file>` and `denydir:<folder>`, `reservedstorage`, `capability:<name>`, `feature:<name>`, `eee:<adapter>`,
//! `dns:<adapter>` ("auto" or the servers, and after a ";" the IPv6 ones when they are fixed too), `tcp:<setting>`, `qos:<policy>` (path of the program, "" when there is no policy).
use crate::catalog::{DISPLAY_CLASS, Facts, SERVICES};
use crate::engine::{Read, Setting, Sys, Val};
use dh_core::{proc, sys};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use sysops_core::{reg, values::{RegPath, split_key}};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SERVICE_DOES_NOT_EXIST, HLOCAL, LPARAM, LocalFree, WPARAM};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, GetIpForwardTable2, GetIpInterfaceEntry, MIB_IF_TABLE2, MIB_IPFORWARD_TABLE2, MIB_IPINTERFACE_ROW};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::AF_INET;
use windows::Win32::Security::Authorization::{ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW, SDDL_REVISION_1, SE_FILE_OBJECT};
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Power::*;
use windows::Win32::System::Services::*;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::TaskScheduler::{IRegisteredTask, ITaskService, TaskScheduler};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{STICKYKEYS, STICKYKEYS_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BSTR, GUID, HSTRING, PWSTR};

const LIMIT: Duration = Duration::from_secs(60);
/// Installing or removing a Windows component downloads and can take many minutes without a word.
const LONG: Duration = Duration::from_secs(1800);

const BALANCED: GUID = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);
const HIGH: GUID = GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);
const ULTIMATE: GUID = GUID::from_u128(0xe9a42b02_d5df_448d_aa00_03f14749eb61);
/// Where DarkHub puts its copy of a plan that the PC hides: always the same place, so it is found again and never piles up.
const HIGH_COPY: GUID = GUID::from_u128(0xda4b0001_0b0a_4d61_9d1e_0d6172b0e001);
const ULTIMATE_COPY: GUID = GUID::from_u128(0xda4b0002_0b0a_4d61_9d1e_0d6172b0e002);
const PROCESSOR: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
const MIN_CORES: GUID = GUID::from_u128(0x0cc5b647_c1df_4637_891a_dec35c318583);
const MAX_CORES: GUID = GUID::from_u128(0xea062031_0e34_4ff1_9b6d_eb1059334028);
const PERSONALITY: GUID = GUID::from_u128(0x245d8541_3943_4422_b025_13a784f679b7);

const FILESYSTEM: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\FileSystem";
const POWER: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Power";

pub struct Win;

/// Who signed in to Windows, when DarkHub was opened with the password of another account: what belongs to a person (`HKCU`,
/// their folders) is theirs, not of the account that lent the password.
pub fn person() -> Option<&'static str> {
    static PERSON: std::sync::LazyLock<Option<String>> = std::sync::LazyLock::new(|| dh_core::user::at_desktop().filter(|p| dh_core::user::me().is_some_and(|m| m != *p)));
    PERSON.as_deref()
}
/// The key as a program of any account reaches the one of `who`.
pub fn key_of(key: &str, who: Option<&str>) -> String {
    match (who, key.split_at_checked(5)) {
        (Some(who), Some((h, rest))) if h.eq_ignore_ascii_case(r"HKCU\") => format!(r"HKU\{who}\{rest}"),
        _ => key.into(),
    }
}
/// Every key of the Optimizer goes through here on its way to Windows.
pub fn path(key: &str) -> Result<RegPath, String> {
    split_key(&key_of(key, person())).ok_or_else(|| format!("invalid key {key}"))
}

/// A registry value as text or number, `None` when it is not there or not readable.
pub fn text(key: &str, name: &str) -> Option<String> {
    let (kind, b) = reg::get_raw(&path(key).ok()?, name).ok()??;
    let w: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    matches!(kind, 1 | 2).then(|| String::from_utf16_lossy(&w).trim_end_matches('\0').to_string())
}
pub fn dword(key: &str, name: &str) -> Option<u32> {
    let (kind, b) = reg::get_raw(&path(key).ok()?, name).ok()??;
    (kind == 4).then(|| b.try_into().ok().map(u32::from_le_bytes))?
}
pub fn set_dword(key: &str, name: &str, v: u32) -> Result<(), String> {
    reg::set_raw(&path(key)?, name, 4, &v.to_le_bytes())
}

pub fn system32(exe: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32").join(exe)
}

/// Windows Server, as on the machines of GitHub: some parts of Windows are not there, nor is a graphics card.
#[cfg(test)]
pub fn server() -> bool {
    text(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "InstallationType").is_some_and(|t| t != "Client")
}

/// Runs a program of Windows and fails with what it printed.
pub fn tool(exe: &str, args: &[&str]) -> Result<String, String> {
    let mut c = proc::hidden(system32(exe));
    c.args(args);
    proc::output(c, LIMIT).map_err(|e| format!("{exe}: {}", e.trim()))
}

/// A folder of the person, when DarkHub runs as another account. From the list of Windows, where only administrators write: the
/// variables of the person could point DarkHub at any folder.
fn folder_of(who: Option<&str>, name: &str) -> Option<String> {
    let (_, below) = [("LOCALAPPDATA", r"\AppData\Local"), ("APPDATA", r"\AppData\Roaming"), ("USERPROFILE", "")].into_iter().find(|n| n.0.eq_ignore_ascii_case(name))?;
    Some(expand(&text(&format!(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\{}", who?), "ProfileImagePath")?) + below)
}
/// `%NAME%` parts from the environment; an unknown name stays as it is.
pub fn expand(p: &str) -> String {
    let mut out = String::new();
    let mut rest = p;
    while let Some((before, name, after)) = rest.split_once('%').and_then(|(b, r)| r.split_once('%').map(|(n, a)| (b, n, a))) {
        out += before;
        match folder_of(person(), name).map_or_else(|| std::env::var(name), Ok) {
            Ok(v) => out += &v,
            // set only for 32-bit programs in some setups
            Err(_) if name == "ProgramW6432" => out += &std::env::var("ProgramFiles").unwrap_or_default(),
            Err(_) => out += &format!("%{name}%"),
        }
        rest = after;
    }
    out + rest
}

/// Settings that only PowerShell can read; seconds, not milliseconds.
pub fn slow(on: &Setting) -> bool {
    matches!(on, Setting::Piece(p) if ["capability:", "feature:", "reservedstorage"].iter().any(|s| p.starts_with(s)))
}

// ---- power plans

fn guid_text(g: &GUID) -> String {
    format!("{g:?}").to_lowercase()
}
fn parse_guid(s: &str) -> Option<GUID> {
    let h = s.replace('-', "");
    (s.len() == 36 && h.len() == 32).then(|| u128::from_str_radix(&h, 16).ok().map(GUID::from_u128))?
}
pub fn active_plan() -> Result<GUID, String> {
    unsafe {
        let mut p = std::ptr::null_mut();
        PowerGetActiveScheme(None, &mut p).ok().map_err(|e| e.to_string())?;
        let g = *p;
        LocalFree(Some(HLOCAL(p.cast())));
        Ok(g)
    }
}
fn plan_exists(g: &GUID) -> bool {
    plans().contains(g)
}
pub fn plans() -> Vec<GUID> {
    let mut out = vec![];
    loop {
        let mut g = GUID::zeroed();
        let mut n = size_of::<GUID>() as u32;
        if unsafe { PowerEnumerate(None, None, None, ACCESS_SCHEME, out.len() as u32, Some((&raw mut g).cast()), &mut n) }.is_err() {
            return out;
        }
        out.push(g);
    }
}
pub fn plan_name(g: &GUID) -> String {
    let mut b = [0u16; 256];
    let mut n = size_of_val(&b) as u32;
    let r = unsafe { PowerReadFriendlyName(None, Some(g), None, None, Some(b.as_mut_ptr().cast()), &mut n) };
    if r.is_err() { guid_text(g) } else { String::from_utf16_lossy(&b).trim_end_matches('\0').into() }
}
/// The same from the text of the `power` piece.
pub fn plan_text(id: &str) -> String {
    parse_guid(id).map_or_else(|| id.into(), |g| plan_name(&g))
}
/// 1 = high performance family, 2 = balanced, 0 = power saver.
pub fn plan_personality(g: &GUID) -> Option<u32> {
    let mut v = 0;
    let none = GUID::from_u128(0xfea3413e_7e05_4911_9a71_700331f1c294);
    unsafe { PowerReadACValueIndex(None, Some(g), Some(&none), Some(&PERSONALITY), &mut v) }.is_ok().then_some(v)
}
pub fn activate_plan(g: &GUID) -> Result<(), String> {
    unsafe { PowerSetActiveScheme(None, Some(g)) }.ok().map_err(|e| e.to_string())
}
/// Is the active plan the one asked for, by name ("high") or GUID?
pub fn plan_is(want: &str, now: &str) -> bool {
    let named: &[GUID] = match want {
        "balanced" => &[BALANCED],
        "high" => &[HIGH, HIGH_COPY],
        "ultimate" => &[ULTIMATE, ULTIMATE_COPY],
        _ => return want.eq_ignore_ascii_case(now),
    };
    parse_guid(now).is_some_and(|n| named.contains(&n))
}
/// The plan, and the copy that stands for it where Windows hides it.
fn plan_for(to: &str) -> Result<(GUID, Option<GUID>), String> {
    Ok(match to {
        "balanced" => (BALANCED, None),
        "high" => (HIGH, Some(HIGH_COPY)),
        "ultimate" => (ULTIMATE, Some(ULTIMATE_COPY)),
        g => match parse_guid(g).ok_or("not a power plan")? {
            // the copy was deleted when another plan came: it is made again
            HIGH_COPY => (HIGH, Some(HIGH_COPY)),
            ULTIMATE_COPY => (ULTIMATE, Some(ULTIMATE_COPY)),
            g => (g, None),
        },
    })
}
pub fn set_plan(to: &str) -> Result<(), String> {
    let (real, copy) = plan_for(to)?;
    let was = active_plan()?;
    if plan_exists(&real) || copy.is_none() {
        activate_plan(&real)?;
    } else if let Some(mut c) = copy {
        if !plan_exists(&c) {
            let mut at = &raw mut c;
            unsafe { PowerDuplicateScheme(None, &real, &mut at) }.ok().map_err(|e| e.to_string())?;
        }
        activate_plan(&c)?;
    }
    // the copy DarkHub made is of no use once another plan is back
    if [HIGH_COPY, ULTIMATE_COPY].contains(&was) && active_plan()? != was {
        let _ = unsafe { PowerDeleteScheme(None, &was) };
    }
    Ok(())
}
fn cores(rest: &str) -> Result<(GUID, GUID), String> {
    let (plan, what) = rest.split_once(':').ok_or("invalid setting")?;
    Ok((parse_guid(plan).ok_or("not a power plan")?, if what == "CPMINCORES" { MIN_CORES } else { MAX_CORES }))
}

// ---- services

struct Handle(SC_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}
fn service(name: &str, access: u32) -> Result<Option<Handle>, String> {
    unsafe {
        let m = Handle(OpenSCManagerW(None, None, SC_MANAGER_CONNECT).map_err(|e| e.to_string())?);
        match OpenServiceW(m.0, &HSTRING::from(name), access) {
            Ok(h) => Ok(Some(Handle(h))),
            Err(e) if e.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
}
fn running(h: &Handle) -> Result<SERVICE_STATUS_CURRENT_STATE, String> {
    let mut s = SERVICE_STATUS::default();
    unsafe { QueryServiceStatus(h.0, &mut s) }.map_err(|e| e.to_string())?;
    Ok(s.dwCurrentState)
}
fn read_service(name: &str) -> Read {
    let Some(h) = service(name, SERVICE_QUERY_CONFIG | SERVICE_QUERY_STATUS)? else { return Ok(None) };
    let mut buf = vec![0u64; 1024]; // 8 KB is the most this call returns
    let mut n = 0;
    let mut d = SERVICE_DELAYED_AUTO_START_INFO::default();
    let c = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    unsafe {
        QueryServiceConfigW(h.0, Some(c), 8192, &mut n).map_err(|e| e.to_string())?;
        let b = std::slice::from_raw_parts_mut((&raw mut d).cast::<u8>(), size_of_val(&d));
        let _ = QueryServiceConfig2W(h.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(b), &mut n); // only automatic services have it
        let run = if running(&h)? == SERVICE_STOPPED { "stop" } else { "run" };
        Ok(Some(Val::Text(format!("{}|{}|{run}", (*c).dwStartType.0, u8::from(d.fDelayedAutostart.as_bool())))))
    }
}
fn write_service(name: &str, to: &str) -> Result<(), String> {
    let mut f = to.split('|');
    let start = f.next().and_then(|s| s.parse::<u32>().ok()).filter(|s| (2..=4).contains(s)).ok_or("invalid start type")?;
    let (delayed, run) = (f.next() == Some("1"), f.next());
    let h = service(name, SERVICE_CHANGE_CONFIG | SERVICE_QUERY_STATUS | SERVICE_START | SERVICE_STOP)?.ok_or("the service does not exist")?;
    unsafe {
        ChangeServiceConfigW(h.0, ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE), SERVICE_START_TYPE(start), SERVICE_ERROR(SERVICE_NO_CHANGE), None, None, None, None, None, None, None).map_err(|e| e.to_string())?;
        if start == 2 {
            let d = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: delayed.into() };
            ChangeServiceConfig2W(h.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some((&raw const d).cast())).map_err(|e| e.to_string())?;
        }
        if start == 4 {
            // one that others depend on refuses to stop: disabled, it no longer comes back after a restart
            let mut s = SERVICE_STATUS::default();
            let t = Instant::now();
            if ControlService(h.0, SERVICE_CONTROL_STOP, &mut s).is_ok() {
                while running(&h)? != SERVICE_STOPPED && t.elapsed() < Duration::from_secs(20) {
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        } else if run == Some("run") && running(&h)? == SERVICE_STOPPED {
            StartServiceW(h.0, None).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
/// The value of the registry that says how a service starts, and what to put there.
fn start_of<'a>(on: &'a Setting, to: Option<&Val>) -> Option<(&'a str, u32)> {
    let (Setting::Reg { key, name }, Some(Val::Reg { kind: 4, data })) = (on, to) else { return None };
    let service = key.strip_prefix(SERVICES)?.strip_prefix('\\').filter(|s| !s.contains('\\'))?;
    let start = <[u8; 4]>::try_from(&data[..]).map(u32::from_le_bytes).ok()?;
    // 0 and 1 are of drivers
    (name == "Start" && (2..=4).contains(&start)).then_some((service, start))
}
/// Windows only reads that value when it starts: a service given back by it alone stays off until then. `Err`: Windows refused, or
/// it is no service that it knows.
fn tell_start(name: &str, start: u32) -> Result<(), String> {
    let (key, late) = (format!(r"{SERVICES}\{name}"), "DelayedAutostart");
    let was = dword(&key, late);
    let h = service(name, SERVICE_CHANGE_CONFIG)?.ok_or("the service does not exist")?;
    unsafe {
        ChangeServiceConfigW(h.0, ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE), SERVICE_START_TYPE(start), SERVICE_ERROR(SERVICE_NO_CHANGE), None, None, None, None, None, None, None).map_err(|e| e.to_string())?;
        if start == 2 && was == Some(1) {
            let d = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: true.into() };
            let _ = ChangeServiceConfig2W(h.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some((&raw const d).cast()));
        }
    }
    // whether it starts late is another value, that nobody asked to change
    match was {
        now if now == dword(&key, late) => Ok(()),
        Some(v) => set_dword(&key, late, v),
        None => reg::delete_value(&path(&key)?, late),
    }
}

// ---- scheduled tasks

fn with_task<R>(full: &str, f: impl FnOnce(&IRegisteredTask) -> windows::core::Result<R>) -> Result<Option<R>, String> {
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    let (dir, name) = full.rsplit_once('\\').ok_or("invalid task")?;
    unsafe {
        let _com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok().then_some(Com);
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        let v = VARIANT::default();
        s.Connect(&v, &v, &v, &v).map_err(|e| e.to_string())?;
        match s.GetFolder(&BSTR::from(dir)).and_then(|d| d.GetTask(&BSTR::from(name))).and_then(|t| f(&t)) {
            Ok(r) => Ok(Some(r)),
            // file or path not found
            Err(e) if matches!(e.code().0 as u32, 0x8007_0002 | 0x8007_0003) => Ok(None),
            Err(e) => Err(e.message()),
        }
    }
}

// ---- access denied to everyone, so that Windows cannot put the thing back

fn read_deny(p: &str) -> Read {
    let p = expand(p);
    if !std::path::Path::new(&p).exists() {
        return Ok(Some(Val::Text("absent".into())));
    }
    unsafe {
        let mut sd = PSECURITY_DESCRIPTOR::default();
        GetNamedSecurityInfoW(&HSTRING::from(p), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, None, None, None, None, &mut sd).ok().map_err(|e| e.to_string())?;
        let mut s = PWSTR::null();
        let r = ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &mut s, None);
        LocalFree(Some(HLOCAL(sd.0)));
        r.map_err(|e| e.to_string())?;
        let t = s.to_string().unwrap_or_default();
        LocalFree(Some(HLOCAL(s.0.cast())));
        Ok(Some(Val::Text(if denied(&t) { "denied" } else { "open" }.into())))
    }
}
/// Does the SDDL text refuse something to everyone (WD)?
fn denied(sddl: &str) -> bool {
    sddl.split('(').any(|a| a.starts_with("D;") && a.trim_end_matches(')').ends_with(";WD"))
}
fn write_deny(p: &str, dir: bool, to: &str) -> Result<(), String> {
    let p = expand(p);
    let f = std::path::Path::new(&p);
    match to {
        "denied" => {
            if !f.parent().is_some_and(|d| d.is_dir()) {
                return Err("not installed on this PC".into());
            }
            if !f.exists() {
                if dir { std::fs::create_dir(f) } else { std::fs::write(f, "") }.map_err(|e| e.to_string())?;
            }
            tool("icacls.exe", &[&p, "/deny", if dir { "*S-1-1-0:(OI)(CI)(W)" } else { "*S-1-1-0:(W)" }]).map(drop)
        }
        "open" | "absent" if !f.exists() => Ok(()),
        "open" | "absent" => {
            tool("icacls.exe", &[&p, "/remove:d", "*S-1-1-0"])?;
            // DarkHub made it empty; whatever appeared in it since is not ours to delete
            if to == "absent" && if dir { std::fs::remove_dir(f).is_err() } else { f.metadata().is_ok_and(|m| m.len() > 0) || std::fs::remove_file(f).is_err() } {
                return Err(format!("{p} is no longer empty"));
            }
            Ok(())
        }
        _ => Err("invalid value".into()),
    }
}

// ---- boot settings

/// Yes and no as `bcdedit` writes them in each language of Windows.
const YES: &str = "yes|sim|sí|si|sì|oui|ja|да|так|tak|evet|ano|áno|igen|kyllä|ναι|da|jah|jā|taip|نعم|כן|ใช่|是|はい|예";
const NO: &str = "no|não|nao|non|nein|nee|nej|nei|нет|ні|не|nie|hayır|ne|nem|ei|όχι|nu|nē|لا|לא|ไม่ใช่|不是|否|いいえ|아니요|아니오";

/// `name   value` lines of `bcdedit /enum`; the yes and no of the other languages become the English ones.
fn bcd_value(out: &str, element: &str) -> String {
    let v = out.lines().filter_map(|l| l.trim().split_once(char::is_whitespace)).find(|(n, _)| n.eq_ignore_ascii_case(element)).map_or("", |(_, v)| v.trim());
    let (low, v) = (v.to_lowercase(), v.to_string());
    let is = |list: &str| list.split('|').any(|w| w == low);
    if is(YES) { "Yes".into() } else if is(NO) { "No".into() } else { v }
}

// ---- network cards

/// Driver key of the adapter with this interface GUID.
fn nic_key(guid: &str) -> Option<String> {
    const CLASS: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";
    let all = reg::subkeys(&split_key(CLASS)?).ok()?;
    all.into_iter().map(|k| format!(r"{CLASS}\{k}")).find(|k| text(k, "NetCfgInstanceId").is_some_and(|g| g.eq_ignore_ascii_case(guid)))
}

/// Physical adapters that are up, as `{GUID}`.
pub fn nics() -> Vec<String> {
    unsafe {
        let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut t).is_err() {
            return vec![];
        }
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize);
        // bit 0: real hardware
        let v = rows.iter().filter(|r| r.InterfaceAndOperStatusFlags._bitfield & 1 == 1 && r.OperStatus == IfOperStatusUp).map(|r| format!("{{{:?}}}", r.InterfaceGuid)).collect();
        FreeMibTable(t.cast());
        v
    }
}

/// Interface GUID of the adapter with this name ("Ethernet"), connected or not.
pub fn nic_named(name: &str) -> Option<String> {
    const NETWORK: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Network\{4D36E972-E325-11CE-BFC1-08002BE10318}";
    let all = reg::subkeys(&split_key(NETWORK)?).ok()?;
    all.into_iter().find(|g| text(&format!(r"{NETWORK}\{g}\Connection"), "Name").is_some_and(|n| n == name))
}

/// The adapter Windows sends internet traffic through: interface GUID and name.
pub fn primary_nic() -> Option<(String, String)> {
    unsafe {
        let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        GetIfTable2(&mut t).ok().ok()?;
        let up: Vec<(u32, String, String)> = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize).iter()
            .filter(|r| r.InterfaceAndOperStatusFlags._bitfield & 1 == 1 && r.OperStatus == IfOperStatusUp)
            .map(|r| (r.InterfaceIndex, format!("{{{:?}}}", r.InterfaceGuid), String::from_utf16_lossy(&r.Alias).trim_end_matches('\0').to_string()))
            .collect();
        FreeMibTable(t.cast());
        let mut t: *mut MIB_IPFORWARD_TABLE2 = std::ptr::null_mut();
        GetIpForwardTable2(AF_INET, &mut t).ok().ok()?;
        let best = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize).iter()
            .filter(|r| r.DestinationPrefix.PrefixLength == 0)
            .filter_map(|r| {
                let nic = up.iter().find(|u| u.0 == r.InterfaceIndex)?;
                let mut i = MIB_IPINTERFACE_ROW { Family: AF_INET, InterfaceIndex: r.InterfaceIndex, ..Default::default() };
                GetIpInterfaceEntry(&mut i).ok().ok()?;
                Some((u64::from(r.Metric) + u64::from(i.Metric), nic))
            })
            .min_by_key(|r| r.0)
            .map(|r| (r.1.1.clone(), r.1.2.clone()));
        FreeMibTable(t.cast());
        best.or_else(|| up.first().map(|u| (u.1.clone(), u.2.clone())))
    }
}

/// IPv4 servers in use on the adapter, whoever set them.
pub fn dns_servers(guid: &str) -> Vec<String> {
    let key = format!(r"{}\{guid}", crate::catalog::INTERFACES);
    let split = |s: String| -> Vec<String> { s.split([',', ' ']).filter(|x| !x.is_empty()).map(String::from).collect() };
    let fixed = text(&key, "NameServer").map(split).unwrap_or_default();
    if fixed.is_empty() { text(&key, "DhcpNameServer").map(split).unwrap_or_default() } else { fixed }
}

const INTERFACES6: &str = r"HKLM\SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters\Interfaces";

/// IPv6 servers in use on the adapter. Windows asks them too, whatever the IPv4 ones are.
pub fn dns_servers6(guid: &str) -> Vec<String> {
    use windows::Win32::NetworkManagement::IpHelper::{GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_MULTICAST, GAA_FLAG_SKIP_UNICAST, GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH};
    use windows::Win32::Networking::WinSock::{AF_INET6, SOCKADDR_IN6};
    let mut buf = vec![0u64; 8192];
    let mut size = 0;
    for _ in 0..3 {
        size = (buf.len() * 8) as u32;
        let r = unsafe { GetAdaptersAddresses(u32::from(AF_INET6.0), GAA_FLAG_SKIP_UNICAST | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST, None, Some(buf.as_mut_ptr().cast()), &mut size) };
        match r {
            0 => break,
            111 => buf.resize(size as usize / 8 + 1024, 0),
            _ => return vec![],
        }
    }
    let _ = size;
    let mut out = vec![];
    let mut a = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while let Some(x) = unsafe { a.as_ref() } {
        if unsafe { x.AdapterName.to_string() }.is_ok_and(|n| n.eq_ignore_ascii_case(guid)) {
            let mut d = x.FirstDnsServerAddress;
            while let Some(s) = unsafe { d.as_ref() } {
                let p = s.Address.lpSockaddr;
                if !p.is_null() && unsafe { (*p).sa_family } == AF_INET6 {
                    let ip = std::net::Ipv6Addr::from(unsafe { (*p.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte });
                    // fec0::: placeholders Windows shows when there is no server
                    if ip.segments()[0] != 0xfec0 && !out.contains(&ip.to_string()) {
                        out.push(ip.to_string());
                    }
                }
                d = s.Next;
            }
        }
        a = x.Next;
    }
    out
}

// ---- global TCP settings

/// `netsh` name of each setting and its line, counted from the "RFC 1323" one: the only label every language keeps.
pub const TCP: [(&str, isize); 6] = [("rss", -4), ("ecncapability", -1), ("timestamps", 0), ("rsc", 2), ("maxsynretransmissions", 4), ("fastopen", 5)];

fn tcp_values(out: &str) -> Option<HashMap<&'static str, String>> {
    let rows: Vec<(&str, String)> = out.lines().filter_map(|l| l.rsplit_once(':')).map(|(l, v)| (l.trim(), v.trim().to_lowercase())).filter(|(l, v)| !l.is_empty() && !v.is_empty() && !v.contains(' ')).collect();
    let ts = rows.iter().position(|r| r.0.contains("1323"))?;
    let at = |d: isize| rows.get(ts.checked_add_signed(d)?).map(|r| r.1.clone());
    let number = |d| at(d).is_some_and(|v| v.bytes().all(|b| b.is_ascii_digit()));
    // the two numbers near it confirm that this is the table we know
    (ts >= 4 && number(1) && number(4)).then(|| TCP.iter().filter_map(|(n, d)| Some((*n, at(*d)?))).collect())
}

fn write_dns(guid: &str, to: &str) -> Result<(), String> {
    let (four, six) = to.split_once(';').unwrap_or((to, ""));
    let mut ips: Vec<std::net::IpAddr> = vec![];
    if four != "auto" {
        ips.extend(four.split(',').map(|s| s.parse().map(std::net::IpAddr::V4)).collect::<Result<Vec<_>, _>>().map_err(|_| "invalid server")?);
    }
    if !six.is_empty() {
        ips.extend(six.split(',').map(|s| s.parse().map(std::net::IpAddr::V6)).collect::<Result<Vec<_>, _>>().map_err(|_| "invalid server")?);
    }
    // the reset takes both families: what is not asked for goes back to automatic
    let mut set = "Set-DnsClientServerAddress -InterfaceIndex $a.ifIndex -ResetServerAddresses".to_string();
    if !ips.is_empty() {
        set += &format!(";Set-DnsClientServerAddress -InterfaceIndex $a.ifIndex -ServerAddresses @({})", ips.iter().map(|i| proc::ps_quote(&i.to_string())).collect::<Vec<_>>().join(","));
    }
    proc::ps(&format!("$ErrorActionPreference='Stop';$a=Get-NetAdapter | Where-Object InterfaceGuid -eq {} | Select-Object -First 1;if(-not $a){{throw 'adapter not found'}};{set};Clear-DnsClientCache", proc::ps_quote(guid)), LIMIT).map(drop)
}

fn write_qos(name: &str, exe: &str) -> Result<(), String> {
    let q = proc::ps_quote(name);
    let made = if exe.is_empty() { String::new() } else { format!("New-NetQosPolicy -Name {q} -AppPathNameMatchCondition {} -DSCPAction 46 -NetworkProfile All | Out-Null", proc::ps_quote(exe)) };
    proc::ps(&format!("$ErrorActionPreference='Stop';if(Get-NetQosPolicy -Name {q} -ErrorAction SilentlyContinue){{Remove-NetQosPolicy -Name {q} -Confirm:$false}};{made}"), LIMIT).map(drop)
}

// ---- PowerShell reads, all in one go

fn read_slow(names: &[&str]) -> HashMap<String, Read> {
    let mut out = HashMap::new();
    let mut script = String::from("$ErrorActionPreference='Stop'\n");
    if names.contains(&"reservedstorage") {
        script += "try{'DH|reservedstorage|'+(Get-WindowsReservedStorageState).ReservedStorageState}catch{'DHERR|reservedstorage|'+$_.Exception.Message}\n";
    }
    if names.iter().any(|n| n.starts_with("capability:")) {
        script += "try{foreach($c in Get-WindowsCapability -Online){'DH|capability:'+($c.Name -split '~')[0]+'|'+$c.State}}catch{'DHERR|capability:|'+$_.Exception.Message}\n";
    }
    for n in names.iter().filter_map(|n| n.strip_prefix("feature:")) {
        script += &format!("try{{$f=Get-WindowsOptionalFeature -Online -FeatureName {0};if($f){{'DH|feature:'+{0}+'|'+$f.State}}}}catch{{}}\n", proc::ps_quote(n));
    }
    let text = proc::ps(&script, Duration::from_secs(180));
    for n in names {
        let v = match &text {
            Err(e) => Err(e.clone()),
            Ok(t) => t.lines().filter_map(|l| l.split_once('|')).find_map(|(tag, l)| {
                let (id, v) = l.split_once('|')?;
                match tag {
                    "DH" if id == *n => Some(Ok(Some(Val::Text(v.trim().into())))),
                    "DHERR" if n.starts_with(id) => Some(Err(v.into())),
                    _ => None,
                }
            }).unwrap_or(Ok(None)),
        };
        out.insert((*n).to_string(), v);
    }
    out
}

pub fn read_piece(p: &str) -> Read {
    let some = |s: String| Ok(Some(Val::Text(s)));
    match p.split_once(':').unwrap_or((p, "")) {
        ("power", _) => some(guid_text(&active_plan()?)),
        ("cpu", rest) => {
            let (plan, what) = cores(rest)?;
            let mut v = 0;
            let r = unsafe { PowerReadACValueIndex(None, Some(&plan), Some(&PROCESSOR), Some(&what), &mut v) };
            if r == ERROR_FILE_NOT_FOUND { Ok(None) } else { r.ok().map_err(|e| e.to_string()).and_then(|()| some(v.to_string())) }
        }
        ("service", n) => read_service(n),
        ("task", n) => Ok(with_task(n, |t| unsafe { t.Enabled() })?.map(|e| Val::Text(if e.as_bool() { "on" } else { "off" }.into()))),
        ("bcd", e) => some(bcd_value(&tool("bcdedit.exe", &["/enum", "{current}"])?, e)),
        ("lastaccess", _) => some(match reg::get_raw(&path(FILESYSTEM)?, "NtfsDisableLastAccessUpdate")? {
            Some((4, b)) if b.len() == 4 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]).to_string(),
            _ => String::new(),
        }),
        // empty: on because Windows' default says so, without the value
        ("hibernate", _) => some(match (dword(POWER, "HibernateEnabled"), dword(POWER, "HibernateEnabledDefault")) {
            (Some(v), _) => v.min(1).to_string(),
            (None, Some(0)) => "0".into(),
            (None, Some(_)) => String::new(),
            _ => return Err("no answer from Windows".into()),
        }),
        ("deny" | "denydir", f) => read_deny(f),
        ("dns", g) => {
            let key = path(&format!(r"{}\{g}", crate::catalog::INTERFACES))?;
            if !reg::key_exists(&key)? {
                return Ok(None);
            }
            let fixed = text(&format!(r"{}\{g}", crate::catalog::INTERFACES), "NameServer").unwrap_or_default().replace(' ', ",");
            let six = text(&format!(r"{INTERFACES6}\{g}"), "NameServer").unwrap_or_default();
            let six: Vec<String> = six.split([',', ' ']).filter_map(|s| Some(s.parse::<std::net::Ipv6Addr>().ok()?.to_string())).collect();
            some(if fixed.is_empty() { "auto".into() } else { fixed } + &if six.is_empty() { String::new() } else { format!(";{}", six.join(",")) })
        }
        ("tcp", n) => Ok(tcp_values(&tool("netsh.exe", &["int", "tcp", "show", "global"])?).ok_or("unexpected answer from netsh")?.remove(n).map(Val::Text)),
        ("qos", n) => some(proc::ps(&format!("(Get-NetQosPolicy -Name {} -ErrorAction SilentlyContinue).AppPathName", proc::ps_quote(n)), LIMIT)?.trim().into()),
        ("eee", g) => Ok(nic_key(g).and_then(|k| text(&k, "*EEE")).map(Val::Text)),
        ("nic", rest) => {
            let (g, word) = rest.split_once(':').ok_or("unknown setting")?;
            Ok(nic_key(g).and_then(|k| text(&k, word)).map(Val::Text))
        }
        _ => Err("unknown setting".into()),
    }
}

pub fn write_piece(p: &str, to: &str) -> Result<(), String> {
    let word = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '.');
    match p.split_once(':').unwrap_or((p, "")) {
        ("power", _) => set_plan(to),
        ("cpu", rest) => {
            let (plan, what) = cores(rest)?;
            let v: u32 = to.parse().map_err(|_| "invalid value")?;
            unsafe { PowerWriteACValueIndex(None, &plan, Some(&PROCESSOR), Some(&what), v.min(100)) }.ok().map_err(|e| e.to_string())?;
            // written values only count after the plan is activated again; never switch plans for it
            if active_plan()? == plan { activate_plan(&plan) } else { Ok(()) }
        }
        ("service", n) => write_service(n, to),
        ("task", n) => with_task(n, |t| unsafe { t.SetEnabled((to == "on").into()) })?.ok_or_else(|| "the task does not exist".into()),
        ("bcd", e) if to.is_empty() => tool("bcdedit.exe", &["/deletevalue", "{current}", e]).map(drop),
        ("bcd", e) if word(to) => tool("bcdedit.exe", &["/set", "{current}", e, to]).map(drop),
        ("lastaccess", _) if to.is_empty() => reg::delete_value(&path(FILESYSTEM)?, "NtfsDisableLastAccessUpdate"),
        ("lastaccess", _) => set_dword(FILESYSTEM, "NtfsDisableLastAccessUpdate", to.parse().map_err(|_| "invalid value")?),
        ("hibernate", _) => {
            tool("powercfg.exe", &["/hibernate", if to == "0" { "off" } else { "on" }])?;
            if to.is_empty() { reg::delete_value(&path(POWER)?, "HibernateEnabled") } else { Ok(()) }
        }
        ("deny", f) => write_deny(f, false, to),
        ("denydir", f) => write_deny(f, true, to),
        // the card keeps its connection and takes both at the next start
        ("eee", g) if to.parse::<u32>().is_ok() => proc::ps(&format!("$ErrorActionPreference='Stop';Get-NetAdapter | Where-Object InterfaceGuid -eq {} | Get-NetAdapterAdvancedProperty -AllProperties | Where-Object RegistryKeyword -eq '*EEE' | Set-NetAdapterAdvancedProperty -RegistryValue {} -NoRestart", proc::ps_quote(g), proc::ps_quote(to)), LIMIT).map(drop),
        ("nic", rest) if to.parse::<u32>().is_ok() => {
            let (g, word) = rest.split_once(':').ok_or("unknown setting")?;
            proc::ps(&format!("$ErrorActionPreference='Stop';Get-NetAdapter | Where-Object InterfaceGuid -eq {} | Get-NetAdapterAdvancedProperty -AllProperties | Where-Object RegistryKeyword -eq {} | Set-NetAdapterAdvancedProperty -RegistryValue {} -NoRestart", proc::ps_quote(g), proc::ps_quote(word), proc::ps_quote(to)), LIMIT).map(drop)
        }
        ("dns", g) => write_dns(g, to),
        ("tcp", n) if word(to) => {
            tool("netsh.exe", &["int", "tcp", "set", "global", &format!("{n}={to}")])?;
            // netsh leaves the old "off" value behind, and it wins again after a later restart
            if n == "timestamps" && to == "allowed" { reg::delete_value(&path(r"HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters")?, "Tcp1323Opts") } else { Ok(()) }
        }
        ("qos", n) => write_qos(n, to),
        ("reservedstorage", _) if matches!(to, "Enabled" | "Disabled") => proc::ps(&format!("$ErrorActionPreference='Stop';Set-WindowsReservedStorageState -State {to} | Out-Null"), LONG).map(drop),
        ("capability", n) => {
            let verb = if to == "Installed" { "Add" } else { "Remove" };
            proc::ps(&format!("$ErrorActionPreference='Stop';foreach($c in @(Get-WindowsCapability -Online | Where-Object {{($_.Name -split '~')[0] -eq {}}})){{{verb}-WindowsCapability -Online -Name $c.Name | Out-Null}}", proc::ps_quote(n)), LONG).map(drop)
        }
        ("feature", n) => {
            let verb = if to.starts_with("Enable") { "Enable-WindowsOptionalFeature -All" } else { "Disable-WindowsOptionalFeature" };
            proc::ps(&format!("$ErrorActionPreference='Stop';{verb} -Online -NoRestart -FeatureName {} | Out-Null", proc::ps_quote(n)), LONG).map(drop)
        }
        _ => Err("unknown setting".into()),
    }
}

impl Sys for Win {
    fn read(&self, on: &[Setting]) -> Vec<Read> {
        let late: Vec<&str> = on.iter().filter(|s| slow(s)).filter_map(|s| if let Setting::Piece(p) = s { Some(p.as_str()) } else { None }).collect();
        let late = if late.is_empty() { HashMap::new() } else { read_slow(&late) };
        on.iter().map(|s| match s {
            Setting::Reg { key, name } => Ok(reg::get_raw(&path(key)?, name)?.map(|(kind, data)| Val::Reg { kind, data })),
            Setting::Piece(p) => late.get(p).cloned().unwrap_or_else(|| read_piece(p)),
        }).collect()
    }
    fn write(&self, on: &Setting, to: Option<&Val>) -> Result<(), String> {
        if let Some((s, start)) = start_of(on, to) && tell_start(s, start).is_ok() {
            return Ok(());
        }
        match (on, to) {
            (Setting::Reg { key, name }, None) => reg::delete_value(&path(key)?, name),
            (Setting::Reg { key, name }, Some(Val::Reg { kind, data })) => reg::set_raw(&path(key)?, name, *kind, data),
            (Setting::Piece(p), Some(Val::Text(t))) => write_piece(p, t),
            _ => Err("invalid value".into()),
        }
    }
    fn key_exists(&self, key: &str) -> Result<bool, String> {
        reg::key_exists(&path(key)?)
    }
    fn drop_empty_key(&self, key: &str) -> Result<(), String> {
        reg::delete_key_if_empty(&path(key)?)
    }
    fn delete_tree(&self, key: &str) -> Result<(), String> {
        reg::delete_key(&path(key)?)
    }
    fn elevated(&self) -> bool {
        sys::elevated()
    }
    fn accounts(&self) -> Option<[String; 2]> {
        Some([person()?.into(), dh_core::user::me()?])
    }
    fn plan_gone(&self, plan: &str) -> bool {
        // the copies DarkHub makes are made again
        parse_guid(plan).is_some_and(|g| ![HIGH_COPY, ULTIMATE_COPY].contains(&g) && plan_exists(&BALANCED) && !plan_exists(&g))
    }
    fn live(&self, what: &str) -> Result<(), String> {
        let num = |key: &str, name: &str, usual: i32| text(key, name).and_then(|s| s.trim().parse::<i32>().ok()).unwrap_or(usual);
        let send = |what, a: u32, p: *mut core::ffi::c_void| unsafe { SystemParametersInfoW(what, a, Some(p), SPIF_SENDCHANGE) }.map_err(|e| e.to_string());
        match what {
            "mouse" => apply_mouse([num(MOUSE, "MouseThreshold1", 6), num(MOUSE, "MouseThreshold2", 10), num(MOUSE, "MouseSpeed", 1)]),
            "stickykeys" => {
                let flags = num(r"HKCU\Control Panel\Accessibility\StickyKeys", "Flags", 510);
                let mut s = STICKYKEYS { cbSize: size_of::<STICKYKEYS>() as u32, dwFlags: STICKYKEYS_FLAGS(flags as u32) };
                send(SPI_SETSTICKYKEYS, s.cbSize, (&raw mut s).cast())
            }
            "keyboard" => {
                let k = r"HKCU\Control Panel\Keyboard";
                send(SPI_SETKEYBOARDDELAY, num(k, "KeyboardDelay", 1).clamp(0, 3) as u32, std::ptr::null_mut())?;
                send(SPI_SETKEYBOARDSPEED, num(k, "KeyboardSpeed", 31).clamp(0, 31) as u32, std::ptr::null_mut())
            }
            // on most PCs the clock service only starts when needed, and w32tm refuses to talk to it stopped
            "w32time" => {
                let _ = tool("net.exe", &["start", "w32time"]); // refused too when it is already running
                tool("w32tm.exe", &["/config", "/update"]).and_then(|_| tool("w32tm.exe", &["/resync", "/nowait"])).map(drop)
            }
            _ => Err("unknown".into()),
        }
    }
    fn facts(&self) -> Facts {
        let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        let ram_kb = if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() { m.ullTotalPhys / 1024 } else { 0 };
        let below = |k: &str| split_key(k).and_then(|p| reg::subkeys(&p).ok()).unwrap_or_default();
        let gpus = below(DISPLAY_CLASS).into_iter().filter(|k| k.len() == 4 && k.bytes().all(|b| b.is_ascii_digit())).filter_map(|k| {
            let key = format!(r"{DISPLAY_CLASS}\{k}");
            let id = text(&key, "MatchingDeviceId")?.to_lowercase();
            let v = match id.split_once("ven_")?.1.get(..4)? {
                "10de" => "nvidia",
                "1002" | "1022" => "amd",
                "8086" => "intel",
                _ => return None,
            };
            Some((key, v.to_string()))
        }).collect();
        const PCI: &str = r"HKLM\SYSTEM\CurrentControlSet\Enum\PCI";
        let class = &DISPLAY_CLASS[DISPLAY_CLASS.len() - 38..];
        let msi = below(PCI).into_iter().flat_map(|d| below(&format!(r"{PCI}\{d}")).into_iter().map(move |i| format!(r"{PCI}\{d}\{i}")))
            // `Control` exists only while the device is present
            .filter(|k| text(k, "ClassGUID").is_some_and(|g| g.eq_ignore_ascii_case(class)) && split_key(&format!(r"{k}\Control")).is_some_and(|p| reg::key_exists(&p) == Ok(true)))
            .map(|k| format!(r"{k}\Device Parameters\Interrupt Management\MessageSignaledInterruptProperties"))
            .collect();
        let cpu = text(r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_default();
        let mut p = SYSTEM_POWER_CAPABILITIES::default();
        // a PC that does not say may have both
        let told = unsafe { CallNtPowerInformation(SystemPowerCapabilities, None, 0, Some((&raw mut p).cast()), size_of_val(&p) as u32) }.is_ok();
        let battery = !told || p.SystemBatteriesPresent;
        // with "Classic sleep (S3)" on, Windows no longer says it
        let standby = !told || p.AoAc || dword(r"HKLM\SYSTEM\CurrentControlSet\Control\Power", "PlatformAoAcOverride").is_some();
        let silent = text(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "EditionID").is_some_and(|e| ["Enterprise", "Education", "Server"].iter().any(|x| e.contains(x)));
        Facts { silent, build: windows_build(), ram_kb, gpus, nics: nics(), plan: active_plan().map_or(String::new(), |g| guid_text(&g)), msi, cpu, meltdown: meltdown(), battery, standby }
    }
}

pub fn laptop() -> bool {
    use windows::Win32::System::Power::{GetPwrCapabilities, POWER_PLATFORM_ROLE_V2, PowerDeterminePlatformRoleEx, SYSTEM_POWER_CAPABILITIES};
    let mut p = SYSTEM_POWER_CAPABILITIES::default();
    let told = unsafe { GetPwrCapabilities(&mut p) };
    portable(unsafe { PowerDeterminePlatformRoleEx(POWER_PLATFORM_ROLE_V2) }.0, told && p.SystemBatteriesPresent, p.BatteriesAreShortTerm)
}
/// A laptop with its battery out still is one, and a desktop on a UPS (a battery "of short term") is not.
fn portable(role: i32, battery: bool, short: bool) -> bool {
    matches!(role, 2 | 8) || (battery && !short)
}

pub fn windows_build() -> u32 {
    text(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").and_then(|b| b.parse().ok()).unwrap_or(0)
}

pub const MOUSE: &str = r"HKCU\Control Panel\Mouse";

/// Threshold 1, threshold 2, speed: for the running session, read back.
pub fn apply_mouse(mut v: [i32; 3]) -> Result<(), String> {
    let mut live = [0i32; 3];
    unsafe {
        SystemParametersInfoW(SPI_SETMOUSE, 0, Some(v.as_mut_ptr().cast()), SPIF_SENDCHANGE).map_err(|e| e.to_string())?;
        SystemParametersInfoW(SPI_GETMOUSE, 0, Some(live.as_mut_ptr().cast()), Default::default()).map_err(|e| e.to_string())?;
    }
    if live == v { Ok(()) } else { Err("Windows did not keep the mouse setting".into()) }
}

/// Does Windows say that this processor needs the fix for Meltdown? False too when it cannot tell.
fn meltdown() -> bool {
    // SystemKernelVaShadowInformation: the bits Microsoft's own SpeculationControl script reads
    const CLASS: u32 = 196;
    const REQUIRED_AND_KNOWN: u32 = 0x10 | 0x20;
    let (mut flags, mut wrote) = (0, 0);
    let r = unsafe { NtQuerySystemInformation(CLASS, &mut flags, 4, &mut wrote) };
    r >= 0 && flags & REQUIRED_AND_KNOWN == REQUIRED_AND_KNOWN
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQuerySystemInformation(class: u32, out: *mut u32, size: u32, wrote: *mut u32) -> i32;
    fn NtSetTimerResolution(wanted: u32, set: u8, current: *mut u32) -> i32;
    fn NtQueryTimerResolution(coarse: *mut u32, fine: *mut u32, current: *mut u32) -> i32;
}

/// Current timer resolution in milliseconds.
pub fn timer_ms() -> Option<f64> {
    let (mut a, mut b, mut now) = (0, 0, 0);
    (unsafe { NtQueryTimerResolution(&mut a, &mut b, &mut now) } >= 0).then(|| f64::from(now) / 10_000.0)
}

/// Asks for 0.5 ms (or stops asking). Windows forgets it when DarkHub closes.
pub fn timer(on: bool) -> Result<(), String> {
    use windows::Win32::System::Threading::*;
    // without this, Windows 11 ignores the request while DarkHub's window is hidden
    let s = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: if on { PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION } else { 0 }, StateMask: 0 };
    let _ = unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, (&raw const s).cast(), size_of_val(&s) as u32) }; // older Windows does not know it, and does not need it
    let mut now = 0;
    let r = unsafe { NtSetTimerResolution(5000, on.into(), &mut now) };
    // releasing one that was not held answers with an error that means nothing
    if !on || r >= 0 { Ok(()) } else { Err(format!("NTSTATUS {r:#x}")) }
}

/// Ends the desktop's Explorer; Windows starts it again by itself. When it does not, DarkHub does, with the rights that the
/// old one had: an Explorer with the ones of an administrator would hand them to every program that is opened from it.
pub fn restart_explorer() -> Result<(), String> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Security::{DuplicateTokenEx, SecurityImpersonation, TOKEN_ACCESS_MASK, TOKEN_ADJUST_DEFAULT, TOKEN_ADJUST_SESSIONID, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY, TokenPrimary};
    use windows::Win32::System::Threading::{CREATE_UNICODE_ENVIRONMENT, CreateProcessWithTokenW, OpenProcessToken, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW};
    use windows::core::Owned;
    let words = |e: windows::core::Error| e.message();
    unsafe {
        let shell = GetShellWindow();
        let mut pid = 0;
        GetWindowThreadProcessId(shell, Some(&mut pid));
        if pid == 0 {
            return Err("Explorer is not running".into());
        }
        // some settings are read from this message, without waiting for the new Explorer
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 1000, None);
        let old = Owned::new(OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map_err(words)?);
        // before it ends: without its rights there would be no way back
        let (mut token, mut own) = (HANDLE::default(), HANDLE::default());
        OpenProcessToken(*old, TOKEN_DUPLICATE | TOKEN_QUERY, &mut token).map_err(words)?;
        let token = Owned::new(token);
        let rights = TOKEN_ACCESS_MASK(TOKEN_QUERY.0 | TOKEN_DUPLICATE.0 | TOKEN_ASSIGN_PRIMARY.0 | TOKEN_ADJUST_DEFAULT.0 | TOKEN_ADJUST_SESSIONID.0);
        DuplicateTokenEx(*token, rights, None, SecurityImpersonation, TokenPrimary, &mut own).map_err(words)?;
        let own = Owned::new(own);
        TerminateProcess(*old, 1).map_err(words)?;
        let back = || {
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(6) {
                std::thread::sleep(Duration::from_millis(300));
                let now = GetShellWindow();
                if now != shell && !now.is_invalid() && IsWindow(Some(now)).as_bool() {
                    return true;
                }
            }
            false
        };
        if back() {
            return Ok(());
        }
        let exe = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("explorer.exe");
        let (exe, dir) = (HSTRING::from(exe.as_os_str()), HSTRING::from(system32("").as_os_str()));
        let (info, mut new) = (STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() }, PROCESS_INFORMATION::default());
        let started = CreateProcessWithTokenW(*own, Default::default(), &exe, None, CREATE_UNICODE_ENVIRONMENT, None, &dir, &info, &mut new);
        if started.is_ok() {
            drop((Owned::new(new.hProcess), Owned::new(new.hThread)));
        }
        if started.is_ok() && back() { Ok(()) } else { Err("Explorer did not come back".into()) }
    }
}

/// The scheduling by the graphics card (HAGS) as the kernel says it is since the start: can some card do it, and is it on. Without the value
/// in the registry the driver decides, so only this answers it. `None`: a Windows that does not know it.
pub fn hags() -> Option<(bool, bool)> {
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Adapter {
        handle: u32,
        luid: [u32; 2],
        sources: u32,
        precise: i32,
    }
    #[repr(C)]
    struct Adapters {
        count: u32,
        list: *mut Adapter,
    }
    #[repr(C)]
    struct Question {
        adapter: u32,
        kind: u32,
        data: *mut u32,
        size: u32,
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn D3DKMTEnumAdapters2(a: *mut Adapters) -> i32;
        fn D3DKMTQueryAdapterInfo(q: *const Question) -> i32;
        fn D3DKMTCloseAdapter(handle: *const u32) -> i32;
    }
    const WDDM_2_7_CAPS: u32 = 70; // KMTQAITYPE_WDDM_2_7_CAPS of d3dkmthk.h; bit 0: supported, bit 1: enabled
    let mut l = [Adapter::default(); 34];
    let mut a = Adapters { count: l.len() as u32, list: l.as_mut_ptr() };
    if unsafe { D3DKMTEnumAdapters2(&mut a) } < 0 {
        return None;
    }
    let caps: Vec<u32> = l.iter().take(a.count as usize).filter_map(|x| {
        let mut bits = 0;
        let q = Question { adapter: x.handle, kind: WDDM_2_7_CAPS, data: &mut bits, size: 4 };
        let ok = unsafe { D3DKMTQueryAdapterInfo(&q) } >= 0;
        unsafe { D3DKMTCloseAdapter(&x.handle) };
        ok.then_some(bits)
    }).collect();
    (!caps.is_empty()).then(|| (caps.iter().any(|b| b & 1 != 0), caps.iter().any(|b| b & 2 != 0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::catalog;
    use crate::engine::{Engine, State};

    #[test]
    fn a_ups_does_not_make_a_laptop() {
        assert_eq!([portable(1, true, true), portable(1, false, false), portable(2, false, false), portable(8, true, false), portable(1, true, false), portable(0, true, false)], [false, false, true, true, true, true]);
    }
    #[test]
    fn parsers() {
        let pt = "Carregador de Inicialização do Windows\r\n-----\r\nidentifier              {current}\r\ndisabledynamictick      Sim\r\nbootmenupolicy          Standard\r\n";
        assert_eq!((bcd_value(pt, "disabledynamictick"), bcd_value(pt, "bootmenupolicy"), bcd_value(pt, "useplatformtick")), ("Yes".into(), "Standard".into(), String::new()));
        for (yes, no) in [("Ja", "Nein"), ("Sí", "No"), ("Oui", "Non"), ("Да", "Нет"), ("Evet", "Hayır"), ("はい", "いいえ"), ("Tak", "Nie")] {
            assert_eq!([yes, no].map(|w| bcd_value(&format!("useplatformclock        {w}\r\n"), "useplatformclock")), ["Yes", "No"]);
        }
        assert_eq!((expand("%SystemRoot%\\x%"), expand("a%nope%b")), (format!("{}\\x%", std::env::var("SystemRoot").unwrap()), "a%nope%b".into()));
        assert!(denied("D:AI(D;;0x116;;;WD)(A;ID;FA;;;SY)") && !denied("D:(A;;FA;;;WD)(D;;FA;;;BA)"));
        let tcp = "Parametros\n---\nEstado de RSS : enabled\nNivel : normal\nProvedor : cubic\nECN : disabled\nCarimbos RFC 1323 : allowed\nRTO : 1000\nRSC : enabled\nNon Sack : disabled\nSYN : 4\nFast Open : enabled\n";
        let v = tcp_values(tcp).unwrap();
        assert_eq!(TCP.map(|t| v[t.0].as_str()), ["enabled", "disabled", "allowed", "enabled", "4", "enabled"]);
        assert!(tcp_values("RFC 1323 : enabled").is_none());
        assert!(plan_is("high", "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c") && !plan_is("ultimate", "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c"));
        assert_eq!(parse_guid(&guid_text(&ULTIMATE)), Some(ULTIMATE));
        assert_eq!(parse_guid("381b4222-f694-41f0-9685-ff5bb260df2"), None);
        // the plan before was a copy that is deleted by now: it can be made again
        assert_eq!([guid_text(&HIGH_COPY), guid_text(&ULTIMATE_COPY)].map(|g| plan_for(&g)), [plan_for("high"), plan_for("ultimate")]);
        assert_eq!(plan_for(&guid_text(&BALANCED)), Ok((BALANCED, None)));
        assert!(write_piece("power", "x").is_err() && write_piece("service:Fax", "0|0").is_err() && write_piece("bcd:x", "a b").is_err() && write_piece("dns:x", "1.1.1.1;calc").is_err() && write_piece("dns:x", "::1;::1").is_err() && write_piece("tcp:rss", "on off").is_err(), "refused before anything runs");
    }
    #[test]
    fn how_a_service_starts_is_told_to_windows() {
        let at = |key: &str, name: &str, kind, data: Vec<u8>| start_of(&Setting::Reg { key: format!(r"HKLM\SYSTEM\CurrentControlSet\{key}"), name: name.into() }, Some(&Val::Reg { kind, data })).map(|(s, n)| (s.to_string(), n));
        assert_eq!(at(r"Services\Fax", "Start", 4, vec![3, 0, 0, 0]), Some(("Fax".into(), 3)));
        for (key, name, kind, data) in [(r"Services\Fax", "Type", 4, vec![3, 0, 0, 0]), (r"Services\Fax\Parameters", "Start", 4, vec![3, 0, 0, 0]), (r"Services\disk", "Start", 4, vec![0; 4]), (r"Services\Fax", "Start", 1, vec![3, 0, 0, 0]), (r"Control\x", "Start", 4, vec![3, 0, 0, 0])] {
            assert_eq!(at(key, name, kind, data), None, "{key} {name}");
        }
        assert!(start_of(&Setting::Reg { key: format!(r"{SERVICES}\Fax"), name: "Start".into() }, None).is_none());
        // every service of the catalogue takes this way
        let item = catalog().get("tweak:servicesManual").unwrap();
        assert!(!item.services.is_empty() && item.services.iter().all(|(n, v)| at(&format!(r"Services\{n}"), "Start", 4, v.to_le_bytes().to_vec()) == Some((n.clone(), *v))));
        assert!(tell_start("dh-no-such-service", 3).is_err(), "and then the registry says why");
    }

    /// DarkHub opened with the password of another account: the keys of the person are reached by their number. Proved with this
    /// account, whose hive is both, and a key that goes away.
    #[test]
    fn the_keys_of_the_person_at_the_desktop() {
        assert_eq!(key_of(r"hkcu\Software\X", Some("S-1-5-21-7")), r"HKU\S-1-5-21-7\Software\X");
        assert_eq!([key_of(r"HKCU\X", None), key_of(r"HKLM\X", Some("S-1")), key_of("HKCU", Some("S-1")), key_of("é", Some("S-1"))], [r"HKCU\X", r"HKLM\X", "HKCU", "é"]);
        let me = dh_core::user::me().unwrap();
        let test = format!(r"HKCU\Software\DarkHubNativeTest{}who", std::process::id());
        let theirs = split_key(&key_of(&test, Some(&me))).unwrap();
        reg::set_raw(&theirs, "a", 4, &[7, 0, 0, 0]).unwrap();
        let here = dword(&test, "a");
        reg::delete_key(&theirs).unwrap();
        assert_eq!((here, dword(&test, "a")), (Some(7), None));
        // what programs register for the person is behind a link that both names follow
        assert_eq!(reg::key_exists(&split_key(&key_of(r"HKCU\Software\Classes", Some(&me))).unwrap()), Ok(true));
        for name in ["LOCALAPPDATA", "appdata", "USERPROFILE"] {
            assert_eq!(folder_of(Some(&me), name).map(|p| p.to_lowercase()), std::env::var(name).ok().map(|p| p.to_lowercase()), "{name}");
        }
        assert_eq!((folder_of(Some(&me), "SystemRoot"), folder_of(None, "APPDATA")), (None, None));
    }

    #[test]
    fn timer_follows_the_request() {
        timer(true).unwrap();
        let on = timer_ms().unwrap();
        timer(false).unwrap();
        assert!(on < 0.6, "{on}");
    }

    /// The deny piece on a private folder: refused, then back to not existing.
    #[test]
    fn deny_and_back() {
        let d = std::env::temp_dir().join(format!("dh-deny-{}", std::process::id()));
        let p = d.display().to_string();
        let now = |s: &str| assert_eq!(read_deny(&p).unwrap(), Some(Val::Text(s.into())));
        now("absent");
        write_deny(&p, true, "denied").unwrap();
        now("denied");
        assert!(std::fs::write(d.join("x"), "x").is_err());
        write_deny(&p, true, "absent").unwrap();
        now("absent");
    }

    /// Reads this PC for real (nothing is written) and compares with what Windows' own tools say.
    #[test]
    fn reads_this_pc() {
        println!("HAGS {:?}", hags());
        let dir = std::env::temp_dir().join(format!("dh-opt-{}", std::process::id()));
        let e = Engine::new(catalog(), Box::new(Win), dir.join("j.json"));
        let s = e.status(false);
        assert_eq!(s.len(), catalog().items.len());
        let mut ids: Vec<_> = s.iter().collect();
        ids.sort_by_key(|x| x.0);
        for (id, st) in &ids {
            println!("{id}: {:?}", st.state);
        }
        assert!(!dir.exists(), "reading writes nothing");
        let deleted = "44415248-5542-4c41-4e00-0000000000ff";
        assert!(read_piece(&format!("cpu:{deleted}:CPMINCORES")) == Ok(None) && Win.plan_gone(deleted) && !Win.plan_gone(&guid_text(&active_plan().unwrap())));
        let plan = tool("powercfg.exe", &["/getactivescheme"]).unwrap();
        assert!(plan.to_lowercase().contains(&guid_text(&active_plan().unwrap())));
        for svc in ["WSearch", "lfsvc"] {
            if let Ok(q) = tool("sc.exe", &["qc", svc]) {
                let Some(Val::Text(ours)) = read_service(svc).unwrap() else { panic!("{svc}") };
                let line = q.lines().find(|l| l.contains("START_TYPE") || l.contains("TIPO_DE_INIC") || l.contains("INICIAL")).unwrap_or(&q).to_string();
                assert!(line.contains(&ours[..1]), "{svc}: {ours} vs {line}");
            }
        }
        let nic = primary_nic();
        println!("{nic:?} {:?} {:?}", nic.as_ref().map(|n| dns_servers(&n.0)), nic.as_ref().map(|n| read_piece(&format!("dns:{}", n.0))));
        if let Some((guid, name)) = nic {
            let ps = proc::ps("(Get-NetAdapter -InterfaceIndex (Get-NetRoute -DestinationPrefix 0.0.0.0/0 | Sort-Object {$_.RouteMetric+$_.InterfaceMetric})[0].ifIndex | ForEach-Object {$_.InterfaceGuid+'|'+$_.Name+'|'+((Get-DnsClientServerAddress -InterfaceIndex $_.ifIndex -AddressFamily IPv4).ServerAddresses -join ',')})", LIMIT).unwrap();
            assert_eq!(ps.trim().to_lowercase(), format!("{guid}|{name}|{}", dns_servers(&guid).join(",")).to_lowercase());
        }
        println!("{:?}", TCP.map(|t| (t.0, read_piece(&format!("tcp:{}", t.0)))));
        let f = e.sys.facts();
        println!("{f:?}");
        assert!(f.build >= 10240 && f.ram_kb > 1_000_000 && (!f.gpus.is_empty() || server()));
        assert!(s.values().filter(|s| matches!(s.state, State::On | State::Off | State::Partial(..))).count() > 80);
    }
}
