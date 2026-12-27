//! How the devices on PCI call the processor: by line or by message, with what priority and on which core. The settings are
//! the documented values below `Interrupt Management` of each device, and Windows reads them when the device starts.
use crate::cpu::{Core, Cpu};
use crate::reg::{self, Kept, Root, Want};
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::*;
use windows::Win32::Foundation::DEVPROPKEY;
use windows::core::{GUID, HSTRING};

const ENUM: &str = r"SYSTEM\CurrentControlSet\Enum";
pub const FILE: &str = "tuning-interrupts";
const MSI: &str = r"Device Parameters\Interrupt Management\MessageSignaledInterruptProperties";
const POLICY: &str = r"Device Parameters\Interrupt Management\Affinity Policy";
/// IrqPolicySpecifiedProcessors.
const THESE_CORES: u32 = 4;
/// IrqPriorityHigh.
const HIGH: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub enum Kind {
    Card,
    Network,
    Usb,
    Audio,
    Storage,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub service: String,
    /// What it says it can do: 1 line, 2 MSI, 4 MSI-X.
    pub can: u32,
    /// Interrupts that Windows gave it: how many, and whether they are messages. `None`: not told.
    pub now: Option<(usize, bool)>,
    pub set: Settings,
}
/// What the registry has; `None`: absent, Windows and the driver decide.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub msi: Option<u64>,
    pub priority: Option<u64>,
    pub policy: Option<u64>,
    pub mask: Option<u64>,
}
/// One thing the recommendation changes on a device.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Messages,
    Priority,
    /// Number of the core, from 1, and its mask.
    Core(usize, u64),
}

impl Device {
    fn key(&self, below: &str) -> String {
        format!(r"{ENUM}\{}\{below}", self.id)
    }
    pub fn messages(&self) -> bool {
        self.now.map_or(self.set.msi == Some(1), |n| n.1)
    }
    pub fn able(&self) -> bool {
        self.can & 6 != 0
    }
    /// The core that somebody chose, when it is only one of this processor.
    pub fn core(&self, cpu: &Cpu) -> Option<usize> {
        let mask = self.set.mask.filter(|m| *m > 0 && self.set.policy == Some(u64::from(THESE_CORES)))?;
        cpu.cores.iter().position(|c| c.threads.iter().filter(|t| t.1 == 0).fold(0, |m, t| m | 1u64 << t.2) & mask == mask)
    }
    /// `still`: a desktop. On a laptop a core that must always answer costs battery, so Windows keeps choosing it.
    fn changes(&self, cpu: &Cpu, still: bool) -> Vec<Change> {
        let mut l = vec![];
        // only drivers known to take messages. An explicit 0 of a sound card is its maker saying no; a network driver says
        // what it takes when it is installed
        let takes = match self.kind {
            Kind::Card => true,
            Kind::Usb => self.service.eq_ignore_ascii_case("USBXHCI") && self.set.msi.is_none(),
            Kind::Audio => self.service.eq_ignore_ascii_case("HDAudBus") && self.set.msi.is_none(),
            Kind::Network | Kind::Storage => false,
        };
        if takes && self.able() && !self.messages() && self.set.msi != Some(1) {
            l.push(Change::Messages);
        }
        if self.kind == Kind::Card && self.set.priority != Some(u64::from(HIGH)) {
            l.push(Change::Priority);
        }
        // cores that somebody already chose stay
        if still && self.set.mask.is_none() && self.set.policy.is_none() && let Some([card, net]) = cpu.spare() {
            let at = |c: &Core| Change::Core(cpu.cores.iter().position(|x| x == c).unwrap_or(0) + 1, c.mask());
            match self.kind {
                Kind::Card => l.push(at(card)),
                Kind::Network => l.push(at(net)),
                _ => {}
            }
        }
        l
    }
}

/// What to change in this PC. Empty: it is as recommended.
pub fn advice(l: &[Device], cpu: &Cpu, still: bool) -> Vec<(Device, Vec<Change>)> {
    l.iter().map(|d| (d.clone(), d.changes(cpu, still))).filter(|x| !x.1.is_empty()).collect()
}
fn wants(l: &[(Device, Vec<Change>)]) -> Vec<Want> {
    let mut out = vec![];
    for (d, c) in l {
        let mut add = |below, name: &str, value| out.push(Want { path: d.key(below), name: name.into(), value });
        for c in c {
            match c {
                Change::Messages => add(MSI, "MSISupported", reg::dword(1)),
                Change::Priority => add(POLICY, "DevicePriority", reg::dword(HIGH)),
                Change::Core(_, mask) => {
                    // the cores first: the policy without them would name none
                    add(POLICY, "AssignmentSetOverride", (reg::BINARY, mask.to_le_bytes().to_vec()));
                    add(POLICY, "DevicePolicy", reg::dword(THESE_CORES));
                }
            }
        }
    }
    out
}
pub fn apply(root: &Root, l: &[(Device, Vec<Change>)]) -> Result<(), String> {
    root.apply(FILE, &wants(l))
}
fn ours(k: &Kept) -> bool {
    let Some(rest) = k.path.strip_prefix(ENUM).and_then(|p| p.strip_prefix(r"\PCI\")) else { return false };
    let ok = |below: &str, names: &[&str]| rest.strip_suffix(below).and_then(|r| r.strip_suffix('\\')).is_some_and(|dev| dev.split('\\').count() == 2) && names.contains(&k.name.as_str());
    ok(MSI, &["MSISupported"]) || ok(POLICY, &["DevicePriority", "DevicePolicy", "AssignmentSetOverride"])
}
pub fn back(root: &Root) -> Result<(), String> {
    root.back(FILE, ours, |_| true)
}

/// What DarkHub changed here, and whether Windows did not start again since.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mine {
    pub any: bool,
    pub waits: bool,
}
pub fn mine() -> Mine {
    let up = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    since(&reg::kept(FILE), now.saturating_sub(up))
}
fn since(l: &[Kept], boot: u64) -> Mine {
    Mine { any: !l.is_empty(), waits: l.iter().any(|k| k.at >= boot) }
}

pub fn fill(root: &Root, d: &mut Device) -> Result<(), String> {
    let get = |below, name| Ok::<_, String>(root.get(&d.key(below), name)?.as_ref().and_then(reg::number));
    d.set = Settings { msi: get(MSI, "MSISupported")?, priority: get(POLICY, "DevicePriority")?, policy: get(POLICY, "DevicePolicy")?, mask: get(POLICY, "AssignmentSetOverride")? };
    Ok(())
}
/// The devices of this PC that matter to a game, the graphics card first.
pub fn read(root: &Root) -> Result<Vec<Device>, String> {
    let mut l: Vec<Device> = ids().iter().filter_map(|id| device(id)).collect();
    for d in &mut l {
        fill(root, d)?;
    }
    l.sort_by(|a, b| a.kind.partial_cmp(&b.kind).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.name.cmp(&b.name)));
    Ok(l)
}

/// DEVPKEY_PciDevice_* of pciprop.h.
const fn pci(pid: u32) -> DEVPROPKEY {
    DEVPROPKEY { fmtid: GUID::from_u128(0x3ab22e31_8264_4b4e_9af5_a8d2d8e33e62), pid }
}
const BASE_CLASS: DEVPROPKEY = pci(3);
const SUB_CLASS: DEVPROPKEY = pci(4);
const INTERRUPTS: DEVPROPKEY = pci(14);

fn kind(class: u32, sub: u32) -> Option<Kind> {
    match (class, sub) {
        (3, _) => Some(Kind::Card),
        (2, _) => Some(Kind::Network),
        (12, 3) => Some(Kind::Usb),
        (4, _) => Some(Kind::Audio),
        (1, 6 | 8) => Some(Kind::Storage),
        _ => None,
    }
}
fn device(id: &str) -> Option<Device> {
    let mut inst = 0;
    if unsafe { CM_Locate_DevNodeW(&mut inst, &HSTRING::from(id), CM_LOCATE_DEVNODE_NORMAL) } != CR_SUCCESS {
        return None;
    }
    let kind = kind(number(inst, &BASE_CLASS)?, number(inst, &SUB_CLASS)?)?;
    let name = [DEVPKEY_Device_FriendlyName, DEVPKEY_Device_DeviceDesc].iter().map(|k| text(inst, k)).find(|n| !n.is_empty()).unwrap_or_else(|| id.into());
    Some(Device { id: id.into(), name, kind, service: text(inst, &DEVPKEY_Device_Service), can: number(inst, &INTERRUPTS).unwrap_or(0), now: given(inst), set: Settings::default() })
}
fn ids() -> Vec<String> {
    let (bus, flags, mut n) = (HSTRING::from("PCI"), CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT, 0);
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut n, &bus, flags) != CR_SUCCESS {
            return vec![];
        }
        let mut b = vec![0u16; n as usize + 1024];
        if CM_Get_Device_ID_ListW(&bus, &mut b, flags) != CR_SUCCESS {
            return vec![];
        }
        b.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
    }
}
fn property(inst: u32, key: &DEVPROPKEY) -> Option<Vec<u8>> {
    let (mut b, mut kind, mut n) = (vec![0u8; 4096], DEVPROPTYPE::default(), 4096);
    (unsafe { CM_Get_DevNode_PropertyW(inst, key, &mut kind, Some(b.as_mut_ptr()), &mut n, 0) } == CR_SUCCESS).then(|| {
        b.truncate(n as usize);
        b
    })
}
fn number(inst: u32, key: &DEVPROPKEY) -> Option<u32> {
    Some(u32::from_le_bytes(property(inst, key)?.get(..4)?.try_into().ok()?))
}
fn text(inst: u32, key: &DEVPROPKEY) -> String {
    let w: Vec<u16> = property(inst, key).unwrap_or_default().as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|c| *c != 0).collect();
    String::from_utf16_lossy(&w)
}
/// The interrupts of the device since it started. Messages have a number below zero.
fn given(inst: u32) -> Option<(usize, bool)> {
    let (mut conf, mut l) = (0, vec![]);
    unsafe {
        if CM_Get_First_Log_Conf(Some(&mut conf), inst, ALLOC_LOG_CONF) != CR_SUCCESS {
            return None;
        }
        let mut last = conf;
        loop {
            let mut next = 0;
            let more = CM_Get_Next_Res_Des(&mut next, last, ResType_IRQ, None, 0) == CR_SUCCESS;
            if last != conf {
                let _ = CM_Free_Res_Des_Handle(last);
            }
            if !more {
                break;
            }
            let (mut b, mut size) = ([0u8; 256], 0);
            if CM_Get_Res_Des_Data_Size(&mut size, next, 0) == CR_SUCCESS && size as usize <= b.len() && CM_Get_Res_Des_Data(next, b.as_mut_ptr().cast(), size, 0) == CR_SUCCESS {
                // count, type and flags come first, 32 bits each
                l.push(i32::from_le_bytes([b[12], b[13], b[14], b[15]]));
            }
            last = next;
        }
        let _ = CM_Free_Log_Conf_Handle(conf);
    }
    l.first().map(|n| (l.len(), *n < 0))
}

/// The devices of the author's PC with what they said, for the tests and to draw the page.
#[cfg(any(test, debug_assertions))]
pub fn made_up() -> Vec<Device> {
    let d = |id: &str, name: &str, kind, service: &str, can, now, msi| Device { id: format!(r"PCI\{id}\4&1&0&0019"), name: name.into(), kind, service: service.into(), can, now, set: Settings { msi, ..Default::default() } };
    vec![
        d("VEN_10DE&DEV_2D05", "NVIDIA GeForce RTX 5060", Kind::Card, "nvlddmkm", 7, Some((1, false)), None),
        d("VEN_10EC&DEV_8168", "Realtek PCIe GbE Family Controller", Kind::Network, "rt68cx21", 7, Some((1, true)), Some(1)),
        d("VEN_1022&DEV_149C", "AMD USB 3.10 eXtensible Host Controller", Kind::Usb, "USBXHCI", 7, Some((8, true)), Some(1)),
        d("VEN_1022&DEV_1487", "High Definition Audio Controller", Kind::Audio, "HDAudBus", 3, Some((1, false)), Some(0)),
        d("VEN_2646&DEV_5024", "Standard NVM Express Controller", Kind::Storage, "stornvme", 7, Some((17, true)), Some(1)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu;
    #[test]
    fn what_is_recommended() {
        let (l, six) = (made_up(), cpu::made_up("5600X").unwrap());
        let a = advice(&l, &six, true);
        assert_eq!(a.iter().map(|x| (x.0.kind, x.1.clone())).collect::<Vec<_>>(), [(Kind::Card, vec![Change::Messages, Change::Priority, Change::Core(6, 1 << 10)]), (Kind::Network, vec![Change::Core(5, 1 << 8)])]);
        // few cores, or a laptop: Windows keeps choosing the core
        for (cpu, still) in [("laptop", true), ("5600X", false)] {
            assert_eq!(advice(&l, &cpu::made_up(cpu).unwrap(), still).iter().map(|x| x.1.clone()).collect::<Vec<_>>(), [vec![Change::Messages, Change::Priority]]);
        }
        // the device does not say it can: never
        let mut old = l.clone();
        old[0].can = 1;
        assert!(!advice(&old, &six, true)[0].1.contains(&Change::Messages));
        // sound: only where its driver said nothing
        old[3].set.msi = None;
        assert!(advice(&old, &six, true).iter().any(|x| x.0.kind == Kind::Audio && x.1 == [Change::Messages]));
        // what the person chose stays
        old[1].set = Settings { policy: Some(5), ..Default::default() };
        assert!(!advice(&old, &six, true).iter().any(|x| x.0.kind == Kind::Network));
    }
    #[test]
    fn writes_it_and_takes_it_back() {
        let _one = crate::testkit::alone();
        let (root, mut l, six) = (Root::test("irq"), made_up(), cpu::made_up("5600X").unwrap());
        root.apply("test-irq-before", &[Want { path: l[0].key(MSI), name: "MSISupported".into(), value: reg::dword(0) }]).unwrap();
        l.iter_mut().for_each(|d| fill(&root, d).unwrap());
        assert_eq!((l[0].set.msi, l[1].set.msi), (Some(0), None));
        apply(&root, &advice(&l, &six, true)).unwrap();
        l.iter_mut().for_each(|d| fill(&root, d).unwrap());
        assert_eq!(l[0].set, Settings { msi: Some(1), priority: Some(3), policy: Some(4), mask: Some(1 << 10) });
        assert_eq!(root.get(&l[0].key(POLICY), "AssignmentSetOverride").unwrap(), Some((reg::BINARY, vec![0, 4, 0, 0, 0, 0, 0, 0])), "little-endian, as Windows reads it");
        assert_eq!((l[0].core(&six), l[1].core(&six), l[2].core(&six)), (Some(5), Some(4), None));
        assert!(l.iter().all(|d| d.kind != Kind::Storage || d.set == Settings::default()));
        assert!(reg::kept(FILE).iter().all(ours) && mine() == Mine { any: true, waits: true });
        back(&root).unwrap();
        l.iter_mut().for_each(|d| fill(&root, d).unwrap());
        assert_eq!((l[0].set.clone(), l[1].set.clone(), mine().any), (Settings { msi: Some(0), ..Default::default() }, Settings::default(), false));
        root.delete();
    }
    #[test]
    fn only_these_places_and_the_restart() {
        let k = |p: String, n: &str| Kept { path: p, name: n.into(), at: 100, ..Default::default() };
        let d = &made_up()[0];
        assert!(ours(&k(d.key(MSI), "MSISupported")));
        for (p, n) in [(d.key(MSI), "Other"), (d.key("Device Parameters"), "MSISupported"), (format!(r"{ENUM}\USB\a\b\{MSI}"), "MSISupported"), (format!(r"{ENUM}\PCI\a\{MSI}"), "MSISupported")] {
            assert!(!ours(&k(p, n)));
        }
        let l = [k(d.key(MSI), "MSISupported")];
        assert_eq!((since(&l, 90).waits, since(&l, 110).waits, since(&[], 0)), (true, false, Mine::default()));
    }
    /// Reading only.
    #[test]
    fn the_devices_of_this_pc() {
        for d in read(&Root::machine()).unwrap() {
            eprintln!("{:?} {} can {} now {:?} {:?} {}", d.kind, d.name, d.can, d.now, d.set, d.service);
            assert!(d.id.starts_with("PCI\\") && !d.name.is_empty());
        }
    }
}
