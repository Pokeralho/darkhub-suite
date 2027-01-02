//! Post-install data: the program catalogue, ready-made selections, this PC's parts and where their drivers are.
use crate::winget;
use dh_core::work::Out;
use dh_optimizer::{apps::Program, win};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

#[derive(Deserialize)]
pub struct App {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub desc: String,
}
#[derive(Deserialize)]
pub struct Category {
    pub key: String,
    pub apps: Vec<App>,
}
pub static CATALOG: LazyLock<Vec<Category>> = LazyLock::new(|| serde_json::from_str(include_str!("../assets/apps.json")).expect("checked by the tests"));

/// The icons that go inside DarkHub, PNGs one after the other, and where each one is (scripts/catalog/icons.py writes both).
const ICONS: &[u8] = include_bytes!("../assets/app-icons.bin");
#[derive(Deserialize)]
struct Packed {
    offset: usize,
    length: usize,
}
static PACKED: LazyLock<HashMap<String, Packed>> = LazyLock::new(|| serde_json::from_str(include_str!("../assets/app-icons.json")).expect("checked by the tests"));

/// The PNG of a program of the catalogue.
pub fn icon(id: &str) -> Option<&'static [u8]> {
    let p = PACKED.get(id)?;
    ICONS.get(p.offset..p.offset.checked_add(p.length)?)
}

pub const PRESETS: [(&str, &[&str]); 4] = [
    ("essentials", &["abbodi1406.vcredist", "Microsoft.DirectX", "7zip.7zip", "Google.Chrome", "voidtools.Everything", "CrystalDewWorld.CrystalDiskInfo"]),
    ("maintenance", &["Wagnardsoft.DisplayDriverUninstaller", "AOMEI.PartitionAssistant", "Klocman.BulkCrapUninstaller", "JAMSoftware.TreeSize.Free", "CrystalDewWorld.CrystalDiskInfo", "Rufus.Rufus", "WinsiderSS.SystemInformer"]),
    ("gaming", &["Valve.Steam", "EpicGames.EpicGamesLauncher", "Discord.Discord", "Guru3D.Afterburner", "Guru3D.RTSS", "abbodi1406.vcredist", "Microsoft.DirectX"]),
    ("dev", &["Microsoft.VisualStudioCode", "Git.Git", "GitHub.GitHubDesktop", "Docker.DockerDesktop", "OpenJS.NodeJS", "Python.Python.3.12"]),
];

pub fn app(id: &str) -> Option<&'static App> {
    CATALOG.iter().flat_map(|c| &c.apps).find(|a| a.id == id)
}

/// What suits this PC. The drivers of AMD and the NVIDIA App are not in winget: the Drivers tab links to them.
pub fn recommended(gpus: &str, cpu: &str) -> Vec<&'static str> {
    let (g, c) = (gpus.to_lowercase(), cpu.to_lowercase());
    let mut l = vec!["abbodi1406.vcredist", "Microsoft.DirectX"];
    if nvidia(&g) {
        l.push("TechPowerUp.NVCleanstall");
    }
    if g.contains("intel") || c.contains("intel") {
        l.push("Intel.IntelDriverAndSupportAssistant");
    }
    l
}

// ---------- what is here already

/// Ids of the catalogue that this PC has, each with the file of its icon ("" when nothing says which).
pub type There = HashMap<&'static str, String>;

/// How Windows calls the ones it names differently, up to the number of the version.
const CALLED: [(&str, &str); 17] = [
    ("Microsoft.VisualStudioCode", "Microsoft Visual Studio Code"),
    ("Rustlang.Rustup", "Rustup: the Rust toolchain installer"),
    ("Oracle.JavaRuntimeEnvironment", "Java 8 Update"),
    ("Telegram.TelegramDesktop", "Telegram Desktop"),
    ("Brave.Brave", "Brave"),
    ("Opera.Opera", "Opera Stable"),
    ("Opera.OperaGX", "Opera GX Stable"),
    // another version is another program
    ("Python.Python.3.12", "Python 3.12."),
    ("Python.Python.3.13", "Python 3.13."),
    ("Microsoft.DotNet.SDK.10", "Microsoft .NET SDK 10."),
    ("Microsoft.VCRedist.2015+.x64", "Microsoft Visual C++ v14 Redistributable (x64)"),
    ("Microsoft.VCRedist.2015+.x86", "Microsoft Visual C++ v14 Redistributable (x86)"),
    ("PostgreSQL.PostgreSQL.17", "PostgreSQL 17"),
    ("EclipseAdoptium.Temurin.8.JRE", "Eclipse Temurin JRE with Hotspot 8."),
    ("EclipseAdoptium.Temurin.17.JRE", "Eclipse Temurin JRE with Hotspot 17."),
    ("EclipseAdoptium.Temurin.21.JRE", "Eclipse Temurin JRE with Hotspot 21."),
    ("EclipseAdoptium.Temurin.21.JDK", "Eclipse Temurin JDK with Hotspot 21."),
];

/// A name without what changes from one version to the next: "7-Zip 26.06 (x64 edition)" is "7-zip".
fn plain(name: &str) -> String {
    let n = name.split('(').next().unwrap_or("").to_lowercase();
    let mut w: Vec<&str> = n.strip_prefix("microsoft ").unwrap_or(&n).split_whitespace().collect();
    while w.len() > 1 && w.last().is_some_and(|l| l.trim_start_matches('v').starts_with(|c: char| c.is_ascii_digit()) || ["-", "x64", "x86"].contains(l)) {
        w.pop();
    }
    w.join(" ")
}
fn there(programs: &[Program]) -> There {
    // each name is shortened once: hundreds of programs here against hundreds in the catalogue
    let names: Vec<(String, &Program)> = programs.iter().map(|p| (plain(&p.name), p)).collect();
    // Windows calls both kinds of Node.js the same: only winget tells them apart
    let mut l: There = CATALOG.iter().flat_map(|c| &c.apps).filter(|a| !a.id.starts_with("OpenJS.NodeJS")).filter_map(|a| {
        let (called, own) = (CALLED.iter().find(|c| c.0 == a.id), plain(&a.name));
        let (_, p) = names.iter().find(|(short, p)| match called {
            Some((_, start)) => p.name.strip_prefix(start).is_some_and(|rest| !rest.trim_start().starts_with(char::is_alphabetic)),
            None => *short == own,
        })?;
        Some((a.id.as_str(), p.icon.clone()))
    }).collect();
    // one download for all the years: it is here when each of them is
    let year = |years: &[&str]| programs.iter().any(|p| p.name.strip_prefix("Microsoft Visual C++ ").is_some_and(|n| years.iter().any(|y| n.starts_with(y))));
    if [&["2005"] as &[&str], &["2008"], &["2010"], &["2012"], &["2013"], &["2015", "2022", "2026", "v14"]].into_iter().all(year) {
        l.insert("abbodi1406.vcredist", String::new());
    }
    l
}

pub enum Seen {
    /// Whether winget itself is here.
    Winget(bool),
    There(There),
}

/// At once what Windows lists, by name. Then what winget finds, which also knows the programs that go by another name.
pub fn look(out: &Out<Seen>) {
    out.send(Seen::Winget(winget::exe().is_some()));
    let mut l = there(&dh_optimizer::apps::programs());
    if ["d3dx9_43.dll", "d3dx10_43.dll", "d3dx11_43.dll", "xinput1_3.dll"].iter().all(|f| win::system32(f).is_file()) {
        l.insert("Microsoft.DirectX", String::new());
    }
    if out.send(Seen::There(l)) {
        let more = winget::there().unwrap_or_default(); // without it the list of Windows still counts
        out.send(Seen::There(more.iter().filter_map(|id| Some((app(id)?.id.as_str(), String::new()))).collect()));
    }
}

/// What a ready-made selection is about to install: what is missing here, or all of it when nothing is.
pub fn wanted(ids: &[&'static str], there: &There) -> Vec<&'static str> {
    let missing: Vec<_> = ids.iter().copied().filter(|i| !there.contains_key(i)).collect();
    if missing.is_empty() { ids.to_vec() } else { missing }
}
/// All of it is ticked.
pub fn chosen(ids: &[&'static str], there: &There, picked: &BTreeSet<&'static str>) -> bool {
    !ids.is_empty() && wanted(ids, there).iter().all(|i| picked.contains(i))
}
/// Ticks it, or takes it back when all of it was ticked.
pub fn toggle(ids: &[&'static str], there: &There, picked: &mut BTreeSet<&'static str>) {
    if chosen(ids, there, picked) {
        picked.retain(|i| !ids.contains(i));
    } else {
        picked.extend(wanted(ids, there));
    }
}

pub use dh_core::links::*;

/// One card of the parts list.
pub struct Card {
    pub icon: &'static str,
    pub kind: (&'static str, &'static str),
    pub name: String,
    pub detail: String,
    pub links: &'static [Link],
}
impl Card {
    /// A board of a maker that is not in the list: its drivers are looked for on the web, in the browser.
    pub fn search(&self) -> Option<String> {
        if self.kind.1 != "Motherboard" || !self.links.is_empty() {
            return None;
        }
        // what a maker leaves in the BIOS when it does not fill it in finds nothing
        let known = |s: &&str| !s.is_empty() && !["to be filled", "o.e.m", "default string", "system manufacturer", "system product", "not applicable", "unknown", "base board"].iter().any(|j| s.to_lowercase().contains(j));
        let words = [self.detail.trim(), self.name.trim()].into_iter().filter(known).collect::<Vec<_>>().join(" ");
        let q: String = format!("{words} drivers support download").bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        (!words.is_empty()).then(|| format!("https://www.google.com/search?q={q}"))
    }
}

fn ram_type(n: i64) -> &'static str {
    match n {
        20 => "DDR",
        21 => "DDR2",
        24 => "DDR3",
        26 => "DDR4",
        34 => "DDR5",
        35 => "LPDDR5",
        30 => "LPDDR4",
        _ => "RAM",
    }
}

/// Parts Windows describes (board, memory, network, sound). Processor, cards and disks come from the sensors.
pub fn parts() -> Result<Vec<Card>, String> {
    crate::ps_json(&["hardware"], &Value::Null, 60).map(|v| cards(&v))
}

fn cards(v: &Value) -> Vec<Card> {
    let x = crate::text;
    let mut l = vec![Card { icon: "Board", kind: ("Placa-mãe", "Motherboard"), name: x(&v["board"], "name").into(), detail: x(&v["board"], "maker").into(), links: board_links(x(&v["board"], "maker")) }];
    for m in crate::list(&v["ram"]) {
        let gb = m["size"].as_u64().unwrap_or(0) >> 30;
        let mhz = m["mhz"].as_u64().map_or(String::new(), |h| format!(" {h} MT/s"));
        l.push(Card { icon: "MemoryStick", kind: ("Memória", "Memory"), name: format!("{gb} GB {}{mhz}", ram_type(m["type"].as_i64().unwrap_or(0))), detail: x(&m, "maker").into(), links: &[] });
    }
    for n in crate::list(&v["net"]) {
        let up = n["up"] == true;
        l.push(Card { icon: if x(&n, "media").contains("802.11") { "Wifi" } else { "Network" }, kind: ("Rede", "Network"), name: x(&n, "name").into(), detail: if up { x(&n, "speed").into() } else { String::new() }, links: &[] });
    }
    for a in crate::list(&v["audio"]).iter().take(3) {
        l.push(Card { icon: "Headphones", kind: ("Som", "Sound"), name: x(a, "name").into(), detail: x(a, "maker").into(), links: sound_links(x(a, "name")) });
    }
    l
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalogue_and_presets_agree() {
        assert_eq!(CATALOG.len(), 17);
        for (p, ids) in PRESETS {
            for id in ids {
                assert!(app(id).is_some(), "{p}: {id}");
            }
        }
        for (g, c) in [("NVIDIA GeForce RTX 3060", "AMD Ryzen 5 5600"), ("Intel UHD Graphics", "Intel Core i5"), ("AMD Radeon RX 6600", "AMD Ryzen 5")] {
            let r = recommended(g, c);
            assert!(r.iter().all(|i| app(i).is_some()), "{r:?}");
            assert_eq!((r.contains(&"TechPowerUp.NVCleanstall"), r.contains(&"Intel.IntelDriverAndSupportAssistant")), (g.contains("NVIDIA"), g.contains("Intel")));
        }
    }
    #[test]
    fn every_program_has_its_icon_in_the_package() {
        use sha2::{Digest, Sha256};
        let index: HashMap<String, Value> = serde_json::from_str(include_str!("../assets/app-icons.json")).unwrap();
        let mut ids = BTreeSet::new();
        let mut end = 0;
        for a in CATALOG.iter().flat_map(|c| &c.apps) {
            assert!(ids.insert(a.id.as_str()), "twice: {}", a.id);
            assert!(winget::valid_id(&a.id), "{}", a.id);
            let png = icon(&a.id).unwrap_or_else(|| panic!("no icon: {}", a.id));
            let pic = eframe::icon_data::from_png_bytes(png).unwrap_or_else(|e| panic!("{}: {e}", a.id));
            assert_eq!((pic.width, pic.height), (64, 64), "{}", a.id);
            let e = &index[&a.id];
            assert_eq!(e["sha256"].as_str(), Some(format!("{:x}", Sha256::digest(png)).as_str()), "{}", a.id);
            assert!(e["source"].as_str().is_some_and(|s| s.starts_with("https://")) && e["rights"].as_str().is_some_and(|s| !s.is_empty()), "{}", a.id);
            end += png.len();
        }
        let orphans: Vec<_> = index.keys().filter(|k| !ids.contains(k.as_str())).collect();
        assert!(orphans.is_empty(), "icons of programs that are not in the catalogue: {orphans:?}");
        assert_eq!(end, ICONS.len(), "bytes that belong to no icon");
        assert!(icon("no.such.program").is_none());
    }
    #[test]
    fn no_two_programs_answer_to_the_same_name() {
        let mut seen = HashMap::new();
        for a in CATALOG.iter().flat_map(|c| &c.apps).filter(|a| !CALLED.iter().any(|c| c.0 == a.id)) {
            // Windows lists the .NET runtimes under another name altogether: only winget finds them
            if let Some(other) = seen.insert(plain(&a.name), &a.id).filter(|_| !a.id.starts_with("Microsoft.DotNet.DesktopRuntime.")) {
                panic!("{} and {other}", a.id);
            }
        }
    }
    #[test]
    fn finds_what_is_here_by_its_name() {
        let named = |names: &[&str]| there(&names.iter().map(|n| { let mut p = Program::default(); (p.name, p.icon) = (n.to_string(), format!("{n}.ico")); p }).collect::<Vec<_>>());
        let l = named(&["7-Zip 26.06 (x64 edition)", "Microsoft Visual Studio Code (User)", "Notepad++ (x64)", "Microsoft Edge WebView2 Runtime", "Python 3.14.10 (64-bit)", "Java 8 Update 513", "Opera GX Stable 120.0.1", "GIMP 3.0.4", "PowerToys (Preview) x64", "Steam Deck Tools"]);
        let mut ids: Vec<_> = l.keys().copied().collect();
        ids.sort();
        assert_eq!(ids, ["7zip.7zip", "GIMP.GIMP.3", "Microsoft.EdgeWebView2Runtime", "Microsoft.PowerToys", "Microsoft.VisualStudioCode", "Notepad++.Notepad++", "Opera.OperaGX", "Oracle.JavaRuntimeEnvironment"]);
        assert_eq!(l["7zip.7zip"], "7-Zip 26.06 (x64 edition).ico");
        assert!(named(&["Python 3.14.10 (64-bit)", "Microsoft .NET SDK 8.0.404 (x64)", "PostgreSQL 16", "Eclipse Temurin JRE with Hotspot 11.0.2 (x64)"]).is_empty());
        assert!(named(&["Node.js"]).is_empty());
        assert!(named(&["Python 3.12.4 (64-bit)"]).contains_key("Python.Python.3.12") && named(&["Microsoft Visual Studio Code Insiders (User)"]).is_empty());
        let years = ["2005 Redistributable", "2008 Redistributable - x64 9.0", "2010  x64 Redistributable", "2012 Redistributable (x64)", "2013 Redistributable (x64)", "v14 Redistributable (x64) - 14.52"].map(|y| format!("Microsoft Visual C++ {y}"));
        let years: Vec<&str> = years.iter().map(String::as_str).collect();
        assert!(named(&years).contains_key("abbodi1406.vcredist") && !named(&years[1..]).contains_key("abbodi1406.vcredist"));
        for (id, _) in CALLED {
            assert!(app(id).is_some(), "{id}");
        }
    }
    #[test]
    fn a_ready_made_selection_ticks_what_is_missing() {
        let ids = PRESETS[0].1;
        let mut there = There::from([(ids[2], String::new())]);
        let mut picked = BTreeSet::from(["Git.Git"]);
        toggle(ids, &there, &mut picked);
        assert!(picked.len() == ids.len() && !picked.contains(ids[2]) && chosen(ids, &there, &picked));
        toggle(ids, &there, &mut picked);
        assert_eq!(picked, BTreeSet::from(["Git.Git"]));
        // everything is here: a click installs all of it again, which brings it up to date
        there.extend(ids.iter().map(|i| (*i, String::new())));
        toggle(ids, &there, &mut picked);
        assert_eq!(picked.len(), ids.len() + 1);
        assert!(!chosen(&[], &there, &picked));
    }
    #[test]
    fn reads_this_pc() {
        let l = parts().unwrap();
        assert!(!l[0].name.is_empty() && l.iter().any(|c| c.icon == "MemoryStick"));
        let one = cards(&serde_json::json!({ "board": { "name": "B450M", "maker": "Gigabyte Technology" }, "ram": { "size": 17179869184u64, "mhz": 3200, "type": 26, "maker": "K" } }));
        assert_eq!((one[0].links.len(), one[1].name.as_str()), (1, "16 GB DDR4 3200 MT/s"));
        assert!(one.iter().all(|c| c.search().is_none()), "the maker has a page");
        let board = |maker: &str, name: &str| cards(&serde_json::json!({ "board": { "name": name, "maker": maker } }))[0].search();
        assert_eq!(board("Huananzhi", "X99-F8 & Co").as_deref(), Some("https://www.google.com/search?q=Huananzhi%20X99-F8%20%26%20Co%20drivers%20support%20download"));
        assert_eq!(board("To be filled by O.E.M.", "X99").as_deref(), Some("https://www.google.com/search?q=X99%20drivers%20support%20download"));
        assert_eq!((board("Default string", "Default string"), board("", "")), (None, None));
    }
}
