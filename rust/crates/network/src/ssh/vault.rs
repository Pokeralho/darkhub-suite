//! What the SSH page keeps: hosts, credentials, snippets, tunnels, trusted servers. Secrets are encrypted for this Windows user.
use crate::{Say, lock, say};
use base64::{Engine, prelude::BASE64_STANDARD as B64};
use dh_core::sys;
use russh::keys::{Algorithm, HashAlg, PrivateKey, PublicKey, ssh_key};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

macro_rules! record {
    ($(#[$m:meta])* $n:ident { $($f:ident: $t:ty = $d:expr),* $(,)? }) => {
        $(#[$m])* #[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
        #[serde(default, rename_all = "camelCase")]
        pub struct $n { $(pub $f: $t),* }
        impl Default for $n { fn default() -> Self { Self { $($f: $d),* } } }
    };
}

// The names are those of the Electron vault, so its records are read as they are.
record!(Group { id: String = new_id(), name: String = String::new() });
record!(Host {
    id: String = new_id(), group_id: String = String::new(), label: String = String::new(), hostname: String = String::new(), port: u16 = 22, username: String = "root".into(),
    credential_id: String = String::new(), jump_host_id: String = String::new(), startup_snippet_id: String = String::new(), theme_id: String = String::new(), charset: String = "utf-8".into(),
    keepalive_interval_ms: u32 = 15000, log_session: bool = false, agent_forward: bool = false, tags: Vec<String> = vec![], last_connected_at: String = String::new(),
    os_icon: String = String::new(),
});
record!(Credential {
    id: String = new_id(), label: String = String::new(), kind: String = "password".into(), username: String = String::new(), algorithm: String = String::new(),
    public_key: String = String::new(), fingerprint_sha256: String = String::new(), secret: String = String::new(), passphrase: String = String::new(),
});
record!(Known { hostname: String = String::new(), port: u16 = 22, key_type: String = String::new(), fingerprint_sha256: String = String::new(), trusted_at: String = String::new(), last_seen_at: String = String::new() });
record!(Arg { name: String = String::new(), default: String = String::new(), raw: bool = false });
record!(Snippet { id: String = new_id(), package_id: String = String::new(), name: String = String::new(), body: String = String::new(), args_schema: Vec<Arg> = vec![], tags: Vec<String> = vec![], run_on_connect: bool = false });
record!(Tunnel {
    id: String = new_id(), host_id: String = String::new(), label: String = String::new(), kind: String = "local".into(), bind_address: String = "127.0.0.1".into(), bind_port: u16 = 0,
    target_host: String = "127.0.0.1".into(), target_port: u16 = 0, auto_start: bool = false,
});
record!(Log { host: String = String::new(), started_at: String = String::new(), ended_at: String = String::new(), error: String = String::new(), log_file_path: String = String::new() });
record!(TermSettings {
    font: String = String::new(), font_size: f32 = 13.0, line_height: f32 = 1.15, cursor_style: String = "block".into(), cursor_blink: bool = true, scrollback: usize = 10000,
    copy_on_select: bool = false, right_click_paste: bool = true, bell: bool = false, confirm_close: bool = true, default_theme_id: String = "darkhub-midnight".into(),
    log_by_default: bool = false, key_mode: String = "classic".into(), command_box: bool = false, confirm_paste: bool = true, hint_seen: bool = false,
});
record!(Settings { terminal: TermSettings = TermSettings::default() });
record!(Vault {
    groups: Vec<Group> = vec![], credentials: Vec<Credential> = vec![], snippet_packages: Vec<Group> = vec![], snippets: Vec<Snippet> = vec![], hosts: Vec<Host> = vec![],
    known_hosts: Vec<Known> = vec![], tunnels: Vec<Tunnel> = vec![], session_logs: Vec<Log> = vec![], settings: Settings = Settings::default(), imported: bool = false,
});

pub fn new_id() -> String {
    let mut b = [0u8; 12];
    getrandom::fill(&mut b).expect("Windows gives random bytes");
    b.iter().map(|b| format!("{b:02x}")).collect()
}
pub fn now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}
pub fn seal(s: &str) -> Result<String, Say> {
    if s.is_empty() { Ok(String::new()) } else { Ok(B64.encode(sys::protect(s.as_bytes())?)) }
}
pub fn unseal(s: &str) -> Result<String, Say> {
    if s.is_empty() {
        return Ok(String::new());
    }
    let b = B64.decode(s).ok().and_then(|b| sys::unprotect(&b).ok()).and_then(|b| String::from_utf8(b).ok());
    b.ok_or_else(|| say!("Este segredo foi guardado por outro usuário do Windows e não pode ser aberto aqui. Digite-o de novo na credencial.", "This secret was saved by another Windows user and cannot be opened here. Type it again in the credential."))
}

/// The vault and its file. A vault that could not be read is never replaced.
#[derive(Default)]
pub struct Store {
    now: Mutex<Arc<Vault>>,
    /// One change at a time. Held while the file is written, so the window only ever takes the other lock.
    turn: Mutex<()>,
    file: PathBuf,
    pub locked: Option<Say>,
}

impl Store {
    pub fn open(file: PathBuf) -> Self {
        let r = match std::fs::read(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vault::default()),
            Err(e) => Err(e.to_string()),
            Ok(b) => serde_json::from_slice(dh_core::settings::no_bom(&b)).map_err(|e| e.to_string()),
        };
        let (v, locked) = match r {
            Ok(v) => (v, None),
            Err(e) => (Vault::default(), Some(say!("O cofre {} não pôde ser lido e não será alterado: {}", "The vault {} could not be read and will not be changed: {}", file.display(), e))),
        };
        Self { now: Mutex::new(Arc::new(v)), locked, file, ..Default::default() }
    }
    /// As it is now, without copying it.
    pub fn vault(&self) -> Arc<Vault> {
        lock(&self.now).clone()
    }
    /// Changes the vault and writes it, on the thread that asks. If it cannot be written, nothing changes in memory either.
    pub fn change<R>(&self, f: impl FnOnce(&mut Vault) -> Result<R, Say>) -> Result<R, Say> {
        if let Some(e) = &self.locked {
            return Err(e.clone());
        }
        let _turn = lock(&self.turn);
        let mut v = Vault::clone(&self.vault());
        let r = f(&mut v)?;
        dh_core::settings::write_atomic(&self.file, &serde_json::to_vec_pretty(&v).map_err(|e| e.to_string())?).map_err(|e| say!("O cofre não foi gravado: {}", "The vault was not saved: {}", e))?;
        *lock(&self.now) = Arc::new(v);
        Ok(r)
    }
}

pub fn host_ok(s: &str) -> bool {
    static R: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^\[?[A-Za-z0-9._:%-]{1,253}\]?$").expect("valid"));
    R.is_match(s) && !s.starts_with('-')
}

impl Snippet {
    /// Variables that would be empty if nobody filled them in.
    pub fn unset(&self) -> Vec<String> {
        placeholders(&self.body).into_iter().filter(|n| self.args_schema.iter().any(|a| a.name == *n && a.default.trim().is_empty())).collect()
    }
}

fn put<T: Clone>(list: &mut Vec<T>, item: T, id: impl Fn(&T) -> &str) {
    match list.iter().position(|x| id(x) == id(&item)) {
        Some(i) => list[i] = item,
        None => list.push(item),
    }
}

impl Vault {
    /// Nothing of the user in it.
    pub fn is_empty(&self) -> bool {
        self.hosts.is_empty() && self.credentials.is_empty() && self.groups.is_empty() && self.snippets.is_empty() && self.snippet_packages.is_empty() && self.tunnels.is_empty() && self.known_hosts.is_empty()
    }
    pub fn host(&self, id: &str) -> Option<&Host> {
        self.hosts.iter().find(|h| h.id == id && !id.is_empty())
    }
    pub fn credential(&self, id: &str) -> Option<&Credential> {
        self.credentials.iter().find(|h| h.id == id && !id.is_empty())
    }
    pub fn put_host(&mut self, mut h: Host) -> Result<(), Say> {
        h.hostname = h.hostname.trim().to_string();
        h.username = h.username.trim().to_string();
        if !host_ok(&h.hostname) {
            return Err(say!("Endereço inválido.", "Invalid address."));
        }
        if h.port == 0 {
            return Err(say!("Porta inválida.", "Invalid port."));
        }
        if h.username.is_empty() || h.username.len() > 128 || h.username.contains(|c: char| c.is_whitespace() || c.is_control()) {
            return Err(say!("Usuário inválido.", "Invalid user."));
        }
        if encoding_rs::Encoding::for_label(h.charset.as_bytes()).is_none() {
            return Err(say!("Codificação desconhecida: {}", "Unknown encoding: {}", h.charset));
        }
        if h.label.trim().is_empty() {
            h.label = h.hostname.clone();
        }
        h.keepalive_interval_ms = h.keepalive_interval_ms.min(300_000);
        h.tags.truncate(32);
        put(&mut self.hosts, h.clone(), |x| &x.id);
        self.route(&h).map(|_| ())
    }
    /// The host and the jump hosts before it, in the order they are connected.
    pub fn route(&self, h: &Host) -> Result<Vec<Host>, Say> {
        let mut r = vec![h.clone()];
        while !r[0].jump_host_id.is_empty() {
            let Some(j) = self.host(&r[0].jump_host_id) else { return Err(say!("O jump host de {} não existe mais.", "The jump host of {} no longer exists.", r[0].label)) };
            if r.iter().any(|x| x.id == j.id) {
                return Err(say!("Os jump hosts formam um círculo.", "The jump hosts form a circle."));
            }
            if r.len() > 5 {
                return Err(say!("Mais de 5 jump hosts em sequência.", "More than 5 jump hosts in a row."));
            }
            r.insert(0, j.clone());
        }
        Ok(r)
    }
    /// Saves the password that just worked, and uses it from now on.
    pub fn remember(&mut self, host: &str, password: &str) -> Result<(), Say> {
        let Some(i) = self.hosts.iter().position(|h| h.id == host) else { return Ok(()) };
        let c = Credential { label: self.hosts[i].label.clone(), username: self.hosts[i].username.clone(), ..Default::default() };
        let id = c.id.clone();
        self.put_credential(c, password, "")?;
        self.hosts[i].credential_id = id;
        Ok(())
    }
    pub fn drop_host(&mut self, id: &str) {
        self.hosts.retain(|h| h.id != id);
        self.tunnels.retain(|t| t.host_id != id);
        self.hosts.iter_mut().filter(|h| h.jump_host_id == id).for_each(|h| h.jump_host_id.clear());
    }
    pub fn drop_group(&mut self, id: &str) {
        self.groups.retain(|g| g.id != id);
        self.hosts.iter_mut().filter(|h| h.group_id == id).for_each(|h| h.group_id.clear());
    }
    pub fn drop_credential(&mut self, id: &str) {
        self.credentials.retain(|c| c.id != id);
        self.hosts.iter_mut().filter(|h| h.credential_id == id).for_each(|h| h.credential_id.clear());
    }
    pub fn set_terminal(&mut self, s: TermSettings) {
        let old = &self.settings.terminal.default_theme_id;
        if *old != s.default_theme_id {
            // servers were added with a copy of the theme of then: who never chose another one expects the new one
            self.hosts.iter_mut().filter(|h| h.theme_id == *old).for_each(|h| h.theme_id.clear());
        }
        self.settings.terminal = s;
    }
    pub fn drop_snippet(&mut self, id: &str) {
        self.snippets.retain(|s| s.id != id);
        self.hosts.iter_mut().filter(|h| h.startup_snippet_id == id).for_each(|h| h.startup_snippet_id.clear());
    }
    /// `secret` and `pass` are plain text; empty keeps what an existing credential had.
    pub fn put_credential(&mut self, mut c: Credential, secret: &str, pass: &str) -> Result<(), Say> {
        if c.label.trim().is_empty() {
            return Err(say!("Dê um nome à credencial.", "Give the credential a name."));
        }
        match c.kind.as_str() {
            "ssh_key" if !secret.trim().is_empty() => {
                let k = read_key(secret, pass)?;
                c.algorithm = k.algorithm().to_string();
                c.fingerprint_sha256 = k.fingerprint(HashAlg::Sha256).to_string();
                c.public_key = k.public_key().to_openssh().map_err(|e| e.to_string())?;
                c.secret = seal(secret)?;
                c.passphrase = seal(pass)?;
            }
            "ssh_key" if !pass.is_empty() => {
                read_key(&unseal(&c.secret)?, pass)?;
                c.passphrase = seal(pass)?;
            }
            "password" if !secret.is_empty() => c.secret = seal(secret)?,
            "agent" => (c.secret, c.passphrase) = Default::default(),
            _ => {}
        }
        if c.kind != "agent" && c.secret.is_empty() {
            return Err(say!("Informe a senha ou a chave.", "Enter the password or the key."));
        }
        put(&mut self.credentials, c, |x| &x.id);
        Ok(())
    }
    pub fn put_snippet(&mut self, mut s: Snippet) -> Result<(), Say> {
        if s.name.trim().is_empty() || s.body.trim().is_empty() || s.body.len() > 65536 {
            return Err(say!("Preencha o nome e o comando (até 64 KB).", "Fill in the name and the command (up to 64 KB)."));
        }
        let names = placeholders(&s.body);
        s.args_schema.retain(|a| names.contains(&a.name));
        for n in names {
            if !s.args_schema.iter().any(|a| a.name == n) {
                s.args_schema.push(Arg { name: n, ..Default::default() });
            }
        }
        put(&mut self.snippets, s, |x| &x.id);
        Ok(())
    }
    pub fn put_tunnel(&mut self, t: Tunnel) -> Result<(), Say> {
        if self.host(&t.host_id).is_none() {
            return Err(say!("Escolha o servidor SSH.", "Choose the SSH server."));
        }
        if t.bind_port == 0 || (t.kind != "dynamic" && t.target_port == 0) || !host_ok(&t.bind_address) || (t.kind != "dynamic" && !host_ok(&t.target_host)) {
            return Err(say!("Endereço ou porta inválidos.", "Invalid address or port."));
        }
        let same = |x: &&Tunnel| x.id != t.id && (x.kind == "remote") == (t.kind == "remote") && (t.kind != "remote" || x.host_id == t.host_id) && x.bind_port == t.bind_port && x.bind_address == t.bind_address;
        if let Some(x) = self.tunnels.iter().find(same) {
            return Err(say!("O túnel \"{}\" já usa esse endereço e porta.", "The tunnel \"{}\" already uses that address and port.", x.label));
        }
        put(&mut self.tunnels, t, |x| &x.id);
        Ok(())
    }
    pub fn known(&self, host: &str, port: u16) -> Option<&Known> {
        self.known_hosts.iter().find(|k| k.hostname.eq_ignore_ascii_case(host) && k.port == port)
    }
    pub fn trust(&mut self, k: Known) {
        self.known_hosts.retain(|x| !(x.hostname.eq_ignore_ascii_case(&k.hostname) && x.port == k.port));
        self.known_hosts.push(k);
    }
}

// Keys

pub fn read_key(text: &str, pass: &str) -> Result<PrivateKey, Say> {
    if text.contains("BEGIN PUBLIC KEY") || text.trim_start().starts_with("ssh-") {
        return Err(say!("Esta é uma chave pública. Cole a chave privada.", "This is a public key. Paste the private key."));
    }
    let k = russh::keys::decode_secret_key(text, (!pass.is_empty()).then_some(pass)).map_err(|e| {
        let locked = text.contains("ENCRYPTED") || text.contains("Encryption: aes") || matches!(e, russh::keys::Error::KeyIsEncrypted);
        if locked || !pass.is_empty() { say!("A chave está protegida: informe a senha correta da chave.", "The key is protected: enter the right key password.") } else { say!("Esta chave privada não pôde ser lida: {}", "This private key could not be read: {}", e) }
    })?;
    if k.is_encrypted() {
        return Err(say!("A chave está protegida: informe a senha correta da chave.", "The key is protected: enter the right key password."));
    }
    Ok(k)
}

/// A new pair in OpenSSH format, as text.
pub fn new_key(rsa: bool, comment: &str, pass: &str) -> Result<String, Say> {
    let mut rng = russh::keys::key::safe_rng();
    let e = |e: ssh_key::Error| Say::from(e.to_string());
    let mut k = if rsa { PrivateKey::new(ssh_key::private::RsaKeypair::random(&mut rng, 4096).map_err(e)?.into(), "").map_err(e)? } else { PrivateKey::random(&mut rng, Algorithm::Ed25519).map_err(e)? };
    k.set_comment(comment.replace(|c: char| c.is_control(), " ").as_str());
    if !pass.is_empty() {
        k = k.encrypt(&mut rng, pass).map_err(e)?;
    }
    Ok(k.to_openssh(ssh_key::LineEnding::LF).map_err(e)?.to_string())
}

pub fn fingerprint(k: &PublicKey) -> String {
    k.fingerprint(HashAlg::Sha256).to_string()
}

// Snippets

pub fn placeholders(body: &str) -> Vec<String> {
    static R: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\{\{\s*([A-Za-z_][\w-]{0,63})\s*\}\}").expect("valid"));
    let mut v: Vec<String> = vec![];
    for c in R.captures_iter(body) {
        if !v.contains(&c[1].to_string()) {
            v.push(c[1].into());
        }
    }
    v
}

/// What is typed in the server: values in single quotes (unless marked raw), lines ended by Enter.
pub fn render(s: &Snippet, values: &[(String, String)]) -> Result<Vec<u8>, Say> {
    let mut out = String::new();
    let mut rest = s.body.as_str();
    // one pass: a value that contains {{x}} is not expanded again
    while let Some((before, (after, name))) = rest.find("{{").and_then(|i| Some((&rest[..i], rest[i + 2..].split_once("}}").map(|(n, a)| (a, n))?))) {
        let name = name.trim();
        out += before;
        if s.args_schema.iter().any(|a| a.name == name) {
            let a = s.args_schema.iter().find(|a| a.name == name).expect("just found");
            let v = values.iter().find(|v| v.0 == name).map_or(&a.default, |v| &v.1);
            if v.contains(|c: char| c.is_control()) {
                return Err(say!("O valor de \"{}\" tem quebra de linha ou caractere de controle.", "The value of \"{}\" has a line break or control character.", name));
            }
            out += &if a.raw { v.clone() } else { quote(v) };
        } else {
            out += &format!("{{{{{name}}}}}");
        }
        rest = after;
    }
    out += rest;
    let out = out.replace("\r\n", "\n");
    Ok((out.trim_end_matches('\n').replace('\n', "\r") + "\r").into_bytes())
}

pub fn quote(v: &str) -> String {
    format!("'{}'", v.replace('\'', r"'\''"))
}

// Import

/// Hosts of an OpenSSH config, with what ProxyJump says in `jump_host_id` and no user when the file has none.
pub fn parse_config(text: &str) -> Vec<Host> {
    let mut hosts: Vec<(String, std::collections::HashMap<String, String>)> = vec![];
    let mut defaults = std::collections::HashMap::<String, String>::new();
    let mut current: Vec<String> = vec![];
    let mut skip = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (k, v) = line.split_once(|c: char| c.is_whitespace() || c == '=').unwrap_or((line, ""));
        let (k, v) = (k.to_lowercase(), v.trim_start_matches(|c: char| c.is_whitespace() || c == '=').trim().trim_matches('"').to_string());
        match k.as_str() {
            "match" => skip = true,
            "host" => {
                skip = false;
                current = v.split_whitespace().map(|s| s.trim_matches('"').to_string()).collect();
                for n in current.iter().filter(|n| !n.contains(['*', '?', '!'])) {
                    if !hosts.iter().any(|h| h.0 == *n) {
                        hosts.push((n.clone(), Default::default()));
                    }
                }
            }
            _ if skip => {}
            _ => {
                let all = current.is_empty() || current.iter().all(|n| n == "*");
                if all {
                    defaults.entry(k).or_insert(v);
                } else {
                    for (_, m) in hosts.iter_mut().filter(|h| current.contains(&h.0)) {
                        m.entry(k.clone()).or_insert(v.clone());
                    }
                }
            }
        }
    }
    let list = hosts.into_iter().map(|(name, m)| {
        let g = |k: &str| m.get(k).or(defaults.get(k)).cloned();
        let jump = g("proxyjump").filter(|j| j != "none").unwrap_or_default();
        Host {
            hostname: g("hostname").unwrap_or("%h".into()).replace("%h", &name),
            port: g("port").and_then(|p| p.parse().ok()).unwrap_or(22),
            username: g("user").unwrap_or_default(),
            jump_host_id: jump,
            label: name,
            ..Default::default()
        }
    });
    list.filter(|h| host_ok(&h.hostname)).collect()
}

/// The files that an `Include` names, in order: `None` when it is written in a way that is not understood here.
fn named(what: &str, home: &Path) -> Option<Vec<PathBuf>> {
    let p = what.replace('/', "\\");
    let p = p.strip_prefix("~\\").map_or_else(|| home.join(".ssh").join(&p), |p| home.join(p));
    let (dir, name) = (p.parent()?, p.file_name()?.to_str()?);
    if !name.contains(['*', '?']) && !dir.to_str()?.contains(['*', '?']) {
        return Some(vec![p]);
    }
    let r = regex::Regex::new(&format!("(?i)^{}$", regex::escape(name).replace(r"\*", ".*").replace(r"\?", "."))).ok()?;
    let mut l: Vec<_> = std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.file_name().to_str().is_some_and(|n| r.is_match(n))).map(|e| e.path()).collect();
    l.sort();
    Some(l)
}
/// The text with what its `Include` lines name in their place, and whether something of that could not be read.
/// `open` are the files that led here: one that names itself, alone or through another, is not read again.
fn whole(text: &str, home: &Path, open: &mut Vec<PathBuf>) -> (String, bool) {
    let (mut out, mut lost, mut at) = (String::new(), false, "Host *");
    for l in text.lines() {
        let (k, v) = l.trim().split_once(|c: char| c.is_whitespace() || c == '=').unwrap_or((l.trim(), ""));
        if k.eq_ignore_ascii_case("include") {
            let v = v.trim_start_matches(|c: char| c.is_whitespace() || c == '=');
            // a folder with a space comes between quotes
            let names: Vec<&str> = if v.contains('"') { v.split('"').map(str::trim).filter(|w| !w.is_empty()).collect() } else { v.split_whitespace().collect() };
            for w in names {
                // what is inside a `Match` only counts sometimes, as the `Match` itself
                let files = named(w, home).filter(|_| open.len() < 16 && !at.trim_start().get(..5).is_some_and(|m| m.eq_ignore_ascii_case("match")));
                lost |= files.is_none();
                for f in files.into_iter().flatten() {
                    // `*` also finds the keys and the file that has the line
                    if open.contains(&f) || f.metadata().is_ok_and(|m| m.is_dir() || m.len() > 1 << 20) {
                        continue;
                    }
                    match std::fs::read_to_string(&f) {
                        Ok(s) => {
                            open.push(f);
                            let (s, bad) = whole(&s, home, open);
                            open.pop();
                            lost |= bad;
                            out += &s;
                            out += at; // the block that was open goes on after it
                            out.push('\n');
                        }
                        Err(e) => lost |= e.kind() != std::io::ErrorKind::NotFound,
                    }
                }
            }
            continue;
        }
        if k.eq_ignore_ascii_case("host") || k.eq_ignore_ascii_case("match") {
            at = l;
        }
        out += l;
        out.push('\n');
    }
    (out, lost)
}
/// Hosts of `%USERPROFILE%\.ssh\config`, and whether something that it includes could not be read; nothing when there is no such file.
pub fn ssh_config() -> Result<(Vec<Host>, bool), Say> {
    let home = crate::home();
    let f = home.join(r".ssh\config");
    match std::fs::read_to_string(&f) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((vec![], false)),
        Err(e) => Err(say!("Não foi possível ler {}: {}", "Could not read {}: {}", f.display(), e)),
        Ok(s) => {
            let (s, lost) = whole(&s, &home, &mut vec![f]);
            Ok((parse_config(&s), lost))
        }
    }
}

/// One saved session of PuTTY, by its values. `None`: another protocol, or no address.
fn putty_session(key: &str, text: impl Fn(&str) -> Option<String>, number: impl Fn(&str) -> Option<u32>) -> Option<Host> {
    if text("Protocol").is_some_and(|p| p != "ssh") {
        return None;
    }
    let name = percent_encoding::percent_decode_str(key).decode_utf8_lossy().trim().to_string();
    let address = text("HostName")?.trim().to_string();
    // PuTTY also takes `user@server` as the address
    let (user, host) = address.rsplit_once('@').map_or((String::new(), address.as_str()), |(u, h)| (u.to_string(), h));
    let username = text("UserName").map(|u| u.trim().to_string()).filter(|u| !u.is_empty()).unwrap_or(user);
    let port = number("PortNumber").and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0).unwrap_or(22);
    host_ok(host).then(|| Host { label: if name.is_empty() { host.into() } else { name }, hostname: host.into(), port, username, ..Default::default() })
}
/// The saved sessions of PuTTY (and of KiTTY, which keeps them the same way), reading only.
pub fn putty() -> Vec<Host> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    let mut l = vec![];
    for k in [r"Software\SimonTatham\PuTTY\Sessions", r"Software\9bis.com\KiTTY\Sessions"] {
        let Ok(all) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(k) else { continue };
        for name in all.enum_keys().filter_map(|n| n.ok()).take(2000) {
            let Ok(s) = all.open_subkey(&name) else { continue };
            l.extend(putty_session(&name, |v| s.get_value(v).ok(), |v| s.get_value(v).ok()));
        }
    }
    l
}

#[derive(Default)]
pub struct Added {
    pub new: Vec<Host>,
    pub known: usize,
    /// What did not come as it is in the file.
    pub warn: Vec<Say>,
}

/// Adds the hosts that are not in the vault yet and links the jump hosts by name.
pub fn add_config(v: &mut Vault, mut list: Vec<Host>) -> Added {
    let mut warn = vec![];
    let nobody: Vec<String> = list.iter_mut().filter(|h| h.username.is_empty()).map(|h| (h.username = "root".into(), h.id.clone()).1).collect();
    let same = |a: &Host, b: &Host| a.hostname.eq_ignore_ascii_case(&b.hostname) && a.port == b.port && a.username == b.username;
    let (known, new): (Vec<_>, Vec<_>) = list.into_iter().partition(|h| v.hosts.iter().any(|x| same(x, h)));
    let from = v.hosts.len();
    let ids: Vec<[String; 3]> = new.iter().chain(&v.hosts).map(|h| [h.label.clone(), h.hostname.clone(), h.id.clone()]).collect();
    // `user@name:port`: the name is an alias of the file or the address itself
    let find = |j: &str, me: &str| {
        let j = j.trim().rsplit('@').next().unwrap_or_default().split(':').next().unwrap_or_default();
        (0..2).find_map(|k| ids.iter().find(|i| i[k] == j && i[2] != me)).map(|i| i[2].clone()).unwrap_or_default()
    };
    let mut chains = vec![];
    for mut h in new {
        if nobody.contains(&h.id) {
            warn.push(say!("{}: o arquivo não diz o usuário; ficou root.", "{}: the file does not say the user; root was set.", h.label));
        }
        let jump = std::mem::take(&mut h.jump_host_id);
        let hops: Vec<&str> = jump.split(',').filter(|j| !j.trim().is_empty()).collect();
        if let Some(last) = hops.last() {
            h.jump_host_id = find(last, &h.id);
            if h.jump_host_id.is_empty() {
                warn.push(say!("{}: o jump host \"{}\" não foi encontrado. Vai conectar direto, sem ele.", "{}: the jump host \"{}\" was not found. It will connect directly, without it.", h.label, jump));
            } else if hops.len() > 1 {
                chains.push((h.id.clone(), h.label.clone(), jump.clone(), hops.iter().map(|j| find(j, &h.id)).collect::<Vec<_>>()));
            }
        }
        v.hosts.push(h);
    }
    let all = v.clone();
    // a circle in the file must not make the hosts unusable
    for h in v.hosts.iter_mut().filter(|h| all.route(h).is_err()) {
        warn.push(say!("{}: os jump hosts formam um círculo ou são demais. Vai conectar direto.", "{}: the jump hosts form a circle or are too many. It will connect directly.", h.label));
        h.jump_host_id.clear();
    }
    for (id, label, jump, hops) in chains {
        // each host has one jump host here, so a list only works when each one already goes through the one before
        let route: Vec<String> = v.host(&id).and_then(|h| v.route(h).ok()).unwrap_or_default().into_iter().map(|h| h.id).collect();
        if route[..route.len().saturating_sub(1)] != hops[..] {
            warn.push(say!("{}: o arquivo passa por vários jump hosts ({}), mas só o último foi ligado. Confira o jump host dele.", "{}: the file goes through several jump hosts ({}), but only the last was linked. Check its jump host.", label, jump));
        }
    }
    Added { new: v.hosts[from..].to_vec(), known: known.len(), warn }
}

fn gcm(key: &[u8], nonce: &[u8], mut data: Vec<u8>) -> Option<Vec<u8>> {
    use ring::aead::*;
    let k = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).ok()?);
    let n = k.open_in_place(Nonce::try_assume_unique_for_key(nonce).ok()?, Aad::empty(), &mut data).ok()?.len();
    data.truncate(n);
    Some(data)
}

/// Opens what the Electron edition encrypted with `safeStorage`.
pub fn safe_storage(dir: &Path, w: &[u8]) -> Option<Vec<u8>> {
    let Some(c) = w.strip_prefix(b"v10") else { return sys::unprotect(w).ok() };
    let state: Value = serde_json::from_slice(&std::fs::read(dir.join("Local State")).ok()?).ok()?;
    let blob = B64.decode(state["os_crypt"]["encrypted_key"].as_str()?).ok()?;
    gcm(&sys::unprotect(blob.strip_prefix(b"DPAPI")?).ok()?, c.get(..12)?, c.get(12..)?.to_vec())
}

/// The key of the Electron vault. `ssh-vault.key` is opened with the browser key in `Local State`, which Windows protects.
fn electron_key(dir: &Path) -> Option<Vec<u8>> {
    let json = |f: &str| serde_json::from_slice::<Value>(&std::fs::read(dir.join(f)).ok()?).ok();
    let k = json("ssh-vault.key")?;
    if k["protection"] == "none" {
        return B64.decode(k["keyB64"].as_str()?).ok();
    }
    let w = B64.decode(k["wrappedB64"].as_str()?).ok()?;
    B64.decode(safe_storage(dir, &w)?).ok()
}

/// Copies the vault of the Electron edition, reading only. Returns how many hosts came and how many secrets could not be opened.
pub fn import_electron(v: &mut Vault, dir: &Path) -> Result<Option<(usize, usize)>, Say> {
    let b = match std::fs::read(dir.join("ssh-vault.json")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        b => b?,
    };
    let mut j: Value = serde_json::from_slice(&b).map_err(|e| say!("O cofre da edição Electron está danificado: {}", "The Electron edition's vault is damaged: {}", e))?;
    fn no_nulls(v: &mut Value) {
        match v {
            Value::Object(m) => {
                m.retain(|_, v| !v.is_null());
                m.values_mut().for_each(no_nulls);
            }
            Value::Array(a) => a.iter_mut().for_each(no_nulls),
            _ => {}
        }
    }
    no_nulls(&mut j);
    let key = electron_key(dir);
    let fresh = v.is_empty();
    let open = |c: &Value, f: &str| -> Option<String> {
        let s: Value = serde_json::from_str(c[f].as_str()?).ok()?;
        let part = |k: &str| B64.decode(s[k].as_str()?).ok();
        String::from_utf8(gcm(key.as_ref()?, &part("ivB64")?, [part("dataB64")?, part("tagB64")?].concat())?).ok()
    };
    fn list<T: DeserializeOwned>(j: &Value, k: &str) -> Vec<T> {
        j[k].as_array().into_iter().flatten().filter_map(|x| serde_json::from_value(x.clone()).ok()).collect()
    }
    let mut lost = 0;
    for raw in j["credentials"].as_array().into_iter().flatten() {
        let Ok(mut c) = serde_json::from_value::<Credential>(raw.clone()) else { continue };
        for (field, to) in [("secretCipherJson", &mut c.secret), ("passphraseCipherJson", &mut c.passphrase)] {
            if raw[field].is_string() {
                match open(raw, field) {
                    Some(s) => *to = seal(&s)?,
                    None => lost += 1,
                }
            }
        }
        put(&mut v.credentials, c, |x| &x.id);
    }
    let hosts: Vec<Host> = list(&j, "hosts");
    let n = hosts.len();
    hosts.into_iter().filter(|h| host_ok(&h.hostname)).for_each(|h| put(&mut v.hosts, h, |x| &x.id));
    list(&j, "groups").into_iter().for_each(|g: Group| put(&mut v.groups, g, |x| &x.id));
    list(&j, "snippetPackages").into_iter().for_each(|g: Group| put(&mut v.snippet_packages, g, |x| &x.id));
    list(&j, "snippets").into_iter().for_each(|g: Snippet| put(&mut v.snippets, g, |x| &x.id));
    // a tunnel that starts by itself would start in both editions
    list(&j, "tunnels").into_iter().for_each(|g: Tunnel| put(&mut v.tunnels, Tunnel { auto_start: false, ..g }, |x| &x.id));
    for k in list::<Known>(&j, "knownHosts") {
        if v.known(&k.hostname, k.port).is_none() && k.fingerprint_sha256.starts_with("SHA256:") {
            v.known_hosts.push(k);
        }
    }
    if fresh && let Ok(s) = serde_json::from_value(j["settings"].clone()) {
        v.settings = s;
    }
    Ok(Some((n, lost)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dh-net-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn vault_keeps_secrets_and_a_damaged_one_is_not_replaced() {
        let d = tmp("vault");
        let f = d.join("v.json");
        let s = Store::open(f.clone());
        s.change(|v| v.put_credential(Credential { label: "a".into(), ..Default::default() }, "hunter2 ç", "")).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(!text.contains("hunter2"));
        let again = Store::open(f.clone());
        assert_eq!(unseal(&again.vault().credentials[0].secret).unwrap(), "hunter2 ç");
        std::fs::write(&f, "{broken").unwrap();
        let b = Store::open(f.clone());
        assert!(b.change(|_| Ok(())).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{broken");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn hosts_jumps_and_references() {
        let mut v = Vault::default();
        let h = |id: &str, jump: &str| Host { id: id.into(), hostname: format!("{id}.lan"), jump_host_id: jump.into(), ..Default::default() };
        v.put_host(h("a", "")).unwrap();
        v.put_host(h("b", "a")).unwrap();
        assert_eq!(v.route(&h("c", "b")).unwrap().iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert!(v.clone().put_host(h("a", "b")).is_err());
        for bad in ["-oProxyCommand=x", "a b", "", "x;y"] {
            assert!(v.clone().put_host(Host { hostname: bad.into(), ..Default::default() }).is_err(), "{bad}");
        }
        v.put_tunnel(Tunnel { host_id: "a".into(), bind_port: 9000, target_port: 80, ..Default::default() }).unwrap();
        assert!(v.put_tunnel(Tunnel { host_id: "b".into(), bind_port: 9000, kind: "dynamic".into(), ..Default::default() }).is_err());
        v.drop_host("a");
        assert!(v.tunnels.is_empty() && v.hosts[0].jump_host_id.is_empty());
    }

    #[test]
    fn keys() {
        let k = new_key(false, "pc@darkhub", "").unwrap();
        assert_eq!(read_key(&k, "").unwrap().comment().to_string(), "pc@darkhub");
        let k = new_key(false, "x", "senha").unwrap();
        assert!(read_key(&k, "").is_err() && read_key(&k, "errada").is_err());
        read_key(&k, "senha").unwrap();
        let mut v = Vault::default();
        v.put_credential(Credential { label: "k".into(), kind: "ssh_key".into(), ..Default::default() }, &k, "senha").unwrap();
        assert!(v.credentials[0].fingerprint_sha256.starts_with("SHA256:") && v.credentials[0].public_key.starts_with("ssh-ed25519 "));
        assert!(read_key("ssh-ed25519 AAAA", "").is_err());
    }

    #[test]
    fn snippets_cannot_inject() {
        let mut v = Vault::default();
        v.put_snippet(Snippet { name: "x".into(), body: "echo {{ a }} {{b}}\r\nls\n".into(), args_schema: vec![Arg { name: "b".into(), raw: true, default: "-l".into() }], ..Default::default() }).unwrap();
        let s = &v.snippets[0];
        assert_eq!(s.args_schema.len(), 2);
        let r = |a: &str| render(s, &[("a".into(), a.into())]).map(|b| String::from_utf8(b).unwrap());
        assert_eq!(r("'; rm -rf / {{b}}").unwrap(), "echo ''\\''; rm -rf / {{b}}' -l\rls\r");
        assert!(r("a\nb").is_err() && r("\x1b").is_err());
        assert_eq!(s.unset(), ["a"], "b has a default");
    }

    #[test]
    fn ssh_config_in_several_files() {
        let d = std::env::temp_dir().join(format!("dh-ssh-inc-{}", std::process::id()));
        std::fs::create_dir_all(d.join(r".ssh\work")).unwrap();
        let put = |n: &str, s: &str| std::fs::write(d.join(".ssh").join(n), s).unwrap();
        put(r"work\1.conf", "Host web\n HostName web.lan\n");
        put(r"work\2.conf", "Host db\n HostName db.lan\n Include deeper\n Port 2200\n");
        put(r"work\notes.txt", "Host no\n HostName no.lan\n");
        put("deeper", "User maria\n");
        let read = |t: &str| {
            let (t, lost) = whole(t, &d, &mut vec![d.join(r".ssh\config")]);
            (parse_config(&t).into_iter().map(|h| format!("{}={}@{}:{}", h.label, h.username, h.hostname, h.port)).collect::<Vec<_>>().join(" "), lost)
        };
        // the block that was open before the line goes on after it
        assert_eq!(read("Host a\n HostName a.lan\n Include work/*.conf ~/.ssh/not-there\n User me\n"), ("a=me@a.lan:22 web=@web.lan:22 db=maria@db.lan:2200".into(), false));
        assert_eq!(read("# Include x\nHost include\n HostName i.lan"), ("include=@i.lan:22".into(), false));
        assert!(read("Include */x\n").1 && read("Match host z\n Include work/1.conf\n").1);
        // two that name everything, themselves too: each is read once in a line, and it ends
        put(r"work\3.conf", "Host r3\nInclude work/*.conf\n");
        put(r"work\4.conf", "Host r4\nInclude work/*.conf\n");
        let (l, lost) = read("Include work/*.conf\nHost end\n");
        assert!(!lost && l.ends_with("end=@end:22") && l.len() < 2000, "{l}");
        std::fs::create_dir_all(d.join("of Ana Maria")).unwrap();
        std::fs::write(d.join(r"of Ana Maria\c"), "Host ana\n").unwrap();
        assert_eq!(read("Include \"~/of Ana Maria/c\"\n"), ("ana=@ana:22".into(), false));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn ssh_config() {
        let t = "User geral\nHost web prod-*\n  HostName 10.0.0.%h\n  Port=2222\n  Port 1\nHost db\n HostName db.lan\n User pg\n ProxyJump me@web:22\nMatch host x\n User no\nHost *\n Port 2022\n";
        let l = parse_config(t);
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].hostname.as_str(), l[0].port, l[0].username.as_str()), ("10.0.0.web", 2222, "geral"));
        assert_eq!((l[1].port, l[1].username.as_str(), l[1].jump_host_id.as_str()), (2022, "pg", "me@web:22"));
        let mut v = Vault::default();
        let a = add_config(&mut v, parse_config(t));
        assert_eq!((a.new.len(), a.known, a.warn.len()), (2, 0, 0));
        assert_eq!(v.hosts[1].jump_host_id, v.hosts[0].id);
        let a = add_config(&mut v, parse_config(t));
        assert_eq!((a.new.len(), a.known), (0, 2));
        // what does not fit is told, host by host
        let t = "Host a\n HostName a.lan\n User x\nHost b\n User x\n ProxyJump a\nHost ok\n User x\n ProxyJump a,b\nHost cut\n User x\n ProxyJump b,a\nHost lost\n User x\n ProxyJump gone\nHost me\n HostName me.lan\n";
        let a = add_config(&mut Vault::default(), parse_config(t));
        let w: Vec<_> = a.warn.iter().map(|w| w.en.split(':').next().unwrap()).collect();
        assert_eq!((w, a.new[5].username.as_str(), a.new[2].jump_host_id == a.new[1].id), (vec!["lost", "me", "cut"], "root", true));
    }

    #[test]
    fn sessions_of_putty() {
        let h = |key: &str, v: &[(&str, &str)], port: Option<u32>| putty_session(key, |k| v.iter().find(|x| x.0 == k).map(|x| x.1.to_string()), |_| port).map(|h| (h.label, h.username, h.hostname, h.port));
        let ok = |l: &str, u: &str, n: &str, p: u16| Some((l.to_string(), u.to_string(), n.to_string(), p));
        assert_eq!(h("Meu%20servidor", &[("HostName", "10.0.0.2"), ("UserName", "eu"), ("Protocol", "ssh")], Some(2222)), ok("Meu servidor", "eu", "10.0.0.2", 2222));
        assert_eq!(h("x", &[("HostName", "adm@srv.lan")], None), ok("x", "adm", "srv.lan", 22), "the user inside the address, and no port");
        assert_eq!(h("COM", &[("HostName", ""), ("Protocol", "serial")], None), None);
        assert_eq!(h("Default%20Settings", &[("HostName", ""), ("Protocol", "ssh")], Some(22)), None);
        assert_eq!(h("mal", &[("HostName", "-oProxyCommand=x")], None), None);
        // without a user it asks for the same care as the file of OpenSSH
        let mut v = Vault::default();
        let a = add_config(&mut v, vec![Host { username: String::new(), hostname: "a.lan".into(), label: "a".into(), ..Default::default() }]);
        assert_eq!((v.hosts[0].username.as_str(), a.warn.len()), ("root", 1));
    }

    #[test]
    fn a_new_default_theme_reaches_the_servers_without_their_own() {
        let h = |t: &str| Host { theme_id: t.into(), ..Default::default() };
        let mut v = Vault { hosts: vec![h("darkhub-midnight"), h("nord"), h("")], ..Default::default() };
        v.set_terminal(TermSettings { font_size: 15.0, ..Default::default() });
        assert_eq!(v.hosts[0].theme_id, "darkhub-midnight", "another setting changes no theme");
        v.set_terminal(TermSettings { default_theme_id: "dracula".into(), ..Default::default() });
        assert_eq!((v.hosts.iter().map(|h| h.theme_id.as_str()).collect::<Vec<_>>(), v.settings.terminal.default_theme_id.as_str()), (vec!["", "nord", ""], "dracula"));
    }
    #[test]
    fn a_password_that_worked_is_remembered() {
        let mut v = Vault::default();
        v.put_host(Host { id: "a".into(), label: "web".into(), hostname: "a.lan".into(), username: "eu".into(), ..Default::default() }).unwrap();
        v.remember("a", "hunter2").unwrap();
        let c = v.credential(&v.hosts[0].credential_id).unwrap();
        assert_eq!((c.label.as_str(), c.username.as_str(), unseal(&c.secret).unwrap().as_str()), ("web", "eu", "hunter2"));
        v.remember("gone", "x").unwrap();
        assert_eq!(v.credentials.len(), 1, "the server was deleted meanwhile");
    }

    /// Somebody reads while a change is being written: the old vault, at once.
    #[test]
    fn reading_never_waits_for_a_change() {
        let d = tmp("turns");
        let s = Arc::new(Store::open(d.join("v.json")));
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let (going, started) = std::sync::mpsc::channel();
        let there = s.clone();
        let t = std::thread::spawn(move || {
            there.change(|v| {
                going.send(()).unwrap();
                rx.recv().unwrap(); // a slow disk
                v.groups.push(Group { name: "a".into(), ..Default::default() });
                Ok(())
            })
        });
        started.recv().unwrap();
        assert!(s.vault().groups.is_empty());
        tx.send(()).unwrap();
        t.join().unwrap().unwrap();
        assert_eq!(s.vault().groups.len(), 1);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn electron_vault_is_imported() {
        use ring::aead::*;
        let seal_gcm = |key: &[u8], text: &[u8]| {
            let mut d = text.to_vec();
            LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).unwrap()).seal_in_place_append_tag(Nonce::assume_unique_for_key([7; 12]), Aad::empty(), &mut d).unwrap();
            d
        };
        let d = tmp("electron");
        assert_eq!(import_electron(&mut Vault::default(), &d).unwrap(), None);
        let (browser, key) = ([1u8; 32], [2u8; 32]);
        std::fs::write(d.join("Local State"), serde_json::json!({"os_crypt": {"encrypted_key": B64.encode([b"DPAPI".to_vec(), sys::protect(&browser).unwrap()].concat())}}).to_string()).unwrap();
        let wrapped = [b"v10".to_vec(), vec![7; 12], seal_gcm(&browser, B64.encode(key).as_bytes())].concat();
        std::fs::write(d.join("ssh-vault.key"), serde_json::json!({"protection": "dpapi", "wrappedB64": B64.encode(wrapped)}).to_string()).unwrap();
        let c = seal_gcm(&key, b"segredo");
        let cipher = serde_json::json!({"ivB64": B64.encode([7; 12]), "dataB64": B64.encode(&c[..7]), "tagB64": B64.encode(&c[7..])}).to_string();
        let vault = serde_json::json!({"version": 1, "hosts": [{"id": "h1", "label": "Casa", "hostname": "10.0.0.2", "port": 2222, "username": "eu", "groupId": null, "credentialId": "c1", "tags": ["x"]}],
            "credentials": [{"id": "c1", "label": "s", "kind": "password", "username": null, "secretCipherJson": cipher, "passphraseCipherJson": null}],
            "knownHosts": [{"id": "k", "hostname": "10.0.0.2", "port": 2222, "keyType": "ssh-ed25519", "fingerprintSha256": "SHA256:x"}], "tunnels": [], "settings": {"terminal": {"fontSize": 15}}}).to_string();
        std::fs::write(d.join("ssh-vault.json"), &vault).unwrap();
        let mut v = Vault::default();
        assert_eq!(import_electron(&mut v, &d).unwrap(), Some((1, 0)));
        assert_eq!(unseal(&v.credentials[0].secret).unwrap(), "segredo");
        assert_eq!((v.hosts[0].port, v.settings.terminal.font_size, v.known_hosts.len()), (2222, 15.0, 1));
        // brought into a vault in use: what is there stays, also the settings
        let mut used = Vault { hosts: vec![Host { id: "mine".into(), ..Default::default() }], ..Default::default() };
        used.settings.terminal.font_size = 11.0;
        import_electron(&mut used, &d).unwrap();
        assert_eq!((used.hosts.len(), used.settings.terminal.font_size), (2, 11.0));
        assert_eq!(std::fs::read_to_string(d.join("ssh-vault.json")).unwrap(), vault, "the original stays as it was");
        std::fs::remove_dir_all(d).unwrap();
    }
}
