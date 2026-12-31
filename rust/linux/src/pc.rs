//! What this PC is, read from files only.
use crate::tree::Tree;
use serde::Serialize;

#[derive(Serialize, Default, Debug)]
pub struct Gpu {
    pub maker: &'static str,
    /// `vendor:device`, as in the PCI database.
    pub id: String,
    /// The kernel driver: amdgpu, nvidia, i915, xe, nouveau...
    pub driver: String,
}

#[derive(Serialize, Default, Debug)]
pub struct Pc {
    pub distro: String,
    pub id: String,
    /// The distributions that it comes from.
    pub like: Vec<String>,
    /// `ostree`, `steamos` or `read-only`: the system itself does not take packages in the usual way.
    pub immutable: Option<&'static str>,
    pub packages: Vec<&'static str>,
    pub kernel: String,
    pub boot: String,
    pub cpu: String,
    pub threads: usize,
    pub cpu_driver: Option<String>,
    pub governor: Option<String>,
    pub epp: Option<String>,
    /// Groups of cores that share a frequency: `policy0`...
    pub policies: Vec<String>,
    /// Programs that already manage the power of the CPU.
    pub power_managers: Vec<&'static str>,
    pub scheduler: Option<String>,
    pub gpus: Vec<Gpu>,
    pub nvidia: Option<String>,
    pub ram_kib: u64,
    /// Name and size in KiB.
    pub swaps: Vec<(String, u64)>,
    pub zswap: bool,
    pub battery: bool,
    pub session: Option<String>,
    pub desktop: Option<String>,
    pub tools: Vec<&'static str>,
}

impl Pc {
    pub fn read(t: &Tree, env: &dyn Fn(&str) -> Option<String>) -> Self {
        let os = t.value("/etc/os-release").or_else(|| t.value("/usr/lib/os-release")).unwrap_or_default();
        let field = |k: &str| os.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).map(|v| v.trim().trim_matches(['"', '\'']).to_string());
        let id = field("ID").unwrap_or_default();
        let read_only = || {
            let m = t.value("/proc/mounts").unwrap_or_default();
            m.lines().any(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                f.len() > 3 && matches!(f[1], "/" | "/usr") && f[3].split(',').any(|o| o == "ro")
            })
        };
        let cpuinfo = t.value("/proc/cpuinfo").unwrap_or_default();
        let policies: Vec<String> = t.list("/sys/devices/system/cpu/cpufreq").into_iter().filter(|p| number(p, "policy")).collect();
        let cpufreq = |f: &str| t.value(&format!("/sys/devices/system/cpu/cpufreq/{}/{f}", policies.first()?));
        let there = |l: &[&'static str], dir: &str, end: &str| l.iter().copied().filter(|n| t.exists(&format!("{dir}/{n}{end}"))).collect::<Vec<_>>();
        let mut power_managers = there(&["power-profiles-daemon", "tuned", "auto-cpufreq"], "/sys/fs/cgroup/system.slice", ".service");
        if t.exists("/run/tlp") {
            power_managers.push("tlp"); // sets the values and ends: no service stays
        }
        Self {
            distro: field("PRETTY_NAME").unwrap_or_else(|| id.clone()),
            immutable: match () {
                () if id == "steamos" => Some("steamos"),
                () if t.exists("/run/ostree-booted") => Some("ostree"),
                () if read_only() => Some("read-only"),
                () => None,
            },
            id,
            like: field("ID_LIKE").map_or(vec![], |l| l.split_whitespace().map(Into::into).collect()),
            packages: there(&["pacman", "dnf5", "dnf", "rpm-ostree", "apt", "zypper", "flatpak"], "/usr/bin", ""),
            kernel: t.value("/proc/sys/kernel/osrelease").unwrap_or_default(),
            boot: t.value("/proc/sys/kernel/random/boot_id").unwrap_or_default(),
            cpu: cpuinfo.lines().find_map(|l| l.strip_prefix("model name")?.split_once(':')).map_or(String::new(), |(_, v)| v.trim().into()),
            threads: cpuinfo.lines().filter(|l| l.starts_with("processor")).count(),
            cpu_driver: cpufreq("scaling_driver"),
            governor: cpufreq("scaling_governor"),
            epp: cpufreq("energy_performance_preference"),
            policies,
            power_managers,
            scheduler: t.value("/sys/kernel/sched_ext/root/ops"),
            gpus: t.list("/sys/class/drm").iter().filter(|c| number(c, "card")).filter_map(|c| gpu(&t.value(&format!("/sys/class/drm/{c}/device/uevent"))?)).collect(),
            nvidia: t.value("/sys/module/nvidia/version"),
            ram_kib: t.value("/proc/meminfo").and_then(|m| m.lines().find_map(|l| l.strip_prefix("MemTotal:")?.split_whitespace().next()?.parse().ok())).unwrap_or(0),
            swaps: t.value("/proc/swaps").map_or(vec![], |s| {
                s.lines().skip(1).filter_map(|l| Some((l.split_whitespace().next()?.to_string(), l.split_whitespace().nth(2)?.parse().ok()?))).collect()
            }),
            zswap: t.value("/sys/module/zswap/parameters/enabled").is_some_and(|v| v == "Y"),
            // the one of a mouse or of a controller has the scope Device
            battery: t.list("/sys/class/power_supply").iter().any(|p| {
                let v = |f: &str| t.value(&format!("/sys/class/power_supply/{p}/{f}"));
                v("type").as_deref() == Some("Battery") && v("scope").as_deref() != Some("Device")
            }),
            session: env("XDG_SESSION_TYPE"),
            desktop: env("XDG_CURRENT_DESKTOP"),
            tools: there(&["steam", "gamemoderun", "gamescope", "mangohud", "lact", "ludusavi", "openrgb"], "/usr/bin", ""),
        }
    }

    pub fn family(&self, id: &str) -> bool {
        self.id == id || self.like.iter().any(|l| l == id)
    }
    pub fn zram(&self) -> bool {
        self.swaps.iter().any(|s| s.0.starts_with("/dev/zram"))
    }
}

/// `card0`, and not `card0-HDMI-A-1`.
fn number(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn gpu(uevent: &str) -> Option<Gpu> {
    let f = |k: &str| uevent.lines().find_map(|l| l.strip_prefix(k)).unwrap_or_default().to_string();
    let id = f("PCI_ID=").to_lowercase();
    let maker = match id.get(..5)? {
        "1002:" => "AMD",
        "10de:" => "NVIDIA",
        "8086:" => "Intel",
        _ => "?",
    };
    Some(Gpu { maker, id, driver: f("DRIVER=") })
}

#[cfg(test)]
mod tests {
    use crate::testing::*;

    #[test]
    fn reads_the_pc() {
        let p = pc(&arch("pc-arch"));
        assert_eq!((p.id.as_str(), p.distro.as_str(), p.immutable), ("cachyos", "CachyOS", None));
        assert!(p.family("arch") && !p.family("fedora"));
        assert_eq!((p.cpu.as_str(), p.threads), ("AMD Ryzen 7 7800X3D 8-Core Processor", 2));
        assert_eq!((p.cpu_driver.as_deref(), p.governor.as_deref(), p.epp.as_deref()), (Some("amd-pstate-epp"), Some("powersave"), Some("balance_performance")));
        assert_eq!(p.policies, ["policy0", "policy1"]);
        assert_eq!(p.gpus.len(), 1, "a connector is not a card");
        assert_eq!((p.gpus[0].maker, p.gpus[0].driver.as_str(), p.gpus[0].id.as_str()), ("AMD", "amdgpu", "1002:7550"));
        assert_eq!((p.ram_kib, p.zram(), p.battery), (32_768_000, true, false), "the battery of the mouse is not a laptop");
        assert_eq!(p.packages, ["pacman"]);

        let p = pc(&bazzite("pc-bazzite"));
        assert!(p.family("fedora") && p.battery);
        assert_eq!((p.immutable, p.nvidia.as_deref(), p.power_managers.as_slice()), (Some("ostree"), Some("580.82.07"), &["tuned"][..]));
        // nothing at all is not an error
        let p = pc(&crate::tree::Tree::new(folder("pc-empty"), None));
        assert!(p.id.is_empty() && p.gpus.is_empty() && p.swaps.is_empty() && p.immutable.is_none());
    }
}
