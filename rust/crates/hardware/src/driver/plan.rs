//! Which devices need a driver, which drivers were found, and which of those to install. No network, no changes.
use regex::Regex;
use serde_json::Value;

/// `static RE = Regex`: compiled once.
#[macro_export]
macro_rules! re {
    ($s:expr) => {{
        static R: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new($s).unwrap());
        &*R
    }};
}
pub fn cap<'a>(r: &Regex, s: &'a str) -> &'a str {
    r.captures(s).and_then(|c| c.get(1)).map_or("", |m| m.as_str())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vendor { Nvidia, Amd, Intel }
impl Vendor {
    pub fn name(self) -> &'static str {
        match self {
            Vendor::Nvidia => "NVIDIA",
            Vendor::Amd => "AMD",
            Vendor::Intel => "Intel",
        }
    }
    fn from_pci(id: &str) -> Option<Self> {
        match cap(re!(r"(?i)^PCI\\VEN_([0-9A-F]{4})"), id).to_uppercase().as_str() {
            "10DE" => Some(Vendor::Nvidia),
            "1002" | "1022" => Some(Vendor::Amd),
            "8086" => Some(Vendor::Intel),
            _ => None,
        }
    }
    /// Official pages: detection tool, app, manual download.
    pub fn pages(self) -> [&'static str; 3] {
        match self {
            Vendor::Nvidia => ["https://www.nvidia.com/en-us/geforce/drivers/", "https://www.nvidia.com/en-us/software/nvidia-app/", "https://www.nvidia.com/Download/index.aspx"],
            Vendor::Amd => ["https://www.amd.com/en/support/download/drivers.html", "https://www.amd.com/en/products/software/adrenalin.html", "https://www.amd.com/en/support"],
            Vendor::Intel => ["https://www.intel.com/content/www/us/en/support/detect.html", "https://www.intel.com/content/www/us/en/support/products/80939/graphics.html", "https://www.intel.com/content/www/us/en/download-center/home.html"],
        }
    }
    /// The publisher the signature must name (whole O= field).
    pub fn signed_by(self, subject: &str) -> bool {
        match self {
            Vendor::Nvidia => re!(r"(?i)(^|, )O=NVIDIA Corporation(,|$)"),
            Vendor::Amd => re!(r#"(?i)(^|, )O="?Advanced Micro Devices(,? Inc\.?)?"?(,|$)"#),
            Vendor::Intel => re!(r"(?i)(^|, )O=Intel Corporation(,|$)"),
        }
        .is_match(subject)
    }
}
pub fn signed_by_microsoft(subject: &str) -> bool {
    re!(r"(?i)(^|, )O=Microsoft Corporation(,|$)").is_match(subject)
}

/// Who made the card, from the PCI subsystem (pci.ids).
pub fn board_partner(id: &str) -> Option<&'static str> {
    Some(match cap(re!(r"(?i)SUBSYS_[0-9A-F]{4}([0-9A-F]{4})"), id).to_uppercase().as_str() {
        "1043" => "ASUS", "1462" => "MSI", "1458" => "Gigabyte", "1849" => "ASRock", "19DA" => "Zotac", "1569" => "Palit",
        "10B0" => "Gainward", "196E" => "PNY", "3842" => "EVGA", "1682" => "XFX", "148C" => "PowerColor", "174B" | "1DA2" => "Sapphire",
        "7377" => "Colorful", "1B4C" => "Galax / KFA2", "10DE" => "NVIDIA", "1002" => "AMD", "8086" => "Intel",
        "1028" => "Dell", "103C" => "HP", "17AA" => "Lenovo", "1025" => "Acer", "144D" => "Samsung", "1558" => "Clevo", "106B" => "Apple",
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reason {
    NoDriver,
    Error,
    Restart,
    /// Graphics card on Microsoft's basic driver.
    Generic,
}

/// Only the codes a driver fixes. 22 (turned off by the user), 24, 45 and 47 (not there) are not in it.
fn reason(code: u32) -> Option<Reason> {
    match code {
        1 | 28 => Some(Reason::NoDriver),
        3 | 10 | 18 | 31 | 37 | 39 | 40 | 41 | 43 | 48 | 52 => Some(Reason::Error),
        14 | 21 => Some(Reason::Restart),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub code: u32,
    pub reason: Option<Reason>,
    pub display: bool,
    /// Set for a graphics card of a maker we know.
    pub gpu: Option<Vendor>,
    /// Hardware ids and then compatible ids, the most specific first.
    pub ids: Vec<String>,
    pub version: String,
    pub date: String,
    pub provider: String,
    pub vram: u64,
}

/// What the device manager says about one device.
#[derive(Clone, Default)]
pub struct Raw {
    pub id: String,
    pub name: String,
    pub class: String,
    pub service: String,
    pub provider: String,
    pub code: u32,
    pub ids: Vec<String>,
}

impl Device {
    pub fn new(r: Raw) -> Self {
        // without any driver a card has no class yet, but its PCI class code already says display (03)
        let display = r.class.eq_ignore_ascii_case("Display") || (r.class.is_empty() && r.ids.iter().any(|i| re!(r"(?i)^PCI\\(VEN_[0-9A-F]{4}&(DEV_[0-9A-F]{4}&)?)?CC_03").is_match(i)));
        let gpu = Vendor::from_pci(r.ids.first().unwrap_or(&r.id)).filter(|_| display);
        let n = r.name.to_lowercase();
        let basic = r.service.eq_ignore_ascii_case("BasicDisplay") || ["microsoft basic", "basic display adapter", "vídeo básico", "video basico", "standard vga"].iter().any(|b| n.contains(b));
        let reason = reason(r.code).or((gpu.is_some() && basic).then_some(Reason::Generic));
        Device { name: if r.name.is_empty() { r.id.clone() } else { r.name }, id: r.id, code: r.code, reason, display, gpu, ids: r.ids, provider: r.provider, ..Default::default() }
    }
    pub fn needs(&self) -> bool {
        self.reason.is_some_and(|r| r != Reason::Restart)
    }
    /// PCI device number, for the maker's search.
    pub fn number(&self) -> String {
        cap(re!(r"(?i)^PCI\\VEN_[0-9A-F]{4}&DEV_([0-9A-F]{4})"), self.ids.first().unwrap_or(&self.id)).to_uppercase()
    }
    fn has(&self, id: &str) -> bool {
        self.ids.iter().any(|i| i.eq_ignore_ascii_case(id))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Blocker { Service, Drivers, Internet }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Update {
    pub id: String,
    pub title: String,
    pub hardware: String,
    pub date: String,
    pub size: u64,
}
pub fn is_guid(s: &str) -> bool {
    re!(r"(?i)^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$").is_match(s)
}
pub fn updates(v: &Value) -> Vec<Update> {
    let mut out: Vec<Update> = vec![];
    for u in v.as_array().into_iter().flatten() {
        let s = |k: &str| u[k].as_str().unwrap_or("").trim().to_string();
        let id = s("id").to_lowercase();
        if is_guid(&id) && !out.iter().any(|o| o.id == id) {
            out.push(Update { id, title: s("title"), hardware: s("hardwareId").to_lowercase(), date: s("date"), size: u["size"].as_u64().unwrap_or(0) });
        }
    }
    out
}

/// Driver from the card's maker.
#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub vendor: Vendor,
    /// The cards it is for.
    pub cards: Vec<String>,
    pub title: String,
    pub version: String,
    pub installed: String,
    pub date: String,
    pub url: String,
}

/// Programs run only from the makers' own download servers.
pub fn trusted(url: &str, v: Vendor) -> bool {
    let Some(host) = https_host(url) else { return false };
    let ours = match v {
        Vendor::Nvidia => host == "download.nvidia.com" || host.ends_with(".download.nvidia.com"),
        Vendor::Amd => host == "drivers.amd.com",
        Vendor::Intel => host == "downloadmirror.intel.com",
    };
    ours && path_ends(url, ".exe")
}
/// Host of a plain https address. An address with a user, a password or a port gives `None`.
pub fn https_host(url: &str) -> Option<String> {
    let h = url.strip_prefix("https://")?.split(['/', '?', '#', '\\']).next()?.to_lowercase();
    (!h.is_empty() && h.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')).then_some(h)
}
pub fn path_ends(url: &str, ext: &str) -> bool {
    url.split(['?', '#']).next().unwrap_or("").to_lowercase().ends_with(ext)
}

/// The same question NVIDIA's own app asks.
pub fn nvidia_url(number: &str, build: u32, laptop: bool) -> Option<String> {
    if !re!("^[0-9A-F]{4}$").is_match(number) {
        return None;
    }
    let q = format!(r#"{{"dIDa":["{number}_10DE"],"osC":"10.0","osB":"{build}","is6":"1","lg":"1033","iLp":"{}","prvMd":"0","gcV":"3.28.0.417","gIsB":"0","dch":"1","upCRD":"0","isCRD":"0"}}"#, laptop as u8);
    Some(format!("https://gfwsl.geforce.com/nvidia_web_services/controller.gfeclientcontent.NG.php/com.nvidia.services.GFEClientContent_NG.getDispDrvrByDevid/{}", encode(&q)))
}
pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}
/// (version, date, name, address)
pub fn nvidia_answer(v: &Value) -> Option<(String, String, String, String)> {
    let a = &v["DriverAttributes"];
    let s = |k: &str| a[k].as_str().unwrap_or("").trim().to_string();
    let url = [s("DownloadURLAdmin"), s("DownloadURL")].into_iter().find(|u| !u.is_empty())?;
    let name = [s("NameLocalized"), s("Name")].into_iter().find(|u| !u.is_empty()).unwrap_or("NVIDIA".into());
    // names come percent-encoded
    let name = re!("%([0-9A-Fa-f]{2})").replace_all(&name, |c: &regex::Captures| u8::from_str_radix(&c[1], 16).ok().filter(u8::is_ascii).map_or(String::new(), |b| (b as char).to_string())).into_owned();
    (v["criteria"]["IsSupported"]["state"] == "true" && !s("Version").is_empty() && trusted(&url, Vendor::Nvidia)).then(|| (s("Version"), s("ReleaseDateTime").chars().take(10).collect(), name, url))
}
/// "32.0.16.2101" is NVIDIA's 621.01.
pub fn nvidia_version(windows: &str) -> String {
    let p: Vec<&str> = windows.trim().split('.').collect();
    if p.len() != 4 {
        return String::new();
    }
    let d = format!("{}{:0>4}", p[2], p[3]);
    match d.len().checked_sub(5).map(|i| &d[i..]) {
        Some(d) if d.bytes().all(|b| b.is_ascii_digit()) => format!("{}.{}", d[..3].trim_start_matches('0'), &d[3..]),
        _ => String::new(),
    }
}
pub fn newer(a: &str, b: &str) -> bool {
    let n = |s: &str| {
        let mut v: Vec<u64> = s.split('.').map(|x| x.parse().unwrap_or(0)).collect();
        v.resize(8, 0);
        v
    };
    n(a) > n(b)
}
/// (version, address) of AMD's detection tool on its drivers page.
pub fn amd_page(html: &str) -> Option<(String, String)> {
    let url = re!(r#"(?i)https://drivers\.amd\.com/drivers/installer/[^"'\s<>]+?minimalsetup[^"'\s<>]*?\.exe"#).find_iter(html).map(|m| m.as_str()).find(|u| trusted(u, Vendor::Amd))?;
    Some((cap(re!(r"(?i)adrenalin-edition-([\d.]+)-minimalsetup"), url).into(), url.into()))
}
/// Intel's download page for this chip. `None`: old chip, only Windows Update has it.
pub fn intel_page(number: &str, cpu: &str) -> Option<&'static str> {
    const ARC: &str = "https://www.intel.com/content/www/us/en/download/785597/intel-arc-iris-xe-graphics-windows.html";
    const GEN11: &str = "https://www.intel.com/content/www/us/en/download/864990/intel-arc-graphics-windows.html";
    const GEN7: &str = "https://www.intel.com/content/www/us/en/download/776137/intel-7th-10th-gen-processor-graphics-windows.html";
    if re!("^(56[9AB]|E2[01]|7D[4-6D]|64[2AB]0|B0[89AB]|FD8)").is_match(number) || re!(r"(?i)core\(?t?m?\)? ultra").is_match(cpu) {
        Some(ARC)
    } else if re!("^(9A|4C[89]|46|A7|490)").is_match(number) {
        Some(GEN11)
    } else if re!("^(59|87C0|3E|9B|8A|318[45]|5A8|4E|45[57])").is_match(number) {
        Some(GEN7)
    } else if re!(r"(?i)\bi[3579]-1[1-4]\d{3}").is_match(cpu) {
        Some(GEN11)
    } else if re!(r"(?i)\bi[3579]-([7-9]\d{3}|10\d{3})").is_match(cpu) {
        Some(GEN7)
    } else {
        None
    }
}

/// The graphics package Intel's page gives, by its file name. Other programs of Intel do not take the same switches.
pub fn intel_package(file: &std::path::Path) -> bool {
    file.file_name().is_some_and(|n| re!(r"(?i)^i?gfx_win_[0-9][^\\/]*\.exe$").is_match(&n.to_string_lossy()))
}
/// Switches for an installation without questions. `None`: AMD's detection tool has none and opens its own window.
pub fn silent(v: Vendor, clean: bool) -> Option<Vec<&'static str>> {
    let (mut a, c) = match v {
        Vendor::Nvidia => (vec!["-s", "-noreboot", "-noeula"], "-clean"),
        Vendor::Intel => (vec!["-s"], "--overwrite"),
        Vendor::Amd => return None,
    };
    a.extend(clean.then_some(c));
    Some(a)
}

/// Package of the Microsoft Update Catalog.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub id: String,
    pub title: String,
    pub version: String,
    pub date: String,
    pub size: u64,
    /// Ids of ours it lists.
    pub hardware: Vec<String>,
    /// Devices it is for.
    pub fixes: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source { Update, Maker(Vendor), Catalog }

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub source: Source,
    pub title: String,
    pub device: String,
    pub version: String,
    pub installed: String,
    pub date: String,
    pub size: u64,
    pub fixes: Vec<String>,
    pub recommended: bool,
    /// Another source was preferred for the same device.
    pub alternative: bool,
}

/// Windows Update for what needs a driver; NVIDIA's or Intel's own package instead for their cards. AMD's tool asks questions, so
/// it only comes first when Windows Update has nothing. The catalogue is for what is left.
pub fn plan(devices: &[Device], updates: &[Update], packages: &[Package], catalog: &[Found]) -> Vec<Item> {
    let mut out: Vec<Item> = vec![];
    for u in updates {
        let on: Vec<&Device> = devices.iter().filter(|d| !u.hardware.is_empty() && d.has(&u.hardware)).collect();
        let fixes: Vec<String> = on.iter().filter(|d| d.needs()).map(|d| d.id.clone()).collect();
        let alternative = on.iter().any(|d| d.needs() && packages.iter().any(|p| p.vendor != Vendor::Amd && p.cards.contains(&d.id)));
        out.push(Item {
            id: format!("wu:{}", u.id), source: Source::Update, title: u.title.clone(), device: on.first().map_or(String::new(), |d| d.name.clone()), version: String::new(), installed: String::new(),
            date: u.date.clone(), size: u.size, recommended: !fixes.is_empty() && !alternative, alternative, fixes,
        });
    }
    for p in packages {
        let cards: Vec<&Device> = devices.iter().filter(|d| p.cards.contains(&d.id)).collect();
        let fixes: Vec<String> = cards.iter().filter(|d| d.needs()).map(|d| d.id.clone()).collect();
        if fixes.is_empty() && !p.installed.is_empty() && !newer(&p.version, &p.installed) {
            continue; // up to date
        }
        let covered = p.vendor == Vendor::Amd && fixes.iter().all(|f| out.iter().any(|i| i.recommended && i.fixes.contains(f)));
        let recommended = !fixes.is_empty() && !covered;
        out.push(Item {
            id: format!("maker:{}", p.url), source: Source::Maker(p.vendor), title: p.title.clone(), device: cards.first().map_or(String::new(), |d| d.name.clone()), version: p.version.clone(), installed: p.installed.clone(),
            date: p.date.clone(), size: 0, alternative: !fixes.is_empty() && covered, fixes, recommended,
        });
    }
    for c in catalog {
        let fixes: Vec<String> = c.fixes.iter().filter(|f| devices.iter().any(|d| d.id == **f && d.needs()) && !out.iter().any(|i| i.recommended && i.fixes.contains(f))).cloned().collect();
        let Some(first) = devices.iter().find(|d| fixes.first() == Some(&d.id)) else { continue };
        out.push(Item {
            id: format!("cat:{}", c.id), source: Source::Catalog, title: c.title.clone(), device: if fixes.len() > 1 { format!("{} (+{})", first.name, fixes.len() - 1) } else { first.name.clone() }, version: c.version.clone(), installed: String::new(),
            date: c.date.clone(), size: c.size, fixes, recommended: true, alternative: false,
        });
    }
    out
}

pub fn uncovered(devices: &[Device], items: &[Item]) -> Vec<Device> {
    devices.iter().filter(|d| d.needs() && !items.iter().any(|i| i.fixes.contains(&d.id))).cloned().collect()
}

/// Kind of problem behind an error of the update service: the end of a `drvx.wuHint.` text.
pub fn hint(detail: &str) -> Option<&'static str> {
    let h = cap(re!(r"(?i)\b(8[0-9A-F]{7})\b"), detail).to_uppercase();
    if h.is_empty() {
        return None;
    }
    Some(match h.as_str() {
        _ if detail.contains(NOT_IN_CATALOG) => "nocatalog",
        "80072EE7" | "80072EFD" | "80072EE2" | "8024401C" | "80244022" | "8024402C" | "8024402F" | "80244017" => "network",
        "80072F8F" | "800B0101" | "800B0109" | "800B010A" | "80096004" => "clock",
        "80070422" | "8024A000" | "80070426" => "service",
        "80246007" | "80246008" => "bits",
        "8024002E" | "80240438" | "80240025" => "policy",
        "80073712" | "800F081F" | "800F0922" | "8007000D" => "store",
        "80070005" => "denied",
        "80070070" | "80070008" => "space",
        "80004002" | "80040154" | "80070424" | "8007007E" | "80080005" | "800706BA" | "800706BE" | "80010108" => "component",
        h if h.starts_with("80D0") => "delivery",
        h if h.starts_with("80200") => "bits",
        _ => "other",
    })
}
pub const NOT_IN_CATALOG: &str = "Microsoft Update Catalog: --";

#[cfg(test)]
pub mod tests {
    use super::*;
    pub fn card(ven: &str, dev: &str, service: &str, name: &str) -> Raw {
        Raw { id: format!(r"PCI\VEN_{ven}&DEV_{dev}&SUBSYS_53711462&REV_A1\4&1"), name: name.into(), class: "Display".into(), service: service.into(), ids: vec![format!(r"PCI\VEN_{ven}&DEV_{dev}&SUBSYS_53711462&REV_A1"), format!(r"PCI\VEN_{ven}&DEV_{dev}"), format!(r"PCI\VEN_{ven}&CC_030000")], ..Default::default() }
    }
    fn basic() -> Raw {
        card("10DE", "2D05", "BasicDisplay", "Microsoft Basic Display Adapter")
    }
    fn nic() -> Raw {
        Raw { id: r"PCI\VEN_10EC&DEV_8125\01".into(), name: "Ethernet Controller".into(), code: 28, ids: vec![r"PCI\VEN_10EC&DEV_8125&REV_05".into(), r"PCI\VEN_10EC&DEV_8125".into(), r"PCI\CC_020000".into()], ..Default::default() }
    }
    #[test]
    fn codes() {
        assert_eq!([28, 1, 43, 52, 14].map(reason), [Some(Reason::NoDriver), Some(Reason::NoDriver), Some(Reason::Error), Some(Reason::Error), Some(Reason::Restart)]);
        assert_eq!([0, 22, 24, 45, 47].map(reason), [None; 5]);
    }
    #[test]
    fn devices() {
        let d = Device::new(basic());
        assert_eq!((d.gpu, d.reason, d.number().as_str(), board_partner(&d.id)), (Some(Vendor::Nvidia), Some(Reason::Generic), "2D05", Some("MSI")));
        assert_eq!(Device::new(card("1002", "73BF", "amdkmdag", "Radeon")).gpu, Some(Vendor::Amd));
        // not identified yet: no class
        let d = Device::new(Raw { class: String::new(), service: String::new(), name: "Video Controller".into(), code: 28, ..basic() });
        assert_eq!((d.display, d.gpu, d.reason), (true, Some(Vendor::Nvidia), Some(Reason::NoDriver)));
        assert!(!Device::new(nic()).display);
        assert_eq!(Device::new(card("10DE", "2D05", "nvlddmkm", "NVIDIA GeForce RTX 5060")).reason, None);
        assert_eq!(Device::new(card("1414", "0001", "x", "Virtual")).gpu, None);
    }
    fn wu(id: char, title: &str, hw: &str) -> Update {
        updates(&serde_json::json!([{ "id": format!("{0}{0}{0}{0}{0}{0}{0}{0}-1111-1111-1111-111111111111", id), "title": title, "hardwareId": hw }])).remove(0)
    }
    #[test]
    fn update_list() {
        let u = updates(&serde_json::json!([{ "id": "641A436B-22F6-4931-95EE-026F80BE157F", "title": "Realtek", "hardwareId": "PCI\\VEN_10EC&DEV_8125", "size": 12 }, { "id": "641a436b-22f6-4931-95ee-026f80be157f" }, { "id": "not-a-guid" }]));
        assert_eq!(u.len(), 1);
        assert_eq!((u[0].id.as_str(), u[0].hardware.as_str(), u[0].size), ("641a436b-22f6-4931-95ee-026f80be157f", r"pci\ven_10ec&dev_8125", 12));
        assert!(updates(&Value::Null).is_empty());
    }
    fn package(v: Vendor, d: &[&Device], installed: &str) -> Package {
        Package { vendor: v, cards: d.iter().map(|d| d.id.clone()).collect(), title: "Driver".into(), version: "621.01".into(), installed: installed.into(), date: String::new(), url: "https://x".into() }
    }
    #[test]
    fn choices() {
        let (gpu, net) = (Device::new(basic()), Device::new(nic()));
        let devs = [gpu.clone(), net.clone()];
        let ups = [wu('1', "Realtek", r"PCI\VEN_10EC&DEV_8125"), wu('2', "NVIDIA", r"PCI\VEN_10DE&DEV_2D05"), wu('3', "Audio", r"HDAUDIO\X")];
        let p = plan(&devs, &ups, &[package(Vendor::Nvidia, &[&gpu], "")], &[]);
        assert_eq!(p.iter().map(|i| (i.recommended, i.alternative)).collect::<Vec<_>>(), [(true, false), (false, true), (false, false), (true, false)]);
        assert_eq!((p[0].fixes[0].as_str(), p[3].fixes[0].as_str()), (net.id.as_str(), gpu.id.as_str()));
        assert!(uncovered(&devs, &p).is_empty());
        assert!(plan(&devs, &ups, &[], &[])[1].recommended);
        // AMD: Windows Update first, the tool only when it has nothing
        let amd = [Device::new(card("1002", "73BF", "BasicDisplay", "x"))];
        let tool = package(Vendor::Amd, &[&amd[0]], "");
        let p = plan(&amd, &[wu('4', "AMD", r"PCI\VEN_1002&DEV_73BF")], std::slice::from_ref(&tool), &[]);
        assert!(p[0].recommended && !p[1].recommended && p[1].alternative);
        assert!(plan(&amd, &[], &[tool], &[])[0].recommended);
        // working card: newer is offered, not pushed; the same version is not shown
        let ok = [Device::new(card("10DE", "2D05", "nvlddmkm", "RTX"))];
        let p = plan(&ok, &[], &[package(Vendor::Nvidia, &[&ok[0]], "582.78")], &[]);
        assert!(!p[0].recommended && p[0].fixes.is_empty() && p[0].installed == "582.78");
        assert!(plan(&ok, &[], &[package(Vendor::Nvidia, &[&ok[0]], "621.01")], &[]).is_empty());
    }
    #[test]
    fn catalogue_only_fills_gaps() {
        let net = [Device::new(nic())];
        let f = [Found { id: "a".into(), fixes: vec![net[0].id.clone()], ..Default::default() }];
        let p = plan(&net, &[], &[], &f);
        assert!(p[0].recommended && p[0].source == Source::Catalog && uncovered(&net, &p).is_empty());
        assert_eq!(plan(&net, &[wu('1', "Realtek", r"pci\ven_10ec&dev_8125")], &[], &f).len(), 1);
        assert_eq!(uncovered(&net, &[]).len(), 1);
    }
    #[test]
    fn who_is_trusted() {
        use Vendor::*;
        assert!(trusted("https://us.download.nvidia.com/Windows/621.01/a.exe", Nvidia) && trusted("https://drivers.amd.com/drivers/a_web.exe", Amd));
        for bad in ["http://us.download.nvidia.com/x.exe", "https://download.nvidia.com.evil.tld/x.exe", "https://us.download.nvidia.com@evil.tld/x.exe", "https://us.download.nvidia.com/x.zip", "https://downloadmirror.intel.com/x.exe", "https://us.download.nvidia.com:8443/x.exe", r"https://evil.tld\.download.nvidia.com/x.exe"] {
            assert!(!trusted(bad, Nvidia), "{bad}");
        }
        let nv = "CN=NVIDIA Corporation, OU=2008B9F, O=NVIDIA Corporation, L=Santa Clara, C=US";
        assert!(Nvidia.signed_by(nv) && !Intel.signed_by(nv) && !Nvidia.signed_by("CN=x, O=NVIDIA Corporation Fake Ltd, C=US"));
        assert!(Amd.signed_by("CN=Advanced Micro Devices, O=Advanced Micro Devices, C=US") && Amd.signed_by(r#"CN="Advanced Micro Devices, Inc.", O="Advanced Micro Devices, Inc.", C=US"#));
        assert!(signed_by_microsoft("CN=Microsoft Windows Hardware Compatibility Publisher, OU=MOPR, O=Microsoft Corporation, L=Redmond") && !signed_by_microsoft("CN=x, O=Microsoft Corporation Fake Ltd, C=US"));
    }
    #[test]
    fn makers() {
        assert!(nvidia_url("2D05", 26100, true).unwrap().contains("%22iLp%22%3A%221%22") && nvidia_url("zz", 1, false).is_none());
        let a = |state: &str, url: &str| serde_json::json!({ "criteria": { "IsSupported": { "state": state } }, "DriverAttributes": { "Version": "621.01", "NameLocalized": "GeForce%20Driver", "ReleaseDateTime": "2026-10-21T00:00:00+0000", "DownloadURLAdmin": url } });
        assert_eq!(nvidia_answer(&a("true", "https://us.download.nvidia.com/a.exe")).unwrap(), ("621.01".into(), "2026-10-21".into(), "GeForce Driver".into(), "https://us.download.nvidia.com/a.exe".into()));
        assert!(nvidia_answer(&a("false", "https://us.download.nvidia.com/a.exe")).is_none() && nvidia_answer(&a("true", "https://evil.tld/x.exe")).is_none() && nvidia_answer(&Value::Null).is_none());
        assert_eq!(["32.0.16.2101", "32.0.15.6094", "31.0.15.3623", "bad"].map(nvidia_version), ["621.01", "560.94", "536.23", ""]);
        assert!(newer("621.01", "582.78") && !newer("582.78", "621.01") && !newer("1.2", "1.2.0"));
        let html = r#"<a href="https://drivers.amd.com/drivers/installer/26.20/whql/amd-software-adrenalin-edition-26.10.1-minimalsetup-261018_web.exe">"#;
        assert_eq!(amd_page(html).unwrap().0, "26.10.1");
        assert!(amd_page(r#""http://drivers.amd.com/drivers/installer/x-minimalsetup-1_web.exe""#).is_none());
        for (n, c, part) in [("56A0", "", "785597"), ("7D55", "", "785597"), ("A780", "", "864990"), ("9A49", "", "864990"), ("3E92", "", "776137"), ("FFFF", "Intel(R) Core(TM) i5-12400", "864990"), ("", "Intel(R) Core(TM) Ultra 7 155H", "785597"), ("", "Intel(R) Core(TM) i7-8700K CPU", "776137")] {
            assert!(intel_page(n, c).unwrap().contains(part), "{n} {c}");
        }
        assert!(intel_page("1912", "").is_none() && intel_page("", "Intel(R) Core(TM) i7-4790K").is_none());
    }
    #[test]
    fn intel_file() {
        use std::path::Path;
        assert!([r"C:\x\gfx_win_101.8425.exe", "igfx_win_101.2130.exe", "gfx_win_101.8132_101.6987 (1).exe"].iter().all(|f| intel_package(Path::new(f))));
        assert!(!["Intel-Driver-and-Support-Assistant-Installer.exe", "gfx_win_101.zip", "gfx_win_.exe", "x_gfx_win_1.exe"].iter().any(|f| intel_package(Path::new(f))));
        assert_eq!((silent(Vendor::Intel, false), silent(Vendor::Intel, true), silent(Vendor::Amd, true)), (Some(vec!["-s"]), Some(vec!["-s", "--overwrite"]), None));
        assert_eq!(silent(Vendor::Nvidia, true).unwrap(), ["-s", "-noreboot", "-noeula", "-clean"]);
        // like NVIDIA's, it comes before Windows Update for the same card
        let d = [Device::new(card("8086", "56A0", "BasicDisplay", "x"))];
        let p = plan(&d, &[wu('4', "Intel", r"PCI\VEN_8086&DEV_56A0")], &[package(Vendor::Intel, &[&d[0]], "")], &[]);
        assert!(p[0].alternative && !p[0].recommended && p[1].recommended);
    }
    #[test]
    fn hints() {
        for (d, k) in [("80D02002", "delivery"), ("80070422", "service"), ("800B0101", "clock"), ("install 4 80073712", "store"), ("80240022", "other"), ("80004002 (80D02002)", "component"), ("80072ee7", "network"), ("80200010", "bits")] {
            assert_eq!(hint(d), Some(k), "{d}");
        }
        assert_eq!(hint(&format!("80004002; {NOT_IN_CATALOG}")), Some("nocatalog"));
        assert_eq!(hint("not offered"), None);
    }
}
