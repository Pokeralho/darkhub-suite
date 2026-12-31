//! Made-up PCs, as trees of files in the temporary folder. Their contents follow the real formats of the kernel and of the
//! distributions, but none was copied from a real PC.
use crate::engine::{Engine, Who};
use crate::pc::Pc;
use crate::tree::Tree;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Empty, and of this test only: the same one in every run, so that they do not pile up.
pub fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join("darkhub-linux-tests").join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

pub fn set(t: &Tree, path: &str, text: &str) {
    let f = t.real(path);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, text).unwrap();
}

pub fn pc(t: &Tree) -> Pc {
    Pc::read(t, &|_| None)
}
pub fn engine(t: Tree) -> Engine {
    Engine::new(t, Who::Any, &|_| None)
}

/// Every folder and every file with its bytes, except where the journals live. A value of the kernel has one line end.
pub fn snapshot(t: &Tree) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn walk(d: &Path, out: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.ends_with("var") || p.ends_with(".local") {
                continue;
            }
            if p.is_dir() {
                out.insert(p.clone(), None);
                walk(&p, out);
            } else {
                out.insert(p.clone(), Some(std::fs::read(&p).unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(&t.real("/"), &mut out);
    out
}

fn make(name: &str, files: &[(&str, &str)]) -> Tree {
    let t = Tree::new(folder(name), Some("/home/ana".into()));
    std::fs::create_dir_all(t.real("~/x").parent().unwrap()).unwrap();
    for (p, v) in files {
        set(&t, p, v);
    }
    set(&t, "/proc/sys/kernel/random/boot_id", "first\n");
    t
}

/// A desktop with CachyOS: AMD processor and graphics, zram, a wired network and a wireless mouse.
pub fn arch(name: &str) -> Tree {
    make(name, &[
        ("/etc/os-release", "NAME=\"CachyOS Linux\"\nPRETTY_NAME=\"CachyOS\"\nID=cachyos\nID_LIKE=arch\n"),
        ("/usr/bin/pacman", ""),
        ("/proc/sys/kernel/osrelease", "6.18.2-1-cachyos\n"),
        ("/lib/modules/6.18.2-1-cachyos/kernel/drivers/misc/ntsync.ko.zst", ""),
        ("/proc/cpuinfo", "processor\t: 0\nmodel name\t: AMD Ryzen 7 7800X3D 8-Core Processor\n\nprocessor\t: 1\nmodel name\t: AMD Ryzen 7 7800X3D 8-Core Processor\n"),
        ("/sys/devices/system/cpu/cpufreq/policy0/scaling_driver", "amd-pstate-epp\n"),
        ("/sys/devices/system/cpu/cpufreq/policy0/scaling_available_governors", "performance powersave\n"),
        ("/sys/devices/system/cpu/cpufreq/policy0/scaling_governor", "powersave\n"),
        ("/sys/devices/system/cpu/cpufreq/policy0/energy_performance_preference", "balance_performance\n"),
        ("/sys/devices/system/cpu/cpufreq/policy1/scaling_available_governors", "performance powersave\n"),
        ("/sys/devices/system/cpu/cpufreq/policy1/scaling_governor", "powersave\n"),
        ("/sys/devices/system/cpu/cpufreq/policy1/energy_performance_preference", "balance_performance\n"),
        ("/sys/class/drm/card1/device/uevent", "DRIVER=amdgpu\nPCI_CLASS=30000\nPCI_ID=1002:7550\n"),
        ("/sys/class/drm/card1-HDMI-A-1/status", "connected\n"),
        ("/proc/meminfo", "MemTotal:       32768000 kB\nMemFree:        20000000 kB\n"),
        ("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/zram0                              partition\t16384000\t0\t\t100\n"),
        ("/proc/mounts", "/dev/nvme0n1p2 / btrfs rw,noatime 0 0\n"),
        ("/proc/sys/vm/max_map_count", "65530\n"),
        ("/proc/sys/vm/swappiness", "60\n"),
        ("/proc/sys/vm/page-cluster", "3\n"),
        ("/proc/sys/kernel/split_lock_mitigate", "1\n"),
        ("/sys/module/snd_hda_intel/parameters/power_save", "10\n"),
        ("/sys/class/net/enp5s0/address", "00:00:00:00:00:00\n"),
        ("/sys/class/power_supply/hidpp_battery_0/type", "Battery\n"),
        ("/sys/class/power_supply/hidpp_battery_0/scope", "Device\n"),
        ("/sys/block/nvme0n1/queue/discard_max_bytes", "2199023255040\n"),
        ("/usr/lib/systemd/system/fstrim.timer", "[Timer]\n"),
        ("/etc/sysctl.d/99-mine.conf", "vm.dirty_ratio = 10\n"),
    ])
}

/// A laptop with Bazzite: immutable, NVIDIA, and most of it already done by the distribution.
pub fn bazzite(name: &str) -> Tree {
    make(name, &[
        ("/usr/lib/os-release", "PRETTY_NAME=\"Bazzite\"\nID=bazzite\nID_LIKE=\"fedora\"\n"),
        ("/run/ostree-booted", ""),
        ("/usr/bin/rpm-ostree", ""),
        ("/usr/bin/dnf5", ""),
        ("/usr/bin/flatpak", ""),
        ("/proc/sys/kernel/osrelease", "6.17.7-ba01.fc43.x86_64\n"),
        ("/sys/fs/cgroup/system.slice/tuned.service/cgroup.procs", "900\n"),
        ("/sys/devices/system/cpu/cpufreq/policy0/scaling_available_governors", "performance powersave\n"),
        ("/sys/devices/system/cpu/cpufreq/policy0/scaling_governor", "powersave\n"),
        ("/sys/class/drm/card0/device/uevent", "DRIVER=nvidia\nPCI_ID=10DE:2D04\n"),
        ("/sys/module/nvidia/version", "580.82.07\n"),
        ("/proc/swaps", "Filename Type Size Used Priority\n/dev/zram0 partition 8388604 0 100\n"),
        ("/proc/sys/vm/max_map_count", "2147483642\n"),
        ("/proc/sys/vm/swappiness", "180\n"),
        ("/proc/sys/vm/page-cluster", "3\n"),
        ("/proc/sys/kernel/split_lock_mitigate", "1\n"),
        ("/sys/class/net/wlp2s0/wireless/link", "0\n"),
        ("/etc/NetworkManager/NetworkManager.conf", "[main]\n"),
        ("/sys/class/power_supply/BAT0/type", "Battery\n"),
        ("/sys/block/nvme0n1/queue/discard_max_bytes", "1024\n"),
        ("/usr/lib/systemd/system/fstrim.timer", "[Timer]\n"),
        ("/usr/lib/systemd/system/timers.target.wants/fstrim.timer", ""),
        ("/usr/lib/udev/rules.d/60-steam-input.rules", "KERNEL==\"hidraw*\", ATTRS{idProduct}==\"0ce6\", MODE=\"0660\", TAG+=\"uaccess\"\n"),
    ])
}

/// A PC with Debian: Intel graphics, swap on a disk, and the zram package installed but not set up.
pub fn debian(name: &str) -> Tree {
    make(name, &[
        ("/etc/os-release", "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nID=debian\n"),
        ("/usr/bin/apt", ""),
        ("/proc/sys/kernel/osrelease", "6.12.57+deb13-amd64\n"),
        ("/sys/class/drm/card0/device/uevent", "DRIVER=i915\nPCI_ID=8086:4680\n"),
        ("/proc/swaps", "Filename Type Size Used Priority\n/dev/sda3 partition 999420 0 -2\n"),
        ("/proc/sys/vm/max_map_count", "65530\n"),
        ("/proc/sys/vm/swappiness", "60\n"),
        ("/proc/sys/vm/page-cluster", "3\n"),
        ("/usr/lib/systemd/system-generators/zram-generator", ""),
        ("/sys/class/net/wlan0/wireless/link", "0\n"),
        ("/etc/NetworkManager/NetworkManager.conf", "[main]\n"),
        ("/sys/block/sda/queue/discard_max_bytes", "0\n"),
        ("/usr/lib/systemd/system/fstrim.timer", "[Timer]\n"),
    ])
}
