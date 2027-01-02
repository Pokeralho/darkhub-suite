//! What is plugged into which USB port, what may be switched off, and the rules for USB storage.
use crate::pnp;
use crate::usb_hub::{self, Link, Socket};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use windows::Win32::Devices::Properties::*;
use windows::Win32::System::Power::*;
use windows::core::GUID;
use winreg::RegKey;
use winreg::enums::*;

/// Seconds until a keyboard or mouse comes back by itself.
pub const REVERT: u64 = 20;

#[derive(Clone, Debug, Default)]
pub struct Device {
    id: String,
    name: String,
    /// The product name the device itself reports.
    bus_name: String,
    class: String,
    service: String,
    problem: u32,
    location: String,
    parent: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Gamepad, Input, Keyboard, Mouse, Storage, Camera, Audio, Serial, Bluetooth, Hid, Other }

#[derive(Clone, Debug)]
pub struct Port {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub port: u32,
    /// The device id of the hub it is plugged into.
    pub hub: String,
    pub enabled: bool,
    pub problem: u32,
    /// Has a keyboard or mouse in it, whatever it is mainly.
    pub input: bool,
    pub parts: Vec<String>,
    /// Speed and power, when the hub tells.
    pub link: Option<Link>,
    /// Soldered or wired inside the PC: nobody can unplug it.
    pub inside: bool,
}
/// What ports hang from: the ones of the PC itself, or a hub that was plugged in.
#[derive(Clone, Debug, PartialEq)]
pub struct Hub {
    pub id: String,
    pub name: String,
    pub root: bool,
    pub sockets: Vec<Socket>,
}

fn starts(s: &str, p: &str) -> bool {
    s.get(..p.len()).is_some_and(|x| x.eq_ignore_ascii_case(p))
}

/// "Port_#0006.Hub_#0003" is port 6 of hub 3.
fn location(s: &str) -> Option<(u32, u32)> {
    let (p, h) = s.strip_prefix("Port_#")?.split_once(".Hub_#")?;
    Some((p.parse().ok()?, h.parse().ok()?))
}

/// Switching one of these off could cut the keyboard and the mouse at once.
fn is_hub(d: &Device) -> bool {
    let n = d.name.to_lowercase();
    starts(&d.id, r"PCI\") || starts(&d.id, r"USB\ROOT_HUB") || starts(&d.service, "usbhub") || n.contains("host controller") || n.contains("controlador de host") || n.split(|c: char| !c.is_alphanumeric()).any(|w| w == "hub")
}

/// Windows' own names, which say nothing about the device.
fn generic(n: &str) -> bool {
    let n = n.to_lowercase();
    n.is_empty() || ["composite", "composto", "dispositivo de entrada usb", "usb input device", "hid-compliant", "compatível com hid", "compativel com hid", "dispositivo de teclado hid", "hid keyboard device", "usb mass storage", "armazenamento em massa", "uas"].iter().any(|g| if *g == "uas" { n.contains("(uas") } else { n.contains(g) })
}

pub fn ports(list: &[Device]) -> Vec<Port> {
    let find = |id: &str| list.iter().find(|d| d.id.eq_ignore_ascii_case(id));
    let top = |d: &Device| -> Option<usize> {
        let mut cur = find(&d.id);
        for _ in 0..8 {
            let c = cur?;
            if starts(&c.id, r"USB\VID_") && location(&c.location).is_some() {
                return list.iter().position(|d| std::ptr::eq(d, c));
            }
            cur = find(&c.parent);
        }
        None
    };
    let mut groups: Vec<(usize, Vec<&Device>)> = vec![];
    for (i, d) in list.iter().enumerate() {
        let Some(t) = top(d).filter(|t| !is_hub(d) && !is_hub(&list[*t])) else { continue };
        let g = match groups.iter().position(|g| g.0 == t) {
            Some(g) => &mut groups[g],
            None => {
                groups.push((t, vec![]));
                groups.last_mut().unwrap()
            }
        };
        if i != t {
            g.1.push(d);
        }
    }
    let mut out: Vec<Port> = groups.into_iter().filter_map(|(t, kids)| {
        let d = &list[t];
        let port = location(&d.location)?.0;
        let all = || std::iter::once(d).chain(kids.iter().copied());
        let has = |c: &str| all().any(|d| d.class.eq_ignore_ascii_case(c));
        let names = all().map(|d| format!("{} {}", d.name, d.bus_name)).collect::<Vec<_>>().join(" ").to_lowercase();
        // a wireless keyboard does not show under the Bluetooth adapter that carries it
        let input = has("Keyboard") || has("Mouse") || has("Bluetooth");
        // gaming mice also carry a keyboard (macros) and keyboards a mouse
        let kind = if ["controlador de jogo", "game controller", "gamecontroller", "gamepad", "xbox", "dualsense", "dualshock", "wireless controller"].iter().any(|k| names.contains(k)) { Kind::Gamepad }
            else if has("Keyboard") && has("Mouse") { Kind::Input } else if has("Keyboard") { Kind::Keyboard } else if has("Mouse") { Kind::Mouse }
            // a headset or a camera may carry a small disk with its program
            else if has("Camera") { Kind::Camera } else if has("Media") || has("AudioEndpoint") { Kind::Audio }
            else if has("DiskDrive") || kids.iter().any(|k| starts(&k.id, "USBSTOR")) { Kind::Storage } else if has("Image") { Kind::Camera } else if has("Ports") { Kind::Serial } else if has("Bluetooth") { Kind::Bluetooth } else if has("HIDClass") { Kind::Hid } else { Kind::Other };
        let name = [&d.bus_name, &d.name].into_iter().chain(kids.iter().flat_map(|k| [&k.bus_name, &k.name])).find(|n| !generic(n)).unwrap_or(&d.name);
        Some(Port { id: d.id.clone(), name: if name.is_empty() { d.id.clone() } else { name.clone() }, kind, port, hub: d.parent.clone(), enabled: d.problem != 22, problem: d.problem, input, parts: kids.iter().map(|k| k.name.clone()).collect(), link: None, inside: false })
    }).collect();
    out.sort_by(|a, b| (&a.hub, a.port).cmp(&(&b.hub, b.port)));
    out
}

/// The hubs with their connectors, the ones of the PC first, and what each device agreed with its port. A hub that did not answer
/// shows the ports with something in them.
fn hubs(list: &[Device], ports: &mut [Port], ask: impl Fn(&str) -> Option<Vec<usb_hub::Raw>>) -> Vec<Hub> {
    let root = |d: &Device| starts(&d.id, r"USB\ROOT_HUB");
    let mut l: Vec<&Device> = list.iter().filter(|d| starts(&d.id, r"USB\") && is_hub(d)).collect();
    l.sort_by_key(|d| (!root(d), &d.id));
    let raw: Vec<_> = l.iter().map(|d| {
        let own = || ports.iter().filter(|p| p.hub.eq_ignore_ascii_case(&d.id)).map(|p| usb_hub::Raw::seen(p.port)).collect();
        (d.id.clone(), ask(&d.id).unwrap_or_else(own))
    }).collect();
    let mut out: Vec<Hub> = l.iter().zip(usb_hub::sockets(&raw)).map(|(d, sockets)| {
        let from = list.iter().find(|p| p.id.eq_ignore_ascii_case(&d.parent)).filter(|_| root(d)).unwrap_or(d);
        let name = if generic(&from.bus_name) { &from.name } else { &from.bus_name };
        Hub { id: d.id.clone(), name: name.clone(), root: root(d), sockets: sockets.into_iter().filter(|s| s.reach || s.used).collect() }
    }).collect();
    for p in ports {
        if let Some(s) = out.iter().flat_map(|h| &h.sockets).find(|s| s.is(&p.hub, p.port)) {
            (p.link, p.inside) = (s.link, !s.reach);
        }
    }
    out.retain(|h| !h.sockets.is_empty());
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub name: String,
    pub present: bool,
    pub last: Option<i64>,
}
/// Something that can be unplugged safely: one device and the letters on it.
#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub id: String,
    pub letters: Vec<char>,
    pub label: String,
    pub free: u64,
    pub total: u64,
}
#[derive(Clone, Debug, Default)]
pub struct State {
    pub ports: Vec<Port>,
    pub hubs: Vec<Hub>,
    pub seen: Vec<Seen>,
    pub drives: Vec<Drive>,
    pub rules: Rules,
    /// Port devices that carry Windows itself.
    pub windows_on: Vec<String>,
}

fn device(n: &pnp::Node) -> Device {
    let name = n.text(&DEVPKEY_Device_FriendlyName);
    Device {
        id: n.id.clone(),
        name: if name.is_empty() { n.text(&DEVPKEY_Device_DeviceDesc) } else { name },
        bus_name: n.text(&DEVPKEY_Device_BusReportedDeviceDesc).trim().into(),
        class: n.text(&DEVPKEY_Device_Class),
        service: n.text(&DEVPKEY_Device_Service),
        problem: n.problem().unwrap_or(0),
        location: n.text(&DEVPKEY_Device_LocationInfo),
        parent: n.text(&DEVPKEY_Device_Parent),
    }
}

pub fn read() -> State {
    // fast USB drives (UAS) sit on the SCSI bus, below a USB device
    let ids: Vec<String> = ["USB", "HID", "USBSTOR", "SCSI"].iter().flat_map(|b| pnp::ids(Some(b))).collect();
    let list: Vec<Device> = ids.iter().filter_map(|i| pnp::node(i, false)).map(|n| device(&n)).collect();
    let mut seen: Vec<Seen> = ids.iter().filter(|i| starts(i, "USBSTOR") || starts(i, "SCSI")).filter_map(|i| {
        let present = pnp::node(i, false).is_some();
        let n = pnp::node(i, true)?;
        let parent = n.text(&DEVPKEY_Device_Parent);
        if starts(i, "SCSI") && !starts(&parent, r"USB\") {
            return None;
        }
        let name = device(&n).name;
        Some(Seen { name: if name.is_empty() { i.clone() } else { name }, present, last: n.time(&DEVPKEY_Device_LastArrivalDate) })
    }).collect();
    seen.sort_by_key(|s| std::cmp::Reverse(s.last));
    let (drives, windows_on) = drives();
    let mut ports = ports(&list);
    // the controllers of the root hubs, only for their names
    let mut all = list.clone();
    all.extend(list.iter().filter(|d| starts(&d.id, r"USB\ROOT_HUB")).filter_map(|d| pnp::node(&d.parent, false)).map(|n| device(&n)));
    let hubs = hubs(&all, &mut ports, usb_hub::read);
    State { ports, hubs, seen, drives, rules: Rules::read(), windows_on }
}

/// Unpluggable drives, and the devices (any level up) below which Windows lives.
fn drives() -> (Vec<Drive>, Vec<String>) {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows::Win32::Devices::DeviceAndDriverInstallation::*;
    use windows::Win32::Foundation::HANDLE;
    use windows::core::HSTRING;
    const DISK: GUID = GUID::from_u128(0x53f56307_b6bf_11d0_94f2_00a0c91efb8b);
    // (type, number) of the disk behind an open device; no access rights needed
    let number = |path: &str| -> Option<(u32, u32)> {
        let f = std::fs::OpenOptions::new().access_mode(0).share_mode(3).open(path).ok()?;
        let (mut b, mut n) = ([0u32; 3], 0);
        const GET_DEVICE_NUMBER: u32 = 0x2D1080;
        unsafe { windows::Win32::System::IO::DeviceIoControl(HANDLE(f.as_raw_handle()), GET_DEVICE_NUMBER, None, 0, Some((&raw mut b).cast()), 12, Some(&mut n), None) }.ok()?;
        (n == 12).then_some((b[0], b[1]))
    };
    let mut disks = vec![];
    for id in ["USBSTOR", "SCSI"].iter().flat_map(|b| pnp::ids(Some(b))) {
        let mut b = vec![0u16; 2048];
        if unsafe { CM_Get_Device_Interface_ListW(&DISK, &HSTRING::from(&id), &mut b, CM_GET_DEVICE_INTERFACE_LIST_PRESENT) } == CR_SUCCESS {
            let path = String::from_utf16_lossy(b.split(|c| *c == 0).next().unwrap_or(&[]));
            if let (false, Some(n), Some(node)) = (path.is_empty(), number(&path), pnp::node(&id, false)) {
                disks.push((n, node));
            }
        }
    }
    let windows = std::env::var("SystemDrive").ok().and_then(|s| s.chars().next()).unwrap_or('C').to_ascii_uppercase();
    let (mut out, mut system): (Vec<Drive>, Vec<String>) = (vec![], vec![]);
    for d in sysinfo::Disks::new_with_refreshed_list().list() {
        let Some(letter) = d.mount_point().to_string_lossy().chars().next().filter(char::is_ascii_alphabetic) else { continue };
        let Some((_, node)) = number(&format!(r"\\.\{letter}:")).and_then(|n| disks.iter().find(|x| x.0 == n)) else { continue };
        let mut chain = vec![];
        let (mut up, mut eject) = (pnp::node(&node.id, false), None);
        while let Some(n) = up.filter(|_| chain.len() < 8) {
            if eject.is_none() && n.num(&DEVPKEY_Device_Capabilities).is_some_and(|c| c & CM_DEVCAP_REMOVABLE.0 != 0) {
                eject = Some(n.id.clone());
            }
            chain.push(n.id.clone());
            up = n.parent();
        }
        if letter.to_ascii_uppercase() == windows {
            system = chain;
            continue;
        }
        let Some(id) = eject.filter(|_| chain.iter().any(|c| starts(c, r"USB\VID_"))) else { continue };
        let (free, total) = (d.available_space(), d.total_space());
        match out.iter_mut().find(|x| x.id == id) {
            Some(x) => {
                x.letters.push(letter);
                x.free += free;
                x.total += total;
            }
            None => out.push(Drive { id, letters: vec![letter], label: d.name().to_string_lossy().into(), free, total }),
        }
    }
    out.retain(|d| !system.contains(&d.id));
    (out, system)
}

pub fn eject(id: &str) -> Result<(), String> {
    if !drives().0.iter().any(|d| d.id == id) {
        return Err(String::new());
    }
    pnp::node(id, false).ok_or_else(String::new)?.eject()
}

const STORAGE: [&str; 2] = [r"SYSTEM\CurrentControlSet\Services\USBSTOR", r"SYSTEM\CurrentControlSet\Services\UASPStor"];
const PROTECT: &str = r"SYSTEM\CurrentControlSet\Control\StorageDevicePolicies";
const USB_GROUP: GUID = GUID::from_u128(0x2a737441_1930_4402_8d77_b2bebba308a3);
const SUSPEND: GUID = GUID::from_u128(0x48e6b7a6_50f5_4782_a5d4_53bb8f07e226);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rules {
    /// Start type of the two storage drivers (4 = never).
    storage: [Option<u32>; 2],
    protect: Option<u32>,
    /// Active power plan, value on mains and on battery.
    suspend: Option<(u128, u32, u32)>,
}
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum Rule { Block, ReadOnly, Suspend }

fn dword(k: &RegKey, path: &str, name: &str) -> Option<u32> {
    k.open_subkey(path).ok()?.get_value(name).ok()
}
fn put_dword(k: &RegKey, path: &str, name: &str, v: Option<u32>) -> std::io::Result<()> {
    match v {
        Some(v) => k.create_subkey(path)?.0.set_value(name, &v),
        None => match k.open_subkey_with_flags(path, KEY_SET_VALUE).and_then(|k| k.delete_value(name)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r,
        },
    }
}

impl Rules {
    fn read() -> Self {
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        let suspend = unsafe {
            let mut p: *mut GUID = std::ptr::null_mut();
            PowerGetActiveScheme(None, &mut p).is_ok().then(|| {
                let g = *p;
                windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(p.cast())));
                let (mut ac, mut dc) = (0, 0);
                (PowerReadACValueIndex(None, Some(&g), Some(&USB_GROUP), Some(&SUSPEND), &mut ac).is_ok() && PowerReadDCValueIndex(None, Some(&g), Some(&USB_GROUP), Some(&SUSPEND), &mut dc) == 0).then_some((g.to_u128(), ac, dc))
            }).flatten()
        };
        Rules { storage: STORAGE.map(|s| dword(&hklm, s, "Start")), protect: dword(&hklm, PROTECT, "WriteProtect"), suspend }
    }
    /// `None`: this Windows does not have it.
    pub fn on(&self, r: Rule) -> Option<bool> {
        match r {
            Rule::Block => self.storage.iter().any(Option::is_some).then(|| self.storage.iter().flatten().all(|s| *s == 4)),
            Rule::ReadOnly => Some(self.protect == Some(1)),
            Rule::Suspend => self.suspend.map(|s| s.1 != 0),
        }
    }
    /// One of the two storage drivers is off and the other is not: fast drives still work.
    pub fn half_blocked(&self) -> bool {
        self.on(Rule::Block) == Some(false) && self.storage.contains(&Some(4))
    }
    /// The same rules with one switched. Turning off goes back to what `before` had.
    fn with(&self, r: Rule, on: bool, before: Option<&Rules>) -> Rules {
        let mut n = self.clone();
        match r {
            Rule::Block => {
                for (i, s) in n.storage.iter_mut().enumerate().filter(|(_, s)| s.is_some()) {
                    // 3 = started when needed, the default of both
                    *s = Some(if on { 4 } else { before.and_then(|b| b.storage[i]).filter(|v| *v != 4).unwrap_or(3) });
                }
            }
            Rule::ReadOnly => n.protect = if on { Some(1) } else { before.and_then(|b| b.protect).filter(|v| *v != 1) },
            Rule::Suspend => n.suspend = n.suspend.map(|s| (s.0, on.into(), on.into())),
        }
        n
    }
    /// The same rules with one exactly as it was in `was`.
    fn put_back(&self, r: Rule, was: &Rules) -> Rules {
        let mut n = self.clone();
        match r {
            Rule::Block => n.storage = was.storage,
            Rule::ReadOnly => n.protect = was.protect,
            Rule::Suspend => n.suspend = was.suspend,
        }
        n
    }
    /// The value for the ports belongs to a power plan that is not the one of these.
    fn other_plan(&self, o: &Rules) -> bool {
        self.suspend.map(|s| s.0) != o.suspend.map(|s| s.0)
    }
    /// Writes only what differs from the way it is now.
    fn write(&self, now: &Rules) -> Result<(), String> {
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        for i in 0..2 {
            if self.storage[i] != now.storage[i] && self.storage[i].is_some() && now.storage[i].is_some() {
                put_dword(&hklm, STORAGE[i], "Start", self.storage[i]).map_err(|e| e.to_string())?;
            }
        }
        if self.protect != now.protect {
            put_dword(&hklm, PROTECT, "WriteProtect", self.protect).map_err(|e| e.to_string())?;
        }
        if let Some((g, ac, dc)) = self.suspend.filter(|_| self.suspend != now.suspend) {
            let g = GUID::from_u128(g);
            unsafe {
                PowerWriteACValueIndex(None, &g, Some(&USB_GROUP), Some(&SUSPEND), ac).ok().map_err(|e| e.to_string())?;
                let r = PowerWriteDCValueIndex(None, &g, Some(&USB_GROUP), Some(&SUSPEND), dc);
                windows::Win32::Foundation::WIN32_ERROR(r).ok().map_err(|e| e.to_string())?;
                // makes the plan in use take the new value; a plan that is not in use stays that way
                if now.suspend.is_some_and(|n| n.0 == g.to_u128()) {
                    PowerSetActiveScheme(None, Some(&g)).ok().map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Before {
    /// Older notes: all rules, without saying which one changed.
    Rules(Rules),
    Rule(Rule, Rules),
    /// Device that was on.
    On(String),
}
/// What a change replaced.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub at: i64,
    pub what: String,
    #[serde(default)]
    to: Option<bool>,
    before: Before,
}
impl Change {
    /// The device that was switched off; `None` for a rule.
    pub fn device(&self) -> Option<&str> {
        if let Before::On(id) = &self.before { Some(id) } else { None }
    }
    /// The rule is as it was before this change: there is nothing to undo.
    pub fn is_back(&self, now: &Rules) -> bool {
        match &self.before {
            Before::On(_) => false,
            Before::Rule(r, was) => now.put_back(*r, was) == *now,
            Before::Rules(was) => was == now,
        }
    }
    /// Switched on or off. `None`: an older note that does not say.
    pub fn to(&self) -> Option<bool> {
        self.to.or(matches!(self.before, Before::On(_)).then_some(false))
    }
}
pub fn changes() -> Vec<Change> {
    dh_core::settings::load("usb-undo")
}
/// Gives back what `forget` needs when the change does not happen after all.
fn note(what: &str, to: Option<bool>, before: Before) -> Result<i64, String> {
    let mut l = changes();
    let at = chrono::Utc::now().timestamp_millis();
    l.insert(0, Change { at, what: what.into(), to, before });
    l.truncate(50);
    dh_core::settings::save("usb-undo", &l).map(|()| at).map_err(|e| e.to_string())
}
fn forget(at: i64) -> Result<(), String> {
    let mut l = changes();
    if let Some(i) = l.iter().position(|c| c.at == at) {
        l.remove(i);
    }
    dh_core::settings::save("usb-undo", &l).map_err(|e| e.to_string())
}

#[derive(Debug, PartialEq)]
pub enum Fail {
    /// Windows runs from this device.
    Windows,
    Gone,
    Text(String),
}
impl From<String> for Fail {
    fn from(s: String) -> Self {
        Fail::Text(s)
    }
}

pub fn set_rule(r: Rule, on: bool, title: &str) -> Result<(), Fail> {
    let now = Rules::read();
    let before = changes().into_iter().find_map(|c| match c.before {
        Before::Rules(b) | Before::Rule(_, b) if b.on(r) == Some(false) => Some(b),
        _ => None,
    });
    change_rule(r, title, &now, &now.with(r, on, before.as_ref()))
}
fn change_rule(r: Rule, title: &str, now: &Rules, want: &Rules) -> Result<(), Fail> {
    if want == now {
        return Ok(());
    }
    if r != Rule::Suspend && want.on(r) == Some(true) && drives().1.iter().any(|d| starts(d, r"USB\")) {
        return Err(Fail::Windows); // Windows on a USB drive would not start again
    }
    let at = note(title, want.on(r), Before::Rule(r, now.clone()))?;
    let done = want.write(now).map_err(Fail::from).and_then(|()| if Rules::read().on(r) == want.on(r) { Ok(()) } else { Err(Fail::Text("verify".into())) });
    // half written: the note stays, it is the way back
    if done.is_err() && Rules::read() == *now {
        forget(at)?;
    }
    done
}

/// Switches a device. A keyboard or mouse is only switched off after the program that brings it back is running, and in
/// a way that a restart undoes: `Some` says when it comes back unless `keep_off` is called.
pub fn set_device(id: &str, on: bool) -> Result<Option<Instant>, Fail> {
    let s = read();
    let p = s.ports.iter().find(|p| p.id == id).ok_or(Fail::Gone)?;
    if !on && s.windows_on.iter().any(|w| w.eq_ignore_ascii_case(id)) {
        return Err(Fail::Windows);
    }
    let node = pnp::node(id, false).ok_or(Fail::Gone)?;
    let mut back = None;
    if on {
        node.enable()?;
    } else if p.input {
        back = Some(arm(id)?);
        node.disable(false)?; // written down only when it is to stay off
    } else {
        off_for_good(&node, &p.name)?;
    }
    if is_off(id) == on { Err(Fail::Text("verify".into())) } else { Ok(back) }
}
fn is_off(id: &str) -> bool {
    pnp::node(id, false).and_then(|n| n.problem()) == Some(22)
}
fn off_for_good(n: &pnp::Node, name: &str) -> Result<(), Fail> {
    let at = note(name, Some(false), Before::On(n.id.clone()))?;
    if let Err(e) = n.disable(true) {
        forget(at)?;
        return Err(e.into());
    }
    Ok(())
}

pub fn undo(c: &Change) -> Result<(), Fail> {
    match &c.before {
        Before::On(id) => set_device(id, true).map(|_| ()),
        Before::Rules(r) => {
            let now = Rules::read();
            note(&c.what, None, Before::Rules(now.clone()))?;
            r.write(&now)?;
            Ok(())
        }
        Before::Rule(r, was) => {
            let now = Rules::read();
            let want = now.put_back(*r, was);
            if now.other_plan(&want) {
                // it goes back in its own power plan, and the rule on screen, of the plan in use, stays as it is
                want.write(&now)?;
                return Ok(forget(c.at)?);
            }
            change_rule(*r, &c.what, &now, &want)
        }
    }
}

fn keep_file(id: &str) -> std::path::PathBuf {
    use sha2::Digest;
    let h = sha2::Sha256::digest(id.to_uppercase().as_bytes());
    dh_core::settings::data_dir().join("usb-keep").join(h[..12].iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// Runs apart from DarkHub, so the keyboard comes back even if DarkHub closes meanwhile.
fn revert_script(id: &str, keep: &std::path::Path) -> String {
    let (id, keep) = (dh_core::proc::ps_quote(id), dh_core::proc::ps_quote(&keep.display().to_string()));
    format!("Start-Sleep -Seconds {REVERT}
if (-not (Test-Path -LiteralPath {keep})) {{ Enable-PnpDevice -InstanceId {id} -Confirm:$false }}
Remove-Item -LiteralPath {keep} -Force -ErrorAction SilentlyContinue")
}

/// Gives back the earliest moment it can act.
fn arm(id: &str) -> Result<Instant, String> {
    use base64::Engine;
    let keep = keep_file(id);
    std::fs::create_dir_all(keep.parent().unwrap_or(&keep)).map_err(|e| e.to_string())?;
    match std::fs::remove_file(&keep) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
        _ => {}
    }
    let utf16: Vec<u8> = revert_script(id, &keep).encode_utf16().flat_map(u16::to_le_bytes).collect();
    let at = Instant::now() + Duration::from_secs(REVERT);
    let null = std::process::Stdio::null;
    let mut c = dh_core::proc::powershell();
    c.args(["-EncodedCommand", &base64::engine::general_purpose::STANDARD.encode(utf16)]).stdin(null()).stdout(null()).stderr(null());
    let mut c = c.spawn().map_err(|e| e.to_string())?;
    std::thread::sleep(Duration::from_millis(500));
    match c.try_wait() {
        Ok(None) => Ok(at),
        r => Err(format!("powershell.exe: {r:?}")),
    }
}

/// Leaves the keyboard or mouse off, after a restart too. Only counts before the time is up.
pub fn keep_off(id: &str, name: &str) -> Result<(), Fail> {
    std::fs::write(keep_file(id), "").map_err(|e| e.to_string())?;
    off_for_good(&pnp::node(id, false).ok_or(Fail::Gone)?, name)
}

/// When the time is up: is it on again? If the other program failed, tries once more. Unplugged counts as on.
pub fn came_back(id: &str) -> bool {
    if is_off(id) && let Some(n) = pnp::node(id, false) {
        let _ = n.enable(); // the answer is the state below
    }
    !is_off(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dev(id: &str, name: &str, class: &str, location: &str, parent: &str) -> Device {
        Device { id: id.into(), name: name.into(), class: class.into(), location: location.into(), parent: parent.into(), ..Default::default() }
    }
    fn sample() -> Vec<Device> {
        vec![
            dev(r"PCI\VEN_1022&DEV_15B6\4&1", "AMD USB 3.10 eXtensible Host Controller", "USB", "", ""),
            dev(r"USB\ROOT_HUB30\5&1", "USB Root Hub (USB 3.0)", "USB", "", r"PCI\VEN_1022&DEV_15B6\4&1"),
            dev(r"USB\VID_046D&PID_C539\6&A", "USB Composite Device", "USB", "Port_#0006.Hub_#0003", r"USB\ROOT_HUB30\5&1"),
            dev(r"USB\VID_046D&PID_C539&MI_00\7&B", "Dispositivo de Entrada USB", "HIDClass", "0002.0000", r"USB\VID_046D&PID_C539\6&A"),
            dev(r"HID\VID_046D&PID_C539&MI_00\8&C", "Mouse compatível com HID", "Mouse", "", r"usb\VID_046D&PID_C539&MI_00\7&B"),
            dev(r"USB\VID_0781&PID_5581\4C53", "USB Mass Storage Device", "USB", "Port_#0002.Hub_#0004", r"USB\ROOT_HUB30\5&1"),
            dev(r"USBSTOR\DISK&VEN_SANDISK\4C53&0", "SanDisk Ultra USB Device", "DiskDrive", "", r"USB\VID_0781&PID_5581\4C53"),
            dev(r"USB\VID_046D&PID_0825\9", "Logi C270 HD WebCam", "Camera", "Port_#0001.Hub_#0003", r"USB\ROOT_HUB30\5&1"),
            dev(r"USB\VID_05E3&PID_0610\1", "Generic USB Hub", "USB", "Port_#0009.Hub_#0003", r"USB\ROOT_HUB30\5&1"),
        ]
    }
    #[test]
    fn groups_by_port() {
        let mut l = sample();
        let p = ports(&l);
        assert_eq!(p.iter().map(|p| (p.port, p.kind, p.name.as_str())).collect::<Vec<_>>(), [
            (1, Kind::Camera, "Logi C270 HD WebCam"),
            (2, Kind::Storage, "SanDisk Ultra USB Device"),
            (6, Kind::Mouse, "USB Composite Device"),
        ]);
        assert!(p[2].input && !p[0].input && p[2].parts.len() == 2 && p.iter().all(|p| p.enabled && p.hub == r"USB\ROOT_HUB30\5&1"));
        l[5].problem = 22;
        assert!(!ports(&l)[1].enabled);
        l[2].service = "USBHUB3".into();
        assert_eq!(ports(&l).len(), 2, "a hub without the word in its name");
    }
    /// Some headsets carry a small disk with the program of their maker.
    #[test]
    fn a_headset_with_a_disk_inside_is_a_headset() {
        let mut l = sample();
        l.push(dev(r"USB\VID_040D&PID_3408\1", "USB Composite Device", "USB", "Port_#0003.Hub_#0003", r"USB\ROOT_HUB30\5&1"));
        l.push(dev(r"USB\VID_040D&PID_3408&MI_00\2", "USBAudio2.0", "MEDIA", "0000.0000", r"USB\VID_040D&PID_3408\1"));
        l.push(dev(r"USBSTOR\DISK&VEN_VIA\3&0", "VIA Setup USB Device", "DiskDrive", "", r"USB\VID_040D&PID_3408\1"));
        assert_eq!(ports(&l).iter().find(|p| p.port == 3 && p.id.contains("040D")).map(|p| p.kind), Some(Kind::Audio));
        // a printer with a slot for cards still warns about what is on the card
        l[10].class = "Image".into();
        assert_eq!(ports(&l).iter().find(|p| p.id.contains("040D")).map(|p| p.kind), Some(Kind::Storage));
    }
    #[test]
    fn hubs_that_answer_and_hubs_that_do_not() {
        let l = sample();
        let mut p = ports(&l);
        let h = hubs(&l, &mut p, |_| None);
        assert_eq!(h.iter().map(|h| (&*h.name, h.root, h.sockets.len())).collect::<Vec<_>>(), [("AMD USB 3.10 eXtensible Host Controller", true, 3)]);
        assert!(p.iter().all(|p| p.link.is_none() && !p.inside));
        let h = hubs(&l, &mut p, |id| Some((1..=if starts(id, r"USB\ROOT") { 9 } else { 4 }).map(usb_hub::Raw::seen).collect()));
        assert_eq!(h.iter().map(|h| (&*h.name, h.root, h.sockets.len())).collect::<Vec<_>>(), [("AMD USB 3.10 eXtensible Host Controller", true, 9), ("Generic USB Hub", false, 4)]);
    }
    #[test]
    fn locations() {
        assert_eq!(location("Port_#0006.Hub_#0003"), Some((6, 3)));
        assert_eq!(location("Barramento PCI 7"), None);
    }
    #[test]
    fn rules_go_back() {
        let was = Rules { storage: [Some(3), None], protect: None, suspend: Some((7, 1, 0)) };
        let blocked = was.with(Rule::Block, true, None);
        assert_eq!((blocked.storage, blocked.on(Rule::Block)), ([Some(4), None], Some(true)));
        assert_eq!(blocked.with(Rule::Block, false, Some(&was)), was);
        let half = Rules { storage: [Some(4), Some(3)], ..was.clone() };
        assert!(half.half_blocked() && !blocked.half_blocked());
        assert_eq!(half.with(Rule::Block, false, None).storage, [Some(3), Some(3)]);
        assert_eq!(was.with(Rule::ReadOnly, true, None).with(Rule::ReadOnly, false, None), was);
        assert_eq!(was.with(Rule::Suspend, false, None).suspend, Some((7, 0, 0)));
        assert_eq!(Rules::default().on(Rule::Suspend), None);
        // undoing the block leaves the read-only rule, switched later, alone
        let later = blocked.with(Rule::ReadOnly, true, None).with(Rule::Suspend, false, None);
        let undone = later.put_back(Rule::Block, &was);
        assert_eq!((undone.storage, undone.protect, undone.suspend), (was.storage, Some(1), Some((7, 0, 0))));
        assert_eq!(undone.put_back(Rule::Suspend, &was).suspend, was.suspend);
        // an entry of the list says by itself when there is nothing left to undo
        let c = Change { at: 1, what: "x".into(), to: Some(true), before: Before::Rule(Rule::Block, was.clone()) };
        assert!(!c.is_back(&later) && c.is_back(&undone));
        assert!(!was.other_plan(&later) && was.other_plan(&Rules { suspend: Some((8, 1, 1)), ..was.clone() }));
    }
    #[test]
    fn old_notes_still_open() {
        let l: Vec<Change> = serde_json::from_str(r#"[{"at":2,"what":"a","before":{"Rules":{"storage":[3,3],"protect":null,"suspend":[7,1,1]}}},{"at":1,"what":"b","before":{"On":"USB\\X"}}]"#).unwrap();
        assert_eq!((l[0].to(), l[1].to()), (None, Some(false)));
        let c = Change { at: 3, what: "c".into(), to: Some(true), before: Before::Rule(Rule::Block, Rules::default()) };
        assert_eq!(serde_json::from_str::<Change>(&serde_json::to_string(&c).unwrap()).unwrap(), c);
    }
    #[test]
    fn dword_in_a_test_key() {
        let root = RegKey::predef(HKEY_CURRENT_USER);
        let path = format!(r"Software\DarkHubNativeTest{}usb", std::process::id());
        put_dword(&root, &path, "x", None).unwrap(); // nothing there yet
        put_dword(&root, &path, "x", Some(1)).unwrap();
        let a = dword(&root, &path, "x");
        put_dword(&root, &path, "x", None).unwrap();
        let b = dword(&root, &path, "x");
        root.delete_subkey_all(&path).unwrap();
        assert_eq!((a, b), (Some(1), None));
    }
    #[test]
    fn script_survives_odd_names() {
        let s = revert_script(r"USB\VID'; calc '", std::path::Path::new(r"C:\a'b"));
        assert!(s.contains(r"-InstanceId 'USB\VID''; calc '''") && s.contains(r"'C:\a''b'") && s.starts_with("Start-Sleep -Seconds 20\n"));
    }
    #[test]
    fn this_pc() {
        let s = read();
        println!("{:#?}\n{:?}\n{:?}\n{:?}", s.ports, s.seen, s.drives, s.rules);
        // a virtual machine may have no USB at all
        assert!((s.hubs.is_empty() || !s.ports.is_empty()) && s.rules.on(Rule::Block).is_some());
        println!("{:#?}", s.hubs);
        // every device sits in one connector that the hubs told about, and Windows gives its speed
        for p in s.ports.iter().filter(|p| p.enabled && p.problem == 0) {
            assert_eq!(s.hubs.iter().flat_map(|h| &h.sockets).filter(|x| x.is(&p.hub, p.port)).count(), 1, "{p:?}");
            assert!(p.link.is_some(), "{p:?}");
        }
    }

    fn ask(script: &str) -> String {
        dh_core::proc::ps(script, std::time::Duration::from_secs(60)).unwrap_or_else(|e| format!("ERR {e}")).trim().into()
    }
    /// A device switched off like a keyboard: a restart would bring it back, the other program does after the time, and
    /// "keep off" writes it down. Uses the stick of the lab, so the test keeps its keyboard.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_usb_safety_net() {
        dh_core::sys::only_in_vm();
        let p = read().ports.into_iter().find(|p| p.kind == Kind::Storage).expect("the USB stick");
        let node = || pnp::node(&p.id, false).unwrap();
        // the search indexer or the antivirus may look at the drive for a moment
        let off = || (0..10).any(|_| node().disable(false).is_ok() || { std::thread::sleep(Duration::from_secs(2)); false });
        let flags = || ask(&format!("[int](gp 'HKLM:\\SYSTEM\\CurrentControlSet\\Enum\\{}').ConfigFlags", p.id));
        arm(&p.id).unwrap();
        assert!(off());
        assert_eq!((is_off(&p.id), node().stays_off(), flags().as_str()), (true, false, "0"), "off now, on after a restart");
        std::thread::sleep(Duration::from_secs(REVERT + 8));
        assert!(!is_off(&p.id), "the other program brought it back");

        let notes = changes().len();
        arm(&p.id).unwrap();
        assert!(off());
        keep_off(&p.id, &p.name).unwrap();
        assert_eq!((is_off(&p.id), node().stays_off(), flags().as_str(), changes().len()), (true, true, "1", notes + 1));
        std::thread::sleep(Duration::from_secs(REVERT + 8));
        assert!(is_off(&p.id), "kept off");
        undo(&changes()[0]).unwrap();
        assert_eq!((is_off(&p.id), flags().as_str()), (false, "0"));

        assert!(off());
        assert!(came_back(&p.id) && !is_off(&p.id), "the second try");
    }

    /// The value for the ports goes back in the power plan that it came from, also when another one is in use.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_usb_suspend_of_another_plan() {
        dh_core::sys::only_in_vm();
        let was = Rules::read();
        let on = was.on(Rule::Suspend).expect("the setting");
        set_rule(Rule::Suspend, !on, "suspend").unwrap();
        let c = changes().remove(0);
        let old = GUID::from_u128(was.suspend.unwrap().0);
        let new = ask(&format!("$g=[regex]::Match((powercfg /duplicatescheme {old:?} | Out-String),'[0-9a-f-]{{36}}').Value; powercfg /setactive $g; $g"));
        assert!(Rules::read().other_plan(&was), "{new}");
        undo(&c).unwrap();
        assert!(!changes().contains(&c));
        ask(&format!("powercfg /setactive {old:?}; powercfg /delete {new}"));
        assert_eq!(Rules::read().suspend, was.suspend);
    }

    /// The stick of the lab off and on, and each storage rule on and back.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_usb() {
        dh_core::sys::only_in_vm();
        let s = read();
        for p in &s.ports {
            println!("{:?} {} {} enabled {} input {}", p.kind, p.name, p.id, p.enabled, p.input);
        }
        println!("{:?}\n{:?}\n{:?}", s.drives, s.seen, s.windows_on);
        let stick = s.ports.iter().find(|p| p.kind == Kind::Storage).expect("the USB stick").id.clone();
        let status = || ask(&format!("(Get-PnpDevice -InstanceId '{stick}').Problem; @(Get-Disk | ? BusType -eq USB).Count")).replace("\r\n", " ").replace('\n', " ");
        assert_eq!(status(), "CM_PROB_NONE 1");
        let hold = std::path::PathBuf::from(format!("{}:\\hold.txt", s.drives[0].letters[0]));
        let open = std::fs::File::create(&hold).unwrap();
        assert_eq!(set_device(&stick, false), Err(Fail::Text("busy".into())));
        assert_eq!(ask(&format!("(gp 'HKLM:\\SYSTEM\\CurrentControlSet\\Enum\\{stick}').ConfigFlags")), "0", "it would come up off after a restart");
        drop(open);
        std::fs::remove_file(&hold).unwrap();
        // the search indexer or the antivirus may look at the drive for a moment
        let off = || (0..10).any(|_| set_device(&stick, false).is_ok() || { std::thread::sleep(std::time::Duration::from_secs(2)); false });
        assert!(off());
        assert_eq!(status(), "CM_PROB_DISABLED 0");
        assert!(read().ports.iter().any(|p| p.id == stick && !p.enabled), "still listed, as off");
        assert_eq!(undo(&changes()[0]), Ok(()));
        std::thread::sleep(std::time::Duration::from_secs(3));
        assert_eq!(status(), "CM_PROB_NONE 1");

        let start = Rules::read();
        let look = "$s='HKLM:\\SYSTEM\\CurrentControlSet\\'; \"$((gp ($s+'Services\\USBSTOR')).Start) $((gp ($s+'Services\\UASPStor')).Start) $((gp ($s+'Control\\StorageDevicePolicies') -EA 0).WriteProtect) $((powercfg /q SCHEME_CURRENT 2a737441-1930-4402-8d77-b2bebba308a3 48e6b7a6-50f5-4782-a5d4-53bb8f07e226 | select -Last 3) -replace '.*: ' -join ',')\"";
        let first = ask(look);
        println!("{first}");
        for r in [Rule::Block, Rule::ReadOnly, Rule::Suspend] {
            let was = Rules::read().on(r).unwrap();
            assert_eq!(set_rule(r, !was, "t"), Ok(()));
            println!("{r:?} {}", ask(look));
            assert_ne!(ask(look), first);
            if r == Rule::ReadOnly {
                // Windows only reads this rule when the stick is plugged in
                assert!(off());
                set_device(&stick, true).unwrap();
                std::thread::sleep(std::time::Duration::from_secs(4));
                println!("read only? {}", ask("(Get-Disk | ? BusType -eq USB).IsReadOnly"));
            }
            assert_eq!(set_rule(r, was, "t"), Ok(()));
            assert_eq!(ask(look), first, "{r:?}");
        }
        assert_eq!(Rules::read(), start);
        // two rules on, the first undone: the second stays
        set_rule(Rule::Block, true, "t").unwrap();
        let first_change = changes()[0].clone();
        set_rule(Rule::ReadOnly, true, "t").unwrap();
        undo(&first_change).unwrap();
        assert_eq!((Rules::read().on(Rule::Block), Rules::read().on(Rule::ReadOnly)), (Some(false), Some(true)));
        set_rule(Rule::ReadOnly, false, "t").unwrap();
        assert_eq!(Rules::read(), start);
        assert!(off());
        set_device(&stick, true).unwrap();
        let drive = read().drives[0].id.clone();
        let busy = (0..15).map_while(|_| eject(&drive).err().inspect(|_| std::thread::sleep(std::time::Duration::from_secs(2)))).collect::<Vec<_>>();
        println!("eject refused {busy:?}");
        assert!(busy.len() < 15 && read().drives.is_empty());
        ask("pnputil /scan-devices");
    }
}
