//! Puts drivers on this PC: downloads and checks everything first, then changes Windows, then looks at what is really there.
use super::catalog::{self, Catalog};
use super::plan::*;
use super::search::{AMD_PAGE, Search, session};
use super::store::{self, Entry};
use super::{CANCELLED, DO, Status, WU_UNDO, alone, aside, backup, devices, lock, never, reboot_pending, system32, unlock};
use crate::installer::{AdminDir, signers};
use crate::pnp;
use crate::undo::{self, Set};
use dh_core::{proc, web};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Details the page puts into words.
pub const NOT_FOR_DEVICE: &str = "not for this device";
pub const UNCHANGED: &str = "the driver did not change";
/// Followed by how many bytes are needed.
pub const NO_ROOM: &str = "free space ";
/// Followed by what Windows said.
pub const NO_POINT: &str = "restore point: ";
const RESTORE: &str = "driver-restore";

/// The last restore point made here, so that going back is still offered after a restart.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Point {
    pub number: u32,
    /// Unix ms.
    pub at: i64,
}
/// The one written down, while Windows still has it.
pub fn last_point() -> Option<Point> {
    let p: Point = dh_core::settings::load::<Option<Point>>(RESTORE)?;
    let gone = proc::ps(&format!("@(Get-ComputerRestorePoint -ErrorAction Stop | Where-Object {{ $_.SequenceNumber -eq {} -and $_.Description -eq 'DarkHub' }}).Count", p.number), Duration::from_secs(60)).is_ok_and(|n| n.trim() == "0");
    if gone {
        let _ = dh_core::settings::save(RESTORE, &None::<Point>); // asked again next time
        return None;
    }
    Some(p)
}

type Emit<'a> = &'a (dyn Fn(&str, Status, &str) + Sync);

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub restore: bool,
    pub how: How,
    /// Windows Update was allowed to be switched on for a while.
    pub unlock: bool,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// The items that are settled: they leave the list.
    pub done: Vec<String>,
    pub installed: usize,
    /// Windows already had a better one.
    pub kept: usize,
    /// Windows Update does not offer them any more.
    pub gone: usize,
    pub failed: usize,
    /// Installers left open for the person to finish.
    pub opened: usize,
    pub reboot: bool,
    pub via_catalog: usize,
    /// Number of the restore point.
    pub restore: Option<u32>,
    /// How everything is now.
    pub devices: Vec<Device>,
}

/// One .cab and everything it is for: sixty chipset devices often share one.
struct Cab {
    file: PathBuf,
    ids: Vec<String>,
    hardware: Vec<String>,
}
struct Job<'a> {
    search: &'a Search,
    items: &'a [Item],
    dir: PathBuf,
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

/// Driver version of each device now, as its maker writes it.
fn versions(ids: &[String], v: Vendor) -> Vec<String> {
    use windows::Win32::Devices::Properties::DEVPKEY_Device_DriverVersion;
    ids.iter().map(|id| pnp::node(id, false).map_or(String::new(), |n| n.text(&DEVPKEY_Device_DriverVersion))).map(|w| Some(nvidia_version(&w)).filter(|n| v == Vendor::Nvidia && !n.is_empty()).unwrap_or(w)).collect()
}
/// What an installer's exit code means. These installers also give other codes after a good install, so the driver that is
/// there now decides. `want`: the version that was asked for, when known. `pending`: Windows waits for a restart since then.
fn verdict(vendor: &str, code: Option<i32>, want: &str, before: &[String], now: &[String], pending: bool) -> (Status, String) {
    let changed = before.iter().zip(now).any(|(b, n)| !n.is_empty() && b != n);
    match code {
        Some(3010 | 1641) => (Status::Reboot, String::new()),
        Some(0) if changed || want.is_empty() || now.iter().any(|n| n == want) => (if pending { Status::Reboot } else { Status::Done }, String::new()),
        Some(0) if !pending => (Status::Failed, UNCHANGED.into()),
        Some(0) => (Status::Reboot, String::new()),
        _ if changed => (Status::Reboot, String::new()),
        c => (Status::Failed, format!("{vendor} {}", c.map_or("--".into(), |c| c.to_string()))),
    }
}
/// "Windows already has a better one" is not true for a device that still has none.
fn served(i: &Item, s: Status, devices: &[Device]) -> bool {
    !matches!(s, Status::Kept | Status::Gone) || !devices.iter().any(|d| d.needs() && i.fixes.contains(&d.id))
}

/// Free on the drive of this folder.
pub fn free(dir: &Path) -> u64 {
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let mut n = 0;
    // no answer does not stop anything
    match unsafe { GetDiskFreeSpaceExW(&windows::core::HSTRING::from(dir), Some(&mut n), None, None) } {
        Ok(()) => n,
        Err(_) => u64::MAX,
    }
}
/// The download, what comes out of it and the copy Windows keeps: a maker's package is compressed much more.
fn room(items: &[Item]) -> u64 {
    items.iter().map(|i| i.size * if matches!(i.source, Source::Maker(_)) { 6 } else { 3 }).sum()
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
        for c in catalog::files(&f.id, self.cancel)?.into_iter().take(6) {
            let file = self.dir.join(format!("{}.cab", c.sha256));
            // only a complete and checked download gets this name, and only administrators write here
            if !file.exists() {
                let to = file.clone();
                // checked against the hash Microsoft publishes
                fetch(self.cancel, |d, t| self.say(id, Status::Downloading(d, t), ""), move |gone, tell| web::download(&c.url, &to, Some(&c.sha256), 3 << 30, gone, tell))?;
            }
            files.push(file);
        }
        // only now: with a part missing, nothing of this item is installed
        add_cabs(cabs, files, id, &f.hardware);
        self.say(id, Status::Queued, "");
        Ok(())
    }

    /// The maker's package, complete and signed by the maker. NVIDIA's goes to the folder of the ways back.
    fn get_maker(&self, i: &Item, p: &Package) -> Result<PathBuf, String> {
        let v = p.vendor;
        let file = Some(p).filter(|p| p.vendor == Vendor::Nvidia).and_then(|p| backup::place(&p.version)).unwrap_or_else(|| self.dir.join(format!("{}.exe", v.name())));
        if !file.exists() {
            let (url, to) = (p.url.clone(), file.clone());
            if v == Vendor::Intel {
                // copied to where only administrators write before anything looks at it
                std::fs::copy(url, to).map_err(|e| e.to_string())?;
            } else if trusted(&url, v) {
                fetch(self.cancel, |d, t| self.say(&i.id, Status::Downloading(d, t), ""), move |gone, tell| if v == Vendor::Amd { amd_download(&url, &to, gone, tell) } else { web::download(&url, &to, None, 3 << 30, gone, tell) })?;
            } else {
                return Err(format!("{}: {}", v.name(), https_host(&url).unwrap_or_default()));
            }
        }
        self.say(&i.id, Status::Checking, "");
        let who = signers(std::slice::from_ref(&file)).and_then(|w| w.into_iter().find(|w| v.signed_by(w)).ok_or("Authenticode".into()));
        if let Err(e) = who {
            let _ = std::fs::remove_file(&file); // the next try starts from zero
            return Err(e);
        }
        self.say(&i.id, Status::Queued, "");
        Ok(file)
    }

    /// Installs each package once and gives every item the worst result of its packages.
    fn install_cabs(&self, cabs: &[Cab]) {
        let mut all: HashMap<&str, (u8, Status, String)> = HashMap::new();
        for (n, c) in cabs.iter().enumerate() {
            for id in &c.ids {
                self.say(id, Status::Checking, "");
            }
            let r = install_cab(c, &self.dir.join(format!("x{n}")), || c.ids.iter().for_each(|id| self.say(id, Status::Installing, "")));
            let (rank, s, d) = match r {
                Ok(Status::Kept) => (0, Status::Kept, String::new()),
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
        let get = |u: &str| catalog::get(u, self.cancel);
        let c = Catalog::new(self.search.pc.build, &self.search.pc.arch, &get);
        let mut got = vec![];
        for id in ids {
            let Some(u) = self.search.updates.iter().find(|u| id.strip_prefix("wu:") == Some(&u.id)) else { continue };
            let missing = self.items.iter().any(|i| i.id == *id && !i.fixes.is_empty());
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
    format!("{}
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
}}", session(true))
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
        "skipped" => Status::Gone,
        "failed" => Status::Failed,
        "nodownload" => return Some((id, None, d)),
        _ => return None,
    };
    Some((id, Some(s), d.trim()))
}

/// No driver has this many files: somebody chose a whole disk.
pub const TOO_MANY: usize = 30_000;
pub fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if out.len() >= TOO_MANY {
            return;
        }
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
    let r: Vec<_> = chosen(infs, &c.hardware).iter().map(|i| add_driver(i)).collect();
    let any = |s: Status| r.contains(&Ok(s));
    match r.iter().find(|r| r.is_err()) {
        _ if any(Status::Reboot) => Ok(Status::Reboot),
        _ if any(Status::Done) => Ok(Status::Done),
        Some(e) => e.clone(),
        None => Ok(Status::Kept),
    }
}
/// Windows takes the driver in and gives it to the devices it is the best for.
pub fn add_driver(inf: &Path) -> Result<Status, String> {
    let mut p = proc::hidden(system32("pnputil.exe"));
    p.arg("/add-driver").arg(inf).arg("/install");
    match proc::run(p, None, Duration::from_secs(1800), never(), |_| {}).map_err(|e| e.to_string())?.code {
        Some(0) => Ok(Status::Done),
        Some(3010 | 1641) => Ok(Status::Reboot),
        Some(259) => Ok(Status::Kept), // no device needed it, or it is already the best
        c => Err(format!("pnputil {:08X} {}", c.unwrap_or(-1), inf.file_name().unwrap_or_default().to_string_lossy())),
    }
}

/// A download the person can stop at any moment. `how` writes the file.
fn fetch(stop: &AtomicBool, progress: impl Fn(u64, Option<u64>), how: impl FnOnce(&AtomicBool, &dyn Fn(u64, Option<u64>)) -> Result<(), String> + Send + 'static) -> Result<(), String> {
    let at = Arc::new(Mutex::new((0, None)));
    let now = at.clone();
    aside(stop, || {
        let (done, all) = *at.lock().unwrap_or_else(|e| e.into_inner());
        progress(done, all);
    }, move |gone| how(gone, &|done, all| *now.lock().unwrap_or_else(|e| e.into_inner()) = (done, all)))
}
/// AMD's server only delivers to who comes from its page, which is where the address was read.
fn amd_download(url: &str, file: &Path, cancel: &AtomicBool, progress: &dyn Fn(u64, Option<u64>)) -> Result<(), String> {
    use std::io::{Read, Write};
    let mut r = web::agent(Duration::from_secs(3600)).get(url).header("Referer", AMD_PAGE).call().map_err(|e| e.to_string())?;
    let total = r.body().content_length();
    let (mut body, mut f, mut b, mut done) = (r.body_mut().with_config().limit(3 << 30).reader(), std::fs::File::create(file).map_err(|e| e.to_string())?, vec![0; 1 << 16], 0);
    loop {
        let n = body.read(&mut b).map_err(|e| e.to_string())?;
        if cancel.load(Relaxed) {
            return Err(CANCELLED.into());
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

/// What `emit` says, as if it was an item, when the first change is about to be made: from there on stopping halfway
/// would be worse than going on.
pub const BEGUN: &str = "changes";

/// Installs items of the last search, or puts one of the makers' packages on again; nothing else can be asked for.
/// `Err`: nothing was installed.
pub fn install(search: &Search, items: &[Item], o: Options, cancel: &AtomicBool, emit: Emit) -> Result<Outcome, String> {
    let _one = alone();
    let need = room(items);
    if need > free(&super::windows_dir()) {
        return Err(format!("{NO_ROOM}{need}"));
    }
    let dir = AdminDir::new()?;
    let job = Job { search, items, dir: std::path::absolute(&dir.0).map_err(|e| e.to_string())?, cancel, emit, results: Default::default() };
    let r = job.go(o);
    if !matches!(&r, Err(e) if e == CANCELLED) {
        store::write(job.entries(r.as_ref().map_or(&search.devices, |o| &o.devices)));
    }
    if r.as_ref().is_ok_and(|o| o.opened > 0) {
        std::mem::forget(dir); // still running from there; a later run deletes it
    }
    r
}

impl Job<'_> {
    fn go(&self, o: Options) -> Result<Outcome, String> {
        let (search, items) = (self.search, self.items);
        let (mut out, waiting) = (Outcome::default(), reboot_pending());
        for i in items {
            self.say(&i.id, Status::Queued, "");
        }
        // everything is downloaded and checked before anything changes
        let (mut cabs, mut makers) = (vec![], vec![]);
        for i in items {
            let r = match i.source {
                Source::Update => Ok(()),
                Source::Catalog => search.found.iter().find(|f| i.id.strip_prefix("cat:") == Some(&f.id)).ok_or_else(|| "--".to_string()).and_then(|f| self.get_cabs(&i.id, f, &mut cabs)),
                Source::Maker(_) => search.packages.iter().find(|p| i.id.strip_prefix("maker:") == Some(&p.url)).ok_or_else(|| "--".to_string()).and_then(|p| self.get_maker(i, p).map(|f| makers.push((i, p, f)))),
            };
            if let Err(e) = r {
                self.say(&i.id, Status::Failed, &e);
            }
        }
        let mut updates: Vec<String> = items.iter().filter(|i| i.source == Source::Update).map(|i| i.id.clone()).collect();
        let (mut asked, mut via) = (vec![], vec![]);
        // with Delivery Optimization off (as DarkOS ships it), Windows 11 cannot download any update until it restarts
        if !updates.is_empty() && search.pc.build >= 22000 && matches!(undo::run("dosvc"), Err(1058 | 1060)) {
            updates.iter().for_each(|id| self.say(id, Status::Failed, "DoSvc 80070422"));
            via = self.from_catalog(&updates, &mut cabs);
            asked = updates.iter().filter(|id| self.status(id).is_some_and(|s| s.1.contains(NOT_IN_CATALOG))).cloned().collect();
            updates.retain(|id| !via.contains(id));
        }
        if self.cancel.load(Relaxed) {
            return Err(CANCELLED.into());
        }
        if cabs.is_empty() && makers.is_empty() && updates.is_empty() {
            return Err(items.iter().find_map(|i| self.status(&i.id)).map_or(String::new(), |s| s.1));
        }
        (self.emit)(BEGUN, Status::Installing, "");
        if o.restore {
            self.say("restore", Status::Installing, "");
            match restore_point() {
                Ok(n) => {
                    out.restore = Some(n);
                    // without the note only the button after a restart is lost: the point itself is in Windows
                    let _ = dh_core::settings::save(RESTORE, &Some(Point { number: n, at: chrono::Utc::now().timestamp_millis() }));
                    self.say("restore", Status::Done, &n.to_string());
                }
                Err(e) => {
                    self.say("restore", Status::Failed, &e);
                    return Err(format!("{NO_POINT}{e}"));
                }
            }
        }

        if !updates.is_empty() {
            self.windows_update(&updates, o.unlock);
        }
        for id in &asked {
            if let Some((Status::Failed, d)) = self.status(id).filter(|s| !s.1.contains(NOT_IN_CATALOG)) {
                self.say(id, Status::Failed, &format!("{d} {NOT_IN_CATALOG}"));
            }
        }
        for (i, p, file) in &makers {
            self.say(&i.id, Status::Installing, "");
            let null = std::process::Stdio::null;
            let before = versions(&p.cards, p.vendor);
            let r = match silent(p.vendor, o.how) {
                // a plain wait: these installers leave their own services running, which must not be closed with them
                Some(a) => proc::hidden(file).args(a).stdin(null()).stdout(null()).stderr(null()).status().map(|s| verdict(p.vendor.name(), s.code(), &p.version, &before, &versions(&p.cards, p.vendor), !waiting && reboot_pending())),
                None => std::process::Command::new(file).spawn().map(|_| (Status::Opened, String::new())),
            };
            let (s, d) = r.unwrap_or_else(|e| (Status::Failed, e.to_string()));
            self.say(&i.id, s, &d);
            if p.vendor == Vendor::Nvidia {
                let now = if matches!(s, Status::Reboot | Status::Opened) { p.version.clone() } else { versions(&p.cards, p.vendor).into_iter().next().unwrap_or_default() };
                backup::tidy(&now, before.first().map_or("", |b| b));
            }
        }
        self.install_cabs(&cabs);

        // what Windows Update could not deliver, or no longer has for a device that still needs it
        let left: Vec<String> = items.iter().filter(|i| updates.contains(&i.id) && !asked.contains(&i.id)).filter(|i| self.status(&i.id).is_some_and(|s| s.0 == Status::Failed || (s.0 == Status::Gone && !i.fixes.is_empty()))).map(|i| i.id.clone()).collect();
        if !left.is_empty() {
            let mut more = vec![];
            via.extend(self.from_catalog(&left, &mut more));
            self.install_cabs(&more);
            cabs.extend(more);
        }
        if !cabs.is_empty() {
            let mut p = proc::hidden(system32("pnputil.exe"));
            p.arg("/scan-devices");
            let _ = proc::output(p, Duration::from_secs(120)); // only speeds up what Windows does by itself
        }
        out.devices = devices();
        for i in items {
            if self.status(&i.id).is_some_and(|s| !served(i, s.0, &out.devices)) {
                self.say(&i.id, Status::Failed, NOT_FOR_DEVICE);
            }
            let n = match self.status(&i.id).map(|s| s.0) {
                Some(s @ (Status::Done | Status::Reboot)) => {
                    out.reboot |= s == Status::Reboot;
                    out.via_catalog += via.contains(&i.id) as usize;
                    &mut out.installed
                }
                Some(Status::Kept) => &mut out.kept,
                Some(Status::Gone) => &mut out.gone,
                Some(Status::Opened) => {
                    out.opened += 1;
                    continue; // nothing is settled yet
                }
                _ => {
                    out.failed += 1;
                    continue;
                }
            };
            *n += 1;
            out.done.push(i.id.clone());
        }
        out.reboot |= reboot_pending();
        Ok(out)
    }

    /// For the journal: how each device was and how it is `now`.
    fn entries(&self, now: &[Device]) -> Vec<Entry> {
        let shown = |l: &[Device], i: &Item| l.iter().find(|d| i.on.first() == Some(&d.id)).filter(|d| !d.needs()).map_or(String::new(), Device::shown);
        let at = chrono::Utc::now().timestamp_millis();
        self.items.iter().filter_map(|i| {
            // without the ones it never came to: the restore point failed first
            let (result, detail) = self.status(&i.id).filter(|s| !matches!(s.0, Status::Queued | Status::Downloading(..) | Status::Checking | Status::Installing))?;
            let to = Some(shown(now, i)).filter(|v| matches!(result, Status::Done | Status::Kept) && !v.is_empty()).unwrap_or(i.version.clone());
            Some(Entry { at, device: if i.device.is_empty() { i.title.clone() } else { i.device.clone() }, from: shown(&self.search.devices, i), to, result, detail })
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::search::{Pc, run};
    #[test]
    fn installer_codes() {
        let (a, b) = (["32.0.1".to_string()], ["32.0.2".to_string()]);
        let v = |code, want: &str, now: &[String], pending| verdict("NVIDIA", code, want, &a, now, pending);
        assert_eq!(v(Some(0), "32.0.2", &b, false).0, Status::Done);
        assert_eq!(v(Some(0), "32.0.1", &a, false).0, Status::Done, "the same one, put on again");
        assert_eq!(v(Some(0), "", &a, false).0, Status::Done, "nobody said which version it is");
        assert_eq!(v(Some(0), "32.0.2", &a, false), (Status::Failed, UNCHANGED.into()));
        assert_eq!((v(Some(0), "32.0.2", &a, true).0, v(Some(0), "32.0.2", &b, true).0), (Status::Reboot, Status::Reboot));
        assert_eq!(v(Some(1), "32.0.2", &b, false).0, Status::Reboot);
        assert_eq!(v(Some(1), "32.0.2", &a, false), (Status::Failed, "NVIDIA 1".into()));
        assert_eq!(v(Some(1), "32.0.2", &[String::new()], false).0, Status::Failed, "the card is gone, not updated");
        assert_eq!(verdict("NVIDIA", None, "", &[], &[], false).1, "NVIDIA --");
    }
    #[test]
    fn a_package_that_did_not_serve() {
        let d = Device { id: "x".into(), reason: Some(Reason::NoDriver), ..Default::default() };
        let i = Item { fixes: vec!["x".into()], ..Default::default() };
        assert!(!served(&i, Status::Kept, std::slice::from_ref(&d)) && !served(&i, Status::Gone, std::slice::from_ref(&d)) && served(&i, Status::Done, std::slice::from_ref(&d)));
        assert!(served(&i, Status::Kept, &[]) && served(&Item::default(), Status::Kept, &[d]));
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
        assert_eq!(progress("DHP|wu:1|skipped|"), Some(("wu:1", Some(Status::Gone), "")));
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
    #[test]
    fn what_the_journal_says() {
        let d = |v: &str| Device { id: "x".into(), name: "Wi-Fi".into(), version: v.into(), ..Default::default() };
        let search = Search { devices: vec![d("1.0")], ..Default::default() };
        let items = ["a", "b", "c", "d"].map(|i| Item { id: i.into(), device: "Wi-Fi".into(), version: "2.0".into(), on: vec!["x".into()], ..Default::default() });
        let job = Job { search: &search, items: &items, dir: PathBuf::new(), cancel: never(), emit: &|_, _, _| {}, results: Default::default() };
        job.say("a", Status::Done, "");
        job.say("b", Status::Failed, "80004002");
        job.say("c", Status::Queued, "");
        let e = job.entries(&[d("2.1")]);
        assert_eq!(e.iter().map(|e| (e.from.as_str(), e.to.as_str(), e.result, e.detail.as_str())).collect::<Vec<_>>(), [("1.0", "2.1", Status::Done, ""), ("1.0", "2.0", Status::Failed, "80004002")], "what is really there; the last two were never tried");
    }
    #[test]
    fn room_for_the_package() {
        let i = |source, size| Item { source, size, ..Default::default() };
        assert_eq!(room(&[i(Source::Maker(Vendor::Nvidia), 1 << 30), i(Source::Catalog, 1 << 20)]), (6 << 30) + (3 << 20));
        assert!((1..u64::MAX).contains(&free(&super::super::windows_dir())));
        let huge = [i(Source::Maker(Vendor::Nvidia), 1 << 50)];
        let e = install(&Search::default(), &huge, Options { restore: true, how: How::Express, unlock: false }, never(), &|_, _, _| panic!("nothing starts")).unwrap_err();
        assert!(e.starts_with(NO_ROOM));
    }
    /// The parser of the PowerShell on this PC reads each script; nothing runs.
    #[test]
    fn scripts_parse() {
        let s = update_script(&["wu:3b9b2078-e71c-437d-83be-5a110f224750".into(), "wu:'; bad".into()], true);
        assert!(s.contains("@('3b9b2078-e71c-437d-83be-5a110f224750')") && s.contains("$why; break }") && s.contains("$s.Online = $true"));
        let e = proc::ps(&format!("$e = $null; [void][Management.Automation.Language.Parser]::ParseInput({}, [ref]$null, [ref]$e); $e.Count", proc::ps_quote(&s)), Duration::from_secs(60)).unwrap();
        assert_eq!(e, "0");
    }
    /// A real package of the catalogue: download, hash, unpack and signature. Nothing is installed.
    #[test]
    #[ignore = "network"]
    fn live_package() {
        let dir = std::env::temp_dir().join(format!("dh-cab-{}", std::process::id()));
        let nic = Device { id: "nic".into(), reason: Some(Reason::NoDriver), ids: [r"PCI\VEN_10EC&DEV_8168&SUBSYS_85AA1458&REV_15", r"PCI\VEN_10EC&DEV_8168&SUBSYS_85AA1458", r"PCI\VEN_10EC&DEV_8168"].map(String::from).to_vec(), ..Default::default() };
        let get = |u: &str| catalog::get(u, never());
        let (f, e) = Catalog::new(26100, "AMD64", &get).for_devices(&[nic], &|_, _| {});
        assert!(e.is_none());
        let c = catalog::files(&f[0].id, never()).unwrap().remove(0);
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

    /// The whole search, waited for.
    fn found() -> Search {
        let (mut s, mut look) = (Search::default(), dh_core::work::Stream::default());
        look.start(&eframe::egui::Context::default(), |out| run(out, false));
        while look.running() {
            look.poll().into_iter().for_each(|n| s.take(n));
            std::thread::sleep(Duration::from_millis(50));
        }
        s.end();
        s
    }
    /// The devices of the lab without a driver: search, install what the servers have, and look again.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_drivers() {
        dh_core::sys::only_in_vm();
        let t = std::time::Instant::now();
        let s = found();
        println!("{:?} wu {:?} catalog {:?} makers {:?}", t.elapsed(), s.wu, s.catalog_error, s.errors);
        for d in s.devices.iter().filter(|d| d.reason.is_some()) {
            println!("dev {} {} needs {} {:?}", d.name, d.id, d.needs(), d.reason);
        }
        for i in &s.items {
            println!("item {} {} fixes {:?}", i.id, i.title, i.fixes);
        }
        let items: Vec<Item> = s.items.iter().filter(|i| !i.fixes.is_empty()).cloned().collect();
        let o = install(&s, &items, Options { restore: std::env::args().any(|a| a == "restore"), how: How::Express, unlock: false }, never(), &|id, st, d| if !matches!(st, Status::Downloading(..)) { println!("  {id} {st:?} {d}") });
        println!("{:?} {:?}", t.elapsed(), o.map(|o| Outcome { devices: vec![], ..o }));
        println!("{:#?}", store::journal());
        println!("{}", proc::ps("Get-PnpDevice -PresentOnly | ? InstanceId -like 'PCI\\VEN_1AF4*' | %{ \"$($_.FriendlyName) $($_.Status) $($_.Problem) $(($_ | Get-PnpDeviceProperty DEVPKEY_Device_DriverVersion).Data)\" }", Duration::from_secs(60)).unwrap());
    }
    /// A program that is not Intel's, under the right name, reaches the private folder and never runs. The path of a real
    /// package in `DH_INTEL` is installed too.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_intel_package() {
        dh_core::sys::only_in_vm();
        let gpu = Device { id: "gpu".into(), gpu: Some(Vendor::Intel), reason: Some(Reason::Generic), ..Default::default() };
        let mut s = Search { devices: vec![gpu], pc: Pc { build: 26100, arch: "AMD64".into(), ..Default::default() }, ..Default::default() };
        assert!(s.add_intel(Path::new(r"C:\Windows\System32\whoami.exe"), 1).is_none());
        let fake = PathBuf::from(r"C:\dh\gfx_win_1.exe");
        std::fs::copy(r"C:\Windows\System32\whoami.exe", &fake).unwrap();
        let i = s.add_intel(&fake, 1).unwrap();
        let o = Options { restore: false, how: How::Express, unlock: false };
        let e = install(&s, &[i], o, never(), &|_, _, _| {}).unwrap_err();
        println!("{e}");
        assert!(e.contains("Authenticode"));
        if let Some(f) = std::env::var_os("DH_INTEL") {
            let i = s.add_intel(Path::new(&f), 1).unwrap();
            println!("{:?}", install(&s, &[i], o, never(), &|id, st, d| println!("  {id} {st:?} {d}")));
        }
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
