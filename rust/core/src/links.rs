//! Where the makers of the parts keep their drivers. Official pages, and the two helpers everybody uses.

/// Name and address.
pub type Link = (&'static str, &'static str);

/// `g`: the name in small letters.
pub fn nvidia(g: &str) -> bool {
    ["nvidia", "geforce", "rtx", "gtx"].iter().any(|w| g.contains(w))
}
fn amd_gpu(g: &str) -> bool {
    ["amd", "radeon", "advanced micro"].iter().any(|w| g.contains(w))
}

pub fn gpu_links(name: &str) -> &'static [Link] {
    let n = name.to_lowercase();
    if nvidia(&n) {
        &[("NVIDIA App", "https://www.nvidia.com/en-us/software/nvidia-app/"), ("GeForce Game Ready", "https://www.nvidia.com/en-us/geforce/drivers/"), ("NVCleanstall", "https://www.techpowerup.com/download/techpowerup-nvcleanstall/")]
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
        ("samsung", &[("Samsung", "https://www.samsung.com/us/support/downloads/")]),
        ("avell", &[("Avell", "https://avell.com.br/drivers")]),
        ("vaio", &[("VAIO", "https://www.br.vaio.com/suporte")]),
        ("huawei", &[("Huawei", "https://consumer.huawei.com/en/support/")]),
        ("microsoft", &[("Surface", "https://support.microsoft.com/surface")]),
        ("toshiba", &[("Dynabook (Toshiba)", "https://support.dynabook.com/")]),
        ("dynabook", &[("Dynabook (Toshiba)", "https://support.dynabook.com/")]),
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

/// Takes away everything a graphics driver left behind, when a normal installation does not solve it.
pub const DDU: Link = ("DDU", "https://www.wagnardsoft.com/display-driver-uninstaller-ddu");

pub fn net_links(name: &str) -> &'static [Link] {
    let n = name.to_lowercase();
    if n.contains("intel") {
        &[("Intel Wi-Fi", "https://www.intel.com/content/www/us/en/download/19351/windows-10-and-windows-11-wi-fi-drivers-for-intel-wireless-adapters.html"), ("Intel Bluetooth", "https://www.intel.com/content/www/us/en/download/18649/intel-wireless-bluetooth-drivers-for-windows-10-and-windows-11.html")]
    } else if n.contains("realtek") {
        &[("Realtek LAN", "https://www.realtek.com/Download/List?cate_id=584")]
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_part_has_its_maker() {
        assert_eq!((gpu_links("NVIDIA GeForce RTX 5060").len(), gpu_links("AMD Radeon RX 7600").len(), gpu_links("Intel(R) UHD Graphics 630").len(), gpu_links("Microsoft Basic Display Adapter").len()), (3, 1, 2, 0));
        assert_eq!((board_links("Micro-Star International Co., Ltd.")[0].0, board_links("BIOSTAR Group")[0].0, board_links("x").len()), ("MSI", "BIOSTAR", 0));
        assert_eq!((board_links("SAMSUNG ELECTRONICS CO., LTD.")[0].0, board_links("Avell High Performance")[0].0), ("Samsung", "Avell"));
        assert_eq!((net_links("Intel(R) Dual Band Wireless-AC 7265")[0].0, net_links("Realtek PCIe GbE")[0].0, sound_links("Realtek Audio")[0].0), ("Intel Wi-Fi", "Realtek LAN", "Realtek Audio"));
        let all = [gpu_links("nvidia"), gpu_links("amd"), gpu_links("intel"), cpu_links("ryzen"), cpu_links("intel"), net_links("intel"), net_links("realtek"), &RUNTIMES, &[DDU]].concat();
        assert!(all.iter().all(|l| l.1.starts_with("https://")));
    }
}
