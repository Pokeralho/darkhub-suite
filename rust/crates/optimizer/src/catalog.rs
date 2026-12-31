//! What the Optimizer can change: `catalog.json` (it came from the Electron edition and is edited by hand now) plus the rows that depend on this PC.
use crate::engine::{Setting, Sys, Val};
use dh_core::i18n::I18n;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::LazyLock;
use sysops_core::{reg, values};

#[derive(Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    #[default]
    Safe,
    Moderate,
    Advanced,
}

/// Key, value name, type, data to set, data of a standard Windows (`None`: the value does not exist there).
#[derive(Deserialize, Clone, Debug)]
pub struct Row(pub String, pub String, pub String, pub Value, pub Option<Value>);

/// A setting outside the registry: its name (see `win.rs`), the value to set, the value of a standard Windows when there is one.
#[derive(Deserialize, Clone, Debug)]
pub struct Piece(pub String, pub String, pub Option<String>);

#[derive(Deserialize, Clone, Debug)]
pub struct Gpu {
    pub vendor: String,
    pub values: Vec<(String, String, Value)>,
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Item {
    pub id: String,
    pub category: String,
    pub risk: Risk,
    pub admin: bool,
    pub reboot: bool,
    pub security: bool,
    pub recommended: bool,
    pub explorer: bool,
    pub relogin: bool,
    /// Runs once; there is no state to read or undo.
    pub action: bool,
    /// Takes out what somebody else left behind: where there is none of it, it does not apply.
    pub leftover: bool,
    /// Part of other items, never listed.
    pub group: bool,
    pub live: Vec<String>,
    pub min_build: u32,
    pub max_build: u32,
    pub conflicts: Vec<String>,
    pub uses: Vec<String>,
    pub rows: Vec<Row>,
    pub reset_keys: Vec<String>,
    pub pieces: Vec<Piece>,
    pub dynamic: String,
    pub gpu: Option<Gpu>,
    pub services: Vec<(String, u32)>,
    title: Option<[String; 2]>,
    desc: Option<[String; 2]>,
    warning: Option<[String; 2]>,
}

#[derive(Deserialize)]
pub struct Profile {
    pub id: String,
    pub risk: Risk,
    pub items: Vec<String>,
}

#[derive(Deserialize)]
pub struct Catalog {
    pub items: Vec<Item>,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    /// Key and name of what earlier versions set and this one leaves alone: their records can still be undone.
    #[serde(default)]
    retired: Vec<(String, String)>,
    #[serde(default)]
    pub bloatware: Vec<(String, String)>,
    #[serde(default)]
    pub dns: Vec<(String, String, String, bool)>,
    #[serde(default)]
    pub features: Vec<(String, String, Vec<String>)>,
    #[serde(default)]
    pub panels: Vec<(String, String, Vec<String>)>,
}

/// One setting an item wants.
#[derive(Clone, Debug)]
pub struct Want {
    pub on: Setting,
    pub to: Val,
    /// Standard Windows: `Some(None)` = the value does not exist; `None` = not known.
    pub usual: Option<Option<Val>>,
}

/// What the machine-dependent items need to know.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub build: u32,
    pub ram_kb: u64,
    /// Registry key of each display adapter driver, with its vendor.
    pub gpus: Vec<(String, String)>,
    /// Interface GUIDs of the physical network adapters in use.
    pub nics: Vec<String>,
    /// GUID of the active power plan.
    pub plan: String,
    /// `Interrupt Management\MessageSignaledInterruptProperties` key of each graphics card present.
    pub msi: Vec<String>,
    /// Name of the processor.
    pub cpu: String,
    /// Windows says that the processor has the Meltdown flaw.
    pub meltdown: bool,
    pub battery: bool,
    /// Sleeps connected to the network (Modern Standby), or did before a tweak changed that.
    pub standby: bool,
    /// The edition of Windows can turn diagnostic data off: Enterprise, Education and Server.
    pub silent: bool,
}

/// Ryzen of two dies where AMD has Windows rest one of them during a game: with 3D V-Cache, and all of the 9000 series.
pub fn one_die_rests(cpu: &str) -> bool {
    ["7900X3D", "7950X3D", "7945HX3D", "9900X", "9950X", "9900X3D", "9950X3D", "9950X3D2", "9850HX", "9955HX", "9955HX3D"].iter().any(|m| cpu.split_whitespace().any(|w| w.eq_ignore_ascii_case(m)))
}

/// What drivers call the power saving of a wired card, besides the standard `*EEE`.
const GREEN: [&str; 2] = ["EnableGreenEthernet", "AdvancedEEE"];

/// `DirectXUserGlobalSettings` with both options for games in a window; what else is there stays. The same text as when it is already so.
fn windowed(now: &str) -> String {
    const NAMES: [&str; 2] = ["SwapEffectUpgradeEnable", "VRROptimizeEnable"];
    let parts = || now.split(';').map(str::trim).filter(|p| !p.is_empty());
    let is = |p: &str, n: &str| p.split('=').next().is_some_and(|k| k.trim().eq_ignore_ascii_case(n));
    // the first one is what "Faster windowed games" of FPS analysis goes by
    if parts().any(|p| is(p, NAMES[0]) && p.ends_with("=1")) {
        return now.into();
    }
    parts().filter(|p| !NAMES.iter().any(|n| is(p, n))).map(String::from).chain(NAMES.iter().map(|n| format!("{n}=1"))).map(|p| p + ";").collect()
}

/// `SettingsPageVisibility` with the Home page hidden too, and what a Windows without that has (`Want::usual`). `None`: no list
/// that can be read.
fn without_home(now: &str) -> Option<(String, Option<Option<String>>)> {
    let (what, pages) = now.trim().split_once(':')?;
    let home = |p: &&str| p.eq_ignore_ascii_case("home");
    let (home, rest): (Vec<&str>, Vec<&str>) = pages.split(';').map(str::trim).filter(|p| !p.is_empty()).partition(home);
    let list = |l: &[&str]| format!("{}:{}", what.trim(), l.join(";"));
    Some(match what.trim().to_ascii_lowercase().as_str() {
        "hide" if rest.is_empty() => ("hide:home".into(), Some(None)),
        "hide" if home.is_empty() => (list(&[&rest[..], &["home"]].concat()), Some(Some(now.into()))),
        "hide" => (now.into(), Some(Some(list(&rest)))),
        // only the pages of the list show: without Home in it, it is hidden already
        "showonly" if home.is_empty() => (now.into(), None),
        "showonly" => (list(&rest), None),
        _ => return None,
    })
}

pub const DISPLAY_CLASS: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
/// Compatibility flags and graphics preference of each program (value name: its path).
pub const LAYERS: &str = r"HKCU\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
/// Choices of Windows about games, for all of them.
pub const GAMES_IN_WINDOWS: &str = "DirectXUserGlobalSettings";
pub const GAME_BAR: &str = r"HKCU\Software\Microsoft\GameBar";
pub const GAME_MODE: &str = "AutoGameModeEnabled";
pub const GPU_PREFERENCES: &str = r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences";
pub const PASSWORDLESS: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\PasswordLess\Device";
pub const SERVICES: &str = r"HKLM\SYSTEM\CurrentControlSet\Services";
pub const INTERFACES: &str = r"HKLM\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces";

static CATALOG: LazyLock<Catalog> = LazyLock::new(|| Catalog::parse(include_str!("catalog.json")).expect("the bundled catalogue is valid"));

pub fn catalog() -> &'static Catalog {
    &CATALOG
}

fn data(kind: &str, v: &Value) -> Val {
    let (kind, bytes) = reg::encode(&values::parse_data(kind, v).expect("types are checked by a test"));
    Val::Reg { kind, data: bytes }
}

fn want(key: String, name: &str, kind: &str, v: &Value, usual: Option<Option<&Value>>) -> Want {
    Want { on: Setting::Reg { key, name: name.into() }, to: data(kind, v), usual: usual.map(|u| u.map(|u| data(kind, u))) }
}

fn piece(name: &str, to: &str, usual: Option<&str>) -> Want {
    Want { on: Setting::Piece(name.into()), to: Val::Text(to.into()), usual: usual.map(|u| Some(Val::Text(u.into()))) }
}

impl Catalog {
    pub fn parse(json: &str) -> serde_json::Result<Self> {
        let mut c: Self = serde_json::from_str(json)?;
        // HAGS is one value with two directions: the second one is the same item with the other number
        if let Some(on) = c.get("group:hags") {
            let mut off = on.clone();
            off.id = "group:hags-off".into();
            off.rows[0].3 = "1".into();
            c.items.push(off);
        }
        Ok(c)
    }

    pub fn get(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    /// The operation that shows a tweak in the list, when there is one that does exactly that.
    pub fn shown_as<'a>(&'a self, id: &'a str) -> &'a str {
        self.items.iter().find(|i| i.is_only() == Some(id)).map_or(id, |i| &i.id)
    }

    pub fn listed(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|i| !i.group && self.shown_as(&i.id) == i.id)
    }

    /// Low risk, reversible, no restart: the quick path.
    pub fn recommended(&self) -> Vec<&str> {
        self.items.iter().filter(|i| i.recommended && i.risk == Risk::Safe && !i.security && !i.reboot && !i.group).map(|i| self.shown_as(&i.id)).collect()
    }

    /// Everything the item sets on this PC. Empty: it does not apply here.
    pub fn wants(&self, item: &Item, facts: &Facts, sys: &dyn Sys) -> Vec<Want> {
        if facts.build > 0 && (facts.build < item.min_build || item.max_build > 0 && facts.build > item.max_build) {
            return vec![];
        }
        if matches!((item.dynamic.as_str(), facts.meltdown, facts.battery, facts.standby), ("meltdown", false, ..) | ("battery", _, false, _) | ("standby", .., false)) {
            return vec![];
        }
        let mut out: Vec<Want> = item.uses.iter().filter_map(|u| self.get(u)).flat_map(|u| self.wants(u, facts, sys)).collect();
        out.extend(item.rows.iter().map(|r| want(r.0.clone(), &r.1, &r.2, &r.3, Some(r.4.as_ref()))));
        out.extend(item.pieces.iter().map(|p| piece(&p.0, &p.1, p.2.as_deref())));
        if item.dynamic == "existing" {
            // a key that cannot be opened counts as there: only the administrator can tell
            out.retain(|w| matches!(&w.on, Setting::Reg { key, .. } if sys.key_exists(key).unwrap_or(true)));
        }
        let now = |w: &Want| sys.read(std::slice::from_ref(&w.on)).remove(0).ok().flatten();
        let named = |w: &Want, n: &str| matches!(&w.on, Setting::Reg { name, .. } if name == n);
        let dword = |n: u32| data("REG_DWORD", &n.into());
        if item.dynamic == "kernel" {
            // little memory: what stays in it for good is missed by the game
            const LITTLE: u64 = 15_000_000;
            out.retain(|w| !named(w, "DisablePagingExecutive") || facts.ram_kb == 0 || facts.ram_kb >= LITTLE);
            // 2 leaves the first two choices to Windows, and on a PC it makes the same ones as 0x26: short and variable turns
            for w in out.iter_mut().filter(|w| named(w, "Win32PrioritySeparation") && now(w) == Some(dword(2))) {
                w.to = dword(2);
            }
        }
        if item.dynamic == "telemetry" && !facts.silent {
            // here Windows takes 0 for 1, and DarkOS sets the 1
            for w in out.iter_mut().filter(|w| named(w, "AllowTelemetry") && now(w) == Some(dword(1))) {
                w.to = dword(1);
            }
        }
        if item.dynamic == "settings" {
            for w in &mut out {
                if let Some(Val::Reg { kind: 1 | 2, data: d }) = now(w)
                    && let Some((to, usual)) = without_home(&String::from_utf16_lossy(&crate::engine::wide(&d)))
                {
                    w.to = data("REG_SZ", &to.into());
                    w.usual = usual.map(|u| u.map(|s| data("REG_SZ", &s.into())));
                }
            }
        }
        if item.dynamic == "hotkey" {
            // only the shortcut goes: somebody who uses the feature keeps it on, with its other options
            const SHORTCUT: u32 = 4;
            for w in &mut out {
                if let Ok(Some(Val::Reg { kind: 1 | 2, data: d })) = sys.read(std::slice::from_ref(&w.on)).remove(0)
                    && let Ok(now) = String::from_utf16_lossy(&crate::engine::wide(&d)).parse::<u32>()
                {
                    w.to = data("REG_SZ", &(now & !SHORTCUT).to_string().into());
                    w.usual = Some(Some(data("REG_SZ", &(now | SHORTCUT).to_string().into())));
                }
            }
        }
        if let Some(g) = &item.gpu {
            for (key, _) in facts.gpus.iter().filter(|(_, v)| *v == g.vendor) {
                out.extend(g.values.iter().map(|(n, t, v)| want(key.clone(), n, t, v, Some(None))));
            }
        }
        for (name, start) in &item.services {
            let key = format!(r"{SERVICES}\{name}");
            // never raises a start type, never touches boot drivers (0 and 1), never creates the key of a service that is not there
            let on = Setting::Reg { key: key.clone(), name: "Start".into() };
            if let Ok(Some(Val::Reg { data: b, .. })) = &sys.read(&[on])[0]
                && let Ok(b) = <[u8; 4]>::try_from(&b[..])
                && (2..=*start).contains(&u32::from_le_bytes(b))
            {
                out.push(want(key, "Start", "REG_DWORD", &Value::from(*start), None));
            }
        }
        match item.dynamic.as_str() {
            "svchost" if facts.ram_kb > 0 => {
                let mut w = want(r"HKLM\SYSTEM\CurrentControlSet\Control".into(), "SvcHostSplitThresholdInKB", "REG_DWORD", &facts.ram_kb.min(u32::MAX.into()).into(), Some(Some(&3_670_016.into())));
                // any limit over the memory of the PC does it: DarkOS writes the highest one
                if let Some(Val::Reg { kind: 4, data: d }) = now(&w)
                    && <[u8; 4]>::try_from(&d[..]).is_ok_and(|b| u64::from(u32::from_le_bytes(b)) >= facts.ram_kb)
                {
                    w.to = Val::Reg { kind: 4, data: d };
                }
                out.push(w);
            }
            "nics" => {
                for g in &facts.nics {
                    for n in ["TcpAckFrequency", "TCPNoDelay"] {
                        out.push(want(format!(r"{INTERFACES}\{g}"), n, "REG_DWORD", &1.into(), Some(None)));
                    }
                    out.push(piece(&format!("eee:{g}"), "0", None));
                }
            }
            "windowed" => {
                let on = Setting::Reg { key: GPU_PREFERENCES.into(), name: GAMES_IN_WINDOWS.into() };
                let now = match sys.read(&[on]).remove(0) {
                    Ok(Some(Val::Reg { kind: 1 | 2, data })) => String::from_utf16_lossy(&crate::engine::wide(&data)),
                    _ => String::new(),
                };
                out.push(want(GPU_PREFERENCES.into(), GAMES_IN_WINDOWS, "REG_SZ", &windowed(&now).into(), None));
            }
            "green" => {
                for g in &facts.nics {
                    out.push(piece(&format!("eee:{g}"), "0", None));
                    out.extend(GREEN.map(|w| piece(&format!("nic:{g}:{w}"), "0", None)));
                }
            }
            "cpu" if !facts.plan.is_empty() && !one_die_rests(&facts.cpu) => out.extend(["CPMINCORES", "CPMAXCORES"].map(|s| piece(&format!("cpu:{}:{s}", facts.plan), "100", None))),
            "msi" => out.extend(facts.msi.iter().map(|k| want(k.clone(), "MSISupported", "REG_DWORD", &1.into(), Some(None)))),
            _ => {}
        }
        // two parts of one item may ask for the same thing
        let mut seen = HashSet::new();
        out.retain(|w| seen.insert(w.on.clone()));
        out
    }

    /// Could this catalogue have written the setting? The journal is a file any program of the user can edit, and undoing may run as administrator.
    pub fn may_touch(&self, on: &Setting) -> bool {
        let guid = |s: &str| s.len() == 38 && s.starts_with('{') && s.ends_with('}') && s[1..37].chars().all(|c| c.is_ascii_hexdigit() || c == '-');
        match on {
            Setting::Piece(p) => {
                self.items.iter().any(|i| i.pieces.iter().any(|x| x.0 == *p))
                    || p.strip_prefix("eee:").is_some_and(guid)
                    || p.strip_prefix("nic:").and_then(|r| r.split_once(':')).is_some_and(|(g, w)| guid(g) && GREEN.contains(&w))
                    || p.strip_prefix("dns:").is_some_and(guid)
                    || p.strip_prefix("qos:DarkHub-ULLM-").is_some_and(|h| h.len() == 10 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                    || p.strip_prefix("tcp:").is_some_and(|n| crate::win::TCP.iter().any(|t| t.0 == n))
                    || p.strip_prefix("cpu:").and_then(|r| r.split_once(':')).is_some_and(|(g, s)| guid(&format!("{{{g}}}")) && matches!(s, "CPMINCORES" | "CPMAXCORES"))
            }
            Setting::Reg { key, name } => {
                let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
                let (parent, leaf) = key.rsplit_once('\\').unwrap_or(("", key));
                self.items.iter().any(|i| {
                    i.rows.iter().any(|r| same(&r.0, key) && same(&r.1, name))
                        || i.gpu.as_ref().is_some_and(|g| same(parent, DISPLAY_CLASS) && leaf.len() == 4 && leaf.bytes().all(|b| b.is_ascii_digit()) && g.values.iter().any(|v| same(&v.0, name)))
                        || same(name, "Start") && same(parent, SERVICES) && i.services.iter().any(|s| same(&s.0, leaf))
                }) || self.retired.iter().any(|r| same(&r.0, key) && same(&r.1, name))
                    || same(parent, INTERFACES) && guid(leaf) && matches!(name.as_str(), "TcpAckFrequency" | "TCPNoDelay" | "TcpDelAckTicks")
                    || (same(key, LAYERS) || same(key, GPU_PREFERENCES)) && name.to_lowercase().ends_with(".exe")
                    || same(key, GPU_PREFERENCES) && name == GAMES_IN_WINDOWS
                    || same(key, GAME_BAR) && name == GAME_MODE
                    || same(key, PASSWORDLESS) && name == "DevicePasswordLessBuildVersion"
                    || same(key, r"HKLM\SYSTEM\CurrentControlSet\Control") && name == "SvcHostSplitThresholdInKB"
                    || name == "MSISupported" && key.starts_with(r"HKLM\SYSTEM\CurrentControlSet\Enum\PCI\") && key.ends_with(r"\Device Parameters\Interrupt Management\MessageSignaledInterruptProperties")
            }
        }
    }
}

impl Item {
    fn text(&self, t: &I18n, field: &str, own: &Option<[String; 2]>) -> String {
        if let Some(own) = own {
            return t.tx(&own[0], &own[1]).into();
        }
        let key = format!("optimizer.audit.{}.{}.{field}", if self.id.starts_with("tweak:") { "tweak" } else { "op" }, self.id);
        let s = t.t(&key);
        if s == key { String::new() } else { s.into() }
    }
    pub fn title(&self, t: &I18n) -> String {
        self.text(t, if self.id.starts_with("tweak:") { "title" } else { "name" }, &self.title)
    }
    pub fn desc(&self, t: &I18n) -> String {
        self.text(t, "desc", &self.desc)
    }
    /// Empty when there is nothing special to know.
    pub fn warning(&self, t: &I18n) -> String {
        self.text(t, "warning", &self.warning)
    }
    /// The one tweak it is made of, when it does nothing else.
    pub fn is_only(&self) -> Option<&str> {
        match self.uses.as_slice() {
            [one] if self.rows.is_empty() && self.pieces.is_empty() => Some(one),
            _ => None,
        }
    }
    /// Applying it asks first.
    pub fn asks(&self, t: &I18n) -> bool {
        self.risk == Risk::Advanced || self.security || !self.warning(t).is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    fn root() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
    }

    /// The list of the Electron edition, from its generated map and from its sources: no item may get lost.
    #[test]
    fn has_every_item_of_the_electron_edition() {
        let ids = |s: &str| -> HashSet<String> { regex::Regex::new(r"(?:tweak|group|optimizer):[A-Za-z][A-Za-z0-9]*").unwrap().find_iter(s).map(|m| m.as_str().to_string()).filter(|x| x != "optimizer:revert").collect() };
        let map = ids(&std::fs::read_to_string(root().join("docs/map/CATALOG.md")).unwrap());
        let ours: HashSet<String> = catalog().items.iter().map(|i| i.id.clone()).filter(|i| i != "group:hags-off").collect();
        assert_eq!(map.difference(&ours).collect::<Vec<_>>(), Vec::<&String>::new());
        assert_eq!(ours.len(), 133 + 8, "and the ones that are new here");
        let id = regex::Regex::new(r"\bid: '((?:tweak|group|optimizer):[A-Za-z0-9]+)'").unwrap();
        for f in ["DeepTweaksEngine.js", "MoreTweaks.js", "SystemOptimizerService.js"] {
            let js = std::fs::read_to_string(root().join("electron/services/optimizer").join(f)).unwrap();
            let missing: Vec<_> = id.captures_iter(&js).map(|c| c[1].to_string()).filter(|i| !ours.contains(i)).collect();
            assert!(missing.is_empty(), "{f}: {missing:?}");
        }
    }

    #[test]
    fn is_consistent() {
        let c = catalog();
        for i in &c.items {
            for r in &i.rows {
                assert!(values::split_key(&r.0).is_some_and(|k| values::depth(&k.sub) >= 2) && values::valid_name(&r.1), "{}", i.id);
                assert!(values::parse_data(&r.2, &r.3).is_some());
            }
            assert!(i.uses.iter().chain(&i.conflicts).all(|u| c.get(u).is_some()), "{}", i.id);
            assert!(i.action || i.group || !i.rows.is_empty() || !i.pieces.is_empty() || !i.uses.is_empty() || i.gpu.is_some() || !i.services.is_empty() || !i.dynamic.is_empty(), "{} does nothing", i.id);
            for lang in [Lang::Pt, Lang::En] {
                let t = I18n::new(lang);
                assert!(i.group || !i.title(&t).is_empty() && !i.desc(&t).is_empty(), "{} has no text", i.id);
            }
        }
        assert!(c.profiles.iter().flat_map(|p| &p.items).all(|i| c.get(i).is_some()));
        assert_eq!((c.profiles.len(), c.bloatware.len(), c.features.len(), c.panels.len()), (5, 30, 8, 19));
        assert!(c.recommended().len() > 3 && c.recommended().iter().all(|i| !c.get(i).unwrap().asks(&I18n::new(Lang::En))));
    }

    /// The same text as `with` in the FPS analysis (crates/hardware/src/fps.rs), or the two would take each other for a change by hand.
    #[test]
    fn both_places_write_the_same_about_windowed_games() {
        assert_eq!(windowed("VRROptimizeEnable=0;AutoHDREnable=1;"), "AutoHDREnable=1;SwapEffectUpgradeEnable=1;VRROptimizeEnable=1;");
        assert_eq!(windowed(""), "SwapEffectUpgradeEnable=1;VRROptimizeEnable=1;");
        for on in ["SwapEffectUpgradeEnable=1;VRROptimizeEnable=1;AutoHDREnable=0;", "SwapEffectUpgradeEnable=1;"] {
            assert_eq!(windowed(on), on);
        }
        let Val::Reg { kind, data } = data("REG_SZ", &"a=1;".into()) else { panic!() };
        assert_eq!((kind, data), (1, "a=1;\0".encode_utf16().flat_map(u16::to_le_bytes).collect()));
    }

    #[test]
    fn the_processor_decides_what_is_offered() {
        use crate::engine::tests::Fake;
        let f = Fake::new(26100);
        let wants = |id: &str, facts: &Facts| catalog().wants(catalog().get(id).unwrap(), facts, &f).len();
        let with = |cpu: &str, meltdown| Facts { cpu: cpu.into(), meltdown, ..f.facts.clone() };
        for (cpu, n) in [("AMD Ryzen 9 7950X3D 16-Core Processor", 0), ("AMD Ryzen 9 9955HX3D 16-Core Processor", 0), ("AMD Ryzen 9 9950X 16-Core Processor", 0), ("AMD Ryzen 7 9800X3D 8-Core Processor", 2), ("AMD Ryzen 9 7950X 16-Core Processor", 2)] {
            assert_eq!(wants("optimizer:cpuUnpark", &with(cpu, false)), n, "{cpu}");
        }
        assert_eq!((wants("tweak:cpuMitigations", &with("", false)), wants("tweak:cpuMitigations", &with("", true))), (0, 2));
    }

    /// Windows and DarkOS write some things their own way: the same result is not "off", and applying does not fight it.
    #[test]
    fn the_same_result_written_another_way_counts() {
        use crate::engine::tests::{Dir, Fake};
        use crate::engine::State;
        let dir = Dir::new("another-way");
        let f = Fake::new(26300);
        let number = |n: u32| data("REG_DWORD", &n.into());
        let e = dir.engine(&f);
        let on = |id: &str| e.status_of(id).unwrap().state == State::On;
        const CONTROL: &str = r"HKLM\SYSTEM\CurrentControlSet\Control";
        for (n, is) in [(3_670_016, false), (16_000_000, true), (u32::MAX, true)] {
            f.put(CONTROL, "SvcHostSplitThresholdInKB", number(n));
            assert_eq!(on("tweak:svchostGrouping"), is, "{n}");
        }
        let (telemetry, sqm) = (["HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection", r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\DataCollection"], r"HKLM\SOFTWARE\Policies\Microsoft\SQMClient\Windows");
        f.put(sqm, "CEIPEnable", number(0));
        for (n, is) in [(3, false), (1, true), (0, true)] {
            telemetry.iter().for_each(|k| f.put(k, "AllowTelemetry", number(n)));
            assert_eq!(on("tweak:disableTelemetry"), is, "{n}");
        }
        telemetry.iter().for_each(|k| f.put(k, "AllowTelemetry", number(1)));
        let big = Facts { silent: true, ..f.facts.clone() };
        assert!(catalog().wants(catalog().get("tweak:disableTelemetry").unwrap(), &big, &f).iter().all(|w| w.to == number(0)), "Enterprise goes down to nothing");
        let kernel = |ram_kb| catalog().wants(catalog().get("group:kernelCore").unwrap(), &Facts { ram_kb, ..f.facts.clone() }, &f);
        assert_eq!(kernel(16_000_000).iter().map(|w| w.to.clone()).collect::<Vec<_>>(), [number(0x26), number(1)]);
        f.put(&format!(r"{CONTROL}\PriorityControl"), "Win32PrioritySeparation", number(2));
        assert_eq!(kernel(8_000_000).iter().map(|w| w.to.clone()).collect::<Vec<_>>(), [number(2)], "8 GB");
        let standby = |standby| catalog().wants(catalog().get("tweak:s3Sleep").unwrap(), &Facts { standby, ..f.facts.clone() }, &f).len();
        assert_eq!((standby(false), standby(true)), (0, 1));
    }

    /// Other pages that somebody hid from Settings stay hidden, and come back out of it alone.
    #[test]
    fn hiding_the_home_of_settings_keeps_the_other_pages() {
        use crate::engine::tests::{Dir, Fake};
        for (now, to) in [("hide:about;bluetooth", "hide:about;bluetooth;home"), ("Hide: home ;about", "Hide: home ;about"), ("hide:", "hide:home"), ("showonly:about;home", "showonly:about"), ("showonly:about", "showonly:about")] {
            assert_eq!(without_home(now).unwrap().0, to, "{now}");
        }
        assert!(without_home("nonsense").is_none() && without_home("x:y").is_none());
        let dir = Dir::new("home");
        let f = Fake::new(26100);
        let (key, name, id) = (r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\Explorer", "SettingsPageVisibility", "tweak:hideSettingsHome");
        let look = || crate::engine::Sys::read(&f, &[Setting::Reg { key: key.into(), name: name.into() }]).remove(0).unwrap();
        let text = |s: &str| data("REG_SZ", &s.into());
        let e = dir.engine(&f);
        f.put(key, name, text("hide:about"));
        e.apply(id).unwrap();
        assert_eq!(look(), Some(text("hide:about;home")));
        e.undo(id).unwrap();
        assert_eq!(look(), Some(text("hide:about")));
        // on without a record of DarkHub: back to the default takes out only this page
        f.put(key, name, text("hide:about;home"));
        e.reset(id).unwrap();
        assert_eq!(look(), Some(text("hide:about")));
        f.put(key, name, text("hide:home"));
        e.reset(id).unwrap();
        assert_eq!(look(), None);
    }

    #[test]
    fn a_forged_journal_cannot_reach_other_settings() {
        let reg = |k: &str, n: &str| Setting::Reg { key: k.into(), name: n.into() };
        let c = catalog();
        assert!(!c.may_touch(&reg(r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Run", "x")));
        assert!(!c.may_touch(&reg(r"HKLM\SYSTEM\CurrentControlSet\Services\WinDefend", "Start")));
        assert!(!c.may_touch(&reg(r"HKLM\SYSTEM\CurrentControlSet\Services\Fax", "ImagePath")));
        assert!(c.may_touch(&reg(r"HKLM\SYSTEM\CurrentControlSet\Services\Fax", "Start")));
        assert!(!c.may_touch(&reg(&format!(r"{INTERFACES}\..\x"), "TCPNoDelay")));
        assert!(!c.may_touch(&Setting::Piece("service:EventLog".into())) && c.may_touch(&Setting::Piece("service:WSearch".into())));
        assert!(!c.may_touch(&Setting::Piece("cpu:x:CPMINCORES".into())));
        let nic = |w: &str| Setting::Piece(format!("nic:{{11111111-2222-3333-4444-555555555555}}:{w}"));
        assert!(c.may_touch(&nic("EnableGreenEthernet")) && !c.may_touch(&nic("NetworkAddress")));
    }
}
