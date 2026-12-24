//! Reflex or Anti-Lag 2 for AMD and Intel cards in Vulkan games: the shipped layer (Korthos, MIT) in a folder only
//! administrators can write, listed for the Vulkan loader, switched by two variables of the user. "Off" removes it all.
use crate::fsx::{self, Res, fail};
use std::path::{Path, PathBuf};
use winreg::enums::*;
use winreg::{RegKey, RegValue};

const DLL: &str = "VkLayer_KORTHOS_LowLatency.dll";
const JSON: &str = "VkLayer_KORTHOS_LowLatency.json";
const LIST: &str = r"SOFTWARE\Khronos\Vulkan\ImplicitLayers";
const ENABLE: &str = "LOW_LATENCY_LAYER";
const REFLEX: &str = "LOW_LATENCY_LAYER_REFLEX";

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Mode {
    #[default]
    Off,
    AntiLag,
    Reflex,
}
/// Where things go: the real places, or a test's.
struct Place {
    machine: RegKey,
    user: RegKey,
    dir: PathBuf,
}
impl Place {
    fn real() -> Res<Self> {
        // from the registry, not from %ProgramFiles%: a user can change the variable
        let pf: String = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion")?.get_value("ProgramFilesDir")?;
        Ok(Self { machine: RegKey::predef(HKEY_LOCAL_MACHINE), user: RegKey::predef(HKEY_CURRENT_USER), dir: Path::new(&pf).join("DarkHubVkLayer") })
    }
    fn mode(&self) -> Mode {
        let get = |n: &str| self.user.open_subkey("Environment").ok()?.get_value::<String, _>(n).ok();
        let on = |n: &str| get(n).as_deref() == Some("1");
        let listed = self.machine.open_subkey(LIST).is_ok_and(|k| k.get_raw_value(self.dir.join(JSON)).is_ok());
        match (listed && on(ENABLE), on(REFLEX)) {
            (false, _) => Mode::Off,
            (true, false) => Mode::AntiLag,
            (true, true) => Mode::Reflex,
        }
    }
    fn env(&self, name: &str, on: bool) -> std::io::Result<()> {
        let k = self.user.create_subkey("Environment")?.0;
        if on {
            return k.set_value(name, &"1");
        }
        match k.delete_value(name) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
    /// True when the DLL is still held by an open game and stayed behind.
    fn off(&self) -> Res<bool> {
        self.env(ENABLE, false)?;
        self.env(REFLEX, false)?;
        if let Ok(k) = self.machine.open_subkey_with_flags(LIST, KEY_READ | KEY_SET_VALUE) {
            match k.delete_value(self.dir.join(JSON)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        let _ = std::fs::remove_file(self.dir.join(JSON));
        let _ = std::fs::remove_file(self.dir.join(DLL));
        let _ = std::fs::remove_dir(&self.dir);
        Ok(self.dir.join(DLL).exists())
    }
    fn on(&self, from: &Path, reflex: bool) -> Res<()> {
        let json = std::fs::read(from.join(JSON))?;
        let v: serde_json::Value = serde_json::from_slice(&json).unwrap_or_default();
        if v["layer"]["library_path"] != format!(".\\{DLL}") {
            return Err(fail("O arquivo do layer não é o esperado.", "The layer file is not the expected one."));
        }
        if std::fs::symlink_metadata(&self.dir).is_ok_and(|m| fsx::is_link(&m)) {
            return Err(fail("A pasta do layer é um atalho para outro lugar. Nada foi alterado:", "The layer folder is a link to another place. Nothing was changed:").with(self.dir.display()));
        }
        std::fs::create_dir_all(&self.dir)?;
        let same = |n: &str| dh_core::web::sha256_file(&self.dir.join(n)).ok().is_some_and(|h| dh_core::web::sha256_file(&from.join(n)).is_ok_and(|x| x == h));
        if !same(DLL) {
            std::fs::copy(from.join(DLL), self.dir.join(DLL)).map_err(|e| if e.raw_os_error() == Some(32) { fail("A DLL está em uso por um jogo aberto. Feche os jogos Vulkan e tente de novo.", "The DLL is in use by an open game. Close Vulkan games and try again.") } else { e.into() })?;
        }
        std::fs::write(self.dir.join(JSON), json)?;
        if !same(DLL) {
            return Err(fail("A cópia do layer saiu diferente do original.", "The copy of the layer came out different from the original."));
        }
        self.machine.create_subkey(LIST)?.0.set_raw_value(self.dir.join(JSON), &RegValue { bytes: 0u32.to_le_bytes().to_vec().into(), vtype: REG_DWORD })?;
        self.env(REFLEX, reflex)?;
        self.env(ENABLE, true)?;
        Ok(())
    }
}

pub fn mode() -> Mode {
    Place::real().map(|p| p.mode()).unwrap_or_default()
}
/// True: turned off, but the DLL stayed because a game holds it.
pub fn apply(m: Mode) -> Res<bool> {
    if !dh_core::sys::elevated() {
        return Err(fail("Abra o DarkHub como administrador para isso.", "Open DarkHub as administrator for this."));
    }
    let p = Place::real()?;
    let left = if m == Mode::Off {
        p.off()?
    } else {
        let from = fsx::shipped(&["lowlatency/VkLayer_KORTHOS_LowLatency.dll"])?;
        if let Err(e) = p.on(from.parent().expect("a file has a folder"), m == Mode::Reflex) {
            let _ = p.off(); // nothing stays half installed
            return Err(e);
        }
        false
    };
    if p.mode() != m {
        return Err(fail("O Windows não manteve a mudança.", "Windows did not keep the change."));
    }
    unsafe {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::*;
        // programs opened from now on see the variables
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(windows::core::w!("Environment").as_ptr() as isize), SMTO_ABORTIFHUNG, 2000, None);
    }
    Ok(left)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn on_and_off_leave_nothing_behind() {
        let d = fsx::temp("layer");
        let from = dh_core::sys::bundled("electron/services/lowlatency").unwrap();
        let root = format!(r"Software\DarkHubNativeTest{}layer", std::process::id());
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let k = || hkcu.create_subkey(&root).unwrap().0;
        let p = Place { machine: k(), user: k(), dir: d.join("layer") };
        let r = (|| -> Res<Vec<Mode>> {
            let mut v = vec![p.mode()];
            p.on(&from, true)?;
            v.push(p.mode());
            p.on(&from, false)?;
            v.push(p.mode());
            assert!(!p.off()?);
            v.push(p.mode());
            Ok(v)
        })();
        let left = p.machine.open_subkey(LIST).unwrap().enum_values().count() + p.user.open_subkey("Environment").unwrap().enum_values().count();
        hkcu.delete_subkey_all(&root).unwrap();
        assert_eq!(r.unwrap(), [Mode::Off, Mode::Reflex, Mode::AntiLag, Mode::Off]);
        assert_eq!(left, 0);
        assert!(!p.dir.exists());
        std::fs::remove_dir_all(d).unwrap();
    }
}
