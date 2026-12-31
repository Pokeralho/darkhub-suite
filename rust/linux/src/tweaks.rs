//! The list of tweaks. Each one says what it writes, only on the PCs where it holds, and where that is documented.
//! A file is always one of our own in a `.d` folder: a file of the system or of the user is never edited.
use crate::pc::Pc;
use crate::tree::Tree;
use crate::{Msg, msg};
use serde::Serialize;

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    /// Of the PC: needs root.
    System,
    /// Of the user, in their home: must not be root.
    User,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum When {
    Now,
    /// Now, and only until the PC restarts.
    Session,
    Login,
    Restart,
}

#[derive(Clone, Copy, PartialEq, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    Low,
    Medium,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Want {
    pub path: String,
    pub to: String,
    /// One of our own files; otherwise a value that the kernel holds.
    pub file: bool,
}

pub enum Plan {
    /// `already`: it is in force without us, or with something as good.
    Set { wants: Vec<Want>, already: bool },
    /// Not for this PC, and why.
    No(Msg),
}

/// Portuguese and English.
type Text = [&'static str; 2];

pub struct Tweak {
    pub id: &'static str,
    pub scope: Scope,
    pub when: When,
    pub risk: Risk,
    /// Good for nearly everyone who plays.
    pub pick: bool,
    pub name: Text,
    pub about: Text,
    /// What it costs, or may.
    pub cost: Text,
    pub source: &'static str,
    /// Everything that it may ever write; `*` stands for letters and digits. The journal cannot ask for more.
    pub touch: &'static [&'static str],
    pub plan: fn(&Pc, &Tree) -> Plan,
}

impl Tweak {
    pub fn may_touch(&self, path: &str) -> bool {
        self.touch.iter().any(|p| match p.split_once('*') {
            None => *p == path,
            Some((a, b)) => path.strip_prefix(a).and_then(|r| r.strip_suffix(b)).is_some_and(|m| !m.is_empty() && m.bytes().all(|c| c.is_ascii_alphanumeric())),
        })
    }
}

pub fn get(id: &str) -> Option<&'static Tweak> {
    TWEAKS.iter().find(|t| t.id == id)
}

fn file(path: &str, body: &str) -> Want {
    Want { path: path.into(), to: format!("# DarkHub: darkhub-linux undo\n{body}\n"), file: true }
}
fn live(path: &str, to: &str) -> Want {
    Want { path: path.into(), to: to.into(), file: false }
}
fn no(pt: &str, en: &str) -> Plan {
    Plan::No(msg(pt, en))
}
fn int(t: &Tree, path: &str) -> Option<i64> {
    t.value(path)?.parse().ok()
}

/// Is `key` set in one of these files, or in a `.conf` of one of these folders? Ours do not count.
fn set_in(t: &Tree, key: &str, places: &[&str]) -> bool {
    let has = |f: &str| t.value(f).is_some_and(|v| v.lines().any(|l| l.trim_start().trim_start_matches("export ").strip_prefix(key).is_some_and(|r| r.trim_start().starts_with('='))));
    places.iter().any(|p| match p.strip_suffix('/') {
        Some(d) => t.list(d).iter().any(|n| n.ends_with(".conf") && !n.contains("darkhub") && has(&format!("{d}/{n}"))),
        None => has(p),
    })
}

/// NetworkManager was already told to leave the power saving off, by the file that has the last word.
fn powersave_off(t: &Tree) -> bool {
    let dirs = ["/usr/lib/NetworkManager/conf.d", "/etc/NetworkManager/conf.d"];
    let files = dirs.iter().flat_map(|d| t.list(d).into_iter().map(move |n| format!("{d}/{n}"))).filter(|f| f.ends_with(".conf") && !f.contains("darkhub"));
    let mut last = files.filter_map(|f| {
        let v = t.value(&f)?;
        v.lines().rev().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == "wifi.powersave").map(|(_, v)| v.trim().to_string())
    });
    last.next_back().as_deref() == Some("2")
}

const MAPS: &str = "/proc/sys/vm/max_map_count";
const SPLIT: &str = "/proc/sys/kernel/split_lock_mitigate";
const SWAPPINESS: &str = "/proc/sys/vm/swappiness";
const CLUSTER: &str = "/proc/sys/vm/page-cluster";
const HDA: &str = "/sys/module/snd_hda_intel/parameters/power_save";
const CPUFREQ: &str = "/sys/devices/system/cpu/cpufreq";
const MESA: &str = "MESA_SHADER_CACHE_MAX_SIZE";
const NVIDIA: &str = "__GL_SHADER_DISK_CACHE_SIZE";
const USER_ENV: [&str; 5] = ["~/.config/environment.d/", "/etc/environment.d/", "/usr/lib/environment.d/", "/etc/environment", "~/.profile"];

pub static TWEAKS: &[Tweak] = &[
    Tweak {
        id: "map-count",
        scope: Scope::System,
        when: When::Now,
        risk: Risk::Low,
        pick: true,
        name: ["Mais áreas de memória por jogo", "More memory areas per game"],
        about: [
            "Alguns jogos do Windows pelo Proton (DayZ, Hogwarts Legacy) fecham sozinhos no limite antigo de 65530. É o valor que Arch, Fedora e Ubuntu já usam. Não dá FPS: evita que o jogo feche.",
            "Some Windows games on Proton (DayZ, Hogwarts Legacy) crash at the old limit of 65530. This is the value that Arch, Fedora and Ubuntu already use. It gives no FPS: it keeps the game from crashing.",
        ],
        cost: ["Nenhum conhecido.", "None known."],
        source: "https://archlinux.org/news/increasing-the-default-vmmax_map_count-value/",
        touch: &["/etc/sysctl.d/90-darkhub-map-count.conf", MAPS],
        plan: |_, t| match int(t, MAPS) {
            None => no("O kernel não informa este valor.", "The kernel does not tell this value."),
            // SteamOS uses a much higher one: never lower it
            Some(n) => Plan::Set { wants: vec![file("/etc/sysctl.d/90-darkhub-map-count.conf", "vm.max_map_count = 1048576"), live(MAPS, "1048576")], already: n >= 1_048_576 },
        },
    },
    Tweak {
        id: "split-lock",
        scope: Scope::System,
        when: When::Now,
        risk: Risk::Medium,
        pick: false,
        name: ["Sem castigo por split lock", "No split lock penalty"],
        about: [
            "O kernel atrasa de propósito o programa que faz split lock. Alguns jogos do Windows fazem isso e ficam muito lentos. Só muda algo nesses jogos.",
            "The kernel slows down on purpose any program that does split locks. Some Windows games do it and become very slow. It only changes something in those games.",
        ],
        cost: [
            "Um programa mal feito ou mal-intencionado volta a poder deixar o PC inteiro lento. Não use em servidor nem em PC com várias pessoas ligadas ao mesmo tempo.",
            "A bad or hostile program can slow down the whole PC again. Not for servers, nor for a PC with several people signed in at once.",
        ],
        source: "https://www.kernel.org/doc/html/latest/admin-guide/sysctl/kernel.html#split-lock-mitigate-x86-only",
        touch: &["/etc/sysctl.d/90-darkhub-split-lock.conf", SPLIT],
        plan: |_, t| match int(t, SPLIT) {
            None => no("Este processador ou kernel não tem esta opção.", "This processor or kernel does not have this option."),
            Some(n) => Plan::Set { wants: vec![file("/etc/sysctl.d/90-darkhub-split-lock.conf", "kernel.split_lock_mitigate = 0"), live(SPLIT, "0")], already: n == 0 },
        },
    },
    Tweak {
        id: "zram-swap",
        scope: Scope::System,
        when: When::Now,
        risk: Risk::Low,
        pick: true,
        name: ["Usar bem a memória comprimida", "Make good use of compressed memory"],
        about: [
            "Quando a troca é só na memória comprimida (zram), ela é mais rápida que qualquer disco: o kernel passa a preferi-la e lê uma página por vez. Ajuda quando a RAM enche; com RAM sobrando, não muda nada.",
            "When swap is only in compressed memory (zram), it is faster than any disk: the kernel now prefers it and reads one page at a time. It helps when the RAM is full; with RAM to spare it changes nothing.",
        ],
        cost: ["Um pouco de processador ao comprimir, só com a RAM cheia.", "Some CPU to compress, only with the RAM full."],
        source: "https://www.kernel.org/doc/html/latest/admin-guide/sysctl/vm.html#swappiness",
        touch: &["/etc/sysctl.d/90-darkhub-zram.conf", SWAPPINESS, CLUSTER],
        plan: |p, t| {
            if !p.zram() {
                return no("A memória comprimida (zram) não está em uso.", "Compressed memory (zram) is not in use.");
            }
            if p.swaps.iter().any(|s| !s.0.starts_with("/dev/zram")) {
                return no("Há também troca em disco: com estes valores ela seria usada demais.", "There is also swap on a disk: these values would use it too much.");
            }
            let (Some(s), Some(c)) = (int(t, SWAPPINESS), int(t, CLUSTER)) else { return no("O kernel não informa estes valores.", "The kernel does not tell these values.") };
            Plan::Set {
                wants: vec![file("/etc/sysctl.d/90-darkhub-zram.conf", "vm.swappiness = 180\nvm.page-cluster = 0"), live(SWAPPINESS, "180"), live(CLUSTER, "0")],
                already: s >= 100 && c == 0, // chosen by the distribution for the same reason
            }
        },
    },
    Tweak {
        id: "zram-device",
        scope: Scope::System,
        when: When::Restart,
        risk: Risk::Low,
        pick: false,
        name: ["Ligar a memória comprimida (zram)", "Turn on compressed memory (zram)"],
        about: [
            "Cria uma área de troca comprimida na RAM, de até metade dela e no máximo 8 GB. Vale para quem tem 16 GB ou menos e vê o PC travar com a RAM cheia.",
            "Creates a compressed swap area in RAM, up to half of it and 8 GB at most. For PCs with 16 GB or less that freeze when the RAM is full.",
        ],
        cost: ["Processador ao comprimir, só com a RAM cheia. Não serve para hibernar.", "CPU to compress, only with the RAM full. It cannot be used to hibernate."],
        source: "https://github.com/systemd/zram-generator/blob/main/man/zram-generator.conf.md",
        touch: &["/etc/systemd/zram-generator.conf.d/90-darkhub.conf"],
        plan: |p, t| {
            if !t.exists("/usr/lib/systemd/system-generators/zram-generator") {
                return no("Falta o pacote zram-generator.", "The zram-generator package is missing.");
            }
            if p.zswap {
                return no("O zswap já está ligado e faz o mesmo trabalho.", "zswap is already on and does the same job.");
            }
            let ours = "/etc/systemd/zram-generator.conf.d/90-darkhub.conf";
            let places = ["/etc", "/usr/lib", "/usr/local/lib", "/run"].map(|d| format!("{d}/systemd/zram-generator.conf"));
            let named = |f: &str| t.value(f).is_some_and(|v| v.lines().any(|l| l.trim_start().starts_with("[zram")));
            if places.iter().any(|f| named(f) || t.list(&format!("{f}.d")).iter().map(|n| format!("{f}.d/{n}")).any(|n| n != ours && named(&n))) {
                return no("O zram já está configurado neste PC.", "zram is already set up on this PC.");
            }
            Plan::Set { wants: vec![file(ours, "[zram0]\nzram-size = min(ram / 2, 8192)")], already: p.zram() }
        },
    },
    Tweak {
        id: "ntsync",
        scope: Scope::System,
        when: When::Restart,
        risk: Risk::Low,
        pick: true,
        name: ["Sincronização do Windows no kernel (ntsync)", "Windows synchronization in the kernel (ntsync)"],
        about: [
            "Carrega o ntsync ao ligar o PC. O Wine 11 e os Protons que o usam sincronizam os threads do jogo no kernel, com menos trabalho do processador. O ganho depende do jogo, e quem já usa fsync pode não notar.",
            "Loads ntsync when the PC starts. Wine 11, and the Protons that use it, synchronize the threads of the game in the kernel, with less CPU work. The gain depends on the game, and those who already use fsync may not notice it.",
        ],
        cost: ["Nenhum conhecido. Um Wine ou Proton antigo só ignora.", "None known. An old Wine or Proton just ignores it."],
        source: "https://www.kernel.org/doc/html/latest/userspace-api/ntsync.html",
        touch: &["/etc/modules-load.d/darkhub-ntsync.conf"],
        plan: |p, t| {
            let module = t.list(&format!("/lib/modules/{}/kernel/drivers/misc", p.kernel)).iter().any(|n| n.starts_with("ntsync.ko"));
            let device = t.exists("/dev/ntsync");
            if !module && !device {
                return no("Este kernel não tem o ntsync (ele existe a partir do 6.14).", "This kernel does not have ntsync (it exists since 6.14).");
            }
            Plan::Set { wants: vec![file("/etc/modules-load.d/darkhub-ntsync.conf", "ntsync")], already: device }
        },
    },
    Tweak {
        id: "gamepads",
        scope: Scope::System,
        when: When::Restart,
        risk: Risk::Low,
        pick: true,
        name: ["Controles PlayStation, Switch e Steam completos", "PlayStation, Switch and Steam controllers in full"],
        about: [
            "Dá ao usuário que está na frente do PC acesso direto a estes controles. Sem isso o Steam e os emuladores não acham o giroscópio, a luz ou a vibração. São as regras do pacote steam-devices.",
            "Gives the user at the PC direct access to these controllers. Without it, Steam and emulators do not find the gyroscope, the light or the rumble. These are the rules of the steam-devices package.",
        ],
        cost: ["Nenhum conhecido. Só vale para quem está com a sessão aberta no PC.", "None known. Only for whoever is signed in at the PC."],
        source: "https://github.com/ValveSoftware/steam-devices",
        touch: &["/etc/udev/rules.d/60-darkhub-gamepads.rules"],
        plan: |_, t| {
            let ours = "60-darkhub-gamepads.rules";
            let has = ["/etc/udev/rules.d", "/usr/lib/udev/rules.d", "/lib/udev/rules.d"].iter().any(|d| {
                t.list(d).iter().filter(|n| *n != ours && n.ends_with(".rules")).any(|n| t.value(&format!("{d}/{n}")).is_some_and(|v| v.lines().any(|l| l.contains("0ce6") && l.contains("uaccess"))))
            });
            Plan::Set { wants: vec![file("/etc/udev/rules.d/60-darkhub-gamepads.rules", GAMEPADS)], already: has }
        },
    },
    Tweak {
        id: "wifi-power",
        scope: Scope::System,
        when: When::Restart,
        risk: Risk::Low,
        pick: false,
        name: ["Wi-Fi sem economia de energia", "Wi-Fi without power saving"],
        about: [
            "A placa Wi-Fi deixa de cochilar entre os pacotes. Diminui os picos de ping no Wi-Fi; com cabo não muda nada.",
            "The Wi-Fi card stops dozing between packets. Fewer ping spikes on Wi-Fi; with a cable it changes nothing.",
        ],
        cost: ["Gasta mais bateria no notebook.", "Uses more battery on a laptop."],
        source: "https://networkmanager.dev/docs/api/latest/settings-802-11-wireless.html",
        // the last name wins, and Ubuntu has default-wifi-powersave-on.conf
        touch: &["/etc/NetworkManager/conf.d/zz-darkhub-wifi.conf"],
        plan: |_, t| {
            if !t.list("/sys/class/net").iter().any(|n| t.exists(&format!("/sys/class/net/{n}/wireless"))) {
                return no("Este PC não tem Wi-Fi.", "This PC has no Wi-Fi.");
            }
            if !t.exists("/etc/NetworkManager") {
                return no("A rede deste PC não é do NetworkManager.", "The network of this PC is not managed by NetworkManager.");
            }
            Plan::Set { wants: vec![file("/etc/NetworkManager/conf.d/zz-darkhub-wifi.conf", "[connection]\nwifi.powersave = 2")], already: powersave_off(t) }
        },
    },
    Tweak {
        id: "audio-power",
        scope: Scope::System,
        when: When::Now,
        risk: Risk::Low,
        pick: false,
        name: ["Som sem estalos ao começar", "Sound with no pop at the start"],
        about: [
            "A placa de som da placa-mãe deixa de desligar no silêncio. Acaba com o estalo e com o começo cortado dos sons.",
            "The sound chip of the motherboard no longer turns off in silence. No more pop, nor sounds with the start cut off.",
        ],
        cost: ["Um pouco mais de energia; no notebook, menos bateria.", "A little more power; on a laptop, less battery."],
        source: "https://www.kernel.org/doc/html/latest/sound/designs/powersave.html",
        touch: &["/etc/modprobe.d/darkhub-audio.conf", HDA],
        plan: |_, t| match int(t, HDA) {
            None => no("A placa de som deste PC não usa este driver.", "The sound card of this PC does not use this driver."),
            Some(n) => Plan::Set { wants: vec![file("/etc/modprobe.d/darkhub-audio.conf", "options snd_hda_intel power_save=0"), live(HDA, "0")], already: n == 0 },
        },
    },
    Tweak {
        id: "trim",
        scope: Scope::System,
        when: When::Restart,
        risk: Risk::Low,
        pick: true,
        name: ["TRIM do SSD toda semana", "TRIM of the SSD every week"],
        about: [
            "Avisa ao SSD, uma vez por semana, o que foi apagado. Mantém a velocidade de gravação. O Fedora e o Ubuntu já fazem; o Arch não.",
            "Tells the SSD, once a week, what was deleted. It keeps the writing speed. Fedora and Ubuntu already do it; Arch does not.",
        ],
        cost: ["O que foi apagado fica mais difícil de recuperar.", "Deleted files become harder to recover."],
        source: "https://fedoraproject.org/wiki/Changes/EnableFSTrimTimer",
        // the same as enabling the timer, in a file of ours instead of a link
        touch: &["/etc/systemd/system/timers.target.d/90-darkhub-trim.conf"],
        plan: |_, t| {
            if !t.exists("/usr/lib/systemd/system/fstrim.timer") {
                return no("Este sistema não tem o fstrim.timer.", "This system does not have fstrim.timer.");
            }
            if t.exists("/etc/systemd/system/fstrim.timer") {
                return no("O fstrim.timer foi mudado ou bloqueado neste PC.", "fstrim.timer was changed or masked on this PC.");
            }
            let disk = |d: &String| !["loop", "zram", "ram", "dm-", "md"].iter().any(|p| d.starts_with(p)) && int(t, &format!("/sys/block/{d}/queue/discard_max_bytes")).is_some_and(|n| n > 0);
            if !t.list("/sys/block").iter().any(disk) {
                return no("Nenhum disco deste PC aceita TRIM.", "No disk of this PC takes TRIM.");
            }
            let on = ["/etc", "/usr/lib"].iter().any(|d| t.exists(&format!("{d}/systemd/system/timers.target.wants/fstrim.timer")));
            Plan::Set { wants: vec![file("/etc/systemd/system/timers.target.d/90-darkhub-trim.conf", "[Unit]\nWants=fstrim.timer")], already: on }
        },
    },
    Tweak {
        id: "stop-timeout",
        scope: Scope::System,
        when: When::Restart,
        risk: Risk::Low,
        pick: false,
        name: ["Desligar sem esperar tanto", "Shut down without the long wait"],
        about: [
            "Um serviço que não fecha segura o PC por 90 segundos ao desligar. Passa para 45, o que o Fedora usa desde a versão 38.",
            "A service that does not close holds the PC for 90 seconds at shutdown. This makes it 45, what Fedora uses since version 38.",
        ],
        cost: [
            "Um banco de dados ou máquina virtual que demore mais que isso e não tenha prazo próprio é fechado à força.",
            "A database or virtual machine that takes longer and has no limit of its own is closed by force.",
        ],
        source: "https://fedoraproject.org/wiki/Changes/Shorter_Shutdown_Timer",
        touch: &["/etc/systemd/system.conf.d/90-darkhub-stop.conf", "/etc/systemd/user.conf.d/90-darkhub-stop.conf"],
        plan: |p, t| {
            let body = "[Manager]\nDefaultTimeoutStopSec=45s";
            Plan::Set {
                wants: vec![file("/etc/systemd/system.conf.d/90-darkhub-stop.conf", body), file("/etc/systemd/user.conf.d/90-darkhub-stop.conf", body)],
                already: p.family("fedora") || set_in(t, "DefaultTimeoutStopSec", &["/etc/systemd/system.conf", "/etc/systemd/system.conf.d/", "/usr/lib/systemd/system.conf.d/"]),
            }
        },
    },
    Tweak {
        id: "dnf-parallel",
        scope: Scope::System,
        when: When::Now,
        risk: Risk::Low,
        pick: true,
        name: ["Fedora: baixar 10 pacotes de uma vez", "Fedora: download 10 packages at once"],
        about: [
            "O dnf baixa 3 pacotes por vez; passa a baixar 10. Atualizações com muitos pacotes pequenos terminam antes.",
            "dnf downloads 3 packages at a time; now it downloads 10. Updates with many small packages end sooner.",
        ],
        cost: ["Nenhum conhecido.", "None known."],
        source: "https://dnf5.readthedocs.io/en/latest/dnf5.conf.5.html",
        touch: &["/etc/dnf/libdnf5.conf.d/90-darkhub-parallel.conf"],
        plan: |p, t| {
            if !p.packages.contains(&"dnf5") || p.immutable.is_some() {
                return no("Só para o dnf5 do Fedora comum.", "Only for dnf5 of the usual Fedora.");
            }
            Plan::Set {
                wants: vec![file("/etc/dnf/libdnf5.conf.d/90-darkhub-parallel.conf", "[main]\nmax_parallel_downloads=10")],
                // the main file wins over ours
                already: set_in(t, "max_parallel_downloads", &["/etc/dnf/dnf.conf", "/etc/dnf/libdnf5.conf.d/", "/usr/share/dnf5/libdnf.conf.d/"]),
            }
        },
    },
    Tweak {
        id: "cpu-performance",
        scope: Scope::System,
        when: When::Session,
        risk: Risk::Medium,
        pick: false,
        name: ["Processador em desempenho máximo", "CPU at full performance"],
        about: [
            "O processador responde na hora em vez de subir o clock aos poucos. Vale até reiniciar. Para ligar só durante o jogo, o GameMode faz o mesmo sozinho.",
            "The CPU answers at once instead of raising its clock little by little. Lasts until a restart. To have it only while playing, GameMode does the same by itself.",
        ],
        cost: ["Mais calor, ventoinha e consumo, também parado. No notebook, menos bateria.", "More heat, fan noise and power, also when idle. On a laptop, less battery."],
        source: "https://www.kernel.org/doc/html/latest/admin-guide/pm/cpufreq.html",
        touch: &["/sys/devices/system/cpu/cpufreq/*/scaling_governor", "/sys/devices/system/cpu/cpufreq/*/energy_performance_preference"],
        plan: |p, t| {
            if let Some(m) = p.power_managers.first() {
                return Plan::No(msg(
                    format!("O {m} cuida disso e desfaria a mudança: use o perfil Desempenho do sistema."),
                    format!("{m} takes care of this and would undo the change: use the Performance profile of the system."),
                ));
            }
            let has = |c: &String| t.value(&format!("{CPUFREQ}/{c}/scaling_available_governors")).is_some_and(|g| g.split_whitespace().any(|g| g == "performance"));
            if p.policies.is_empty() || !p.policies.iter().all(has) {
                return no("O kernel não controla o clock deste processador (máquina virtual, ou desligado na BIOS).", "The kernel does not control the clock of this CPU (virtual machine, or turned off in the BIOS).");
            }
            let mut wants = vec![];
            for c in &p.policies {
                // in this order, also when undoing: with this governor on, the preference refuses any other value
                wants.push(live(&format!("{CPUFREQ}/{c}/scaling_governor"), "performance"));
                let epp = format!("{CPUFREQ}/{c}/energy_performance_preference");
                if t.exists(&epp) {
                    wants.push(live(&epp, "performance"));
                }
            }
            let already = wants.iter().all(|w| t.value(&w.path).as_deref() == Some("performance"));
            Plan::Set { wants, already }
        },
    },
    Tweak {
        id: "mesa-cache",
        scope: Scope::User,
        when: When::Login,
        risk: Risk::Low,
        pick: true,
        name: ["Cache de shaders maior (AMD e Intel)", "Larger shader cache (AMD and Intel)"],
        about: [
            "O Mesa apaga os shaders mais antigos ao passar de 1 GB, e o jogo volta a engasgar ao refazê-los. O limite passa a 10 GB. Vale no GNOME, no KDE Plasma e em outras sessões que o systemd inicia.",
            "Mesa deletes the oldest shaders above 1 GB, and the game stutters again while it rebuilds them. The limit becomes 10 GB. Works on GNOME, KDE Plasma and other sessions started by systemd.",
        ],
        cost: ["Até 10 GB de disco com o tempo. Desfazer não apaga o cache.", "Up to 10 GB of disk over time. Undoing does not delete the cache."],
        source: "https://docs.mesa3d.org/envvars.html#envvar-MESA_SHADER_CACHE_MAX_SIZE",
        touch: &["~/.config/environment.d/90-darkhub-mesa-cache.conf"],
        plan: |p, t| {
            if !p.gpus.iter().any(|g| ["amdgpu", "radeon", "i915", "xe", "nouveau"].contains(&g.driver.as_str())) {
                return no("Nenhuma placa de vídeo deste PC usa o Mesa.", "No graphics card of this PC uses Mesa.");
            }
            Plan::Set { wants: vec![file("~/.config/environment.d/90-darkhub-mesa-cache.conf", &format!("{MESA}=10G"))], already: set_in(t, MESA, &USER_ENV) }
        },
    },
    Tweak {
        id: "nvidia-cache",
        scope: Scope::User,
        when: When::Login,
        risk: Risk::Low,
        pick: true,
        name: ["Cache de shaders maior (NVIDIA)", "Larger shader cache (NVIDIA)"],
        about: [
            "O driver da NVIDIA apaga shaders quando o cache passa do limite, e o jogo volta a engasgar ao refazê-los. O limite passa a 10 GB. Vale no GNOME, no KDE Plasma e em outras sessões que o systemd inicia.",
            "The NVIDIA driver deletes shaders when the cache goes over its limit, and the game stutters again while it rebuilds them. The limit becomes 10 GB. Works on GNOME, KDE Plasma and other sessions started by systemd.",
        ],
        cost: ["Até 10 GB de disco com o tempo. Desfazer pode fazer o driver apagar o que passar do limite antigo.", "Up to 10 GB of disk over time. After undoing, the driver may delete what is over the old limit."],
        source: "https://download.nvidia.com/XFree86/Linux-x86_64/580.82.07/README/openglenvvariables.html",
        touch: &["~/.config/environment.d/90-darkhub-nvidia-cache.conf"],
        plan: |p, t| {
            if p.nvidia.is_none() && !p.gpus.iter().any(|g| g.driver == "nvidia") {
                return no("O driver da NVIDIA não está em uso.", "The NVIDIA driver is not in use.");
            }
            Plan::Set { wants: vec![file("~/.config/environment.d/90-darkhub-nvidia-cache.conf", &format!("{NVIDIA}=10737418240"))], already: set_in(t, NVIDIA, &USER_ENV) }
        },
    },
];

// before 73-seat-late.rules, that gives the access. Without the uinput rule of the package: it lets programs type for the user.
const GAMEPADS: &str = r#"KERNEL=="hidraw*", ATTRS{idVendor}=="28de", MODE="0660", TAG+="uaccess"
KERNEL=="hidraw*", KERNELS=="*28DE:*", MODE="0660", TAG+="uaccess"
KERNEL=="hidraw*", ATTRS{idVendor}=="054c", ATTRS{idProduct}=="05c4|09cc|0ba0|0ce6|0df2", MODE="0660", TAG+="uaccess"
KERNEL=="hidraw*", KERNELS=="*054C:05C4*|*054C:09CC*|*054C:0CE6*|*054C:0DF2*", MODE="0660", TAG+="uaccess"
KERNEL=="hidraw*", ATTRS{idVendor}=="057e", ATTRS{idProduct}=="2009", MODE="0660", TAG+="uaccess"
KERNEL=="hidraw*", KERNELS=="*057E:2009*|*057E:200[67]*", MODE="0660", TAG+="uaccess""#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::State;
    use crate::testing::*;

    #[test]
    fn the_list_is_sound() {
        let mut seen = std::collections::HashSet::new();
        for t in TWEAKS {
            assert!(seen.insert(t.id), "{} twice", t.id);
            for p in t.touch {
                assert!(seen.insert(p), "{p}: two tweaks on one path, so undoing one would undo the other");
                assert_eq!(p.starts_with("~/"), t.scope == Scope::User, "{p}");
                assert!(["/etc/", "~/.config/", "/proc/sys/", "/sys/"].iter().any(|r| p.starts_with(r)), "{p}");
                assert!(!p.starts_with("/etc/") || p.contains("darkhub"), "{p}: only files of our own");
            }
            for x in [t.name, t.about, t.cost] {
                assert!(x.iter().all(|x| !x.is_empty() && !x.contains(['\u{2014}', '\u{2013}'])) && x[0] != x[1], "{}", t.id);
            }
            assert!(t.source.starts_with("https://"));
        }
        let cpu = get("cpu-performance").unwrap();
        assert!(cpu.may_touch("/sys/devices/system/cpu/cpufreq/policy12/scaling_governor"));
        assert!(!cpu.may_touch("/sys/devices/system/cpu/cpufreq/../x/scaling_governor") && !cpu.may_touch("/etc/shadow"));
    }

    /// What each PC is offered, and what it is told instead.
    #[test]
    fn each_pc_gets_its_own() {
        use State::{Absent, Off, On};
        let states = |t| engine(t).status().into_iter().map(|(t, s)| (t.id, s.state)).collect::<std::collections::HashMap<_, _>>();
        let a = states(arch("own-arch"));
        for id in ["map-count", "split-lock", "zram-swap", "ntsync", "gamepads", "audio-power", "trim", "cpu-performance", "mesa-cache", "stop-timeout"] {
            assert_eq!(a[id], Off, "{id}");
        }
        for id in ["nvidia-cache", "wifi-power", "dnf-parallel", "zram-device"] {
            assert!(matches!(a[id], Absent(_)), "{id}: {:?}", a[id]);
        }
        let b = states(bazzite("own-bazzite"));
        for id in ["map-count", "gamepads", "trim", "stop-timeout"] {
            assert_eq!(b[id], On, "{id}: the distribution did it");
        }
        assert!(matches!(&b["cpu-performance"], Absent(m) if m.en.contains("tuned")));
        assert!(matches!(b["dnf-parallel"], Absent(_)), "immutable");
        assert_eq!((&b["nvidia-cache"], &b["wifi-power"]), (&Off, &Off));
        let d = states(debian("own-debian"));
        assert!(matches!(&d["zram-swap"], Absent(_)), "swap on a disk");
        assert_eq!(d["zram-device"], Off);
        // an empty folder: nothing is offered that needs a part of the PC
        let n = states(crate::tree::Tree::new(folder("own-none"), None));
        assert_eq!(n.values().filter(|s| **s == Off).count(), 2, "{n:?}"); // gamepads and stop-timeout ask nothing of the PC
    }

    #[test]
    fn what_the_user_set_counts() {
        let t = debian("own-user");
        set(&t, "/etc/environment", "MESA_SHADER_CACHE_MAX_SIZE=5G\n");
        set(&t, "/usr/lib/NetworkManager/conf.d/a.conf", "[connection]\nwifi.powersave=2\n");
        set(&t, "/etc/systemd/system.conf", "[Manager]\n#DefaultTimeoutStopSec=90s\n");
        let s = |t: Tree, id: &str| engine(t).status_of(get(id).unwrap()).state;
        assert_eq!(s(Tree::new(t.real("/"), t.home.clone()), "stop-timeout"), State::Off, "a comment is not a value");
        assert_eq!(s(Tree::new(t.real("/"), t.home.clone()), "mesa-cache"), State::On);
        assert_eq!(s(Tree::new(t.real("/"), t.home.clone()), "wifi-power"), State::On);
        set(&t, "/etc/NetworkManager/conf.d/default-wifi-powersave-on.conf", "[connection]\nwifi.powersave = 3\n");
        assert_eq!(s(t, "wifi-power"), State::Off, "the last file has the last word");
    }
}
