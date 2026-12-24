//! Finds and installs missing drivers: Windows Update, the Microsoft Update Catalog, NVIDIA and AMD. Everything comes
//! over HTTPS from the official servers, or from the user in Intel's case, and only runs with the publisher's valid
//! signature.
mod camera;
mod darkos;
mod catalog;
mod page;
mod plan;

pub use page::Page;

use crate::installer::{AdminDir, signers};
use crate::pnp;
use crate::undo::{self, Set};
use catalog::Catalog;
use dh_core::{proc, sys, web};
use plan::*;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

const WU: &str = r"SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate";
const DO: &str = r"SOFTWARE\Policies\Microsoft\Windows\DeliveryOptimization";
const SERVICES: [&str; 5] = ["wuauserv", "bits", "dosvc", "cryptsvc", "trustedinstaller"];
const POLICIES: [&str; 2] = ["ExcludeWUDriversInQualityUpdate", "DoNotConnectToWindowsUpdateInternetLocations"];
/// Details the page puts into words.
const NO_NEWER: &str = "no newer driver";
const NOT_FOR_DEVICE: &str = "not for this device";
const RESTORE: &str = "driver-restore";

/// The last restore point made here, so that going back is still offered after a restart.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Point {
    pub number: u32,
    /// Unix ms.
    pub at: i64,
}
/// The one written down, while Windows still has it. Only an administrator can ask Windows.
fn last_point() -> Option<Point> {
    let p: Point = dh_core::settings::load::<Option<Point>>(RESTORE)?;
    let gone = sys::elevated() && proc::ps(&format!("@(Get-ComputerRestorePoint -ErrorAction Stop | Where-Object {{ $_.SequenceNumber -eq {} -and $_.Description -eq 'DarkHub' }}).Count", p.number), Duration::from_secs(60)).is_ok_and(|n| n.trim() == "0");
    if gone {
        let _ = dh_core::settings::save(RESTORE, &None::<Point>); // asked again next time
        return None;
    }
    Some(p)
}

/// What was switched on for Windows Update, until it is put back.
const WU_UNDO: &str = "driver-wu-undo";

fn reg<T: winreg::types::FromRegValue>(path: &str, name: &str) -> Option<T> {
    RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(path).ok()?.get_value(name).ok()
}

/// Everything plugged in, by the device manager; graphics cards and devices with a problem a driver can fix.
fn devices() -> Vec<Device> {
    use windows::Win32::Devices::Properties::*;
    pnp::ids(None).iter().filter_map(|id| pnp::node(id, false)).filter_map(|n| {
        let code = n.problem()?;
        let class = n.text(&DEVPKEY_Device_Class);
        if code == 0 && class != "Display" {
            return None;
        }
        let name = [DEVPKEY_Device_FriendlyName, DEVPKEY_Device_DeviceDesc, DEVPKEY_Device_BusReportedDeviceDesc].iter().map(|k| n.text(k)).find(|s| !s.is_empty()).unwrap_or_default();
        let ids = [n.list(&DEVPKEY_Device_HardwareIds), n.list(&DEVPKEY_Device_CompatibleIds)].concat();
        let mut d = Device::new(Raw { name, class, service: n.text(&DEVPKEY_Device_Service), provider: n.text(&DEVPKEY_Device_DriverProvider), code, ids, id: n.id.clone() });
        if d.reason.is_none() && !d.display {
            return None;
        }
        d.version = n.text(&DEVPKEY_Device_DriverVersion);
        d.date = n.time(&DEVPKEY_Device_DriverDate).and_then(chrono::DateTime::from_timestamp_millis).map_or(String::new(), |t| t.format("%Y-%m-%d").to_string());
        let key = n.text(&DEVPKEY_Device_Driver);
        if d.display && !key.is_empty() {
            d.vram = reg::<u64>(&format!(r"SYSTEM\CurrentControlSet\Control\Class\{key}"), "HardwareInformation.qwMemorySize").unwrap_or(0);
        }
        Some(d)
    }).collect()
}

pub fn reboot_pending() -> bool {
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

#[derive(Clone, Debug, PartialEq)]
pub enum Wu {
    Ok,
    /// Turned off on this PC; can be turned on for a while.
    Blocked(Vec<Blocker>),
    Offline,
    Failed(String),
}

#[derive(Clone)]
pub struct Search {
    pub devices: Vec<Device>,
    pub items: Vec<Item>,
    pub wu: Wu,
    /// The catalogue did not answer for everything.
    pub catalog_error: Option<String>,
    pub maker_errors: Vec<(Vendor, String)>,
    /// Intel's server refuses this program (403), so the user downloads there and `add_intel` takes the file: the page
    /// for the chip in this PC.
    pub intel: Option<&'static str>,
    pub reboot: bool,
    pub restore: Option<Point>,
    updates: Vec<Update>,
    packages: Vec<Package>,
    found: Vec<Found>,
    build: u32,
    arch: String,
}

/// One at a time: putting back what a closed DarkHub left must not undo what a new search has just switched on.
static SWITCHING: Mutex<()> = Mutex::new(());

/// Windows Update is still on because of DarkHub: it closed halfway, or Windows refused to put it back.
fn left_on() -> bool {
    undo::pending(WU_UNDO)
}

/// Switches on what Windows Update needs. `policies`: also what forbids it to look for drivers.
fn unlock(policies: bool) -> Result<(), String> {
    let mut s: Vec<Set> = SERVICES.iter().filter(|n| undo::start_type(n) == Some(4)).map(|n| Set::start(n, 3)).collect();
    if policies {
        s.extend(POLICIES.iter().filter(|n| reg::<u32>(WU, n) == Some(1)).map(|n| Set::dword(WU, n, Some(0))));
    }
    let _one = SWITCHING.lock().unwrap_or_else(|e| e.into_inner());
    undo::apply(WU_UNDO, &s)
}
fn lock() -> Result<(), String> {
    let _one = SWITCHING.lock().unwrap_or_else(|e| e.into_inner());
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

const SESSION: &str = "$ErrorActionPreference = 'Stop'
function Hr($e) { $x = $e.Exception; while ($x.InnerException) { $x = $x.InnerException }; '{0:X8} {1}' -f $x.HResult, $x.Message }
try {
  $session = New-Object -ComObject Microsoft.Update.Session
  $session.ClientApplicationID = 'DarkHub'
  $s = $session.CreateUpdateSearcher(); $s.ServerSelection = 2; $s.Online = $true
  $res = $s.Search(\"IsInstalled=0 and Type='Driver' and IsHidden=0\")
} catch { throw (Hr $_) }
";

fn search_updates() -> Result<Vec<Update>, String> {
    let s = proc::ps(&format!("{SESSION}
$l = @(foreach ($u in $res.Updates) {{ [pscustomobject]@{{ id = \"$($u.Identity.UpdateID)\"; title = \"$($u.Title)\"; hardwareId = \"$($u.DriverHardwareID)\"; size = [long]$u.MaxDownloadSize
  date = $(if ($u.DriverVerDate) {{ ([datetime]$u.DriverVerDate).ToString('yyyy-MM-dd') }}) }} }})
ConvertTo-Json -InputObject $l -Compress"), Duration::from_secs(600))?;
    serde_json::from_str(&s).map(|v| updates(&v)).map_err(|e| e.to_string())
}

/// The packages, and what went wrong with each card: an old card without a new driver does not take it from the others.
fn maker(v: Vendor, cards: &[&Device], get: &dyn Fn(&str) -> Result<String, String>, build: u32, laptop: bool) -> (Vec<Package>, Vec<String>) {
    let (mut out, mut errors): (Vec<Package>, Vec<String>) = (vec![], vec![]);
    match v {
        Vendor::Nvidia => {
            for d in cards {
                let answer = nvidia_url(&d.number(), build, laptop).ok_or("PCI id".to_string()).and_then(|u| get(&u)).and_then(|s| serde_json::from_str::<serde_json::Value>(&s).map_err(|e| e.to_string()));
                let answer = answer.and_then(|a| nvidia_answer(&a).ok_or_else(|| if a["criteria"]["IsSupported"]["state"] == "true" { "--" } else { NO_NEWER }.to_string()));
                let (version, date, title, url) = match answer {
                    Ok(a) => a,
                    Err(e) => {
                        errors.push(format!("{}: {e}", d.name));
                        continue;
                    }
                };
                // two cards usually share one package
                match out.iter_mut().find(|p| p.url == url) {
                    Some(p) => p.cards.push(d.id.clone()),
                    None => out.push(Package { vendor: v, cards: vec![d.id.clone()], title, version, date, url, installed: if d.needs() { String::new() } else { nvidia_version(&d.version) } }),
                }
            }
        }
        // the tool picks the driver by itself, so there is nothing to compare: only for a card that needs one
        Vendor::Amd if cards.iter().any(|d| d.needs()) => match get(AMD_PAGE).and_then(|p| amd_page(&p).ok_or("drivers.amd.com: --".into())) {
            Ok((version, url)) => out.push(Package { vendor: v, cards: cards.iter().map(|d| d.id.clone()).collect(), title: "AMD Software: Adrenalin Edition".into(), version, installed: String::new(), date: String::new(), url }),
            Err(e) => errors.push(e),
        },
        _ => {}
    }
    (out, errors)
}
const AMD_PAGE: &str = "https://www.amd.com/en/support/download/drivers.html";

pub fn find(allow_unlock: bool) -> Search {
    use windows::Win32::System::Power::{PlatformRoleMobile, PowerDeterminePlatformRoleEx, POWER_PLATFORM_ROLE_V2};
    if sys::elevated() && left_on() {
        let _ = lock(); // DarkHub closed in the middle last time; what fails stays in the file
    }
    let devices = devices();
    let build = reg::<String>(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").and_then(|b| b.parse().ok()).unwrap_or(0);
    let arch = reg::<String>(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment", "PROCESSOR_ARCHITECTURE").unwrap_or("AMD64".into()).to_uppercase();
    let laptop = unsafe { PowerDeterminePlatformRoleEx(POWER_PLATFORM_ROLE_V2) } == PlatformRoleMobile;
    let cpu = reg::<String>(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_default();
    let blocked = blockers();
    let update = || {
        let unlocking = allow_unlock && sys::elevated();
        if !blocked.is_empty() && !unlocking {
            return (vec![], Wu::Blocked(blocked.clone()));
        }
        let mut r = if unlocking { unlock(true) } else { Ok(()) }.and_then(|()| search_updates());
        if unlocking && let Err(e) = lock() {
            r = r.and(Err(e));
        }
        match r {
            Ok(u) => (u, Wu::Ok),
            Err(e) => (vec![], match hint(&e) {
                Some("service") if !unlocking => Wu::Blocked(vec![Blocker::Service]),
                Some("network") => Wu::Offline,
                _ => Wu::Failed(e),
            }),
        }
    };
    let cards = |v: Vendor| devices.iter().filter(|d| d.gpu == Some(v)).collect::<Vec<_>>();
    let ((updates, wu), nvidia, amd, restore) = std::thread::scope(|s| {
        let n = s.spawn(|| maker(Vendor::Nvidia, &cards(Vendor::Nvidia), &catalog::get, build, laptop));
        let a = s.spawn(|| maker(Vendor::Amd, &cards(Vendor::Amd), &catalog::get, build, laptop));
        let p = s.spawn(last_point);
        let stopped = |_| (vec![], vec!["--".to_string()]);
        (update(), n.join().unwrap_or_else(stopped), a.join().unwrap_or_else(stopped), p.join().ok().flatten())
    });
    let (mut packages, mut maker_errors) = (vec![], vec![]);
    for (v, (p, e)) in [(Vendor::Nvidia, nvidia), (Vendor::Amd, amd)] {
        packages.extend(p);
        maker_errors.extend(e.into_iter().map(|e| (v, e)));
    }
    let left = uncovered(&devices, &plan(&devices, &updates, &packages, &[]));
    let (found, catalog_error) = Catalog::new(build, &arch, &catalog::get).for_devices(&left);
    Search {
        items: plan(&devices, &updates, &packages, &found),
        intel: cards(Vendor::Intel).first().and_then(|d| intel_page(&d.number(), &cpu)),
        reboot: reboot_pending(),
        restore,
        devices, wu, catalog_error, maker_errors, updates, packages, found, build, arch,
    }
}

impl Search {
    /// The package the user downloaded from Intel's page. Gives back the item to install.
    pub fn add_intel(&mut self, file: &Path) -> Option<String> {
        if !intel_package(file) {
            return None;
        }
        self.packages.retain(|p| p.vendor != Vendor::Intel);
        self.packages.push(Package {
            vendor: Vendor::Intel, cards: self.devices.iter().filter(|d| d.gpu == Some(Vendor::Intel)).map(|d| d.id.clone()).collect(),
            title: file.file_name()?.to_string_lossy().into_owned(), version: String::new(), installed: String::new(), date: String::new(), url: file.display().to_string(),
        });
        self.items = plan(&self.devices, &self.updates, &self.packages, &self.found);
        Some(format!("maker:{}", file.display()))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Status { Queued, Downloading(u64, Option<u64>), Checking, Installing, Done, Reboot, Skipped, Failed, Opened }
type Emit<'a> = &'a (dyn Fn(&str, Status, &str) + Sync);

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub restore: bool,
    pub clean: bool,
    /// Windows Update was allowed to be switched on for a while.
    pub unlock: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    pub done: usize,
    pub failed: usize,
    /// Installers left open for the user to finish.
    pub opened: usize,
    pub reboot: bool,
    pub via_catalog: usize,
    /// Still without a driver, by a new look at the devices.
    pub missing: usize,
    /// Number of the restore point.
    pub restore: Option<u32>,
}

/// One .cab and everything it is for: sixty chipset devices often share one.
struct Cab {
    file: PathBuf,
    ids: Vec<String>,
    hardware: Vec<String>,
}
struct Job<'a> {
    search: &'a Search,
    dir: AdminDir,
    cancel: &'a AtomicBool,
    emit: Emit<'a>,
    results: Mutex<HashMap<String, (Status, String)>>,
}

fn add_cabs(cabs: &mut Vec<Cab>, files: Vec<PathBuf>, id: &str, hardware: &[String]) {
    for file in files {
        let i = cabs.iter().position(|x| x.file == file).unwrap_or_else(|| {
            cabs.push(Cab { file, ids: vec![], hardware: vec![] });
            cabs.len() - 1
        });
        cabs[i].ids.push(id.into());
        cabs[i].hardware.extend(hardware.iter().cloned());
    }
}

/// Driver version of each device now.
fn versions(ids: &[String]) -> Vec<String> {
    use windows::Win32::Devices::Properties::DEVPKEY_Device_DriverVersion;
    ids.iter().map(|id| pnp::node(id, false).map_or(String::new(), |n| n.text(&DEVPKEY_Device_DriverVersion))).collect()
}
/// What an installer's exit code means. These installers also give other codes after a good install, so a driver that
/// changed decides.
fn verdict(vendor: &str, code: Option<i32>, before: &[String], now: &[String]) -> (Status, String) {
    match code {
        Some(0) => (Status::Done, String::new()),
        Some(3010 | 1641) => (Status::Reboot, String::new()),
        _ if before.iter().zip(now).any(|(b, n)| !n.is_empty() && b != n) => (Status::Reboot, String::new()),
        c => (Status::Failed, format!("{vendor} {}", c.map_or("--".into(), |c| c.to_string()))),
    }
}
/// "Windows already has the best driver" is not true for a device that still has none.
fn served(i: &Item, s: Status, devices: &[Device]) -> bool {
    s != Status::Skipped || !devices.iter().any(|d| d.needs() && i.fixes.contains(&d.id))
}

fn never() -> &'static AtomicBool {
    static NO: AtomicBool = AtomicBool::new(false);
    &NO
}
fn system32(exe: &str) -> PathBuf {
    std::env::var_os("SystemRoot").map_or(PathBuf::from(r"C:\Windows"), PathBuf::from).join("System32").join(exe)
}

impl Job<'_> {
    fn say(&self, id: &str, s: Status, detail: &str) {
        self.results.lock().unwrap_or_else(|e| e.into_inner()).insert(id.into(), (s, detail.into()));
        (self.emit)(id, s, detail);
    }
    fn status(&self, id: &str) -> Option<(Status, String)> {
        self.results.lock().unwrap_or_else(|e| e.into_inner()).get(id).cloned()
    }

    fn get_cabs(&self, id: &str, f: &Found, cabs: &mut Vec<Cab>) -> Result<(), String> {
        let mut files = vec![];
        for c in catalog::files(&f.id)?.iter().take(6) {
            let file = self.dir.0.join(format!("{}.cab", c.sha256));
            // only a complete and checked download gets this name, and only administrators write here
            if !file.exists() {
                // checked against the hash Microsoft publishes
                web::download(&c.url, &file, Some(&c.sha256), 3 << 30, self.cancel, |d, t| self.say(id, Status::Downloading(d, t), ""))?;
            }
            files.push(file);
        }
        // only now: with a part missing, nothing of this item is installed
        add_cabs(cabs, files, id, &f.hardware);
        self.say(id, Status::Queued, "");
        Ok(())
    }

    /// Installs each package once and gives every item the worst result of its packages.
    fn install_cabs(&self, cabs: &[Cab]) {
        let mut all: HashMap<&str, (u8, Status, String)> = HashMap::new();
        for (n, c) in cabs.iter().enumerate() {
            for id in &c.ids {
                self.say(id, Status::Checking, "");
            }
            let r = install_cab(c, &self.dir.0.join(format!("x{n}")), || c.ids.iter().for_each(|id| self.say(id, Status::Installing, "")));
            let (rank, s, d) = match r {
                Ok(Status::Skipped) => (0, Status::Skipped, String::new()),
                Ok(Status::Reboot) => (2, Status::Reboot, String::new()),
                Ok(s) => (1, s, String::new()),
                Err(e) => (3, Status::Failed, e),
            };
            for id in &c.ids {
                let a = all.entry(id).or_insert((rank, s, d.clone()));
                if rank > a.0 {
                    *a = (rank, s, d.clone());
                }
            }
        }
        for (id, (_, s, d)) in all {
            self.say(id, s, &d);
        }
    }

    /// Takes from the catalogue what Windows Update could not deliver. Returns the items it has.
    fn from_catalog(&self, ids: &[String], cabs: &mut Vec<Cab>) -> Vec<String> {
        let c = Catalog::new(self.search.build, &self.search.arch, &catalog::get);
        let mut got = vec![];
        for id in ids {
            let Some(u) = self.search.updates.iter().find(|u| id.strip_prefix("wu:") == Some(&u.id)) else { continue };
            let missing = self.search.items.iter().any(|i| i.id == *id && !i.fixes.is_empty());
            let before = self.status(id).map_or(String::new(), |s| s.1);
            let r = c.for_update(u, missing).and_then(|f| match f {
                Some(f) => self.get_cabs(id, &f, cabs).map(|()| true),
                None => Ok(false),
            });
            match r {
                Ok(true) => got.push(id.clone()),
                Ok(false) => self.say(id, Status::Failed, &format!("{before} {NOT_IN_CATALOG}")),
                Err(e) => self.say(id, Status::Failed, &format!("{before} Microsoft Update Catalog: {e}")),
            }
        }
        got
    }

    /// Runs Windows Update for these. Gives back the ones that did not even download.
    fn update_run(&self, ids: &[String], stop_at_first: bool) -> Vec<String> {
        let mut left: Vec<String> = ids.to_vec();
        let r = proc::ps_lines(&update_script(ids, stop_at_first), Duration::from_secs(7200), never(), |l| {
            if let Some((id, s, d)) = progress(&l) {
                match s {
                    None => self.say(id, Status::Failed, d), // stays in `left`
                    Some(s) => {
                        if !matches!(s, Status::Downloading(..)) {
                            left.retain(|x| x != id);
                        }
                        self.say(id, s, d);
                    }
                }
            }
        });
        if let Err(e) = r {
            for id in &left {
                self.say(id, Status::Failed, &e);
            }
        }
        left
    }

    fn windows_update(&self, ids: &[String], policies: bool) {
        // disabled services alone make every download fail, so they are switched on even without the policies
        let ready = unlock(policies);
        if let Err(e) = &ready {
            ids.iter().for_each(|id| self.say(id, Status::Failed, e));
        } else {
            let left = self.update_run(ids, true);
            if !left.is_empty() {
                // the documented way out when Delivery Optimization is broken: plain HTTP (99), with a new session
                let r = undo::apply(WU_UNDO, &[Set::dword(DO, "DODownloadMode", Some(99))]);
                undo::stop("wuauserv");
                let _ = undo::run("bits");
                let why = self.status(&left[0]).map_or(String::new(), |s| s.1);
                let left = if r.is_ok() { self.update_run(&left, undo::run("dosvc").is_err()) } else { left };
                for id in left {
                    if self.status(&id).is_none_or(|s| s.0 != Status::Failed) {
                        self.say(&id, Status::Failed, &why); // not tried: it would fail in the same way
                    }
                }
            }
        }
        if let Err(e) = lock() {
            (self.emit)("Windows Update", Status::Failed, &e);
        }
    }
}

fn update_script(ids: &[String], stop_at_first: bool) -> String {
    let list = ids.iter().filter_map(|i| i.strip_prefix("wu:")).filter(|i| is_guid(i)).map(proc::ps_quote).collect::<Vec<_>>().join(",");
    let stop = if stop_at_first { "break" } else { "continue" };
    format!("{SESSION}
$found = @{{}}
foreach ($u in $res.Updates) {{ $found[([string]$u.Identity.UpdateID).ToLower()] = $u }}
function P($id, $st, $d) {{ 'DHP|wu:' + $id + '|' + $st + '|' + (([string]$d) -replace '[\\r\\n|]+', ' ') }}
foreach ($id in @({list})) {{
  $u = $found[$id]
  if (-not $u) {{ P $id 'skipped' ''; continue }}
  $c = New-Object -ComObject Microsoft.Update.UpdateColl
  try {{
    if (-not $u.EulaAccepted) {{ [void]$u.AcceptEula() }}
    [void]$c.Add($u)
    $why = ''
    if (-not $u.IsDownloaded) {{
      P $id 'downloading' ''
      $d = $session.CreateUpdateDownloader(); $d.Updates = $c; $r = $d.Download()
      if ($r.ResultCode -ne 2 -and $r.ResultCode -ne 3) {{ $why = '{{0:X8}}' -f $r.GetUpdateResult(0).HResult }}
    }}
  }} catch {{ $why = Hr $_ }}
  if ($why) {{ P $id 'nodownload' $why; {stop} }}
  P $id 'installing' ''
  try {{
    $i = $session.CreateUpdateInstaller(); $i.Updates = $c; $r = $i.Install().GetUpdateResult(0)
    if ($r.ResultCode -ne 2 -and $r.ResultCode -ne 3) {{ P $id 'failed' ('{{0:X8}}' -f $r.HResult) }} elseif ($r.RebootRequired) {{ P $id 'reboot' '' }} else {{ P $id 'ok' '' }}
  }} catch {{ P $id 'failed' (Hr $_) }}
}}")
}

/// One line of the script above. `None` as status: it did not download.
fn progress(l: &str) -> Option<(&str, Option<Status>, &str)> {
    let mut p = l.strip_prefix("DHP|")?.splitn(3, '|');
    let (id, s, d) = (p.next()?, p.next()?, p.next()?);
    let s = match s {
        "downloading" => Status::Downloading(0, None),
        "installing" => Status::Installing,
        "ok" => Status::Done,
        "reboot" => Status::Reboot,
        "skipped" => Status::Skipped,
        "failed" => Status::Failed,
        "nodownload" => return Some((id, None, d)),
        _ => return None,
    };
    Some((id, Some(s), d.trim()))
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(&e.path(), out),
            Ok(t) if t.is_file() => out.push(e.path()),
            _ => {}
        }
    }
}
fn inf_text(b: &[u8]) -> String {
    match b {
        [0xFF, 0xFE, r @ ..] => String::from_utf16_lossy(&r.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        _ => String::from_utf8_lossy(b).into_owned(),
    }.to_lowercase()
}
/// A package can hold dozens of drivers for other machines: only the ones naming our ids. When none does (ids built by
/// an include), all go and Windows picks.
fn chosen(infs: Vec<PathBuf>, hardware: &[String]) -> Vec<PathBuf> {
    let ours: Vec<PathBuf> = infs.iter().filter(|f| std::fs::read(f).is_ok_and(|b| { let t = inf_text(&b); hardware.iter().any(|h| t.contains(&h.to_lowercase())) })).cloned().collect();
    if ours.is_empty() { infs } else { ours }
}

fn unpack(cab: &Path, out: &Path) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut c = proc::hidden(system32("expand.exe"));
    c.arg("-F:*").arg(cab).arg(out);
    proc::output(c, Duration::from_secs(600))?;
    let mut files = vec![];
    walk(out, &mut files);
    let of = |ext: &str| files.iter().filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))).cloned().collect::<Vec<_>>();
    let (infs, cats) = (of("inf"), of("cat"));
    if infs.is_empty() || cats.is_empty() { Err("no .inf / .cat".into()) } else { Ok((infs, cats)) }
}

fn install_cab(c: &Cab, out: &Path, installing: impl FnOnce()) -> Result<Status, String> {
    let (infs, cats) = unpack(&c.file, out)?;
    if let Some(s) = signers(&cats)?.iter().find(|s| !signed_by_microsoft(s)) {
        return Err(format!("Authenticode: {s}"));
    }
    installing();
    let (mut any, mut reboot, mut same, mut bad) = (false, false, false, None);
    for inf in chosen(infs, &c.hardware) {
        let mut p = proc::hidden(system32("pnputil.exe"));
        p.arg("/add-driver").arg(&inf).arg("/install");
        match proc::run(p, None, Duration::from_secs(1800), never(), |_| {}).map_err(|e| e.to_string())?.code {
            Some(0) => any = true,
            Some(3010 | 1641) => (any, reboot) = (true, true),
            Some(259) => same = true, // no device needed it, or it is already the best
            c => bad = Some(format!("pnputil {:08X} {}", c.unwrap_or(-1), inf.file_name().unwrap_or_default().to_string_lossy())),
        }
    }
    match bad {
        _ if reboot => Ok(Status::Reboot),
        _ if any => Ok(Status::Done),
        Some(b) => Err(b),
        None if same => Ok(Status::Skipped),
        None => Err("pnputil".into()),
    }
}

/// AMD's server only delivers to who comes from its page, which is where the address was read.
fn amd_download(url: &str, file: &Path, cancel: &AtomicBool, mut progress: impl FnMut(u64, Option<u64>)) -> Result<(), String> {
    use std::io::{Read, Write};
    let mut r = web::agent(Duration::from_secs(3600)).get(url).header("Referer", AMD_PAGE).call().map_err(|e| e.to_string())?;
    let total = r.body().content_length();
    let (mut body, mut f, mut b, mut done) = (r.body_mut().with_config().limit(3 << 30).reader(), std::fs::File::create(file).map_err(|e| e.to_string())?, vec![0; 1 << 16], 0);
    loop {
        let n = body.read(&mut b).map_err(|e| e.to_string())?;
        if cancel.load(Relaxed) {
            return Err("cancelled".into());
        }
        if n == 0 {
            break;
        }
        f.write_all(&b[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress(done, total);
    }
    if total.is_some_and(|t| t != done) { Err("incomplete".into()) } else { Ok(()) }
}

fn restore_point() -> Result<u32, String> {
    let s = proc::ps(r"$ErrorActionPreference = 'Stop'
$k = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\SystemRestore'
$n = 'SystemRestorePointCreationFrequency'
function Last { $p = Get-ComputerRestorePoint -ErrorAction SilentlyContinue | Sort-Object SequenceNumber | Select-Object -Last 1; if ($p) { [int]$p.SequenceNumber } else { 0 } }
Enable-ComputerRestore -Drive ($env:SystemDrive + '\') -ErrorAction SilentlyContinue
$before = Last
$had = (Get-ItemProperty -Path $k -Name $n -ErrorAction SilentlyContinue).$n
try {
  Set-ItemProperty -Path $k -Name $n -Value 0 -Type DWord -Force
  Checkpoint-Computer -Description 'DarkHub' -RestorePointType DEVICE_DRIVER_INSTALL
} finally {
  if ($null -eq $had) { Remove-ItemProperty -Path $k -Name $n -ErrorAction SilentlyContinue } else { Set-ItemProperty -Path $k -Name $n -Value $had -Type DWord -Force }
}
$after = Last
if ($after -le $before) { throw 'System Restore' }
$after", Duration::from_secs(600))?;
    s.trim().parse().map_err(|_| s)
}

/// Installs items of the last search; nothing else can be asked for. `Err`: nothing was installed.
pub fn install(search: &Search, ids: &[String], o: Options, cancel: &AtomicBool, emit: Emit) -> Result<Outcome, String> {
    if !sys::elevated() {
        return Err("administrator".into());
    }
    let items: Vec<&Item> = search.items.iter().filter(|i| ids.contains(&i.id)).collect();
    let mut dir = AdminDir::new()?;
    dir.0 = std::path::absolute(&dir.0).map_err(|e| e.to_string())?;
    let job = Job { search, dir, cancel, emit, results: Default::default() };
    let mut out = Outcome::default();
    for i in &items {
        job.say(&i.id, Status::Queued, "");
    }

    // everything is downloaded and checked before anything changes
    let (mut cabs, mut makers) = (vec![], vec![]);
    for i in &items {
        let r = match i.source {
            Source::Update => Ok(()),
            Source::Catalog => search.found.iter().find(|f| i.id.strip_prefix("cat:") == Some(&f.id)).ok_or_else(|| "--".to_string()).and_then(|f| job.get_cabs(&i.id, f, &mut cabs)),
            Source::Maker(v) => search.packages.iter().find(|p| i.id.strip_prefix("maker:") == Some(&p.url)).ok_or_else(|| "--".to_string()).and_then(|p| {
                let file = job.dir.0.join(format!("{}.exe", v.name()));
                let progress = |d, t| job.say(&i.id, Status::Downloading(d, t), "");
                match v {
                    Vendor::Amd => amd_download(&p.url, &file, cancel, progress)?,
                    Vendor::Nvidia => web::download(&p.url, &file, None, 3 << 30, cancel, progress)?,
                    // copied to where only administrators write before anything looks at it
                    Vendor::Intel => std::fs::copy(&p.url, &file).map(|_| ()).map_err(|e| e.to_string())?,
                }
                job.say(&i.id, Status::Checking, "");
                let who = signers(std::slice::from_ref(&file))?.pop().unwrap_or_default();
                if !v.signed_by(&who) {
                    return Err(format!("Authenticode: {who}"));
                }
                job.say(&i.id, Status::Queued, "");
                makers.push((i.id.clone(), v, file));
                Ok(())
            }),
        };
        if let Err(e) = r {
            job.say(&i.id, Status::Failed, &e);
        }
    }
    let mut updates: Vec<String> = items.iter().filter(|i| i.source == Source::Update).map(|i| i.id.clone()).collect();
    let mut asked = vec![];
    let mut via = vec![];
    // with Delivery Optimization off (as DarkOS ships it), Windows 11 cannot download any update until it restarts
    if !updates.is_empty() && search.build >= 22000 && matches!(undo::run("dosvc"), Err(1058 | 1060)) {
        updates.iter().for_each(|id| job.say(id, Status::Failed, "DoSvc 80070422"));
        via = job.from_catalog(&updates, &mut cabs);
        asked = updates.iter().filter(|id| job.status(id).is_some_and(|s| s.1.contains(NOT_IN_CATALOG))).cloned().collect();
        updates.retain(|id| !via.contains(id));
    }
    if cancel.load(Relaxed) {
        return Err("cancelled".into());
    }
    if cabs.is_empty() && makers.is_empty() && updates.is_empty() {
        return Err(items.iter().find_map(|i| job.status(&i.id)).map_or(String::new(), |s| s.1));
    }
    if o.restore {
        job.say("restore", Status::Installing, "");
        match restore_point() {
            Ok(n) => {
                out.restore = Some(n);
                // without the note only the button after a restart is lost: the point itself is in Windows
                let _ = dh_core::settings::save(RESTORE, &Some(Point { number: n, at: chrono::Utc::now().timestamp_millis() }));
                job.say("restore", Status::Done, &n.to_string());
            }
            Err(e) => {
                job.say("restore", Status::Failed, &e);
                return Err(e);
            }
        }
    }

    if !updates.is_empty() {
        job.windows_update(&updates, o.unlock);
    }
    for id in &asked {
        if let Some((Status::Failed, d)) = job.status(id).filter(|s| !s.1.contains(NOT_IN_CATALOG)) {
            job.say(id, Status::Failed, &format!("{d} {NOT_IN_CATALOG}"));
        }
    }
    let mut opened = false;
    for (id, v, file) in &makers {
        job.say(id, Status::Installing, "");
        let null = std::process::Stdio::null;
        // a plain wait: these installers leave their own services running, which must not be closed with them
        let args = silent(*v, o.clean);
        let cards = search.packages.iter().find(|p| id.strip_prefix("maker:") == Some(&p.url)).map_or(&[][..], |p| &p.cards);
        let before = versions(cards);
        let r = match &args {
            Some(a) => proc::hidden(file).args(a).stdin(null()).stdout(null()).stderr(null()).status().map(|s| s.code()),
            None => std::process::Command::new(file).spawn().map(|_| None),
        };
        match r {
            Ok(None) if args.is_none() => {
                opened = true;
                job.say(id, Status::Opened, "");
            }
            Ok(c) => {
                let (s, d) = verdict(v.name(), c, &before, &versions(cards));
                job.say(id, s, &d);
            }
            Err(e) => job.say(id, Status::Failed, &e.to_string()),
        }
    }
    job.install_cabs(&cabs);

    let failed: Vec<String> = updates.iter().filter(|id| !asked.contains(id) && job.status(id).is_some_and(|s| s.0 == Status::Failed)).cloned().collect();
    if !failed.is_empty() {
        let mut more = vec![];
        via.extend(job.from_catalog(&failed, &mut more));
        job.install_cabs(&more);
        cabs.extend(more);
    }
    if !cabs.is_empty() {
        let mut p = proc::hidden(system32("pnputil.exe"));
        p.arg("/scan-devices");
        let _ = proc::output(p, Duration::from_secs(120)); // only speeds up what Windows does by itself
    }
    let now = devices();
    for i in &items {
        if job.status(&i.id).is_some_and(|s| !served(i, s.0, &now)) {
            job.say(&i.id, Status::Failed, NOT_FOR_DEVICE);
        }
        match job.status(&i.id).map(|s| s.0) {
            Some(s @ (Status::Done | Status::Reboot)) => {
                out.done += 1;
                out.reboot |= s == Status::Reboot;
                out.via_catalog += via.contains(&i.id) as usize;
            }
            Some(Status::Skipped) => out.done += 1,
            Some(Status::Opened) => out.opened += 1,
            _ => out.failed += 1,
        }
    }
    out.missing = now.iter().filter(|d| d.needs()).count();
    if opened {
        std::mem::forget(job.dir); // still running from there; a later run deletes it
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn this_pc() {
        let d = devices();
        println!("{d:#?}\n{:?} reboot {}", blockers(), reboot_pending());
        assert!(d.iter().any(|d| d.display));
    }
    #[test]
    fn puts_back_only_its_own() {
        assert!(ours(&Set::start("dosvc", 4)) && ours(&Set::dword(WU, POLICIES[0], Some(1))) && ours(&Set::dword(DO, "DODownloadMode", None)));
        assert!(!ours(&Set::start("dosvc", 2)) && !ours(&Set::start("WinDefend", 4)) && !ours(&Set::dword(WU, "x", Some(1))) && !ours(&Set::text(false, WU, POLICIES[0], "")));
    }
    #[test]
    fn one_old_card_does_not_stop_the_other() {
        let card = |dev: &str| Device { id: dev.into(), name: dev.into(), ids: vec![format!(r"PCI\VEN_10DE&DEV_{dev}")], ..Default::default() };
        let (old, new) = (card("1187"), card("2D05"));
        let get = |u: &str| Ok(if u.contains("1187") {
            r#"{"criteria":{"IsSupported":{"state":"false"}},"DriverAttributes":{"DownloadURL":"https://us.download.nvidia.com/a.exe","Version":"474.0"}}"#
        } else {
            r#"{"criteria":{"IsSupported":{"state":"true"}},"DriverAttributes":{"DownloadURL":"https://us.download.nvidia.com/b.exe","Version":"621.01"}}"#
        }.to_string());
        let (p, e) = maker(Vendor::Nvidia, &[&old, &new], &get, 26100, false);
        assert_eq!((p.len(), p[0].cards.as_slice(), e), (1, &["2D05".to_string()][..], vec![format!("1187: {NO_NEWER}")]));
    }
    #[test]
    fn installer_codes() {
        let (a, b) = (["32.0.1".to_string()], ["32.0.2".to_string()]);
        assert_eq!(verdict("NVIDIA", Some(0), &a, &a).0, Status::Done);
        assert_eq!(verdict("NVIDIA", Some(1), &a, &b).0, Status::Reboot);
        assert_eq!(verdict("NVIDIA", Some(1), &a, &a), (Status::Failed, "NVIDIA 1".into()));
        assert_eq!(verdict("NVIDIA", Some(1), &a, &[String::new()]).0, Status::Failed, "the card is gone, not updated");
        assert_eq!(verdict("NVIDIA", None, &[], &[]).1, "NVIDIA --");
    }
    #[test]
    fn a_package_that_did_not_serve() {
        let d = Device { id: "x".into(), reason: Some(Reason::NoDriver), ..Default::default() };
        let item = |fixes: Vec<String>| Item { id: "a".into(), source: Source::Catalog, title: String::new(), fixes, device: String::new(), version: String::new(), installed: String::new(), date: String::new(), size: 0, recommended: false, alternative: false };
        let i = item(vec!["x".into()]);
        assert!(!served(&i, Status::Skipped, std::slice::from_ref(&d)) && served(&i, Status::Done, std::slice::from_ref(&d)));
        assert!(served(&i, Status::Skipped, &[]) && served(&item(vec![]), Status::Skipped, &[d]));
    }
    #[test]
    fn shared_packages() {
        let mut c = vec![];
        add_cabs(&mut c, vec!["a".into(), "b".into()], "1", &["h1".into()]);
        add_cabs(&mut c, vec!["b".into()], "2", &["h2".into()]);
        assert_eq!(c.iter().map(|c| (c.ids.join(","), c.hardware.join(","))).collect::<Vec<_>>(), [("1".into(), "h1".into()), ("1,2".to_string(), "h1,h2".to_string())]);
    }
    #[test]
    fn progress_lines() {
        assert_eq!(progress("DHP|wu:1|installing|"), Some(("wu:1", Some(Status::Installing), "")));
        assert_eq!(progress("DHP|wu:1|nodownload|80004002 x"), Some(("wu:1", None, "80004002 x")));
        assert_eq!((progress("noise"), progress("DHP|a|b|c")), (None, None));
    }
    #[test]
    fn picks_our_infs() {
        let dir = std::env::temp_dir().join(format!("dh-inf-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.inf"), "%x% = I, PCI\\VEN_8086&DEV_0001").unwrap();
        let utf16: Vec<u8> = [0xFFu8, 0xFE].into_iter().chain("PCI\\VEN_8086&DEV_2F29".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        std::fs::write(dir.join("sub").join("b.inf"), utf16).unwrap();
        let mut f = vec![];
        walk(&dir, &mut f);
        let one = chosen(f.clone(), &["pci\\ven_8086&dev_2f29".into()]);
        let all = chosen(f, &["nothing".into()]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((one.len(), one[0].ends_with("b.inf"), all.len()), (1, true, 2));
    }
    /// The parser of the PowerShell on this PC reads each script; nothing runs.
    #[test]
    fn scripts_parse() {
        let s = update_script(&["wu:3b9b2078-e71c-437d-83be-5a110f224750".into(), "wu:'; bad".into()], true);
        assert!(s.contains("@('3b9b2078-e71c-437d-83be-5a110f224750')") && s.contains("$why; break }"));
        let e = proc::ps(&format!("$e = $null; [void][Management.Automation.Language.Parser]::ParseInput({}, [ref]$null, [ref]$e); $e.Count", proc::ps_quote(&s)), Duration::from_secs(60)).unwrap();
        assert_eq!(e, "0");
    }
    /// A real package of the catalogue: download, hash, unpack and signature. Nothing is installed.
    #[test]
    #[ignore = "network"]
    fn live_package() {
        let dir = std::env::temp_dir().join(format!("dh-cab-{}", std::process::id()));
        let nic = Device { id: "nic".into(), ids: [r"PCI\VEN_10EC&DEV_8168&SUBSYS_85AA1458&REV_15", r"PCI\VEN_10EC&DEV_8168&SUBSYS_85AA1458", r"PCI\VEN_10EC&DEV_8168"].map(String::from).to_vec(), ..Default::default() };
        let (f, e) = Catalog::new(26100, "AMD64", &catalog::get).for_devices(&[nic]);
        assert!(e.is_none());
        let c = catalog::files(&f[0].id).unwrap().remove(0);
        let cab = dir.join("a.cab");
        web::download(&c.url, &cab, Some(&c.sha256), 1 << 30, never(), |_, _| {}).unwrap();
        let (infs, cats) = unpack(&cab, &dir.join("x")).unwrap();
        let who = signers(&cats).unwrap();
        let n = infs.len();
        let ours = chosen(infs, &f[0].hardware).len();
        std::fs::remove_dir_all(&dir).unwrap();
        println!("{f:?}\n{who:?} {n} {ours}");
        assert!(who.iter().all(|w| signed_by_microsoft(w)));
    }
    #[test]
    #[ignore = "network"]
    fn live_makers() {
        let d = devices();
        let cards: Vec<&Device> = d.iter().filter(|d| d.gpu == Some(Vendor::Nvidia)).collect();
        println!("{:?}\n{:?}", maker(Vendor::Nvidia, &cards, &catalog::get, 26100, false), amd_page(&catalog::get(AMD_PAGE).unwrap()));
    }

    /// The devices of the lab without a driver: search, install what the servers have, and look again.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_drivers() {
        dh_core::sys::only_in_vm();
        let t = std::time::Instant::now();
        let s = find(false);
        println!("{:?} wu {:?} catalog {:?} makers {:?}", t.elapsed(), s.wu, s.catalog_error, s.maker_errors);
        for d in &s.devices {
            println!("dev {} {} needs {} {:?}", d.name, d.id, d.needs(), d.reason);
        }
        for i in &s.items {
            println!("item {} {} fixes {:?}", i.id, i.title, i.fixes);
        }
        let ids: Vec<String> = s.items.iter().filter(|i| !i.fixes.is_empty()).map(|i| i.id.clone()).collect();
        let o = install(&s, &ids, Options { restore: std::env::args().any(|a| a == "restore"), clean: false, unlock: false }, never(), &|id, st, d| if !matches!(st, Status::Downloading(..)) { println!("  {id} {st:?} {d}") });
        println!("{:?} {o:?}", t.elapsed());
        println!("{}", proc::ps("Get-PnpDevice -PresentOnly | ? InstanceId -like 'PCI\\VEN_1AF4*' | %{ \"$($_.FriendlyName) $($_.Status) $($_.Problem) $(($_ | Get-PnpDeviceProperty DEVPKEY_Device_DriverVersion).Data)\" }", Duration::from_secs(60)).unwrap());
    }
    /// A program that is not Intel's, under the right name, reaches the private folder and never runs. The path of a real
    /// package in `DH_INTEL` is installed too.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_intel_package() {
        dh_core::sys::only_in_vm();
        let gpu = Device { id: "gpu".into(), gpu: Some(Vendor::Intel), reason: Some(Reason::Generic), ..Default::default() };
        let mut s = Search { devices: vec![gpu], items: vec![], wu: Wu::Ok, catalog_error: None, maker_errors: vec![], intel: None, reboot: false, restore: None, updates: vec![], packages: vec![], found: vec![], build: 26100, arch: "AMD64".into() };
        assert!(s.add_intel(Path::new(r"C:\Windows\System32\whoami.exe")).is_none());
        let fake = PathBuf::from(r"C:\dh\gfx_win_1.exe");
        std::fs::copy(r"C:\Windows\System32\whoami.exe", &fake).unwrap();
        let id = s.add_intel(&fake).unwrap();
        let o = Options { restore: false, clean: false, unlock: false };
        let e = install(&s, &[id], o, never(), &|_, _, _| {}).unwrap_err();
        println!("{e}");
        assert!(e.contains("Authenticode"));
        if let Some(f) = std::env::var_os("DH_INTEL") {
            let id = s.add_intel(Path::new(&f)).unwrap();
            println!("{:?}", install(&s, &[id], o, never(), &|id, st, d| println!("  {id} {st:?} {d}")));
        }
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
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_restore_point() {
        dh_core::sys::only_in_vm();
        let n = restore_point().unwrap();
        dh_core::settings::save(RESTORE, &Some(Point { number: n, at: 1 })).unwrap();
        assert_eq!(last_point(), Some(Point { number: n, at: 1 }), "still there");
        dh_core::settings::save(RESTORE, &Some(Point { number: n + 1000, at: 1 })).unwrap();
        assert_eq!((last_point(), dh_core::settings::load::<Option<Point>>(RESTORE)), (None, None), "gone");
        println!("{n} {:?}", proc::ps("Get-ComputerRestorePoint | ft SequenceNumber,Description | Out-String", Duration::from_secs(60)));
    }
}
