//! Which devices need a driver, which drivers were found, and which of those to install. No network, no changes.
use regex::Regex;
use serde::{Deserialize, Serialize};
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

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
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
    /// The maker's own tool for taking a driver away completely.
    pub fn cleaner(self) -> Option<&'static str> {
        (self == Vendor::Amd).then_some("https://www.amd.com/en/resources/support-articles/faqs/GPU-601.html")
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
        "1EAE" => "XFX", "1787" => "HIS", "1414" => "Microsoft", "1854" => "LG", "104D" => "Sony", "1179" => "Toshiba", "19E5" => "Huawei", "1D72" => "Xiaomi", "10CF" | "1734" => "Fujitsu",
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
    /// "2026-12-01"; empty for the placeholder dates of Windows' own drivers.
    pub date: String,
    /// Who delivers the driver.
    pub provider: String,
    pub vram: u64,
    pub class: String,
    /// Who makes the device.
    pub maker: String,
    /// "oem10.inf"
    pub inf: String,
    /// When this driver was put on this PC, Unix ms.
    pub since: i64,
    /// The same for everything that is in one thing: a keyboard is six devices for Windows. 0: built in.
    pub unit: u128,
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
        Device { name: if r.name.is_empty() { r.id.clone() } else { r.name }, id: r.id, code: r.code, reason, display, gpu, ids: r.ids, provider: r.provider, class: r.class, ..Default::default() }
    }
    /// The driver came from the maker, not with Windows.
    pub fn own(&self) -> bool {
        re!(r"(?i)^oem\d+\.inf$").is_match(&self.inf)
    }
    /// Made by software: a virtual sound card, the print to PDF, the parts of the network of Windows.
    pub fn virtual_one(&self) -> bool {
        re!(r"(?i)^(SWD|ROOT|SW|HTREE|STORAGE|\{|BTH\\MS_)").is_match(&self.id)
    }
    /// The catalogue is asked for a newer one when Windows Update does not answer: the maker's driver of something real. A
    /// graphics card has its maker for that.
    pub fn in_catalog(&self) -> bool {
        self.own() && !self.virtual_one() && self.gpu.is_none()
    }
    /// Its own memory or NVIDIA's: the card that games use.
    pub fn dedicated(&self) -> bool {
        self.gpu == Some(Vendor::Nvidia) || self.vram >= 1 << 30
    }
    /// The version as its maker writes it.
    pub fn shown(&self) -> String {
        self.gpu.filter(|v| *v == Vendor::Nvidia && !self.needs()).map(|_| nvidia_version(&self.version)).filter(|v| !v.is_empty()).unwrap_or_else(|| self.version.clone())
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

/// Windows calls every keyboard "HID Keyboard Device". Its own name is on another device of the same thing. `said`: what
/// each one told the bus.
pub fn real_names(l: &mut [Device], said: &[String]) {
    let mut names = std::collections::HashMap::new();
    for (d, s) in l.iter().zip(said).filter(|(d, _)| d.unit != 0) {
        let name = if re!(r"(?i)^BTH(ENUM|LE)\\DEV_").is_match(&d.id) { &d.name } else if d.id.starts_with(r"USB\") { s } else { continue };
        if !name.trim().is_empty() {
            names.entry(d.unit).or_insert(name.trim().to_string());
        }
    }
    for d in l.iter_mut().filter(|d| ["hidclass", "keyboard", "mouse"].contains(&d.class.to_lowercase().as_str())) {
        if let Some(n) = names.get(&d.unit) {
            d.name = n.clone();
        }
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
    /// Out of the title; empty when it does not say.
    pub version: String,
    /// Written into the device itself: never without asking.
    pub firmware: bool,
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
            let title = s("title");
            let about = format!("{title} {}", s("class")).to_lowercase();
            // "Intel - net - 19.51.50.2", "Realtek Audio (6.0.9514.1)". An add-on of a driver counts apart: its number next
            // to the one of the driver would look like a step back
            let extra = about.contains("extension") || about.contains("softwarecomponent");
            let version = if extra { "" } else { cap(re!(r"(?:^|[\s(])v?(\d+(?:\.\d+){2,3})\)?$"), &title) }.to_string();
            out.push(Update { id, hardware: s("hardwareId").to_lowercase(), date: s("date"), size: u["size"].as_u64().unwrap_or(0), version, firmware: about.contains("firmware"), title });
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
    /// 0: the server did not say.
    pub size: u64,
    /// Where the maker says what changed.
    pub notes: String,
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
/// Without the cards it is for.
pub fn nvidia_answer(v: &Value) -> Option<Package> {
    let a = &v["DriverAttributes"];
    let s = |k: &str| a[k].as_str().unwrap_or("").trim().to_string();
    let url = [s("DownloadURLAdmin"), s("DownloadURL")].into_iter().find(|u| !u.is_empty())?;
    let name = [s("NameLocalized"), s("Name")].into_iter().find(|u| !u.is_empty()).unwrap_or("NVIDIA".into());
    // names come percent-encoded
    let name = re!("%([0-9A-Fa-f]{2})").replace_all(&name, |c: &regex::Captures| u8::from_str_radix(&c[1], 16).ok().filter(u8::is_ascii).map_or(String::new(), |b| (b as char).to_string())).into_owned();
    let notes = Some(s("DetailsURL")).filter(|u| https_host(u).is_some_and(|h| h == "nvidia.com" || h.ends_with(".nvidia.com"))).unwrap_or_default();
    (v["criteria"]["IsSupported"]["state"] == "true" && !s("Version").is_empty() && trusted(&url, Vendor::Nvidia)).then(|| Package { vendor: Vendor::Nvidia, cards: vec![], title: name, version: s("Version"), installed: String::new(), date: s("ReleaseDateTime").chars().take(10).collect(), url, size: 0, notes })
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
/// How a maker's package is installed.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum How {
    /// Everything in it, the settings stay.
    #[default]
    Express,
    /// The settings go back to those of the factory.
    Clean,
    /// Without the maker's app and what comes with it.
    DriverOnly,
    /// The maker's own window, where the person chooses.
    Window,
}
/// Switches for an installation without questions. `None`: it opens its own window, the only way AMD's detection tool has.
pub fn silent(v: Vendor, how: How) -> Option<Vec<&'static str>> {
    let mut a = match v {
        _ if how == How::Window => return None,
        Vendor::Amd => return None,
        Vendor::Nvidia => vec!["-s", "-noreboot", "-noeula"],
        Vendor::Intel => vec!["-s"],
    };
    a.extend_from_slice(match (v, how) {
        (Vendor::Nvidia, How::Clean) => &["-clean"],
        // the names of its packages, as the installer itself writes them in the registry
        (Vendor::Nvidia, How::DriverOnly) => &["Display.Driver", "HDAudio.Driver", "Display.PhysX"],
        (Vendor::Intel, How::Clean) => &["--overwrite"],
        _ => &[],
    });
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

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Source { #[default] Update, Maker(Vendor), Catalog }
impl Source {
    /// Its place in the list, which is also the order in which the answers become final: what comes later never changes
    /// a row that is already there. NVIDIA's own driver decides what Windows Update has for the same card, AMD's tool is
    /// only for a card that Windows Update leaves without one, the catalogue only for what is left. Intel's package comes
    /// from the person.
    pub fn part(self) -> usize {
        match self {
            Source::Maker(Vendor::Nvidia) => 0,
            Source::Update => 1,
            Source::Maker(Vendor::Amd) => 2,
            Source::Catalog => 3,
            Source::Maker(Vendor::Intel) => 4,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub source: Source,
    pub title: String,
    pub device: String,
    pub version: String,
    pub installed: String,
    pub date: String,
    pub size: u64,
    /// The devices it is for.
    pub on: Vec<String>,
    /// Those of them that have no driver, or a bad one.
    pub fixes: Vec<String>,
    pub recommended: bool,
    /// Another source was preferred for the same device.
    pub alternative: bool,
    pub firmware: bool,
    pub notes: String,
}
impl Item {
    /// Goes along with "install all".
    pub fn wanted(&self) -> bool {
        !self.alternative && !self.firmware
    }
}

/// The row of a maker's package. Also for one that is already installed, to put it on again.
pub fn package_item(p: &Package, devices: &[Device]) -> Item {
    let cards: Vec<&Device> = devices.iter().filter(|d| p.cards.contains(&d.id)).collect();
    let fixes: Vec<String> = cards.iter().filter(|d| d.needs()).map(|d| d.id.clone()).collect();
    Item {
        id: format!("maker:{}", p.url), source: Source::Maker(p.vendor), title: p.title.clone(), device: cards.first().map_or(String::new(), |d| d.name.clone()), version: p.version.clone(), installed: p.installed.clone(),
        date: p.date.clone(), size: p.size, on: cards.iter().map(|d| d.id.clone()).collect(), recommended: !fixes.is_empty(), fixes, notes: p.notes.clone(), ..Default::default()
    }
}

/// Windows Update for what needs a driver; NVIDIA's or Intel's own package instead for their cards. AMD's tool asks
/// questions, so it only comes first when Windows Update has nothing. The catalogue is for what is left. The rows come in
/// the order of `Source::part`.
pub fn plan(devices: &[Device], updates: &[Update], packages: &[Package], catalog: &[Found]) -> Vec<Item> {
    let mut out: Vec<Item> = vec![];
    let of = |out: &mut Vec<Item>, v: Vendor| {
        for p in packages.iter().filter(|p| p.vendor == v) {
            let mut i = package_item(p, devices);
            if i.fixes.is_empty() && !p.installed.is_empty() && !newer(&p.version, &p.installed) {
                continue; // up to date
            }
            i.alternative = v == Vendor::Amd && i.recommended && i.fixes.iter().all(|f| out.iter().any(|o| o.recommended && o.fixes.contains(f)));
            i.recommended &= !i.alternative;
            out.push(i);
        }
    };
    of(&mut out, Vendor::Nvidia);
    for u in updates {
        let on: Vec<&Device> = devices.iter().filter(|d| !u.hardware.is_empty() && d.has(&u.hardware)).collect();
        // Windows Update goes by the ranking of the ids, and may offer something older than what works
        let behind = |d: &Device| d.version == u.version || (!newer(&u.version, &d.version) && !u.date.is_empty() && u.date <= d.date);
        if !on.is_empty() && !u.version.is_empty() && on.iter().all(|d| !d.needs() && behind(d)) {
            continue; // there already
        }
        let fixes: Vec<String> = on.iter().filter(|d| d.needs()).map(|d| d.id.clone()).collect();
        let alternative = on.iter().any(|d| packages.iter().any(|p| p.vendor != Vendor::Amd && p.cards.contains(&d.id)));
        if alternative && fixes.is_empty() {
            continue; // the maker's own package is never older
        }
        let first = on.first();
        let as_maker = |v: &str| first.filter(|d| d.gpu == Some(Vendor::Nvidia)).map(|_| nvidia_version(v)).filter(|v| !v.is_empty()).unwrap_or(v.into());
        out.push(Item {
            id: format!("wu:{}", u.id), source: Source::Update, title: u.title.clone(), device: first.map_or(String::new(), |d| d.name.clone()),
            version: as_maker(&u.version), installed: first.filter(|d| !d.needs()).map_or(String::new(), |d| d.shown()), date: u.date.clone(), size: u.size,
            on: on.iter().map(|d| d.id.clone()).collect(), recommended: !fixes.is_empty() && !alternative && !u.firmware, alternative, fixes, firmware: u.firmware, notes: String::new(),
        });
    }
    of(&mut out, Vendor::Amd);
    for c in catalog {
        // a device that works only gets something newer, and only when nobody else has it
        let on: Vec<&Device> = devices.iter().filter(|d| c.fixes.contains(&d.id) && !out.iter().any(|i| i.on.contains(&d.id) && (i.recommended || !d.needs())))
            .filter(|d| d.needs() || (d.date < c.date && d.version != c.version)).collect();
        let Some(first) = on.first() else { continue };
        let fixes: Vec<String> = on.iter().filter(|d| d.needs()).map(|d| d.id.clone()).collect();
        out.push(Item {
            id: format!("cat:{}", c.id), source: Source::Catalog, title: c.title.clone(), device: if on.len() > 1 { format!("{} (+{})", first.name, on.len() - 1) } else { first.name.clone() }, version: c.version.clone(),
            installed: if first.needs() { String::new() } else { first.shown() }, date: c.date.clone(), size: c.size, on: on.iter().map(|d| d.id.clone()).collect(), recommended: !fixes.is_empty(), fixes, ..Default::default()
        });
    }
    of(&mut out, Vendor::Intel);
    out
}

/// What is worth a question to the catalogue: whatever nobody has a driver for. `all`: also a newer one for the drivers of
/// the makers, when Windows Update did not answer.
pub fn uncovered(devices: &[Device], items: &[Item], all: bool) -> Vec<Device> {
    let free = |d: &&Device| if d.needs() { !items.iter().any(|i| i.fixes.contains(&d.id)) } else { all && d.in_catalog() && !items.iter().any(|i| i.on.contains(&d.id)) };
    devices.iter().filter(free).cloned().collect()
}

/// The code of an error of the update service, and the kind of problem behind it: the end of a `drvx.wuHint.` text.
pub fn hint(detail: &str) -> Option<(&str, &'static str)> {
    let code = cap(re!(r"(?i)\b(8[0-9A-F]{7})\b"), detail);
    if code.is_empty() {
        return None;
    }
    Some((code, match code.to_uppercase().as_str() {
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
    }))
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
        for (title, version, firmware) in [("Intel - net - 19.51.50.2", "19.51.50.2", false), ("Realtek Audio (6.0.9514.1)", "6.0.9514.1", false), ("Advanced Micro Devices, Inc. driver update for AMD SMBus", "", false), ("Dell Inc. - Firmware - 1.2.3", "1.2.3", true), ("Realtek PCIe 2.5GbE", "", false), ("Intel Corporation - Extension - 30.0.101.1122", "", false)] {
            let u = wu('1', title, "x");
            assert_eq!((u.version.as_str(), u.firmware), (version, firmware), "{title}");
        }
    }
    pub fn package(v: Vendor, d: &[&Device], installed: &str) -> Package {
        Package { vendor: v, cards: d.iter().map(|d| d.id.clone()).collect(), title: "Driver".into(), version: "621.01".into(), installed: installed.into(), date: String::new(), url: "https://x".into(), size: 0, notes: String::new() }
    }
    #[test]
    fn choices() {
        let (gpu, net) = (Device::new(basic()), Device::new(nic()));
        let devs = [gpu.clone(), net.clone()];
        let ups = [wu('1', "Realtek", r"PCI\VEN_10EC&DEV_8125"), wu('2', "NVIDIA", r"PCI\VEN_10DE&DEV_2D05"), wu('3', "Audio", r"HDAUDIO\X")];
        let p = plan(&devs, &ups, &[package(Vendor::Nvidia, &[&gpu], "")], &[]);
        assert_eq!(p.iter().map(|i| (i.recommended, i.alternative)).collect::<Vec<_>>(), [(true, false), (true, false), (false, true), (false, false)]);
        assert_eq!((p[0].fixes[0].as_str(), p[1].fixes[0].as_str()), (gpu.id.as_str(), net.id.as_str()));
        assert!(p.windows(2).all(|w| w[0].source.part() <= w[1].source.part()));
        assert!(uncovered(&devs, &p, false).is_empty());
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
        let same = package(Vendor::Nvidia, &[&ok[0]], "621.01");
        assert!(plan(&ok, &[wu('5', "NVIDIA - Display - 32.0.16.2101", r"PCI\VEN_10DE&DEV_2D05")], std::slice::from_ref(&same), &[]).is_empty(), "nor what Windows Update has for it");
        assert_eq!(package_item(&same, &ok).id, "maker:https://x", "it can still be put on again");
    }
    #[test]
    fn working_devices() {
        let mut d = Device { version: "19.51.15.3".into(), date: "2016-11-20".into(), inf: "oem7.inf".into(), ..Device::new(Raw { code: 0, name: "Wi-Fi".into(), class: "Net".into(), ..nic() }) };
        let u = |v: &str| wu('1', &format!("Intel - net - {v}"), r"PCI\VEN_10EC&DEV_8125");
        let p = plan(std::slice::from_ref(&d), &[u("19.51.50.2")], &[], &[]);
        assert_eq!((p[0].installed.as_str(), p[0].version.as_str(), p[0].recommended, p[0].wanted(), p[0].on.len()), ("19.51.15.3", "19.51.50.2", false, true, 1));
        assert!(plan(std::slice::from_ref(&d), &[u("19.51.15.3")], &[], &[]).is_empty(), "there already");
        // a step back: an older number of an older day. With the day of a newer one the maker only changed how it counts
        let back = |date: &str| plan(std::slice::from_ref(&d), &[Update { date: date.into(), ..u("18.33.17.1") }], &[], &[]).len();
        assert_eq!((back("2015-06-01"), back("2020-06-01"), back("")), (0, 1, 1));
        assert_eq!(plan(&[Device { reason: Some(Reason::Error), ..d.clone() }], &[Update { date: "2015-06-01".into(), ..u("18.33.17.1") }], &[], &[]).len(), 1, "one that does not work takes any");
        let f = |date: &str| Found { id: "a".into(), version: "20.0".into(), date: date.into(), fixes: vec![d.id.clone()], ..Default::default() };
        let of = |f: Found, u: &[Update]| plan(std::slice::from_ref(&d), u, &[], &[f]).len();
        assert_eq!((of(f("2020-01-01"), &[]), of(f("2010-01-01"), &[]), of(f("2020-01-01"), &[u("19.51.50.2")])), (1, 0, 1), "newer; older; Windows Update has it");
        assert_eq!((uncovered(std::slice::from_ref(&d), &[], false).len(), uncovered(std::slice::from_ref(&d), &[], true).len()), (0, 1));
        d.inf = "netrtl.inf".into();
        assert!(uncovered(&[d], &[], true).is_empty(), "the one of Windows");
    }
    #[test]
    fn catalogue_only_fills_gaps() {
        let net = [Device::new(nic())];
        let f = [Found { id: "a".into(), fixes: vec![net[0].id.clone()], ..Default::default() }];
        let p = plan(&net, &[], &[], &f);
        assert!(p[0].recommended && p[0].source == Source::Catalog && uncovered(&net, &p, false).is_empty());
        assert_eq!(plan(&net, &[wu('1', "Realtek", r"pci\ven_10ec&dev_8125")], &[], &f).len(), 1);
        assert_eq!(uncovered(&net, &[], false).len(), 1);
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
        let a = |state: &str, url: &str| serde_json::json!({ "criteria": { "IsSupported": { "state": state } }, "DriverAttributes": { "Version": "621.01", "NameLocalized": "GeForce%20Driver", "ReleaseDateTime": "2026-10-21T00:00:00+0000", "DownloadURLAdmin": url, "DetailsURL": "https://www.nvidia.com/en-us/drivers/details/1/" } });
        let p = nvidia_answer(&a("true", "https://us.download.nvidia.com/a.exe")).unwrap();
        assert_eq!([p.version, p.date, p.title, p.url, p.notes], ["621.01", "2026-10-21", "GeForce Driver", "https://us.download.nvidia.com/a.exe", "https://www.nvidia.com/en-us/drivers/details/1/"]);
        let mut bad = a("true", "https://us.download.nvidia.com/a.exe");
        bad["DriverAttributes"]["DetailsURL"] = "https://nvidia.com.evil.tld/x".into();
        assert_eq!(nvidia_answer(&bad).unwrap().notes, "");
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
        assert_eq!((silent(Vendor::Intel, How::Express), silent(Vendor::Intel, How::Clean), silent(Vendor::Amd, How::Clean)), (Some(vec!["-s"]), Some(vec!["-s", "--overwrite"]), None));
        assert_eq!(silent(Vendor::Nvidia, How::Clean).unwrap(), ["-s", "-noreboot", "-noeula", "-clean"]);
        assert_eq!(silent(Vendor::Nvidia, How::DriverOnly).unwrap()[3..], ["Display.Driver", "HDAudio.Driver", "Display.PhysX"]);
        assert_eq!((silent(Vendor::Nvidia, How::Window), silent(Vendor::Intel, How::Window)), (None, None));
        // like NVIDIA's, it comes before Windows Update for the same card
        let d = [Device::new(card("8086", "56A0", "BasicDisplay", "x"))];
        let p = plan(&d, &[wu('4', "Intel", r"PCI\VEN_8086&DEV_56A0")], &[package(Vendor::Intel, &[&d[0]], "")], &[]);
        assert!(p[0].alternative && !p[0].recommended && p[1].recommended);
    }
    #[test]
    fn hints() {
        for (d, k) in [("80D02002", "delivery"), ("80070422", "service"), ("800B0101", "clock"), ("install 4 80073712", "store"), ("80240022", "other"), ("80004002 (80D02002)", "component"), ("80072ee7", "network"), ("80200010", "bits")] {
            assert_eq!(hint(d).map(|h| h.1), Some(k), "{d}");
        }
        assert_eq!(hint(&format!("80004002; {NOT_IN_CATALOG}")), Some(("80004002", "nocatalog")));
        assert_eq!(hint("not offered"), None);
    }
}
