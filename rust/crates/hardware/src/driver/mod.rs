//! The drivers of this PC: what each device has, what is newer or missing, and the installation. From Windows Update, the
//! Microsoft Update Catalog, NVIDIA and AMD. Everything comes over HTTPS from the official servers, or from the person in
//! Intel's case, and only runs with the publisher's valid signature.
mod areas;
mod backup;
mod camera;
mod catalog;
mod darkos;
mod install;
mod page;
mod picture;
mod plan;
mod repair;
mod search;
mod store;
mod versions;

pub use page::Page;

use crate::pnp;
use crate::undo::{self, Set};
use plan::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

const WU: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate";
const DO: &str = r"SOFTWARE\Policies\Microsoft\Windows\DeliveryOptimization";
const SERVICES: [&str; 5] = ["wuauserv", "bits", "dosvc", "cryptsvc", "trustedinstaller"];
const POLICIES: [&str; 2] = ["ExcludeWUDriversInQualityUpdate", "DoNotConnectToWindowsUpdateInternetLocations"];
/// What was switched on for Windows Update, until it is put back.
const WU_UNDO: &str = "driver-wu-undo";
/// The person stopped it. The page puts it into words.
const CANCELLED: &str = "cancelled";

#[derive(Clone, Copy, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Status {
    Queued,
    Downloading(u64, Option<u64>),
    Checking,
    Installing,
    Done,
    /// In place, and used from the next start of Windows on.
    Reboot,
    /// Windows kept the driver that was there: the same one, or one that fits better.
    Kept,
    /// Windows Update does not offer it any more.
    Gone,
    Failed,
    /// The maker's own window is open and the rest is up to the person.
    Opened,
}

/// Searching, the check in the background and every change happen one at a time: each may switch Windows Update on and
/// back, and nobody should look while a driver is being changed.
static ONE: Mutex<()> = Mutex::new(());
/// Somebody waits for `ONE`: the check in the background gives way at once.
static HURRY: AtomicBool = AtomicBool::new(false);
fn alone() -> MutexGuard<'static, ()> {
    HURRY.store(true, Relaxed);
    let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    HURRY.store(false, Relaxed);
    one
}

/// A request cannot be interrupted: it runs aside, and when the person stops it is told to end and left behind.
/// `tick` is called all along.
fn aside<T: Send + 'static>(stop: &AtomicBool, mut tick: impl FnMut(), f: impl FnOnce(&AtomicBool) -> Result<T, String> + Send + 'static) -> Result<T, String> {
    let ((tx, rx), gone) = (channel(), Arc::new(AtomicBool::new(false)));
    let g = gone.clone();
    std::thread::spawn(move || tx.send(f(&g)));
    loop {
        match rx.recv_timeout(Duration::from_millis(40)) {
            Err(RecvTimeoutError::Timeout) if stop.load(Relaxed) => {
                gone.store(true, Relaxed);
                return Err(CANCELLED.into());
            }
            Err(RecvTimeoutError::Timeout) => tick(),
            r => return r.unwrap_or(Err("--".into())),
        }
    }
}

fn reg<T: winreg::types::FromRegValue>(path: &str, name: &str) -> Option<T> {
    RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(path).ok()?.get_value(name).ok()
}
fn never() -> &'static AtomicBool {
    static NO: AtomicBool = AtomicBool::new(false);
    &NO
}
fn windows_dir() -> PathBuf {
    std::env::var_os("SystemRoot").map_or(PathBuf::from(r"C:\Windows"), PathBuf::from)
}
fn system32(exe: &str) -> PathBuf {
    windows_dir().join("System32").join(exe)
}

/// Everything plugged in, by the device manager.
fn devices() -> Vec<Device> {
    use windows::Win32::Devices::Properties::*;
    let mut said = vec![];
    let mut l: Vec<Device> = pnp::present().iter().filter_map(|id| pnp::node(id, false)).filter_map(|n| {
        let code = n.problem()?;
        let name = [DEVPKEY_Device_FriendlyName, DEVPKEY_Device_DeviceDesc, DEVPKEY_Device_BusReportedDeviceDesc].iter().map(|k| n.text(k)).find(|s| !s.is_empty()).unwrap_or_default();
        let ids = [n.list(&DEVPKEY_Device_HardwareIds), n.list(&DEVPKEY_Device_CompatibleIds)].concat();
        let mut d = Device::new(Raw { name, class: n.text(&DEVPKEY_Device_Class), service: n.text(&DEVPKEY_Device_Service), provider: n.text(&DEVPKEY_Device_DriverProvider), code, ids, id: n.id.clone() });
        d.version = n.text(&DEVPKEY_Device_DriverVersion);
        d.maker = n.text(&DEVPKEY_Device_Manufacturer);
        d.inf = n.text(&DEVPKEY_Device_DriverInfPath);
        d.since = n.time(&DEVPKEY_Device_InstallDate).unwrap_or(0);
        // the drivers that come with Windows all carry the same day of 2006
        d.date = n.time(&DEVPKEY_Device_DriverDate).and_then(chrono::DateTime::from_timestamp_millis).map(|t| t.format("%Y-%m-%d").to_string()).filter(|d| d != "2006-06-21").unwrap_or_default();
        let key = n.text(&DEVPKEY_Device_Driver);
        if d.display && !key.is_empty() {
            d.vram = reg::<u64>(&format!(r"SYSTEM\CurrentControlSet\Control\Class\{key}"), "HardwareInformation.qwMemorySize").unwrap_or(0);
        }
        // the first half is empty for what is built in
        d.unit = n.guid(&DEVPKEY_Device_ContainerId).filter(|c| *c as u64 != 0).unwrap_or(0);
        said.push(n.text(&DEVPKEY_Device_BusReportedDeviceDesc));
        Some(d)
    }).collect();
    real_names(&mut l, &said);
    l
}

fn reboot_pending() -> bool {
    let k = RegKey::predef(HKEY_LOCAL_MACHINE);
    [r"SOFTWARE\Microsoft\Windows\CurrentVersion\Component Based Servicing\RebootPending", r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired"].iter().any(|p| k.open_subkey(p).is_ok())
}

fn blockers() -> Vec<Blocker> {
    let on = |n| reg::<u32>(WU, n) == Some(1);
    let mut b = vec![];
    if undo::start_type("wuauserv") == Some(4) {
        b.push(Blocker::Service);
    }
    if on("ExcludeWUDriversInQualityUpdate") {
        b.push(Blocker::Drivers);
    }
    if on("DoNotConnectToWindowsUpdateInternetLocations") {
        b.push(Blocker::Internet);
    }
    b
}

/// Windows Update is still on because of DarkHub: it closed halfway, or Windows refused to put it back.
fn left_on() -> bool {
    undo::pending(WU_UNDO)
}
/// Switches on what Windows Update needs. `policies`: also what forbids it to look for drivers. Only with `ONE` held.
fn unlock(policies: bool) -> Result<(), String> {
    let mut s: Vec<Set> = SERVICES.iter().filter(|n| undo::start_type(n) == Some(4)).map(|n| Set::start(n, 3)).collect();
    if policies {
        s.extend(POLICIES.iter().filter(|n| reg::<u32>(WU, n) == Some(1)).map(|n| Set::dword(WU, n, Some(0))));
    }
    undo::apply(WU_UNDO, &s)
}
fn lock() -> Result<(), String> {
    for s in dh_core::settings::load::<Vec<Set>>(WU_UNDO) {
        if let Set::Start { service, .. } = s {
            undo::stop(&service);
        }
    }
    undo::revert(WU_UNDO, ours)
}
fn ours(s: &Set) -> bool {
    match s {
        Set::Start { service, start } => SERVICES.contains(&service.as_str()) && *start == 4,
        Set::Reg { machine, path, name, .. } => *machine && ((path == WU && POLICIES.contains(&name.as_str())) || (path == DO && name == "DODownloadMode")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn this_pc() {
        let t = std::time::Instant::now();
        let d = devices();
        println!("{} devices in {:?}; {:?} reboot {}", d.len(), t.elapsed(), blockers(), reboot_pending());
        for a in areas::areas(&d, &[]) {
            println!("{:?} {:?} {:?}", a.kind, a.state, a.devices.iter().map(|n| (&d[*n].name, d[*n].shown(), &d[*n].date, &d[*n].inf)).collect::<Vec<_>>());
        }
        assert!(d.iter().any(|d| d.display) && d.iter().any(|d| d.class == "System" && !d.inf.is_empty()));
    }
    #[test]
    fn puts_back_only_its_own() {
        assert!(ours(&Set::start("dosvc", 4)) && ours(&Set::dword(WU, POLICIES[0], Some(1))) && ours(&Set::dword(DO, "DODownloadMode", None)));
        assert!(!ours(&Set::start("dosvc", 2)) && !ours(&Set::start("WinDefend", 4)) && !ours(&Set::dword(WU, "x", Some(1))) && !ours(&Set::text(false, WU, POLICIES[0], "")));
    }
    /// DarkHub closed with Windows Update switched on: the next start puts it back.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_update_left_on() {
        dh_core::sys::only_in_vm();
        let was = undo::start_type("wuauserv").unwrap();
        undo::set_start("wuauserv", windows::Win32::System::Services::SERVICE_DISABLED, false).unwrap();
        unlock(false).unwrap();
        assert_eq!((undo::start_type("wuauserv"), left_on()), (Some(3), true));
        dh_core::Page::start(&mut Page::default(), &eframe::egui::Context::default());
        for _ in 0..60 {
            if !left_on() {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        assert_eq!((undo::start_type("wuauserv"), left_on()), (Some(4), false));
        undo::set_start("wuauserv", windows::Win32::System::Services::SERVICE_START_TYPE(was), false).unwrap();
    }
}
