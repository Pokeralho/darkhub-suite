//! The password vault: the same file as the Electron edition's `vault.dhv` (scrypt + AES-256-GCM), in this edition's own folder.
use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use dh_core::settings::write_atomic;
use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::{Map, Value, json};
use sha2::Digest;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

pub type Secret = Zeroizing<String>;
type Key = Zeroizing<Vec<u8>>;

pub const MIN_MASTER: usize = 8;
/// Below this `strength` a password is called weak.
pub const WEAK: u32 = 40;
const BACKUPS: usize = 5;
/// How many previous passwords an entry keeps.
pub const PREVIOUS: usize = 5;
/// Same work as OWASP's 2^17/8/1, in 64 MiB, which the older Electron versions still open.
const KDF: (u64, u32, u32) = (65536, 8, 2);
const MAX_FILE: u64 = 64 << 20;

#[derive(Debug, PartialEq)]
pub enum Fail {
    /// Wrong password or words. AES-GCM cannot tell that from a changed wrapper.
    Password,
    /// The password was right, and what it protects does not open: the file is damaged.
    Damaged,
    Short,
    Locked,
    NotAVault,
    /// The file on the disk is not the one that was opened, nor a later one of the same vault.
    Changed,
    /// The entry is not in the vault any more.
    Gone,
    /// It would be a file that `read_file` refuses: nothing was written.
    TooBig,
    Io(String),
}
impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        Fail::Io(e.to_string())
    }
}
type R<T> = Result<T, Fail>;

#[derive(Clone)]
pub struct Entry {
    pub id: String,
    pub site: String,
    pub username: String,
    pub password: Secret,
    pub notes: Secret,
    /// Only this edition shows it; the Electron one keeps it when it saves.
    pub totp: Secret,
    /// The passwords it had and when each was replaced, newest first.
    pub previous: Vec<(Secret, i64)>,
    /// Dates and whatever another version stores.
    rest: Map<String, Value>,
}

impl Entry {
    fn read(v: Value) -> Option<Self> {
        let Value::Object(mut m) = v else { return None };
        let mut s = |k: &str| if let Some(Value::String(s)) = m.shift_remove(k) { s } else { String::new() };
        let e = Self { id: s("id"), site: s("site"), username: s("username"), password: s("password").into(), notes: s("notes").into(), totp: s("totp").into(), previous: vec![], rest: Map::new() };
        let previous = match m.shift_remove("previousPasswords") {
            Some(Value::Array(a)) => a.into_iter().filter_map(|mut v| {
                let Value::String(p) = v["password"].take() else { return None };
                Some((p.into(), v["replacedAt"].as_i64().unwrap_or(0)))
            }).collect(),
            _ => vec![],
        };
        Some(Self { previous, rest: m, ..e })
    }
    /// When it was last changed, or made: milliseconds since 1970, 0 when nobody wrote it down.
    pub fn when(&self) -> i64 {
        self.rest.get("updatedAt").or(self.rest.get("createdAt")).and_then(Value::as_i64).unwrap_or(0)
    }
    /// A new password; the one it had is kept.
    fn renew(&mut self, new: Secret) {
        if new != self.password {
            let old = std::mem::replace(&mut self.password, new);
            self.remember([(old, now())]);
        }
    }
    fn remember(&mut self, old: impl IntoIterator<Item = (Secret, i64)>) {
        let now = &self.password;
        self.previous.retain(|x| x.0 != *now); // it is in use again
        for (p, at) in old {
            if !p.is_empty() && p != self.password && !self.previous.iter().any(|x| x.0 == p) {
                self.previous.push((p, at));
            }
        }
        self.previous.sort_by_key(|x| std::cmp::Reverse(x.1));
        self.previous.truncate(PREVIOUS);
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Old<'a> {
    password: &'a str,
    replaced_at: i64,
}

/// Written from borrowed text, so no copy of a password is left behind in a `Value`.
impl Serialize for Entry {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = s.serialize_map(None)?;
        for (k, v) in [("id", self.id.as_str()), ("site", &self.site), ("username", &self.username), ("password", &self.password), ("notes", &self.notes)] {
            m.serialize_entry(k, v)?;
        }
        if !self.totp.is_empty() {
            m.serialize_entry("totp", self.totp.as_str())?;
        }
        if !self.previous.is_empty() {
            m.serialize_entry("previousPasswords", &self.previous.iter().map(|x| Old { password: &x.0, replaced_at: x.1 }).collect::<Vec<_>>())?;
        }
        for (k, v) in &self.rest {
            m.serialize_entry(k, v)?;
        }
        m.end()
    }
}

/// What the form edits. Empty password on an update keeps the current one.
#[derive(Default, Clone)]
pub struct Draft {
    pub site: String,
    pub username: String,
    pub password: Secret,
    pub notes: Secret,
    pub totp: Secret,
}

struct Open {
    key: Key,
    /// The seal of the data in the file when it was last read or written here: every one is different.
    seal: Value,
    entries: Vec<Entry>,
    /// What the form had when the vault locked. Its id is empty for a new entry.
    draft: Option<Entry>,
    rest: Map<String, Value>,
    via_recovery: bool,
}

struct Data<'a>(&'a Open);
impl Serialize for Data<'_> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = s.serialize_map(None)?;
        for (k, v) in self.0.rest.iter().filter(|x| x.0 != "updatedAt") {
            m.serialize_entry(k, v)?;
        }
        m.serialize_entry("updatedAt", &now())?;
        m.serialize_entry("entries", &self.0.entries)?;
        if let Some(d) = &self.0.draft {
            m.serialize_entry("draft", d)?;
        }
        m.end()
    }
}

pub enum With {
    Master(Secret),
    Words(Secret),
}

/// After a new data key: the words that open the vault now, and the copies left in the folder.
#[derive(Debug, PartialEq)]
pub struct Renewed {
    pub words: Secret,
    /// Of another vault (or damaged): they still open with the password they had.
    pub kept: usize,
    /// Of this vault, which Windows did not let go: the old password still opens them.
    pub stuck: usize,
}

/// A copy next to the vault.
pub struct Copy {
    pub path: PathBuf,
    pub when: std::time::SystemTime,
}

pub struct Vault {
    pub path: PathBuf,
    open: Option<Open>,
    /// Another number whenever the entries may be others.
    pub rev: u64,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn made(d: Draft) -> Entry {
    let rest = Map::from_iter([("createdAt".into(), now().into()), ("updatedAt".into(), now().into())]);
    Entry { id: crate::devtools::uuid(None), site: d.site, username: d.username, password: d.password, notes: d.notes, totp: d.totp, previous: vec![], rest }
}

fn random(n: usize) -> Vec<u8> {
    let mut b = vec![0; n];
    getrandom::fill(&mut b).expect("Windows provides random bytes");
    b
}

/// An index below `n`, every one with the same chance.
pub fn below(n: usize) -> usize {
    let n = n as u32;
    loop {
        let v = u32::from_le_bytes(random(4).try_into().expect("four bytes"));
        if v < u32::MAX / n * n {
            return (v % n) as usize;
        }
    }
}

fn seal(key: &[u8], plain: &[u8]) -> Value {
    let iv = random(12);
    let mut c = Aes256Gcm::new_from_slice(key).expect("the key has 32 bytes").encrypt(iv.as_slice().into(), plain).expect("in-memory encryption does not fail");
    let tag = c.split_off(c.len() - 16);
    json!({ "name": "aes-256-gcm", "ivB64": B64.encode(iv), "tagB64": B64.encode(tag), "dataB64": B64.encode(c) })
}

fn unseal(key: &[u8], c: &Value) -> R<Key> {
    let part = |k: &str| c[k].as_str().and_then(|s| B64.decode(s).ok()).ok_or(Fail::NotAVault);
    let (iv, tag, mut data) = (part("ivB64")?, part("tagB64")?, part("dataB64")?);
    // a cut tag would weaken the authentication
    if iv.len() != 12 || tag.len() != 16 {
        return Err(Fail::NotAVault);
    }
    data.extend(tag);
    let aes = Aes256Gcm::new_from_slice(key).map_err(|_| Fail::NotAVault)?;
    aes.decrypt(iv.as_slice().into(), data.as_slice()).map(Zeroizing::new).map_err(|_| Fail::Password)
}

/// N, r, p and salt, within limits: a file from elsewhere must not be able to take all the memory (128 bytes x N x r, 1 GB).
fn kdf(k: &Value) -> R<(u64, u32, u32, Vec<u8>)> {
    let n = |f: &str, d: u64| if k[f].is_null() { Some(d) } else { k[f].as_u64() };
    let salt = k["saltB64"].as_str().and_then(|s| B64.decode(s).ok()).filter(|s| s.len() >= 16);
    match (n("N", 16384), n("r", 8), n("p", 1), n("keyLen", 32), salt) {
        (Some(nn), Some(r), Some(p), Some(32), Some(salt)) if nn.is_power_of_two() && (1024..=1 << 20).contains(&nn) && (1..=32).contains(&r) && (1..=16).contains(&p) && nn * r <= 1 << 23 => Ok((nn, r as u32, p as u32, salt)),
        _ => Err(Fail::NotAVault),
    }
}

fn derive(secret: &str, (n, r, p, salt): &(u64, u32, u32, Vec<u8>)) -> R<Key> {
    let mut out = Zeroizing::new(vec![0; 32]);
    let p = scrypt::Params::new(n.ilog2() as u8, *r, *p, 32).map_err(|_| Fail::NotAVault)?;
    scrypt::scrypt(secret.as_bytes(), salt, &p, &mut out).map_err(|_| Fail::NotAVault)?;
    Ok(out)
}

fn wrap(key: &[u8], secret: &str) -> R<Value> {
    let (n, r, p) = KDF;
    let salt = random(16);
    let k = derive(secret, &(n, r, p, salt.clone()))?;
    Ok(json!({ "kdf": { "name": "scrypt", "saltB64": B64.encode(salt), "N": n, "r": r, "p": p, "keyLen": 32 }, "cipher": seal(&k, key) }))
}

fn unwrap(w: &Value, secret: &str) -> R<Key> {
    let key = unseal(&derive(secret, &kdf(&w["kdf"])?)?, &w["cipher"])?;
    if key.len() == 32 { Ok(key) } else { Err(Fail::NotAVault) }
}

/// The secret the recovery wrapper is sealed with. Version 1 kept 72 bits of the hash; only old files still use it.
fn from_words(words: &str, version: u64) -> Secret {
    let joined: Secret = words.split_whitespace().map(str::to_lowercase).collect::<String>().into();
    let mut s = B64.encode(sha2::Sha256::digest(joined.as_bytes()));
    if version < 2 {
        s.truncate(12);
    }
    s.into()
}

fn wrap_words(key: &[u8], words: &str) -> R<Value> {
    let mut w = wrap(key, &from_words(words, 2))?;
    w["derive"] = 2.into();
    Ok(w)
}

fn new_words() -> Secret {
    let mut w: Vec<String> = vec![];
    while w.len() < 16 {
        let x = format!("{}{}", PREFIXES[below(PREFIXES.len())], SUFFIXES[below(SUFFIXES.len())]);
        if !w.contains(&x) {
            w.push(x);
        }
    }
    w.join(" ").into()
}

/// The first word typed that is none of DarkHub's, and its place: a slip of the finger, seen before trying to open.
pub fn odd_word(typed: &str) -> Option<(usize, &str)> {
    let last = typed.split_whitespace().count();
    typed.split_whitespace().enumerate().map(|(n, w)| (n + 1, w)).find(|(n, w)| {
        let done = *n < last || w.len() >= 5 || typed.ends_with(char::is_whitespace); // all of them have five letters
        let w = w.to_lowercase();
        done && !w.get(..2).zip(w.get(2..)).is_some_and(|(a, b)| PREFIXES.contains(&a) && SUFFIXES.contains(&b))
    })
}

fn seal_data(o: &Open) -> Value {
    // sized ahead: a buffer that grows leaves its old copy, with passwords, in memory
    let size: usize = o.entries.iter().chain(&o.draft).map(|e| 400 + 2 * (e.site.len() + e.username.len() + e.password.len() + e.notes.len() + e.totp.len()) + e.previous.iter().map(|x| 60 + 2 * x.0.len()).sum::<usize>()).sum();
    let mut b = Zeroizing::new(Vec::with_capacity(size + 1024));
    serde_json::to_writer(&mut *b, &Data(o)).expect("text and numbers always serialize");
    json!({ "cipher": seal(&o.key, &b) })
}

pub fn read_file(path: &Path) -> R<Value> {
    if std::fs::metadata(path)?.len() > MAX_FILE {
        return Err(Fail::NotAVault);
    }
    check(&std::fs::read(path)?)
}

/// Accepts only something that has the parts of a vault with safe parameters.
fn check(bytes: &[u8]) -> R<Value> {
    let v: Value = serde_json::from_slice(bytes).map_err(|_| Fail::NotAVault)?;
    let c = &v["data"]["cipher"];
    if v["version"] != 1 || !["ivB64", "tagB64", "dataB64"].iter().all(|k| c[*k].is_string()) {
        return Err(Fail::NotAVault);
    }
    kdf(&v["wrappers"]["master"]["kdf"])?;
    Ok(v)
}

/// On disk before it replaces the old file: a power cut must not cost the vault.
fn write_file(path: &Path, v: &Value) -> R<()> {
    let b = serde_json::to_vec_pretty(v).map_err(|e| Fail::Io(e.to_string()))?;
    if b.len() as u64 > MAX_FILE {
        return Err(Fail::TooBig);
    }
    Ok(write_atomic(path, &b)?)
}

/// What is inside the data: the entries, the draft and what another version stores.
fn read_data(key: &[u8], file: &Value) -> R<(Vec<Entry>, Option<Entry>, Map<String, Value>)> {
    let plain = unseal(key, &file["data"]["cipher"])?;
    let Ok(Value::Object(mut rest)) = serde_json::from_slice(&plain) else { return Err(Fail::NotAVault) };
    let draft = rest.shift_remove("draft").and_then(Entry::read);
    let entries = match rest.shift_remove("entries") {
        Some(Value::Array(a)) => a.into_iter().map(Entry::read).collect::<Option<Vec<_>>>().ok_or(Fail::NotAVault)?,
        None => vec![],
        _ => return Err(Fail::NotAVault),
    };
    Ok((entries, draft, rest))
}

impl Open {
    /// What another copy of DarkHub, or the person, put in the file since it was opened is what counts: a change is made over
    /// it, never over what is remembered here. A vault with another key is not touched.
    fn follow(&mut self, file: &Value) -> R<()> {
        let seal = &file["data"]["cipher"]["tagB64"];
        if *seal == self.seal {
            return Ok(());
        }
        let (entries, draft, rest) = read_data(&self.key, file).map_err(|_| Fail::Changed)?;
        (self.entries, self.rest, self.seal) = (entries, rest, seal.clone());
        self.draft = self.draft.take().or(draft);
        Ok(())
    }
}

fn work(k: &Value) -> u64 {
    ["N", "r", "p"].iter().map(|f| k[*f].as_u64().unwrap_or(0)).product()
}

/// The slow part of opening, away from the lock that the page and the browser bridge share.
pub struct Opened {
    open: Open,
    wrapper: Option<(&'static str, Value)>,
}

pub fn open_file(path: &Path, with: &With) -> R<Opened> {
    let file = read_file(path)?;
    let w = &file["wrappers"];
    let weak = |w: &Value| work(&w["kdf"]) < KDF.0 * u64::from(KDF.1) * u64::from(KDF.2);
    let (key, wrapper) = match with {
        With::Master(p) => {
            let key = unwrap(&w["master"], p)?;
            let up = if weak(&w["master"]) { Some(("master", wrap(&key, p)?)) } else { None };
            (key, up)
        }
        With::Words(words) => {
            let w = &w["recovery"];
            // marked version first; a file rewritten by an older build may have lost the mark
            let order = if w["derive"] == 2 { [2, 1] } else { [1, 2] };
            let mut last = Err(Fail::Password);
            for v in order {
                last = unwrap(w, &from_words(words, v)).map(|k| (k, v));
                if !matches!(last, Err(Fail::Password)) {
                    break;
                }
            }
            let (key, v) = last?;
            let up = if v == 1 || w["derive"] != 2 || weak(w) { Some(("recovery", wrap_words(&key, words)?)) } else { None };
            (key, up)
        }
    };
    // the key came out, so the password is the right one
    let (entries, draft, rest) = read_data(&key, &file).map_err(|_| Fail::Damaged)?;
    let seal = file["data"]["cipher"]["tagB64"].clone();
    Ok(Opened { open: Open { key, seal, entries, draft, rest, via_recovery: matches!(with, With::Words(_)) }, wrapper })
}

impl Vault {
    pub fn new(path: PathBuf) -> Self {
        Self { path, open: None, rev: 0 }
    }

    /// New vault; returns the recovery words, which exist only here.
    pub fn create(path: &Path, master: &str) -> R<Secret> {
        if master.chars().count() < MIN_MASTER {
            return Err(Fail::Short);
        }
        if path.exists() {
            return Err(Fail::Io("vault.dhv".into()));
        }
        let words = new_words();
        let open = Open { key: random(32).into(), seal: Value::Null, entries: vec![], draft: None, rest: Map::from_iter([("version".into(), 1.into()), ("createdAt".into(), now().into())]), via_recovery: false };
        write_file(path, &json!({ "version": 1, "createdAt": now(), "wrappers": { "master": wrap(&open.key, master)?, "recovery": wrap_words(&open.key, &words)? }, "data": seal_data(&open) }))?;
        Ok(words)
    }

    /// Puts an opened file in use and, when its protection was outdated, stores the stronger one after a backup.
    pub fn enter(&mut self, o: Opened) -> R<()> {
        self.open = Some(o.open);
        self.rev += 1;
        if let Some((name, w)) = o.wrapper {
            let mut f = read_file(&self.path)?;
            if let Some(o) = &mut self.open {
                o.follow(&f)?; // the new wrapper holds this key: it must be the one of the file
            }
            self.backup("kdf-upgrade")?;
            f["wrappers"][name] = w;
            write_file(&self.path, &f)?;
        }
        Ok(())
    }

    pub fn lock(&mut self) {
        self.open = None; // the key and the passwords are zeroed on drop
        self.rev += 1;
    }
    pub fn unlocked(&self) -> bool {
        self.open.is_some()
    }
    pub fn via_recovery(&self) -> bool {
        self.open.as_ref().is_some_and(|o| o.via_recovery)
    }
    pub fn entries(&self) -> &[Entry] {
        self.open.as_ref().map_or(&[], |o| &o.entries)
    }
    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries().iter().find(|e| e.id == id)
    }

    /// Applies a change and saves it. If saving fails, memory goes back to what the file has.
    fn change(&mut self, f: impl FnOnce(&mut Vec<Entry>)) -> R<()> {
        let o = self.open.as_mut().ok_or(Fail::Locked)?;
        self.rev += 1;
        let mut file = read_file(&self.path)?;
        o.follow(&file)?;
        let before = o.entries.clone();
        f(&mut o.entries);
        file["data"] = seal_data(o);
        let done = write_file(&self.path, &file).map(|()| o.seal = file["data"]["cipher"]["tagB64"].take());
        if done.is_err() {
            o.entries = before;
        }
        done
    }

    pub fn add(&mut self, d: Draft) -> R<()> {
        self.change(|e| e.push(made(d)))
    }
    /// What came from another program, all at once.
    pub fn add_all(&mut self, all: Vec<Draft>) -> R<()> {
        if !self.unlocked() {
            return Err(Fail::Locked);
        }
        self.backup("pre-csv")?;
        self.change(|e| e.extend(all.into_iter().map(made)))
    }

    pub fn update(&mut self, id: &str, d: Draft) -> R<()> {
        self.edit(id, |e| {
            e.site = d.site;
            e.username = d.username;
            e.notes = d.notes;
            e.totp = d.totp;
            if !d.password.is_empty() {
                e.renew(d.password);
            }
        })
    }

    pub fn set_password(&mut self, id: &str, password: Secret) -> R<()> {
        self.edit(id, |e| e.renew(password))
    }

    fn edit(&mut self, id: &str, f: impl FnOnce(&mut Entry)) -> R<()> {
        let mut found = false;
        self.change(|all| {
            if let Some(e) = all.iter_mut().find(|e| e.id == id) {
                f(e);
                e.rest.insert("updatedAt".into(), now().into());
                found = true;
            }
        })?;
        if found { Ok(()) } else { Err(Fail::Gone) }
    }

    pub fn remove(&mut self, id: &str) -> R<()> {
        self.change(|e| e.retain(|e| e.id != id))
    }

    /// Keeps what the form has inside the encrypted data, or drops it.
    pub fn keep_draft(&mut self, d: Option<(Option<String>, Draft)>) -> R<()> {
        let o = self.open.as_mut().ok_or(Fail::Locked)?;
        if d.is_none() && o.draft.is_none() {
            return Ok(());
        }
        let d = d.map(|(id, d)| Entry { id: id.unwrap_or_default(), site: d.site, username: d.username, password: d.password, notes: d.notes, totp: d.totp, previous: vec![], rest: Map::new() });
        let before = std::mem::replace(&mut o.draft, d);
        let r = self.change(|_| {});
        if let (Err(_), Some(o)) = (&r, &mut self.open) {
            o.draft = before;
        }
        r
    }
    pub fn draft(&self) -> Option<(Option<String>, Draft)> {
        let e = self.open.as_ref()?.draft.clone()?;
        Some(((!e.id.is_empty()).then_some(e.id), Draft { site: e.site, username: e.username, password: e.password, notes: e.notes, totp: e.totp }))
    }

    /// New password, new data key and new words.
    pub fn change_master(&mut self, current: &str, new: &str) -> R<Renewed> {
        if new.chars().count() < MIN_MASTER {
            return Err(Fail::Short);
        }
        self.rotate(current, new)
    }

    /// The old words stop working, also for who has them and a copy of the old data key.
    pub fn renew_words(&mut self, current: &str) -> R<Renewed> {
        if self.via_recovery() {
            return Err(Fail::Password); // nothing would check the password typed: a new one comes first
        }
        self.rotate(current, current)
    }

    /// The copies of this vault go too: the old password and the old words would still open them.
    fn rotate(&mut self, current: &str, new: &str) -> R<Renewed> {
        let o = self.open.as_mut().ok_or(Fail::Locked)?;
        let mut file = read_file(&self.path)?;
        self.rev += 1;
        o.follow(&file)?;
        if !o.via_recovery {
            unwrap(&file["wrappers"]["master"], current)?;
        }
        let words = new_words();
        let old = std::mem::replace(&mut o.key, random(32).into());
        let done = (|| {
            file["wrappers"] = json!({ "master": wrap(&o.key, new)?, "recovery": wrap_words(&o.key, &words)? });
            file["data"] = seal_data(o);
            write_file(&self.path, &file)
        })();
        if let Err(e) = done {
            o.key = old;
            return Err(e);
        }
        o.seal = file["data"]["cipher"]["tagB64"].take();
        o.via_recovery = false;
        // the vault is already saved: from here on nothing may hide the new words
        let (mut kept, mut stuck) = (0, 0);
        for c in self.backups() {
            if !read_file(&c.path).is_ok_and(|f| unseal(&old, &f["data"]["cipher"]).is_ok()) {
                kept += 1;
            } else if std::fs::remove_file(c.path).is_err() {
                stuck += 1;
            }
        }
        Ok(Renewed { words, kept, stuck })
    }

    pub fn export(&self, to: &Path) -> R<()> {
        read_file(&self.path)?;
        // in one step: a full USB drive must not cost the older copy that has this name
        Ok(write_atomic(to, &std::fs::read(&self.path)?)?)
    }

    /// Takes the place of the current vault, which is kept as a backup. `from` is only read.
    pub fn import(&mut self, from: &Path) -> R<()> {
        let v = read_file(from)?;
        if self.path.exists() {
            let now = std::fs::read(&self.path)?;
            // going back and forth between copies must not push the older ones out; the Electron edition spaces its JSON in its own way
            let json = |b: &[u8]| serde_json::from_slice::<Value>(b).ok();
            let parsed = json(&now);
            if !self.backups().iter().any(|c| std::fs::read(&c.path).is_ok_and(|b| b == now || parsed.is_some() && json(&b) == parsed)) {
                self.backup("pre-import")?;
            }
        }
        write_file(&self.path, &v)?;
        self.lock();
        Ok(())
    }

    /// Entries of another vault that are missing here, or newer there. Nothing here is removed. Returns how many came.
    pub fn merge(&mut self, other: Opened) -> R<usize> {
        let mine = &self.open.as_ref().ok_or(Fail::Locked)?.entries;
        let come: Vec<Entry> = other.open.entries.into_iter().filter(|o| match mine.iter().find(|e| e.id == o.id) {
            Some(e) => o.when() > e.when(),
            // an import by file gave it a new id: the same login is not brought twice
            None => !mine.iter().any(|e| (&e.site, &e.username, &e.password) == (&o.site, &o.username, &o.password)),
        }).collect();
        let n = come.len();
        if n > 0 {
            self.backup("pre-merge")?;
            self.change(|all| {
                for mut o in come {
                    match all.iter_mut().find(|e| e.id == o.id) {
                        Some(e) => {
                            if o.totp.is_empty() {
                                o.totp = std::mem::take(&mut e.totp);
                            }
                            // the password that leaves is one of the previous ones too
                            let mut old = std::mem::take(&mut e.previous);
                            old.push((std::mem::take(&mut e.password), now()));
                            o.remember(old);
                            *e = o;
                        }
                        None => all.push(o),
                    }
                }
            })?;
        }
        Ok(n)
    }

    /// Newest first.
    pub fn backups(&self) -> Vec<Copy> {
        let base = format!("{}.bak-", self.path.file_name().unwrap_or_default().to_string_lossy());
        let Some(Ok(rd)) = self.path.parent().map(std::fs::read_dir) else { return vec![] };
        let mut v: Vec<_> = rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&base)).filter_map(|e| Some(Copy { when: e.metadata().ok()?.modified().ok()?, path: e.path() })).collect();
        v.sort_by_key(|c| std::cmp::Reverse((c.when, c.path.clone())));
        v
    }

    fn backup(&self, why: &str) -> R<()> {
        let to = self.path.with_added_extension(format!("bak-{why}-{}", chrono::Utc::now().format("%Y-%m-%dT%H-%M-%S-%3fZ")));
        // written, not copied: a copy keeps the old date and would be the first one cleaned up
        write_atomic(&to, &std::fs::read(&self.path)?)?; // whole or not at all: half of one would push a good one out
        // each reason has its own limit: copies of the daily kinds must not push out one of another vault
        for c in self.backups().into_iter().filter(|c| c.path.to_string_lossy().contains(&format!(".bak-{why}-"))).skip(BACKUPS) {
            let _ = std::fs::remove_file(c.path); // one backup too many is harmless
        }
        Ok(())
    }
}

/// How many characters of a password make it harder to guess: "aaaaaaaa", "12345678" and the same few letters over and over are
/// long and are not strong.
pub fn telling(p: &str) -> usize {
    let c = Zeroizing::new(p.chars().collect::<Vec<char>>());
    let mut kinds = c.clone();
    kinds.sort_unstable();
    kinds.dedup();
    let steps = c.windows(2).filter(|w| u32::from(w[0]).abs_diff(w[1].into()) <= 1).count();
    (c.len() - if steps * 2 >= c.len() { steps } else { 0 }).min(kinds.len() * 2)
}

/// 0 to 100. The points are those of the Electron edition, over the characters that count.
pub fn strength(p: &str) -> u32 {
    let n = telling(p);
    let has = |f: fn(char) -> bool| p.chars().any(f);
    [(n >= 8, 20), (n >= 14, 20), (n >= 20, 15), (has(|c| c.is_ascii_lowercase()), 10), (has(|c| c.is_ascii_uppercase()), 10), (has(|c| c.is_ascii_digit()), 10), (has(|c| !c.is_ascii_alphanumeric()), 15)].iter().filter(|x| x.0).map(|x| x.1).sum()
}

/// The entries that have the same password: their places in `all`, group by group.
pub fn repeated(all: &[Entry]) -> Vec<Vec<usize>> {
    let mut by = std::collections::HashMap::<&str, Vec<usize>>::new(); // borrowed: no copy of a password is made
    for (n, e) in all.iter().enumerate().filter(|x| !x.1.password.is_empty()) {
        by.entry(&e.password).or_default().push(n);
    }
    let mut groups: Vec<_> = by.into_values().filter(|g| g.len() > 1).collect();
    groups.sort();
    groups
}

const SETS: [&str; 4] = ["abcdefghijklmnopqrstuvwxyz", "ABCDEFGHIJKLMNOPQRSTUVWXYZ", "0123456789", "!@#$%^&*()-_=+[]{};:,.?"];

/// Random password with at least one character of each chosen group.
pub fn generate(len: usize, on: [bool; 4]) -> Secret {
    let sets: Vec<&[u8]> = SETS.iter().zip(on).filter(|x| x.1).map(|x| x.0.as_bytes()).collect();
    let all = sets.concat();
    if all.is_empty() || len < sets.len() {
        return Secret::default();
    }
    loop {
        // drawing again, instead of forcing a character in, keeps every valid password equally likely
        let mut s = Secret::new(String::with_capacity(len));
        (0..len).for_each(|_| s.push(all[below(all.len())] as char));
        if sets.iter().all(|k| s.bytes().any(|c| k.contains(&c))) {
            return s;
        }
    }
}

/// Code of an authenticator (RFC 6238) from a base32 key or an `otpauth://totp/` link: the code, the seconds left and out of how many.
pub fn totp(key: &str, unix: u64) -> Option<(String, u64, u64)> {
    use hmac::{Hmac, Mac};
    let key = key.trim();
    let (mut secret, mut digits, mut period, mut alg) = (Secret::from(key.to_string()), 6u32, 30u64, "SHA1".to_string());
    if key.to_ascii_lowercase().starts_with("otpauth://") {
        let u = url::Url::parse(key).ok().filter(|u| u.host_str().is_some_and(|h| h.eq_ignore_ascii_case("totp")))?;
        secret = Secret::default();
        for (k, v) in u.query_pairs() {
            match &*k {
                "secret" => secret = v.into_owned().into(),
                "digits" => digits = v.parse().ok()?,
                "period" => period = v.parse().ok()?,
                "algorithm" => alg = v.to_ascii_uppercase(),
                _ => {}
            }
        }
    }
    let k = Zeroizing::new(crate::ciphers::base32_decode(&secret.replace('-', "")).ok().filter(|k| !k.is_empty())?);
    if !(6..=8).contains(&digits) || !(5..=300).contains(&period) {
        return None;
    }
    let msg = (unix / period).to_be_bytes();
    macro_rules! mac {
        ($h:ty) => {{
            let mut m = <Hmac<$h> as Mac>::new_from_slice(&k).ok()?;
            m.update(&msg);
            m.finalize().into_bytes().to_vec()
        }};
    }
    let h = match alg.as_str() {
        "SHA1" => mac!(sha1::Sha1),
        "SHA256" => mac!(sha2::Sha256),
        "SHA512" => mac!(sha2::Sha512),
        _ => return None,
    };
    let at = (h[h.len() - 1] & 15) as usize;
    let n = u32::from_be_bytes(h[at..at + 4].try_into().ok()?) & 0x7fff_ffff;
    Some((format!("{:0w$}", n % 10u32.pow(digits), w = digits as usize), period - unix % period, period))
}

const PREFIXES: [&str; 32] = ["ab", "ac", "ad", "al", "am", "an", "ar", "as", "be", "bi", "bo", "br", "ca", "ce", "ci", "co", "da", "de", "di", "do", "el", "en", "ex", "fa", "fi", "fo", "ga", "ge", "gi", "go", "ha", "he"];
const SUFFIXES: [&str; 63] = ["bar", "bel", "bon", "bus", "cad", "cal", "can", "car", "cel", "cen", "cer", "cis", "cor", "cos", "dam", "dan", "dar", "del", "den", "der", "din", "dor", "dos", "dur", "fal", "fan", "far", "fel", "fen", "fer", "fin", "fir", "fon", "for", "gan", "gar", "gel", "gen", "ger", "gil", "gin", "gir", "gon", "gor", "han", "har", "hel", "hen", "her", "hin", "hor", "ion", "jar", "jen", "jun", "kan", "kel", "ken", "ker", "kin", "kor", "lam", "len"];

#[cfg(test)]
pub mod tests {
    use super::*;
    const PW: &str = "senha inventada 1"; // made up, only for the fixtures

    pub struct Dir(pub PathBuf);
    impl Dir {
        pub fn new(n: &str) -> Self {
            let d = std::env::temp_dir().join(format!("dh-tools-{n}-{}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn fixture(d: &Dir, name: &str) -> Vault {
        let p = d.0.join("vault.dhv");
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name), &p).unwrap();
        Vault::new(p)
    }
    fn words() -> Secret {
        let j: Value = serde_json::from_str(include_str!("../tests/fixtures/js.json")).unwrap();
        j["words"].as_str().unwrap().to_string().into()
    }
    pub fn open(v: &mut Vault, with: With) -> R<()> {
        let o = open_file(&v.path, &with)?;
        v.enter(o)
    }
    fn master(p: &str) -> With {
        With::Master(p.to_string().into())
    }

    #[test]
    fn opens_and_keeps_what_the_electron_edition_wrote() {
        let d = Dir::new("strong");
        let mut v = fixture(&d, "vault-strong.json");
        assert_eq!(open(&mut v, master("errada mesmo")), Err(Fail::Password));
        open(&mut v, master(PW)).unwrap();
        assert_eq!(v.entries()[0].password.as_str(), "páss \"1\"");
        v.set_password("22222222-2222-4222-8222-222222222222", "novo".to_string().into()).unwrap();
        v.lock();
        assert!(v.entries().is_empty());
        open(&mut v, master(PW)).unwrap();
        assert_eq!(v.entries()[1].password.as_str(), "novo");
        // a field this version does not know survives
        assert_eq!(v.entries()[0].rest["future"]["n"].to_string(), "12345678901");
        assert!(v.backups().is_empty());
        assert!(!std::fs::read_to_string(&v.path).unwrap().contains("novo"));
    }
    #[test]
    fn the_previous_passwords_are_kept() {
        let d = Dir::new("previous");
        let mut v = fixture(&d, "vault-strong.json");
        let old = d.0.join("old.dhv");
        std::fs::copy(&v.path, &old).unwrap();
        open(&mut v, master(PW)).unwrap();
        let (id, first) = (v.entries()[0].id.clone(), v.entries()[0].password.to_string());
        let kept = |v: &Vault| v.get(&id).unwrap().previous.iter().map(|x| x.0.to_string()).collect::<Vec<_>>();
        v.set_password(&id, "p1".to_string().into()).unwrap();
        v.set_password(&id, "p1".to_string().into()).unwrap();
        v.update(&id, Draft { site: "a".into(), ..Default::default() }).unwrap(); // the password stays
        v.lock();
        open(&mut v, master(PW)).unwrap();
        assert!(kept(&v) == [first.clone()] && v.get(&id).unwrap().previous[0].1 > 0);
        // a newer one from another copy takes the place of this one, and nothing is forgotten
        let mut other = Vault::new(old.clone());
        open(&mut other, master(PW)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        other.set_password(&id, "de-la".to_string().into()).unwrap();
        assert_eq!(v.merge(open_file(&old, &master(PW)).unwrap()), Ok(1));
        assert!(v.get(&id).unwrap().password.as_str() == "de-la" && kept(&v).len() == 2 && kept(&v).contains(&"p1".to_string()) && kept(&v).contains(&first));
        for n in 0..9 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            v.set_password(&id, format!("n{n}").into()).unwrap();
        }
        assert_eq!(kept(&v), ["n7", "n6", "n5", "n4", "n3"]);
        v.add_all(vec![Draft { site: "b".into(), password: "x".to_string().into(), ..Default::default() }; 2]).unwrap();
        assert!(v.entries().len() == 4 && v.backups().iter().any(|c| c.path.to_string_lossy().contains("pre-csv")));
    }
    #[test]
    fn old_protection_is_upgraded_with_a_backup() {
        let d = Dir::new("old");
        let mut v = fixture(&d, "vault-old.json");
        open(&mut v, With::Words(format!("  {} ", words().to_uppercase()).into())).unwrap();
        assert!(v.via_recovery() && v.backups().len() == 1);
        let f = read_file(&v.path).unwrap();
        assert_eq!((&f["wrappers"]["recovery"]["derive"], work(&f["wrappers"]["recovery"]["kdf"])), (&json!(2), 1 << 20));
        open(&mut v, master(PW)).unwrap();
        assert_eq!(work(&read_file(&v.path).unwrap()["wrappers"]["master"]["kdf"]), 1 << 20);
        open(&mut v, With::Words(words())).unwrap();
        // after the words, the forgotten password is not asked; the old secrets and the backups are gone
        let new = v.change_master("", "outra senha 2").unwrap();
        assert!(v.backups().is_empty() && !v.via_recovery());
        assert_eq!(open(&mut v, master(PW)), Err(Fail::Password));
        assert_eq!(open(&mut v, With::Words(words())), Err(Fail::Password));
        assert_eq!((new.kept, new.stuck), (0, 0));
        open(&mut v, With::Words(new.words)).unwrap();
        assert_eq!(v.entries().len(), 2);
    }
    #[test]
    fn merging_adds_what_is_missing_and_removes_nothing() {
        let d = Dir::new("merge");
        let mut v = fixture(&d, "vault-strong.json");
        let old = d.0.join("old.dhv");
        std::fs::copy(&v.path, &old).unwrap();
        open(&mut v, master(PW)).unwrap();
        let (first, second) = (v.entries()[0].id.clone(), v.entries()[1].id.clone());
        v.remove(&first).unwrap();
        v.set_password(&second, "mais nova".to_string().into()).unwrap();
        v.add(Draft { site: "so-aqui".into(), password: "x".to_string().into(), ..Default::default() }).unwrap();
        assert_eq!(v.merge(open_file(&old, &master(PW)).unwrap()), Ok(1));
        assert_eq!(v.merge(open_file(&old, &master(PW)).unwrap()), Ok(0));
        assert_eq!((v.entries().len(), v.get(&second).unwrap().password.as_str(), v.get(&first).is_some()), (3, "mais nova", true));
        v.lock();
        open(&mut v, master(PW)).unwrap();
        assert_eq!(v.entries().len(), 3);
    }
    #[test]
    fn life_of_a_vault() {
        let d = Dir::new("life");
        let p = d.0.join("vault.dhv");
        assert_eq!(Vault::create(&p, "curta").err(), Some(Fail::Short));
        let w = Vault::create(&p, PW).unwrap();
        assert_eq!((w.split(' ').count(), odd_word(&w.to_uppercase())), (16, None));
        assert_eq!((odd_word("abbar acb"), odd_word("abbar acb "), odd_word("abbar é")), (None, Some((2, "acb")), None));
        assert!(Vault::create(&p, PW).is_err());
        let mut v = Vault::new(p);
        assert_eq!(v.add(Draft::default()), Err(Fail::Locked));
        open(&mut v, master(PW)).unwrap();
        v.add(Draft { site: "a.com".into(), password: "p1".to_string().into(), totp: "JBSWY3DP".to_string().into(), ..Default::default() }).unwrap();
        let id = v.entries()[0].id.clone();
        v.update(&id, Draft { site: "b.com".into(), ..Default::default() }).unwrap();
        assert_eq!((v.get(&id).unwrap().site.as_str(), v.get(&id).unwrap().password.as_str()), ("b.com", "p1"));
        assert_eq!(v.change_master("errada", "outra senha"), Err(Fail::Password));
        let copy = d.0.join("copy.dhv");
        v.export(&copy).unwrap();
        v.remove(&id).unwrap();
        assert!(v.entries().is_empty());
        std::fs::write(d.0.join("junk"), b"{}").unwrap();
        assert_eq!(v.import(&d.0.join("junk")), Err(Fail::NotAVault));
        v.import(&copy).unwrap();
        assert!(!v.unlocked() && v.backups().len() == 1);
        open(&mut v, master(PW)).unwrap();
        assert_eq!(v.entries().len(), 1);
    }
    #[test]
    fn copies_of_another_vault_stay_and_new_words_change_the_key() {
        let d = Dir::new("copies");
        let mut v = fixture(&d, "vault-strong.json");
        let other = d.0.join("other.dhv");
        let its_words = Vault::create(&other, "senha do outro").unwrap();
        v.import(&other).unwrap();
        open(&mut v, master("senha do outro")).unwrap();
        v.backup("pre-merge").unwrap();
        // a program that holds a copy open must not cost the new words
        let held = v.backups().into_iter().find(|c| c.path.to_string_lossy().contains("pre-merge")).unwrap().path;
        let hold = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(&held).unwrap();
        assert_eq!(v.renew_words("errada mesmo"), Err(Fail::Password));
        let new = v.renew_words("senha do outro").unwrap();
        assert_eq!((new.kept, new.stuck), (1, 1));
        drop(hold);
        assert!(open_file(&held, &With::Words(its_words.clone())).is_ok());
        assert_eq!(open(&mut v, With::Words(its_words)), Err(Fail::Password));
        open(&mut v, With::Words(new.words)).unwrap();
        assert_eq!(v.renew_words("qualquer uma"), Err(Fail::Password));
        // a damaged vault: the first one comes back, and the damaged file is kept as it was
        std::fs::write(&v.path, "estragado").unwrap();
        let first = v.backups().into_iter().find(|c| c.path.to_string_lossy().contains("pre-import")).unwrap().path;
        v.import(&first).unwrap();
        open(&mut v, master(PW)).unwrap();
        assert!(v.entries().len() == 2 && v.backups().iter().any(|c| std::fs::read(&c.path).unwrap() == b"estragado"));
        let n = v.backups().len();
        v.import(&first).unwrap();
        assert_eq!(v.backups().len(), n);
    }
    /// Two copies of DarkHub on the same file: what one saves is not undone by the other, and a new key is never mixed with the old one.
    #[test]
    fn two_copies_do_not_lose_what_the_other_saved() {
        let d = Dir::new("two");
        let mut a = fixture(&d, "vault-strong.json");
        let mut b = Vault::new(a.path.clone());
        open(&mut a, master(PW)).unwrap();
        open(&mut b, master(PW)).unwrap();
        let new = |site: &str| Draft { site: site.into(), password: "x".to_string().into(), ..Default::default() };
        let gone = a.entries()[0].id.clone();
        a.add(new("do-a")).unwrap();
        a.remove(&gone).unwrap();
        b.add(new("do-b")).unwrap();
        let sites = |v: &Vault| v.entries().iter().map(|e| e.site.clone()).collect::<Vec<_>>();
        assert!(sites(&b).ends_with(&["do-a".into(), "do-b".into()]) && b.entries().len() == 3 && b.get(&gone).is_none());
        // what is not there any more cannot be said to be saved
        assert_eq!(b.set_password(&gone, "y".to_string().into()), Err(Fail::Gone));
        // the other changes the password with what was saved here
        let words = a.change_master(PW, "outra senha 2").unwrap().words;
        assert_eq!(a.entries().len(), 3);
        let file = std::fs::read(&a.path).unwrap();
        assert_eq!((b.add(new("tarde")), b.renew_words(PW)), (Err(Fail::Changed), Err(Fail::Changed)));
        assert!(std::fs::read(&a.path).unwrap() == file && b.entries().len() == 3);
        open(&mut b, With::Words(words)).unwrap();
        b.add(new("tarde")).unwrap();
        assert_eq!(b.entries().len(), 4);
    }
    /// A disk that refuses to write: what was there stays whole, and nothing half written is left.
    #[test]
    fn a_failed_write_changes_nothing() {
        let d = Dir::new("full");
        let mut v = fixture(&d, "vault-strong.json");
        open(&mut v, master(PW)).unwrap();
        let (file, to) = (std::fs::read(&v.path).unwrap(), d.0.join("copy.dhv"));
        std::fs::write(&to, "a mais velha").unwrap();
        let hold = |p: &Path| std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(p).unwrap();
        let held = (hold(&v.path), hold(&to));
        assert!(matches!(v.add(Draft { site: "a".into(), ..Default::default() }), Err(Fail::Io(_))) && v.export(&to).is_err());
        drop(held);
        assert!(std::fs::read(&v.path).unwrap() == file && std::fs::read(&to).unwrap() == b"a mais velha" && v.entries().len() == 2);
        assert!(!std::fs::read_dir(&d.0).unwrap().flatten().any(|e| e.path().extension().is_some_and(|x| x == "tmp")));
        v.export(&to).unwrap();
        assert!(open_file(&to, &master(PW)).is_ok());
    }
    #[test]
    fn a_draft_survives_the_lock_encrypted() {
        let d = Dir::new("draft");
        let mut v = fixture(&d, "vault-strong.json");
        open(&mut v, master(PW)).unwrap();
        v.keep_draft(Some((None, Draft { password: "gerada-agora".to_string().into(), ..Default::default() }))).unwrap();
        v.lock();
        assert!(v.draft().is_none() && !std::fs::read_to_string(&v.path).unwrap().contains("gerada-agora"));
        open(&mut v, master(PW)).unwrap();
        let (id, form) = v.draft().unwrap();
        assert!(id.is_none() && form.password.as_str() == "gerada-agora" && v.entries().len() == 2);
        v.keep_draft(None).unwrap();
        open(&mut v, master(PW)).unwrap();
        assert!(v.draft().is_none());
    }
    #[test]
    fn a_file_cannot_ask_for_absurd_work() {
        let k = |n: u64, r: u64, salt: &str| kdf(&json!({ "saltB64": salt, "N": n, "r": r, "p": 1, "keyLen": 32 })).is_ok();
        let salt = "AAAAAAAAAAAAAAAAAAAAAA==";
        assert!(k(16384, 8, salt));
        assert!(k(1 << 20, 8, salt) && !k(1 << 20, 32, salt), "1 GB is the limit");
        assert!(!k(1 << 30, 8, salt) && !k(1000, 8, salt) && !k(16384, 99, salt) && !k(16384, 8, "AAAA"));
    }
    #[test]
    fn codes_of_rfc_6238() {
        let k = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        let link = format!("otpauth://totp/x:y?secret={k}&digits=8&period=30");
        assert_eq!(totp(&link, 59).unwrap(), ("94287082".into(), 1, 30));
        assert_eq!(totp(&link, 1111111109).unwrap().0, "07081804");
        assert_eq!(totp(&k.to_lowercase(), 59).unwrap().0, "287082");
        assert!(totp("não é base32!", 0).is_none() && totp("", 0).is_none() && totp("otpauth://hotp/x?secret=GEZDGNBV", 0).is_none());
    }
    #[test]
    fn repeated_passwords_are_grouped() {
        let d = Dir::new("same");
        let mut v = fixture(&d, "vault-strong.json");
        open(&mut v, master(PW)).unwrap();
        assert!(repeated(v.entries()).is_empty());
        let before = v.rev;
        for (site, p) in [("a", "igual"), ("b", "outra"), ("c", "igual"), ("d", ""), ("e", "")] {
            v.add(Draft { site: site.into(), password: p.to_string().into(), ..Default::default() }).unwrap();
        }
        assert!(repeated(v.entries()) == [[2, 4]] && v.rev > before && v.entries()[2].when() > 0);
    }
    #[test]
    fn generated_passwords() {
        let p = generate(12, [true; 4]);
        assert!(p.len() == 12 && SETS.iter().all(|s| p.chars().any(|c| s.contains(c))));
        assert!(generate(9, [false, false, true, false]).bytes().all(|b| b.is_ascii_digit()));
        assert!(generate(9, [false; 4]).is_empty());
        assert_eq!((strength("abc"), strength(&generate(20, [true; 4]))), (10, 100));
        // long is not strong
        assert!(["aaaaaaaaaaaaaaaaaaaa", "12345678901234567890", "abcdefghijklmnop", "98765432109876", ""].iter().all(|p| strength(p) < WEAK));
        assert!(strength("Aa1!Aa1!Aa1!Aa1!Aa1!") < 70);
        assert_eq!((strength("senha inventada 1"), telling("a"), telling("ab1c")), (75, 1, 4));
        assert!((0..50).all(|_| telling(&generate(20, [true; 4])) == 20));
    }
    /// The right password with damaged passwords inside is not "wrong password": the person would look for another one for ever.
    #[test]
    fn a_damaged_vault_is_not_a_wrong_password() {
        let d = Dir::new("damaged");
        let v = fixture(&d, "vault-strong.json");
        let good = read_file(&v.path).unwrap();
        for part in ["dataB64", "tagB64", "ivB64"] {
            let mut f = good.clone();
            let mut b = B64.decode(f["data"]["cipher"][part].as_str().unwrap()).unwrap();
            b[3] ^= 1;
            f["data"]["cipher"][part] = B64.encode(b).into();
            write_file(&v.path, &f).unwrap();
            assert_eq!(open_file(&v.path, &master(PW)).err(), Some(Fail::Damaged), "{part}");
            assert_eq!(open_file(&v.path, &With::Words(words())).err(), Some(Fail::Damaged), "{part}");
            assert_eq!(open_file(&v.path, &master("errada mesmo")).err(), Some(Fail::Password), "{part}");
        }
        std::fs::write(&v.path, &serde_json::to_vec(&good).unwrap()[..900]).unwrap(); // cut short
        assert_eq!(open_file(&v.path, &master(PW)).err(), Some(Fail::NotAVault));
        std::fs::write(&v.path, "").unwrap();
        assert_eq!(open_file(&v.path, &master(PW)).err(), Some(Fail::NotAVault));
    }
    /// A vault that DarkHub would not read again is never written.
    #[test]
    fn a_vault_too_big_to_open_is_not_saved() {
        let d = Dir::new("big");
        let mut v = fixture(&d, "vault-strong.json");
        open(&mut v, master(PW)).unwrap();
        let (before, n) = (std::fs::read(&v.path).unwrap(), v.entries().len());
        assert_eq!(v.add(Draft { site: "a".into(), notes: "x".repeat(50 << 20).into(), ..Default::default() }), Err(Fail::TooBig));
        assert!(std::fs::read(&v.path).unwrap() == before && v.entries().len() == n);
        v.add(Draft { site: "b".into(), ..Default::default() }).unwrap(); // and it goes on working
        v.lock();
        open(&mut v, master(PW)).unwrap();
        assert_eq!(v.entries().len(), n + 1);
    }
}
