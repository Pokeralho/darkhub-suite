//! The server for AI assistants (Model Context Protocol over HTTP, plain JSON answers). Off by default, only on
//! 127.0.0.1, with a token, never for web pages. Whatever changes the PC waits for a yes in the DarkHub window.
use super::ext::{answer, local, pack};
use super::{Hub, Preview, model};
use crate::{Say, lock, say};
use base64::Engine as _;
use dh_core::i18n::{I18n, Lang};
use dh_core::settings;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

const PORT: u64 = 47615;
const PROTOCOLS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
static TOOLS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("mcp_tools.json")).expect("shipped list"));

pub struct Mcp {
    hub: Arc<Hub>,
    file: PathBuf,
    /// Port and token; the token is read on every request, so a new one counts at once.
    pub on: Mutex<Option<(u16, Arc<AtomicBool>)>>,
    token: Mutex<String>,
    pub error: Mutex<Option<Say>>,
    /// Session and name of the assistants that said hello.
    clients: Mutex<Vec<(String, String)>>,
    busy: AtomicUsize,
}

fn random() -> String {
    let mut b = [0; 24];
    getrandom::fill(&mut b).expect("Windows random numbers");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b)
}

impl Mcp {
    pub fn new(hub: Arc<Hub>, file: PathBuf) -> Arc<Self> {
        let me = Arc::new(Self { hub, file, on: Mutex::default(), token: Mutex::default(), error: Mutex::default(), clients: Mutex::default(), busy: AtomicUsize::new(0) });
        let c = me.config();
        *lock(&me.token) = c["token"].as_str().map_or_else(random, String::from);
        if c["enabled"] == true {
            me.start();
        }
        me
    }
    fn config(&self) -> Value {
        std::fs::read(&self.file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn url(&self) -> String {
        let p = lock(&self.on).as_ref().map(|o| o.0.into()).or_else(|| self.config()["port"].as_u64()).unwrap_or(PORT);
        format!("http://127.0.0.1:{p}/mcp")
    }
    pub fn token(&self) -> String {
        lock(&self.token).clone()
    }
    pub fn file(&self) -> String {
        self.file.display().to_string()
    }
    /// The bridge for Claude Desktop reads this file on every message.
    fn write(&self, enabled: bool) -> Result<(), Say> {
        let port = self.config()["port"].as_u64().unwrap_or(PORT);
        let c = json!({ "enabled": enabled, "port": port, "token": self.token(), "url": self.url() });
        settings::write_atomic(&self.file, &serde_json::to_vec_pretty(&c).expect("plain data")).map_err(Say::from)
    }
    pub fn set(self: &Arc<Self>, on: bool) {
        if on {
            self.start();
        } else if let Some((port, stop)) = lock(&self.on).take() {
            stop.store(true, Relaxed);
            _ = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(1)); // wakes the listener
        }
        if let Err(e) = self.write(on) {
            *lock(&self.error) = Some(e);
        }
    }
    pub fn renew(&self) {
        *lock(&self.token) = random();
        let on = lock(&self.on).is_some();
        if let Err(e) = self.write(on) {
            *lock(&self.error) = Some(e);
        }
    }
    fn start(self: &Arc<Self>) {
        if lock(&self.on).is_some() {
            return;
        }
        *lock(&self.error) = None;
        let port = self.config()["port"].as_u64().unwrap_or(PORT) as u16;
        let l = match TcpListener::bind(("127.0.0.1", port)) {
            Ok(l) => l,
            Err(e) => {
                *lock(&self.error) = Some(say!("Não foi possível abrir a porta {}: {}", "Could not open port {}: {}", port, e));
                return;
            }
        };
        let stop = Arc::new(AtomicBool::new(false));
        *lock(&self.on) = Some((l.local_addr().map_or(port, |a| a.port()), stop.clone()));
        let me = self.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                if stop.load(Relaxed) {
                    return;
                }
                if me.busy.fetch_add(1, Relaxed) >= 16 {
                    me.busy.fetch_sub(1, Relaxed);
                    continue;
                }
                let me = me.clone();
                std::thread::spawn(move || {
                    _ = me.serve(&c); // the assistant hung up
                    me.busy.fetch_sub(1, Relaxed);
                });
            }
        });
    }

    fn serve(&self, c: &TcpStream) -> std::io::Result<()> {
        c.set_read_timeout(Some(Duration::from_secs(20)))?;
        let mut r = BufReader::new(c);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            let mut line = vec![];
            r.by_ref().take(16 << 10).read_until(b'\n', &mut line)?;
            head += &String::from_utf8_lossy(&line);
            if line.is_empty() || head.len() > 32 << 10 {
                return Ok(());
            }
        }
        let field = |n: &str| head.lines().skip(1).filter_map(|l| l.split_once(':')).find(|h| h.0.trim().eq_ignore_ascii_case(n)).map_or("", |h| h.1.trim());
        let mut first = head.split(' ');
        let (method, path) = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
        let host = field("host").split(':').next().unwrap_or_default();
        let size = field("content-length").parse::<usize>().unwrap_or(0);
        // read before any refusal: closing with it unread resets the connection and the answer is lost
        let mut b = vec![0; if size > 1 << 20 { 0 } else { size }];
        r.read_exact(&mut b)?;
        let refuse = |s: &str| json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32600, "message": s } });
        // a page that points its own name at 127.0.0.1 still sends that name, or its origin
        let (code, body) = if host != "127.0.0.1" && host != "localhost" {
            (403, refuse("host não permitido"))
        } else if !["", "null"].contains(&field("origin")) {
            (403, refuse("origem não permitida"))
        } else if path.split('?').next() != Some("/mcp") {
            (404, refuse("use /mcp"))
        } else if !same(field("authorization").as_bytes(), format!("Bearer {}", self.token()).as_bytes()) {
            (401, refuse("token inválido (veja mcp.json do DarkHub)"))
        } else if method == "DELETE" {
            lock(&self.clients).retain(|c| c.0 != field("mcp-session-id"));
            (200, json!({}))
        } else if method != "POST" {
            (405, refuse("só POST (sem fluxo SSE)"))
        } else if size > 1 << 20 || !field("transfer-encoding").is_empty() {
            (413, refuse("pedido grande demais, ou sem content-length"))
        } else {
            match serde_json::from_slice::<Value>(&b) {
                Err(_) => (400, json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "JSON inválido" } })),
                Ok(m) => return self.messages(c, &m, field("mcp-session-id")),
            }
        };
        reply(c, code, Some(&body), "")
    }
    fn messages(&self, c: &TcpStream, m: &Value, session: &str) -> std::io::Result<()> {
        let mut session = session.to_string();
        let mut head = String::new();
        let mut out = vec![];
        let one = std::slice::from_ref(m);
        for m in m.as_array().map_or(one, |a| &a[..]) {
            let Some(id) = m.get("id") else { continue }; // a notification
            let method = m["method"].as_str().filter(|_| m["jsonrpc"] == "2.0");
            if method == Some("initialize") {
                session = random();
                head = format!("mcp-session-id: {session}\r\n");
                let mut l = lock(&self.clients);
                l.push((session.clone(), m["params"]["clientInfo"]["name"].as_str().unwrap_or("assistente").chars().filter(|c| !c.is_control()).take(60).collect()));
                let extra = l.len().saturating_sub(100);
                l.drain(..extra);
            }
            let who = lock(&self.clients).iter().find(|c| c.0 == session).map_or("assistente".into(), |c| c.1.clone());
            let r = match method {
                Some(x) => self.rpc(x, &m["params"], &who),
                None => Err((-32600, "pedido inválido".into())),
            };
            out.push(match r {
                Ok(v) => json!({ "jsonrpc": "2.0", "id": id, "result": v }),
                Err((code, e)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": e } }),
            });
        }
        if out.is_empty() {
            return reply(c, 202, None, "");
        }
        let body = if m.is_array() { out.into() } else { out.remove(0) };
        reply(c, 200, Some(&body), &head)
    }
    fn rpc(&self, method: &str, p: &Value, who: &str) -> Result<Value, (i32, String)> {
        Ok(match method {
            "initialize" => json!({
                "protocolVersion": PROTOCOLS.iter().find(|x| p["protocolVersion"] == **x).unwrap_or(&PROTOCOLS[0]),
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "darkhub", "title": "DarkHub", "version": super::VERSION },
                "instructions": "DarkHub tunes Windows through packages (JSON modules and presets). Read darkhub_schema and darkhub_builtins before writing a package, prefer built-in tweaks/operations over raw registry items, check with darkhub_validate and darkhub_inspect, and only then darkhub_install (the user approves it in DarkHub). Everything installed can be removed with darkhub_uninstall, which restores the previous values.",
            }),
            "ping" => json!({}),
            "tools/list" => json!({ "tools": *TOOLS }),
            "tools/call" => {
                let name = p["name"].as_str().unwrap_or_default();
                if !TOOLS.as_array().is_some_and(|t| t.iter().any(|t| t["name"] == name)) {
                    return Err((-32602, format!("ferramenta desconhecida: {name}")));
                }
                let r = self.tool(name, &p["arguments"], who);
                json!({ "content": [{ "type": "text", "text": serde_json::to_string_pretty(&r).expect("plain data") }], "isError": r["ok"] == false })
            }
            _ => return Err((-32601, format!("método não suportado: {method}"))),
        })
    }

    /// `None`: approved.
    fn denied(&self, who: &str, title: Say, p: Option<Preview>) -> Option<Value> {
        (!self.hub.ask(&format!("{who} (MCP)"), title, p)).then(|| json!({ "ok": false, "error": "O usuário não aprovou no DarkHub." }))
    }
    fn tool(&self, name: &str, a: &Value, who: &str) -> Value {
        let h = &self.hub;
        let lang = if a["lang"] == "en-US" { Lang::En } else { Lang::Pt };
        let s = |k: &str| a[k].as_str().unwrap_or_default();
        let bad = |e: Say| answer(Err(e), lang);
        let given = || match &a["package"] {
            Value::String(t) => model::parse(t),
            v => Ok(v.clone()),
        };
        let done = |r: Result<Value, Say>| r.unwrap_or_else(bad);
        match name {
            "darkhub_hardware" => json!({ "ok": true, "hardware": super::hardware() }),
            "darkhub_schema" => json!({ "ok": true, "schema": *model::SCHEMA, "docs": "https://github.com/Pokeralho/darkhub-suite/blob/main/docs/hub/README.md" }),
            "darkhub_builtins" => {
                let (t, cat, q) = (I18n::new(lang), dh_optimizer::catalog::catalog(), s("query").to_lowercase());
                let l: Vec<Value> = model::BUILTINS.iter().filter(|(_, b)| s("kind").is_empty() || b.kind == s("kind")).filter_map(|(id, b)| {
                    let title = cat.get(&model::item_of(id)).map_or(id.clone(), |i| i.title(&t));
                    let community = !b.security_related && (b.kind != "op" || b.package_use == "yes");
                    format!("{id} {title}").to_lowercase().contains(&q).then(|| json!({ "ref": format!("darkhub:{id}"), "kind": b.kind, "title": title, "risk": b.risk, "community": community, "reversible": b.kind != "op" || b.reversible }))
                }).collect();
                json!({ "ok": true, "items": l })
            }
            "darkhub_validate" | "darkhub_inspect" => done(given().map(|p| h.preview_json(&p, false, lang))),
            "darkhub_install" => done(given().map(|p| h.asked(&format!("{who} (MCP)"), &p, false).unwrap_or_else(|| answer(h.install(&p, false, Value::Null, false), lang)))),
            "darkhub_installed" => json!({ "ok": true, "packages": h.list().iter().map(|r| json!({ "id": r.pkg["id"], "version": r.pkg["version"], "name": r.pkg["name"], "type": r.pkg["type"], "risk": r.risk, "installedAt": r.at, "source": r.source, "problem": r.problem })).collect::<Vec<_>>() }),
            "darkhub_uninstall" => match h.record(s("id")) {
                None => bad(say!("O pacote não está instalado.", "The package is not installed.")),
                Some(r) => self.denied(who, say!("Remover {} e devolver os valores de antes", "Remove {} and put the previous values back", model::text(&r.pkg["name"], lang)), None).unwrap_or_else(|| answer(h.uninstall(s("id")), lang)),
            },
            "darkhub_export_my_pc" => done(h.export(s("name"), s("github")).map(|p| json!({ "ok": true, "package": p }))),
            "hub_search" => done(h.search(&[("q", s("q")), ("type", s("type")), ("tag", s("tag")), ("tier", s("tier")), ("limit", "20")])),
            "hub_package" => done(h.detail(s("id"))),
            "hub_install" => done(h.download(s("id"), if s("version").is_empty() { "latest" } else { s("version") }).map(|d| h.asked(&format!("{who} (MCP)"), &d.pkg, d.official).unwrap_or_else(|| answer(h.install_online(&d), lang)))),
            "hub_updates" => done(h.updates().map(|l| json!({ "ok": true, "items": l.iter().map(|u| json!({ "id": u.0, "latest": u.1 })).collect::<Vec<_>>() }))),
            "hub_update" => done(h.download(s("id"), "latest").and_then(|d| {
                let p = h.inspect(&d.pkg, d.official, lang).map_err(|e| model::all(&e))?;
                let title = say!("Atualizar {} para {}", "Update {} to {}", s("id"), d.pkg["version"].as_str().unwrap_or_default());
                Ok(self.denied(who, title, Some(p)).unwrap_or_else(|| answer(h.update(&d.pkg, d.official, d.source), lang)))
            })),
            "darkhub_extension_dev_load" => {
                let f = s("path");
                if !local(f) {
                    return bad(say!("Use o caminho completo de uma pasta num disco deste PC.", "Use the full path of a folder on a disk of this PC."));
                }
                // nothing is read before the user agrees: first to the folder, then to what is in it
                if let Some(no) = self.denied(who, say!("Ler a extensão em desenvolvimento da pasta {}", "Read the extension under development in {}", f), None) {
                    return no;
                }
                done(std::fs::canonicalize(f).map_err(Say::from).and_then(|real| {
                    // canonical paths start with \\?\ and, on a share, \\?\UNC\
                    let real = real.display().to_string().trim_start_matches(r"\\?\").to_string();
                    if !local(&real) {
                        return Err(say!("A pasta aponta para a rede.", "The folder points to the network."));
                    }
                    let pkg = pack(std::path::Path::new(&real))?;
                    let p = h.inspect(&pkg, false, lang).map_err(|e| model::all(&e))?;
                    let title = say!("Carregar a extensão {} (desenvolvimento)", "Load the extension {} (development)", pkg["id"].as_str().unwrap_or_default());
                    Ok(self.denied(who, title, Some(p)).unwrap_or_else(|| answer(h.dev_load(&real, true), lang)))
                }))
            }
            "darkhub_extension_reload" => match h.record(s("id")).and_then(|r| r.source["dev"].as_str().map(String::from)) {
                Some(f) => answer(h.dev_load(&f, false), lang),
                None => bad(say!("Não é uma extensão em desenvolvimento.", "Not an extension under development.")),
            },
            "darkhub_extension_logs" => json!({ "ok": true, "items": lock(&h.logs).get(s("id")).into_iter().flatten().map(|l| json!({ "level": l.0, "text": l.1 })).collect::<Vec<_>>() }),
            _ => bad(say!("ferramenta desconhecida", "unknown tool")),
        }
    }
}
/// Takes the same time for any wrong token of the right length.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |x, (a, b)| x | (a ^ b)) == 0
}
fn reply(mut c: &TcpStream, code: u16, body: Option<&Value>, head: &str) -> std::io::Result<()> {
    let b = body.map(Value::to_string).unwrap_or_default();
    write!(c, "HTTP/1.1 {code} DarkHub\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{head}Connection: close\r\n\r\n{b}", b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_and_refusals() {
        let (h, _) = super::super::test_hub("mcp");
        std::fs::create_dir_all(&h.dir).unwrap();
        let f = h.dir.join("mcp.json");
        std::fs::write(&f, r#"{"port":0}"#).unwrap(); // any free port
        let m = Mcp::new(h.clone(), f.clone());
        assert!(lock(&m.on).is_none(), "off until switched on");
        m.set(true);
        assert!(lock(&m.error).is_none());
        let (url, token) = (m.url(), format!("Bearer {}", m.token()));
        let saved: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
        assert_eq!((saved["url"].as_str(), saved["token"].as_str()), (Some(url.as_str()), Some(m.token().as_str())), "what the bridge for Claude Desktop reads");
        let a: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let post = |auth: &str, extra: (&str, &str), body: &str| {
            let mut r = a.post(&url).header("authorization", auth).header(extra.0, extra.1).send(body).unwrap();
            let s = r.headers().get("mcp-session-id").map(|s| s.to_str().unwrap().to_string());
            (r.status().as_u16(), r.body_mut().read_json::<Value>().unwrap_or_default(), s)
        };
        let x = ("accept", "*/*");
        assert_eq!(post("Bearer no", x, "{}").0, 401);
        assert_eq!(post(&token, ("origin", "https://evil.example"), "{}").0, 403);
        assert_eq!(post(&token, ("host", "evil.example"), "{}").0, 403);
        assert_eq!(post(&token, x, "{").0, 400);
        assert_eq!(post(&token, x, r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).0, 202);
        let (_, r, s) = post(&token, x, r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","clientInfo":{"name":"Teste"}}}"#);
        assert_eq!(r["result"]["protocolVersion"], "2025-03-26");
        let s = s.unwrap();
        let call = |name: &str, args: Value| {
            let b = json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": name, "arguments": args } });
            let r = post(&token, ("mcp-session-id", &s), &b.to_string()).1;
            (r["result"]["isError"] == true, serde_json::from_str::<Value>(r["result"]["content"][0]["text"].as_str().unwrap_or("null")).unwrap())
        };
        assert_eq!(post(&token, x, r#"[{"jsonrpc":"2.0","id":3,"method":"tools/list"}]"#).1[0]["result"]["tools"].as_array().unwrap().len(), 17);
        assert!(call("darkhub_hardware", json!({})).1["hardware"]["osBuild"].as_u64().unwrap() > 19000);
        assert!(call("darkhub_builtins", json!({ "query": "telemetry" })).1["items"].as_array().unwrap().iter().any(|i| i["ref"] == "darkhub:tweak:disableTelemetry"));
        let (bad, e) = call("darkhub_validate", json!({ "package": { "type": "module" } }));
        assert!(bad && !e["errors"].as_array().unwrap().is_empty());
        // without a window there is nobody to say yes, so nothing changes
        let p = super::super::model::test_pkg(json!([{ "registry": { "path": r"HKCU\Software\DarkHubNativeTestX", "name": "a", "type": "dword", "value": 1 } }]));
        assert!(!call("darkhub_inspect", json!({ "package": p.to_string() })).0);
        let (bad, e) = call("darkhub_install", json!({ "package": p }));
        assert!(bad && e["error"].as_str().unwrap().contains("não aprovou") && h.list().is_empty());
        assert!(call("darkhub_extension_dev_load", json!({ "path": r"\\server\share" })).0);
        // a new token closes the door to the old one
        m.renew();
        assert_eq!(post(&token, x, "{}").0, 401);
        m.set(false);
        std::thread::sleep(Duration::from_millis(200));
        assert!(a.post(&url).send("{}").is_err(), "stopped");
        std::fs::remove_dir_all(&h.dir).unwrap();
    }
}
