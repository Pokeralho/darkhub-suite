//! Running a downloaded installer as administrator: a folder no ordinary program can write to, and a checked signature.
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `%SystemRoot%\Temp\DarkHubDrv_<random>`, writable by administrators only. Deleted when dropped.
/// Without it another program of the user could swap the file between the check and the run.
pub struct AdminDir(pub PathBuf);
const PREFIX: &str = "DarkHubDrv_";

impl AdminDir {
    pub fn new() -> Result<Self, String> {
        let root = std::env::var_os("SystemRoot").map_or(PathBuf::from(r"C:\Windows"), PathBuf::from).join("Temp");
        sweep(&root, Duration::from_secs(86400));
        // system and administrators: full control, inherited by what is created inside; nobody else, nothing inherited from above
        Self::create(&root, "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)")
    }
    fn create(root: &Path, sddl: &str) -> Result<Self, String> {
        use windows::Win32::Foundation::{HLOCAL, LocalFree};
        use windows::Win32::Security::{Authorization::*, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
        use windows::Win32::Storage::FileSystem::CreateDirectoryW;
        use windows::core::HSTRING;
        let dir = root.join(format!("{PREFIX}{:016x}{:08x}", random(), std::process::id()));
        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(sddl), SDDL_REVISION_1, &mut sd, None).map_err(|e| e.to_string())?;
            let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: false.into() };
            // fails if the name exists: a folder someone prepared is never used
            let r = CreateDirectoryW(&HSTRING::from(dir.as_path()), Some(&sa));
            LocalFree(Some(HLOCAL(sd.0)));
            r.map_err(|e| e.to_string())?;
        }
        Ok(Self(dir))
    }
}
impl Drop for AdminDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0); // still in use: `sweep` takes it another day
    }
}

fn random() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}

/// Folders left behind by a crash. `remove_dir_all` does not follow junctions.
fn sweep(root: &Path, age: Duration) {
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let ours = e.file_name().to_string_lossy().starts_with(PREFIX);
        let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a > age));
        // a link does not count as a directory here
        if ours && old && e.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Who signed each file, in order. Fails unless Windows considers every signature valid.
pub fn signers(files: &[PathBuf]) -> Result<Vec<String>, String> {
    let l = signatures(files)?;
    match l.iter().zip(files).find(|(s, _)| s.is_err()) {
        Some((Err(e), f)) => Err(format!("Authenticode: {e} {}", f.file_name().unwrap_or_default().to_string_lossy())),
        _ => Ok(l.into_iter().flatten().collect()),
    }
}
/// The signature of each file, in order; `Err`: what is wrong with it.
pub fn signatures(files: &[PathBuf]) -> Result<Vec<Result<String, String>>, String> {
    let q = files.iter().map(|f| dh_core::proc::ps_quote(&f.display().to_string())).collect::<Vec<_>>().join(",");
    let s = dh_core::proc::ps(&format!("foreach ($f in @({q})) {{\n$s = Get-AuthenticodeSignature -LiteralPath $f\n[string]$s.Status + '|' + $s.SignerCertificate.Subject }}"), Duration::from_secs(300))?;
    let l: Vec<_> = s.lines().filter_map(|l| l.trim().split_once('|')).map(|(s, who)| if s == "Valid" && !who.is_empty() { Ok(who.to_string()) } else { Err(s.to_string()) }).collect();
    if l.len() == files.len() { Ok(l) } else { Err("Authenticode".into()) }
}
pub fn signer(file: &Path) -> Result<String, String> {
    signers(&[file.to_path_buf()]).map(|mut l| l.remove(0))
}

fn pawnio_service() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SYSTEM\CurrentControlSet\Services\PawnIO").is_ok()
}

/// Opens the device of the driver as the sensor reader does, and closes it at once. Only administrators may.
fn pawnio_opens() -> std::io::Result<()> {
    std::fs::OpenOptions::new().read(true).write(true).open(r"\\?\GLOBALROOT\Device\PawnIO").map(drop)
}

/// What the setup ending well is worth: `None` while it is not settled and there is still time to wait.
fn outcome(opened: Result<(), Option<i32>>, service: bool, restart: bool, last: bool) -> Option<Result<bool, String>> {
    match opened {
        Ok(()) => Some(Ok(restart)),
        // it only opens after Windows restarts
        Err(_) if service && restart => Some(Ok(true)),
        _ if !last => None,
        Err(code) if service => {
            let t = dh_core::i18n::I18n::new(dh_core::settings::lang());
            let text = t.tx("o driver foi instalado, mas não abre (erro {n})", "the driver was installed, but does not open (error {n})");
            Some(Err(format!("PawnIO: {}", text.replace("{n}", &code.map_or("--".into(), |c| c.to_string())))))
        }
        Err(_) => Some(Err("PawnIO: service".into())),
    }
}

/// The driver that reads processor and motherboard sensors, from its author. True: Windows must restart.
pub fn install_pawnio(cancel: &std::sync::atomic::AtomicBool) -> Result<bool, String> {
    const URL: &str = "https://github.com/namazso/PawnIO.Setup/releases/download/2.2.0/PawnIO_setup.exe";
    const SHA256: &str = "1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032";
    let dir = AdminDir::new()?;
    let file = dir.0.join("PawnIO_setup.exe");
    dh_core::web::download(URL, &file, Some(SHA256), 64 << 20, cancel, |_, _| {}).map_err(|e| e.to_string())?;
    signer(&file)?;
    let mut c = dh_core::proc::hidden(&file);
    c.args(["-install", "-silent"]);
    let r = dh_core::proc::run(c, None, Duration::from_secs(300), cancel, |_| {}).map_err(|e| e.to_string())?;
    if !matches!(r.code, Some(0 | 3010)) {
        return Err(format!("PawnIO_setup.exe: {:?} {}", r.code, r.stderr.trim()));
    }
    let mut left = 30;
    loop {
        let opened = pawnio_opens().map_err(|e| e.raw_os_error());
        if let Some(end) = outcome(opened, pawnio_service(), r.code == Some(3010), left == 0) {
            return end;
        }
        left -= 1;
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_folder_and_sweep() {
        let root = std::env::temp_dir().join(format!("dh-inst-{}", std::process::id()));
        std::fs::create_dir_all(root.join("DarkHubDrv_old")).unwrap();
        std::fs::create_dir_all(root.join("other")).unwrap();
        // everyone, because this test is not an administrator; the flags are the same
        let d = AdminDir::create(&root, "D:P(A;OICI;FA;;;WD)").unwrap();
        std::fs::write(d.0.join("x"), "x").unwrap();
        let path = d.0.clone();
        drop(d);
        assert!(!path.exists());
        sweep(&root, Duration::from_secs(86400));
        assert!(root.join("DarkHubDrv_old").exists(), "recent");
        std::thread::sleep(Duration::from_millis(30));
        sweep(&root, Duration::from_millis(1));
        assert!(!root.join("DarkHubDrv_old").exists() && root.join("other").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn installed_means_that_it_opens() {
        assert_eq!(outcome(Ok(()), true, false, false), Some(Ok(false)));
        assert_eq!(outcome(Err(Some(2)), true, true, false), Some(Ok(true)));
        assert_eq!(outcome(Err(Some(2)), true, false, false), None);
        assert!(outcome(Err(Some(1275)), true, false, true).unwrap().unwrap_err().contains("1275"));
        assert_eq!(outcome(Err(Some(2)), false, false, true), Some(Err("PawnIO: service".into())));
    }
    #[test]
    fn who_signed() {
        let ps = Path::new(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");
        let me = std::env::current_exe().unwrap();
        assert!(signer(ps).unwrap().contains("Microsoft"));
        assert!(signer(&me).unwrap_err().contains("NotSigned"));
        let l = signatures(&[me, ps.into()]).unwrap();
        assert!(l[0].is_err() && l[1].is_ok(), "in order: {l:?}");
    }
}
