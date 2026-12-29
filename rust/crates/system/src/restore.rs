//! Parts of Windows a custom image removed: finding what is missing and bringing it back from Microsoft.
use crate::{Live, winget};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
pub struct Part {
    pub id: String,
    pub group: String,
    pub kind: String,
    name: String,
    store_id: String,
    appx: String,
    pub label: String,
    pub iso_source: bool,
    parent: String,
}
#[derive(Deserialize)]
struct Pin {
    url: String,
    sha256: String,
}
#[derive(Deserialize)]
struct WingetFiles {
    bundle: Pin,
    deps: Pin,
}
#[derive(Deserialize)]
struct File {
    components: Vec<Part>,
    winget: WingetFiles,
}
static FILE: LazyLock<File> = LazyLock::new(|| serde_json::from_str(include_str!("../assets/components.json")).expect("checked by the tests"));

pub fn parts() -> &'static [Part] {
    &FILE.components
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Installed,
    Missing,
    /// Missing, and its files are not in this image either.
    Gone,
    Pending,
    Unavailable,
    Unknown,
}

fn states(v: &Value) -> HashMap<&'static str, State> {
    let caps = v["capabilities"].as_array();
    let appx = crate::list(&v["appx"]);
    let of = |s: &str| {
        let s = s.to_lowercase();
        if s.contains("pending") { State::Pending } else if s.contains("payloadremoved") { State::Gone } else if s == "installed" || s == "enabled" { State::Installed } else { State::Missing }
    };
    parts().iter().map(|p| {
        let s = match p.kind.as_str() {
            "capability" => match caps {
                None => State::Unknown,
                Some(l) => l.iter().find(|c| crate::text(c, "name").starts_with(&format!("{}~", p.name))).map_or(State::Unavailable, |c| of(crate::text(c, "state"))),
            },
            "feature" if v["features"].is_object() => v["features"][&p.name].as_str().map_or(State::Unavailable, of),
            "feature" => State::Unknown,
            _ => if appx.iter().any(|a| a == p.appx.as_str()) { State::Installed } else { State::Missing },
        };
        (p.id.as_str(), s)
    }).collect()
}

pub fn detect() -> Result<HashMap<&'static str, State>, String> {
    let names = |k: &str| parts().iter().filter(|p| p.kind == k).map(|p| p.name.as_str()).collect::<Vec<_>>();
    let appx: Vec<&str> = parts().iter().map(|p| p.appx.as_str()).filter(|a| !a.is_empty()).collect();
    crate::ps_json(&["components"], &json!({ "features": names("feature"), "appx": appx }), 300).map(|v| states(&v))
}

/// Why it failed, in the terms the page explains.
pub fn reason(e: &str) -> &'static str {
    let e = e.to_lowercase();
    if ["0x800f0950", "0x800f081f", "0x800f0906", "0x800f0907"].iter().any(|c| e.contains(c)) {
        "source"
    } else if e.contains("0x800f0954") {
        "wsus"
    } else if e.contains("not_offered") {
        "offered"
    } else if e.contains("winget-missing") {
        "winget"
    } else {
        ""
    }
}

/// Folder with the .NET 3.5 files of a mounted Windows ISO.
pub fn iso_source(root: &Path) -> Option<String> {
    let d = root.join(r"sources\sxs");
    d.is_dir().then(|| d.display().to_string())
}

/// A restore that was cut in the middle left Windows Update on, and what it was before is still recorded.
pub fn wu_left() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\DarkHub\WuRestore").is_ok()
}

/// One at a time: finishing an old restore must not turn Windows Update off under a new one.
static ONE: Mutex<()> = Mutex::new(());

/// Puts Windows Update back as it was before a restore that did not finish.
pub fn wu_back() -> Result<(), String> {
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    if wu_left() { crate::ps(&["wu", "wuBack"], &Value::Null, 300).map(drop) } else { Ok(()) }
}

impl Part {
    /// Windows itself can take it out and give it back. The store programs leave by Programs.
    pub fn switches(&self) -> bool {
        matches!(self.kind.as_str(), "capability" | "feature")
    }
}

/// Takes a part out. The files of a feature stay on the PC, so it comes back without the internet. Ok(true): done after a restart.
pub fn remove(p: &Part) -> Result<bool, String> {
    if !p.switches() {
        return Err("not a part of Windows".into());
    }
    if !dh_core::sys::elevated() {
        return Err("administrator".into());
    }
    let _busy = dh_core::proc::Busy::new("a retirada de um componente do Windows", "the removal of a Windows component");
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    answer(crate::ps(&[if p.kind == "feature" { "featureOff" } else { "capabilityOff" }], &json!({ "name": p.name }), 3600)?)
}

fn answer(o: String) -> Result<bool, String> {
    o.lines().find_map(|l| l.trim().strip_prefix("DHOK|").map(|r| r == "True")).ok_or_else(|| "no answer".to_string())
}

/// Ok(true): ready after a restart.
pub fn install(p: &Part, sxs: Option<&str>, live: &Live) -> Result<bool, String> {
    let _busy = dh_core::proc::Busy::new("a restauração de um componente do Windows", "the restoration of a Windows component");
    let r = {
        let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
        install_one(p, sxs, live)
    };
    // stopped by the time limit: PowerShell did not get to its own cleanup
    if r.is_err() && dh_core::sys::elevated() {
        let _ = wu_back(); // tried again at the next start
    }
    r
}

fn install_one(p: &Part, sxs: Option<&str>, live: &Live) -> Result<bool, String> {
    let admin = p.switches() || p.id == "store";
    if admin && !dh_core::sys::elevated() {
        return Err("administrator".into());
    }
    match p.kind.as_str() {
        "capability" => answer(crate::ps(&["wu", "capability"], &json!({ "name": p.name }), 3600)?),
        "feature" => answer(crate::ps(&["wu", "feature"], &json!({ "name": p.name, "parent": p.parent, "sxs": sxs.unwrap_or("") }), 3600)?),
        "store" => {
            match winget::install(&p.store_id, &live.stop, &mut |l| live.line(l)) {
                winget::Outcome::Cancelled => return Err("cancelled".into()),
                winget::Outcome::Failed(e) if e == "winget-missing" => return Err(e),
                _ => {}
            }
            // winget's word is not enough: is the package there?
            if answer(crate::ps(&["hasAppx"], &json!({ "name": p.appx }), 120)?)? { Ok(false) } else { Err(live.last_line()) }
        }
        _ if p.id == "store" => answer(crate::ps(&["msstore"], &Value::Null, 900)?),
        _ => {
            let d = crate::stage::Dir::new()?;
            let (b, z) = (d.path().join("winget.msixbundle"), d.path().join("deps.zip"));
            for (pin, to) in [(&FILE.winget.bundle, &b), (&FILE.winget.deps, &z)] {
                live.line(pin.url.clone());
                dh_core::web::download(&pin.url, to, Some(&pin.sha256), 1 << 30, &live.stop, |n, t| live.part(t.map(|t| n as f32 / t.max(1) as f32)))?;
            }
            live.part(None);
            let out = d.path().join("deps");
            std::fs::create_dir(&out).map_err(|e| e.to_string())?;
            let mut c = dh_core::proc::hidden(Path::new(&std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\tar.exe"));
            c.arg("-xf").arg(&z).arg("-C").arg(&out);
            dh_core::proc::output(c, std::time::Duration::from_secs(300))?;
            answer(crate::ps(&["wingetSetup"], &json!({ "dir": out.display().to_string(), "bundle": b.display().to_string() }), 900)?)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_states() {
        let v = json!({ "capabilities": [{ "name": "WMIC~~~~", "state": "NotPresent" }, { "name": "OpenSSH.Client~~~~0.0.1.0", "state": "Installed" }], "features": { "NetFx3": "DisabledWithPayloadRemoved", "DirectPlay": "Enabled", "MediaPlayback": "EnablePending" }, "appx": "Microsoft.Paint" });
        let s = states(&v);
        assert_eq!(s.len(), parts().len());
        assert_eq!((s["wmic"], s["openssh-client"], s["netfx3"], s["directplay"], s["mediaplayback"], s["paint"], s["photos"], s["ps-ise"], s["sandbox"]), (State::Missing, State::Installed, State::Gone, State::Installed, State::Pending, State::Installed, State::Missing, State::Unavailable, State::Unavailable));
        assert_eq!(states(&json!({ "capabilities": null, "features": null, "appx": [] }))["wmic"], State::Unknown);
        assert_eq!((reason("x 0x800F081F"), reason("0x800f0954"), reason("other")), ("source", "wsus", ""));
    }
    /// The record of what was there before, on a key of its own: no service and no real policy is touched.
    #[test]
    fn policies_come_back_even_from_a_restore_cut_in_the_middle() {
        struct Gone(String);
        impl Drop for Gone {
            fn drop(&mut self) {
                let _ = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).delete_subkey_all(&self.0);
            }
        }
        let gone = Gone(format!(r"Software\DarkHubNativeTest{}wu", std::process::id()));
        let root = format!(r"HKCU:\{}", gone.0);
        let wu = crate::script(&["wu"], &json!({})).replace(r"HKLM:\SOFTWARE", &root) + "$DhServices = @()\n";
        assert!(!wu.contains(r"HKLM:\SOFTWARE"));
        let ps = |s: &str| dh_core::proc::ps(&format!("{wu}$a = '{root}\\Policies\\Microsoft\\Windows\\WindowsUpdate'; $b = '{root}\\Microsoft\\Windows\\CurrentVersion\\Policies\\Servicing'\n{s}"), std::time::Duration::from_secs(60)).unwrap();
        let set = "Set-DhPolicy $a 'ExcludeWUDriversInQualityUpdate' 0; Set-DhPolicy $b 'RepairContentServerSource' 2; Set-DhPolicy $b 'UseWindowsUpdate' $null";
        let look = "[string](Get-ItemProperty $a).ExcludeWUDriversInQualityUpdate + '|' + (Get-ItemProperty $b -EA 0).RepairContentServerSource + '|' + (Test-Path $b) + '|' + (Test-Path $DhSaved)";
        ps("New-Item $a -Force | Out-Null; Set-ItemProperty $a ExcludeWUDriversInQualityUpdate 1 -Type DWord");
        // cut twice: the second must not record the changed values as the original
        assert_eq!(ps(&format!("{set}\n{look}")), "0|2|True|True");
        assert_eq!(ps(&format!("{set}\n{look}")), "0|2|True|True");
        assert_eq!(ps(&format!("Restore-DhWu\n{look}")), "1||False|False");
    }
    /// What Build-Golden-Offline takes out of the image has to be here, or nobody can bring it back.
    #[test]
    fn what_the_darkos_image_takes_out_comes_back() {
        for n in ["App.StepsRecorder", "Browser.InternetExplorer", "Language.Handwriting~~~pt-BR", "Language.Speech~~~pt-BR", "MathRecognizer", "Microsoft.Windows.PowerShell.ISE", "Print.Fax.Scan", "WorkFolders-Client", "Printing-Foundation-InternetPrinting-Client", "MSRDC-Infrastructure"] {
            assert!(parts().iter().any(|p| p.name == n && p.switches()), "{n}");
        }
        let v = json!({ "capabilities": [{ "name": "Language.Speech~~~af-ZA~0.0.1.0", "state": "Installed" }, { "name": "Language.Speech~~~pt-BR~0.0.1.0", "state": "NotPresent" }], "features": {}, "appx": [] });
        assert_eq!(states(&v)["speech"], State::Missing, "of the language of the image, not the first one");
        assert!(remove(parts().iter().find(|p| p.id == "photos").unwrap()).is_err());
    }
    #[test]
    fn every_part_can_be_installed_by_its_kind() {
        for p in parts() {
            assert!(match p.kind.as_str() { "capability" | "feature" => !p.name.is_empty(), "store" => winget::valid_id(&p.store_id) && !p.store_id.contains('.') && !p.appx.is_empty(), "special" => ["store", "winget"].contains(&p.id.as_str()), _ => false }, "{}", p.id);
        }
        assert!(FILE.winget.bundle.sha256.len() == 64 && FILE.winget.deps.sha256.len() == 64);
    }
    #[test]
    fn reads_this_pc_even_without_administrator() {
        let s = detect().unwrap();
        assert_eq!(s.len(), parts().len());
        if !dh_core::sys::elevated() {
            assert!(parts().iter().filter(|p| p.kind == "feature").all(|p| s[p.id.as_str()] == State::Unknown));
        }
    }
}
