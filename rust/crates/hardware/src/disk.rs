//! The disk engine (`native_disk`, linked as a library) behind "Disk Studio & Rescue". One long job at a time, because
//! cancellation is global in the engine. Anything that may write is a dry run until it carries a backup path and the
//! number of the disk typed by the user; the engine itself refuses the Windows and boot disks.
use dh_core::proc::Busy;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const CARVE_TYPES: [&str; 17] = ["jpg", "png", "gif", "bmp", "heic", "avif", "pdf", "docx", "xlsx", "pptx", "zip", "7z", "sqlite", "mp4", "mov", "3gp", "m4a"];

/// The long work that is going on.
#[derive(Clone)]
pub struct Now {
    pub kind: &'static str,
    /// The disk it works on, as the page calls it.
    pub on: String,
    /// The last event of the engine about how far it is.
    pub event: Value,
}
static JOB: Mutex<Option<Now>> = Mutex::new(None);
fn job() -> std::sync::MutexGuard<'static, Option<Now>> {
    JOB.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn now() -> Option<Now> {
    job().clone()
}
pub fn busy() -> bool {
    job().is_some()
}

/// The job slot; released when dropped, also when the work panics.
pub struct Slot(#[allow(dead_code)] Busy);
impl Slot {
    pub fn take(kind: &'static str, on: &str) -> Option<Slot> {
        let mut j = job();
        if j.is_some() {
            return None;
        }
        *j = Some(Now { kind, on: on.into(), event: Value::Null });
        Some(Slot(match kind {
            "clone" => Busy::new("a cópia de um disco, e o destino fica pela metade", "a disk copy, leaving the target half done"),
            "carve" => Busy::new("a recuperação de arquivos", "the recovery of files"),
            "partition" => Busy::new("a conferência de uma mudança nas partições, que continua sozinha", "the check of a partition change, which goes on by itself"),
            "repair" => Busy::new("um reparo na tabela do disco", "a repair of the disk table"),
            _ => Busy::new("a leitura de um disco inteiro", "the reading of a whole disk"),
        }))
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        *job() = None;
    }
}

/// A short command. Never call it from the screen: it reads the disk.
pub fn engine<S: AsRef<str>>(args: &[S]) -> Value {
    let argv: Vec<String> = args.iter().map(|a| a.as_ref().to_string()).collect();
    disk_core::execute(&argv, Arc::new(|_| {})).1
}

/// A long command on the disk that the page calls `on`. Events other than progress (`found`) go to `event`.
pub fn stream(kind: &'static str, on: &str, args: &[String], event: impl Fn(&Value) + Send + Sync + 'static) -> Value {
    let Some(_slot) = Slot::take(kind, on) else { return json!({ "ok": false, "code": "busy" }) };
    let _awake = Awake::new();
    disk_core::execute(args, Arc::new(move |v| {
        if v["event"] == "progress" {
            if let Some(j) = job().as_mut() {
                // the block map comes only now and then: keep the last one
                let map = if v["map"].is_null() { (j.event["map"].take(), j.event["map_bytes"].take()) } else { (v["map"].clone(), v["bytes"].clone()) };
                j.event = v.clone();
                (j.event["map"], j.event["map_bytes"]) = map;
            }
        } else {
            event(v);
        }
    })).1
}

pub fn cancel() {
    disk_core::request_cancel();
}

/// The PC does not go to sleep while this thread holds the value.
pub struct Awake;
impl Awake {
    pub fn new() -> Self {
        use windows::Win32::System::Power::*;
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        Awake
    }
}
impl Drop for Awake {
    fn drop(&mut self) {
        use windows::Win32::System::Power::*;
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}

pub fn disk_number(target: &str) -> Option<u32> {
    target.strip_prefix("disk:")?.parse().ok().filter(|n| *n < 100)
}

/// What the engine knows the disk by, from the answer of `list-drives`. The number may pass to another disk.
pub fn identity(drives: &Value, target: &str) -> String {
    let n = disk_number(target);
    drives["drives"].as_array().into_iter().flatten().find(|d| n.is_some() && d["index"].as_u64() == n.map(u64::from)).and_then(|d| d["identity"].as_str()).unwrap_or("").into()
}
pub fn id_arg(id: &str) -> String {
    format!("--target-id={id}")
}

/// `disk:N`, or the absolute path of an ordinary file. Nothing else reaches the engine.
pub fn valid_target(t: &str) -> bool {
    disk_number(t).is_some() || (Path::new(t).is_absolute() && !t.starts_with(r"\\.\") && !t.starts_with(r"\\?\") && !t.contains(['\r', '\n', '"']))
}

/// Only administrators write there, who are the only ones who change disks. An image, which anyone may repair, keeps its
/// backup beside itself.
pub fn backup_dir(target: &str) -> PathBuf {
    if disk_number(target).is_none() && let Some(d) = Path::new(target).parent().filter(|d| d.is_absolute()) {
        return d.into();
    }
    PathBuf::from(std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into())).join(r"DarkHub\DiskRescue\backups")
}

/// Where the sectors that are about to be overwritten are kept.
pub fn backup_path(target: &str, tag: &str) -> std::io::Result<String> {
    let dir = backup_dir(target);
    std::fs::create_dir_all(&dir)?;
    let name = match disk_number(target) {
        Some(n) => format!("disco{n}"),
        None => Path::new(target).file_name().map(|n| n.to_string_lossy().replace(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-', "_")).unwrap_or_default(),
    };
    Ok(dir.join(format!("{name}-{tag}-{}.dhbk", chrono::Local::now().format("%Y-%m-%d-%H-%M-%S-%3f"))).display().to_string())
}

/// Which copy `restore-gpt` writes. With both copies good, "auto" has nothing to do even when the first sector is
/// wiped, and Windows then ignores the disk; writing the primary again brings that sector back too.
pub fn gpt_mode(info: &Value) -> &'static str {
    let good = |k: &str| info["gpt"][k]["valid"] == true;
    if good("primary") && good("backup") && info["mbr"]["signature_ok"] == false { "primary" } else { "auto" }
}

/// A repair the user is looking at: the command that produced the plan, run again with a backup when confirmed.
#[derive(Clone, Debug, PartialEq)]
pub struct Repair {
    pub args: Vec<String>,
    pub target: String,
    pub tag: &'static str,
    /// `identity` of the disk when it was chosen.
    pub id: String,
}
impl Repair {
    pub fn new(target: &str, id: &str, tag: &'static str, args: &[&str]) -> Self {
        let mut a = vec![args[0].to_string(), target.into()];
        a.extend(args[1..].iter().map(|s| s.to_string()));
        Self { args: a, target: target.into(), tag, id: id.into() }
    }
    fn run(&self, mut args: Vec<String>) -> Value {
        if !valid_target(&self.target) {
            return json!({ "ok": false, "code": "bad_target" });
        }
        if disk_number(&self.target).is_some() && self.id.is_empty() {
            return json!({ "ok": false, "code": "disk_changed" });
        }
        args.push(id_arg(&self.id));
        if args[0] == "rebuild-mbr" { stream("repair", &self.target, &args, |_| {}) } else { exclusive("repair", &args) }
    }
    pub fn preview(&self) -> Value {
        self.run([self.args.clone(), vec!["--dry-run".into()]].concat())
    }
    /// `typed`: the number of the disk as the user wrote it. Not asked for image files.
    /// `plan`: the one the user saw; the engine writes that and nothing else.
    pub fn apply(&self, typed: &str, plan: &Value) -> Value {
        // making this plan again would mean another scan and another random signature: its one sector goes as it was shown
        let args = if self.args[0] == "rebuild-mbr" {
            let w = &plan["writes"][0];
            ["write-sector", &self.target, "--lba", &w["lba"].to_string(), "--hex", w["after_hex"].as_str().unwrap_or("")].map(String::from).into()
        } else {
            self.args.clone()
        };
        let Some(digest) = plan["digest"].as_str() else {
            return json!({ "ok": false, "code": "plan_changed" });
        };
        match self.write_flags(typed) {
            Ok(f) => self.run([args, f, vec!["--plan-digest".into(), digest.into()]].concat()),
            Err(code) => json!({ "ok": false, "code": code }),
        }
    }
    fn write_flags(&self, typed: &str) -> Result<Vec<String>, &'static str> {
        let mut f = vec![];
        if let Some(n) = disk_number(&self.target) {
            if typed.trim() != n.to_string() {
                return Err("confirm_required");
            }
            f.extend(["--confirm-disk".into(), n.to_string()]);
        }
        f.extend(["--backup".into(), backup_path(&self.target, self.tag).map_err(|_| "backup_failed")?]);
        Ok(f)
    }
}

/// A short command that writes: it also holds the slot, so it never meets a copy or a partition operation.
fn exclusive(kind: &'static str, args: &[String]) -> Value {
    match Slot::take(kind, "") {
        Some(_slot) => engine(args),
        None => json!({ "ok": false, "code": "busy" }),
    }
}

#[derive(Clone, Default, Debug, PartialEq)]
pub struct Copy {
    pub source: String,
    pub target: String,
    pub source_id: String,
    pub target_id: String,
    pub source_part: Option<u64>,
    pub target_part: Option<u64>,
    pub to_image: bool,
    pub verify: bool,
}
impl Copy {
    fn args(&self) -> Result<Vec<String>, &'static str> {
        if !valid_target(&self.source) || !valid_target(&self.target) {
            return Err("bad_target");
        }
        if self.source.eq_ignore_ascii_case(&self.target) {
            return Err("same_disk");
        }
        if [(&self.source, &self.source_id), (&self.target, &self.target_id)].iter().any(|(t, id)| disk_number(t).is_some() && id.is_empty()) {
            return Err("disk_changed");
        }
        let mut a: Vec<String> = ["clone", "--source", &self.source, "--target", &self.target].map(String::from).into();
        a.extend([format!("--source-id={}", self.source_id), id_arg(&self.target_id)]);
        for (k, p) in [("--source-part", self.source_part), ("--target-part", self.target_part)] {
            if let Some(p) = p {
                a.extend([k.into(), p.to_string()]);
            }
        }
        if self.to_image {
            // the save dialog already asked before replacing a file
            a.extend(["--create".into(), "--overwrite".into()]);
        }
        if self.verify {
            a.push("--verify".into());
        }
        Ok(a)
    }
    pub fn check(&self) -> Value {
        match self.args() {
            Ok(mut a) => {
                a.push("--dry-run".into());
                engine(&a)
            }
            Err(code) => json!({ "ok": false, "code": code }),
        }
    }
    /// `checked`: the answer of `check`. The disk must still have the table seen there.
    pub fn run(&self, typed: &str, checked: &Value) -> Value {
        let go = || {
            let mut a = self.args()?;
            if !self.to_image {
                a.extend(["--plan-digest".into(), checked["digest"].as_str().ok_or("plan_changed")?.into()]);
            }
            if let Some(n) = disk_number(&self.target) {
                if typed.trim() != n.to_string() {
                    return Err("confirm_required");
                }
                a.extend(["--confirm-disk".into(), n.to_string()]);
            }
            Ok(a)
        };
        go().map_or_else(|code| json!({ "ok": false, "code": code }), |a| stream("clone", &self.target, &a, |_| {}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dh-disk-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn targets_and_confirmation() {
        assert!(valid_target("disk:0") && valid_target(r"C:\x\disco.img"));
        for bad in ["", "disk:", "disk:100", "disk:-1", "disk:0 --force", "disco.img", "--help", r"\\.\PhysicalDrive0", r"\\?\C:", "C:\\a\"b"] {
            assert!(!valid_target(bad), "{bad}");
        }
        let i = |mbr: bool, first: bool| json!({ "mbr": { "signature_ok": mbr }, "gpt": { "primary": { "valid": first }, "backup": { "valid": true } } });
        assert_eq!([gpt_mode(&i(false, true)), gpt_mode(&i(true, true)), gpt_mode(&i(false, false))], ["primary", "auto", "auto"]);
        let r = Repair::new("disk:7", "M|S|1", "gpt", &["restore-gpt", "--mode", "auto"]);
        assert_eq!(r.args, ["restore-gpt", "disk:7", "--mode", "auto"]);
        for typed in ["", "0", "77", "sete"] {
            assert_eq!(r.apply(typed, &json!({ "digest": "x" }))["code"], "confirm_required");
        }
        assert_eq!(r.apply("7", &Value::Null)["code"], "plan_changed");
        assert_eq!(Repair { id: String::new(), ..r }.preview()["code"], "disk_changed");
        let c = Copy { source: r"C:\a.img".into(), target: "disk:7".into(), target_id: "M|S|1".into(), verify: true, ..Default::default() };
        assert_eq!(c.run("8", &json!({ "digest": "x" }))["code"], "confirm_required");
        assert_eq!(c.run("7", &Value::Null)["code"], "plan_changed");
        assert_eq!(Copy { target_id: String::new(), ..c.clone() }.check()["code"], "disk_changed");
        let list = json!({ "drives": [{ "index": 7, "identity": "M|S|1" }] });
        assert_eq!([identity(&list, "disk:7"), identity(&list, "disk:8"), identity(&list, r"C:\a.img")], ["M|S|1", "", ""]);
        assert_eq!(Copy { target: c.source.clone(), ..c }.check()["code"], "same_disk");
    }

    /// Image file to image file: the same path a disk takes, without a disk.
    #[test]
    fn copies_images_and_repairs_with_backup() {
        let d = temp("copy");
        let (a, b) = (d.join("a.img"), d.join("b.img"));
        let mut bytes = vec![0u8; 4 << 20];
        bytes[700_000..700_100].fill(7);
        std::fs::write(&a, &bytes).unwrap();
        let c = Copy { source: a.display().to_string(), target: b.display().to_string(), to_image: true, verify: true, ..Default::default() };
        assert_eq!(c.check()["bytes"], 4 << 20);
        assert!(!b.exists(), "checking writes nothing");
        let _turn = crate::testkit::alone();
        let r = c.run("", &Value::Null);
        assert_eq!((r["ok"].as_bool(), r["verified"].as_bool()), (Some(true), Some(true)), "{r}");
        assert_eq!(std::fs::read(&b).unwrap(), bytes);

        // a sector edit: the preview leaves the file alone, the backup path is required to write
        let hex = "ab".repeat(512);
        let target = b.display().to_string();
        let v = engine(&["write-sector", &target, "--lba", "3", "--hex", &hex, "--dry-run"]);
        assert_eq!(v["plan"]["writes"][0]["changed_bytes"], 512);
        assert_eq!(std::fs::read(&b).unwrap(), bytes);
        assert_eq!(engine(&["write-sector", &target, "--lba", "3", "--hex", &hex])["ok"], false);
        assert_eq!(std::fs::read(&b).unwrap(), bytes);
        let bk = d.join("s.dhbk").display().to_string();
        assert_eq!(engine(&["write-sector", &target, "--lba", "3", "--hex", &hex, "--backup", &bk])["ok"], true);
        assert_eq!(std::fs::read(&b).unwrap()[1536..2048], [0xab; 512]);
        assert_eq!(engine(&["restore-backup", &target, "--from", &bk, "--backup", &d.join("t.dhbk").display().to_string()])["ok"], true);
        assert_eq!(std::fs::read(&b).unwrap(), bytes);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn one_long_job_at_a_time() {
        let _turn = crate::testkit::alone();
        let s = Slot::take("carve", "a disk");
        assert_eq!(now().map(|n| (n.kind, n.on)), Some(("carve", "a disk".into())));
        assert_eq!(stream("clone", "", &["clone".into()], |_| {})["code"], "busy");
        drop(s);
    }

    /// The engine never writes to the disk Windows runs from, whatever the confirmation.
    #[test]
    fn the_windows_disk_is_refused_by_the_engine() {
        let v = engine(&["list-drives"]);
        for n in v["system_disks"].as_array().unwrap() {
            let t = disk_core::guard_write(&disk_core::DiskTarget::Disk(n.as_u64().unwrap() as u32), n.as_i64(), &[n.as_u64().unwrap() as u32]);
            assert_eq!(t.unwrap_err().code, "system_disk");
        }
        println!("{}", v["drives"].as_array().unwrap().iter().map(|d| format!("{} {} {}\n", d["index"], d["model"], d["is_system"])).collect::<String>());
    }

    /// What the app reads by itself against Windows' own counters, which without administrator say less.
    #[test]
    fn health_of_this_pc() {
        const SCRIPT: &str = "@(Get-PhysicalDisk | ForEach-Object { $r = $_ | Get-StorageReliabilityCounter -ErrorAction SilentlyContinue; [pscustomobject]@{ n = [int]$_.DeviceId; health = $_.CimInstanceProperties['HealthStatus'].Value; bus = [string]$_.BusType; firmware = $_.FirmwareVersion; ssd = [string]$_.MediaType; temp = $r.Temperature; wear = $r.Wear; hours = $r.PowerOnHours } }) | ConvertTo-Json -Compress";
        let v: Value = serde_json::from_str(&dh_core::proc::ps(SCRIPT, Duration::from_secs(90)).unwrap()).unwrap();
        println!("{v}");
        let own = dh_core::drive::drives();
        for w in v.as_array().map_or(vec![&v], |a| a.iter().collect()) {
            let d = own.iter().find(|d| w["n"] == d.number).unwrap();
            assert_eq!((d.bus, d.firmware.as_str()), (w["bus"].as_str().unwrap(), w["firmware"].as_str().unwrap().trim()));
            assert!(w["ssd"] == "Unspecified" || d.ssd == Some(w["ssd"] == "SSD"));
            assert_eq!(d.state().0 == dh_core::drive::State::Failing, w["health"] == 2);
            for (theirs, ours) in [(&w["temp"], d.temp.map(f64::from)), (&w["wear"], d.used.map(f64::from)), (&w["hours"], d.smart.as_ref().and_then(|s| s.hours).map(|h| h as f64))] {
                if let Some(t) = theirs.as_f64().filter(|t| *t > 0.0) {
                    assert!(ours.is_some_and(|o| (o - t).abs() <= 3.0), "{w} {d:?}");
                }
            }
        }
    }

    fn id(t: &str) -> String {
        identity(&engine(&["list-drives"]), t)
    }
    fn go(r: &Repair, typed: &str) -> Value {
        r.apply(typed, &r.preview()["plan"])
    }

    /// A sector of the blank 6 GB disk edited, read back through Windows, and put back from the automatic backup.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_edit_sector() {
        dh_core::sys::only_in_vm();
        let ask = |s: &str| dh_core::proc::ps(s, Duration::from_secs(120)).unwrap_or_else(|e| format!("ERR {e}")).trim().to_string();
        let n: u32 = ask("(Get-Disk | ? {$_.Size -eq 6GB -and !$_.IsBoot}).Number").parse().unwrap();
        let t = format!("disk:{n}");
        let lba = "6000000"; // free space, far from any table
        let look = || ask(&format!("$s=[IO.File]::Open('\\\\.\\PhysicalDrive{n}','Open','Read','ReadWrite'); $s.Position={lba}*512; $b=New-Object byte[] 512; [void]$s.Read($b,0,512); $s.Close(); [BitConverter]::ToString($b).Replace('-','').ToLower()"));
        let before = look();
        let new = "5a".repeat(512);
        assert_ne!(before, new);
        let r = Repair::new(&t, &id(&t), "setor", &["write-sector", "--lba", lba, "--hex", &new]);
        assert_eq!(r.preview()["ok"], true);
        assert_eq!((look(), go(&r, "0")["code"].as_str()), (before.clone(), Some("confirm_required")));
        let other = Repair { id: "another".into(), ..r.clone() };
        assert_eq!((other.preview()["code"].as_str(), look()), (Some("disk_changed"), before.clone()));
        let a = go(&r, &n.to_string());
        assert_eq!((look(), a["ok"].as_bool()), (new, Some(true)), "{a}");
        let back = go(&Repair::new(&t, &id(&t), "volta", &["restore-backup", "--from", a["result"]["backup_file"].as_str().unwrap()]), &n.to_string());
        assert_eq!((look(), back["ok"].as_bool()), (before, Some(true)), "{back}");
        let windows = go(&Repair::new("disk:0", &id("disk:0"), "x", &["write-sector", "--lba", "40", "--hex", &"5a".repeat(512)]), "0");
        println!("{windows}");
        assert_eq!(windows["code"], "system_disk");
    }

    /// The host unplugs the USB disk in the middle of an image, then plugs another one, which gets the same number.
    #[test]
    #[ignore = "changes Windows: only in the test VM, with the host unplugging the USB disk"]
    fn vm_unplugged() {
        dh_core::sys::only_in_vm();
        let ask = |s: &str| dh_core::proc::ps(s, Duration::from_secs(120)).unwrap_or_else(|e| format!("ERR {e}")).trim().to_string();
        let number = || ask("(Get-Disk | ? BusType -eq USB).Number").parse::<u32>();
        let n = number().unwrap();
        let t = format!("disk:{n}");
        let old = id(&t);
        println!("unplug now: disk {n} {old}");
        let c = Copy { source: t.clone(), source_id: old.clone(), target: r"C:\dh\usb.img".into(), to_image: true, verify: true, ..Default::default() };
        let r = c.run("", &Value::Null);
        println!("{r}");
        assert_eq!(r["code"], "device_gone");
        println!("plug the other one");
        for _ in 0..60 {
            std::thread::sleep(Duration::from_secs(1));
            if number().is_ok() { break }
        }
        println!("disk {} {}", number().unwrap(), id(&t));
        assert_eq!(number(), Ok(n));
        let a = Repair::new(&t, &old, "x", &["write-sector", "--lba", "40", "--hex", &"5a".repeat(512)]).preview();
        println!("{a}");
        assert_eq!(a["code"], "disk_changed");
    }

    /// On the blank 6 GB disk: files deleted and formatted away come back, a broken table is repaired, an image restores
    /// the disk byte by byte. The results of the engine are compared with Windows and with hashes made here.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_rescue() {
        dh_core::sys::only_in_vm();
        use sha2::Digest;
        let ask = |s: &str| dh_core::proc::ps(s, Duration::from_secs(120)).unwrap_or_else(|e| format!("ERR {e}")).trim().to_string();
        let ok = |v: Value| { assert_eq!(v["ok"], true, "{v}"); v };
        let out = Path::new(r"C:\dh\rescue");
        let _ = std::fs::remove_dir_all(out);
        std::fs::create_dir_all(out).unwrap();
        let n: u32 = ask("(Get-Disk | ? {$_.Size -eq 6GB -and !$_.IsBoot}).Number").parse().unwrap();
        ask(&format!("if((Get-Disk {n}).PartitionStyle -ne 'RAW'){{Clear-Disk {n} -RemoveData -RemoveOEM -Confirm:$false}}; Initialize-Disk {n} -PartitionStyle GPT; New-Partition -DiskNumber {n} -Size 400MB -DriveLetter T | Format-Volume -FileSystem NTFS -NewFileSystemLabel Resgate"));
        let t = format!("disk:{n}");
        let table = || ask(&format!("Get-Partition -DiskNumber {n} | %{{\"$($_.Offset) $($_.Size)\"}}"));
        println!("{}", ask(r#"Add-Type -AssemblyName System.Drawing; $r=New-Object Random 7
1..12 | %{ $b=New-Object Drawing.Bitmap 300,200; for($i=0;$i -lt 4000;$i++){$b.SetPixel($r.Next(300),$r.Next(200),[Drawing.Color]::FromArgb($r.Next(16777216)-16777216))}; $b.Save("T:\f$_.jpg",'Jpeg'); $b.Save("T:\f$_.png",'Png'); $b.Dispose() }
$z=New-Item T:\z -ItemType Directory; Copy-Item T:\f1.png,T:\f2.jpg T:\z; Compress-Archive T:\z T:\pack.zip; (gci T:\ -File).Count"#));
        let hash = |p: &Path| sha2::Sha256::digest(std::fs::read(p).unwrap()).to_vec();
        let files: Vec<_> = std::fs::read_dir(r"T:\").unwrap().flatten().map(|e| e.path()).filter(|p| p.is_file()).map(|p| (p.file_name().unwrap().to_owned(), hash(&p))).collect();
        // a file deleted before Windows writes it out never reaches the disk
        ask(r"Write-VolumeCache T; Remove-Item T:\* -Recurse -Force; Format-Volume -DriveLetter T -FileSystem NTFS -Confirm:$false; Start-Sleep 1");
        let refused = stream("carve", "", &["carve".into(), t.clone(), "--out".into(), r"T:\rec".into()], |_| {});
        assert_eq!(refused["code"], "same_disk", "{refused}");
        let found = Arc::new(Mutex::new(0));
        let f2 = found.clone();
        let r = ok(stream("carve", "", &["carve", &t, "--out", &out.join("rec").display().to_string(), "--types", "jpg,png,zip"].map(String::from), move |_| *f2.lock().unwrap() += 1));
        let mut back = vec![];
        let mut dirs = vec![out.join("rec")];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                if e.path().is_dir() { dirs.push(e.path()) } else { back.push(hash(&e.path())) }
            }
        }
        let same = files.iter().filter(|f| back.contains(&f.1)).count();
        println!("carved {} events {} identical {same}/{} in {} s", r["total_files"], found.lock().unwrap(), files.len(), r["seconds"]);
        assert_eq!(same, files.len());

        // both copies of the table, the first one alone, and only the first sector
        let good = table();
        // no refresh after the damage: Windows repairs a lone header by itself then
        let hurt = |lba: u64, count: u64| ask(&format!("$s=[IO.File]::Open('\\\\.\\PhysicalDrive{n}','Open','ReadWrite','ReadWrite'); $s.Position={}; $s.Write((New-Object byte[] {}),0,{}); $s.Flush(); $s.Close()", lba * 512, count * 512, count * 512));
        for (lba, count) in [(0, 34), (1, 1), (0, 1), (12582912 - 33, 33)] {
            hurt(lba, count);
            let i = engine(&["inspect", &t]);
            println!("hurt {lba}+{count}: {} {}", i["scheme"], i["problems"]);
            assert!(!i["problems"].as_array().unwrap().is_empty());
            let fix = Repair::new(&t, &id(&t), "gpt", &["restore-gpt", "--mode", gpt_mode(&i)]);
            assert!(!ok(fix.preview())["plan"]["writes"].as_array().unwrap().is_empty());
            assert_eq!(go(&fix, "0")["code"], "confirm_required");
            let a = ok(go(&fix, &n.to_string()));
            assert!(Path::new(a["result"]["backup_file"].as_str().unwrap()).is_file(), "{a}");
            ask("Update-HostStorageCache");
            assert_eq!(table(), good);
            assert!(ok(engine(&["inspect", &t]))["problems"].as_array().unwrap().is_empty());
        }
        // the saved table brings the partition back after Windows itself deleted it
        let saved = backup_path(&t, "tabela").unwrap();
        ok(engine(&["backup-table", &t, "--out", &saved]));
        ask(&format!("Set-Content T:\\a.txt oi; Get-Partition -DiskNumber {n} | ? Type -ne Reserved | Remove-Partition -Confirm:$false"));
        assert_ne!(table(), good);
        ok(go(&Repair::new(&t, &id(&t), "volta", &["restore-backup", "--from", &saved]), &n.to_string()));
        ask("Update-HostStorageCache");
        assert_eq!(table(), good);
        println!("after restore: {}", ask(&format!("Get-Partition -DiskNumber {n} | ? Type -ne Reserved | Set-Partition -NewDriveLetter T; Get-Content T:\\a.txt; chkdsk T: | Out-Null; $LASTEXITCODE")));

        // partition to image, wreck it, image back
        let img = out.join("p.img").display().to_string();
        let part = ok(engine(&["inspect", &t]))["layout"].as_array().unwrap().iter().find(|p| p["fs"] == "NTFS").unwrap()["index"].as_u64();
        let c = Copy { source: t.clone(), source_id: id(&t), source_part: part, target: img.clone(), to_image: true, verify: true, ..Default::default() };
        ok(c.check());
        let r = ok(c.run("", &Value::Null));
        assert_eq!(r["verified"], true, "{r}");
        ask("Remove-Item T:\\a.txt; Format-Volume -DriveLetter T -FileSystem exFAT -Confirm:$false");
        let c = Copy { source: img, target: t.clone(), target_id: id(&t), target_part: part, verify: true, ..Default::default() };
        let seen = ok(c.check());
        assert_eq!(c.run("0", &seen)["code"], "confirm_required");
        let r = ok(c.run(&n.to_string(), &seen));
        assert_eq!(r["verified"], true, "{r}");
        println!("image back: {}", ask("Update-HostStorageCache; $v=Get-Volume T; \"$($v.FileSystem) $(Get-Content T:\\a.txt) $(chkdsk T: | Out-Null; $LASTEXITCODE)\""));

        println!("{:?}", dh_core::drive::drives());
        let s = ok(stream("surface", "", &["surface-test".into(), t.clone(), "--part".into(), part.unwrap().to_string()], |_| {}));
        println!("surface {} bad {} complete {}", s["blocks"], s["bad"], s["complete"]);
        // the disk of Windows
        for r in [Repair::new("disk:0", &id("disk:0"), "gpt", &["restore-gpt", "--mode", "auto"]), Repair::new("disk:0", &id("disk:0"), "x", &["write-sector", "--lba", "40", "--hex", &"00".repeat(512)])] {
            println!("windows disk: {}", go(&r, "0"));
        }
        let c = Copy { source_id: id(&t), source: t, target_id: id("disk:0"), target: "disk:0".into(), ..Default::default() };
        assert_eq!((c.check()["ok"].as_bool(), c.run("0", &json!({ "digest": "x" }))["ok"].as_bool()), (Some(false), Some(false)));
    }
}
