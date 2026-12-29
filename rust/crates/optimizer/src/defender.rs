//! Real-time protection of Microsoft Defender, only through what Microsoft documents (preference and policy). Tamper Protection
//! is never worked around: while it is on, DarkHub changes nothing and says where the user can turn it off.
//! `restore` brings Defender back where a Windows image switched it off; every screen that offers that calls it.
use crate::engine::{Engine, Val};
use crate::win;
use dh_core::{proc, settings};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;
use sysops_core::{reg, values::split_key};

const ITEM: &str = "group:defenderPolicy";
const DARKOS: &str = r"HKLM\SOFTWARE\DarkOS";
const POLICY: &str = r"HKLM\SOFTWARE\Policies\Microsoft\Windows Defender";
const REAL_TIME: &str = r"HKLM\SOFTWARE\Policies\Microsoft\Windows Defender\Real-Time Protection";

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Status {
    /// `None`: Defender did not answer.
    pub realtime: Option<bool>,
    pub tamper: Option<bool>,
    pub running: bool,
    /// Another antivirus that is on: with it, Defender stands aside.
    pub other: String,
    #[serde(skip)]
    pub policy: bool,
    /// See `off`.
    #[serde(skip)]
    pub removed: bool,
}

pub fn status() -> Result<Status, String> {
    let out = proc::ps(r"$s=Get-CimInstance -Namespace Root\Microsoft\Windows\Defender -ClassName MSFT_MpComputerStatus -ErrorAction SilentlyContinue
$o=@(Get-CimInstance -Namespace Root\SecurityCenter2 -ClassName AntiVirusProduct -ErrorAction SilentlyContinue | Where-Object {$_.displayName -notmatch 'Defender' -and ($_.productState -band 0x1000)} | ForEach-Object {$_.displayName})
[pscustomobject]@{other=($o -join ', ');realtime=$s.RealTimeProtectionEnabled;tamper=$s.IsTamperProtected;running=((Get-Service WinDefend -ErrorAction SilentlyContinue).Status -eq 'Running')} | ConvertTo-Json -Compress", Duration::from_secs(60))?;
    let mut s: Status = serde_json::from_str(out.trim()).map_err(|e| e.to_string())?;
    s.policy = win::dword(REAL_TIME, "DisableRealtimeMonitoring") == Some(1);
    s.removed = off();
    if s.realtime.is_none() && !s.running {
        s.realtime = Some(false);
    }
    // the value Windows Security writes; the CIM class is not there when the service is stopped
    s.tamper = s.tamper.or_else(|| win::dword(r"HKLM\SOFTWARE\Microsoft\Windows Defender\Features", "TamperProtection").map(|v| v & 1 == 1));
    Ok(s)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum No {
    /// Already as asked.
    Already,
    Tamper,
}

/// Why nothing should be changed now.
pub fn refuses(s: &Status, on: bool) -> Option<No> {
    if !on && s.realtime == Some(false) {
        Some(No::Already)
    } else if !on && s.tamper != Some(false) {
        // unknown counts as on
        Some(No::Tamper)
    } else {
        None
    }
}

fn prefer(on: bool) -> Result<(), String> {
    proc::ps(&format!("Set-MpPreference -DisableRealtimeMonitoring ${} -ErrorAction Stop", !on), Duration::from_secs(30)).map(drop)
}

/// Waits for Defender itself to confirm; the registry is not the proof.
fn wait(on: bool) -> bool {
    (0..5).any(|_| {
        std::thread::sleep(Duration::from_millis(2500));
        status().is_ok_and(|s| s.realtime == Some(on))
    })
}

pub fn set(e: &Engine, on: bool) -> Result<(), String> {
    if on {
        // without its services, taking the policy out would only look as if it had worked
        if off() {
            return Err(STILL_OFF.into());
        }
        if e.holds(ITEM) {
            e.undo(ITEM)?;
        } else if status()?.policy {
            e.reset(ITEM)?;
        }
        prefer(true)?;
        return if wait(true) { Ok(()) } else { Err(STILL_OFF.into()) };
    }
    match refuses(&status()?, false) {
        Some(No::Already) => return Ok(()),
        Some(No::Tamper) => return Err("tamper".into()),
        None => {}
    }
    e.apply(ITEM)?;
    let r = prefer(false).and_then(|()| if wait(false) { Ok(()) } else { Err("Defender kept the protection on".into()) });
    if let Err(why) = r {
        // no effect: nothing half done stays behind
        let back = prefer(true).and(e.undo(ITEM).map(drop));
        return Err(back.err().map_or(why.clone(), |b| format!("{why}; {b}")));
    }
    Ok(())
}

/// Only the pause of Windows Security, without the policy of `set`: Windows itself ends it after a while.
pub fn pause() -> Result<(), String> {
    match refuses(&status()?, false) {
        Some(No::Already) => return Ok(()),
        Some(No::Tamper) => return Err("tamper".into()),
        None => {}
    }
    prefer(false)?;
    if wait(false) { Ok(()) } else { Err("Defender kept the protection on".into()) }
}

const STILL_OFF: &str = "Defender still says it is off";

// ---- a Windows whose image came with Defender switched off

/// Start type of each service as Windows 11 ships it, from its own component manifests (26100).
const SERVICES: [(&str, u32); 13] = [("WinDefend", 2), ("MDCoreSvc", 2), ("WdNisSvc", 3), ("Sense", 3), ("WdBoot", 0), ("WdFilter", 0), ("WdNisDrv", 3), ("MsSecFlt", 3), ("MsSecWfp", 3), ("MsSecCore", 0), ("SecurityHealthService", 3), ("webthreatdefsvc", 3), ("webthreatdefusersvc", 2)];
/// What keeps Defender off. The other values there are choices (exclusions, what is sent to Microsoft) and stay.
const BLOCKS: [(&str, &[&str]); 3] = [
    (POLICY, &["DisableAntiSpyware", "DisableAntiVirus", "DisableRoutinelyTakingAction", "ServiceKeepAlive"]),
    (REAL_TIME, &["DisableRealtimeMonitoring", "DisableBehaviorMonitoring", "DisableOnAccessProtection", "DisableScanOnRealtimeEnable", "DisableIOAVProtection", "DisableScriptScanning", "DisableIntrusionPreventionSystem", "DisableInformationProtectionControl", "DisableRawWriteNotification"]),
    (DARKOS, &["DefenderRemovedOffline"]),
];
/// The rest of what the DarkOS image set: only undone where that image says so, elsewhere these are choices of the person.
const IMAGE: [(&str, &[&str]); 2] = [
    (r"HKLM\SOFTWARE\Policies\Microsoft\Windows Defender\Spynet", &["SpynetReporting", "SubmitSamplesConsent"]),
    (r"HKLM\SOFTWARE\Policies\Microsoft\Windows Defender Security Center\Notifications", &["DisableNotifications"]),
];
/// Its scheduled tasks, which the image switched off as well.
const TASKS: [&str; 4] = ["Windows Defender Cache Maintenance", "Windows Defender Cleanup", "Windows Defender Scheduled Scan", "Windows Defender Verification"];
/// The tasks `restore` switched on, in the data folder.
const TASKS_ON: &str = "defender-tasks";
/// The icon beside the clock, which the image took out of the start of Windows.
const TRAY: (&str, &str, &str) = (r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run", "SecurityHealth", r"%windir%\system32\SecurityHealthSystray.exe");
/// What was there before `restore`, in the data folder.
const RECORD: &str = "defender-before";

fn service(name: &str) -> String {
    format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{name}")
}

/// The program in the command line of a service.
fn program(line: &str) -> PathBuf {
    let l = win::expand(line.trim());
    let end = l.to_ascii_lowercase().find(".exe").map_or(l.len(), |i| i + 4);
    l[..end].trim_start_matches('"').into()
}

/// Defender is in this Windows, whether it runs or not.
fn here() -> bool {
    win::text(&service("WinDefend"), "ImagePath").is_some_and(|p| program(&p).is_file())
}

/// It is here with its services switched off: nothing that turns the protection on works before `restore`.
pub fn off() -> bool {
    win::dword(&service("WinDefend"), "Start") == Some(4) && here()
}

/// A number in the registry; `None`: the value is not there.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Value {
    key: String,
    name: String,
    data: Option<u32>,
}
impl Value {
    fn now(key: &str, name: &str) -> Self {
        Self { key: key.into(), name: name.into(), data: win::dword(key, name) }
    }
    fn put(&self) -> Result<(), String> {
        match self.data {
            Some(v) => win::set_dword(&self.key, &self.name, v),
            None => split_key(&self.key).ok_or_else(|| "invalid key".into()).and_then(|k| reg::delete_value(&k, &self.name)),
        }.map_err(|e| format!("{} {}: {e}", self.key, self.name))
    }
    /// The record is in the folder of the person: only what `restore` changes goes back into the registry.
    fn ours(&self) -> bool {
        let start = self.name == "Start" && self.data.is_some_and(|v| v <= 4) && SERVICES.iter().any(|s| service(s.0) == self.key);
        start || BLOCKS.iter().chain(&IMAGE).any(|b| b.0 == self.key && b.1.contains(&&*self.name))
    }
}

/// All of them, or none.
fn put(to: &[Value]) -> Result<(), String> {
    let before: Vec<Value> = to.iter().map(|v| Value::now(&v.key, &v.name)).collect();
    for (n, v) in to.iter().enumerate() {
        if let Err(e) = v.put() {
            let left: Vec<String> = before[..n].iter().filter_map(|b| b.put().err()).collect();
            return Err([vec![e], left].concat().join("; "));
        }
    }
    Ok(())
}

/// What has to change for Defender to start, each value as it should be: services that are off and policies against it.
fn needed() -> Vec<Value> {
    let start = |(name, usual): &(&str, u32)| {
        let now = Value::now(&service(name), "Start");
        // what the DarkOS image kept from before, when it kept it
        let kept = win::dword(&format!(r"{DARKOS}\DefenderServiceStart"), name).filter(|v| *v < 4);
        (now.data == Some(4)).then(|| Value { data: kept.or(Some(*usual)), ..now })
    };
    let image = win::dword(DARKOS, "DefenderRemovedOffline") == Some(1);
    let blocks = BLOCKS.iter().chain(IMAGE.iter().filter(|_| image)).flat_map(|(key, names)| names.iter().map(|n| Value::now(key, n))).filter(|v| v.data.is_some()).map(|v| Value { data: None, ..v });
    SERVICES.iter().filter_map(start).chain(blocks).collect()
}

fn record() -> Vec<Value> {
    let mut l: Vec<Value> = settings::load(RECORD);
    l.retain(Value::ours);
    l
}

fn task(name: &str) -> String {
    format!(r"task:\Microsoft\Windows\Windows Defender\{name}")
}

/// What goes with the services. None of it keeps the protection from working, so what fails here stops nothing.
fn companions(on: bool) {
    if on {
        let off = |n: &&str| win::read_piece(&task(n)).is_ok_and(|v| v == Some(Val::Text("off".into())));
        let mut done: Vec<String> = settings::load(TASKS_ON);
        done.extend(TASKS.iter().filter(|n| off(n) && win::write_piece(&task(n), "on").is_ok()).map(|n| n.to_string()));
        if !done.is_empty() {
            let _ = settings::save(TASKS_ON, &done);
        }
        if win::text(TRAY.0, TRAY.1).is_none() && let Some(k) = split_key(TRAY.0) {
            let line: Vec<u8> = TRAY.2.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            let _ = reg::set_raw(&k, TRAY.1, 2, &line);
        }
        return;
    }
    let done: Vec<String> = settings::load(TASKS_ON);
    for n in TASKS.iter().filter(|n| done.iter().any(|d| d == *n)) {
        let _ = win::write_piece(&task(n), "off");
    }
    if !done.is_empty() {
        let _ = split_key(TRAY.0).map(|k| reg::delete_value(&k, TRAY.1));
        let _ = settings::save(TASKS_ON, &Vec::<String>::new());
    }
}

/// Is there something for `undo`? Reads the disk.
pub fn restored() -> bool {
    !record().is_empty()
}

/// Brings Defender back, whoever switched it off: its services and the policies against it go together, and what was there is
/// recorded first. True: the protection starts with the next restart.
pub fn restore() -> Result<bool, String> {
    if !here() {
        return Err("Defender is not in this Windows".into());
    }
    let (was_off, to) = (off(), needed());
    if !to.is_empty() {
        let old = record();
        // of two times in a row, what was there before the first one is the original
        let new = to.iter().filter(|v| !old.iter().any(|o| o.key == v.key && o.name == v.name)).map(|v| Value::now(&v.key, &v.name));
        let all: Vec<Value> = old.iter().cloned().chain(new).collect();
        settings::save(RECORD, &all).map_err(|e| e.to_string())?;
        if let Err(e) = put(&to) {
            let _ = settings::save(RECORD, &old); // nothing changed: a record too many only offers an undo that does nothing
            return Err(e);
        }
    }
    companions(true);
    if was_off {
        return Ok(true);
    }
    let s = status()?;
    if s.running && s.realtime != Some(true) {
        prefer(true)?;
        if !wait(true) {
            return Err(STILL_OFF.into());
        }
    }
    Ok(!s.running)
}

/// Defender as it was before `restore`, from the next restart on.
pub fn undo() -> Result<(), String> {
    let old = record();
    if old.is_empty() {
        return Err("nothing recorded".into());
    }
    let s = status()?;
    if s.running && s.tamper != Some(false) {
        return Err("tamper".into());
    }
    put(&old)?;
    companions(false);
    settings::save(RECORD, &Vec::<Value>::new()).map_err(|e| e.to_string())
}

/// `restore` for the button that only shows where a restart is needed.
pub fn restore_image() -> Result<(), String> {
    restore().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_goes_around_tamper_protection() {
        let s = |realtime, tamper| Status { realtime, tamper, ..Default::default() };
        assert_eq!(refuses(&s(Some(true), Some(true)), false), Some(No::Tamper));
        assert_eq!(refuses(&s(Some(true), None), false), Some(No::Tamper), "unknown counts as on");
        assert_eq!(refuses(&s(Some(true), Some(false)), false), None);
        assert_eq!(refuses(&s(Some(false), Some(true)), false), Some(No::Already));
        assert_eq!(refuses(&s(Some(false), Some(true)), true), None);
    }
    #[test]
    fn reads_the_real_state() {
        println!("{:?} needed {:?}", status().unwrap(), needed().iter().map(|v| (&v.key, &v.name, v.data)).collect::<Vec<_>>());
        assert!(needed().iter().all(Value::ours));
    }
    #[test]
    fn finds_the_program_of_a_service() {
        let p = |s| program(s).display().to_string();
        assert_eq!(p(r#""C:\Program Files\Windows Defender\MsMpEng.exe""#), r"C:\Program Files\Windows Defender\MsMpEng.exe");
        assert_eq!(p(r"C:\a b\X.EXE -k net"), r"C:\a b\X.EXE");
        assert!(program(r"%SystemRoot%\System32\svchost.exe -k x").is_file());
    }
    #[test]
    fn all_values_go_or_none() {
        let key = format!(r"HKCU\Software\DarkHubNativeTest{}def", std::process::id());
        let v = |name: &str, data| Value { key: key.clone(), name: name.into(), data };
        put(&[v("a", Some(1)), v("b", Some(2))]).unwrap();
        let there = || [win::dword(&key, "a"), win::dword(&key, "b")];
        assert_eq!(there(), [Some(1), Some(2)]);
        let bad = Value { key: "nowhere".into(), name: "x".into(), data: Some(1) };
        assert!(put(&[v("a", Some(9)), v("b", None), bad]).is_err());
        assert_eq!(there(), [Some(1), Some(2)], "put back");
        put(&[v("a", None), v("b", None)]).unwrap();
        assert_eq!(there(), [None, None]);
        let _ = reg::delete_key(&split_key(&key).unwrap());
    }
    #[test]
    fn a_changed_record_reaches_nothing_else() {
        let v = |key: &str, name: &str, data| Value { key: key.into(), name: name.into(), data }.ours();
        assert!(v(&service("WinDefend"), "Start", Some(4)) && v(POLICY, "DisableAntiSpyware", Some(1)) && v(REAL_TIME, "DisableIOAVProtection", None) && v(IMAGE[0].0, "SpynetReporting", Some(0)));
        assert!(!v(&service("WinDefend"), "ImagePath", Some(4)) && !v(&service("WinDefend"), "Start", Some(9)) && !v(&service("Schedule"), "Start", Some(4)) && !v(r"HKLM\SOFTWARE\x", "Start", Some(4)) && !v(POLICY, "Exclusions", Some(1)));
    }

    /// The whole way of an image with Defender switched off, with a restart after each step: `DH_STEP` is "restore", "works", "undo", "off".
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_restore_and_undo() {
        dh_core::sys::only_in_vm();
        println!("{:?}", status());
        match std::env::var("DH_STEP").unwrap().as_str() {
            "restore" => {
                assert!(off(), "the VM is not such an image");
                assert!(restore().unwrap(), "asks for a restart");
                assert!(!off() && restored() && needed().is_empty());
            }
            "works" => {
                let s = status().unwrap();
                assert!(s.running && s.realtime == Some(true) && !s.policy);
                assert!(!restore().unwrap(), "already there: no restart");
            }
            // Tamper Protection starts by itself: turn it off by hand in Windows Security between the two calls
            "undo" => match undo() {
                Err(e) => assert_eq!((e.as_str(), restored(), off()), ("tamper", true, false)),
                Ok(()) => assert!(!restored() && off()),
            },
            _ => {
                let s = status().unwrap();
                assert!(off() && !s.running && s.removed);
            }
        }
    }
}
