//! The online catalogue (hub.darkhub.ink). It signs `id@version:sha256:tier`; a download that does not match is refused.
use super::{Hub, model};
use crate::{Say, say};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use dh_core::settings;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;

pub const OFFICIAL: &str = "https://hub.darkhub.ink";
/// Ed25519, SPKI. The private half exists only on the server.
const KEY: &str = "MCowBQYDK2VwAyEAAs/UypeLTLE4CpZrat9wWkdPjyggaOclkGUYWIZsb48=";

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Server {
    pub url: String,
    /// Pinned when the server was chosen.
    key: String,
}
impl Default for Server {
    fn default() -> Self {
        Self { url: OFFICIAL.into(), key: KEY.into() }
    }
}
impl Server {
    /// Only what the official key signs counts as official or verified.
    pub fn trusted(&self) -> bool {
        self.key == KEY
    }
}

pub struct Download {
    pub pkg: Value,
    pub source: Value,
    pub official: bool,
}

fn good_id(id: &str) -> bool {
    id.len() < 110 && id.split_once('.').is_some_and(|(a, b)| [a, b].iter().all(|s| s.len() > 1 && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')))
}
fn good_version(v: &str) -> bool {
    v == "latest" || !v.is_empty() && v.len() < 40 && v.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-') && !v.contains("..")
}

/// The answer of the server against what was asked and the key.
fn verify(d: &Value, id: &str, key: &str) -> Result<Value, Say> {
    let s = |k: &str| d[k].as_str().unwrap_or_default();
    let no = |pt: &str, en: &str| Err(Say::new(format!("Download recusado: {pt}."), format!("Download refused: {en}.")));
    let hash: String = Sha256::digest(s("text")).iter().map(|b| format!("{b:02x}")).collect();
    if hash != s("sha256") {
        return no("o conteúdo não bate com o hash publicado", "the content does not match the published hash");
    }
    let spki = B64.decode(key).unwrap_or_default();
    let msg = format!("darkhub-package:v1:{}@{}:{}:{}", s("id"), s("version"), hash, s("tier"));
    let raw = spki.strip_prefix(b"\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00").unwrap_or_default();
    if ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, raw).verify(msg.as_bytes(), &B64.decode(s("signature")).unwrap_or_default()).is_err() {
        return no("assinatura inválida", "invalid signature");
    }
    let p = model::parse(s("text"))?;
    if p["id"] != id || d["id"] != id || p["version"] != d["version"] {
        return no("o pacote não é o que foi pedido", "it is not the package that was asked for");
    }
    Ok(p)
}

/// What a new version of an extension asks for that the installed one did not have.
pub fn growth(old: &Value, new: &Value) -> Vec<String> {
    ["permissions", "network"].iter().flat_map(|k| {
        let had = old[k].as_array().cloned().unwrap_or_default();
        new[k].as_array().into_iter().flatten().filter(move |p| !had.contains(p)).filter_map(|p| p.as_str().map(String::from)).collect::<Vec<_>>()
    }).collect()
}

impl Hub {
    pub fn server(&self) -> Server {
        std::fs::read(self.dir.join("server.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    /// Another server (development); its key is pinned now. Empty goes back to the official one.
    pub fn set_server(&self, url: &str) -> Result<(), Say> {
        let f = self.dir.join("server.json");
        let url = url.trim();
        if url.is_empty() || url.trim_end_matches('/') == OFFICIAL {
            return match std::fs::remove_file(f) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        }
        let u = url::Url::parse(url).map_err(|_| say!("Endereço inválido.", "Invalid address."))?;
        if !(u.scheme() == "https" || u.scheme() == "http" && here(&u)) {
            return Err(say!("Use https (http só em 127.0.0.1 ou localhost).", "Use https (http only on 127.0.0.1 or localhost)."));
        }
        let url = u.origin().ascii_serialization();
        let m = call(&url, "GET", "/api/meta", None)?;
        let key = m["publicKey"].as_str().filter(|k| B64.decode(k).is_ok_and(|b| b.len() == 44)).ok_or_else(|| say!("Não é um Hub do DarkHub: ele não informou uma chave.", "Not a DarkHub Hub: it gave no key."))?;
        settings::write_atomic(&f, &serde_json::to_vec(&Server { url, key: key.into() }).expect("plain data"))?;
        Ok(())
    }
    fn tier(s: &Server, v: &Value) -> Value {
        if s.trusted() { v.clone() } else { "community".into() }
    }
    /// `{ total, items }`, each item with `fits` and `installedVersion`.
    pub fn search(&self, q: &[(&str, &str)]) -> Result<Value, Say> {
        let s = self.server();
        let q: String = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(q.iter().filter(|x| !x.1.is_empty())).finish();
        let mut r = call(&s.url, "GET", &format!("/api/packages?{q}"), None)?;
        for it in r["items"].as_array_mut().into_iter().flatten() {
            it["tier"] = Self::tier(&s, &it["tier"]);
            it["fits"] = model::mismatch(&it["when"], super::hardware()).is_none().into();
            it["installedVersion"] = it["id"].as_str().and_then(|id| self.record(id)).map_or(Value::Null, |r| r.pkg["version"].clone());
        }
        Ok(r)
    }
    pub fn detail(&self, id: &str) -> Result<Value, Say> {
        if !good_id(id) {
            return Err(say!("id inválido", "invalid id"));
        }
        let s = self.server();
        let mut d = call(&s.url, "GET", &format!("/api/packages/{id}"), None)?;
        d["tier"] = Self::tier(&s, &d["tier"]);
        Ok(d)
    }
    pub fn download(&self, id: &str, version: &str) -> Result<Download, Say> {
        if !good_id(id) || !good_version(version) {
            return Err(say!("id ou versão inválida", "invalid id or version"));
        }
        let s = self.server();
        let d = call(&s.url, "GET", &format!("/api/packages/{id}/versions/{version}"), None)?;
        let pkg = verify(&d, id, &s.key)?;
        let tier = Self::tier(&s, &d["tier"]);
        Ok(Download { pkg, official: tier == "official", source: json!({ "hub": s.url, "tier": tier, "version": d["version"], "sha256": d["sha256"] }) })
    }
    pub fn install_online(&self, d: &Download) -> Result<Say, Say> {
        let r = self.install(&d.pkg, d.official, d.source.clone(), false)?;
        // only a counter of the site: installed is installed without it
        _ = call(d.source["hub"].as_str().unwrap_or_default(), "POST", &format!("/api/packages/{}/installs", d.pkg["id"].as_str().unwrap_or_default()), Some(json!({})));
        Ok(r)
    }
    /// Installed from this server and newer there: id and version.
    pub fn updates(&self) -> Result<Vec<(String, String)>, Say> {
        let s = self.server();
        let mine: Vec<_> = self.list().into_iter().filter(|r| r.source["hub"] == s.url).collect();
        if mine.is_empty() {
            return Ok(vec![]);
        }
        let ids: Vec<&str> = mine.iter().filter_map(|r| r.pkg["id"].as_str()).collect();
        let r = self.search(&[("ids", &ids.join(",")), ("limit", "100")])?;
        Ok(r["items"].as_array().into_iter().flatten().filter_map(|it| {
            let (id, new) = (it["id"].as_str()?, it["version"].as_str()?);
            let old = mine.iter().find(|r| r.pkg["id"] == id)?.pkg["version"].as_str()?;
            model::order(new, old).is_gt().then(|| (id.into(), new.into()))
        }).collect())
    }
    /// An extension that asks for more than was approved asks again; a no keeps the installed version.
    pub fn update_online(&self, d: &Download, who: &str) -> Result<Say, Say> {
        let old = self.record(d.pkg["id"].as_str().unwrap_or_default()).ok_or_else(|| say!("O pacote não está instalado.", "The package is not installed."))?;
        self.approve_growth(&old.pkg, &d.pkg, who)?;
        self.update(&d.pkg, d.official, d.source.clone())
    }
    pub fn approve_growth(&self, old: &Value, new: &Value, who: &str) -> Result<(), Say> {
        let more = growth(old, new).join(", ");
        if new["type"] != "extension" || more.is_empty() {
            return Ok(());
        }
        let p = self.inspect(new, false, crate::lang()).map_err(|e| model::all(&e))?;
        let yes = self.ask(who, say!("{} pede o que não tinha antes: {}", "{} asks for what it did not have before: {}", new["id"], more), Some(p));
        if yes { Ok(()) } else { Err(say!("A nova versão pede mais ({}) e não foi aprovada; a atual continua.", "The new version asks for more ({}) and was not approved; the current one stays.", more)) }
    }
}

fn here(u: &url::Url) -> bool {
    matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
}
fn call(base: &str, method: &str, path: &str, body: Option<Value>) -> Result<Value, Say> {
    let https = base.starts_with("https:");
    // `http` only reaches this PC: see `set_server`
    let a = if https { crate::api(Duration::from_secs(15)) } else { ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_global(Some(Duration::from_secs(15))).build().into() };
    let down = |e: &dyn std::fmt::Display| say!("O catálogo online não respondeu ({}).", "The online catalogue did not answer ({}).", e);
    let b = ureq::http::Request::builder().method(method).uri(format!("{base}{path}")).header("Accept", "application/json");
    let mut r = match body {
        Some(v) => a.run(b.header("Content-Type", "application/json").body(v.to_string()).map_err(|e| down(&e))?),
        None => a.run(b.body(()).map_err(|e| down(&e))?),
    }.map_err(|e| {
        let e = crate::downloads::net(e);
        Say { pt: format!("O catálogo online não respondeu. {}", e.pt), en: format!("The online catalogue did not answer. {}", e.en) }
    })?;
    let code = r.status().as_u16();
    let v = r.body_mut().with_config().limit(16 << 20).read_json::<Value>();
    if !(200..300).contains(&code) {
        return Err(v.unwrap_or_default()["error"].as_str().map_or_else(|| down(&format!("HTTP {code}")), |e| e.to_string().into()));
    }
    // cut in the middle, or a page that asks to sign in to the Wi-Fi: not an empty catalogue
    v.or_else(|e| if code == 204 { Ok(Value::Null) } else { Err(down(&e)) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lock;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use std::io::{BufRead, Write};
    use std::sync::{Arc, Mutex};

    fn signed(k: &Ed25519KeyPair, pkg: &Value, tier: &str) -> Value {
        let text = pkg.to_string();
        let sha: String = Sha256::digest(&text).iter().map(|b| format!("{b:02x}")).collect();
        let s = |k: &str| pkg[k].as_str().unwrap().to_string();
        let sig = k.sign(format!("darkhub-package:v1:{}@{}:{sha}:{tier}", s("id"), s("version")).as_bytes());
        json!({ "id": s("id"), "version": s("version"), "tier": tier, "sha256": sha, "text": text, "signature": B64.encode(sig) })
    }

    fn serve(l: std::net::TcpListener, answer: impl Fn(&str) -> (u16, Value) + Send + 'static) {
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let mut r = std::io::BufReader::new(c.try_clone().unwrap());
                let mut first = String::new();
                _ = r.read_line(&mut first);
                let mut line = String::new();
                while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let (code, a) = answer(first.split(' ').nth(1).unwrap_or_default());
                let a = a.to_string();
                _ = write!(&c, "HTTP/1.1 {code} x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{a}", a.len());
            }
        });
    }

    /// For pictures of the page with a catalogue and packages: `DH_DIR` is the `hub` folder of the data of a test build. It
    /// stays for `DH_SECS` and puts back what was there.
    #[test]
    #[ignore]
    fn a_catalogue_for_pictures() {
        let dir = std::path::PathBuf::from(std::env::var_os("DH_DIR").expect("the hub folder of a test build"));
        let k = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let key = B64.encode([b"\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00", k.public_key().as_ref()].concat());
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        let mut game = model::parse(super::super::SHIPPED[0].1).unwrap();
        game["version"] = "1.2.0".into();
        let item = |id: &str, name: &str, about: &str, kind: &str, tags: Value, more: Value| {
            let mut v = json!({ "id": id, "name": name, "description": about, "type": kind, "version": "1.0.0", "author": { "github": id.split('.').next() }, "tags": tags, "tier": "community", "installs": 12, "rating": { "avg": 0, "count": 0 } });
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            v
        };
        let items = json!([
            item("pokeralho.gaming-essentials", "Essenciais para jogos", "Desliga a gravação em segundo plano do Xbox, dá prioridade multimídia aos jogos e tira a aceleração do mouse.", "preset", json!(["gaming"]), json!({ "version": "1.2.0", "risk": "medium", "installs": 1840, "rating": { "avg": 4.7, "count": 96 } })),
            item("ana.rede-limpa", "Rede sem surpresas", "Menos atraso em conexões por cabo.", "module", json!(["network"]), json!({ "installs": 311, "rating": { "avg": 4.1, "count": 18 } })),
            item("joao.bateria", "Bateria que dura", "Para o notebook longe da tomada.", "preset", json!(["laptop"]), json!({ "when": { "chassis": "laptop" }, "risk": "high" })),
            item("bia.relogio", "Relógio de foco", "Um relógio de 25 minutos com pausa, num cartão da Visão geral.", "extension", json!(["clock"]), json!({})),
        ]);
        serve(l, move |path| match path {
            p if p.contains("sort=new") => (200, json!({ "total": 1, "items": [items[3]] })),
            p if p.starts_with("/api/packages?") => (200, json!({ "total": 9, "items": items })),
            "/api/packages/pokeralho.gaming-essentials/versions/latest" => (200, signed(&k, &game, "community")),
            _ => (404, json!({ "error": "O pacote não existe." })),
        });
        let was = std::fs::read(dir.join("installed.json")).ok();
        std::fs::write(dir.join("server.json"), json!({ "url": url, "key": key }).to_string()).unwrap();
        let old = model::parse(super::super::SHIPPED[0].1).unwrap();
        let light = model::parse(super::super::SHIPPED[2].1).unwrap();
        let ext = super::super::ext::shipped();
        let rec = |p: &Value, more: Value| {
            let mut v = json!({ "pkg": p, "risk": "low", "at": "2026-12-20T14:05:00Z", "source": {} });
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            v
        };
        let list = json!({ "imported": true, "packages": {
            "pokeralho.gaming-essentials": rec(&old, json!({ "risk": "medium", "source": { "hub": url }, "undo": [{ "Item": "tweak:disableStickyKeys" }] })),
            "pokeralho.privacy-lite": rec(&light, json!({ "risk": "medium", "problem": "DiagTrack: acesso negado", "lost": ["WSearch"] })),
            "pokeralho.conta-gotas": rec(&ext[1], json!({})),
            "pokeralho.painel-termico": rec(&ext[2], json!({ "source": { "dev": "C:\\projetos\\painel" } })),
        } });
        std::fs::write(dir.join("installed.json"), list.to_string()).unwrap();
        std::thread::sleep(Duration::from_secs(std::env::var("DH_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(100)));
        _ = std::fs::remove_file(dir.join("server.json"));
        _ = was.map_or_else(|| std::fs::remove_file(dir.join("installed.json")), |b| std::fs::write(dir.join("installed.json"), b));
    }

    /// A catalogue of its own on 127.0.0.1, alive only during the test.
    #[test]
    fn signed_downloads_from_a_local_server() {
        let k = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let key = B64.encode([b"\x30\x2a\x30\x05\x06\x03\x2b\x65\x70\x03\x21\x00", k.public_key().as_ref()].concat());
        let ext = |v: &str, perms: Value| json!({ "schemaVersion": 1, "type": "extension", "id": "eu.ext", "version": v, "name": "Ext", "author": { "github": "eu" }, "permissions": perms, "contributes": { "pages": [{ "id": "main", "title": "Main", "entry": "index.html" }] }, "files": { "index.html": "<p>oi</p>" } });
        let latest: Arc<Mutex<Value>> = Arc::new(Mutex::new(signed(&k, &ext("1.0.0", json!(["storage"])), "official")));
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let (now, pk) = (latest.clone(), key.clone());
        serve(l, move |path| {
            let d = lock(&now).clone();
            match path {
                "/api/meta" => (200, json!({ "publicKey": pk })),
                "/api/packages/eu.ext/versions/latest" => (200, d),
                p if p.starts_with("/api/packages?") => (200, json!({ "total": 1, "items": [{ "id": "eu.ext", "version": d["version"], "tier": "official", "when": { "os.build": 1 } }] })),
                _ => (404, json!({ "error": "não existe" })),
            }
        });
        let (h, _) = super::super::test_hub("cat");
        assert_eq!(h.server(), Server::default());
        assert!(h.set_server("http://example.com").is_err() && h.set_server("file:///x").is_err());
        h.set_server(&format!("http://127.0.0.1:{port}/x")).unwrap_or_else(|e| panic!("{}", e.en));
        assert!(!h.server().trusted());
        let found = h.search(&[("q", "a b"), ("type", "")]).unwrap_or_else(|e| panic!("{}", e.en));
        assert_eq!((&found["items"][0]["tier"], &found["items"][0]["fits"]), (&json!("community"), &json!(false)), "its own key makes nothing official");
        let d = h.download("eu.ext", "latest").unwrap_or_else(|e| panic!("{}", e.en));
        assert!(!d.official);
        h.install_online(&d).unwrap_or_else(|e| panic!("{}", e.en));
        assert!(h.updates().unwrap_or_else(|e| panic!("{}", e.en)).is_empty());
        // the same permissions: replaced in place
        *lock(&latest) = signed(&k, &ext("1.1.0", json!(["storage"])), "community");
        assert_eq!(h.updates().ok().unwrap(), [("eu.ext".to_string(), "1.1.0".to_string())]);
        h.download("eu.ext", "latest").and_then(|d| h.update_online(&d, "teste")).unwrap_or_else(|e| panic!("{}", e.en));
        // more permissions and nobody to say yes: the installed one stays
        *lock(&latest) = signed(&k, &ext("1.2.0", json!(["storage", "packages"])), "community");
        assert!(h.download("eu.ext", "latest").and_then(|d| h.update_online(&d, "teste")).unwrap_err().en.contains("packages"));
        assert_eq!(h.record("eu.ext").unwrap().pkg["version"], "1.1.0");
        for (field, v) in [("text", "{}"), ("tier", "official"), ("version", "9.0.0"), ("signature", "AAAA")] {
            let mut d = lock(&latest).clone();
            d[field] = v.into();
            assert!(verify(&d, "eu.ext", &key).is_err(), "{field}");
        }
        let d = lock(&latest).clone();
        assert!(verify(&d, "eu.outro", &key).is_err() && verify(&d, "eu.ext", KEY).is_err());
        assert_eq!(h.download("eu.nada", "latest").err().unwrap().pt, "não existe");
        assert!(h.download("../x", "latest").is_err() && h.download("eu.ext", "../1").is_err());
        h.set_server("").unwrap_or_else(|e| panic!("{}", e.en));
        assert!(h.server().trusted());
        std::fs::remove_dir_all(&h.dir).unwrap();
    }
}
