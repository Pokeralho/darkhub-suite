//! Security score of the dashboard: five checks of real Windows state.
use windows::Win32::NetworkManagement::WindowsFirewall::{INetFwPolicy2, NET_FW_PROFILE2_DOMAIN, NET_FW_PROFILE2_PRIVATE, NET_FW_PROFILE2_PUBLIC, NetFwPolicy2};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};

pub struct Check {
    pub id: &'static str,
    pub weight: u32,
    /// None: Windows did not answer. It is not counted as a risk.
    pub ok: Option<bool>,
    pub detail: String,
}

/// On in the domain, private and public profiles.
fn firewall() -> Option<[bool; 3]> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let r = (|| {
            let p: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER).ok()?;
            let on = |k| p.get_FirewallEnabled(k).ok().map(|b| b.as_bool());
            Some([on(NET_FW_PROFILE2_DOMAIN)?, on(NET_FW_PROFILE2_PRIVATE)?, on(NET_FW_PROFILE2_PUBLIC)?])
        })();
        CoUninitialize();
        r
    }
}

pub fn read() -> Vec<Check> {
    let fw = firewall();
    let av = crate::ps_json(&["antivirus"], &serde_json::Value::Null, 30).ok().filter(|v| v["read"] == true);
    let names = av.as_ref().map(|v| crate::list(&v["names"]).iter().filter_map(|n| n.as_str().map(String::from)).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let uac = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System").and_then(|k| k.get_value::<u32, _>("EnableLUA")).ok();
    let hosts = crate::hosts::read().ok();
    vec![
        Check { id: "firewall", weight: 25, ok: fw.map(|f| f.iter().all(|x| *x)), detail: fw.map(|f| format!("{}/3", f.iter().filter(|x| **x).count())).unwrap_or_default() },
        Check { id: "antivirusProvider", weight: 30, ok: av.as_ref().map(|v| v["antivirus"] == true), detail: names },
        Check { id: "realtimeProtection", weight: 25, ok: av.as_ref().map(|v| v["realtime"] == true), detail: String::new() },
        Check { id: "uac", weight: 15, ok: uac.map(|v| v == 1), detail: String::new() },
        Check { id: "trackingBlocker", weight: 5, ok: hosts.map(|h| crate::hosts::tracking(&h)), detail: String::new() },
    ]
}

/// (points, checks without an answer). No score at all when nothing could be read.
pub fn total(c: &[Check]) -> (Option<u32>, usize) {
    let unknown = c.iter().filter(|c| c.ok.is_none()).count();
    let known: u32 = c.iter().filter(|c| c.ok.is_some()).map(|c| c.weight).sum();
    let points: u32 = c.iter().filter(|c| c.ok == Some(true)).map(|c| c.weight).sum();
    ((known > 0).then(|| (points * 100 + known / 2) / known), unknown)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_was_not_read_does_not_count() {
        let c = |weight, ok| Check { id: "x", weight, ok, detail: String::new() };
        assert_eq!(total(&[c(25, Some(true)), c(75, Some(false))]), (Some(25), 0));
        assert_eq!(total(&[c(25, Some(true)), c(75, None)]), (Some(100), 1));
        assert_eq!(total(&[c(25, None)]), (None, 1));
    }
    #[test]
    fn firewall_agrees_with_netsh() {
        let mut c = dh_core::proc::hidden("netsh.exe");
        c.args(["advfirewall", "show", "allprofiles", "state"]);
        let out = dh_core::proc::output(c, std::time::Duration::from_secs(20)).unwrap().to_uppercase();
        let on = out.lines().filter(|l| l.trim_end().ends_with(" ON") || l.trim_end().ends_with(" LIGADO") || l.trim_end().ends_with(" ATIVADO")).count();
        assert_eq!(firewall().unwrap().iter().filter(|x| **x).count(), on, "{out}");
    }
}
