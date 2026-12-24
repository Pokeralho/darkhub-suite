use crate::bridge::{self, Bridge, Question, Reg, Registry, lock};
use crate::vault::{self, Draft, Fail, Renewed, Secret, Vault, With};
use dh_core::i18n::{I18n, Lang};
use dh_core::theme::{self, P};
use dh_core::{Cx, settings, sys, ui};
use dh_network::vault_transfer::{self, Sent};
use eframe::egui::{self, Response, RichText, Ui};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const CLIPBOARD: Duration = Duration::from_secs(20);
const REVEAL: Duration = Duration::from_secs(30);
const HOST: &str = "electron/services/DarkHub.VaultBridgeHost.exe";

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Prefs {
    /// Minutes without use; 0 = only by hand, when Windows locks or sleeps.
    auto_lock: u32,
}
impl Default for Prefs {
    fn default() -> Self {
        Self { auto_lock: 10 }
    }
}

/// What the page, the browser bridge and the auto-lock share.
struct Shared {
    vault: Arc<Mutex<Vault>>,
    used: Mutex<Instant>,
    minutes: AtomicU32,
    /// Locked by itself since the last time the page was open.
    auto: AtomicBool,
    /// The Electron edition's vault, and whether it has content that was not brought here yet.
    old: PathBuf,
    old_waits: AtomicBool,
    /// Here, and not in the page, so that locking reaches it. Taken before the vault, never after.
    form: Mutex<Option<Form>>,
}
/// The entry being edited (None: a new one) and what was typed.
type Form = (Option<String>, Draft);

/// SHA-256 of the Electron vault whose entries are already here.
const SEEN: &str = "electron-vault.sha256";
/// What came from another PC, until it takes the place of the vault.
const RECEIVED: &str = "received.dhv";

impl Shared {
    fn seen(&self) -> PathBuf {
        lock(&self.vault).path.with_file_name(SEEN)
    }

    /// The hash of the Electron vault when it changed since it was last brought.
    fn old_news(&self) -> Option<String> {
        let now = dh_core::web::sha256_file(&self.old).ok()?;
        (std::fs::read_to_string(self.seen()).ok().as_deref() != Some(&now)).then_some(now)
    }

    /// First start: this edition has no vault and the Electron one has. The original is only read.
    fn adopt(&self) -> Result<bool, Fail> {
        let mut v = lock(&self.vault);
        if v.path.exists() || !self.old.exists() {
            return Ok(false);
        }
        let hash = dh_core::web::sha256_file(&self.old)?;
        v.import(&self.old)?;
        let seen = v.path.with_file_name(SEEN);
        drop(v);
        let _ = settings::write_atomic(&seen, hash.as_bytes()); // without it the entries are compared again, that is all
        Ok(true)
    }

    /// Brings what the Electron vault has and this one does not. `Password`: that vault uses another one.
    fn bring(&self, with: &With) -> Result<usize, Fail> {
        let Some(hash) = self.old_news() else { return Ok(0) };
        let old = vault::open_file(&self.old, with)?; // slow on purpose; without holding the vault
        let n = lock(&self.vault).merge(old)?;
        settings::write_atomic(&self.seen(), hash.as_bytes())?;
        self.old_waits.store(false, Relaxed);
        Ok(n)
    }

    /// What was typed in the form goes to the encrypted file and comes back with the next unlock.
    fn lock_vault(&self) -> bool {
        let mut form = lock(&self.form);
        let mut v = lock(&self.vault);
        let was = v.unlocked();
        if let Some((id, d)) = form.take().filter(|_| was) {
            let same = match id.as_ref().and_then(|i| v.get(i)) {
                Some(e) => d.password.is_empty() && (&d.site, &d.username, &d.notes, &d.totp) == (&e.site, &e.username, &e.notes, &e.totp),
                None => [&d.site, &d.username, &*d.password, &*d.notes, &*d.totp].iter().all(|s| s.is_empty()),
            };
            let _ = v.keep_draft((!same).then_some((id, d))); // a copied password was already kept when it was copied
        }
        v.lock();
        was
    }
    fn lock_now(&self) {
        if self.lock_vault() {
            self.auto.store(true, Relaxed);
        }
    }
}

enum Done {
    Nothing,
    /// Our vault exists; whether it has just come from the Electron edition.
    Found(bool, bool),
    Words(Renewed),
    /// Copies kept next to the vault.
    Copies(Vec<vault::Copy>),
    /// How many entries came from the Electron vault.
    Opened(usize),
    Said(String),
    Browsers(Vec<(&'static str, Reg)>),
    /// Waiting at Susuya for the other PC.
    Sent(Sent),
    /// The vault of the other PC, still in a file apart.
    Received(PathBuf),
}
type Answer = Result<Done, String>;

enum Asked {
    Delete(String),
    Import(PathBuf),
    Replace(&'static str),
    Revoke(String),
    Words,
}

pub struct Page {
    dir: PathBuf,
    shared: Arc<Shared>,
    copy: fn(&str) -> bool,
    bridge: Option<Arc<Bridge>>,
    job: ui::Job<Answer>,
    found: Option<bool>,
    old_master: Secret,
    /// The code to receive, and what this PC sent.
    code: Secret,
    sent: Option<Sent>,
    notice: Option<(bool, String)>,
    master: Secret,
    again: Secret,
    typed_words: Secret,
    /// Shown once, until the user says they are kept.
    words: Option<Secret>,
    /// The form was just opened, maybe from far down the list.
    to_form: bool,
    copies: Option<Vec<vault::Copy>>,
    /// A trip through Susuya is under way; true stops it.
    trip: Option<Arc<AtomicBool>>,
    len: usize,
    sets: [bool; 4],
    query: String,
    shown: Option<(String, Instant)>,
    asked: Option<Asked>,
    browsers: Option<Vec<(&'static str, Reg)>>,
    looking: ui::Job<Answer>,
}

impl Default for Page {
    fn default() -> Self {
        Self::at(settings::data_dir(), settings::electron_dir().join("vault.dhv"), copy_secret)
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        if let Some(b) = &self.bridge {
            b.stop();
        }
        clear_clipboard(); // the thread that would do it ends with the app
    }
}

fn why(t: &I18n, e: &Fail) -> String {
    match e {
        Fail::Password => t.tx("Senha ou palavras erradas (ou o arquivo foi alterado).", "Wrong password or words (or the file was changed).").into(),
        Fail::Short => t.tx("A senha mestra precisa de pelo menos 8 caracteres.", "The master password needs at least 8 characters.").into(),
        Fail::Locked => t.tx("O cofre está bloqueado.", "The vault is locked.").into(),
        Fail::NotAVault => t.tx("Este arquivo não é um cofre do DarkHub ou está danificado.", "This file is not a DarkHub vault or is damaged.").into(),
        Fail::Io(e) => e.clone(),
    }
}

fn field(ui: &mut Ui, t: &I18n, id: &str, label: &str, text: &mut String, secret: bool) -> Response {
    let l = ui.label(RichText::new(label).size(12.0).color(P.soft));
    let r = ui.horizontal(|ui| {
        let key = ui.scope_id().with(("typed", id));
        let see = secret && !text.is_empty() && ui.data(|d| d.get_temp(key)).unwrap_or(false);
        let r = ui.add(egui::TextEdit::singleline(text).id_salt(id).password(secret && !see).desired_width(420.0).margin(8)).labelled_by(l.id);
        if secret && !text.is_empty() {
            if dh_core::ui::icon_button(ui, if see { "EyeOff" } else { "Eye" }, if see { t.tx("Ocultar o que foi digitado", "Hide what was typed") } else { t.tx("Mostrar o que foi digitado", "Show what was typed") }).clicked() {
                ui.data_mut(|d| d.insert_temp(key, !see));
            }
        } else if secret {
            ui.data_mut(|d| d.remove::<bool>(key)); // the next password starts hidden
        }
        r
    }).inner;
    ui.add_space(2.0);
    r
}

fn strength(ui: &mut Ui, t: &I18n, p: &str) {
    if p.is_empty() {
        return;
    }
    let n = vault::strength(p);
    let (c, s) = match n {
        0..40 => (P.bad, t.tx("Fraca", "Weak")),
        40..70 => (P.warn, t.tx("Média", "Fair")),
        70..90 => (P.ok, t.tx("Forte", "Strong")),
        _ => (P.ok, t.tx("Muito forte", "Very strong")),
    };
    ui.horizontal(|ui| {
        ui::bar(ui, n as f32 / 100.0, c, 160.0);
        ui.label(RichText::new(s).size(12.0).color(c));
    });
}

impl Page {
    fn at(dir: PathBuf, electron: PathBuf, copy: fn(&str) -> bool) -> Self {
        let shared = Arc::new(Shared { vault: Arc::new(Mutex::new(Vault::new(dir.join("vault.dhv")))), used: Mutex::new(Instant::now()), minutes: AtomicU32::new(10), auto: AtomicBool::new(false), old: electron, old_waits: AtomicBool::new(false), form: Mutex::new(None) });
        Self {
            old_master: Secret::default(), code: Secret::default(), sent: None, dir, shared, copy,
            bridge: None, job: ui::Job::default(), found: None, notice: None, master: Secret::default(), again: Secret::default(), typed_words: Secret::default(), words: None,
            to_form: false, copies: None, trip: None, len: 20, sets: [true; 4], query: String::new(), shown: None, asked: None, browsers: None, looking: ui::Job::default(),
        }
    }

    fn registry(&self) -> Registry {
        Registry { root: winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER), dir: self.dir.join("vault-bridge") }
    }

    fn init(&mut self, ctx: &egui::Context) {
        if self.bridge.is_some() {
            return;
        }
        self.shared.minutes.store(settings::load::<Prefs>("vault").auto_lock, Relaxed);
        let c = ctx.clone();
        let (pairs, old) = (self.dir.join("vault-bridge").join("pairings.json"), self.shared.old.with_file_name("vault-bridge").join("pairings.json"));
        if !pairs.exists() && let Ok(b) = std::fs::read(old) {
            let _ = settings::write_atomic(&pairs, &b); // without it the browser asks to pair again
        }
        self.bridge = Some(Bridge::new(self.dir.join("vault-bridge"), self.shared.vault.clone(), Box::new(ask), Box::new(move || c.request_repaint())));
        let (s, left) = (self.shared.clone(), self.dir.join(RECEIVED));
        // a file that is not a vault leaves the page as if there were none
        self.job.start(ctx, move || {
            let _ = std::fs::remove_file(left); // closed before answering whether to use it; usually there is none
            let came = s.adopt().unwrap_or(false);
            Ok(Done::Found(lock(&s.vault).path.exists(), came))
        });
    }

    /// Work on the vault away from the screen; `done` says what to show after.
    fn vault_job(&mut self, ctx: &egui::Context, t: &I18n, f: impl FnOnce(&Shared, &I18n) -> Result<Done, Fail> + Send + 'static) {
        let (shared, t) = (self.shared.clone(), I18n::new(t.lang));
        self.notice = None;
        self.job.start(ctx, move || f(&shared, &t).map_err(|e| why(&t, &e)));
    }

    fn unlock(&mut self, ctx: &egui::Context, t: &I18n, with: With) {
        self.vault_job(ctx, t, move |s, _| {
            let path = lock(&s.vault).path.clone();
            let o = vault::open_file(&path, &with)?; // slow on purpose; without holding the vault
            lock(&s.vault).enter(o)?;
            *lock(&s.used) = Instant::now();
            // most people used the same password in both editions
            let n = s.bring(&with).unwrap_or_else(|_| {
                s.old_waits.store(true, Relaxed);
                0
            });
            Ok(Done::Opened(n))
        });
    }

    fn receive(&mut self, ctx: &egui::Context, r: Result<Answer, ()>, t: &I18n) {
        self.trip = None;
        match r {
            Ok(Ok(d)) => match d {
                Done::Nothing => {}
                Done::Sent(s) => self.sent = Some(s),
                // over a vault that exists it asks first
                Done::Received(f) => {
                    self.code = Secret::default();
                    if self.found == Some(true) { self.asked = Some(Asked::Import(f)) } else { self.import(ctx, t, f) }
                }
                Done::Copies(l) if l.is_empty() => self.notice = Some((true, t.tx("Nenhuma cópia guardada ainda. O DarkHub guarda uma antes de importar, juntar ou atualizar o cofre.", "No copy kept yet. DarkHub keeps one before importing, merging or upgrading the vault.").into())),
                Done::Copies(l) => self.copies = Some(l),
                Done::Found(a, came) => {
                    self.found = Some(a);
                    if came {
                        self.notice = Some((true, t.tx("Suas senhas do DarkHub anterior já estão aqui. Use a mesma senha mestra.", "Your passwords from the previous DarkHub are already here. Use the same master password.").into()));
                    }
                }
                Done::Words(w) => {
                    self.found = Some(true);
                    self.words = Some(w.words);
                    self.copies = None;
                    self.forget();
                    let mut s = vec![];
                    if w.kept > 0 {
                        s.push(format!("{} {}", w.kept, t.tx("cópias de outro cofre (ou danificadas) continuam guardadas e abrem com a senha que tinham.", "copies of another vault (or damaged ones) are still kept and open with the password they had.")));
                    }
                    if w.stuck > 0 {
                        s.push(format!("{} {} {}", w.stuck, t.tx("cópias antigas deste cofre não puderam ser apagadas e ainda abrem com os segredos antigos. Apague os arquivos vault.dhv.bak em", "old copies of this vault could not be deleted and still open with the old secrets. Delete the vault.dhv.bak files in"), self.dir.display()));
                    }
                    if !s.is_empty() {
                        self.notice = Some((w.stuck == 0, s.join("\n")));
                    }
                }
                Done::Opened(n) => {
                    if n > 0 {
                        self.notice = Some((true, format!("{n} {}", t.tx("itens vieram do cofre do DarkHub anterior.", "items came from the previous DarkHub's vault."))));
                    }
                    self.forget();
                    self.copies = None;
                    self.shared.auto.store(false, Relaxed);
                    let mut form = lock(&self.shared.form);
                    if form.is_none() && let Some(d) = lock(&self.shared.vault).draft() {
                        *form = Some(d);
                        self.to_form = true;
                        self.notice = Some((true, t.tx("O que você estava digitando voltou. Salve ou cancele.", "What you were typing is back. Save it or cancel.").into()));
                    }
                }
                Done::Said(s) => {
                    self.notice = Some((true, s));
                    if lock(&self.shared.vault).path.exists() {
                        self.found = Some(true);
                    }
                }
                Done::Browsers(b) => self.browsers = Some(b),
            },
            Ok(Err(e)) => self.notice = Some((false, e)),
            Err(()) => self.notice = Some((false, t.tx("A operação parou no meio. Tente de novo.", "The operation stopped halfway. Try again.").into())),
        }
        ctx.request_repaint();
    }

    fn forget(&mut self) {
        self.master = Secret::default();
        self.again = Secret::default();
        self.typed_words = Secret::default();
        self.old_master = Secret::default();
    }

    /// New password typed twice. True when it can be used.
    fn new_master(&mut self, ui: &mut Ui, t: &I18n) -> bool {
        field(ui, t, "new-master", t.t("passwords.masterPassword"), &mut self.master, true);
        strength(ui, t, &self.master);
        if !self.master.is_empty() && self.master.chars().count() < vault::MIN_MASTER {
            ui.colored_label(P.bad, why(t, &Fail::Short));
        }
        field(ui, t, "again", t.t("passwords.confirmPassword"), &mut self.again, true);
        let same = self.master == self.again;
        if !self.again.is_empty() && !same {
            ui.colored_label(P.bad, t.t("passwords.errMismatch"));
        }
        same && self.master.chars().count() >= vault::MIN_MASTER
    }

    fn pick_import(&mut self) {
        if let Some(f) = rfd::FileDialog::new().add_filter("DarkHub Vault", &["dhv", "json"]).add_filter("*.*", &["*"]).pick_file() {
            self.asked = Some(Asked::Import(f));
        }
    }

    /// The copies DarkHub kept by itself; also for a vault that is damaged or missing.
    fn copies(&mut self, ui: &mut Ui, t: &I18n) {
        if ui::button(ui, t.tx("Restaurar cópia", "Restore a copy"), !self.job.running()).clicked() {
            self.vault_job(ui.ctx(), t, |s, _| Ok(Done::Copies(lock(&s.vault).backups())));
        }
    }
    fn copy_list(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(l) = &self.copies else { return };
        let mut close = false;
        ui::card(ui, |ui| {
            ui::section(ui, t.tx("Cópias guardadas", "Kept copies"));
            ui::help(ui, t.tx("Cada cópia abre com a senha mestra que valia no dia dela.", "Each copy opens with the master password it had on that day."));
            for c in l {
                let name = c.path.file_name().unwrap_or_default().to_string_lossy();
                let why = match &*name {
                    n if n.contains("bak-pre-import") => t.tx("antes de importar", "before importing"),
                    n if n.contains("bak-pre-merge") => t.tx("antes de juntar senhas", "before merging passwords"),
                    _ => t.tx("antes de atualizar a proteção", "before upgrading the protection"),
                };
                ui.push_id(&c.path, |ui| ui.horizontal(|ui| {
                    ui.label(RichText::new(chrono::DateTime::<chrono::Local>::from(c.when).format("%Y-%m-%d %H:%M").to_string()).color(P.strong));
                    ui.label(RichText::new(why).color(P.soft));
                    if dh_core::ui::small(ui, t.tx("Restaurar", "Restore")).clicked() {
                        self.asked = Some(Asked::Import(c.path.clone()));
                    }
                }));
            }
            close = ui::button(ui, t.tx("Fechar", "Close"), true).clicked();
        });
        if close {
            self.copies = None;
        }
    }

    /// The encrypted file goes to another PC through Susuya; the code holds the key of the trip.
    fn send(&mut self, ctx: &egui::Context, t: &I18n) {
        let (f, t) = (self.dir.join("vault.dhv"), I18n::new(t.lang));
        let stop = self.begin_trip();
        self.job.start(ctx, move || {
            let b = std::fs::read(f).map_err(|e| e.to_string())?;
            vault_transfer::send(&b, &AtomicU64::new(0), &stop).map(Done::Sent).map_err(|e| e.of(&t).to_string())
        });
    }

    fn begin_trip(&mut self) -> Arc<AtomicBool> {
        self.notice = None;
        let stop = Arc::new(AtomicBool::new(false));
        self.trip = Some(stop.clone());
        stop
    }

    fn from_another(&mut self, ui: &mut Ui, t: &I18n) {
        ui::section(ui, t.tx("Receber de outro PC", "Receive from another PC"));
        ui::help(ui, t.tx("No outro PC, gere o código em Segurança, cópia e importação.", "On the other PC, create the code in Security, backup and import."));
        field(ui, t, "transfer-code", t.tx("Código", "Code"), &mut self.code, true);
        if ui::button(ui, t.tx("Receber o cofre", "Receive the vault"), vault_transfer::is_code(&self.code) && !self.job.running()).clicked() {
            let (code, to, t) = (self.code.clone(), self.dir.join(RECEIVED), I18n::new(t.lang));
            let stop = self.begin_trip();
            self.job.start(ui.ctx(), move || {
                let b = vault_transfer::receive(&code, &AtomicU64::new(0), &stop).map_err(|e| e.of(&t).to_string())?;
                settings::write_atomic(&to, &b).map_err(|e| e.to_string())?;
                Ok(Done::Received(to))
            });
        }
    }

    fn import(&mut self, ctx: &egui::Context, t: &I18n, from: PathBuf) {
        self.copies = None;
        self.vault_job(ctx, t, move |s, t| {
            s.lock_vault(); // what the form had belongs to the vault that leaves
            let r = lock(&s.vault).import(&from); // it refuses a file that is not a vault
            if from.file_name().is_some_and(|n| n == RECEIVED) {
                let _ = std::fs::remove_file(&from);
            }
            r?;
            Ok(Done::Said(t.tx("Cofre importado. Desbloqueie com a senha mestra dele.", "Vault imported. Unlock it with its master password.").into()))
        });
    }

    /// The Electron vault changed and its password is another one.
    fn old_vault(&mut self, ui: &mut Ui, t: &I18n) {
        ui::card(ui, |ui| {
            ui::section(ui, t.tx("Há senhas no cofre do DarkHub anterior", "There are passwords in the previous DarkHub's vault"));
            ui::help(ui, t.tx("Ele abre com outra senha mestra. Digite-a para trazer o que falta aqui; o arquivo original não é alterado.", "It opens with another master password. Enter it to bring what is missing here; the original file is not changed."));
            field(ui, t, "old-master", t.tx("Senha mestra do cofre anterior", "Master password of the previous vault"), &mut self.old_master, true);
            ui.horizontal(|ui| {
                if ui::button(ui, t.tx("Trazer as senhas", "Bring the passwords"), !self.old_master.is_empty() && !self.job.running()).clicked() {
                    let m = With::Master(std::mem::take(&mut self.old_master));
                    self.vault_job(ui.ctx(), t, move |s, _| s.bring(&m).map(Done::Opened));
                }
                if ui::button(ui, t.tx("Não trazer", "Do not bring"), !self.job.running()).clicked() {
                    self.vault_job(ui.ctx(), t, |s, _| {
                        if let Some(h) = s.old_news() {
                            settings::write_atomic(&s.seen(), h.as_bytes())?;
                        }
                        s.old_waits.store(false, Relaxed);
                        Ok(Done::Nothing)
                    });
                }
            });
        });
    }

    fn no_vault(&mut self, ui: &mut Ui, t: &I18n) {
        ui::card(ui, |ui| {
            ui::section(ui, t.t("passwords.initTitle"));
            let ok = self.new_master(ui, t);
            ui::help(ui, t.tx("Ninguém consegue recuperar esta senha por você. Depois de criar, o DarkHub mostra 16 palavras que abrem o cofre se você a esquecer.", "Nobody can recover this password for you. After creating, DarkHub shows 16 words that open the vault if you forget it."));
            ui.horizontal(|ui| {
                let label = t.t("passwords.create");
                if ui::primary(ui, label, ok && !self.job.running()).clicked() {
                    let m = std::mem::take(&mut self.master);
                    self.vault_job(ui.ctx(), t, move |s, _| {
                        let path = lock(&s.vault).path.clone();
                        Vault::create(&path, &m).map(|words| Done::Words(Renewed { words, kept: 0, stuck: 0 }))
                    });
                }
                if ui::button(ui, t.t("passwords.import"), !self.job.running()).clicked() {
                    self.pick_import();
                }
                self.copies(ui, t);
            });
            ui.add_space(8.0);
            self.from_another(ui, t);
        });
    }

    fn locked(&mut self, ui: &mut Ui, t: &I18n) {
        if self.shared.auto.load(Relaxed) {
            ui::notice(ui, P.warn, t.tx("O cofre se bloqueou sozinho. Digite a senha mestra para continuar.", "The vault locked itself. Enter the master password to continue."));
        }
        ui::card(ui, |ui| {
            ui::section(ui, t.t("passwords.unlockTitle"));
            let r = field(ui, t, "master", t.t("passwords.masterPassword"), &mut self.master, true);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ready = !self.master.is_empty() && !self.job.running();
            if (ui::primary(ui, t.t("passwords.unlock"), ready).clicked() || enter) && ready {
                let m = std::mem::take(&mut self.master);
                self.unlock(ui.ctx(), t, With::Master(m));
            }
            ui.add_space(6.0);
            dh_core::ui::fold(t.tx("Esqueci a senha: usar as palavras de recuperação", "I forgot the password: use the recovery words")).id_salt("words").show(ui, |ui| {
                let l = ui.label(t.t("passwords.recoveryTitle"));
                ui.add(egui::TextEdit::multiline(&mut *self.typed_words).id_salt("typed-words").desired_rows(2).desired_width(f32::INFINITY).margin(8)).labelled_by(l.id);
                let ready = self.typed_words.split_whitespace().count() == 16 && !self.job.running();
                if ui::button(ui, t.t("passwords.unlock"), ready).clicked() {
                    let w = std::mem::take(&mut self.typed_words);
                    self.unlock(ui.ctx(), t, With::Words(w));
                }
            });
            ui.horizontal(|ui| {
                if ui::button(ui, t.t("passwords.import"), !self.job.running()).clicked() {
                    self.pick_import();
                }
                self.copies(ui, t);
            });
        });
    }

    fn entry_form(&mut self, ui: &mut Ui, t: &I18n) {
        let shared = self.shared.clone();
        let mut form = lock(&shared.form); // held to the end: a lock in the middle waits, and then takes what is here
        let Some((id, d)) = form.as_mut() else { return };
        let (mut save, mut cancel) = (false, false);
        let top = ui.cursor().min;
        if std::mem::take(&mut self.to_form) {
            ui.scroll_to_rect(egui::Rect::from_min_size(top, egui::vec2(1.0, 1.0)), Some(egui::Align::Min));
        }
        ui::card(ui, |ui| {
            ui::section(ui, t.t(if id.is_some() { "passwords.editTitle" } else { "passwords.addTitle" }));
            field(ui, t, "site", t.t("passwords.site"), &mut d.site, false).on_hover_text(t.tx("Com o endereço (exemplo.com), a extensão do navegador encontra este login.", "With the address (example.com), the browser extension finds this login."));
            field(ui, t, "user", t.t("passwords.username"), &mut d.username, false);
            field(ui, t, "pass", t.t("passwords.password"), &mut d.password, true);
            if id.is_some() {
                ui::help(ui, t.t("passwords.keepPassword"));
            }
            strength(ui, t, &d.password);
            ui.horizontal(|ui| {
                if ui::button(ui, t.t("passwords.generate"), self.sets.contains(&true)).clicked() {
                    d.password = vault::generate(self.len, self.sets);
                }
                if ui::button(ui, t.t("passwords.copyPassword"), !d.password.is_empty()).clicked() {
                    self.copied(t, &d.password);
                    // it may already be in use on a site: from now on neither a lock nor a crash loses it
                    if let Err(e) = lock(&shared.vault).keep_draft(Some((id.clone(), d.clone()))) {
                        self.notice = Some((false, format!("{} {}", t.t("passwords.errSave"), why(t, &e))));
                    }
                }
            });
            dh_core::ui::fold(t.tx("Opções do gerador", "Generator options")).id_salt("gen").show(ui, |ui| {
                ui.add(egui::Slider::new(&mut self.len, 8..=64).text(t.tx("caracteres", "characters")));
                ui.horizontal(|ui| {
                    for (on, n) in self.sets.iter_mut().zip(["a-z", "A-Z", "0-9", "!@#"]) {
                        dh_core::ui::check(ui, on, n);
                    }
                });
            });
            let l = ui.label(RichText::new(t.t("passwords.notes")).size(12.0).color(P.soft));
            ui.add(egui::TextEdit::multiline(&mut *d.notes).id_salt("notes").desired_rows(2).desired_width(420.0).margin(8)).labelled_by(l.id);
            dh_core::ui::fold(t.tx("Código de verificação em duas etapas", "Two-step verification code")).id_salt("totp").default_open(!d.totp.is_empty()).show(ui, |ui| {
                field(ui, t, "totp", t.tx("Chave do autenticador ou link otpauth://", "Authenticator key or otpauth:// link"), &mut d.totp, true);
                if !d.totp.is_empty() && vault::totp(&d.totp, 0).is_none() {
                    ui.colored_label(P.bad, t.tx("Esta chave não é válida.", "This key is not valid."));
                }
                ui::help(ui, t.tx("Guardar a chave junto da senha é prático, mas quem abrir o cofre terá as duas etapas.", "Keeping the key next to the password is practical, but whoever opens the vault has both steps."));
            });
            ui.horizontal(|ui| {
                let ready = !d.site.trim().is_empty() && (id.is_some() || !d.password.is_empty()) && (d.totp.is_empty() || vault::totp(&d.totp, 0).is_some()) && !self.job.running();
                save = ui::primary(ui, t.t(if id.is_some() { "passwords.saveChanges" } else { "passwords.save" }), ready).clicked();
                cancel = ui::button(ui, t.t("passwords.cancelEdit"), true).clicked();
            });
        });
        if !save && !cancel {
            return;
        }
        let mut v = lock(&shared.vault);
        let r = if save {
            let mut d = d.clone();
            d.site = d.site.trim().into();
            match id.as_ref().filter(|id| v.get(id).is_some()) {
                Some(id) => v.update(id, d),
                None => v.add(d), // also when the entry was deleted meanwhile
            }
        } else {
            Ok(())
        };
        match r {
            Ok(()) => {
                self.notice = None;
                *form = None;
                let _ = v.keep_draft(None); // if it stays, it is only offered again
            }
            Err(e) => self.notice = Some((false, format!("{} {}", t.t("passwords.errSave"), why(t, &e)))), // what was typed stays
        }
    }

    fn copied(&mut self, t: &I18n, s: &str) {
        self.notice = Some(if (self.copy)(s) {
            (true, t.tx("Copiado. A área de transferência é limpa em 20 segundos, e o item fica fora do histórico (Win+V).", "Copied. The clipboard is cleared in 20 seconds, and the item stays out of its history (Win+V).").into())
        } else {
            (false, t.t("passwords.errCopy").into())
        });
    }

    fn list(&mut self, ui: &mut Ui, t: &I18n) {
        let shared = self.shared.clone();
        let (free, mut form) = (lock(&shared.form).is_none(), None); // opened after the vault is let go
        let v = lock(&shared.vault);
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.query).id_salt("vault-search").hint_text(t.t("passwords.search")).desired_width(300.0).margin(8));
            if free && ui::primary(ui, t.t("passwords.addTitle"), true).clicked() {
                form = Some((None, Draft::default()));
            }
            if ui::button(ui, t.t("passwords.lock"), true).clicked() {
                self.asked = None;
                self.notice = None;
                let s = shared.clone();
                // the lock is held here: do it right after
                self.job.start(ui.ctx(), move || { s.lock_vault(); Ok(Done::Nothing) });
            }
        });
        let q = dh_core::nav::plain(&self.query);
        let found: Vec<_> = v.entries().iter().filter(|e| { let s = dh_core::nav::plain(&format!("{} {}", e.site, e.username)); q.split_whitespace().all(|w| s.contains(w)) }).collect();
        if found.is_empty() {
            ui::help(ui, if v.entries().is_empty() { t.tx("O cofre está vazio.", "The vault is empty.") } else { t.tx("Nada encontrado.", "Nothing found.") });
        }
        if self.shown.as_ref().is_some_and(|s| s.1.elapsed() > REVEAL) {
            self.shown = None;
        }
        const MANY: usize = 200;
        let mut copy = None;
        for e in found.iter().take(MANY) {
            ui.push_id(&e.id, |ui| ui::card(ui, |ui| {
                let shown = self.shown.as_ref().is_some_and(|s| s.0 == e.id);
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 470.0).max(160.0));
                        ui.add(egui::Label::new(RichText::new(&e.site).font(theme::semibold(14.0)).color(P.strong)).truncate());
                        ui.horizontal(|ui| {
                            if !e.username.is_empty() && dh_core::ui::icon_button(ui, "Copy", t.tx("Copiar usuário", "Copy username")).clicked() {
                                copy = Some(e.username.clone().into());
                            }
                            ui.add(egui::Label::new(RichText::new(&e.username).color(P.soft)).truncate());
                        });
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui::danger(ui, t.t("passwords.delete"), true).clicked() {
                            self.asked = Some(Asked::Delete(e.id.clone()));
                        }
                        if ui::button(ui, t.t("passwords.edit"), free).on_disabled_hover_text(t.tx("Salve ou cancele o formulário aberto primeiro.", "Save or cancel the open form first.")).clicked() {
                            form = Some((Some(e.id.clone()), Draft { site: e.site.clone(), username: e.username.clone(), password: Secret::default(), notes: e.notes.clone(), totp: e.totp.clone() }));
                        }
                        if ui::button(ui, t.t(if shown { "passwords.hide" } else { "passwords.reveal" }), true).clicked() {
                            self.shown = (!shown).then(|| (e.id.clone(), Instant::now()));
                        }
                        if ui::button(ui, t.t("passwords.copyPassword"), true).clicked() {
                            copy = Some(e.password.clone());
                        }
                    });
                });
                if let Some((code, left)) = (!e.totp.is_empty()).then(|| vault::totp(&e.totp, chrono::Utc::now().timestamp() as u64)).flatten() {
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(t.tx("Código", "Code")).size(12.0).color(P.muted));
                        ui.label(RichText::new(&code).font(theme::mono(15.0)).color(P.strong));
                        ui.label(RichText::new(format!("{left} s")).size(12.0).color(P.muted));
                        if dh_core::ui::small(ui, t.tx("Copiar código", "Copy code")).clicked() {
                            copy = Some(code.clone().into());
                        }
                    });
                }
                if shown {
                    ui.ctx().request_repaint_after(Duration::from_secs(1));
                    ui.label(RichText::new(e.password.as_str()).font(theme::mono(14.0)).color(P.strong));
                    if !e.notes.is_empty() {
                        ui.label(e.notes.as_str());
                    }
                } else if !e.notes.is_empty() {
                    ui::help(ui, t.t("passwords.hasNotes"));
                }
            }));
        }
        if found.len() > MANY {
            ui::help(ui, &format!("{} {}", found.len() - MANY, t.tx("outros itens: use a busca.", "more items: use the search.")));
        }
        drop(v);
        if form.is_some() {
            *lock(&shared.form) = form;
            self.to_form = true;
        }
        if let Some(s) = copy {
            self.copied(t, &s);
        }
    }

    fn options(&mut self, ui: &mut Ui, t: &I18n) {
        dh_core::ui::fold(t.tx("Segurança, cópia e importação", "Security, backup and import")).id_salt("vault-options").show(ui, |ui| {
            let now = self.shared.minutes.load(Relaxed);
            let mut min = now;
            let name = |m| if m == 0 { t.tx("Nunca", "Never").to_string() } else { format!("{m} min") };
            ui.horizontal(|ui| {
                let l = ui.label(t.tx("Bloquear depois de um tempo sem uso", "Lock after a time without use"));
                dh_core::ui::combo("auto").selected_text(name(min)).show_ui(ui, |ui| {
                    for m in [1, 5, 10, 30, 60, 240, 0] {
                        dh_core::ui::choice(ui, &mut min, m, name(m));
                    }
                }).response.labelled_by(l.id);
            });
            ui::help(ui, t.tx("O cofre também se bloqueia quando o Windows é bloqueado ou vai dormir.", "The vault also locks when Windows is locked or goes to sleep."));
            if min != now {
                self.shared.minutes.store(min, Relaxed);
                if let Err(e) = settings::save("vault", &Prefs { auto_lock: min }) {
                    self.notice = Some((false, e.to_string()));
                }
            }
            ui.add_space(8.0);
            ui::section(ui, t.t("passwords.newMasterTitle"));
            field(ui, t, "current", t.tx("Senha mestra atual", "Current master password"), &mut self.typed_words, true);
            self.change_master(ui, t, false);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let idle = !self.job.running();
                if ui::button(ui, t.tx("Gerar novas palavras de recuperação", "Generate new recovery words"), idle && !self.typed_words.is_empty()).on_disabled_hover_text(t.tx("Digite a senha mestra atual no campo acima.", "Enter the current master password in the field above.")).clicked() {
                    self.asked = Some(Asked::Words);
                }
                if ui::button(ui, t.t("passwords.export"), idle).clicked() {
                    if let Some(f) = rfd::FileDialog::new().set_file_name(format!("darkhub-vault-{}.dhv", chrono::Local::now().format("%Y-%m-%d"))).save_file() {
                        self.vault_job(ui.ctx(), t, move |s, t| {
                            lock(&s.vault).export(&f)?;
                            Ok(Done::Said(format!("{} {}", t.tx("Cópia salva. Ela abre com a senha mestra atual:", "Backup saved. It opens with the current master password:"), f.display())))
                        });
                    }
                }
                if ui::button(ui, t.t("passwords.import"), idle).clicked() {
                    self.pick_import();
                }
                self.copies(ui, t);
            });
            ui::help(ui, t.tx("Para trocar as palavras, digite a senha mestra atual no campo acima.", "To change the words, enter the current master password in the field above."));
            ui.add_space(8.0);
            ui::section(ui, t.tx("Levar para outro PC", "Take to another PC"));
            ui::help(ui, t.tx("O cofre vai criptografado pelo Susuya e some em uma hora. Só quem tem o código recebe, e ele ainda pede a senha mestra.", "The vault travels encrypted through Susuya and is gone in one hour. Only who has the code gets it, and it still asks for the master password."));
            if let Some(s) = self.sent.clone() {
                ui.label(RichText::new(&s.code).monospace().color(P.strong));
                ui.horizontal(|ui| {
                    if ui::button(ui, t.tx("Copiar código", "Copy code"), true).clicked() {
                        self.copied(t, &s.code);
                    }
                    if ui::button(ui, t.tx("Apagar do Susuya", "Delete from Susuya"), !self.job.running()).clicked() {
                        let t = I18n::new(t.lang);
                        self.job.start(ui.ctx(), move || match vault_transfer::remove(&s) {
                            Ok(()) => Ok(Done::Said(t.tx("Apagado. O código não funciona mais.", "Deleted. The code no longer works.").into())),
                            Err(e) => Err(e.of(&t).to_string()),
                        });
                        self.sent = None;
                    }
                });
            } else if ui::button(ui, t.tx("Gerar código", "Create code"), !self.job.running()).clicked() {
                self.send(ui.ctx(), t);
            }
            ui.add_space(8.0);
            self.from_another(ui, t);
        });
    }

    fn change_master(&mut self, ui: &mut Ui, t: &I18n, alone: bool) {
        let ok = self.new_master(ui, t) && !self.job.running() && (alone || !self.typed_words.is_empty());
        let label = t.t("passwords.newMasterSave");
        if if alone { ui::primary(ui, label, ok) } else { ui::button(ui, label, ok) }.clicked() {
            let (old, new) = (std::mem::take(&mut self.typed_words), std::mem::take(&mut self.master));
            self.vault_job(ui.ctx(), t, move |s, _| lock(&s.vault).change_master(&old, &new).map(Done::Words));
        }
    }

    fn look(&mut self, ctx: &egui::Context) {
        let r = self.registry();
        self.looking.start(ctx, move || Ok(Done::Browsers(bridge::BROWSERS.iter().map(|b| (b.0, r.status(b.0))).collect())));
    }

    fn register(&mut self, ctx: &egui::Context, t: &I18n, browser: &'static str, on: bool) {
        let (r, b, t) = (self.registry(), self.bridge.clone(), I18n::new(t.lang));
        self.browsers = None;
        self.looking.start(ctx, move || {
            let done = if on {
                sys::bundled(HOST).ok_or_else(|| t.tx("O programa da ponte não veio nesta instalação.", "The bridge program is missing from this installation.").to_string()).and_then(|h| r.register(browser, &h).map_err(|e| e.to_string()))
            } else {
                r.unregister(browser).map_err(|e| e.to_string())
            };
            let now: Vec<_> = bridge::BROWSERS.iter().map(|b| (b.0, r.status(b.0))).collect();
            let mut started = Ok(());
            if let Some(b) = b {
                if now.iter().any(|x| x.1 == Reg::Ours) { started = b.start().map_err(|e| e.to_string()) } else { b.stop() }
            }
            done.and(started).map(|()| Done::Browsers(now))
        });
    }

    fn browser_section(&mut self, ui: &mut Ui, t: &I18n) {
        dh_core::ui::fold(t.t("vaultx.title")).id_salt("vault-browsers").show(ui, |ui| {
            if self.browsers.is_none() && !self.looking.running() && self.notice.as_ref().is_none_or(|n| n.0) {
                self.look(ui.ctx());
            }
            ui::help(ui, t.t("vaultx.subtitle"));
            let on = self.bridge.as_ref().is_some_and(|b| b.running());
            ui.colored_label(if on { P.ok } else { P.muted }, t.t(if on { "vaultx.bridgeOn" } else { "vaultx.bridgeOff" }));
            ui::section(ui, t.t("vaultx.browsers"));
            let mut act = None;
            egui::Grid::new("browsers").num_columns(3).spacing([20.0, 8.0]).show(ui, |ui| {
                for (b, s) in self.browsers.iter().flatten() {
                    ui.label(match *b { "chrome" => "Google Chrome", "edge" => "Microsoft Edge", _ => "Mozilla Firefox" });
                    let (c, k) = match s {
                        Reg::Ours => (P.ok, t.t("vaultx.registered")),
                        Reg::No => (P.muted, t.t("vaultx.notRegistered")),
                        Reg::Other => (P.warn, t.tx("Outra edição do DarkHub responde neste navegador", "Another DarkHub edition answers in this browser")),
                    };
                    ui.colored_label(c, k);
                    if ui::button(ui, t.t(if *s == Reg::Ours { "vaultx.unregister" } else { "vaultx.register" }), !self.looking.running()).clicked() {
                        act = Some((*b, *s));
                    }
                    ui.end_row();
                }
            });
            match act {
                Some((b, Reg::Other)) => self.asked = Some(Asked::Replace(b)),
                Some((b, s)) => self.register(ui.ctx(), t, b, s == Reg::No),
                None => {}
            }
            ui::help(ui, t.t("vaultx.loadHint"));
            if ui::button(ui, t.t("vaultx.openFolder"), true).clicked() {
                match sys::bundled("browser-extension/manifest.json") {
                    Some(f) => _ = sys::open_path(f.parent().unwrap_or(&f)),
                    None => self.notice = Some((false, t.t("vaultx.folderMissing").into())),
                }
            }
            ui::section(ui, t.t("vaultx.clients"));
            let clients = self.bridge.as_ref().map(|b| b.clients()).unwrap_or_default();
            if clients.is_empty() {
                ui::help(ui, t.t("vaultx.noClients"));
            }
            for (c, live) in clients {
                ui.horizontal(|ui| {
                    let when = |ms: i64| chrono::DateTime::from_timestamp_millis(ms).map_or("--".into(), |d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string());
                    ui.label(RichText::new(&c.name).color(P.strong));
                    let seen = if live { t.t("vaultx.connected").to_string() } else { c.last_seen_at.map_or(t.t("vaultx.never").into(), |s| format!("{} {}", t.t("vaultx.lastSeen"), when(s))) };
                    ui.label(RichText::new(format!("{}, {} {}, {seen}", c.browser, t.t("vaultx.pairedAt"), when(c.created_at))).size(12.0).color(P.muted));
                    if ui::button(ui, t.t("vaultx.revoke"), true).clicked() {
                        self.asked = Some(Asked::Revoke(c.id.clone()));
                    }
                });
            }
        });
    }

    fn questions(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(a) = self.asked.take() else { return };
        let ctx = ui.ctx().clone();
        let site = |id: &str| lock(&self.shared.vault).get(id).map(|e| (e.site.clone(), e.username.clone()));
        let (title, text, action) = match &a {
            Asked::Delete(id) => {
                let Some((s, u)) = site(id) else { return };
                (t.t("passwords.delete"), t.t("passwords.confirmDelete").replace("{site}", &s).replace("{user}", &u), t.t("passwords.delete"))
            }
            Asked::Import(f) => (t.t("passwords.import"), format!("{}\n{}", f.display(), t.tx("Este arquivo toma o lugar do cofre desta edição. O cofre atual, se houver, fica guardado como cópia na mesma pasta.", "This file takes the place of this edition's vault. The current vault, if any, is kept as a copy in the same folder.")), t.tx("Importar", "Import")),
            Asked::Replace(_) => (t.t("vaultx.register"), t.tx("Este navegador hoje fala com outra edição do DarkHub. Ao registrar, a extensão passa a falar com esta. Se você remover o registro aqui, o anterior volta.", "This browser now talks to another DarkHub edition. After registering, the extension talks to this one. If you remove the registration here, the previous one comes back.").into(), t.t("vaultx.register")),
            Asked::Revoke(_) => (t.t("vaultx.revoke"), t.tx("Este navegador deixa de receber logins e precisa ser pareado de novo.", "This browser stops getting logins and must be paired again.").into(), t.t("vaultx.revoke")),
            Asked::Words => (t.tx("Gerar novas palavras?", "Generate new words?"), t.tx("As palavras de recuperação atuais param de funcionar, e as cópias antigas deste cofre são apagadas. A senha mestra continua a mesma.", "The current recovery words stop working, and the old copies of this vault are deleted. The master password stays the same.").into(), t.tx("Gerar", "Generate")),
        };
        match ui::confirm(&ctx, t, "vault-ask", title, &text, action) {
            None => self.asked = Some(a),
            Some(false) => {
                if let Asked::Import(f) = a && f.file_name().is_some_and(|n| n == RECEIVED) {
                    let _ = std::fs::remove_file(f); // the next start tries again
                }
            }
            Some(true) => match a {
                Asked::Delete(id) => {
                    let r = lock(&self.shared.vault).remove(&id);
                    if let Err(e) = r {
                        self.notice = Some((false, format!("{} {}", t.t("passwords.errDelete"), why(t, &e))));
                    }
                }
                Asked::Import(f) => self.import(&ctx, t, f),
                Asked::Replace(b) => self.register(&ctx, t, b, true),
                Asked::Revoke(id) => {
                    if let Some(Err(e)) = self.bridge.as_ref().map(|b| b.revoke(&id)) {
                        self.notice = Some((false, e.to_string()));
                    }
                }
                Asked::Words => {
                    let m = std::mem::take(&mut self.typed_words);
                    self.vault_job(&ctx, t, move |s, _| lock(&s.vault).renew_words(&m).map(Done::Words));
                }
            },
        }
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &egui::Context) {
        self.init(ctx);
        let (s, c) = (self.shared.clone(), ctx.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            if !lock(&s.vault).unlocked() {
                continue;
            }
            let min = s.minutes.load(Relaxed);
            if min > 0 && lock(&s.used).elapsed() >= Duration::from_secs(u64::from(min) * 60) || win::session_locked() {
                s.lock_now();
                c.request_repaint();
            }
        });
        win::on_suspend(self.shared.clone());
        let (r, b) = (self.registry(), self.bridge.clone());
        let old = self.shared.old.with_file_name("vault-bridge");
        std::thread::spawn(move || {
            if !settings::electron_installed() && let Some(h) = sys::bundled(HOST) {
                let _ = r.take_over(&old, &h); // the page shows the browser as not connected, with its button
            }
            if bridge::BROWSERS.iter().any(|x| r.status(x.0) == Reg::Ours) {
                let _ = b.map(|b| b.start()); // the page shows "bridge off" when this fails
            }
        });
    }

    fn hidden(&mut self, _: &mut Cx) {
        self.shown = None;
        self.forget();
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.init(ui.ctx());
        for r in [self.job.poll(), self.looking.poll()].into_iter().flatten() {
            self.receive(ui.ctx(), r, t);
        }
        if ui.input(|i| i.pointer.any_down() || !i.events.is_empty()) {
            *lock(&self.shared.used) = Instant::now();
        }
        ui::title(ui, t.t("passwords.title"), t.t("passwords.subtitle"));
        if let Some((ok, s)) = &self.notice {
            ui::notice(ui, if *ok { P.ok } else { P.bad }, s);
        }
        if let Some(w) = &self.words {
            let mut done = false;
            ui::card(ui, |ui| {
                ui::section(ui, t.t("passwords.recoveryTitle"));
                ui.label(RichText::new(w.as_str()).font(theme::mono(15.0)).color(P.strong));
                ui::help(ui, t.t("passwords.recoveryHint"));
                done = ui::primary(ui, t.tx("Já guardei as palavras", "I have kept the words"), true).clicked();
            });
            if done {
                self.words = None;
            }
            return;
        }
        // the vault is busy (or not looked at yet): the lists would wait for it
        if self.job.running() || self.found.is_none() {
            ui.horizontal(|ui| {
                dh_core::ui::spinner(ui);
                if let Some(stop) = &self.trip {
                    let stopping = stop.load(Relaxed);
                    ui.label(if stopping { t.tx("Cancelando...", "Cancelling...") } else { t.tx("Falando com o Susuya...", "Talking to Susuya...") });
                    if ui::button(ui, t.t("common.cancel"), !stopping).clicked() {
                        stop.store(true, Relaxed);
                    }
                }
            });
            return;
        }
        let ours = self.found.unwrap_or_default();
        let (unlocked, words) = { let v = lock(&self.shared.vault); (v.unlocked(), v.via_recovery()) };
        if unlocked && words {
            ui::card(ui, |ui| {
                ui::section(ui, t.t("passwords.newMasterTitle"));
                ui::help(ui, t.t("passwords.newMasterHint"));
                self.change_master(ui, t, true);
            });
        } else if unlocked {
            if self.shared.old_waits.load(Relaxed) {
                self.old_vault(ui, t);
            }
            self.entry_form(ui, t);
            self.list(ui, t);
            self.options(ui, t);
        } else {
            self.shown = None;
            if ours { self.locked(ui, t) } else { self.no_vault(ui, t) }
        }
        self.copy_list(ui, t);
        self.browser_section(ui, t);
        self.questions(ui, t);
    }
}

// ---- Windows ----

/// Sequence number of our copy, 0 when there is none.
static COPIED: AtomicU32 = AtomicU32::new(0);

/// Copies a secret out of the clipboard history and the cloud, and takes it back after a while.
fn copy_secret(s: &str) -> bool {
    let wide = Zeroizing::new(s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    let Some(n) = win::set_clipboard(Some(&wide)) else { return false };
    COPIED.store(n, Relaxed);
    std::thread::spawn(move || {
        std::thread::sleep(CLIPBOARD);
        if COPIED.load(Relaxed) == n {
            clear_clipboard();
        }
    });
    true
}

fn clear_clipboard() {
    let n = COPIED.swap(0, Relaxed);
    if n != 0 && win::clipboard_number() == n {
        win::set_clipboard(None);
    }
}

/// The question of the bridge, over any window: the page may not be open. Cancel is the default.
fn ask(q: Question, stop: &AtomicBool) -> bool {
    let t = I18n::new(settings::load::<settings::Settings>("settings").lang());
    let (title, text) = question_text(&t, &q);
    win::message_box(title, text, stop)
}

fn question_text(t: &I18n, q: &Question) -> (String, String) {
    let pt = t.lang == Lang::Pt;
    match q {
        Question::Pair { code, name, browser } => (
            t.tx("Parear extensão do navegador", "Pair browser extension").into(),
            if pt {
                format!("Um navegador quer se conectar ao cofre do DarkHub.\n\nNavegador: {browser} ({name})\nCódigo: {code}\n\nClique em OK só se este mesmo código aparece agora na extensão DarkHub Vault. A extensão poderá listar e preencher logins dos sites que você visitar enquanto o cofre estiver desbloqueado.")
            } else {
                format!("A browser wants to connect to the DarkHub vault.\n\nBrowser: {browser} ({name})\nCode: {code}\n\nClick OK only if this same code is showing in the DarkHub Vault extension right now. The extension will be able to list and fill logins for the sites you visit while the vault is unlocked.")
            },
        ),
        Question::Save { host, username, update, client } => {
            let user = if username.is_empty() { t.tx("(sem usuário)", "(no username)") } else { username };
            let what = if *update { t.tx("Atualizar a senha deste login no cofre do DarkHub?", "Update the password of this login in the DarkHub vault?") } else { t.tx("Salvar este login no cofre do DarkHub?", "Save this login to the DarkHub vault?") };
            (t.tx("Salvar login do navegador", "Save browser login").into(), format!("{what}\n\n{}: {host}\n{}: {user}\n{}: {client}", t.tx("Site", "Site"), t.tx("Usuário", "Username"), t.tx("Origem", "From")))
        }
    }
}

mod win {
    use super::*;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND, LPARAM, WPARAM};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Power::{DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, PowerRegisterSuspendResumeNotification};
    use windows::Win32::System::RemoteDesktop::{WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{BOOL, HSTRING, PWSTR, w};

    pub fn clipboard_number() -> u32 {
        // SAFETY: no arguments.
        unsafe { GetClipboardSequenceNumber() }
    }

    /// Replaces the clipboard with UTF-16 text (or nothing) and returns its new number.
    pub fn set_clipboard(text: Option<&[u8]>) -> Option<u32> {
        let put = |format: u32, data: &[u8]| -> bool {
            // SAFETY: the block has the size that is copied, and belongs to the clipboard once SetClipboardData accepts it.
            unsafe {
                let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, data.len()) else { return false };
                let p = GlobalLock(h);
                if p.is_null() {
                    let _ = GlobalFree(Some(h));
                    return false;
                }
                std::ptr::copy_nonoverlapping(data.as_ptr(), p.cast(), data.len());
                let _ = GlobalUnlock(h); // "error" here means unlocked
                if SetClipboardData(format, Some(HANDLE(h.0))).is_err() {
                    let _ = GlobalFree(Some(h));
                    return false;
                }
                true
            }
        };
        // SAFETY: opened and closed on this thread.
        unsafe {
            // another program may hold it for an instant
            let open = (0..10).any(|i| { if i > 0 { std::thread::sleep(Duration::from_millis(10)) }; OpenClipboard(None).is_ok() });
            if !open {
                return None;
            }
            let mut ok = EmptyClipboard().is_ok();
            if let Some(b) = text {
                // the marks go first: with the text in and a mark missing, the history could keep it
                for f in [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("CanIncludeInClipboardHistory"), w!("CanUploadToCloudClipboard")] {
                    ok = ok && put(RegisterClipboardFormatW(f), &[0; 4]);
                }
                ok = ok && put(13, b); // CF_UNICODETEXT
                if !ok {
                    let _ = EmptyClipboard();
                }
            }
            let _ = CloseClipboard();
            ok.then(clipboard_number)
        }
    }

    pub fn session_locked() -> bool {
        let (mut p, mut n) = (PWSTR::null(), 0);
        // SAFETY: Windows allocates the answer; its size is checked and it is freed here.
        unsafe {
            if WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut p, &mut n).is_err() || p.is_null() {
                return false;
            }
            let i = p.0.cast::<WTSINFOEXW>();
            let locked = n as usize >= size_of::<WTSINFOEXW>() && (*i).Level == 1 && (*i).Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_LOCK as i32;
            WTSFreeMemory(p.0.cast());
            locked
        }
    }

    unsafe extern "system" fn suspending(ctx: *const core::ffi::c_void, kind: u32, _: *const core::ffi::c_void) -> u32 {
        if kind == PBT_APMSUSPEND {
            // SAFETY: `on_suspend` leaks this Arc, so it lives as long as the process.
            unsafe { &*ctx.cast::<Shared>() }.lock_now();
        }
        0
    }

    /// Locks before the PC sleeps: the key must not go to the hibernation file.
    pub fn on_suspend(s: Arc<Shared>) {
        let p = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS { Callback: Some(suspending), Context: Arc::into_raw(s) as *mut _ }));
        let mut h = std::ptr::null_mut();
        // SAFETY: the parameters and what they point to live as long as the process.
        let _ = unsafe { PowerRegisterSuspendResumeNotification(DEVICE_NOTIFY_CALLBACK, HANDLE((p as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast()), &mut h) };
    }

    unsafe extern "system" fn close(h: HWND, _: LPARAM) -> BOOL {
        // SAFETY: a window of the thread that shows our own message.
        let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        true.into()
    }

    pub fn message_box(title: String, text: String, stop: &AtomicBool) -> bool {
        let (tx, rx) = std::sync::mpsc::channel();
        let (tell, thread) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // SAFETY: both texts live through the call.
            let yes = unsafe {
                let _ = tell.send(GetCurrentThreadId());
                MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(title), MB_OKCANCEL | MB_DEFBUTTON2 | MB_ICONQUESTION | MB_SETFOREGROUND | MB_TOPMOST) == IDOK
            };
            let _ = tx.send(yes);
        });
        let Ok(id) = thread.recv() else { return false };
        loop {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(yes) => return yes,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return false,
                // SAFETY: only posts messages to the windows of that thread.
                Err(_) if stop.load(Relaxed) => _ = unsafe { EnumThreadWindows(id, Some(close), LPARAM(0)) },
                Err(_) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::tests::Dir;
    use dh_core::sensors::Sensors;
    use egui_kittest::{Harness, kittest::Queryable};

    fn wait(h: &mut Harness<'_, Page>, label: &str) {
        for _ in 0..400 {
            h.step();
            if h.query_all_by_label(label).next().is_some() {
                h.run_steps(2); // what closed on that frame moves the rest
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("waited too long for {label}");
    }
    fn write(h: &mut Harness<'_, Page>, label: &str, text: &str) {
        h.get_by_label(label).focus();
        h.step();
        h.get_by_label(label).type_text(text);
        h.step();
    }

    /// A whole life on a temporary vault: create, words, unlock, add, reveal, lock.
    #[test]
    fn create_unlock_add_and_lock() {
        static COPY: Mutex<String> = Mutex::new(String::new());
        let d = Dir::new("page");
        let page = Page::at(d.0.clone(), d.0.join("none"), |s| { *lock(&COPY) = s.into(); true });
        let sensors = Sensors::start(|| {});
        let mut first = true;
        let mut h = Harness::builder().with_size(egui::vec2(1100.0, 1400.0)).build_ui_state(move |ui, p: &mut Page| {
            if std::mem::take(&mut first) {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
            }
            dh_core::Page::show(p, ui, &mut Cx { t: &I18n::new(Lang::En), sensors: &sensors, go: &mut None });
        }, page);
        wait(&mut h, "Create Vault");
        write(&mut h, "Master password", "senha inventada 1");
        write(&mut h, "Confirm password", "senha inventada 1");
        h.get_by_label("Create").click();
        wait(&mut h, "I have kept the words");
        assert_eq!(h.state().words.as_ref().unwrap().split(' ').count(), 16);
        h.get_by_label("I have kept the words").click();
        wait(&mut h, "Unlock Vault");
        write(&mut h, "Master password", "errada");
        h.get_by_label("Unlock").click();
        wait(&mut h, "Wrong password or words (or the file was changed).");
        write(&mut h, "Master password", "senha inventada 1");
        h.get_by_label("Unlock").click();
        wait(&mut h, "Add credential");
        h.get_by_label("Add credential").click();
        wait(&mut h, "Site / App");
        write(&mut h, "Site / App", "exemplo.com");
        write(&mut h, "Password", "segredo-inventado");
        h.get_by_label("Save credential").click();
        wait(&mut h, "Copy password");
        assert!(h.query_by_label("segredo-inventado").is_none());
        h.get_by_label("Reveal").click();
        wait(&mut h, "segredo-inventado");
        h.get_by_label("Copy password").click();
        h.step();
        h.step();
        assert_eq!(*lock(&COPY), "segredo-inventado");
        // a password typed and not saved comes back after the lock, and is nowhere in between
        h.get_by_label("Add credential").click();
        wait(&mut h, "Site / App");
        write(&mut h, "Password", "ainda-sem-site");
        h.get_by_label("Lock").click();
        wait(&mut h, "Unlock Vault");
        assert!(h.query_by_label("segredo-inventado").is_none() && lock(&h.state().shared.vault).entries().is_empty() && lock(&h.state().shared.form).is_none());
        write(&mut h, "Master password", "senha inventada 1");
        h.get_by_label("Unlock").click();
        wait(&mut h, "Save credential");
        assert_eq!(lock(&h.state().shared.form).as_ref().unwrap().1.password.as_str(), "ainda-sem-site");
    }
    /// The previous edition's vault is in use without asking, and what is saved there later still comes.
    #[test]
    fn the_electron_vault_is_adopted_and_followed() {
        let d = Dir::new("adopt");
        let old = d.0.join("electron.dhv");
        let master = || With::Master("senha inventada 1".to_string().into());
        std::fs::copy(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/vault-strong.json"), &old).unwrap();
        let original = std::fs::read(&old).unwrap();
        let s = Page::at(d.0.join("new"), old.clone(), |_| true).shared.clone();
        assert!(s.adopt().unwrap() && !s.adopt().unwrap() && s.old_news().is_none());
        let path = lock(&s.vault).path.clone();
        let o = vault::open_file(&path, &master()).unwrap();
        lock(&s.vault).enter(o).unwrap();
        assert_eq!(lock(&s.vault).entries().len(), 2);
        assert_eq!(s.bring(&master()), Ok(0));
        assert_eq!(std::fs::read(&old).unwrap(), original);
        let mut e = Vault::new(old.clone());
        e.enter(vault::open_file(&old, &master()).unwrap()).unwrap();
        e.add(Draft { site: "depois".into(), password: "x".to_string().into(), ..Default::default() }).unwrap();
        assert_eq!(s.bring(&With::Master("outra senha".to_string().into())), Err(Fail::Password));
        assert!(s.old_news().is_some());
        assert_eq!((s.bring(&master()), s.old_news()), (Ok(1), None));
        assert_eq!(lock(&s.vault).entries().len(), 3);
    }
    #[test]
    fn the_question_shows_what_is_being_allowed() {
        let (_, s) = question_text(&I18n::new(Lang::Pt), &Question::Pair { code: "123 456".into(), name: "Meu Chrome".into(), browser: "chrome".into() });
        assert!(s.contains("123 456") && s.contains("Meu Chrome"));
        win::session_locked(); // only that reading it does not fail
    }
}
