//! Real-time protection of Microsoft Defender, only through what Microsoft documents (preference and policy). Tamper Protection
//! is never worked around: while it is on, DarkHub changes nothing and says where the user can turn it off.
use crate::engine::Engine;
use crate::win;
use dh_core::proc;
use serde::Deserialize;
use std::time::Duration;
use sysops_core::{reg, values::split_key};

const ITEM: &str = "group:defenderPolicy";
const DARKOS: &str = r"HKLM\SOFTWARE\DarkOS";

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
    /// Taken out of the DarkOS image.
    #[serde(skip)]
    pub removed: bool,
}

pub fn status() -> Result<Status, String> {
    let out = proc::ps(r"$s=Get-CimInstance -Namespace Root\Microsoft\Windows\Defender -ClassName MSFT_MpComputerStatus -ErrorAction SilentlyContinue
$o=@(Get-CimInstance -Namespace Root\SecurityCenter2 -ClassName AntiVirusProduct -ErrorAction SilentlyContinue | Where-Object {$_.displayName -notmatch 'Defender' -and ($_.productState -band 0x1000)} | ForEach-Object {$_.displayName})
[pscustomobject]@{other=($o -join ', ');realtime=$s.RealTimeProtectionEnabled;tamper=$s.IsTamperProtected;running=((Get-Service WinDefend -ErrorAction SilentlyContinue).Status -eq 'Running')} | ConvertTo-Json -Compress", Duration::from_secs(60))?;
    let mut s: Status = serde_json::from_str(out.trim()).map_err(|e| e.to_string())?;
    s.policy = win::dword(r"HKLM\SOFTWARE\Policies\Microsoft\Windows Defender\Real-Time Protection", "DisableRealtimeMonitoring") == Some(1);
    s.removed = win::dword(DARKOS, "DefenderRemovedOffline") == Some(1);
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
        if e.holds(ITEM) {
            e.undo(ITEM)?;
        } else if status()?.policy {
            e.reset(ITEM)?;
        }
        prefer(true)?;
        return if wait(true) { Ok(()) } else { Err("Defender still says it is off".into()) };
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

/// Start type of each service in a standard Windows.
const SERVICES: [(&str, u32); 12] = [("WinDefend", 2), ("WdNisSvc", 3), ("Sense", 3), ("WdBoot", 0), ("WdFilter", 0), ("WdNisDrv", 3), ("MsSecFlt", 0), ("MsSecWfp", 0), ("MsSecCore", 0), ("SecurityHealthService", 2), ("webthreatdefsvc", 3), ("webthreatdefusersvc", 3)];

/// Brings back the Defender that the DarkOS image has switched off. Needs a restart.
pub fn restore_image() -> Result<(), String> {
    if win::dword(DARKOS, "DefenderRemovedOffline") != Some(1) {
        return Err("Defender was not removed from this image".into());
    }
    let mut failed = vec![];
    for (name, usual) in SERVICES {
        let key = format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{name}");
        // what the image kept from before, when it kept it
        let start = win::dword(&format!(r"{DARKOS}\DefenderServiceStart"), name).filter(|v| *v <= 4).unwrap_or(usual);
        if win::dword(&key, "Start").is_some() && let Err(e) = win::set_dword(&key, "Start", start) {
            failed.push(format!("{name}: {e}"));
        }
    }
    if !failed.is_empty() {
        return Err(failed.join("; "));
    }
    let policy = split_key(r"HKLM\SOFTWARE\Policies\Microsoft\Windows Defender").ok_or("invalid key")?;
    for v in ["DisableAntiSpyware", "DisableAntiVirus", "ServiceKeepAlive"] {
        reg::delete_value(&policy, v)?;
    }
    reg::delete_key(&split_key(r"HKLM\SOFTWARE\Policies\Microsoft\Windows Defender\Real-Time Protection").ok_or("invalid key")?)?;
    reg::delete_value(&split_key(DARKOS).ok_or("invalid key")?, "DefenderRemovedOffline")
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
        println!("{:?}", status().unwrap());
    }
}
