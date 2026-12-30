//! Extensions: screens in HTML that run in a frame with no network, no disk and no way to the app but a bridge. Every call
//! of the bridge is checked here against the permissions the user approved by installing.
use super::model::{self, Problem, Risk};
use super::{Hub, Row, State};
use crate::{Say, lock, say};
use dh_core::i18n::Lang;
use dh_core::{sensors, settings, sys};
use regex::Regex;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Inline code only: no network, no remote anything. Sent as a header and repeated in the page.
pub const CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:; font-src data:; media-src data: blob:; connect-src 'none'; frame-src 'none'; worker-src 'none'; form-action 'none'; base-uri 'none'";
const BRIDGE: &str = include_str!("../../../../../electron/services/hub/ext/bridge.js");
const LOOK: &str = include_str!("../../../../../electron/services/hub/ext/base.css");
const MANIFEST: &str = "darkhub-extension.json";
const STORE_MAX: usize = 1 << 20;
/// Between two notifications of one extension: each one stays 8 seconds, with a window and a thread of its own.
const QUIET: Duration = Duration::from_secs(3);

/// Whether an extension may show a notification now. A script in a loop would cover the screen with them.
pub fn may_tell(id: &str, now: Instant) -> bool {
    static LAST: Mutex<BTreeMap<String, Instant>> = Mutex::new(BTreeMap::new());
    let mut l = lock(&LAST);
    let ok = l.get(id).is_none_or(|t| now.saturating_duration_since(*t) >= QUIET);
    if ok {
        l.insert(id.into(), now);
    }
    ok
}

const PERMISSIONS: [(&str, Risk, &str, &str); 9] = [
    ("storage", Risk::Low, "Guardar os próprios dados (só desta extensão)", "Keep its own data (this extension only)"),
    ("hardware", Risk::Low, "Ler dados do PC (CPU, GPU, memória, tipo de máquina)", "Read PC facts (CPU, GPU, memory, kind of machine)"),
    ("sensors", Risk::Low, "Ler sensores ao vivo (temperatura, uso)", "Read live sensors (temperature, load)"),
    ("tweaks.read", Risk::Low, "Ver quais ajustes do DarkHub estão ligados", "See which DarkHub tweaks are on"),
    ("notifications", Risk::Low, "Mostrar notificações do Windows", "Show Windows notifications"),
    ("clipboard", Risk::Low, "Copiar texto para a área de transferência", "Copy text to the clipboard"),
    ("screen", Risk::Low, "Pegar a cor de um ponto da tela quando você clicar (só a cor escolhida chega à extensão)", "Pick the colour of a point on the screen when you click (only the chosen colour reaches the extension)"),
    ("network", Risk::Medium, "Acessar a internet, só nestes endereços", "Use the internet, only these addresses"),
    ("packages", Risk::Medium, "Pedir para instalar pacotes do DarkHub (você aprova cada um)", "Ask to install DarkHub packages (you approve each one)"),
];

macro_rules! shipped {
    ($id:literal: $($f:literal),*) => { (include_str!(concat!("../../../../../docs/hub/extensions/", $id, "/darkhub-extension.json")), &[$(($f, include_str!(concat!("../../../../../docs/hub/extensions/", $id, "/", $f)))),*]) };
}
type Files = &'static [(&'static str, &'static str)];
const SHIPPED: [(&str, Files); 3] = [
    shipped!("omurilomota.test-report": "app.js", "index.html", "style.css", "widget.html"),
    shipped!("pokeralho.conta-gotas": "app.js", "colors.js", "index.html", "style.css", "widget.html", "widget.js"),
    shipped!("pokeralho.painel-termico": "app.js", "index.html", "style.css", "widget.html"),
];
/// The extensions of the repository, for a catalogue that works offline.
pub fn shipped() -> Vec<Value> {
    SHIPPED.iter().map(|(m, files)| {
        let mut p: Value = serde_json::from_str(m).expect("shipped");
        p["files"] = files.iter().map(|(n, s)| (n.to_string(), Value::from(*s))).collect::<Map<_, _>>().into();
        p
    }).collect()
}

#[derive(Serialize, Clone)]
pub struct Finding {
    pub file: String,
    pub line: usize,
    pub high: bool,
    pub pt: &'static str,
    pub en: &'static str,
}
/// Help for whoever reviews: patterns that deserve a look. Blocks nothing by itself.
pub fn scan(pkg: &Value) -> Vec<Finding> {
    static RULES: LazyLock<Vec<(bool, Regex, &str, &str)>> = LazyLock::new(|| {
        [
            (true, r"\beval\s*\(", "usa eval()", "uses eval()"),
            (true, r#"\bnew\s+Function\s*\(|\bFunction\s*\(\s*['"`]"#, "cria código a partir de texto (Function)", "builds code from text (Function)"),
            (false, r#"\bset(?:Timeout|Interval)\s*\(\s*['"`]"#, "timer com código em texto", "timer with code as text"),
            (true, r"\b(?:window\.)?(?:top|parent|opener)\s*\.\s*(?:location|document|darkhub|postMessage)", "tenta falar com a janela do DarkHub fora da ponte", "tries to reach the DarkHub window outside the bridge"),
            (true, r#"(?i)<script[^>]+src\s*=\s*['"]?(?:https?:)?//"#, "tenta carregar script de fora", "tries to load a remote script"),
            (false, r"\b(?:fetch|XMLHttpRequest|WebSocket|EventSource|navigator\.sendBeacon)\b", "rede direta (bloqueada: use darkhub.net.fetch)", "direct network (blocked: use darkhub.net.fetch)"),
            (false, r"\bimport\s*\(", "import dinâmico", "dynamic import"),
            (false, r"\bdocument\.write\s*\(", "usa document.write", "uses document.write"),
            (false, r"[A-Za-z0-9+/]{400}", "bloco grande em base64 (pode esconder código)", "large base64 block (may hide code)"),
            (false, r"(?:\\x[0-9a-fA-F]{2}){20}|(?:\\u[0-9a-fA-F]{4}){20}", "texto escapado longo (ofuscação)", "long escaped text (obfuscation)"),
        ].map(|(h, r, a, b)| (h, Regex::new(r).expect("fixed"), a, b)).into()
    });
    let mut out = vec![];
    for (file, src) in pkg["files"].as_object().into_iter().flatten().filter(|(f, _)| f.ends_with(".js") || f.ends_with(".html")) {
        let src = src.as_str().unwrap_or_default();
        if src.lines().any(|l| l.len() > 1500) {
            out.push(Finding { file: file.clone(), line: 1, high: false, pt: "código minificado ou ofuscado: peça o código-fonte legível", en: "minified or obfuscated code: ask for readable source" });
        }
        for (i, l) in src.lines().enumerate() {
            out.extend(RULES.iter().filter(|r| r.1.is_match(l)).map(|r| Finding { file: file.clone(), line: i + 1, high: r.0, pt: r.2, en: r.3 }));
        }
    }
    out.truncate(200);
    out
}

fn list<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v[k].as_array().into_iter().flatten()
}
fn has(pkg: &Value, perm: &str) -> bool {
    list(pkg, "permissions").any(|p| p == perm)
}

/// The rules the schema cannot express.
pub fn check(pkg: &Value) -> Result<Risk, Vec<Problem>> {
    let mut out = vec![];
    let mut no = |path: String, say: Say| out.push(Problem { path, say });
    let files = pkg["files"].as_object();
    if files.into_iter().flatten().filter_map(|f| f.1.as_str()).map(str::len).sum::<usize>() > model::MAX_EXT {
        no("files".into(), say!("os arquivos passam de 2 MB.", "the files are over 2 MB."));
    }
    for kind in ["pages", "widgets"] {
        let mut ids = std::collections::HashSet::new();
        for (i, p) in list(&pkg["contributes"], kind).enumerate() {
            if !ids.insert(p["id"].to_string()) {
                no(format!("contributes.{kind}.{i}.id"), say!("id repetido: {}", "repeated id: {}", p["id"]));
            }
            if !files.is_some_and(|f| f.contains_key(p["entry"].as_str().unwrap_or_default())) {
                no(format!("contributes.{kind}.{i}.entry"), say!("o arquivo {} não está em files.", "the file {} is not in files.", p["entry"]));
            }
        }
    }
    if has(pkg, "network") != (list(pkg, "network").count() > 0) {
        no("network".into(), say!("a permissão network e a lista de endereços network andam juntas.", "the network permission and the network address list go together."));
    }
    if !out.is_empty() {
        return Err(out);
    }
    let risk = PERMISSIONS.iter().filter(|p| has(pkg, p.0)).map(|p| p.1).max().unwrap_or_default();
    Ok(if scan(pkg).iter().any(|f| f.high) { Risk::High } else { risk })
}

pub fn rows(pkg: &Value, lang: Lang) -> Vec<Row> {
    let tx = |pt: &str, en: &str| if lang == Lang::Pt { pt.to_string() } else { en.to_string() };
    let mut out: Vec<Row> = PERMISSIONS.iter().filter(|p| has(pkg, p.0)).map(|p| Row {
        group: tx("Permissão", "Permission"),
        title: tx(p.2, p.3),
        target: if p.0 == "network" { list(pkg, "network").filter_map(Value::as_str).collect::<Vec<_>>().join(", ") } else { String::new() },
        ..Default::default()
    }).collect();
    for (kind, group) in [("pages", tx("Tela nova", "New screen")), ("widgets", tx("Cartão", "Card"))] {
        out.extend(list(&pkg["contributes"], kind).map(|p| Row { group: group.clone(), title: model::text(&p["title"], lang), ..Default::default() }));
    }
    out
}

/// The page the frame loads: our policy first, then the DarkHub look and the bridge, then the extension with its own
/// scripts and styles put inline.
pub fn page(pkg: &Value, entry: &str, lang: Lang) -> String {
    static TAGS: LazyLock<[Regex; 4]> = LazyLock::new(|| [
        r#"(?is)<script\b([^>]*)\bsrc\s*=\s*["']([^"']+)["']([^>]*)>\s*</script>"#,
        r#"(?i)<link\b[^>]*\brel\s*=\s*["']stylesheet["'][^>]*>"#,
        r#"(?i)href\s*=\s*["']([^"']+)["']"#,
        r"(?i)<!doctype[^>]*>",
    ].map(|r| Regex::new(r).expect("fixed")));
    let quiet = |s: &str| Regex::new(r"(?i)</(script|style)").expect("fixed").replace_all(s, r"<\/$1").into_owned();
    let file = |p: &str| pkg["files"][p].as_str();
    let near = |r: &str| {
        let mut at: Vec<&str> = entry.rsplit_once('/').map_or(vec![], |d| d.0.split('/').collect());
        for p in r.split('/') {
            match p {
                ".." => _ = at.pop(),
                "" | "." => {}
                p => at.push(p),
            }
        }
        file(&at.join("/")).map(&quiet)
    };
    let html = file(entry).unwrap_or_default();
    let html = TAGS[0].replace_all(html, |c: &regex::Captures| near(&c[2]).map_or(String::new(), |s| format!("<script{}{}>{s}</script>", &c[1], &c[3])));
    let html = TAGS[1].replace_all(&html, |c: &regex::Captures| TAGS[2].captures(&c[0]).and_then(|h| near(&h[1])).map_or(String::new(), |s| format!("<style>{s}</style>")));
    let html = TAGS[3].replace(&html, "");
    let l = if lang == Lang::Pt { "pt-BR" } else { "en-US" };
    let me = quiet(&json!({ "id": pkg["id"], "version": pkg["version"], "lang": l, "theme": {} }).to_string());
    format!(r#"<!doctype html><html lang="{l}"><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="{CSP}"><meta name="viewport" content="width=device-width,initial-scale=1"><style>{}</style><script>window.__DARKHUB_EXT__={me};{}</script></head>{html}"#, quiet(LOOK), quiet(BRIDGE))
}

/// Small and stable: numbers or null, never names of programs.
pub fn readings(s: &sensors::Snapshot) -> Value {
    let gpu = s.main_gpu();
    let n = |v: Option<f64>| v.filter(|v| v.is_finite()).map(|v| (v * 10.0).round() / 10.0);
    json!({
        "at": chrono::Utc::now().timestamp_millis(),
        "cpu": { "load": n(s.cpu_load.map(f64::from)), "temp": n(s.cpu_temp.map(f64::from)) },
        "gpu": { "name": gpu.map(|g| g.name.clone()), "load": n(gpu.and_then(|g| g.load).map(f64::from)), "temp": n(gpu.and_then(|g| g.temp).map(f64::from)) },
        "ram": { "load": n(s.ram_pct().map(f64::from)), "totalBytes": s.ram_total, "usedBytes": s.ram_used },
        "net": { "rxBps": s.net_down, "txBps": s.net_up },
        "disk": { "readBps": s.disk_read, "writeBps": s.disk_write, "activity": n(s.disk_activity.map(f64::from)) },
    })
}

/// A folder on a local drive. Touching `\\server\share` would send the credentials of the user to that server.
pub fn local(p: &str) -> bool {
    let b = p.as_bytes();
    p.len() <= 1024 && b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/') && !p.chars().any(char::is_control)
}
/// A folder with the manifest and the sources becomes a package.
pub fn pack(dir: &Path) -> Result<Value, Say> {
    let bom = |b: Vec<u8>| String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').to_string();
    let m = std::fs::read(dir.join(MANIFEST)).map_err(|e| say!("{} não foi lido: {}", "{} could not be read: {}", MANIFEST, e))?;
    let mut pkg: Value = serde_json::from_str(&bom(m)).map_err(|e| say!("JSON inválido em {}: {}", "Invalid JSON in {}: {}", MANIFEST, e))?;
    if !pkg.is_object() {
        return Err(say!("JSON inválido em {}: {}", "Invalid JSON in {}: {}", MANIFEST, "object"));
    }
    let (mut files, mut size, mut todo) = (Map::new(), 0, vec![String::new()]);
    while let Some(rel) = todo.pop() {
        for e in std::fs::read_dir(dir.join(&rel))? {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || ["node_modules", "dist"].contains(&name.as_str()) {
                continue;
            }
            let at = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let kind = e.file_type()?;
            if kind.is_dir() {
                todo.push(at);
            } else if kind.is_file() && at != MANIFEST && at.rsplit_once('.').is_some_and(|x| ["html", "js", "css", "json", "svg", "md", "txt"].contains(&x.1)) {
                size += e.metadata()?.len() as usize;
                if size > model::MAX_EXT || files.len() >= 64 {
                    return Err(say!("a pasta tem mais de 2 MB ou de 64 arquivos.", "the folder has more than 2 MB or 64 files."));
                }
                files.insert(at, bom(std::fs::read(e.path())?).into());
            }
        }
    }
    let o = pkg.as_object_mut().expect("checked");
    o.entry("schemaVersion").or_insert(1.into());
    o.entry("type").or_insert("extension".into());
    o.insert("files".into(), files.into());
    Ok(pkg)
}

impl Hub {
    pub fn store_file(&self, id: &str) -> PathBuf {
        self.dir.join("ext-data").join(format!("{id}.json"))
    }
    pub fn log(&self, id: &str, level: &str, text: &str) {
        let mut l = lock(&self.logs);
        let l = l.entry(id.into()).or_default();
        l.push((["info", "warn", "error"].into_iter().find(|x| *x == level).unwrap_or("log"), text.chars().take(2000).collect()));
        let extra = l.len().saturating_sub(200);
        l.drain(..extra);
    }

    /// One call of the bridge. May take long (a question to the user): never on the thread of the screen.
    pub fn call(&self, id: &str, method: &str, p: &Value) -> Result<Value, String> {
        let pkg = self.record(id).filter(|r| r.is_ext()).ok_or("extensão não instalada")?.pkg;
        let need = match method {
            "storage.get" | "storage.set" | "storage.delete" | "storage.keys" => "storage",
            "hardware.info" => "hardware",
            "sensors.read" => "sensors",
            "tweaks.status" | "tweaks.list" => "tweaks.read",
            "net.fetch" => "network",
            "ui.notify" => "notifications",
            "clipboard.write" => "clipboard",
            "screen.pickColor" => "screen",
            "packages.preview" | "packages.install" | "packages.hubInstall" => "packages",
            "app.info" | "app.openExternal" => "",
            _ => return Err(format!("método desconhecido: {method}")),
        };
        if !need.is_empty() && !has(&pkg, need) {
            return Err(format!("a extensão não pediu a permissão \"{need}\""));
        }
        let lang = crate::lang();
        let say = |s: Say| if lang == Lang::Pt { s.pt } else { s.en };
        let name = model::text(&pkg["name"], lang);
        let str = |k: &str, max: usize| p[k].as_str().map(|s| s.chars().take(max).collect::<String>());
        Ok(match method {
            "app.info" => json!({ "id": id, "version": pkg["version"], "appVersion": super::VERSION, "permissions": pkg["permissions"].as_array().cloned().unwrap_or_default() }),
            "app.openExternal" => {
                let u = url::Url::parse(p["url"].as_str().unwrap_or_default()).ok().filter(|u| u.scheme() == "https").ok_or("só links https")?;
                sys::open_url(u.as_str());
                true.into()
            }
            "storage.get" | "storage.set" | "storage.delete" | "storage.keys" => {
                let _one = lock(&self.store);
                let f = self.store_file(id);
                let mut d: Map<String, Value> = match std::fs::read(&f) {
                    Ok(b) => serde_json::from_slice(&b).unwrap_or_default(),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Map::new(),
                    Err(e) => return Err(e.to_string()),
                };
                if method == "storage.keys" {
                    return Ok(d.keys().cloned().collect::<Vec<_>>().into());
                }
                let k = p["key"].as_str().filter(|k| !k.is_empty() && k.len() <= 200).ok_or("chave inválida")?;
                match method {
                    "storage.get" => return Ok(d.get(k).cloned().unwrap_or_default()),
                    "storage.set" => _ = d.insert(k.into(), p["value"].clone()),
                    _ => _ = d.remove(k),
                }
                let b = serde_json::to_vec(&d).map_err(|e| e.to_string())?;
                if b.len() > STORE_MAX {
                    return Err("armazenamento da extensão cheio (1 MB)".into());
                }
                settings::write_atomic(&f, &b).map_err(|e| e.to_string())?;
                true.into()
            }
            "hardware.info" => json!(super::hardware()),
            "sensors.read" => lock(&self.sensors).clone(),
            "tweaks.status" => (self.engine)().status(true).into_iter().filter(|(i, s)| i.starts_with("tweak:") && !matches!(s.state, State::Unknown(_))).map(|(i, s)| (i, (s.state == State::On).into())).collect::<Map<_, _>>().into(),
            "tweaks.list" => {
                let t = dh_core::i18n::I18n::new(lang);
                let cat = dh_optimizer::catalog::catalog();
                model::BUILTINS.iter().filter(|b| b.1.kind == "tweak").filter_map(|(i, b)| Some(json!({ "id": i, "title": cat.get(i)?.title(&t), "risk": b.risk }))).collect::<Vec<_>>().into()
            }
            "net.fetch" => fetch(&pkg, p)?,
            "ui.notify" => {
                if !may_tell(id, Instant::now()) {
                    return Err("notificações demais: espere alguns segundos".into());
                }
                crate::notify(&str("title", 80).unwrap_or(name), &str("body", 300).unwrap_or_default());
                true.into()
            }
            "clipboard.write" => {
                self.ctx.get().ok_or("sem janela")?.copy_text(str("text", 100_000).unwrap_or_default());
                true.into()
            }
            "screen.pickColor" => match crate::shot::color().map_err(say)? {
                Some((c, x, y)) => json!({ "hex": format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]), "rgb": c, "x": x, "y": y }),
                None => Value::Null,
            },
            "packages.hubInstall" => {
                let d = self.download(p["id"].as_str().unwrap_or_default(), "latest").map_err(say)?;
                match self.asked(&name, &d.pkg, d.official) {
                    Some(no) => no,
                    None => answer(self.install_online(&d), lang),
                }
            }
            _ => {
                let given = match &p["pkg"] {
                    Value::String(s) => model::parse(s).map_err(say)?,
                    v => v.clone(),
                };
                if method == "packages.preview" {
                    return Ok(self.preview_json(&given, false, if p["lang"] == "en-US" { Lang::En } else { Lang::Pt }));
                }
                match self.asked(&name, &given, false) {
                    Some(no) => no,
                    None => answer(self.install(&given, false, Value::Null, false), lang),
                }
            }
        })
    }
    pub fn preview_json(&self, pkg: &Value, official: bool, lang: Lang) -> Value {
        match self.inspect(pkg, official, lang) {
            Ok(p) => json!(p),
            Err(e) => json!({ "ok": false, "errors": e.iter().map(|p| json!({ "path": p.path, "message": if lang == Lang::Pt { &p.say.pt } else { &p.say.en } })).collect::<Vec<_>>() }),
        }
    }
    /// Shows a package to the user. `None`: approved; otherwise the answer for whoever asked.
    pub fn asked(&self, who: &str, pkg: &Value, official: bool) -> Option<Value> {
        let lang = crate::lang();
        let p = match self.inspect(pkg, official, lang) {
            Err(_) => return Some(self.preview_json(pkg, official, lang)),
            Ok(p) => p,
        };
        if pkg["type"] == "extension" {
            return Some(json!({ "ok": false, "error": "extensões só são instaladas pelo próprio usuário" }));
        }
        if let Some(why) = &p.not_for {
            return Some(json!({ "ok": false, "error": format!("Não é para este PC: {why}") }));
        }
        let n = model::text(&pkg["name"], lang);
        let yes = self.ask(who, say!("Instalar {}", "Install {}", n), Some(p));
        (!yes).then(|| json!({ "ok": false, "error": "O usuário não aprovou no DarkHub." }))
    }
}
pub fn answer(r: Result<Say, Say>, lang: Lang) -> Value {
    let of = |s: Say| if lang == Lang::Pt { s.pt } else { s.en };
    match r {
        Ok(m) => json!({ "ok": true, "message": of(m) }),
        Err(e) => json!({ "ok": false, "error": of(e) }),
    }
}

/// HTTPS to the addresses the extension declared, without cookies or redirects, with limits of size and time.
fn fetch(pkg: &Value, p: &Value) -> Result<Value, String> {
    let u = url::Url::parse(p["url"].as_str().unwrap_or_default()).map_err(|_| "URL inválida")?;
    let origin = u.origin().ascii_serialization();
    if u.scheme() != "https" || !list(pkg, "network").any(|o| *o == origin) {
        return Err(format!("{origin} não está na lista \"network\" da extensão"));
    }
    let i = &p["init"];
    let method = i["method"].as_str().unwrap_or("GET").to_uppercase();
    if !["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"].contains(&method.as_str()) {
        return Err("método HTTP não permitido".into());
    }
    let mut b = ureq::http::Request::builder().method(method.as_str()).uri(u.as_str());
    for (k, v) in i["headers"].as_object().into_iter().flatten() {
        if !["cookie", "host", "origin", "referer"].contains(&k.to_lowercase().as_str()) {
            b = b.header(k, v.as_str().map_or(v.to_string(), String::from));
        }
    }
    let body = match &i["body"] {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        v => Some(v.to_string()),
    };
    if body.as_ref().is_some_and(|b| b.len() > 1 << 20) {
        return Err("corpo do pedido grande demais (1 MB)".into());
    }
    let a = crate::api(Duration::from_secs(20));
    let e = |e: ureq::http::Error| e.to_string();
    let mut r = match body {
        Some(s) if method != "GET" && method != "HEAD" => a.run(b.body(s).map_err(e)?),
        Some(_) => return Err("GET e HEAD não levam corpo".into()),
        None => a.run(b.body(()).map_err(e)?),
    }.map_err(|e| e.to_string())?;
    let keep = ["content-type", "etag", "last-modified", "cache-control", "x-ratelimit-remaining"];
    let heads: Map<String, Value> = keep.iter().filter_map(|h| Some((h.to_string(), r.headers().get(*h)?.to_str().ok()?.into()))).collect();
    let status = r.status().as_u16();
    let bytes = r.body_mut().with_config().limit(2 << 20).read_to_vec().map_err(|e| if matches!(e, ureq::Error::BodyExceedsLimit(_)) { "resposta grande demais (2 MB)".into() } else { e.to_string() })?;
    Ok(json!({ "ok": (200..300).contains(&status), "status": status, "headers": heads, "body": String::from_utf8_lossy(&bytes) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(id: &str) -> Value {
        pack(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/hub/extensions").join(id)).unwrap_or_else(|e| panic!("{}", e.en))
    }

    #[test]
    fn extensions_of_the_repository() {
        for id in ["omurilomota.test-report", "pokeralho.conta-gotas", "pokeralho.painel-termico"] {
            let p = repo(id);
            assert!(shipped().iter().any(|s| s["id"] == id && s["files"].as_object().unwrap().len() == p["files"].as_object().unwrap().len()), "{id}: a file is missing in SHIPPED");
            let r = model::check(&p, false).unwrap_or_else(|e| panic!("{id}: {}", model::all(&e).en));
            let n = rows(&p, Lang::En);
            println!("{id} {r:?} {:?} findings {}", n.iter().map(|r| &r.title).collect::<Vec<_>>(), scan(&p).len());
            let entry = p["contributes"]["pages"][0]["entry"].as_str().unwrap();
            let h = page(&p, entry, Lang::Pt);
            assert!(h.find("Content-Security-Policy") < h.find("<script") && !h.contains(" src=\"app.js\"") && !h.contains("rel=\"stylesheet\""), "{id}");
        }
    }

    #[test]
    fn frames_cannot_break_out() {
        let mut p = repo("pokeralho.conta-gotas");
        p["files"]["index.html"] = r#"<!DOCTYPE html><script src="./js/../a.js"></script><script src="https://evil/x.js"></script><link rel="stylesheet" href="../../a.css">"#.into();
        p["files"]["a.js"] = "var x='</script><b>'".into();
        p["files"]["a.css"] = "a{}".into();
        let h = page(&p, "index.html", Lang::En);
        let own = &h[h.find("</head>").unwrap()..];
        assert!(own.contains(r"<script >var x='<\/script><b>'</script>") && !own.contains("evil") && own.contains("<style>a{}</style>"), "{own}");
        assert!(scan(&p).iter().any(|f| f.high) && check(&p).ok() == Some(Risk::High));
        p["network"] = json!(["https://a.com"]);
        assert!(check(&p).is_err());
        assert!(local(r"C:\dev\x") && !local(r"\\srv\x") && !local(r"\\?\C:\x") && !local("x") && !local(r"C:x"));
    }

    #[test]
    fn notifications_come_one_at_a_time() {
        let t = Instant::now();
        let ask = |id: &str, s: u64| may_tell(id, t + Duration::from_secs(s));
        assert_eq!([ask("test.a", 0), ask("test.a", 1), ask("test.b", 1), ask("test.a", 3), ask("test.a", 4)], [true, false, true, true, false]);
    }

    /// Each call needs its permission, and storage stays in its own file.
    #[test]
    fn bridge() {
        let (h, _) = super::super::test_hub("ext");
        let p = repo("pokeralho.conta-gotas"); // screen, clipboard, storage
        let id = "pokeralho.conta-gotas";
        assert!(h.call(id, "app.info", &Value::Null).is_err(), "not installed");
        h.install(&p, false, Value::Null, false).unwrap_or_else(|e| panic!("{}", e.en));
        assert_eq!(h.call(id, "app.info", &Value::Null).unwrap()["id"], id);
        for m in ["sensors.read", "net.fetch", "packages.install", "tweaks.status", "hardware.info", "ui.notify", "fs.read"] {
            assert!(h.call(id, m, &json!({})).is_err(), "{m}");
        }
        assert!(h.call(id, "app.openExternal", &json!({ "url": "file:///c:/windows" })).is_err());
        assert_eq!(h.call(id, "storage.get", &json!({ "key": "a" })).unwrap(), Value::Null);
        h.call(id, "storage.set", &json!({ "key": "a", "value": [1, "é"] })).unwrap();
        assert_eq!(h.call(id, "storage.get", &json!({ "key": "a" })).unwrap(), json!([1, "é"]));
        assert_eq!(h.call(id, "storage.keys", &json!({})).unwrap(), json!(["a"]));
        assert!(h.call(id, "storage.set", &json!({ "key": "b", "value": "x".repeat(STORE_MAX) })).unwrap_err().contains("1 MB"));
        assert_eq!(h.call(id, "storage.keys", &json!({})).unwrap(), json!(["a"]));
        // a new version keeps the data; removing takes it along
        h.install(&p, false, Value::Null, true).unwrap_or_else(|e| panic!("{}", e.en));
        assert!(h.store_file(id).is_file());
        h.uninstall(id).unwrap_or_else(|e| panic!("{}", e.en));
        assert!(!h.store_file(id).is_file());
        let net = json!({ "network": ["https://a.com"] });
        for u in ["http://a.com/", "https://b.com/", "https://a.com.evil/", "https://a.com:444/", "x"] {
            assert!(fetch(&net, &json!({ "url": u })).is_err(), "{u}");
        }
        std::fs::remove_dir_all(&h.dir).unwrap();
    }
}
