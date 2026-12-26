//! What stops the webcam and screen captures, and a repair that only touches what is in the way.
use super::{alone, reg};
use crate::pnp;
use crate::undo::{self, Set};
use dh_core::{proc, sys};
use std::time::Duration;
use windows::Win32::Devices::Properties::*;
use winreg::RegKey;
use winreg::enums::*;

const UNDO: &str = "camera-undo";
const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";
const CONSENT: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam";
const PRIVACY: &str = r"SOFTWARE\Policies\Microsoft\Windows\AppPrivacy";
const CAMERA: &str = r"SOFTWARE\Policies\Microsoft\Camera";
const TABLET: [&str; 2] = [r"SOFTWARE\Policies\Microsoft\Windows\TabletPC", r"SOFTWARE\Policies\Microsoft\TabletPC"];

#[derive(Clone, Debug, PartialEq)]
pub enum Issue {
    /// Name and problem code.
    Device(String, u32),
    /// A USB camera without a driver: the one of Windows works with it.
    NoDriver(String),
    Service(String),
    Denied,
    DeniedDesktop,
    Policy,
    CameraOff,
    CapturePolicy,
    SnippingTool,
    /// USB devices Windows could not even identify.
    Usb(usize),
}
#[derive(Clone, Debug, Default)]
pub struct State {
    /// Name and problem code (0 = working).
    pub cameras: Vec<(String, u32)>,
    pub issues: Vec<Issue>,
    /// A repair can be undone.
    pub repaired: bool,
    /// The repair also takes back what DarkOS switched off.
    pub darkos: bool,
}

/// USB devices that failed to identify themselves. One turned off by the user is not in here.
fn failed_usb() -> Vec<String> {
    pnp::present().into_iter().filter(|id| id.starts_with(r"USB\")).filter(|id| pnp::node(id, false).and_then(|n| n.problem()).is_some_and(|c| c == 43 || (c != 0 && c != 22 && id.to_uppercase().starts_with(r"USB\VID_0000")))).collect()
}
/// The per-user services have a random ending in each session.
fn capture_services() -> Vec<String> {
    let all = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(SERVICES).map(|k| k.enum_keys().flatten().collect::<Vec<_>>()).unwrap_or_default();
    all.into_iter().filter(|n| ["CaptureService", "DevicesFlowUserSvc"].iter().any(|b| n.strip_prefix(b).is_some_and(|r| r.is_empty() || r.starts_with('_')))).collect()
}
fn consent(machine: bool, sub: &str) -> bool {
    let k = RegKey::predef(if machine { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER });
    k.open_subkey(format!("{CONSENT}{sub}")).and_then(|k| k.get_value::<String, _>("Value")).is_ok_and(|v| v.eq_ignore_ascii_case("deny"))
}

/// Each obstacle with the changes that remove it.
fn obstacles() -> Vec<(Issue, Vec<Set>)> {
    let mut o = vec![];
    for s in SERVICE {
        if undo::start_type(s) == Some(4) {
            o.push((Issue::Service(s.into()), vec![Set::start(s, 3)]));
        }
    }
    for s in capture_services() {
        if undo::start_type(&s) == Some(4) {
            // the service manager does not accept changes to the per-user copies
            let set = Set::dword(&format!(r"{SERVICES}\{s}"), "Start", Some(3));
            o.push((Issue::Service(s), vec![set]));
        }
    }
    if consent(true, "") || consent(false, "") {
        o.push((Issue::Denied, [true, false].into_iter().filter(|m| consent(*m, "")).map(|m| Set::text(m, CONSENT, "Value", "Allow")).collect()));
    }
    let sub = r"\NonPackaged";
    if consent(true, sub) || consent(false, sub) {
        o.push((Issue::DeniedDesktop, [true, false].into_iter().filter(|m| consent(*m, sub)).map(|m| Set::text(m, &format!("{CONSENT}{sub}"), "Value", "Allow")).collect()));
    }
    if reg::<u32>(PRIVACY, "LetAppsAccessCamera") == Some(2) {
        o.push((Issue::Policy, vec![Set::dword(PRIVACY, "LetAppsAccessCamera", None)]));
    }
    if reg::<u32>(CAMERA, "AllowCamera") == Some(0) {
        o.push((Issue::CameraOff, vec![Set::dword(CAMERA, "AllowCamera", None)]));
    }
    let capture: Vec<Set> = ["LetAppsAccessGraphicsCaptureProgrammatic", "LetAppsAccessGraphicsCaptureWithoutBorder"].iter().filter(|n| reg::<u32>(PRIVACY, n) == Some(2)).map(|n| Set::dword(PRIVACY, n, None)).collect();
    if !capture.is_empty() {
        o.push((Issue::CapturePolicy, capture));
    }
    let snip: Vec<Set> = TABLET.iter().filter(|k| reg::<u32>(k, "DisableSnippingTool") == Some(1)).map(|k| Set::dword(k, "DisableSnippingTool", None)).collect();
    if !snip.is_empty() {
        o.push((Issue::SnippingTool, snip));
    }
    o
}

/// Also the ones without a driver, which have no class yet.
fn cameras() -> Vec<pnp::Node> {
    pnp::present().iter().filter_map(|i| pnp::node(i, false)).filter(|n| match n.text(&DEVPKEY_Device_Class).as_str() {
        "Camera" | "Image" => true,
        c => c.is_empty() && standard(n),
    }).collect()
}
/// It speaks the language of every USB camera (UVC), which Windows has a driver for.
fn standard(n: &pnp::Node) -> bool {
    n.list(&DEVPKEY_Device_CompatibleIds).iter().any(|i| i.to_uppercase().starts_with(r"USB\CLASS_0E"))
}
fn issue(name: String, code: u32, standard: bool) -> Issue {
    if standard && matches!(code, 1 | 28) { Issue::NoDriver(name) } else { Issue::Device(name, code) }
}

impl Issue {
    /// `repair` has something to do about it. A camera without a driver needs the search for drivers instead.
    pub fn fixable(&self) -> bool {
        !self.needs_driver()
    }
    pub fn needs_driver(&self) -> bool {
        matches!(self, Issue::Device(_, c) if *c != 22)
    }
}

pub fn read() -> State {
    let mut s = State { repaired: undo::pending(UNDO), darkos: sys::is_darkos(), ..Default::default() };
    for n in cameras() {
        let name = [DEVPKEY_Device_FriendlyName, DEVPKEY_Device_DeviceDesc].iter().map(|k| n.text(k)).find(|s| !s.is_empty()).unwrap_or(n.id.clone());
        let code = n.problem().unwrap_or(0);
        if code != 0 {
            s.issues.push(issue(name.clone(), code, standard(&n)));
        }
        s.cameras.push((name, code));
    }
    s.issues.extend(obstacles().into_iter().map(|o| o.0));
    let usb = failed_usb().len();
    if usb > 0 {
        s.issues.push(Issue::Usb(usb));
    }
    s
}

const SERVICE: [&str; 4] = ["camsvc", "FrameServer", "FrameServerMonitor", "stisvc"];
pub fn undo() -> Result<(), String> {
    let _one = alone();
    undo::revert(UNDO, ours)
}
fn ours(s: &Set) -> bool {
    match s {
        Set::Start { service, start } => SERVICE.contains(&service.as_str()) && *start == 4,
        Set::Reg { path, name, .. } => match name.as_str() {
            "Start" => path.strip_prefix(SERVICES).is_some_and(|p| (p.starts_with(r"\CaptureService") || p.starts_with(r"\DevicesFlowUserSvc")) && !p[1..].contains('\\')),
            "Value" => path.starts_with(CONSENT),
            _ => [PRIVACY, CAMERA, TABLET[0], TABLET[1]].contains(&path.as_str()),
        },
    }
}

/// The values changed can be put back with `undo`; the DarkOS items, in the DarkOS page. A failure there does not stop
/// the rest: it comes back as `DarkOS: ...` at the end. `Ok`: what is not in the way any more.
pub fn repair() -> Result<Vec<Issue>, String> {
    let _one = alone();
    let before = read().issues;
    let darkos = if sys::is_darkos() { super::darkos::revert_camera() } else { Ok(()) };
    let sets: Vec<Set> = obstacles().into_iter().flat_map(|o| o.1).collect();
    undo::apply(UNDO, &sets)?;
    for s in ["camsvc", "FrameServer"] {
        let _ = undo::run(s); // Windows also starts them when an app asks for the camera
    }
    let pnputil = |args: &[&str]| {
        let mut c = proc::hidden(super::system32("pnputil.exe"));
        c.args(args);
        proc::output(c, Duration::from_secs(180))
    };
    // one device that refuses does not stop the rest
    let mut bad = vec![];
    for id in failed_usb() {
        bad.extend(pnputil(&["/remove-device", &id]).err()); // the scan below finds it again, from zero
    }
    if before.iter().any(|i| matches!(i, Issue::NoDriver(_))) {
        let _ = super::install::add_driver(&super::windows_dir().join(r"INF\usbvideo.inf")); // what it does shows below
    }
    bad.extend(pnputil(&["/scan-devices"]).err());
    for n in cameras().iter().filter(|n| n.problem() == Some(22)) {
        bad.extend(n.enable().err());
    }
    std::thread::sleep(Duration::from_secs(3));
    darkos.map_err(|e| format!("DarkOS: {e}"))?;
    let after = read().issues;
    let solved: Vec<Issue> = before.into_iter().filter(|i| !after.contains(i)).collect();
    // what did not work matters when nothing else did
    match bad.into_iter().next() {
        Some(e) if solved.is_empty() => Err(e),
        _ => Ok(solved),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn puts_back_only_its_own() {
        use super::*;
        assert!(ours(&Set::dword(&format!(r"{SERVICES}\CaptureService_1a2b"), "Start", Some(4))) && ours(&Set::text(true, CONSENT, "Value", "Deny")));
        assert!(!ours(&Set::dword(&format!(r"{SERVICES}\WinDefend"), "Start", Some(4))) && !ours(&Set::dword(&format!(r"{SERVICES}\CaptureService\..\x"), "Start", Some(4))));
    }
    #[test]
    fn what_the_repair_can_do() {
        use super::Issue::*;
        assert!(Device("c".into(), 22).fixable() && Denied.fixable() && Usb(1).fixable() && NoDriver("c".into()).fixable());
        assert!(!Device("c".into(), 10).fixable() && Device("c".into(), 10).needs_driver());
        let i = |code, standard| super::issue("c".into(), code, standard);
        assert_eq!([i(28, true), i(28, false), i(22, true)], [NoDriver("c".into()), Device("c".into(), 28), Device("c".into(), 22)]);
    }
    #[test]
    fn this_pc() {
        let s = super::read();
        println!("{s:?}");
        assert!(s.cameras.iter().filter(|c| c.1 != 0).count() <= s.issues.len());
    }

    /// Every obstacle put there first, removed by the repair, and back after the undo.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_camera() {
        use super::*;
        sys::only_in_vm();
        let ask = |s: &str| proc::ps(s, Duration::from_secs(60)).unwrap_or_else(|e| format!("ERR {e}")).trim().to_string();
        const LOOK: &str = r"$p='HKLM:\SOFTWARE\Policies\Microsoft\'; $c='Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam'
(@('camsvc','FrameServer' | %{ (gp HKLM:\SYSTEM\CurrentControlSet\Services\$_).Start }) + @((gp HKLM:\$c).Value, (gp HKCU:\$c\NonPackaged).Value, (gp ($p+'Windows\AppPrivacy') -EA 0).LetAppsAccessCamera, (gp ($p+'Camera') -EA 0).AllowCamera, (gp ($p+'TabletPC') -EA 0).DisableSnippingTool)) -join ','";
        println!("start {} {:?}", ask(LOOK), read());
        ask(r"foreach($s in 'camsvc','FrameServer'){ sc.exe config $s start= disabled }
$c='Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam'; sp HKLM:\$c Value Deny; sp HKCU:\$c\NonPackaged Value Deny
$p='HKLM:\SOFTWARE\Policies\Microsoft\'; foreach($k in 'Windows\AppPrivacy','Camera','TabletPC'){ ni ($p+$k) -Force | Out-Null }
sp ($p+'Windows\AppPrivacy') LetAppsAccessCamera 2 -Type DWord; sp ($p+'Camera') AllowCamera 0 -Type DWord; sp ($p+'TabletPC') DisableSnippingTool 1 -Type DWord");
        let broken = ask(LOOK);
        println!("broken {broken} {:?}", read().issues);
        assert_eq!(broken, "4,4,Deny,Deny,2,0,1");
        let solved = repair().unwrap();
        println!("fixed {} {:?} {solved:?}", ask(LOOK), read().issues);
        assert!(solved.contains(&Issue::CameraOff) && solved.contains(&Issue::SnippingTool));
        assert_eq!((ask(LOOK).as_str(), obstacles().len(), read().repaired), ("3,3,Allow,Allow,,,", 0, true));
        undo().unwrap();
        assert_eq!((ask(LOOK), read().repaired), (broken, false));
        repair().unwrap();
        // only when the lab has a camera: turned off, the repair turns it on
        match cameras().into_iter().find(|n| n.problem() == Some(0)) {
            Some(n) => {
                n.disable(true).unwrap();
                assert!(read().issues.iter().any(|i| matches!(i, Issue::Device(_, 22))));
                repair().unwrap();
                assert_eq!(pnp::node(&n.id, false).and_then(|n| n.problem()), Some(0));
            }
            None => println!("no camera here: turning one on again was not tested"),
        }
    }
}
