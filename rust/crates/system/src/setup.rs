//! Post-install data: the program catalogue, ready-made selections, this PC's parts and where their drivers are.
use serde::Deserialize;
use serde_json::Value;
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
    pub name: String,
    pub apps: Vec<App>,
}
pub static CATALOG: LazyLock<Vec<Category>> = LazyLock::new(|| serde_json::from_str(include_str!("../assets/apps.json")).expect("checked by the tests"));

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

fn nvidia(g: &str) -> bool {
    ["nvidia", "geforce", "rtx", "gtx"].iter().any(|w| g.contains(w))
}
fn amd_gpu(g: &str) -> bool {
    ["amd", "radeon", "advanced micro"].iter().any(|w| g.contains(w))
}

type Link = (&'static str, &'static str);

pub fn gpu_links(name: &str) -> &'static [Link] {
    let n = name.to_lowercase();
    if nvidia(&n) {
        &[("NVIDIA App", "https://www.nvidia.com/en-us/software/nvidia-app/"), ("Drivers GeForce", "https://www.nvidia.com/en-us/geforce/drivers/"), ("NVCleanstall", "https://www.techpowerup.com/download/techpowerup-nvcleanstall/")]
    } else if amd_gpu(&n) {
        &[("AMD Software: Adrenalin", "https://www.amd.com/en/support/download/drivers.html")]
    } else if n.contains("intel") {
        &[("Intel Arc & Iris Xe", "https://www.intel.com/content/www/us/en/download/785597/intel-arc-iris-xe-graphics-windows.html"), ("Intel Driver & Support Assistant", "https://www.intel.com/content/www/us/en/support/detect.html")]
    } else {
        &[]
    }
}

pub fn cpu_links(name: &str) -> &'static [Link] {
    let n = name.to_lowercase();
    if n.contains("amd") || n.contains("ryzen") { &[("AMD Chipset (Ryzen)", "https://www.amd.com/en/support/download/drivers.html")] } else if n.contains("intel") { &[("Intel Chipset", "https://www.intel.com/content/www/us/en/support/detect.html")] } else { &[] }
}

pub fn board_links(maker: &str) -> &'static [Link] {
    let m = maker.to_lowercase();
    for (word, l) in [
        ("asus", &[("ASUS", "https://www.asus.com/support/download-center/")] as &'static [Link]),
        ("gigabyte", &[("Gigabyte", "https://www.gigabyte.com/Support/Motherboard")]),
        ("micro-star", &[("MSI", "https://www.msi.com/support/download/")]),
        ("msi", &[("MSI", "https://www.msi.com/support/download/")]),
        ("asrock", &[("ASRock", "https://www.asrock.com/support/index.asp")]),
        ("biostar", &[("BIOSTAR", "https://www.biostar.com.tw/app/en/mb/")]),
        ("dell", &[("Dell", "https://www.dell.com/support/home/")]),
        ("lenovo", &[("Lenovo", "https://support.lenovo.com/")]),
        ("hp", &[("HP", "https://support.hp.com/drivers")]),
        ("hewlett", &[("HP", "https://support.hp.com/drivers")]),
        ("acer", &[("Acer", "https://www.acer.com/support/drivers-and-manuals")]),
    ] {
        if m.contains(word) {
            return l;
        }
    }
    &[]
}

pub fn sound_links(name: &str) -> &'static [Link] {
    if name.to_lowercase().contains("realtek") { &[("Realtek Audio", "https://www.realtek.com/Download/List?cate_id=593")] } else { &[] }
}

pub const RUNTIMES: [Link; 5] = [
    ("Visual C++ (x64)", "https://aka.ms/vs/17/release/vc_redist.x64.exe"),
    // 32-bit games and programs need this one, also on 64-bit Windows
    ("Visual C++ (x86)", "https://aka.ms/vs/17/release/vc_redist.x86.exe"),
    (".NET Desktop 10.0", "https://dotnet.microsoft.com/download/dotnet/10.0"),
    ("DirectX (End-User)", "https://www.microsoft.com/download/details.aspx?id=35"),
    ("Vulkan SDK", "https://vulkan.lunarg.com/sdk/home"),
];

/// One card of the parts list.
pub struct Card {
    pub icon: &'static str,
    pub kind: (&'static str, &'static str),
    pub name: String,
    pub detail: String,
    pub links: &'static [Link],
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
    let mut l = vec![Card { icon: "Cpu", kind: ("Placa-mãe", "Motherboard"), name: x(&v["board"], "name").into(), detail: x(&v["board"], "maker").into(), links: board_links(x(&v["board"], "maker")) }];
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
    fn reads_this_pc() {
        let l = parts().unwrap();
        assert!(!l[0].name.is_empty() && l.iter().any(|c| c.icon == "MemoryStick"));
        let one = cards(&serde_json::json!({ "board": { "name": "B450M", "maker": "Gigabyte Technology" }, "ram": { "size": 17179869184u64, "mhz": 3200, "type": 26, "maker": "K" } }));
        assert_eq!((one[0].links.len(), one[1].name.as_str()), (1, "16 GB DDR4 3200 MT/s"));
    }
}
