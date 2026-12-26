//! The other drivers that Windows already has for a device, and changing to one of them. Windows' device manager has the
//! same list under "Let me pick from a list of available drivers".
use super::plan::{Device, Vendor, nvidia_version};
use super::store::{self, Entry};
use super::{Status, alone, reboot_pending};
use std::path::Path;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::core::HSTRING;

/// A driver in the store of Windows that fits one device.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fit {
    pub name: String,
    pub provider: String,
    pub version: String,
    pub date: String,
    /// Whole path.
    pub inf: String,
}
impl Fit {
    pub fn file(&self) -> String {
        Path::new(&self.inf).file_name().unwrap_or_default().to_string_lossy().to_lowercase()
    }
    fn microsoft(&self) -> bool {
        self.provider.to_lowercase().contains("microsoft") && !self.file().starts_with("oem")
    }
    /// The version as its maker writes it.
    pub fn shown(&self, d: &Device) -> String {
        Some(nvidia_version(&self.version)).filter(|v| d.gpu == Some(Vendor::Nvidia) && self.provider.contains("NVIDIA") && !v.is_empty()).unwrap_or(self.version.clone())
    }
}

/// Windows' list for one device. Given back to Windows when dropped.
struct List {
    set: HDEVINFO,
    dev: SP_DEVINFO_DATA,
}
impl Drop for List {
    fn drop(&mut self) {
        let _ = unsafe { SetupDiDestroyDeviceInfoList(self.set) }; // the drivers in it go too
    }
}
fn text(b: &[u16]) -> String {
    String::from_utf16_lossy(b.split(|c| *c == 0).next().unwrap_or(&[]))
}
impl List {
    fn of(id: &str) -> windows::core::Result<Self> {
        unsafe {
            let mut l = List { set: SetupDiCreateDeviceInfoList(None, None)?, dev: SP_DEVINFO_DATA { cbSize: size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() } };
            SetupDiOpenDeviceInfoW(l.set, &HSTRING::from(id), None, 0, Some(&mut l.dev))?;
            let mut p = SP_DEVINSTALL_PARAMS_W { cbSize: size_of::<SP_DEVINSTALL_PARAMS_W>() as u32, ..Default::default() };
            SetupDiGetDeviceInstallParamsW(l.set, Some(&l.dev), &mut p)?;
            p.FlagsEx |= DI_FLAGSEX_ALLOWEXCLUDEDDRVS;
            SetupDiSetDeviceInstallParamsW(l.set, Some(&l.dev), &p)?;
            SetupDiBuildDriverInfoList(l.set, Some(&mut l.dev), SPDIT_COMPATDRIVER)?;
            Ok(l)
        }
    }
    fn all(&self) -> Vec<(SP_DRVINFO_DATA_V2_W, Fit)> {
        let mut out: Vec<(SP_DRVINFO_DATA_V2_W, Fit)> = vec![];
        for n in 0.. {
            let mut d = SP_DRVINFO_DATA_V2_W { cbSize: size_of::<SP_DRVINFO_DATA_V2_W>() as u32, ..Default::default() };
            if unsafe { SetupDiEnumDriverInfoW(self.set, Some(&self.dev), SPDIT_COMPATDRIVER, n, &mut d) }.is_err() {
                break;
            }
            // the size asks only for the fixed part: Windows says that the ids after it do not fit, and still fills the rest
            let mut more = SP_DRVINFO_DETAIL_DATA_W { cbSize: size_of::<SP_DRVINFO_DETAIL_DATA_W>() as u32, ..Default::default() };
            let _ = unsafe { SetupDiGetDriverInfoDetailW(self.set, Some(&self.dev), &d, Some(&mut more), size_of::<SP_DRVINFO_DETAIL_DATA_W>() as u32, None) };
            let ft = (d.DriverDate.dwHighDateTime as u64) << 32 | d.DriverDate.dwLowDateTime as u64;
            let v = d.DriverVersion;
            let f = Fit {
                name: text(&d.Description), provider: text(&d.ProviderName), version: [48, 32, 16, 0].map(|s| (v >> s & 0xFFFF).to_string()).join("."),
                date: chrono::DateTime::from_timestamp((ft / 10_000_000) as i64 - 11_644_473_600, 0).map(|t| t.format("%Y-%m-%d").to_string()).filter(|d| d != "2006-06-21").unwrap_or_default(), inf: text(&more.InfFileName),
            };
            // the same driver comes once per id of the device
            if !f.inf.is_empty() && !out.iter().any(|(_, o)| (o.file(), &o.version) == (f.file(), &f.version)) {
                out.push((d, f));
            }
        }
        out
    }
}

/// Devices nobody should change this way: a wrong one leaves the PC without keyboard, mouse, disk or start.
const NEVER: [&str; 14] = ["Keyboard", "Mouse", "HIDClass", "System", "DiskDrive", "HDC", "SCSIAdapter", "CDROM", "Volume", "USB", "Computer", "Processor", "Firmware", "SecurityDevices"];
pub fn can_choose(d: &Device) -> bool {
    !d.class.is_empty() && !d.virtual_one() && !NEVER.iter().any(|c| c.eq_ignore_ascii_case(&d.class))
}

/// Drivers of the same maker, and the generic one of Windows, apart.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Others {
    pub makers: Vec<Fit>,
    pub generic: Option<Fit>,
}
pub fn others(d: &Device) -> Result<Others, String> {
    Ok(sorted(d, List::of(&d.id).map_err(|e| e.message())?.all().into_iter().map(|f| f.1).collect()))
}
fn sorted(d: &Device, l: Vec<Fit>) -> Others {
    let (mut makers, mut generic) = (vec![], None);
    for f in l.into_iter().filter(|f| (f.file(), &f.version) != (d.inf.to_lowercase(), &d.version)) {
        if f.microsoft() {
            generic.get_or_insert(f); // the best one comes first
        } else if f.file().starts_with("oem") || f.provider == d.provider {
            makers.push(f);
        }
    }
    makers.sort_by(|a, b| b.date.cmp(&a.date));
    Others { makers, generic }
}
/// Changes to a driver of that list, and writes it in the journal. `Ok(true)`: Windows must restart.
pub fn change(d: &Device, to: &Fit) -> Result<bool, String> {
    let _one = alone();
    let r = put(&d.id, to);
    let (result, detail) = match &r {
        Ok(restart) => (if *restart { Status::Reboot } else { Status::Done }, String::new()),
        Err(e) => (Status::Failed, e.clone()),
    };
    store::write(vec![Entry { at: chrono::Utc::now().timestamp_millis(), device: d.name.clone(), from: d.shown(), to: to.shown(d), result, detail }]);
    r
}
fn put(id: &str, to: &Fit) -> Result<bool, String> {
    let l = List::of(id).map_err(|e| e.message())?;
    let (d, _) = l.all().into_iter().find(|(_, f)| f == to).ok_or("--")?;
    let (waiting, mut restart) = (reboot_pending(), false.into());
    unsafe { DiInstallDevice(None, l.set, &l.dev, Some(&d), DIINSTALLDEVICE_FLAGS(0), Some(&mut restart)) }.map_err(|e| e.message())?;
    Ok(restart.as_bool() || (!waiting && reboot_pending()))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn f(provider: &str, inf: &str, version: &str, date: &str) -> Fit {
        Fit { name: "Wi-Fi 7265".into(), provider: provider.into(), version: version.into(), date: date.into(), inf: format!(r"C:\Windows\INF\{inf}") }
    }
    #[test]
    fn only_what_makes_sense() {
        let d = Device { class: "Net".into(), id: r"PCI\X".into(), provider: "Intel".into(), inf: "oem7.inf".into(), version: "2.0".into(), ..Default::default() };
        let o = sorted(&d, vec![f("Intel", "oem7.inf", "2.0", "2020-01-01"), f("Microsoft", "netwtw04.inf", "1.0", ""), f("Microsoft", "netwtw02.inf", "0.9", ""), f("Intel", "oem3.inf", "1.5", "2018-01-01"), f("Somebody", "netx.inf", "9.0", "2024-01-01"), f("Intel", "oem9.inf", "2.1", "2021-01-01")]);
        assert_eq!(o.makers.iter().map(|f| f.version.as_str()).collect::<Vec<_>>(), ["2.1", "1.5"], "not the one in use, nor one of somebody else that came with Windows");
        assert_eq!(o.generic.map(|f| f.version), Some("1.0".into()));
        let card = Device { gpu: Some(Vendor::Nvidia), ..Default::default() };
        assert_eq!((f("NVIDIA", "oem1.inf", "32.0.16.2101", "").shown(&card), f("Microsoft", "display.inf", "10.0.26100.1", "").shown(&card), f("Intel", "oem1.inf", "2.0", "").shown(&d)), ("621.01".into(), "10.0.26100.1".into(), "2.0".into()));
        assert!(can_choose(&d));
        for class in ["keyboard", "DiskDrive", "System", ""] {
            assert!(!can_choose(&Device { class: class.into(), ..d.clone() }), "{class}");
        }
    }
    /// The list of the real graphics card, network and sound of this PC. Nothing changes.
    #[test]
    fn this_pc() {
        let l = super::super::devices();
        for d in l.iter().filter(|d| can_choose(d)).take(12) {
            let t = std::time::Instant::now();
            println!("{} {} {} {:?} {:?}", d.name, d.version, d.inf, others(d), t.elapsed());
        }
        let card = l.iter().find(|d| d.display).unwrap();
        let all = List::of(&card.id).unwrap().all();
        assert!(all.iter().any(|(_, f)| f.file() == card.inf.to_lowercase() && f.version == card.version), "the one in use is in Windows' list: {all:?}", all = all.iter().map(|f| &f.1).collect::<Vec<_>>());
        assert!(others(&Device { id: "no such device".into(), ..Default::default() }).is_err());
    }
    /// Another driver goes in and the first one comes back, on the first device that Windows has two for.
    #[test]
    #[ignore = "changes Windows: only in the test VM"]
    fn vm_change_and_back() {
        dh_core::sys::only_in_vm();
        let now = |id: &str| super::super::devices().into_iter().find(|d| d.id == id).unwrap();
        let (d, to) = super::super::devices().into_iter().filter(|d| can_choose(d) && !d.inf.is_empty()).find_map(|d| {
            let o = others(&d).ok()?;
            Some((d, o.makers.into_iter().next().or(o.generic)?))
        }).expect("no device of this PC has a second driver");
        let first = List::of(&d.id).unwrap().all().into_iter().map(|f| f.1).find(|f| (f.file(), &f.version) == (d.inf.to_lowercase(), &d.version)).unwrap();
        println!("{} {} {} to {to:?}: restart {:?}", d.name, d.inf, d.version, change(&d, &to).unwrap());
        assert_eq!((now(&d.id).inf.to_lowercase(), store::journal()[0].to.clone()), (to.file(), to.shown(&d)));
        change(&now(&d.id), &first).unwrap();
        assert_eq!((now(&d.id).inf, now(&d.id).version), (d.inf, d.version));
    }
}
