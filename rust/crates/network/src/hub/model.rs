//! DarkHub packages: the schema, the security rules, the conditions and what each item does. Nothing here touches the PC.
//! Packages come from strangers: on top of the schema, whatever touches security, start-up or the integrity of Windows is refused.
use crate::{Say, say};
use dh_core::i18n::Lang;
use dh_optimizer::engine::{Setting, Val};
use jsonschema::error::{TypeKind, ValidationErrorKind as K};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::LazyLock;

pub const MAX: usize = 512 * 1024;
pub const MAX_EXT: usize = 2 * 1024 * 1024;
pub static SCHEMA: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("../../../../../electron/services/hub/schema/v1.json")).expect("shipped schema"));

#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Builtin {
    pub kind: String,
    pub risk: Risk,
    pub security_related: bool,
    pub reversible: bool,
    /// "yes", "official" (only signed as official) or "no".
    pub package_use: String,
    pub tweak_ids: Option<Vec<String>>,
}
/// What packages may name: `tweak:x` and `op:x`.
pub static BUILTINS: LazyLock<BTreeMap<String, Builtin>> = LazyLock::new(|| serde_json::from_str(include_str!("../../../../../docs/hub/builtins.json")).expect("shipped list"));
/// The Optimizer item behind a name.
pub fn item_of(id: &str) -> String {
    id.strip_prefix("op:").map_or(id.to_string(), |o| format!("optimizer:{o}"))
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Risk {
    #[default]
    Low,
    Medium,
    High,
}

pub struct Problem {
    pub path: String,
    pub say: Say,
}
fn problem(path: impl Into<String>, say: Say) -> Problem {
    Problem { path: path.into(), say }
}
pub fn all(p: &[Problem]) -> Say {
    let join = |f: fn(&Say) -> &str| p.iter().map(|p| format!("{}: {}", p.path, f(&p.say))).collect::<Vec<_>>().join("\n");
    Say::new(join(|s| &s.pt), join(|s| &s.en))
}

/// Text that is the same in both languages, or one for each.
pub fn text(v: &Value, lang: Lang) -> String {
    let [a, b] = if lang == Lang::Pt { ["pt-BR", "en-US"] } else { ["en-US", "pt-BR"] };
    v.as_str().or(v[a].as_str()).or(v[b].as_str()).unwrap_or_default().to_string()
}

pub fn parse(s: &str) -> Result<Value, Say> {
    let s = s.trim_start_matches('\u{feff}');
    if s.len() > MAX_EXT + 64 * 1024 {
        return Err(say!("Pacote maior que 2 MB.", "Package larger than 2 MB."));
    }
    let v: Value = serde_json::from_str(s).map_err(|e| say!("JSON inválido: {}", "Invalid JSON: {}", e))?;
    if v["type"] != "extension" && s.len() > MAX {
        return Err(say!("Pacote maior que 512 KB.", "Package larger than 512 KB."));
    }
    Ok(v)
}

// ---- schema

fn schema_problems(pkg: &Value) -> Vec<Problem> {
    static V: LazyLock<jsonschema::Validator> = LazyLock::new(|| jsonschema::validator_for(&SCHEMA).expect("shipped schema"));
    let mut out: Vec<Problem> = vec![];
    for e in V.iter_errors(pkg) {
        explain(&e, &mut out);
        if out.len() >= 25 {
            break;
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert((p.path.clone(), p.say.pt.clone())));
    out
}
fn explain(e: &jsonschema::ValidationError, out: &mut Vec<Problem>) {
    // of several forms, the errors of the one that comes closest
    if let K::OneOfNotValid { context } | K::AnyOf { context } = e.kind() {
        let here = e.instance_path().as_str();
        let far = |c: &Vec<jsonschema::ValidationError>| (c.iter().filter(|x| x.instance_path().as_str() == here && matches!(x.kind(), K::Required { .. } | K::Type { .. })).count(), c.len());
        if let Some(c) = context.iter().min_by_key(|c| far(c)).filter(|c| !c.is_empty()) {
            return c.iter().for_each(|x| explain(x, out));
        }
    }
    let kind = |t: &TypeKind| match t {
        TypeKind::Single(t) => t.to_string(),
        TypeKind::Multiple(t) => t.iter().map(|t| t.to_string()).collect::<Vec<_>>().join("/"),
    };
    let s = match e.kind() {
        K::AdditionalProperties { unexpected } => say!("campo não permitido: {}", "field not allowed: {}", unexpected.join(", ")),
        K::Enum { options } => say!("o valor deve ser um de {}", "the value must be one of {}", options),
        K::Required { property } => say!("falta o campo {}", "the field {} is missing", property),
        K::Pattern { .. } => say!("formato inválido", "invalid format"),
        K::Type { kind: k } => say!("tipo errado: esperado {}", "wrong type: expected {}", kind(k)),
        K::MinLength { limit } => say!("texto curto demais (mínimo {} caracteres)", "text too short (at least {} characters)", limit),
        K::MaxLength { limit } => say!("texto longo demais (máximo {} caracteres)", "text too long (at most {} characters)", limit),
        K::Minimum { limit } => say!("valor menor que {}", "value below {}", limit),
        K::Maximum { limit } => say!("valor maior que {}", "value above {}", limit),
        K::MinItems { limit } => say!("precisa de pelo menos {} item(ns)", "needs at least {} item(s)", limit),
        K::MaxItems { limit } => say!("no máximo {} itens", "at most {} items", limit),
        K::Constant { expected_value } => say!("deve ser {}", "must be {}", expected_value),
        _ => say!("não segue o formato dos pacotes", "does not follow the package format"),
    };
    let p = e.instance_path().as_str().trim_start_matches('/').replace('/', ".");
    out.push(problem(if p.is_empty() { "package".into() } else { p }, s));
}

// ---- security rules

const STARTUP: (&str, &str) = ("programas que iniciam com o Windows", "programs that start with Windows");
const DLLS: (&str, &str) = ("carregamento de DLLs", "loading of DLLs");
const CERT: (&str, &str) = ("certificados", "certificates");
const CLASSES: (&str, &str) = ("associações de arquivos e extensões do Explorer", "file types and Explorer extensions");
/// Registry areas no community package may write, below `HKLM\` or `HKCU\` ("*": both).
const AREAS: &[(&str, &str, (&str, &str))] = &[
    ("hklm", r"software\policies\microsoft\windows defender", ("Microsoft Defender", "Microsoft Defender")),
    ("hklm", r"software\microsoft\windows defender", ("Microsoft Defender", "Microsoft Defender")),
    ("hklm", r"software\policies\microsoft\windows advanced threat protection", ("Microsoft Defender", "Microsoft Defender")),
    ("hklm", r"system\currentcontrolset\control\deviceguard", ("isolamento de núcleo (VBS/HVCI)", "core isolation (VBS/HVCI)")),
    ("hklm", r"system\currentcontrolset\control\lsa", ("proteção de credenciais (LSA)", "credential protection (LSA)")),
    ("hklm", r"system\currentcontrolset\control\securityproviders", ("provedores de segurança", "security providers")),
    ("hklm", r"system\currentcontrolset\control\networkprovider", ("provedores de rede (credenciais)", "network providers (credentials)")),
    ("hklm", r"software\microsoft\windows\currentversion\policies\system", ("Controle de Conta de Usuário (UAC)", "User Account Control (UAC)")),
    ("hklm", r"software\policies\microsoft\windowsfirewall", ("Firewall do Windows", "Windows Firewall")),
    ("hklm", r"software\policies\microsoft\windows\windowsupdate", ("Windows Update", "Windows Update")),
    ("hklm", r"software\microsoft\windowsupdate", ("Windows Update", "Windows Update")),
    ("hklm", r"software\microsoft\windows nt\currentversion\image file execution options", ("execução de programas (IFEO)", "running programs (IFEO)")),
    ("hklm", r"software\microsoft\windows nt\currentversion\silentprocessexit", ("execução de programas (SilentProcessExit)", "running programs (SilentProcessExit)")),
    ("hklm", r"software\microsoft\windows nt\currentversion\aedebug", ("depurador automático (AeDebug)", "automatic debugger (AeDebug)")),
    ("*", r"software\microsoft\windows nt\currentversion\winlogon", ("inicialização da sessão (Winlogon)", "session start (Winlogon)")),
    ("*", r"software\microsoft\windows nt\currentversion\windows", ("programas e DLLs carregados no logon", "programs and DLLs loaded at sign-in")),
    ("*", r"software\microsoft\windows nt\currentversion\drivers32", DLLS),
    ("*", r"software\microsoft\windows\currentversion\run", STARTUP),
    ("*", r"software\microsoft\windows\currentversion\runonce", STARTUP),
    ("*", r"software\microsoft\windows\currentversion\runonceex", STARTUP),
    ("*", r"software\microsoft\windows\currentversion\runservices", STARTUP),
    ("*", r"software\microsoft\windows\currentversion\runservicesonce", STARTUP),
    ("*", r"software\microsoft\windows\currentversion\policies\explorer\run", STARTUP),
    ("*", r"software\microsoft\active setup\installed components", STARTUP),
    ("*", r"software\microsoft\windows\currentversion\explorer\shell folders", ("pastas do sistema (Inicializar)", "system folders (Startup)")),
    ("*", r"software\microsoft\windows\currentversion\explorer\user shell folders", ("pastas do sistema (Inicializar)", "system folders (Startup)")),
    ("*", r"software\microsoft\windows\currentversion\app paths", ("caminhos de programas (App Paths)", "program paths (App Paths)")),
    ("*", r"software\microsoft\command processor", ("o Prompt de Comando (AutoRun)", "the Command Prompt (AutoRun)")),
    ("*", r"software\classes", CLASSES),
    ("*", r"software\microsoft\systemcertificates", CERT),
    ("*", r"software\policies\microsoft\systemcertificates", CERT),
    ("hklm", r"software\microsoft\cryptography", ("criptografia do sistema", "system cryptography")),
    ("hklm", r"software\microsoft\netsh", DLLS),
    ("hklm", r"system\currentcontrolset\services", ("serviços (use um item \"service\")", "services (use a \"service\" item)")),
    // Session Manager keeps legitimate tuning (Memory Management, kernel): only what loads code is refused
    ("hklm", r"system\currentcontrolset\control\session manager\knowndlls", DLLS),
    ("hklm", r"system\currentcontrolset\control\session manager\appcertdlls", DLLS),
    ("hklm", r"system\currentcontrolset\control\session manager\environment", ("variáveis de ambiente (PATH)", "environment variables (PATH)")),
    ("hkcu", "environment", ("variáveis de ambiente (PATH)", "environment variables (PATH)")),
    ("hklm", r"system\currentcontrolset\control\print\monitors", DLLS),
    ("hklm", r"system\currentcontrolset\control\print\providers", DLLS),
];
/// Values that name a program or DLL Windows runs, or switch a protection off, wherever the key is.
const NAMES: &[&str] = &[
    "enablesmartscreen", "shellsmartscreenlevel", "smartscreenenabled", "enablelua", "consentpromptbehavioradmin", "bootexecute", "setupexecute", "execute",
    "pendingfilerenameoperations", "pendingfilerenameoperations2", "safedllsearchmode", "cwdillegalindllsearch", "imagepath", "servicedll", "debugger", "autorun",
    "shell", "userinit", "load", "stubpath", "appinit_dlls",
];
/// Security, updates and what Windows needs to start or to be managed.
const SERVICES: &[&str] = &[
    "windefend", "wdnissvc", "wdnisdrv", "wdfilter", "wdboot", "sense", "securityhealthservice", "wscsvc", "mpssvc", "bfe", "wuauserv", "usosvc", "waasmedicsvc",
    "trustedinstaller", "appidsvc", "cryptsvc", "eventlog", "rpcss", "rpceptmapper", "dcomlaunch", "lsm", "samss", "winmgmt", "gpsvc", "schedule", "profsvc", "power",
    "plugplay", "dhcp", "dnscache", "nsi", "brokerinfrastructure", "systemeventsbroker", "coremessagingregistrar", "staterepository", "msiserver", "vaultsvc", "keyiso",
    "netlogon", "lanmanworkstation", "mpsdrv", "wlansvc", "audiosrv", "audioendpointbuilder", "netprofm", "nlasvc", "smphost",
];
const TASKS: &[&str] = &["windows defender", "windowsupdate", "updateorchestrator", "waasmedic", "exploitguard"];

/// The form the list is written in. Windows reaches the same key by other names: ControlSet001 is behind CurrentControlSet,
/// and WOW6432Node is the 32-bit view of the same place.
pub fn canon(p: &str) -> String {
    let p = p.to_lowercase();
    let mut parts: Vec<&str> = p.split(['\\', '/']).map(str::trim).filter(|s| !s.is_empty()).collect();
    if parts.first() == Some(&"hklm") && parts.get(1) == Some(&"system") && parts.get(2).is_some_and(|s| s.strip_prefix("controlset").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))) {
        parts[2] = "currentcontrolset";
    }
    if parts.get(1) == Some(&"software") {
        let at = if parts.get(2) == Some(&"classes") { 3 } else { 2 };
        if parts.get(at) == Some(&"wow6432node") {
            parts.remove(at);
        }
    }
    parts.join("\\")
}
fn under(p: &str, area: &str) -> bool {
    p.strip_prefix(area).is_some_and(|r| r.is_empty() || r.starts_with('\\'))
}
fn area(path: &str, whole: bool) -> Option<Say> {
    let p = canon(path);
    AREAS.iter().find_map(|(hive, a, what)| {
        let hit = ["hklm", "hkcu"].iter().filter(|h| *hive == "*" || hive == *h).any(|h| {
            let a = format!("{h}\\{a}");
            // deleting a key takes everything below it along
            under(&p, &a) || whole && under(&a, &p)
        });
        hit.then(|| Say::new(what.0, what.1))
    })
}

/// Schema and rules. `official`: signed as official by the Hub.
pub fn check(pkg: &Value, official: bool) -> Result<Risk, Vec<Problem>> {
    let mut out = schema_problems(pkg);
    if !out.is_empty() {
        return Err(out);
    }
    if pkg["type"] == "extension" {
        return super::ext::check(pkg);
    }
    let mut risk = Risk::Low;
    let mut off = 0;
    for (i, it) in pkg["items"].as_array().into_iter().flatten().enumerate() {
        let at = format!("items.{i}");
        let mut no = |s: Say| out.push(problem(&at, s));
        let named = it["use"].as_str().or(it["op"].as_str());
        if let Some(full) = named {
            let id = full.strip_prefix("darkhub:").unwrap_or(full);
            match BUILTINS.get(id).filter(|b| (b.kind == "op") == it["op"].is_string()) {
                None => no(say!("ajuste do DarkHub desconhecido: {}", "unknown DarkHub tweak: {}", full)),
                Some(b) if b.package_use == "no" => no(say!("{} não pode estar em pacotes: muda o sistema sem ter como desfazer.", "{} cannot be in packages: it changes the system with no way back.", full)),
                Some(b) if !official && (b.security_related || b.package_use == "official") => no(say!("{} só pode estar em pacotes oficiais.", "{} can only be in official packages.", full)),
                Some(b) => risk = risk.max(b.risk),
            }
        }
        if let Some(r) = it.get("registry") {
            let (path, whole) = (r["path"].as_str().unwrap_or_default(), r["deleteKey"] == true);
            risk = risk.max(if whole { Risk::High } else if canon(path).starts_with("hklm") { Risk::Medium } else { Risk::Low });
            if !official {
                if let Some(a) = area(path, whole) {
                    no(Say::new(format!("pacotes não podem alterar {}: {path}", a.pt), format!("packages cannot change {}: {path}", a.en)));
                }
                if r["name"].as_str().is_some_and(|n| NAMES.contains(&n.to_lowercase().as_str())) {
                    no(say!("pacotes não podem alterar o valor {}.", "packages cannot change the value {}.", r["name"]));
                }
            }
            if canon(path).split('\\').count() < 3 {
                no(say!("o caminho {} é amplo demais", "the path {} is too broad", path));
            }
            if r["type"].is_string()
                && let Err(e) = value(r)
            {
                no(e);
            }
        }
        if let Some(s) = it.get("service") {
            risk = risk.max(Risk::Medium);
            off += usize::from(s["startType"] == "disabled");
            let name = s["name"].as_str().unwrap_or_default();
            if !official && SERVICES.contains(&name.to_lowercase().as_str()) {
                no(say!("o serviço {} é essencial ou de segurança e não pode ser alterado por pacotes.", "the service {} is essential or for security and packages cannot change it.", name));
            }
        }
        if let Some(t) = it.get("task") {
            risk = risk.max(Risk::Medium);
            let p = t["path"].as_str().unwrap_or_default().to_lowercase();
            if p.contains('/') || p.split('\\').any(|s| s == "." || s == "..") {
                no(say!("caminho de tarefa inválido", "invalid task path"));
            }
            if !official && TASKS.iter().any(|f| p.starts_with(&format!(r"\microsoft\windows\{f}\"))) {
                no(say!("tarefas de {} são de segurança ou atualização e não podem ser alteradas.", "tasks of {} are for security or updates and cannot be changed.", p));
            }
        }
    }
    if off >= 5 {
        risk = Risk::High;
    }
    if out.is_empty() { Ok(risk) } else { Err(out) }
}

// ---- conditions

#[derive(Serialize, Clone, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub os_build: u32,
    pub cpu_vendor: Option<&'static str>,
    pub gpu_vendors: Vec<&'static str>,
    pub gpu_names: Vec<String>,
    pub gpu_dedicated: bool,
    pub chassis: &'static str,
    pub ram_gb: u64,
    pub net_wired: bool,
    pub darkos: bool,
}

/// The first condition this PC does not meet, as the package writes it.
pub fn mismatch(cond: &Value, hw: &Hardware) -> Option<String> {
    let num = |v: f64, m: &Value| {
        let at = |k: &str, f: fn(&f64, &f64) -> bool| m[k].as_f64().is_none_or(|x| f(&v, &x));
        match m {
            Value::Number(n) => n.as_f64() == Some(v),
            Value::Array(a) => a.iter().any(|x| x.as_f64() == Some(v)),
            _ => at("gte", f64::ge) && at("lte", f64::le) && at("gt", f64::gt) && at("lt", f64::lt),
        }
    };
    let any = |have: &[&str], m: &Value| have.iter().any(|h| m == h || m.as_array().is_some_and(|a| a.iter().any(|x| x == h)));
    cond.as_object()?.iter().find(|(k, m)| {
        !match k.as_str() {
            "os.build" => num(hw.os_build.into(), m),
            "cpu.vendor" => any(hw.cpu_vendor.as_slice(), m),
            "gpu.vendor" => any(&hw.gpu_vendors, m),
            "gpu.dedicated" => *m == &json!(hw.gpu_dedicated),
            "chassis" => any(&[hw.chassis], m),
            "ram.gb" => num(hw.ram_gb as f64, m),
            "net.wired" => *m == &json!(hw.net_wired),
            "darkos" => *m == &json!(hw.darkos),
            _ => false,
        }
    }).map(|(k, m)| format!("{k} {m}"))
}

/// The version the package asks for, when this DarkHub is older.
pub fn too_old(pkg: &Value, app: &str) -> Option<String> {
    let need = pkg["minApp"].as_str()?;
    (order(need, app) == std::cmp::Ordering::Greater).then(|| need.to_string())
}
/// Semantic versions; a pre-release comes before its release.
pub fn order(a: &str, b: &str) -> std::cmp::Ordering {
    let p = |v: &str| {
        let v = v.split('+').next().unwrap_or_default();
        let (core, pre) = v.split_once('-').unwrap_or((v, ""));
        let mut n = core.split('.').map(|x| x.parse::<u64>().unwrap_or(0));
        (std::array::from_fn::<_, 3, _>(|_| n.next().unwrap_or(0)), pre.is_empty(), pre.to_string())
    };
    p(a).cmp(&p(b))
}

// ---- what an item does

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// An Optimizer item, with its own undo.
    Item(String),
    /// Runs once and leaves nothing to undo.
    Once(String),
    /// A registry value, a service or a task. `None` deletes the value.
    Set { on: Setting, to: Option<Val>, stop: bool },
    /// Deletes the key with everything below it.
    Tree(String),
}

fn sz(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}
fn value(r: &Value) -> Result<Val, Say> {
    let (v, ty) = (&r["value"], r["type"].as_str().unwrap_or_default());
    let bad = |pt: &str, en: &str| Say::new(format!("{ty} precisa de {pt}"), format!("{ty} needs {en}"));
    let number = || v.as_u64().ok_or_else(|| bad("um número", "a number"));
    let string = || v.as_str().ok_or_else(|| bad("um texto", "a text"));
    let (kind, data) = match ty {
        "dword" => (4, u32::try_from(number()?).map_err(|_| say!("dword vai até 4294967295.", "dword goes up to 4294967295."))?.to_le_bytes().to_vec()),
        "qword" => (11, number()?.to_le_bytes().to_vec()),
        "string" => (1, sz(string()?)),
        "expandString" => (2, sz(string()?)),
        "multiString" => {
            let a = v.as_array().ok_or_else(|| bad("uma lista de textos", "a list of texts"))?;
            (7, a.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()).flat_map(sz).chain([0, 0]).collect())
        }
        "binary" => {
            let s = string()?;
            let hex = || (s.len() % 2 == 0 && s.is_ascii()).then(|| (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect::<Option<Vec<u8>>>())?;
            (3, hex().ok_or_else(|| bad("hexadecimal, como 00ff10", "hexadecimal, such as 00ff10"))?)
        }
        _ => return Err(say!("tipo de registro desconhecido", "unknown registry type")),
    };
    Ok(Val::Reg { kind, data })
}
/// A value as people read it.
pub fn show(v: &Val) -> String {
    let Val::Reg { kind, data } = v else {
        let Val::Text(s) = v else { unreachable!() };
        return s.clone();
    };
    let wide = |b: &[u8]| String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>());
    match (kind, data.len()) {
        (4, 4) => u32::from_le_bytes(data[..].try_into().expect("4 bytes")).to_string(),
        (11, 8) => u64::from_le_bytes(data[..].try_into().expect("8 bytes")).to_string(),
        (1 | 2, _) => wide(data).trim_end_matches('\0').into(),
        (7, _) => wide(data).trim_end_matches('\0').replace('\0', " | "),
        _ => {
            let h: String = data.iter().take(32).map(|b| format!("{b:02x}")).collect();
            if data.len() > 32 { h + "…" } else { h }
        }
    }
}

/// The package was checked before.
pub fn step(it: &Value) -> Step {
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    if let Some(full) = it["use"].as_str().or(it["op"].as_str()) {
        let id = full.strip_prefix("darkhub:").unwrap_or(full);
        let once = BUILTINS.get(id).is_some_and(|b| b.kind == "op" && !b.reversible);
        return if once { Step::Once(item_of(id)) } else { Step::Item(item_of(id)) };
    }
    if let Some(r) = it.get("registry") {
        if r["deleteKey"] == true {
            return Step::Tree(s(&r["path"]));
        }
        return Step::Set { on: Setting::Reg { key: s(&r["path"]), name: s(&r["name"]) }, to: value(r).ok().filter(|_| r["delete"] != true), stop: false };
    }
    if let Some(x) = it.get("service") {
        let to = match x["startType"].as_str() {
            Some("automatic") => "2|0",
            Some("automaticDelayed") => "2|1",
            Some("manual") => "3|0",
            _ => "4|0",
        };
        // a disabled service that stays running would only change at the next start
        return Step::Set { on: Setting::Piece(format!("service:{}", s(&x["name"]))), to: Some(Val::Text(to.into())), stop: x["stop"] == true || to == "4|0" };
    }
    let t = &it["task"];
    Step::Set { on: Setting::Piece(format!("task:{}{}", s(&t["path"]), s(&t["name"]))), to: Some(Val::Text(if t["state"] == "enabled" { "on" } else { "off" }.into())), stop: false }
}

/// Start type (or task state) in words.
pub fn state_words(v: &str) -> Say {
    match v.split('|').take(2).collect::<Vec<_>>()[..] {
        ["2", "1"] => say!("automático (atrasado)", "automatic (delayed)"),
        ["2", _] => say!("automático", "automatic"),
        ["3", _] => say!("manual", "manual"),
        ["4", _] => say!("desativado", "disabled"),
        ["on"] => say!("habilitada", "enabled"),
        ["off"] => say!("desabilitada", "disabled"),
        _ => v.to_string().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn pkg(items: Value) -> Value {
        json!({ "schemaVersion": 1, "type": "module", "id": "eu.teste", "version": "1.0.0", "name": "Teste", "author": { "github": "eu" }, "items": items })
    }
    fn reg(path: &str, name: &str) -> Value {
        json!({ "registry": { "path": path, "name": name, "type": "dword", "value": 1 } })
    }
    fn refused(items: Value) -> bool {
        check(&pkg(items), false).is_err()
    }

    #[test]
    fn schema_messages() {
        let e = |v: Value| all(&check(&v, false).unwrap_err());
        assert_eq!(e(pkg(json!([{ "service": { "name": "Fax", "startType": "never" } }]))).en, r#"items.0.service.startType: the value must be one of ["automatic","automaticDelayed","manual","disabled"]"#);
        let mut p = pkg(json!([reg(r"HKCU\Software\X", "a")]));
        p["run"] = "cmd".into();
        assert!(e(p).pt.contains("campo não permitido: run"), "scripts have no place in a package");
        assert!(e(pkg(json!([]))).pt.contains("items: precisa de pelo menos 1"));
        assert!(parse(&" ".repeat(3_000_000)).is_err() && parse("{").unwrap_err().pt.starts_with("JSON inválido"));
    }

    #[test]
    fn what_no_package_may_touch() {
        for p in [
            r"HKLM\SOFTWARE\Policies\Microsoft\Windows Defender\X", r"HKLM\SYSTEM\ControlSet001\Control\Lsa", r"HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", r"HKCU\Software\Classes\CLSID\x", r"HKCU\Environment", r"HKLM\SYSTEM\CurrentControlSet\Services\WinDefend",
            r"HKLM\SOFTWARE\Microsoft\\Windows Defender",
        ] {
            assert!(refused(json!([reg(p, "a")])), "{p}");
        }
        // the parent of a protected area, with everything in it: the Electron edition let this one through
        for p in [r"HKLM\SOFTWARE\Policies\Microsoft", r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", r"HKCU\Software"] {
            assert!(refused(json!([{ "registry": { "path": p, "deleteKey": true } }])), "{p}");
        }
        assert!(refused(json!([reg(r"HKCU\Software\X", "Debugger")])) && refused(json!([{ "service": { "name": "WinDefend", "startType": "manual" } }])));
        assert!(refused(json!([{ "task": { "path": r"\Microsoft\Windows\UpdateOrchestrator\", "name": "x", "state": "disabled" } }])));
        assert!(refused(json!([{ "use": "darkhub:tweak:disableVBS" }])) && refused(json!([{ "op": "darkhub:op:deepCleanOneDrive" }])) && refused(json!([{ "use": "darkhub:tweak:nope" }])));
        assert_eq!(check(&pkg(json!([reg(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Runner", "a")])), false).ok(), Some(Risk::Low));
        assert_eq!(check(&pkg(json!([reg(r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management", "a")])), false).ok(), Some(Risk::Medium));
        assert!(check(&pkg(json!([{ "use": "darkhub:tweak:disableVBS" }])), true).is_ok());
    }

    /// Every name a package may use has an item in the Optimizer, and the packages that ship are good.
    #[test]
    fn shipped_lists() {
        let cat = dh_optimizer::catalog::catalog();
        for (id, b) in BUILTINS.iter().filter(|x| x.1.package_use != "no") {
            assert!(cat.get(&item_of(id)).is_some(), "{id}");
            assert!(b.kind == "tweak" || !b.package_use.is_empty(), "{id}");
        }
        for (_, text) in super::super::SHIPPED {
            let p = parse(text).unwrap();
            assert!(check(&p, false).is_ok(), "{}", all(&check(&p, false).err().unwrap()).en);
        }
    }

    #[test]
    fn values_and_conditions() {
        let v = |ty: &str, v: Value| value(&json!({ "type": ty, "value": v }));
        assert_eq!(show(&v("dword", json!(7)).unwrap()), "7");
        assert_eq!(show(&v("multiString", json!(["a|b", "c"])).unwrap()), "a|b | c");
        assert_eq!(v("binary", json!("00ff")).unwrap(), Val::Reg { kind: 3, data: vec![0, 255] });
        assert!(v("dword", json!(4294967296u64)).is_err() && v("binary", json!("0")).is_err() && v("string", json!(1)).is_err() && v("binary", json!("é0")).is_err());
        let hw = Hardware { os_build: 26100, cpu_vendor: Some("amd"), gpu_vendors: vec!["amd", "nvidia"], gpu_dedicated: true, chassis: "desktop", ram_gb: 32, ..Default::default() };
        assert_eq!(mismatch(&json!({ "os.build": { "gte": 22000 }, "gpu.vendor": ["nvidia"], "ram.gb": 32, "chassis": "desktop" }), &hw), None);
        assert_eq!(mismatch(&json!({ "ram.gb": { "lt": 32 } }), &hw).unwrap(), r#"ram.gb {"lt":32}"#);
        assert_eq!(mismatch(&Value::Null, &hw), None);
        use std::cmp::Ordering::*;
        assert_eq!((order("1.10.0", "1.9.9"), order("1.0.0-beta", "1.0.0"), order("2.0.0", "2.0.0")), (Greater, Less, Equal));
    }
}
#[cfg(test)]
pub use tests::pkg as test_pkg;
