//! Registry values and service start types changed for a while or by a repair. What was there goes to a file first, so
//! it can be put back even after a crash.
use serde::{Deserialize, Serialize};
use windows::Win32::System::Services::*;
use windows::core::{HSTRING, PCWSTR};
use winreg::enums::*;
use winreg::{HKEY, RegKey, RegValue};

/// Type and bytes, exactly as stored. `None`: the value does not exist.
type Value = Option<(u32, Vec<u8>)>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Set {
    Reg { machine: bool, path: String, name: String, value: Value },
    /// 2 automatic, 3 manual, 4 disabled.
    Start { service: String, start: u32 },
}

const TYPES: [RegType; 6] = [REG_SZ, REG_EXPAND_SZ, REG_BINARY, REG_DWORD, REG_MULTI_SZ, REG_QWORD];

impl Set {
    pub fn dword(path: &str, name: &str, v: Option<u32>) -> Self {
        Set::Reg { machine: true, path: path.into(), name: name.into(), value: v.map(|v| (REG_DWORD as u32, v.to_le_bytes().to_vec())) }
    }
    pub fn text(machine: bool, path: &str, name: &str, v: &str) -> Self {
        Set::Reg { machine, path: path.into(), name: name.into(), value: Some((REG_SZ as u32, v.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())) }
    }
    pub fn start(service: &str, start: u32) -> Self {
        Set::Start { service: service.into(), start }
    }
    /// The same place as it is now. `None`: that service does not exist.
    fn now(&self) -> Result<Option<Set>, String> {
        Ok(Some(match self {
            Set::Reg { machine, path, name, .. } => {
                let value = match key(*machine, path, KEY_READ).and_then(|k| k.get_raw_value(name)) {
                    Ok(v) => Some((v.vtype as u32, v.bytes)),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => return Err(format!("{path}: {e}")),
                };
                Set::Reg { machine: *machine, path: path.clone(), name: name.clone(), value }
            }
            Set::Start { service, .. } => match start_type(service) {
                Some(start) => Set::Start { service: service.clone(), start },
                None => return Ok(None),
            },
        }))
    }
    fn same_place(&self, o: &Set) -> bool {
        match (self, o) {
            (Set::Reg { machine: a, path: b, name: c, .. }, Set::Reg { machine: d, path: e, name: f, .. }) => (a, b, c) == (d, e, f),
            (Set::Start { service: a, .. }, Set::Start { service: b, .. }) => a == b,
            _ => false,
        }
    }
    fn write(&self) -> Result<(), String> {
        match self {
            Set::Reg { machine, path, name, value } => {
                let r = match value {
                    Some((kind, bytes)) => {
                        let vtype = TYPES.iter().find(|t| (*t).clone() as u32 == *kind).ok_or(format!("{path}: type {kind}"))?.clone();
                        {
                            let (root, path) = place(*machine, path);
                            RegKey::predef(root).create_subkey(path).and_then(|k| k.0.set_raw_value(name, &RegValue { bytes: bytes.clone(), vtype }))
                        }
                    }
                    None => match key(*machine, path, KEY_SET_VALUE).and_then(|k| k.delete_value(name)) {
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                        r => r,
                    },
                };
                r.map_err(|e| format!("{path}: {e}"))
            }
            Set::Start { service, start } => {
                // some protected services refuse this but allow the registry, which counts from the next start of Windows
                set_start(service, SERVICE_START_TYPE(*start), false).or_else(|e| Set::dword(&format!(r"SYSTEM\CurrentControlSet\Services\{service}"), "Start", Some(*start)).write().map_err(|_| format!("{service}: {e}")))
            }
        }
    }
}

/// Where a key is. What belongs to a person is of who signed in to Windows, also when DarkHub was opened with the password of
/// another account: it is never the one that lent the password.
pub fn place(machine: bool, path: &str) -> (HKEY, String) {
    place_of(machine, path, dh_optimizer::win::person())
}
fn place_of(machine: bool, path: &str, who: Option<&str>) -> (HKEY, String) {
    match who {
        _ if machine => (HKEY_LOCAL_MACHINE, path.into()),
        Some(who) => (HKEY_USERS, format!(r"{who}\{path}")),
        None => (HKEY_CURRENT_USER, path.into()),
    }
}
/// An open key of the PC, or of the person.
pub fn key(machine: bool, path: &str, access: u32) -> std::io::Result<RegKey> {
    let (root, path) = place(machine, path);
    RegKey::predef(root).open_subkey_with_flags(path, access)
}

pub fn pending(file: &str) -> bool {
    !dh_core::settings::load::<Vec<Set>>(file).is_empty()
}

/// Makes the changes that are not that way already. The file keeps what was there before the first of them.
pub fn apply(file: &str, sets: &[Set]) -> Result<(), String> {
    let mut was: Vec<Set> = dh_core::settings::load(file);
    let mut todo = vec![];
    for s in sets {
        let Some(now) = s.now()? else { continue };
        if now != *s {
            todo.push(s);
            if !was.iter().any(|w| w.same_place(s)) {
                was.push(now);
            }
        }
    }
    if todo.is_empty() {
        return Ok(());
    }
    dh_core::settings::save(file, &was).map_err(|e| e.to_string())?;
    todo.into_iter().try_for_each(Set::write)
}

/// Puts everything back. What fails stays in the file, for another try. Any program of the user can write that file and
/// this may run as administrator, so only the places in `ours` are touched.
pub fn revert(file: &str, ours: impl Fn(&Set) -> bool) -> Result<(), String> {
    let mut why = vec![];
    let mut left: Vec<Set> = dh_core::settings::load(file);
    if left.is_empty() {
        return Ok(());
    }
    left.retain(|s| ours(s) && match s.write() {
        Ok(()) => false,
        Err(e) => {
            why.push(e);
            true
        }
    });
    dh_core::settings::save(file, &left).map_err(|e| e.to_string())?;
    if why.is_empty() { Ok(()) } else { Err(why.join("; ")) }
}

pub fn start_type(service: &str) -> Option<u32> {
    key(true, &format!(r"SYSTEM\CurrentControlSet\Services\{service}"), KEY_READ).ok()?.get_value("Start").ok()
}

struct Handle(SC_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}
fn open(service: &str, access: u32) -> windows::core::Result<Handle> {
    unsafe {
        let m = Handle(OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)?);
        OpenServiceW(m.0, &HSTRING::from(service), access).map(Handle)
    }
}

pub fn set_start(service: &str, start: SERVICE_START_TYPE, delayed: bool) -> windows::core::Result<()> {
    let s = open(service, SERVICE_CHANGE_CONFIG)?;
    let n = PCWSTR::null();
    unsafe {
        ChangeServiceConfigW(s.0, ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE), start, SERVICE_ERROR(SERVICE_NO_CHANGE), n, n, None, n, n, n, n)?;
        if delayed {
            let d = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: true.into() };
            ChangeServiceConfig2W(s.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some((&raw const d).cast()))?;
        }
    }
    Ok(())
}

fn state(service: &str) -> Option<SERVICE_STATUS> {
    let mut st = SERVICE_STATUS::default();
    let s = open(service, SERVICE_QUERY_STATUS).ok()?;
    unsafe { QueryServiceStatus(s.0, &mut st) }.ok().map(|()| st)
}

/// Starts it and waits until it is there. `Err`: the Windows error code (1053 took too long, 1058 disabled, 1060 does not exist).
pub fn run(service: &str) -> Result<(), u32> {
    let code = |e: windows::core::Error| e.code().0 as u32 & 0xFFFF;
    let s = open(service, SERVICE_START).map_err(code)?;
    begin(|| unsafe { StartServiceW(s.0, None) }.map_err(code), || state(service).map(|s| (s.dwCurrentState, s.dwWin32ExitCode)), || std::thread::sleep(std::time::Duration::from_millis(250)))
}
/// Windows answers before the service is really there, and it may still give up. `look`: its state and why it stopped.
fn begin(mut start: impl FnMut() -> Result<(), u32>, mut look: impl FnMut() -> Option<(SERVICE_STATUS_CURRENT_STATE, u32)>, nap: impl Fn()) -> Result<(), u32> {
    // 1056: it is running, but also when it is still starting, or still closing
    const THERE: Result<(), u32> = Err(1056);
    let mut asked = start();
    for _ in 0..120 {
        if asked.is_err() && asked != THERE {
            return asked;
        }
        match look() {
            Some((SERVICE_STOPPED, _)) if asked == THERE => {
                asked = start(); // it has just closed
                continue;
            }
            Some((SERVICE_STOPPED, why)) if why != 0 => return Err(why),
            Some((SERVICE_START_PENDING | SERVICE_STOP_PENDING, _)) => nap(),
            _ => return Ok(()),
        }
    }
    Err(1053)
}

#[cfg(test)]
pub fn running(service: &str) -> bool {
    state(service).is_some_and(|s| s.dwCurrentState == SERVICE_RUNNING)
}

/// Asks it to stop and waits a little, until it has let go of its files. Services that refuse stay as they are.
pub fn stop(service: &str) {
    let mut st = SERVICE_STATUS::default();
    if let Ok(s) = open(service, SERVICE_STOP) {
        let _ = unsafe { ControlService(s.0, SERVICE_CONTROL_STOP, &mut st) };
        for _ in 0..40 {
            if state(service).is_none_or(|s| s.dwCurrentState == SERVICE_STOPPED) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// DarkHub opened with the password of an administrator changes the account of who is at the PC, not the administrator's.
    #[test]
    fn a_person_has_their_own_keys() {
        assert_eq!(place_of(false, r"Software\X", None), (HKEY_CURRENT_USER, r"Software\X".into()));
        assert_eq!(place_of(false, r"Software\X", Some("S-1-5-21-7-1001")), (HKEY_USERS, r"S-1-5-21-7-1001\Software\X".into()));
        assert_eq!(place_of(true, r"SOFTWARE\X", Some("S-1-5-21-7-1001")), (HKEY_LOCAL_MACHINE, r"SOFTWARE\X".into()));
    }
    #[test]
    fn changes_and_comes_back() {
        let (path, file) = (format!(r"Software\DarkHubNativeTest{}undo", std::process::id()), format!("test-undo-{}", std::process::id()));
        let k = RegKey::predef(HKEY_CURRENT_USER).create_subkey(&path).unwrap().0;
        k.set_value("old", &7u32).unwrap();
        let read = |n: &str| k.get_raw_value(n).ok().map(|v| (v.vtype as u32, v.bytes));
        let start = read("old");
        let sets = [Set::text(false, &path, "old", "Allow"), Set::text(false, &path, "new", "é")];
        apply(&file, &sets).unwrap();
        assert_eq!(k.get_value::<String, _>("new").unwrap(), "é");
        apply(&file, &[Set::text(false, &path, "old", "Deny")]).unwrap(); // the first state is the one kept
        assert!(pending(&file) && k.get_value::<String, _>("old").unwrap() == "Deny");
        revert(&file, |_| false).unwrap();
        assert!(!pending(&file) && k.get_value::<String, _>("old").unwrap() == "Deny");
        k.delete_value("new").unwrap();
        k.set_value("old", &7u32).unwrap();
        apply(&file, &sets).unwrap();
        revert(&file, |s| matches!(s, Set::Reg { path: p, .. } if *p == path)).unwrap();
        let end = (read("old"), read("new"), pending(&file));
        RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&path).unwrap();
        let _ = std::fs::remove_file(dh_core::settings::data_dir().join(format!("{file}.json")));
        assert_eq!(end, (start, None, false));
        apply(&file, &[Set::start("no such service", 3)]).unwrap();
        assert!(!pending(&file));
    }
    #[test]
    fn reads_services() {
        assert_eq!((start_type("no such service"), running("no such service")), (None, false));
        assert!(running("RpcSs") && start_type("RpcSs") == Some(2));
        assert_eq!(run("no such service"), Err(1060));
    }
    /// "Started" is said only of a service that is there, and one that was still closing is started again.
    #[test]
    fn a_service_is_waited_for() {
        const DOWN: (SERVICE_STATUS_CURRENT_STATE, u32) = (SERVICE_STOPPED, 0);
        let (up, coming, going) = ((SERVICE_RUNNING, 0), (SERVICE_START_PENDING, 0), (SERVICE_STOP_PENDING, 0));
        // what it answers to each start, what it looks like each time (the last one stays), and how many starts it took
        let go = |starts: &[Result<(), u32>], looks: &[(SERVICE_STATUS_CURRENT_STATE, u32)]| {
            let (mut n, mut k) = (0, 0);
            let r = begin(|| { n += 1; starts[(n - 1).min(starts.len() - 1)] }, || { k += 1; looks.get(k - 1).or(looks.last()).copied() }, || ());
            (r, n)
        };
        assert_eq!(go(&[Ok(())], &[coming, coming, up]), (Ok(()), 1));
        assert_eq!(go(&[Ok(())], &[coming, (SERVICE_STOPPED, 1067)]), (Err(1067), 1), "it gave up");
        assert_eq!(go(&[Ok(())], &[DOWN]), (Ok(()), 1), "it had nothing to do and left");
        assert_eq!(go(&[Err(1056)], &[up]), (Ok(()), 1));
        assert_eq!(go(&[Err(1056)], &[coming, (SERVICE_STOP_PENDING, 0), up]), (Ok(()), 1));
        assert_eq!(go(&[Err(1056), Ok(())], &[going, going, DOWN, coming, up]), (Ok(()), 2), "it was still closing");
        assert_eq!(go(&[Err(1056), Err(1058)], &[going, DOWN]), (Err(1058), 2));
        assert_eq!(go(&[Err(1058)], &[DOWN]), (Err(1058), 1));
        assert_eq!(go(&[Ok(())], &[coming]), (Err(1053), 1));
    }
}
