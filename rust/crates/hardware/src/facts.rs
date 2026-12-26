//! What this PC is made of. The firmware table (SMBIOS) and the registry answer in milliseconds, without administrator
//! and without PowerShell. A field the maker left blank or filled with a placeholder is dropped, never shown.
use windows::Win32::Devices::Display::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::SystemInformation::{GetSystemFirmwareTable, RSMB};
use windows::core::PCWSTR;
use winreg::enums::HKEY_LOCAL_MACHINE;

#[derive(Default, Debug, Clone, PartialEq)]
pub struct Module {
    pub slot: String,
    /// Bytes; 0 = empty slot.
    pub size: u64,
    pub kind: String,
    pub form: String,
    pub rated: Option<u32>,
    pub running: Option<u32>,
    pub maker: String,
    pub part: String,
    pub volts: Option<f32>,
}
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Firmware {
    pub bios_maker: String,
    pub bios_version: String,
    pub bios_date: String,
    pub board_maker: String,
    pub board: String,
    pub board_version: String,
    pub board_serial: String,
    pub system: String,
    pub socket: String,
    pub cpu_max: Option<u32>,
    /// L1, L2, L3 in KB, summed over the processor.
    pub cache: [u64; 3],
    pub modules: Vec<Module>,
}
#[derive(Default, Debug, Clone)]
pub struct Card {
    pub name: String,
    pub driver: String,
    pub date: String,
    pub provider: String,
}
#[derive(Default, Debug, Clone)]
pub struct Screen {
    pub name: String,
    pub primary: bool,
    pub width: u32,
    pub height: u32,
    pub hz: f64,
    pub best: Option<(u32, u32, u32)>,
    pub link: &'static str,
}
#[derive(Default, Debug, Clone)]
pub struct Adapter {
    pub name: String,
    pub device: String,
    pub up: bool,
    pub wifi: bool,
    /// A real card, and not a VPN or the network of a virtual machine.
    pub real: bool,
    pub bits: u64,
    pub mac: String,
    pub ips: Vec<String>,
}
/// A driver running inside the Windows kernel.
#[derive(Default, Debug, Clone, PartialEq)]
pub struct Driver {
    pub name: String,
    pub display: String,
    pub path: String,
}
#[derive(Default, Debug, Clone)]
pub struct Facts {
    pub drivers: Vec<Driver>,
    pub adapters: Vec<Adapter>,
    pub firmware: Firmware,
    pub cpu_id: String,
    pub cpu_base: Option<u32>,
    pub cards: Vec<Card>,
    pub screens: Vec<Screen>,
    pub os_version: String,
    pub os_build: String,
    pub os_edition: String,
}

/// What changes while the app is open: a cable, a display, a new graphics driver.
pub fn live() -> (Vec<Card>, Vec<Screen>, Vec<Adapter>) {
    (cards(), screens(), adapters())
}

/// Never call it from the screen.
pub fn read() -> Facts {
    let reg = |p: &str, k: &str| winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(p).ok().and_then(|r| r.get_value::<String, _>(k).ok()).map(|s| s.trim().to_string()).unwrap_or_default();
    let num = |p: &str, k: &str| winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(p).ok().and_then(|r| r.get_value::<u32, _>(k).ok());
    const CPU: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
    const NT: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build = reg(NT, "CurrentBuildNumber");
    Facts {
        drivers: drivers().unwrap_or_default(),
        firmware: smbios().map(|b| parse(&b)).unwrap_or_default(),
        cpu_id: reg(CPU, "Identifier"),
        cpu_base: num(CPU, "~MHz"),
        cards: cards(),
        screens: screens(),
        adapters: adapters(),
        os_version: reg(NT, "DisplayVersion"),
        os_build: num(NT, "UBR").filter(|_| !build.is_empty()).map_or(build.clone(), |u| format!("{build}.{u}")),
        os_edition: reg(NT, "EditionID"),
    }
}

/// The running kernel and file system drivers, the same list as `Win32_SystemDriver`, without PowerShell.
fn drivers() -> windows::core::Result<Vec<Driver>> {
    use windows::Win32::System::Services::*;
    let mut out = vec![];
    unsafe {
        let m = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ENUMERATE_SERVICE)?;
        let (mut size, mut n) = (0, 0);
        let mut buf: Vec<u64> = vec![]; // u64 because the list holds pointers
        // `size` is what is still missing, and it comes short now and then: ask until everything fits
        let r = (0..6).map(|_| {
            buf.resize(buf.len() + (size as usize + 32768) / 8, 0);
            let bytes = std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), buf.len() * 8);
            EnumServicesStatusExW(m, SC_ENUM_PROCESS_INFO, SERVICE_DRIVER, SERVICE_ACTIVE, Some(bytes), &mut size, &mut n, None, PCWSTR::null())
        }).find(|r| r.is_ok()).unwrap_or(Err(windows::core::Error::from_thread()));
        let _ = CloseServiceHandle(m);
        r?;
        let services = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SYSTEM\CurrentControlSet\Services");
        for s in std::slice::from_raw_parts(buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), n as usize) {
            let name = s.lpServiceName.to_string().unwrap_or_default();
            let image = services.as_ref().ok().and_then(|k| k.open_subkey(&name).ok()?.get_value::<String, _>("ImagePath").ok()).unwrap_or_default();
            out.push(Driver { path: driver_path(&name, &image, &std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into())), display: s.lpDisplayName.to_string().unwrap_or_default(), name });
        }
    }
    out.sort_by_key(|d| d.name.to_lowercase());
    Ok(out)
}

/// The registry writes the file in several ways, and leaves it out when it is the usual place.
fn driver_path(name: &str, image: &str, windows: &str) -> String {
    let p = image.trim().trim_matches('"');
    let p = p.strip_prefix(r"\??\").unwrap_or(p);
    let after = |start: &str| p.get(..start.len()).filter(|h| h.eq_ignore_ascii_case(start)).map(|_| &p[start.len()..]);
    if p.is_empty() {
        format!(r"{windows}\System32\drivers\{name}.sys")
    } else if let Some(r) = after(r"\SystemRoot\").or(after(r"%SystemRoot%\")) {
        format!(r"{windows}\{r}")
    } else if after(r"System32\").is_some() {
        format!(r"{windows}\{p}")
    } else {
        p.into()
    }
}

fn smbios() -> Option<Vec<u8>> {
    unsafe {
        let n = GetSystemFirmwareTable(RSMB, 0, None);
        let mut b = vec![0u8; n as usize];
        let got = GetSystemFirmwareTable(RSMB, 0, Some(&mut b));
        // 8-byte header, then the table itself
        (got > 8 && got as usize <= b.len()).then(|| b[8..got as usize].to_vec())
    }
}

fn clean(s: &str) -> String {
    let s = s.trim();
    let l = s.to_lowercase();
    let blank = ["to be filled", "default string", "not specified", "unknown", "system manufacturer", "system product", "system version", "o.e.m", "none", "n/a", "undefined"].iter().any(|x| l.starts_with(x));
    if blank || s.chars().all(|c| matches!(c, '0' | ' ' | '.' | '-' | 'x' | 'X' | 'F')) { String::new() } else { s.into() }
}

/// SMBIOS structures: header (type, length, handle), fields, then strings ending in a double zero.
pub fn parse(mut b: &[u8]) -> Firmware {
    let mut f = Firmware::default();
    while b.len() >= 4 {
        let (kind, len) = (b[0], b[1] as usize);
        if len < 4 || len > b.len() {
            break;
        }
        let (s, rest) = b.split_at(len);
        let end = rest.windows(2).position(|w| w == [0, 0]).unwrap_or(rest.len());
        let strings: Vec<String> = rest[..end].split(|c| *c == 0).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
        let text = |o: usize| s.get(o).filter(|i| **i > 0).and_then(|i| strings.get(usize::from(*i) - 1)).map(|s| clean(s)).unwrap_or_default();
        let w = |o: usize| s.get(o..o + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]));
        let d = |o: usize| s.get(o..o + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        match kind {
            0 => (f.bios_maker, f.bios_version, f.bios_date) = (text(4), text(5), text(8)),
            1 => f.system = format!("{} {}", text(4), text(5)).trim().into(),
            2 if f.board.is_empty() => (f.board_maker, f.board, f.board_version, f.board_serial) = (text(4), text(5), text(6), text(7)),
            4 if f.socket.is_empty() => {
                f.socket = text(4);
                f.cpu_max = Some(u32::from(w(0x14))).filter(|v| *v > 0);
            }
            7 => {
                // bits 0-2 = level - 1, bit 7 = enabled; bit 15 of the size = 64 KB units; 0xFFFF = see the 32-bit field
                let (cfg, size) = (w(5), w(9));
                let level = usize::from(cfg & 7);
                let kb = match size {
                    0xffff => u64::from(d(0x17) & 0x7fff_ffff) * if d(0x17) >> 31 == 1 { 64 } else { 1 },
                    v => u64::from(v & 0x7fff) * if v >> 15 == 1 { 64 } else { 1 },
                };
                if level < 3 && cfg & 0x80 != 0 {
                    f.cache[level] += kb;
                }
            }
            17 => {
                let size = match w(0x0c) {
                    0 | 0xffff => 0,
                    0x7fff => u64::from(d(0x1c) & 0x7fff_ffff) << 20,
                    v if v & 0x8000 != 0 => u64::from(v & 0x7fff) << 10,
                    v => u64::from(v) << 20,
                };
                let mts = |o: usize| Some(u32::from(w(o))).filter(|v| *v > 0 && *v < 0xffff);
                f.modules.push(Module {
                    slot: match (text(0x10), text(0x11)) {
                        (a, b) if b.is_empty() || a == b => a,
                        (a, b) => format!("{a} · {b}"),
                    },
                    size,
                    kind: match s.get(0x12) { Some(0x18) => "DDR3", Some(0x1a) => "DDR4", Some(0x1b) => "LPDDR", Some(0x1c) => "LPDDR2", Some(0x1d) => "LPDDR3", Some(0x1e) => "LPDDR4", Some(0x22) => "DDR5", Some(0x23) => "LPDDR5", _ => "" }.into(),
                    form: match s.get(0x0e) { Some(9) => "DIMM", Some(0x0d) => "SODIMM", Some(0x0b) => "Row of chips", _ => "" }.into(),
                    rated: mts(0x15),
                    running: mts(0x20),
                    maker: text(0x17),
                    part: text(0x1a),
                    volts: Some(f32::from(w(0x26)) / 1000.0).filter(|v| *v > 0.0),
                });
            }
            127 => break,
            _ => {}
        }
        b = rest.get(end + 2..).unwrap_or(&[]);
    }
    f
}

fn cards() -> Vec<Card> {
    let Ok(class) = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}") else { return vec![] };
    let list = class.enum_keys().flatten().filter(|k| k.len() == 4 && k.bytes().all(|b| b.is_ascii_digit())).filter_map(|k| {
        let r = class.open_subkey(k).ok()?;
        let v = |n: &str| r.get_value::<String, _>(n).unwrap_or_default();
        let c = Card { name: v("DriverDesc"), driver: v("DriverVersion"), date: v("DriverDate"), provider: v("ProviderName") };
        (!c.name.is_empty()).then_some(c)
    });
    list.collect()
}

fn screens() -> Vec<Screen> {
    unsafe {
        let (mut np, mut nm) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() {
            return vec![];
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None).is_err() {
            return vec![];
        }
        let wide = |w: &[u16]| String::from_utf16_lossy(w).trim_end_matches('\0').trim().to_string();
        paths.iter().take(np as usize).map(|p| {
            let mut t = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            t.header = DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, size: size_of_val(&t) as u32, adapterId: p.targetInfo.adapterId, id: p.targetInfo.id };
            let named = DisplayConfigGetDeviceInfo(&mut t.header) == 0;
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src.header = DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, size: size_of_val(&src) as u32, adapterId: p.sourceInfo.adapterId, id: p.sourceInfo.id };
            let found = DisplayConfigGetDeviceInfo(&mut src.header) == 0;
            let gdi = PCWSTR(src.viewGdiDeviceName.as_ptr());
            let mode = |n| {
                let mut m = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
                (found && EnumDisplaySettingsW(gdi, n, &mut m).as_bool()).then_some(m)
            };
            let now = mode(ENUM_CURRENT_SETTINGS).unwrap_or_default();
            let best = (0..).map_while(|i| mode(ENUM_DISPLAY_SETTINGS_MODE(i))).map(|m| (m.dmPelsWidth, m.dmPelsHeight, m.dmDisplayFrequency)).max_by_key(|m| (u64::from(m.0) * u64::from(m.1), m.2));
            let r = p.targetInfo.refreshRate;
            Screen {
                name: if named { wide(&t.monitorFriendlyDeviceName) } else { String::new() },
                primary: found && now.Anonymous1.Anonymous2.dmPosition == Default::default(),
                width: now.dmPelsWidth,
                height: now.dmPelsHeight,
                hz: if r.Denominator > 0 { f64::from(r.Numerator) / f64::from(r.Denominator) } else { f64::from(now.dmDisplayFrequency) },
                best,
                link: match t.outputTechnology {
                    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI => "HDMI",
                    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DVI => "DVI",
                    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HD15 => "VGA",
                    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL => "DisplayPort",
                    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL => "eDP",
                    _ => "",
                },
            }
        }).collect()
    }
}

/// Network adapters that Windows lists for the user (no loopback, no tunnels).
fn adapters() -> Vec<Adapter> {
    use windows::Win32::NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp};
    use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};
    let mut buf = vec![0u64; 8192];
    let mut size = (buf.len() * 8) as u32;
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    unsafe {
        for _ in 0..3 {
            match GetAdaptersAddresses(u32::from(AF_UNSPEC.0), flags, None, Some(buf.as_mut_ptr().cast()), &mut size) {
                0 => break,
                111 => buf.resize(size as usize / 8 + 1, 0), // ERROR_BUFFER_OVERFLOW
                _ => return vec![],
            }
        }
        let mut out = vec![];
        let mut next = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while let Some(a) = next.as_ref() {
            next = a.Next;
            // 6 = Ethernet, 71 = Wi-Fi
            if a.IfType != 6 && a.IfType != 71 {
                continue;
            }
            let mut ips = vec![];
            let mut u = a.FirstUnicastAddress;
            while let Some(x) = u.as_ref() {
                u = x.Next;
                let sa = x.Address.lpSockaddr;
                match (*sa).sa_family {
                    AF_INET => ips.push(std::net::Ipv4Addr::from((*sa.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr.to_ne_bytes()).to_string()),
                    AF_INET6 => ips.push(std::net::Ipv6Addr::from((*sa.cast::<SOCKADDR_IN6>()).sin6_addr.u.Byte).to_string()),
                    _ => {}
                }
            }
            let up = a.OperStatus == IfOperStatusUp;
            let mut row = MIB_IF_ROW2 { InterfaceLuid: a.Luid, ..Default::default() };
            // bit 0 = hardware interface
            let real = GetIfEntry2(&mut row).is_ok() && row.InterfaceAndOperStatusFlags._bitfield & 1 != 0;
            out.push(Adapter {
                name: a.FriendlyName.to_string().unwrap_or_default(),
                device: a.Description.to_string().unwrap_or_default(),
                up,
                real,
                wifi: a.IfType == 71,
                bits: if up && a.ReceiveLinkSpeed != u64::MAX { a.ReceiveLinkSpeed } else { 0 },
                mac: a.PhysicalAddress[..a.PhysicalAddressLength as usize].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":"),
                ips,
            });
        }
        out.sort_by_key(|a| (!a.up, !a.real));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_drivers() {
        const W: &str = r"C:\Windows";
        for (image, path) in [("", r"C:\Windows\System32\drivers\x.sys"), (r"\SystemRoot\System32\drivers\a.sys", r"C:\Windows\System32\drivers\a.sys"), (r"system32\DRIVERS\b.sys", r"C:\Windows\system32\DRIVERS\b.sys"), (r"\??\D:\c.sys", r"D:\c.sys"), ("é", "é")] {
            assert_eq!(driver_path("x", image, W), path);
        }
        // the same as WMI says, except for what starts or stops in between
        let mine = drivers().unwrap();
        let wmi = dh_core::proc::ps("Get-CimInstance Win32_SystemDriver | ? State -eq Running | % { $_.Name + '|' + $_.PathName }", std::time::Duration::from_secs(60)).unwrap();
        let same = wmi.lines().filter(|l| mine.iter().any(|d| l.eq_ignore_ascii_case(&format!("{}|{}", d.name, d.path)))).count();
        println!("{} drivers, {same} of {} equal", mine.len(), wmi.lines().count());
        assert!(mine.len() > 50 && mine.len().abs_diff(wmi.lines().count()) <= 3 && same + 5 >= wmi.lines().count());
    }

    fn structure(kind: u8, len: usize, set: &[(usize, &[u8])], strings: &[&str]) -> Vec<u8> {
        let mut b = vec![0u8; len];
        (b[0], b[1]) = (kind, len as u8);
        for (o, v) in set {
            b[*o..*o + v.len()].copy_from_slice(v);
        }
        for s in strings {
            b.extend(s.bytes());
            b.push(0);
        }
        b.extend(if strings.is_empty() { &[0u8, 0][..] } else { &[0] });
        b
    }

    #[test]
    fn firmware_table() {
        let b = [
            structure(2, 8, &[(4, &[1, 2, 3])], &["BIOSTAR", "B550MXC PRO", "Default string"]),
            structure(7, 0x1b, &[(5, &[0x82, 0]), (9, &[0x00, 0x81])], &[]), // L3, 256 x 64 KB
            structure(17, 0x28, &[(0x0c, &[0, 0x20]), (0x0e, &[9]), (0x10, &[1]), (0x12, &[0x1a]), (0x15, &3200u16.to_le_bytes()), (0x17, &[2]), (0x20, &2667u16.to_le_bytes()), (0x26, &1200u16.to_le_bytes())], &["DIMM 0", "Kingston"]),
            structure(17, 0x28, &[(0x10, &[1])], &["DIMM 1"]),
            structure(127, 4, &[], &[]),
        ].concat();
        let f = parse(&b);
        assert_eq!((f.board_maker.as_str(), f.board.as_str(), f.board_version.as_str()), ("BIOSTAR", "B550MXC PRO", ""));
        assert_eq!(f.cache, [0, 0, 16384]);
        assert_eq!(f.modules[0], Module { slot: "DIMM 0".into(), size: 8 << 30, kind: "DDR4".into(), form: "DIMM".into(), rated: Some(3200), running: Some(2667), maker: "Kingston".into(), part: String::new(), volts: Some(1.2) });
        assert_eq!((f.modules.len(), f.modules[1].size), (2, 0));
        // cut anywhere, it must not panic
        for i in 0..b.len() {
            parse(&b[..i]);
        }
    }

    #[test]
    fn this_pc() {
        let mut f = read();
        f.firmware.board_serial.clear();
        for a in &f.adapters {
            println!("{} | {} | real {} | up {} | {} bit/s | {} addresses", a.name, a.device, a.real, a.up, a.bits, a.ips.len());
        }
        f.adapters.clear();
        println!("{f:#?}");
        assert!(!f.firmware.board.is_empty() && f.firmware.modules.iter().any(|m| m.size > 0));
        assert!(!f.os_build.is_empty() && !f.cards.is_empty());
    }
}
