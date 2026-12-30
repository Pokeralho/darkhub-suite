//! What the page asks of the engine (the one of DarkHub.Cleaner.exe, linked in), and our own files: the downloaded list and the
//! backups of the registry. Nothing here runs on the thread of the window.
use cleaner_core::Watch;
use dh_core::i18n::{I18n, Lang};
use dh_core::work::{self, Out};
use dh_core::{nav, proc, settings, sys, web};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::time::Duration;

const WINAPP2_URL: &str = "https://content.thewebatom.net/files/winapp2.ini";
const WINAPP2_MAX: u64 = 16 << 20;
pub const BROWSERS: [(&str, &str); 5] = [("chrome", "Chrome"), ("edge", "Edge"), ("brave", "Brave"), ("firefox", "Firefox"), ("zen", "Zen")];
/// What Windows Update downloaded.
const UPDATES: &str = "dh:wu-download";
pub const BIN: &str = "dh:recycle-bin";

/// Where our files are. The tests have their own.
#[derive(Clone)]
pub struct Places {
    /// Ours in the folder of the person: the downloaded list, and the backups that older versions made.
    pub dir: PathBuf,
    pub electron: PathBuf,
    /// The backups of now. `None`: the folder where only administrators write, because DarkHub puts them back as one.
    pub backups: Option<PathBuf>,
    /// Only the tests fill it: `--test-root <folder>`.
    pub extra: Vec<String>,
}
impl Default for Places {
    fn default() -> Self {
        Self { dir: settings::data_dir().join("cleaner"), electron: settings::electron_dir().join("cleaner"), backups: None, extra: vec![] }
    }
}
const BACKUPS: &str = "cleaner-backups";
impl Places {
    /// The arguments with which the engine also reads the downloaded list.
    fn list(&self) -> Vec<String> {
        let f = self.dir.join("winapp2.ini");
        let own = if f.exists() { vec!["--winapp2".into(), f.to_string_lossy().into_owned()] } else { vec![] };
        [self.extra.clone(), own].concat()
    }
    /// Makes the folder when it is not there yet.
    fn backups(&self) -> Result<PathBuf, String> {
        match &self.backups {
            Some(d) => std::fs::create_dir_all(d).map(|()| d.clone()).map_err(|e| e.to_string()),
            None => sys::admin_dir(BACKUPS),
        }
    }
    /// The folder to open for the person: the one of now, or the old one while there is no other.
    pub fn shown(&self) -> PathBuf {
        let new = self.backups.clone().unwrap_or_else(|| PathBuf::from(std::env::var_os("ProgramData").unwrap_or(r"C:\ProgramData".into())).join(format!("DarkHub-{BACKUPS}")));
        if new.exists() { new } else { self.dir.join("backups") }
    }
}

// ---- the engine

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn n(v: &Value, k: &str) -> u64 {
    v[k].as_u64().unwrap_or(0)
}
fn list(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
/// The engine says everything in Portuguese.
fn english(s: &str) -> String {
    const SAYS: [(&str, &str); 20] = [
        ("a Lixeira recebeu itens depois da análise, e nada saiu dela: confira o novo tamanho e apague de novo", "the Recycle Bin got more items after the analysis, and nothing left it: check the new size and delete again"),
        ("não foi possível ler a Lixeira", "the Recycle Bin could not be read"),
        ("o Windows não esvaziou a Lixeira", "Windows did not empty the Recycle Bin"),
        ("item órfão da Lixeira, sem registro", "orphan of the Recycle Bin, without a record"),
        ("em uso, não apagado", "in use, not deleted"),
        ("link ou junção no caminho, ou pasta presa por outro programa", "link or junction in the path, or folder held by another program"),
        ("link ou junção no caminho", "link or junction in the path"),
        ("caminho não é absoluto em uma unidade local", "not a full path on a local drive"),
        ("caminho com '..'", "path with '..'"),
        ("padrão inválido", "invalid pattern"),
        ("fora das pastas permitidas (AppData, Temp, ProgramData, logs do Windows)", "outside the allowed folders (AppData, Temp, ProgramData, Windows logs)"),
        ("pasta protegida", "protected folder"),
        ("nome de pasta que o Windows lê de outro jeito", "folder name that Windows reads in another way"),
        ("pasta do sistema em ProgramData", "system folder in ProgramData"),
        ("apagaria a pasta raiz inteira", "it would delete the whole root folder"),
        ("apagaria a pasta inteira de um programa (só caches e logs são aceitos)", "it would delete the whole folder of a program (only caches and logs are accepted)"),
        ("variável no meio do caminho", "variable in the middle of the path"),
        ("variável desconhecida", "unknown variable"),
        ("dados pessoais protegidos (senhas, chaves, favoritos)", "protected personal data (passwords, keys, bookmarks)"),
        ("acesso negado (execute como administrador)", "access denied"),
    ];
    SAYS.iter().fold(s.into(), |s: String, (pt, en)| s.replace(pt, en))
}
/// What the engine says, in the language of the person.
fn said(lang: Lang, s: &str) -> String {
    if lang == Lang::En { english(s) } else { s.into() }
}
/// The answer, or what went wrong.
fn answer(v: Value) -> Result<Value, String> {
    if v["ok"] == true { Ok(v) } else { Err(said(settings::lang(), text(&v, "error").trim())) }
}
fn call(args: &[&str], extra: &[String], watch: &Watch) -> Value {
    let a: Vec<String> = args.iter().map(|s| s.to_string()).chain(extra.iter().cloned()).collect();
    cleaner_core::execute_watched(&a, watch).1
}
fn with_ids(args: &[&str], ids: &BTreeSet<String>, extra: &[String], watch: &Watch) -> Value {
    call(&[args, &["--ids", &json!(ids).to_string()]].concat(), extra, watch)
}

/// Something to clean that this PC has.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    name: String,
    /// The name as it is searched.
    pub plain: String,
    pub group: String,
    /// Of DarkHub, and not of the downloaded list.
    pub own: bool,
    warning: String,
    /// Its rule names cookies, history or sessions.
    personal: bool,
    /// The folders, each with what goes in it and whether the ones inside count too.
    pub rules: Vec<(PathBuf, String, bool)>,
    /// What the engine does not accept, and why.
    pub refused: Vec<(String, String)>,
}
impl Item {
    /// The texts of our own items are in the catalogue; the ones of the list come with it.
    fn label(&self, t: &I18n, end: &str) -> Option<String> {
        let key = format!("cleaner.builtin.{}{end}", self.id.strip_prefix("dh:")?);
        let s = t.t(&key);
        (s != key).then(|| s.into())
    }
    pub fn name(&self, t: &I18n) -> String {
        self.label(t, "").unwrap_or_else(|| self.name.clone())
    }
    /// It may take away cookies, history or sessions: `found` may have met some that the rule does not name.
    pub fn personal(&self, found: Option<&Found>) -> bool {
        self.personal || found.is_some_and(|f| f.personal)
    }
    /// The reason to think twice, whole.
    pub fn warning(&self, t: &I18n, found: Option<&Found>) -> Option<String> {
        if found.is_some_and(|f| f.waits) {
            return Some(t.tx("Uma atualização do Windows ainda precisa destes arquivos. Sem eles, o Windows baixa tudo de novo.", "A Windows update still needs these files. Without them, Windows downloads everything again.").into());
        }
        if self.personal(found) {
            return Some(t.tx("Apaga cookies, histórico ou sessões. Você pode sair das suas contas e perder as abas abertas.", "Deletes cookies, history or sessions. You may be signed out of your accounts and lose your open tabs.").into());
        }
        (!self.warning.is_empty()).then(|| self.label(t, ".warn").unwrap_or_else(|| self.warning.clone()))
    }
    /// Nothing to warn about, as far as the rule tells.
    pub fn harmless(&self) -> bool {
        self.warning.is_empty() && !self.personal
    }
}

pub fn items(v: &Value) -> Vec<Item> {
    let lang = settings::lang();
    list(&v["targets"]).iter().map(|x| {
        let name = text(x, "name").to_string();
        let what = |r: &Value| list(&r["patterns"]).iter().filter_map(Value::as_str).collect::<Vec<_>>().join("; ");
        Item {
            id: text(x, "id").into(), plain: nav::plain(&name), name, group: text(x, "category").into(), own: text(x, "source") == "builtin", warning: text(x, "warning").into(), personal: x["personal"] == true,
            rules: list(&x["rules"]).iter().map(|r| (text(r, "dir").into(), what(r), r["recurse"] == true)).collect(),
            refused: list(&x["rejected"]).iter().map(|r| (text(r, "rule").into(), said(lang, text(r, "reason")))).collect(),
        }
    }).collect()
}

/// What an item holds, or what became of it in a cleaning.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Found {
    /// When it was counted, in milliseconds since 1970: a cleaning leaves what came later.
    pub at: u64,
    pub files: u64,
    pub bytes: u64,
    /// In use, or Windows did not allow it.
    pub left: u64,
    /// Protected, too new, or a link.
    pub kept: u64,
    pub personal: bool,
    /// An update of Windows still needs it.
    pub waits: bool,
    pub sample: Vec<String>,
    pub error: String,
}
fn founds(v: &Value) -> Vec<(String, Found)> {
    let lang = settings::lang();
    list(&v["targets"]).iter().map(|x| {
        let refused = list(&x["refused"]).first().map_or("", |r| text(r, "reason"));
        let error = if text(x, "error").is_empty() { refused } else { text(x, "error") };
        let f = Found { at: n(v, "at"), files: n(x, "files"), bytes: n(x, "bytes"), left: n(x, "locked") + n(x, "denied"), kept: n(x, "protected") + n(x, "recent") + n(x, "links"), personal: n(x, "personal") > 0, waits: false, sample: list(&x["sample"]).iter().filter_map(Value::as_str).map(|s| if text(x, "id") == BIN { said(lang, s) } else { s.into() }).collect(), error: said(lang, error) };
        (text(x, "id").to_string(), f)
    }).collect()
}

/// How much is in each one. Only reads. Nothing when it was stopped: the sizes of half a count are not real.
pub fn count(at: &Places, ids: &BTreeSet<String>, watch: &Watch) -> Vec<(String, Found)> {
    let listed = ids.iter().any(|i| i.starts_with("w2:"));
    let v = with_ids(&["clean", "--sample", "40"], ids, &if listed { at.list() } else { at.extra.clone() }, watch);
    if v["cancelled"] == true {
        return vec![];
    }
    let v = match answer(v) {
        Ok(v) => v,
        Err(error) => return ids.iter().map(|i| (i.clone(), Found { error: error.clone(), ..Default::default() })).collect(),
    };
    let mut l = founds(&v);
    // what is no longer there holds nothing
    let gone: Vec<_> = ids.iter().filter(|i| !l.iter().any(|x| x.0 == **i)).map(|i| (i.clone(), Found { at: n(&v, "at"), ..Default::default() })).collect();
    l.extend(gone);
    if at.extra.is_empty() && let Some((_, f)) = l.iter_mut().find(|x| x.0 == UPDATES && x.1.files > 0) {
        f.waits = update_waits();
    }
    l
}

/// Windows is installing an update, has one downloaded or waits for a restart: what it downloaded is in use, even when nothing holds
/// it open. The same question as the one of the home page (`temp::updates`). Asks Windows without going online; without an answer it
/// counts as waiting.
fn update_waits() -> bool {
    const ASK: &str = r#"$c='HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion'
$w=[bool](Get-Process TiWorker -ErrorAction SilentlyContinue) -or (Test-Path "$c\WindowsUpdate\Auto Update\RebootRequired") -or (Test-Path "$c\Component Based Servicing\RebootPending")
if(!$w -and (Get-ItemProperty HKLM:\SYSTEM\CurrentControlSet\Services\wuauserv).Start -ne 4){$s=(New-Object -ComObject Microsoft.Update.Session).CreateUpdateSearcher();$s.Online=$false;$w=@($s.Search('IsInstalled=0').Updates|Where-Object{$_.IsDownloaded}).Count -gt 0}
"DH|$w""#;
    proc::ps(ASK, Duration::from_secs(60)).map_or(true, |o| !o.lines().any(|l| l.trim() == "DH|False"))
}

/// A piece of what the page shows, as soon as it is known.
pub enum News {
    /// What this PC has of our own list.
    Items(Vec<Item>),
    /// The same of the downloaded one, and how many of its rules the engine refused.
    More(Vec<Item>, u64),
    Found(Vec<(String, Found)>),
    Files(Files),
    Failed(String),
}

/// Everything there is to clean and how much is in each of our own items; also in `mine`, the ones of the list that the person ticked.
pub fn look(out: &Out<News>, at: &Places, watch: &Watch, mine: &BTreeSet<String>) {
    work::quiet();
    let own = match answer(call(&["targets"], &at.extra, watch)) {
        Ok(v) => items(&v),
        Err(e) => {
            out.send(News::Failed(e));
            return;
        }
    };
    let ids: Vec<String> = own.iter().map(|x| x.id.clone()).collect();
    out.send(News::Items(own));
    std::thread::scope(|s| {
        s.spawn(|| {
            work::quiet();
            let files = Files::read(at);
            let listed = files.list.is_some();
            out.send(News::Files(files));
            if listed {
                out.send(programs(at, watch).map_or_else(News::Failed, |(l, refused)| News::More(l, refused)));
            }
            if !mine.is_empty() {
                out.send(News::Found(count(at, mine, watch)));
            }
        });
        work::each(ids, 3, |id| out.send(News::Found(count(at, &[id].into(), watch))) && !watch.cancel.load(Relaxed));
    });
}
/// The programs of the downloaded list that this PC has, and how many rules of the list are not accepted. Takes a moment.
pub fn programs(at: &Places, watch: &Watch) -> Result<(Vec<Item>, u64), String> {
    let v = answer(call(&["targets"], &at.list(), watch))?;
    Ok((items(&v).into_iter().filter(|x| !x.own).collect(), n(&v["stats"], "rejected_rules")))
}

/// How a cleaning ended.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Done {
    pub files: u64,
    pub bytes: u64,
    pub left: u64,
    /// The person stopped it before the end.
    pub stopped: bool,
    pub each: Vec<(String, Found)>,
}
/// Deletes what the last count of these items saw: what was made or changed later stays. `bin`: when the Recycle Bin was counted, which
/// is only emptied as it was then.
pub fn clean(at: &Places, ids: &BTreeSet<String>, before: u64, bin: u64, shred: u32, watch: &Watch) -> Result<Done, String> {
    let [before, bin, shred] = [before, bin, u64::from(shred)].map(|n| n.to_string());
    let v = answer(with_ids(&["clean", "--sample", "40", "--apply", "--before", &before, "--bin-before", &bin, "--shred", &shred], ids, &at.list(), watch))?;
    let each = founds(&v);
    Ok(Done { files: n(&v["total"], "files"), bytes: n(&v["total"], "bytes"), left: each.iter().map(|x| x.1.left).sum(), stopped: v["cancelled"] == true, each })
}

// ---- the databases of the browsers

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Db {
    Ready,
    Compacted,
    InUse,
    Broken,
    Failed,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Database {
    pub browser: String,
    pub profile: String,
    pub path: PathBuf,
    pub bytes: u64,
    /// Empty space in it, or what it lost when it was compacted.
    pub free: u64,
    pub state: Db,
    pub error: String,
}
/// How much empty space is in the databases of these browsers; with `apply` rebuilds them without it.
pub fn compact(at: &Places, browsers: &[&str], apply: bool) -> Result<Vec<Database>, String> {
    let which = browsers.join(",");
    let v = answer(call(&[&["browsers", "--browser", &which][..], if apply { &["--apply"] } else { &[] }].concat(), &at.extra, &Watch::default()))?;
    Ok(list(&v["databases"]).iter().map(|x| Database {
        browser: text(x, "browser").into(), profile: text(x, "profile").into(), path: text(x, "path").into(), bytes: n(x, "bytes"), free: n(x, if apply { "saved" } else { "reclaimable" }), error: text(x, "error").into(),
        state: match text(x, "status") { "ok" => Db::Ready, "vacuumed" => Db::Compacted, "in_use" => Db::InUse, "corrupt" => Db::Broken, _ => Db::Failed },
    }).collect())
}

// ---- the registry

/// An entry of the registry that points to a file which is not there any more.
#[derive(Clone, Debug, PartialEq)]
pub struct Dead {
    pub id: String,
    /// The end of `cleaner.kind.*`.
    pub kind: &'static str,
    pub name: String,
    pub key: String,
    pub missing: String,
}
/// Windows shows one single App Paths key in both the 64-bit and the 32-bit place. The engine looks at it again as
/// 32-bit, where System32 means SysWOW64: every entry comes twice and good 64-bit programs seem to be missing.
fn mirrored(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    k.contains("\\wow6432node\\") && k.contains("\\app paths\\")
}
/// Windows itself is installed with files of old .NET counted in the registry and never there: no program that was removed left them.
fn of_windows(missing: &str) -> bool {
    missing.to_ascii_lowercase().contains("\\windows\\microsoft.net\\framework")
}
fn dead(v: &Value) -> Vec<Dead> {
    list(&v["findings"]).iter().filter(|f| !mirrored(text(f, "key")) && !(text(f, "kind") == "shared_dll" && of_windows(text(f, "missing")))).map(|f| Dead {
        id: text(f, "id").into(),
        kind: match text(f, "kind") { "shared_dll" => "shared", "app_path" => "appPath", "run" => "run", "startup_approved" => "approved", _ => "folder" },
        name: f["value"].as_str().filter(|v| !v.is_empty()).unwrap_or(text(f, "key")).rsplit('\\').next().unwrap_or("").into(),
        key: format!("{}\\{}", text(f, "hive"), text(f, "key")),
        missing: text(f, "missing").into(),
    }).collect()
}
pub fn reg_scan(at: &Places) -> Result<Vec<Dead>, String> {
    answer(call(&["reg-scan"], &at.extra, &Watch::default())).map(|v| dead(&v))
}
/// Removes them after the backup is on the disk: how many went, and the ones that did not with the reason. One that is in neither was
/// already gone.
pub fn reg_clean(at: &Places, ids: &BTreeSet<String>) -> Result<(usize, Vec<(String, String)>), String> {
    let file = at.backups()?.join(format!("registro-{}.reg", chrono::Local::now().format("%Y-%m-%dT%H-%M-%S-%3f")));
    let v = answer(with_ids(&["reg-clean", "--apply", "--backup", &file.to_string_lossy()], ids, &at.extra, &Watch::default()))?;
    let lang = settings::lang();
    Ok((list(&v["removed_ids"]).len(), list(&v["failed"]).iter().map(|f| (text(f, "id").into(), said(lang, text(f, "error")))).collect()))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Backup {
    pub name: String,
    pub path: PathBuf,
    pub at: i64,
    /// Older versions kept them where any program of the person can change them.
    pub old: bool,
}
fn backup_name(s: &str) -> bool {
    s.len() < 100 && s.strip_suffix(".reg").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)))
}
/// What a backup writes in the registry: its lines, of a key or of a value each. An error when it is not one of ours: DarkHub puts it
/// back as administrator, so it may only write where this page removes from, and delete nothing.
fn contents(reg: &[u8]) -> Result<Vec<String>, &'static str> {
    const NOT_OURS: &str = "not a backup of DarkHub";
    let (head, body) = reg.split_at_checked(2).ok_or(NOT_OURS)?;
    if head != [0xFF, 0xFE] || body.len() % 2 != 0 {
        return Err(NOT_OURS);
    }
    let s = String::from_utf16(&body.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>()).map_err(|_| NOT_OURS)?;
    let s = s.replace("\\\r\n", "");
    let mut lines = s.lines();
    if lines.next() != Some("Windows Registry Editor Version 5.00") {
        return Err(NOT_OURS);
    }
    let place = |key: &str| {
        let k = key.to_lowercase();
        let k = k.strip_prefix("hkey_local_machine\\").or(k.strip_prefix("hkey_current_user\\"))?.strip_prefix("software\\")?;
        let k = k.strip_prefix("wow6432node\\").unwrap_or(k).strip_prefix("microsoft\\windows\\currentversion\\")?;
        (["shareddlls", "run", "runonce", "explorer\\startupapproved\\run", "explorer\\startupapproved\\run32", "explorer\\startupapproved\\startupfolder"].contains(&k) || k.starts_with("app paths\\")).then_some(())
    };
    let mut out = vec![];
    for l in lines.map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(key) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            place(key).ok_or(NOT_OURS)?;
            out.push(key.to_string());
        } else if (l.starts_with('"') || l.starts_with("@=")) && !out.is_empty() && !l.ends_with("=-") {
            out.push(l.chars().take(300).collect());
        } else {
            return Err(NOT_OURS);
        }
    }
    if out.is_empty() { Err(NOT_OURS) } else { Ok(out) }
}
/// A backup as it was read: what the person sees is what goes back.
pub struct Reading {
    pub backup: Backup,
    bytes: Vec<u8>,
    pub lines: Vec<String>,
}
pub fn read_backup(b: Backup, t: &I18n) -> Result<Reading, String> {
    let bytes = std::fs::read(&b.path).map_err(|e| e.to_string())?;
    let lines = contents(&bytes).map_err(|_| t.tx("Este arquivo não é um backup do DarkHub, ou foi mudado.", "This file is not a backup of DarkHub, or it was changed.").to_string())?;
    Ok(Reading { backup: b, bytes, lines })
}
pub fn restore(at: &Places, r: &Reading) -> Result<(), String> {
    let mut file = r.backup.path.clone();
    if r.backup.old {
        // in its own folder it could still change between the reading and the import
        file = at.backups()?.join(&r.backup.name);
        std::fs::write(&file, &r.bytes).map_err(|e| e.to_string())?;
    }
    let mut c = proc::hidden(PathBuf::from(std::env::var_os("SystemRoot").unwrap_or(r"C:\Windows".into())).join(r"System32\reg.exe"));
    c.arg("import").arg(file);
    proc::output(c, Duration::from_secs(60)).map(drop)
}

// ---- our own files

/// The downloaded list, as it is on the disk.
#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub version: String,
    pub entries: usize,
    pub at: i64,
}
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Files {
    /// The newest first.
    pub backups: Vec<Backup>,
    pub list: Option<List>,
    /// The Electron edition has a list that can be copied.
    pub theirs: bool,
}
impl Files {
    pub fn read(at: &Places) -> Self {
        let when = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).map_or(0, |d| chrono::DateTime::<chrono::Utc>::from(d).timestamp_millis());
        let inside = |dir: &Path, old: bool| {
            let l = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| backup_name(&e.file_name().to_string_lossy()));
            l.map(|e| Backup { name: e.file_name().to_string_lossy().into_owned(), at: when(&e.path()), path: e.path(), old }).collect::<Vec<_>>()
        };
        let old = at.dir.join("backups");
        let new = at.shown();
        let mut backups = if new != old && at.backups().is_ok() { inside(&new, false) } else { vec![] };
        // one that was already put back from here is in both
        let more: Vec<_> = inside(&old, true).into_iter().filter(|b| !backups.iter().any(|n| n.name == b.name)).collect();
        backups.extend(more);
        backups.sort_by(|a, b| b.name.cmp(&a.name)); // the name starts with the date
        let ini = at.dir.join("winapp2.ini");
        let list = std::fs::read(&ini).ok().and_then(|b| check_list(&b, &I18n::new(Lang::En)).ok()).map(|(version, entries)| List { version, entries, at: when(&ini) });
        Self { backups, list, theirs: at.electron.join("winapp2.ini").exists() }
    }
}

/// winapp2.ini comes from the internet: version and entries when it looks like the real thing. It is data, never run.
fn check_list(b: &[u8], t: &I18n) -> Result<(String, usize), String> {
    if b.len() < 1024 || b.len() as u64 > WINAPP2_MAX || b.contains(&0) {
        return Err(t.tx("O arquivo não é um winapp2.ini (tamanho ou conteúdo inesperado).", "The file is not a winapp2.ini (unexpected size or content).").into());
    }
    let s = String::from_utf8_lossy(b);
    let head: String = s.trim_start_matches('\u{feff}').chars().take(4096).collect::<String>().to_lowercase();
    let version = head.lines().find_map(|l| l.strip_prefix(';')?.trim_start().strip_prefix("version:").map(|v| v.trim().to_string())).filter(|v| !v.is_empty());
    let entries = s.lines().map(str::trim_end).filter(|l| l.starts_with('[') && l.ends_with(']') && l.len() > 2).count();
    match version {
        Some(v) if entries >= 100 && !head.contains("<html") && !head.contains("<script") => Ok((v, entries)),
        _ => Err(t.tx("O arquivo recebido não parece um winapp2.ini completo.", "The file received does not look like a complete winapp2.ini.").into()),
    }
}
/// Puts a checked file in place, keeping the previous one as `.bak`.
fn install_list(from: &Path, dir: &Path, t: &I18n) -> Result<(), String> {
    if std::fs::metadata(from).map_err(|e| e.to_string())?.len() > WINAPP2_MAX {
        return Err("> 16 MB".into());
    }
    let b = std::fs::read(from).map_err(|e| e.to_string())?;
    check_list(&b, t)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let to = dir.join("winapp2.ini");
    if to.exists() {
        std::fs::copy(&to, dir.join("winapp2.ini.bak")).map_err(|e| e.to_string())?;
    }
    settings::write_atomic(&to, &b).map_err(|e| e.to_string())
}
pub fn download_list(at: &Places, t: &I18n) -> Result<(), String> {
    std::fs::create_dir_all(&at.dir).map_err(|e| e.to_string())?;
    let new = at.dir.join("winapp2.download");
    let r = web::download(WINAPP2_URL, &new, None, WINAPP2_MAX, &false.into(), |_, _| {}).and_then(|()| install_list(&new, &at.dir, t));
    let _ = std::fs::remove_file(&new);
    r
}
pub fn copy_list(at: &Places, t: &I18n) -> Result<(), String> {
    install_list(&at.electron.join("winapp2.ini"), &at.dir, t)
}
pub fn remove_list(at: &Places) -> Result<(), String> {
    let _ = std::fs::remove_file(at.dir.join("winapp2.ini.bak"));
    std::fs::remove_file(at.dir.join("winapp2.ini")).map_err(|e| e.to_string())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::vault::tests::Dir;

    pub fn ini(entries: usize) -> String {
        "; Version: 251201\n".to_string() + &(0..entries).map(|i| format!("[App {i} *]\nLangSecRef=3021\nDetectFile=%AppData%\\App{i}\nFileKey1=%AppData%\\App{i}|*.log\n\n")).collect::<String>()
    }
    fn places(d: &Dir) -> Places {
        Places { dir: d.0.join("own"), electron: d.0.join("theirs"), backups: Some(d.0.join("kept")), extra: vec![] }
    }
    fn reg(body: &str) -> Vec<u8> {
        [vec![0xFF, 0xFE], format!("Windows Registry Editor Version 5.00\r\n\r\n{body}").encode_utf16().flat_map(u16::to_le_bytes).collect()].concat()
    }

    #[test]
    fn the_list_is_checked_before_it_is_used() {
        let (d, t) = (Dir::new("list"), I18n::new(Lang::En));
        let at = places(&d);
        assert_eq!(check_list(ini(120).as_bytes(), &t), Ok(("251201".into(), 120)));
        for bad in [ini(20), ini(120).replace("Version", "V"), ini(120).replacen('\n', "\n<html>", 1), ini(120) + "\0", String::new()] {
            assert!(check_list(bad.as_bytes(), &t).is_err());
        }
        assert!(at.list().is_empty() && !Files::read(&at).theirs);
        std::fs::create_dir_all(&at.electron).unwrap();
        let from = at.electron.join("winapp2.ini");
        std::fs::write(&from, ini(100)).unwrap();
        copy_list(&at, &t).unwrap();
        std::fs::write(&from, "junk").unwrap();
        assert!(copy_list(&at, &t).is_err()); // the good one stays
        assert_eq!(Files::read(&at).list.unwrap().entries, 100);
        std::fs::write(&from, ini(130)).unwrap();
        copy_list(&at, &t).unwrap();
        assert_eq!((std::fs::read_to_string(at.dir.join("winapp2.ini.bak")).unwrap(), Files::read(&at).list.unwrap().entries), (ini(100), 130));
        assert_eq!(at.list().len(), 2);
        remove_list(&at).unwrap();
        assert!(at.list().is_empty() && Files::read(&at).list.is_none());
    }

    #[test]
    fn the_engine_speaks_english_too() {
        assert_eq!(english(r"link ou junção no caminho (C:\a)"), r"link or junction in the path (C:\a)");
        assert_eq!(english("a Lixeira recebeu itens depois da análise, e nada saiu dela: confira o novo tamanho e apague de novo").find(['ã', 'á', 'ê']), None);
        // the longer sentence is not cut by the shorter one it begins with
        assert_eq!(english("link ou junção no caminho, ou pasta presa por outro programa"), "link or junction in the path, or folder held by another program");
        assert_eq!(english("nome de pasta que o Windows lê de outro jeito (darkhu~1)"), "folder name that Windows reads in another way (darkhu~1)");
        let v = answer(call(&["clean", "--shred", "9", "--ids-file", "C:\\dh-none.json"], &[], &Watch::default()));
        assert!(v.is_err());
    }

    #[test]
    fn one_app_paths_key_is_not_two() {
        let k = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\";
        let f = |key: &str, kind: &str, value: Option<&str>| json!({ "id": key, "kind": kind, "hive": "HKLM", "key": key, "value": value, "missing": "x" });
        let l = dead(&json!({ "findings": [f(&format!("{k}App Paths\\x.exe"), "app_path", None), f(&format!("{k}Run"), "run", Some("Old")), f(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\y.exe", "app_path", None), f("K", "shared_dll", Some(r"C:\a\b.dll"))] }));
        assert_eq!(l.iter().map(|d| (d.kind, &*d.name)).collect::<Vec<_>>(), [("run", "Old"), ("appPath", "y.exe"), ("shared", "b.dll")]);
        let of = |missing: &str| dead(&json!({ "findings": [{ "id": "1", "kind": "shared_dll", "hive": "HKLM", "key": "K", "value": missing, "missing": missing }] })).len();
        assert_eq!((of(r"C:\Windows\Microsoft.NET\Framework\v1.0.3705\system.data.dll"), of(r"C:\Windows\System32\old.dll")), (0, 1));
    }

    /// DarkHub puts them back as administrator: a file that somebody changed must not write anywhere else.
    #[test]
    fn a_backup_writes_only_where_the_page_cleans() {
        let cv = r"SOFTWARE\Microsoft\Windows\CurrentVersion";
        let good = reg(&format!("[HKEY_LOCAL_MACHINE\\{cv}\\SharedDLLs]\r\n\"C:\\\\a.dll\"=dword:00000001\r\n\r\n[HKEY_CURRENT_USER\\{cv}\\App Paths\\x.exe]\r\n@=\"C:\\\\x.exe\"\r\n\"b\"=hex:01,02,\\\r\n  03\r\n\r\n"));
        assert_eq!(contents(&good).unwrap(), [&format!("HKEY_LOCAL_MACHINE\\{cv}\\SharedDLLs"), r#""C:\\a.dll"=dword:00000001"#, &format!("HKEY_CURRENT_USER\\{cv}\\App Paths\\x.exe"), r#"@="C:\\x.exe""#, r#""b"=hex:01,02,  03"#]);
        for bad in [
            reg(r"[HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Services\x]"), reg(&format!("[-HKEY_LOCAL_MACHINE\\{cv}\\Run]")), reg(&format!("[HKEY_LOCAL_MACHINE\\{cv}\\Run]\r\n\"a\"=-")), reg(&format!("[HKEY_LOCAL_MACHINE\\{cv}\\Policies]")),
            reg(&format!("[HKEY_USERS\\{cv}\\Run]")), reg("\"a\"=\"b\""), reg(""), b"Windows Registry Editor Version 5.00".to_vec(), vec![],
        ] {
            assert!(contents(&bad).is_err(), "{}", String::from_utf8_lossy(&bad));
        }
        assert!(backup_name("registro-2026-01-02T03-04-05-678.reg"));
        for s in ["..\\x.reg", "C:\\x.reg", "x.txt", ".reg", "a b.reg", "a.b.reg"] {
            assert!(!backup_name(s), "{s}");
        }
    }

    #[test]
    fn backups_of_older_versions_are_still_there() {
        let d = Dir::new("backups");
        let at = places(&d);
        for (dir, name) in [(at.dir.join("backups"), "registro-2026-01-01.reg"), (at.dir.join("backups"), "registro-2026-03-01.reg"), (d.0.join("kept"), "registro-2026-02-01.reg"), (d.0.join("kept"), "registro-2026-01-01.reg"), (d.0.join("kept"), "other.txt")] {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(name), "x").unwrap();
        }
        let l = Files::read(&at).backups;
        assert_eq!(l.iter().map(|b| (&b.name[9..16], b.old)).collect::<Vec<_>>(), [("2026-03", true), ("2026-02", false), ("2026-01", false)]);
        assert!(read_backup(l[0].clone(), &I18n::new(Lang::En)).is_err(), "its content is not ours");
    }

    /// The bin gets one more item after it was counted: nothing leaves it until it is counted again.
    #[test]
    #[ignore = "empties the real Recycle Bin: only in a virtual machine"]
    fn vm_a_bin_that_got_more_is_not_emptied() {
        sys::only_in_vm();
        let d = Dir::new("vmbin");
        let (at, ids, none, t) = (Places { dir: d.0.join("own"), ..Default::default() }, BTreeSet::from([BIN.to_string()]), Watch::default(), I18n::new(Lang::En));
        let put = |name: &str| {
            let f = d.0.join(name);
            std::fs::write(&f, vec![7; 9000]).unwrap();
            crate::diskbin::recycle(&f, 9000, &t).unwrap();
        };
        put("one");
        std::thread::sleep(Duration::from_millis(50));
        let before = count(&at, &ids, &none).remove(0).1;
        assert!(before.files > 0 && !crate::diskbin::empty(&d.0));
        std::thread::sleep(Duration::from_millis(50));
        put("two");
        assert!(clean(&at, &ids, before.at, before.at, 0, &none).is_err());
        let now = count(&at, &ids, &none).remove(0).1;
        assert_eq!(now.files, before.files + 1);
        let r = clean(&at, &ids, now.at, now.at, 0, &none).unwrap();
        assert!(r.files == now.files && crate::diskbin::empty(&d.0), "{r:?}");
    }

    /// Only reads, and asks this Windows.
    #[test]
    #[ignore = "looks at this PC"]
    fn what_a_look_finds_here() {
        let at = Places { dir: std::env::temp_dir().join("dh-nothing-here"), ..Default::default() };
        let t = std::time::Instant::now();
        println!("an update waits: {} ({:?})", update_waits(), t.elapsed());
        for x in items(&call(&["targets"], &[], &Watch::default())) {
            let t = std::time::Instant::now();
            let f = count(&at, &[x.id.clone()].into(), &Watch::default()).remove(0).1;
            println!("{:<20} {:>9} files {:>14} bytes, {} kept, {} left, {:?} {}", x.id, f.files, f.bytes, f.kept, f.left, t.elapsed(), f.error);
        }
    }
}
