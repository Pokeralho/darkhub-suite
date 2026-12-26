//! The parts of the PC the page shows, and which device belongs to which.
use super::plan::{Device, Item, Reason};
use crate::re;
use dh_core::i18n::I18n;
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind { Video, Board, Net, Audio, Bluetooth, Storage, Input, Camera, Printer, Usb, Other }
use Kind::*;

pub const KINDS: [Kind; 11] = [Video, Board, Net, Audio, Bluetooth, Storage, Input, Camera, Printer, Usb, Other];

impl Kind {
    pub fn name(self, t: &I18n) -> &str {
        match self {
            Video => t.tx("Vídeo", "Graphics"),
            Board => t.tx("Placa-mãe", "Motherboard"),
            Net => t.tx("Rede", "Network"),
            Audio => t.tx("Áudio", "Audio"),
            Bluetooth => "Bluetooth",
            Storage => t.tx("Armazenamento", "Storage"),
            Input => t.tx("Teclado e mouse", "Keyboard and mouse"),
            Camera => t.tx("Câmera", "Camera"),
            Printer => t.tx("Impressora", "Printer"),
            Usb => "USB",
            Other => t.tx("Outros", "Others"),
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Video => "Monitor",
            Board => "Board",
            Net => "Network",
            Audio => "Headphones",
            Bluetooth => "Bluetooth",
            Storage => "HardDrive",
            Input => "Keyboard",
            Camera => "Camera",
            Printer => "Printer",
            Usb => "Usb",
            Other => "Puzzle",
        }
    }
    /// For `open_tab`.
    pub fn key(self) -> String {
        format!("{self:?}").to_lowercase()
    }
}

/// The picture of one device: closer than the one of its part, when its class or its name say more.
pub fn picture(d: &Device) -> &'static str {
    let Some(k) = kind(d) else { return "Puzzle" };
    let (class, name) = (d.class.to_lowercase(), d.name.to_lowercase());
    let says = |l: &[&str]| l.iter().any(|w| name.contains(w));
    match k {
        Video if d.display => "Gpu",
        Net if says(&["wi-fi", "wifi", "wireless", "802.11", "wlan"]) => "Wifi",
        Net if says(&["bluetooth"]) => "Bluetooth",
        Audio if says(&["microphone", "microfone"]) => "Mic",
        Storage if class == "cdrom" => "Disc",
        Storage if d.id.starts_with("USB") => "Usb",
        Input if class == "mouse" || says(&["mouse", "touchpad", "touch pad", "trackpad"]) => "Mouse",
        Input if says(&["dualsense", "dualshock", "xbox", "gamepad", "game controller", "controlador de jogo", "joystick"]) => "Gamepad2",
        Board if class == "usb" => "Usb",
        Board if class == "securitydevices" => "ShieldCheck",
        Board if class == "firmware" => "Chip",
        _ => k.icon(),
    }
}

/// Classes that are pieces of Windows, not of the PC.
const HIDDEN: [&str; 10] = ["Volume", "VolumeSnapshot", "AudioEndpoint", "Computer", "SoftwareComponent", "SoftwareDevice", "Extension", "Processor", "AudioProcessingObject", "PrintQueue"];

/// `None`: not shown, unless it has a problem.
pub fn kind(d: &Device) -> Option<Kind> {
    let c = d.class.as_str();
    let bad = d.reason.is_some();
    // a touchpad or a mouse shows Windows many pieces, beside the one that is the thing itself
    let piece = c.eq_ignore_ascii_case("HIDClass") && d.id.starts_with(r"HID\") && d.code == 0 && !d.own();
    // 24, 45, 47: Windows remembers it, but it is not there. The USB part of something plugged in only carries the rest
    if !bad && (piece || d.virtual_one() || matches!(d.code, 24 | 45 | 47) || (d.unit != 0 && c.eq_ignore_ascii_case("USB")) || HIDDEN.iter().any(|h| c.eq_ignore_ascii_case(h))) {
        return None;
    }
    if d.display {
        return Some(Video);
    }
    Some(match c.to_lowercase().as_str() {
        "monitor" => Video,
        "net" => Net,
        "media" | "audioendpoint" | "audioprocessingobject" => Audio,
        "bluetooth" => Bluetooth,
        "diskdrive" | "hdc" | "scsiadapter" | "cdrom" | "sdhost" | "volume" => Storage,
        "keyboard" | "mouse" | "hidclass" | "xnacomposite" | "xboxcomposite" => Input,
        "camera" | "image" => Camera,
        "printer" | "printqueue" | "pnpprinters" => Printer,
        // the ports of the board: worth a place of their own only when one fails
        "usb" | "usbdevice" => if bad { Usb } else { Board },
        "system" | "firmware" | "securitydevices" | "computer" | "processor" => Board,
        "" => by_ids(&d.ids),
        _ => Other,
    })
}

/// Windows does not know it yet, but the PCI and USB class codes already say what it is.
fn by_ids(ids: &[String]) -> Kind {
    for i in ids {
        match super::plan::cap(re!(r"(?i)^PCI\\.*CC_([0-9A-F]{4})"), i).to_uppercase().as_str() {
            "" => {}
            c => return match &c[..2] {
                "01" => Storage,
                "02" => Net,
                "03" => Video,
                "04" => Audio,
                "0D" if c == "0D11" => Bluetooth,
                "0D" => Net,
                _ if c == "0C03" => Usb,
                _ => Board,
            },
        }
        match super::plan::cap(re!(r"(?i)^USB\\Class_([0-9A-F]{2})"), i).to_uppercase().as_str() {
            "01" => return Audio,
            "02" => return Net,
            "03" => return Input,
            "07" => return Printer,
            "08" => return Storage,
            "06" | "0E" => return Camera,
            "E0" => return Bluetooth,
            _ => {}
        }
    }
    match ids.first() {
        Some(i) if i.to_uppercase().starts_with("USB") => Usb,
        Some(i) if i.to_uppercase().starts_with("HDAUDIO") => Audio,
        Some(i) if i.to_uppercase().starts_with("BTH") => Bluetooth,
        Some(i) if i.to_uppercase().starts_with("PCI") || i.to_uppercase().starts_with("ACPI") => Board,
        _ => Other,
    }
}

/// How one part is. The first that applies.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// Devices without a driver, or with a bad one.
    Bad(usize),
    Restart,
    Updates(usize),
    /// Turned off by the person: said, but nothing to solve.
    Fine,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    pub kind: Kind,
    /// Places in the list of devices: first the ones that ask for something, then by name.
    pub devices: Vec<usize>,
    pub state: State,
}

pub fn areas(devices: &[Device], items: &[Item]) -> Vec<Area> {
    let kinds: Vec<Option<Kind>> = devices.iter().map(kind).collect();
    let offered = |d: &Device| items.iter().any(|i| i.wanted() && i.on.contains(&d.id));
    let units = |f: &dyn Fn(&Device) -> bool| devices.iter().filter(|d| d.unit != 0 && f(d)).map(|d| d.unit).collect::<HashSet<_>>();
    let sound = units(&|d| d.class.eq_ignore_ascii_case("MEDIA"));
    let hands = units(&|d| ["keyboard", "mouse"].contains(&d.class.to_lowercase().as_str()) || d.ids.iter().any(|i| i.eq_ignore_ascii_case("HID_DEVICE_SYSTEM_GAME")));
    KINDS.iter().filter_map(|k| {
        let mut l: Vec<usize> = (0..devices.len()).filter(|n| kinds[*n] == Some(*k)).collect();
        let rank = |d: &Device| if d.needs() { 0 } else if d.reason.is_some() { 1 } else if offered(d) { 2 } else if d.code == 22 { 3 } else { 4 };
        let part = |d: &Device| !(d.id.starts_with(r"USB\") || d.id.contains(r"\DEV_"));
        l.sort_by_cached_key(|n| {
            let d = &devices[*n];
            (rank(d), !d.dedicated(), !d.own(), d.name.to_lowercase(), part(d))
        });
        if matches!(k, Input | Bluetooth) {
            // one line per thing, and the buttons of a microphone are no keyboard; what asks for something always stays
            let mut seen = HashSet::new();
            l.retain(|n| {
                let d = &devices[*n];
                rank(d) < 4 || d.unit == 0 || (*k != Input || !sound.contains(&d.unit) || hands.contains(&d.unit)) && seen.insert(d.unit)
            });
        }
        let count = |f: &dyn Fn(&Device) -> bool| l.iter().filter(|n| f(&devices[**n])).count();
        let state = match (count(&Device::needs), count(&|d| d.reason == Some(Reason::Restart)), items.iter().filter(|i| i.wanted() && l.iter().any(|n| i.on.contains(&devices[*n].id))).count()) {
            (0, 0, 0) => State::Fine,
            (0, 0, n) => State::Updates(n),
            (0, _, _) => State::Restart,
            (n, _, _) => State::Bad(n),
        };
        (!l.is_empty()).then_some(Area { kind: *k, devices: l, state })
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::plan::Raw;
    fn d(class: &str, id: &str, name: &str, code: u32) -> Device {
        Device::new(Raw { id: id.into(), name: name.into(), class: class.into(), code, ids: vec![id.into()], ..Default::default() })
    }
    #[test]
    fn each_device_has_its_place() {
        for (class, id, code, want) in [
            ("Display", r"PCI\VEN_10DE&DEV_2D05", 0, Some(Video)), ("Monitor", r"DISPLAY\A\1", 0, Some(Video)), ("System", r"ACPI\PNP0C0A\0", 0, Some(Board)), ("USB", r"PCI\VEN_1022&DEV_43EE", 0, Some(Board)),
            ("USB", r"USB\VID_0000&PID_0002\1", 43, Some(Usb)), ("MEDIA", r"HDAUDIO\FUNC_01\1", 0, Some(Audio)), ("MEDIA", r"ROOT\MEDIA\0000", 0, None), ("MEDIA", r"ROOT\MEDIA\0000", 10, Some(Audio)),
            ("AudioEndpoint", r"SWD\MMDEVAPI\x", 0, None), ("Volume", r"STORAGE\VOLUME\x", 0, None), ("DiskDrive", r"SCSI\DISK\1", 0, Some(Storage)), ("PrintQueue", r"SWD\PRINTENUM\x", 0, None),
            ("", r"PCI\VEN_10EC&DEV_8125&CC_020000", 28, Some(Net)), ("", r"PCI\VEN_1022&DEV_1485&CC_130000", 28, Some(Board)), ("", r"USB\VID_1234&PID_1\1", 28, Some(Usb)), ("", r"PCI\VEN_14C3&DEV_0608&CC_0D1100", 28, Some(Bluetooth)),
            ("Biometric", r"USB\VID_1&PID_2\1", 0, Some(Other)), ("HIDClass", r"ACPI\ELAN1200\4", 0, Some(Input)), ("HIDClass", r"HID\ELAN1200&COL03\5", 0, None), ("HIDClass", r"HID\ELAN1200&COL04\5", 22, Some(Input)),
        ] {
            assert_eq!(kind(&d(class, id, "x", code)), want, "{class} {id}");
        }
    }
    #[test]
    fn each_device_has_its_picture() {
        let p = |class: &str, id: &str, name: &str| picture(&d(class, id, name, 0));
        assert_eq!((p("Display", r"PCI\VEN_10DE&DEV_2D05", "RTX"), p("Monitor", r"DISPLAY\A\1", "Dell"), p("Net", r"PCI\A", "Intel(R) Dual Band Wireless-AC 7265"), p("Net", r"PCI\B", "Realtek PCIe GbE")), ("Gpu", "Monitor", "Wifi", "Network"));
        assert_eq!((p("MEDIA", r"USB\A", "fifine Microphone"), p("Mouse", r"HID\A", "G305"), p("HIDClass", r"BTHENUM\A", "DualSense Wireless Controller"), p("Keyboard", r"HID\B", "Ace 60 Pro"), p("HIDClass", r"HID\C", "HID-compliant system controller")), ("Mic", "Mouse", "Gamepad2", "Keyboard", "Puzzle"));
        assert_eq!((p("USB", r"PCI\A", "xHCI"), p("System", r"ACPI\A", "SMBus"), p("Volume", r"STORAGE\A", "x"), p("DiskDrive", r"USBSTOR\DISK", "Kingston")), ("Usb", "Board", "Puzzle", "Usb"));
        for n in ["Gpu", "Wifi", "Mic", "Disc", "Usb", "Mouse", "Gamepad2", "ShieldCheck", "Chip"] {
            assert!(dh_core::ui::has_icon(n), "{n}");
        }
    }
    #[test]
    fn one_line_per_thing() {
        let mut l = [
            d("HIDClass", r"USB\VID_41E4&PID_2103&MI_00\1", "Dispositivo de Entrada USB", 0), d("Keyboard", r"HID\VID_41E4&MI_00\1", "Dispositivo de teclado HID", 0), d("Mouse", r"HID\VID_41E4&MI_02\1", "Mouse HID", 0), d("USB", r"USB\VID_41E4&PID_2103\1", "Composto", 0),
            d("MEDIA", r"USB\VID_3142&MI_00\1", "fifine Microphone", 0), d("HIDClass", r"HID\VID_3142&MI_03\1", "Controle", 0),
            d("Bluetooth", r"BTHENUM\DEV_90B6\1", "DualSense", 0), d("HIDClass", r"BTHENUM\{00001124}\1", "Dispositivo HID Bluetooth", 0), d("Bluetooth", r"BTHENUM\{00001200}\1", "Identificação", 0),
            d("Bluetooth", r"BTH\MS_BTHBRB\1", "Enumerador", 0), d("Keyboard", r"ACPI\PNP0303\1", "Teclado PS/2", 24),
        ];
        for (d, unit) in l.iter_mut().zip([1, 1, 1, 1, 2, 2, 3, 3, 3, 4, 0]) {
            d.unit = unit;
        }
        let said = ["Ace 60 Pro", "", "", "Ace 60 Pro", "fifine Microphone", "", "Periférico", "", "", "", ""].map(String::from);
        crate::driver::plan::real_names(&mut l, &said);
        let names = |l: &[Device]| areas(l, &[]).iter().map(|a| (a.kind, a.devices.iter().map(|n| l[*n].name.clone()).collect::<Vec<_>>())).collect::<Vec<_>>();
        assert_eq!(names(&l), [(Audio, vec!["fifine Microphone".to_string()]), (Bluetooth, vec!["DualSense".into()]), (Input, vec!["Ace 60 Pro".into(), "DualSense".into()])]);
        // a part that fails is never hidden behind the others
        l[2] = Device { unit: 1, ..d("Mouse", r"HID\VID_41E4&MI_02\1", "Mouse HID", 10) };
        assert_eq!(areas(&l, &[]).iter().find(|a| a.kind == Input).map(|a| (a.state, a.devices.len())), Some((State::Bad(1), 3)));
    }
    #[test]
    fn what_asks_comes_first() {
        let l = [d("Net", r"PCI\A", "Aaa", 0), d("Net", r"PCI\B", "Bbb", 28), d("Net", r"PCI\C", "Ccc", 0), d("Net", r"PCI\D", "Ddd", 22), d("Bluetooth", r"USB\E", "Eee", 0), d("MEDIA", r"HDAUDIO\F", "Fff", 14)];
        let i = |on: &str, firmware: bool| Item { on: vec![on.into()], firmware, ..Default::default() };
        let a = areas(&l, &[i(r"PCI\C", false), i(r"USB\E", true)]);
        assert_eq!(a.iter().map(|a| (a.kind, a.state)).collect::<Vec<_>>(), [(Net, State::Bad(1)), (Audio, State::Restart), (Bluetooth, State::Fine)], "firmware does not count");
        assert_eq!(a[0].devices, [1, 2, 3, 0]);
        assert_eq!(areas(&l[..1], &[i(r"PCI\A", false)])[0].state, State::Updates(1));
    }
}
