//! The password vault: its lock, how it is made, the list with the entry beside it, the warnings, the browser and the copies.
use crate::bridge::{self, Bridge, Client, Question, Reg, Registry, free, lock};
use crate::csv;
use crate::vault::{self, Draft, Entry, Fail, Renewed, Secret, Vault, With};
use dh_core::i18n::{I18n, Lang};
use dh_core::theme::{self, P};
use dh_core::{Cx, motion, nav, settings, sys, ui};
use dh_network::vault_transfer::{self, Sent};
use eframe::egui::{self, Align, Align2, Color32, FontId, Id, Layout, Margin, Rect, Response, RichText, Role, Sense, Shape, Stroke, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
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

/// The copy buttons of the previous passwords.
const OLD: [&str; vault::PREVIOUS] = ["old1", "old2", "old3", "old4", "old5"];

/// `Shared::open`.
const CLOSED: u8 = 0;
const OPEN: u8 = 1;
/// Opened with the recovery words: a new master password comes first.
const BY_WORDS: u8 = 2;

/// What the page, the browser bridge and the auto-lock share.
struct Shared {
    vault: Arc<Mutex<Vault>>,
    /// What the page shows. It changes with the vault held, and only when everything is ready.
    open: AtomicU8,
    used: Mutex<Instant>,
    minutes: AtomicU32,
    /// Locked by itself since the last time the page was open.
    auto: AtomicBool,
    /// The Electron edition's vault, and whether it has content that was not brought here yet.
    old: PathBuf,
    old_waits: AtomicBool,
    /// Here, and not in the page, so that locking reaches it. Taken before the vault, never after.
    form: Mutex<Option<Form>>,
    /// The same, but taken after the vault.
    list: Mutex<List>,
    /// Why what was being typed could not be kept when the vault locked, until it is said.
    lost: Mutex<Option<Fail>>,
    /// It did not open because the file is damaged, not because of the password: the page then shows the ways back.
    broken: AtomicBool,
}
/// The entry being edited (None: a new one) and what was typed.
type Form = (Option<String>, Draft);

/// Nothing is lost without this form: it is empty, or says what the vault has.
fn untouched(v: &Vault, (id, d): &Form) -> bool {
    let old = id.as_ref().and_then(|i| v.get(i));
    let kept = |e: &Entry| (d.password.is_empty() && old.is_some() || d.password == e.password) && (&d.site, &d.username, &d.notes, &d.totp) == (&e.site, &e.username, &e.notes, &e.totp);
    match old {
        Some(e) => kept(e),
        None => [&d.site, &d.username, &*d.password, &*d.notes, &*d.totp].iter().all(|s| s.is_empty()) || v.entries().iter().any(kept),
    }
}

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

    /// The vault is open: the page shows it, with what the form had when it was locked. True when there was something.
    fn opened(&self) -> bool {
        let mut form = lock(&self.form);
        let v = lock(&self.vault);
        let back = v.draft().filter(|_| form.is_none());
        let some = back.is_some();
        if some {
            *form = back;
        }
        // Windows may have been locked meanwhile
        self.open.store(if !v.unlocked() { CLOSED } else if v.via_recovery() { BY_WORDS } else { OPEN }, Relaxed);
        self.auto.store(false, Relaxed);
        some
    }

    /// What was typed in the form goes to the encrypted file and comes back with the next unlock.
    fn lock_vault(&self) -> bool {
        let mut form = lock(&self.form);
        let mut v = lock(&self.vault);
        let was = v.unlocked();
        if let Some(f) = form.take().filter(|_| was) {
            // saved an instant ago, or nothing was typed
            let same = untouched(&v, &f);
            if let Err(e) = v.keep_draft((!same).then_some(f)) && !same {
                *lock(&self.lost) = Some(e);
            }
        }
        v.lock();
        *lock(&self.list) = List::default();
        self.open.store(CLOSED, Relaxed);
        was
    }
    fn lock_now(&self) {
        if self.lock_vault() {
            self.auto.store(true, Relaxed);
        }
    }
}

/// What the page knows of an entry without opening it: never its password, only what was found out about it.
struct Row {
    id: String,
    name: String,
    user: String,
    /// What the search looks at.
    find: String,
    letter: String,
    tint: Color32,
    weak: bool,
    /// Its place in `List::groups` when others have the same password.
    group: Option<usize>,
    totp: bool,
}
#[derive(Default)]
struct List {
    /// `Vault::rev` it was made from.
    rev: u64,
    all: Vec<Row>,
    /// Entries with the same password: places in `all`.
    groups: Vec<Vec<usize>>,
}
impl List {
    fn of(v: &Vault) -> Self {
        let same = vault::repeated(v.entries());
        let mut group = vec![None; v.entries().len()];
        for (g, places) in same.iter().enumerate() {
            places.iter().for_each(|n| group[*n] = Some(g));
        }
        let mut all: Vec<Row> = v.entries().iter().zip(group).map(|(e, group)| {
            let name = name_of(&e.site);
            let (letter, tint) = letter_of(&name);
            Row { id: e.id.clone(), user: e.username.clone(), find: nav::plain(&format!("{} {}", e.site, e.username)), letter, tint, weak: !e.password.is_empty() && vault::strength(&e.password) < vault::WEAK, group, totp: !e.totp.is_empty(), name }
        }).collect();
        all.sort_by_cached_key(|r| (nav::plain(&r.name), nav::plain(&r.user)));
        let mut groups = vec![vec![]; same.len()];
        for (n, r) in all.iter().enumerate() {
            r.group.iter().for_each(|g| groups[*g].push(n));
        }
        Self { rev: v.rev, all, groups }
    }
}

/// How the list calls a site: its address without what is around it, or the text as it was typed.
fn name_of(site: &str) -> String {
    bridge::entry_site(site).map_or_else(|| site.trim().to_string(), |s| s.host.trim_start_matches("www.").to_string())
}
/// What the vault does not have, each once. Another page of the same site is the same site.
fn news(have: &[Entry], mut all: Vec<Draft>) -> Vec<Draft> {
    let place = |s: &str| bridge::entry_site(s).map_or_else(|| (s.trim().to_lowercase(), None), |x| (x.host.trim_start_matches("www.").to_string(), x.port));
    let new: Vec<bool> = {
        let mut seen: std::collections::HashSet<_> = have.iter().map(|e| (place(&e.site), e.username.trim(), e.password.as_str())).collect();
        all.iter().map(|d| seen.insert((place(&d.site), d.username.trim(), d.password.as_str()))).collect()
    };
    let mut new = new.into_iter();
    all.retain(|_| new.next() == Some(true));
    all
}
/// Every site has its letter and its hue, and `mail.exemplo.com` has those of `exemplo.com`.
fn letter_of(name: &str) -> (String, Color32) {
    let brand = bridge::registrable(name).unwrap_or(name);
    let letter = brand.chars().find(|c| c.is_alphanumeric()).map_or("?".into(), |c| c.to_uppercase().to_string());
    let n = brand.bytes().fold(5usize, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
    (letter, [P.sky, P.rose, P.lime, P.violet, P.peach, P.teal][n % 6])
}
/// The letter on the dark side of an eclipse of its own hue.
fn mark(ui: &Ui, r: Rect, letter: &str, tint: Color32) {
    let (p, c, out) = (ui.painter(), r.center(), r.height() / 2.0 - 0.5);
    p.circle_filled(c, out, P.bg.lerp_to_gamma(tint, 0.09));
    ui::crescent(p, c, out, (out * 0.16).max(2.0), -0.9, tint.gamma_multiply(0.75));
    p.text(c, Align2::CENTER_CENTER, letter, theme::display(r.height() * 0.42), tint.lerp_to_gamma(P.strong, 0.35));
}

enum Done {
    Nothing,
    /// Our vault exists; whether it has just come from the Electron edition.
    Found(bool, bool),
    Words(Renewed),
    /// Copies kept next to the vault.
    Copies(Vec<vault::Copy>),
    /// How many entries came from the Electron vault, and whether something was being typed when it locked.
    Opened(usize, bool),
    Saved(String),
    Said(String),
    Browsers(Vec<(&'static str, Reg)>),
    /// Waiting at Susuya for the other PC.
    Sent(Sent),
    /// Taken back from Susuya.
    Removed,
    /// The vault of the other PC, still in a file apart.
    Received(PathBuf),
    Csv(Csv),
}
type Answer = Result<Done, String>;

/// A list of passwords in a CSV: what is new in it, how many are here already and how many cannot come.
struct Csv {
    file: PathBuf,
    new: Vec<Draft>,
    same: usize,
    bad: usize,
}

/// What `Page::job` is doing, where the page shows it.
#[derive(Clone, Copy, PartialEq)]
enum Doing {
    Open,
    Create,
    Save,
    Other,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    List,
    Care,
    Browser,
    Safety,
}

/// Over the page.
enum Window {
    Master,
    Words,
    Receive,
    Copies(Vec<vault::Copy>),
}

enum Asked {
    Delete(String),
    Import(PathBuf),
    Csv(Csv),
    Replace(&'static str),
    Revoke(String),
}

pub struct Page {
    dir: PathBuf,
    shared: Arc<Shared>,
    copy: fn(&str) -> bool,
    bridge: Option<Arc<Bridge>>,
    job: ui::Job<Answer>,
    doing: Doing,
    /// Through Susuya, which takes its time: the vault goes on being used. The flag stops it.
    trip: ui::Job<Answer>,
    stop: Arc<AtomicBool>,
    looking: ui::Job<Answer>,
    pick: ui::Ask<PathBuf>,
    pick_csv: ui::Ask<PathBuf>,
    save_as: ui::Ask<PathBuf>,
    found: Option<bool>,
    notice: Option<(bool, String, Instant)>,
    // typed: `forget` empties them
    master: Secret,
    again: Secret,
    old_master: Secret,
    typed_words: Secret,
    code: Secret,
    /// The one field that shows what is typed in it.
    see: Option<&'static str>,
    /// The next password field takes the keyboard.
    fresh: bool,
    /// Shown once, until the user says they are kept.
    words: Option<Secret>,
    /// The vault was made now: the steps stay in sight until it opens.
    new: bool,
    /// The ways back are unfolded, and the words are the one in use.
    back: bool,
    by_words: bool,
    /// Where the dial of the lock is, in radians.
    dial: f32,
    /// The part of the browser, with the vault closed.
    outside: bool,
    part: Part,
    /// The part that a link from outside asked for, while the vault was closed.
    wish: Option<Part>,
    /// Which form this is: its fields are new ones, so Ctrl+Z does not bring what another entry had.
    turn: u32,
    chosen: Option<String>,
    /// The form is what stands beside the list, and its password came from the generator.
    writing: bool,
    made: bool,
    len: usize,
    sets: [bool; 4],
    query: String,
    shown: Option<(String, Instant)>,
    /// The button that copied last, and when.
    copied: Option<(&'static str, Instant)>,
    window: Option<Window>,
    asked: Option<Asked>,
    browsers: Option<Vec<(&'static str, Reg)>>,
    /// The last answer of `Bridge::look`.
    link: (bool, Vec<(Client, bool)>),
    sent: Option<Sent>,
    /// The vault was open on the last frame.
    was_open: bool,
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
        // the thread that would do it ends with the app
        for _ in 0..5 {
            if clear_clipboard() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn why(t: &I18n, e: &Fail) -> String {
    match e {
        Fail::Password => t.tx("Senha ou palavras erradas.", "Wrong password or words.").into(),
        Fail::Damaged => t.tx("A senha está certa, mas o conteúdo deste arquivo está danificado. Volte para uma cópia guardada.", "The password is right, but what is in this file is damaged. Go back to a copy that was kept.").into(),
        Fail::TooBig => t.tx("O cofre ficaria grande demais (mais de 64 MB) e nada foi gravado. Tire o texto mais longo das anotações.", "The vault would be too big (over 64 MB) and nothing was saved. Take the longest text out of the notes.").into(),
        Fail::Short => t.tx("A senha mestra precisa de pelo menos 8 caracteres.", "The master password needs at least 8 characters.").into(),
        Fail::Locked => t.tx("O cofre está trancado.", "The vault is locked.").into(),
        Fail::NotAVault => t.tx("Este arquivo não é um cofre do DarkHub ou está danificado.", "This file is not a DarkHub vault or is damaged.").into(),
        Fail::Changed => t.tx("O arquivo do cofre foi trocado por outro enquanto este estava aberto. Nada foi gravado: tranque e abra de novo.", "The vault file was replaced by another one while this one was open. Nothing was written: lock it and open it again.").into(),
        Fail::Gone => t.tx("Esta senha não está mais no cofre. Salve de novo para guardar como nova.", "This password is not in the vault any more. Save again to keep it as a new one.").into(),
        Fail::Io(e) => e.clone(),
    }
}
fn lost(t: &I18n, e: &Fail) -> String {
    format!("{} {}", t.tx("O que você estava digitando não pôde ser guardado quando o cofre trancou:", "What you were typing could not be kept when the vault locked:"), why(t, e))
}
fn delete_it(t: &I18n, f: &std::path::Path) -> String {
    format!("{} {}", t.tx("Depois apague este arquivo, porque nele as senhas estão sem proteção:", "Then delete this file, because the passwords in it have no protection:"), f.display())
}
/// The day, or the day and the hour, as written here.
fn day(t: &I18n, ms: i64, hour: bool) -> String {
    let f = match (t.lang == Lang::Pt, hour) {
        (true, false) => "%d/%m/%Y",
        (true, true) => "%d/%m/%Y %H:%M",
        (false, false) => "%Y-%m-%d",
        (false, true) => "%Y-%m-%d %H:%M",
    };
    chrono::DateTime::from_timestamp_millis(ms).map_or("--".into(), |d| d.with_timezone(&chrono::Local).format(f).to_string())
}

/// How strong a password is: 0 to 100, the colour of that state and its word.
fn how(t: &I18n, p: &str) -> (u32, Color32, &'static str) {
    let n = vault::strength(p);
    let (c, s) = match n {
        0..vault::WEAK => (P.bad, t.tx("Fraca", "Weak")),
        vault::WEAK..70 => (P.warn, t.tx("Média", "Fair")),
        70..90 => (P.ok, t.tx("Forte", "Strong")),
        _ => (P.ok, t.tx("Muito forte", "Very strong")),
    };
    (n, c, s)
}

/// A field with its name above. A secret one ends in an eye; `see` is the one that is open.
#[allow(clippy::too_many_arguments)]
fn field(ui: &mut Ui, t: &I18n, see: &mut Option<&'static str>, id: &'static str, label: &str, hint: &str, text: &mut String, secret: bool) -> Response {
    let l = ui.label(RichText::new(label).size(12.0).color(P.soft));
    let r = line(ui, t, see, id, hint, text, secret, f32::INFINITY).labelled_by(l.id);
    ui.add_space(3.0);
    r
}
#[allow(clippy::too_many_arguments)]
fn line(ui: &mut Ui, t: &I18n, see: &mut Option<&'static str>, id: &'static str, hint: &str, text: &mut String, secret: bool, width: f32) -> Response {
    if text.is_empty() && *see == Some(id) {
        *see = None; // the next password starts hidden
    }
    let open = *see == Some(id);
    let font = if open { theme::mono(13.0) } else { FontId::proportional(13.0) };
    let right = if secret { 34 } else { 11 };
    let here = ui.make_persistent_id(id);
    if secret && text.is_empty() {
        forget_typed(ui, here);
    }
    let r = ui.add(egui::TextEdit::singleline(text).id(here).hint_text(hint).font(font).password(secret && !open).desired_width(width).margin(Margin { left: 11, right, top: 8, bottom: 8 }));
    if secret && !text.is_empty() {
        let b = ui.interact(Rect::from_center_size(pos2(r.rect.right() - 18.0, r.rect.center().y), Vec2::splat(26.0)), r.id.with("eye"), Sense::click());
        let name = if open { t.tx("Ocultar o que foi digitado", "Hide what was typed") } else { t.tx("Mostrar o que foi digitado", "Show what was typed") };
        b.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        ui::icon_at(ui, if open { "EyeOff" } else { "Eye" }, b.rect.center(), 15.0, if b.hovered() || b.has_focus() { P.strong } else { P.muted });
        if b.clicked() {
            *see = (!open).then_some(id);
        }
        b.on_hover_text(name);
    }
    r
}
/// Ctrl+Z does not bring back a secret that was taken out of its field.
fn forget_typed(ui: &Ui, id: egui::Id) {
    if let Some(mut s) = egui::text_edit::TextEditState::load(ui.ctx(), id) {
        s.clear_undoer();
    }
}
fn entered(ui: &Ui, r: &Response) -> bool {
    r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}

/// The lock: a dial that turns one of its 16 marks with each thing typed, and round and round while the vault opens.
fn dial(ui: &mut Ui, size: f32, angle: &mut f32, typed: usize, opening: bool) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let (ctx, id, tint) = (ui.ctx().clone(), Id::unique("vault-dial"), ui::here(ui.ctx()).tint);
    const STEP: f32 = TAU / 16.0;
    if opening {
        ctx.request_repaint_after(Duration::from_millis(33));
        *angle = motion::to(&ctx, id, *angle + 2.8 * ui.input(|i| i.unstable_dt).min(0.1), 0.0);
    } else {
        // on to the next place that looks the same, instead of unwinding all its turns
        let goal = typed as f32 * STEP;
        *angle = motion::to(&ctx, id, goal + TAU * ((*angle - goal) / TAU).round(), motion::SLOW);
    }
    let woke = motion::on(&ctx, id.with("open"), opening, motion::SLOW);
    let (p, c, out, at) = (ui.painter(), r.center(), size / 2.0, *angle - 0.9);
    let (body, to) = (out * 0.62, Vec2::angled(at));
    ui::glow(ui, r.expand(out * 0.6), c + body * to, out * 1.25, tint, 0.13 + 0.07 * woke);
    ui::engraving(p, c, body * 1.07, out, 150, tint, |q| 0.10 + 0.80 * (0.5 + 0.5 * (q - c).normalized().dot(to)).powi(3));
    p.circle_filled(c, body, P.bg.lerp_to_gamma(tint, 0.05));
    ui::crescent(p, c, body, body * 0.13, at, tint);
    for n in 0..16u8 {
        let (u, long) = (Vec2::angled(*angle + f32::from(n) * STEP - FRAC_PI_2), n % 4 == 0);
        p.line_segment([c + body * 0.80 * u, c + body * if long { 0.68 } else { 0.73 } * u], Stroke::new(if long { 1.8 } else { 1.2 }, if long { P.soft } else { P.faint }));
    }
    let top = c - vec2(0.0, body * 0.84);
    p.add(Shape::convex_polygon(vec![top + vec2(0.0, 5.0), top + vec2(-4.0, -2.0), top + vec2(4.0, -2.0)], P.corona, Stroke::NONE));
    ui::icon_lit(ui, if opening { "Unlock" } else { "Lock" }, c, (size * 0.21).round(), tint.lerp_to_gamma(P.strong, 0.35), woke);
    p.circle_filled(c + body * 0.935 * to, (body * 0.055).max(2.5), tint.lerp_to_gamma(P.iris, woke));
}

/// Where the person is on the way to a vault.
fn steps(ui: &mut Ui, t: &I18n, now: usize) {
    let names = [t.tx("Senha mestra", "Master password"), t.t("passwords.recoveryTitle"), t.tx("Abrir o cofre", "Open the vault")];
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{} {}/3: {}", t.tx("Passo", "Step"), now + 1, names[now])));
    let (tint, y, wide) = (ui::here(ui.ctx()).tint, r.center().y, r.width() / 3.0);
    for (n, name) in names.into_iter().enumerate() {
        let c = pos2(r.left() + wide * n as f32 + 14.0, y);
        let p = ui.painter();
        p.circle(c, 13.0, if n <= now { P.bg.lerp_to_gamma(tint, 0.16) } else { P.card }, Stroke::new(1.2, if n == now { tint } else { P.line_strong }));
        if n < now {
            ui::icon_at(ui, "Check", c, 13.0, tint);
        } else {
            p.text(c, Align2::CENTER_CENTER, n + 1, theme::semibold(12.0), if n == now { P.strong } else { P.muted });
        }
        let color = if n == now { P.strong } else { P.muted };
        let g = ui::text_in(ui, name, theme::medium(13.0), color, wide - 60.0, 1);
        let end = c.x + 24.0 + g.size().x;
        p.galley(pos2(c.x + 24.0, y - g.size().y / 2.0), g, color);
        if n < 2 {
            p.line_segment([pos2(end + 12.0, y), pos2(r.left() + wide * (n + 1) as f32 - 10.0, y)], Stroke::new(1.0, if n < now { tint.gamma_multiply(0.6) } else { P.line_strong }));
        }
    }
    ui.add_space(8.0);
}

/// One part of an entry: a thin line, what it is and its value at the left, its buttons at the right.
fn part(ui: &mut Ui, tall: f32, label: &str, buttons: impl FnOnce(&mut Ui), value: impl FnOnce(&mut Ui)) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
    ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, P.line));
    let mut ui = ui.new_child(UiBuilder::new().id_salt(label).max_rect(r).layout(Layout::left_to_right(Align::Center)));
    ui::at_right(&mut ui, buttons);
    let lines = ui.available_width();
    ui.vertical(|ui| {
        ui.set_width(lines);
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.add_space(10.0);
        ui.label(RichText::new(label).size(11.5).color(P.muted));
        value(ui);
    });
}

/// A secret in full: its lines end anywhere, a sign in it is no place to break.
fn cut(ui: &Ui, text: &str, size: f32, width: f32) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), theme::mono(size), P.strong, width);
    job.wrap.break_anywhere = true;
    ui.painter().layout_job(job)
}

/// The vault is in use by another thread for an instant: the place it will fill.
fn soon(ui: &mut Ui) {
    ui.ctx().request_repaint_after(Duration::from_millis(30));
    for tall in [58.0, 44.0, 44.0] {
        ui::skeleton(ui, vec2(ui.available_width(), tall));
    }
}

/// Free height under what is already drawn, as if the page was not scrolled: a list that grew with it would never end.
fn room(ui: &Ui) -> f32 {
    ui.clip_rect().height() - 48.0 - (ui.cursor().top() - ui.max_rect().top())
}

impl Page {
    fn at(dir: PathBuf, electron: PathBuf, copy: fn(&str) -> bool) -> Self {
        let shared = Shared {
            vault: Arc::new(Mutex::new(Vault::new(dir.join("vault.dhv")))),
            open: AtomicU8::new(CLOSED),
            used: Mutex::new(Instant::now()),
            minutes: AtomicU32::new(10),
            auto: AtomicBool::new(false),
            old: electron,
            old_waits: AtomicBool::new(false),
            form: Mutex::new(None),
            list: Mutex::default(),
            lost: Mutex::default(),
            broken: AtomicBool::new(false),
        };
        Self {
            dir, copy, shared: Arc::new(shared), bridge: None, job: ui::Job::default(), doing: Doing::Other, trip: ui::Job::default(), stop: Arc::default(), looking: ui::Job::default(),
            pick: ui::Ask::default(), pick_csv: ui::Ask::default(), save_as: ui::Ask::default(), found: None, notice: None,
            master: Secret::default(), again: Secret::default(), old_master: Secret::default(), typed_words: Secret::default(), code: Secret::default(),
            see: None, fresh: true, words: None, new: false, back: false, by_words: false, dial: 0.0, outside: false, part: Part::List, wish: None, turn: 0, chosen: None, writing: false, made: false,
            len: 20, sets: [true; 4], query: String::new(), shown: None, copied: None, window: None, asked: None, browsers: None, link: (false, vec![]), sent: None, was_open: false,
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
        self.bridge = Some(Bridge::new(self.dir.join("vault-bridge"), self.shared.vault.clone(), Box::new(ask), Box::new(move || c.request_repaint_of(egui::ViewportId::ROOT))));
        let (s, left) = (self.shared.clone(), self.dir.join(RECEIVED));
        // a file that is not a vault leaves the page as if there were none
        self.job.start(ctx, move || {
            let _ = std::fs::remove_file(left); // closed before answering whether to use it; usually there is none
            let came = s.adopt().unwrap_or(false);
            Ok(Done::Found(lock(&s.vault).path.exists(), came))
        });
    }

    /// Work on the vault away from the screen; `done` says what to show after.
    fn vault_job(&mut self, ctx: &egui::Context, t: &I18n, doing: Doing, f: impl FnOnce(&Shared, &I18n) -> Result<Done, Fail> + Send + 'static) {
        let (shared, t) = (self.shared.clone(), t.clone());
        self.notice = None;
        self.doing = doing;
        self.job.start(ctx, move || f(&shared, &t).map_err(|e| why(&t, &e)));
    }
    fn is(&self, doing: Doing) -> bool {
        self.doing == doing && self.job.running()
    }
    fn say(&mut self, ok: bool, s: impl Into<String>) {
        self.notice = Some((ok, s.into(), Instant::now()));
    }

    fn unlock(&mut self, ctx: &egui::Context, t: &I18n, with: With) {
        self.vault_job(ctx, t, Doing::Open, move |s, _| {
            let path = lock(&s.vault).path.clone();
            let o = vault::open_file(&path, &with).inspect_err(|e| s.broken.store(matches!(e, Fail::Damaged | Fail::NotAVault), Relaxed))?; // slow on purpose; without holding the vault
            let r = lock(&s.vault).enter(o);
            *lock(&s.used) = Instant::now();
            // most people used the same password in both editions
            let n = if r.is_err() { 0 } else {
                s.bring(&with).unwrap_or_else(|_| {
                    s.old_waits.store(true, Relaxed);
                    0
                })
            };
            let back = s.opened(); // also when only the better protection could not be saved
            r.map(|()| Done::Opened(n, back))
        });
    }

    fn receive(&mut self, ctx: &egui::Context, r: Result<Answer, ()>, t: &I18n) {
        match r {
            Ok(Ok(d)) => match d {
                Done::Nothing => {}
                Done::Sent(s) => self.sent = Some(s),
                Done::Removed => {
                    self.sent = None;
                    self.say(true, t.tx("Apagado. O código não funciona mais.", "Deleted. The code no longer works."));
                }
                // over a vault that exists it asks first
                Done::Received(f) => {
                    self.window = None;
                    self.code = Secret::default();
                    if self.found == Some(true) || self.job.running() { self.asked = Some(Asked::Import(f)) } else { self.import(ctx, t, f) }
                }
                Done::Copies(l) if l.is_empty() => self.say(true, t.tx("Nenhuma cópia guardada ainda. O DarkHub guarda uma antes de importar, juntar ou atualizar o cofre.", "No copy kept yet. DarkHub keeps one before importing, merging or upgrading the vault.")),
                Done::Copies(l) => self.window = Some(Window::Copies(l)),
                Done::Found(a, came) => {
                    self.found = Some(a);
                    if came {
                        self.say(true, t.tx("Suas senhas do DarkHub anterior já estão aqui. Use a mesma senha mestra.", "Your passwords from the previous DarkHub are already here. Use the same master password."));
                    }
                }
                Done::Words(w) => {
                    self.new = self.found == Some(false);
                    self.found = Some(true);
                    self.words = Some(w.words);
                    self.window = None;
                    self.forget();
                    let mut s = vec![];
                    if w.kept > 0 {
                        s.push(format!("{} {}", w.kept, t.tx("cópias de outro cofre (ou danificadas) continuam guardadas e abrem com a senha que tinham.", "copies of another vault (or damaged ones) are still kept and open with the password they had.")));
                    }
                    if w.stuck > 0 {
                        s.push(format!("{} {} {}", w.stuck, t.tx("cópias antigas deste cofre não puderam ser apagadas e ainda abrem com os segredos antigos. Apague os arquivos vault.dhv.bak em", "old copies of this vault could not be deleted and still open with the old secrets. Delete the vault.dhv.bak files in"), self.dir.display()));
                    }
                    if !s.is_empty() {
                        self.say(w.stuck == 0, s.join("\n"));
                    }
                }
                Done::Opened(n, back) => {
                    self.forget();
                    (self.window, self.new, self.back, self.by_words) = (None, false, false, false);
                    let wish = self.wish.take().filter(|_| !back);
                    (self.part, self.writing) = (wish.unwrap_or(Part::List), back);
                    if back {
                        self.say(true, t.tx("O que você estava digitando voltou. Salve ou cancele.", "What you were typing is back. Save it or cancel."));
                    } else if n > 0 {
                        self.say(true, format!("{n} {}", t.tx("itens vieram do cofre do DarkHub anterior.", "items came from the previous DarkHub's vault.")));
                    }
                    let e = lock(&self.shared.lost).take();
                    if let Some(e) = e {
                        self.say(false, lost(t, &e));
                    }
                }
                Done::Saved(id) => {
                    (self.chosen, self.writing) = (Some(id), false);
                }
                Done::Said(s) => {
                    self.say(true, s);
                    // a vault that was imported is one that exists
                    self.found = Some(self.found == Some(true) || self.dir.join("vault.dhv").exists());
                }
                Done::Browsers(b) => self.browsers = Some(b),
                Done::Csv(_) if self.shared.open.load(Relaxed) != OPEN => {} // it locked meanwhile
                Done::Csv(c) if c.new.is_empty() => self.say(true, format!("{} {}: {}. {}: {}.\n{}", t.tx("Nada novo neste arquivo.", "Nothing new in this file."), t.tx("Já no cofre", "Already in the vault"), c.same, t.tx("Sem senha ou sem site", "Without a password or a site"), c.bad, delete_it(t, &c.file))),
                Done::Csv(c) => self.asked = Some(Asked::Csv(c)),
            },
            Ok(Err(e)) => {
                self.say(false, e);
                if self.shared.broken.swap(false, Relaxed) {
                    (self.back, self.by_words) = (true, false);
                }
            }
            Err(()) => self.say(false, t.tx("A operação parou no meio. Tente de novo.", "The operation stopped halfway. Try again.")),
        }
        self.fresh = self.shared.open.load(Relaxed) == CLOSED;
        ctx.request_repaint();
    }

    fn forget(&mut self) {
        for s in [&mut self.master, &mut self.again, &mut self.typed_words, &mut self.old_master, &mut self.code] {
            *s = Secret::default();
        }
        self.see = None;
    }

    /// A new master password, typed twice, and how strong it is beside it. `current`: the one in use is asked too. True: go.
    fn new_master(&mut self, ui: &mut Ui, t: &I18n, current: bool, action: &str) -> bool {
        let side = if ui.available_width() > 760.0 { 300.0 } else { 214.0 };
        let mut go = false;
        ui.horizontal_top(|ui| {
            let wide = ui.available_width() - side - 28.0;
            ui.vertical(|ui| {
                ui.set_width(wide);
                if current {
                    let r = field(ui, t, &mut self.see, "current", t.tx("Senha mestra atual", "Current master password"), "", &mut self.typed_words, true);
                    if std::mem::take(&mut self.fresh) {
                        r.request_focus();
                    }
                }
                let name = if current { t.tx("Senha mestra nova", "New master password") } else { t.t("passwords.masterPassword") };
                let r = field(ui, t, &mut self.see, "new-master", name, "", &mut self.master, true);
                if std::mem::take(&mut self.fresh) {
                    r.request_focus();
                }
                let r = field(ui, t, &mut self.see, "again", t.t("passwords.confirmPassword"), "", &mut self.again, true);
                let same = self.master == self.again;
                let ready = same && self.master.chars().count() >= vault::MIN_MASTER && !self.job.running() && (!current || !self.typed_words.is_empty());
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    go = (ui::go(ui, "Lock", action, ready).clicked() || entered(ui, &r)) && ready;
                    if self.job.running() {
                        ui::spinner(ui);
                    } else if !self.again.is_empty() && !same {
                        ui.label(RichText::new(t.t("passwords.errMismatch")).color(P.bad));
                    }
                });
            });
            ui.add_space(20.0);
            let m = self.master.as_str();
            let (n, c, word) = how(t, m);
            let has = |f: fn(char) -> bool| m.chars().any(f);
            let size = m.chars().count();
            let rules = [
                (size >= vault::MIN_MASTER, t.tx("8 caracteres, no mínimo", "8 characters, at least")),
                (size >= 14, t.tx("14 ou mais, melhor ainda", "14 or more, better still")),
                (has(|c| c.is_ascii_lowercase()) && has(|c| c.is_ascii_uppercase()), t.tx("Maiúsculas e minúsculas", "Upper and lower case")),
                (has(|c| c.is_ascii_digit()), t.tx("Números", "Digits")),
                (has(|c| !c.is_ascii_alphanumeric()), t.tx("Símbolos ou espaços", "Symbols or spaces")),
            ];
            let list = |ui: &mut Ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    ui.label(RichText::new(if m.is_empty() { t.tx("Força da senha", "Strength") } else { word }).font(theme::semibold(14.0)).color(if m.is_empty() { P.muted } else { c }));
                    for (on, text) in rules {
                        ui.horizontal(|ui| {
                            ui.set_height(17.0);
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                            if on { ui::icon_at(ui, "Check", r.center(), 13.0, P.ok) } else { _ = ui.painter().circle_filled(r.center(), 2.0, P.faint) }
                            ui.label(RichText::new(text).size(12.0).color(if on { P.text } else { P.muted }));
                        });
                    }
                });
            };
            let value = (!m.is_empty()).then_some(n as f32 / 100.0);
            let number = if m.is_empty() { String::new() } else { n.to_string() };
            if side > 250.0 {
                ui::ring(ui, 118.0, value, c, t.tx("Força", "Strength"), &number);
                ui.add_space(6.0);
                list(ui);
            } else {
                list(ui);
            }
        });
        go
    }

    fn ask_file(&mut self, ctx: &egui::Context) {
        self.pick.open(ctx, |d| d.add_filter("DarkHub Vault", &["dhv", "json"]).add_filter("*.*", &["*"]).pick_file());
    }
    fn ask_csv(&mut self, ctx: &egui::Context) {
        self.pick_csv.open(ctx, |d| d.add_filter("CSV", &["csv", "txt"]).add_filter("*.*", &["*"]).pick_file());
    }
    /// Only reads it: what comes is asked first.
    fn read_csv(&mut self, ctx: &egui::Context, t: &I18n, file: PathBuf) {
        self.vault_job(ctx, t, Doing::Other, move |s, t| {
            let other = || Fail::Io(t.tx("Este arquivo não é uma lista de senhas em CSV, ou está cortado. Ele precisa ter as colunas de site, usuário e senha.", "This file is not a CSV list of passwords, or it is cut short. It needs the columns of site, user and password.").into());
            if std::fs::metadata(&file)?.len() > csv::MAX_FILE {
                return Err(other());
            }
            let b = Zeroizing::new(std::fs::read(&file)?);
            let (all, bad) = csv::read(&csv::text(&b)).ok_or_else(other)?;
            let v = lock(&s.vault);
            let n = all.len();
            let new = news(v.entries(), all);
            Ok(Done::Csv(Csv { file, same: n - new.len(), new, bad }))
        });
    }
    /// The copies DarkHub kept by itself; also for a vault that is damaged or missing.
    fn ask_copies(&mut self, ctx: &egui::Context, t: &I18n) {
        self.vault_job(ctx, t, Doing::Other, |s, _| Ok(Done::Copies(lock(&s.vault).backups())));
    }

    /// The encrypted file goes to another PC through Susuya; the code holds the key of the trip.
    fn send(&mut self, ctx: &egui::Context, t: &I18n) {
        let (f, t, stop) = (self.dir.join("vault.dhv"), t.clone(), self.begin_trip());
        self.trip.start(ctx, move || {
            let b = std::fs::read(f).map_err(|e| e.to_string())?;
            vault_transfer::send(&b, &AtomicU64::new(0), &stop).map(Done::Sent).map_err(|e| e.of(&t).to_string())
        });
    }
    fn fetch(&mut self, ctx: &egui::Context, t: &I18n) {
        let (code, to, t, stop) = (self.code.clone(), self.dir.join(RECEIVED), t.clone(), self.begin_trip());
        self.trip.start(ctx, move || {
            let b = vault_transfer::receive(&code, &AtomicU64::new(0), &stop).map_err(|e| e.of(&t).to_string())?;
            settings::write_atomic(&to, &b).map_err(|e| e.to_string())?;
            Ok(Done::Received(to))
        });
    }
    fn begin_trip(&mut self) -> Arc<AtomicBool> {
        self.notice = None;
        self.stop = Arc::default();
        self.stop.clone()
    }
    fn travelling(&self, ui: &mut Ui, t: &I18n) {
        let stopping = self.stop.load(Relaxed);
        ui::spinner(ui);
        ui.label(if stopping { t.tx("Cancelando...", "Cancelling...") } else { t.tx("Falando com o Susuya...", "Talking to Susuya...") });
        if ui::act(ui, "X", t.t("common.cancel"), !stopping).clicked() {
            self.stop.store(true, Relaxed);
        }
    }

    fn import(&mut self, ctx: &egui::Context, t: &I18n, from: PathBuf) {
        self.window = None;
        self.vault_job(ctx, t, Doing::Other, move |s, t| {
            let r = vault::read_file(&from).and_then(|_| { // a file that is not a vault does not even lock this one
                s.lock_vault(); // what the form had belongs to the vault that leaves
                lock(&s.vault).import(&from)
            });
            if from.file_name().is_some_and(|n| n == RECEIVED) {
                let _ = std::fs::remove_file(&from);
            }
            r?;
            Ok(Done::Said(t.tx("Cofre importado. Abra com a senha mestra dele.", "Vault imported. Open it with its master password.").into()))
        });
    }

    /// The Electron vault changed and its password is another one.
    fn old_vault(&mut self, ui: &mut Ui, t: &I18n) {
        ui::card(ui, |ui| ui.horizontal(|ui| {
            ui::glyph(ui, "KeyRound", ui::here(ui.ctx()).tint, 40.0);
            ui.add_space(4.0);
            let idle = !self.job.running();
            ui::at_right(ui, |ui| {
                if ui::button(ui, t.tx("Não trazer", "Do not bring"), idle).clicked() {
                    self.vault_job(ui.ctx(), t, Doing::Other, |s, _| {
                        if let Some(h) = s.old_news() {
                            settings::write_atomic(&s.seen(), h.as_bytes())?;
                        }
                        s.old_waits.store(false, Relaxed);
                        Ok(Done::Nothing)
                    });
                }
                if ui::act(ui, "Download", t.tx("Trazer", "Bring"), idle && !self.old_master.is_empty()).clicked() {
                    let m = With::Master(std::mem::take(&mut self.old_master));
                    self.vault_job(ui.ctx(), t, Doing::Other, move |s, _| s.bring(&m).map(|n| Done::Opened(n, false)));
                }
                let name = t.tx("Senha mestra do cofre anterior", "Master password of the previous vault");
                crate::named(&line(ui, t, &mut self.see, "old-master", name, &mut self.old_master, true, 200.0), name);
            });
            ui.vertical(|ui| {
                ui.label(RichText::new(t.tx("Há senhas no cofre do DarkHub anterior", "There are passwords in the previous DarkHub's vault")).font(theme::semibold(13.5)).color(P.strong));
                ui::help(ui, t.tx("Ele abre com outra senha mestra e não é alterado.", "It opens with another master password and is not changed."));
            });
        }));
    }

    // ---- closed ----

    fn first_use(&mut self, ui: &mut Ui, t: &I18n) {
        steps(ui, t, 0);
        let mut go = false;
        ui::card(ui, |ui| {
            ui.label(RichText::new(t.tx("Crie a senha que abre o cofre", "Create the password that opens the vault")).font(theme::display(18.0)).color(P.strong));
            ui::help(ui, t.tx("Só você sabe qual é. Ninguém consegue recuperar, nem o DarkHub.", "Only you know it. Nobody can recover it, not even DarkHub."));
            ui.add_space(12.0);
            go = self.new_master(ui, t, false, t.tx("Criar o cofre", "Create the vault"));
        });
        if go {
            let m = std::mem::take(&mut self.master);
            self.again = Secret::default();
            self.vault_job(ui.ctx(), t, Doing::Create, move |s, _| {
                let path = lock(&s.vault).path.clone();
                Vault::create(&path, &m).map(|words| Done::Words(Renewed { words, kept: 0, stuck: 0 }))
            });
        }
        ui.add_space(14.0);
        ui::section(ui, t.tx("Já tem um cofre?", "Already have a vault?"));
        ui.add_space(2.0);
        self.other_ways(ui, t, false);
    }

    /// Into a vault that is somewhere else, or with the words.
    fn other_ways(&mut self, ui: &mut Ui, t: &I18n, words: bool) {
        let tint = ui::here(ui.ctx()).tint;
        ui.add_enabled_ui(!self.job.running(), |ui| ui::grid(ui, 240.0, 3, |ui, n| match n {
            0 if words => if ui::tile(ui, "List", tint, t.t("passwords.recoveryTitle"), t.tx("Abrem o cofre e deixam criar outra senha", "They open the vault and let you create another password"), None).clicked() {
                (self.by_words, self.fresh, self.notice) = (true, true, None);
            },
            0 => if ui::tile(ui, "Laptop", tint, t.tx("Receber de outro PC", "Receive from another PC"), t.tx("Com o código que o outro PC gera", "With the code that the other PC creates"), None).clicked() {
                (self.window, self.notice, self.fresh) = (Some(Window::Receive), None, true);
            },
            1 => if ui::tile(ui, "Upload", tint, t.t("passwords.import"), t.tx("Um arquivo .dhv que você salvou", "A .dhv file that you saved"), None).clicked() {
                self.ask_file(ui.ctx());
            },
            _ => if ui::tile(ui, "History", tint, t.tx("Restaurar cópia", "Restore a copy"), t.tx("O DarkHub guarda uma antes de cada troca", "DarkHub keeps one before each replacement"), None).clicked() {
                self.ask_copies(ui.ctx(), t);
            },
        }));
    }

    fn closed(&mut self, ui: &mut Ui, t: &I18n) {
        if self.new {
            steps(ui, t, 2);
        }
        let (opening, idle, ctx) = (self.is(Doing::Open), !self.job.running() && self.found.is_some(), ui.ctx().clone());
        let room = room(ui);
        let below = if self.by_words { 268.0 } else { 194.0 } + if self.back { 106.0 } else { 0.0 };
        let size = motion::to(&ctx, Id::unique("vault-lock"), (room - below).clamp(112.0, 230.0), motion::SLOW);
        ui.add_space(((room - below - size) * 0.4).max(0.0));
        let typed = if self.by_words { self.typed_words.split_whitespace().count() } else { self.master.chars().count() };
        let gone = lock(&self.shared.lost).as_ref().map(|e| lost(t, e));
        let mut with = None;
        ui.vertical_centered(|ui| {
            dial(ui, size, &mut self.dial, typed, opening);
            ui.add_space(4.0);
            let title = if opening { t.tx("Abrindo...", "Opening...") } else if self.by_words { t.tx("Abrir com as palavras de recuperação", "Open with the recovery words") } else if self.new { t.tx("Pronto. Abra o cofre", "Done. Open the vault") } else { t.tx("Cofre trancado", "The vault is locked") };
            ui.label(RichText::new(title).font(theme::display(20.0)).color(P.strong));
            ui.add_space(2.0);
            let ready = idle && if self.by_words { typed == 16 } else { typed > 0 };
            let mut go = false;
            if self.found.is_none() {
                ui::middle(ui, |ui| _ = ui::skeleton(ui, vec2(396.0, 34.0)));
            } else if opening {
                ui.add_space(42.0);
            } else if self.by_words {
                ui.scope(|ui| {
                    ui.set_max_width(480.0);
                    let here = ui.make_persistent_id("typed-words");
                    if self.typed_words.is_empty() {
                        forget_typed(ui, here);
                    }
                    let r = ui.add(egui::TextEdit::multiline(&mut *self.typed_words).id(here).hint_text(t.tx("Digite as palavras com um espaço entre elas", "Type the words with a space between them")).desired_rows(3).desired_width(f32::INFINITY).margin(11));
                    crate::named(&r, t.t("passwords.recoveryTitle"));
                    if std::mem::take(&mut self.fresh) {
                        r.request_focus();
                    }
                });
                ui::middle(ui, |ui| {
                    ui.label(RichText::new(format!("{typed} / 16")).font(theme::mono(13.0)).color(if typed > 16 { P.bad } else { P.muted }));
                    go = ui::go(ui, "Unlock", t.tx("Abrir", "Open"), ready).clicked();
                });
            } else {
                ui::middle(ui, |ui| {
                    let name = t.t("passwords.masterPassword");
                    let r = line(ui, t, &mut self.see, "master", name, &mut self.master, true, 300.0);
                    crate::named(&r, name);
                    if std::mem::take(&mut self.fresh) {
                        r.request_focus();
                    }
                    go = ui::go(ui, "Unlock", t.tx("Abrir", "Open"), ready).clicked() || entered(ui, &r);
                });
            }
            if go && ready {
                // with a wrong letter in 16 words they stay, to be mended
                with = Some(if self.by_words { With::Words(self.typed_words.clone()) } else { With::Master(std::mem::take(&mut self.master)) });
            }
            let (text, color) = match &self.notice {
                _ if opening => (String::new(), P.muted),
                Some((ok, s, _)) => (s.clone(), if *ok { P.ok } else { P.bad }),
                None if self.by_words => match vault::odd_word(&self.typed_words) {
                    Some((n, w)) => (format!("{} {n}: \"{w}\" {}", t.tx("Confira a palavra", "Check word"), t.tx("não é uma das que o DarkHub usa.", "is not one that DarkHub uses.")), P.warn),
                    None => (String::new(), P.muted),
                },
                None if gone.is_some() => (gone.unwrap_or_default(), P.bad),
                None if self.shared.auto.load(Relaxed) => (t.tx("Ele se trancou sozinho.", "It locked itself.").into(), P.soft),
                None => (String::new(), P.muted),
            };
            ui.scope(|ui| {
                ui.set_max_width(560.0);
                ui.set_min_height(18.0);
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(color)).wrap());
            });
            ui.add_space(4.0);
            ui::middle(ui, |ui| {
                ui::icon(ui, "ShieldCheck", 14.0, P.muted);
                ui.label(RichText::new(t.tx("AES-256-GCM e scrypt. Fica só neste PC.", "AES-256-GCM and scrypt. It stays only on this PC.")).size(12.0).color(P.muted));
            });
            if !opening && self.found.is_some() && !self.new {
                ui::middle(ui, |ui| {
                    if self.by_words {
                        if ui::more(ui, t.tx("Usar a senha mestra", "Use the master password")).clicked() {
                            (self.by_words, self.fresh, self.notice) = (false, true, None);
                            self.typed_words = Secret::default();
                        }
                    } else if ui::more(ui, t.tx("Esqueci a senha", "I forgot the password")).clicked() {
                        self.back = !self.back;
                    }
                });
            }
        });
        if self.back && !self.by_words && !opening {
            ui.add_space(8.0);
            self.other_ways(ui, t, true);
        }
        if let Some(w) = with {
            self.unlock(&ctx, t, w);
        }
    }

    /// Shown once.
    fn new_words(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(w) = self.words.clone() else { return };
        if self.new {
            steps(ui, t, 1);
        }
        let (mut done, mut copy) = (false, false);
        ui::card(ui, |ui| {
            ui.label(RichText::new(t.tx("Guarde as 16 palavras de recuperação", "Keep the 16 recovery words")).font(theme::display(18.0)).color(P.strong));
            ui::help(ui, t.tx("Elas abrem o cofre se você esquecer a senha, e só aparecem agora. No papel é melhor: quem tem as palavras abre o cofre.", "They open the vault if you forget the password, and are only shown now. Paper is best: whoever has the words opens the vault."));
            ui.add_space(10.0);
            let words: Vec<&str> = w.split(' ').collect();
            ui::grid(ui, (ui.available_width() / 4.0 - 20.0).max(130.0), words.len(), |ui, n| {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
                resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{}: {}", n + 1, words[n])));
                let p = ui.painter();
                p.rect(r, 9.0, P.bg.gamma_multiply(0.7), Stroke::new(1.0, P.line), egui::StrokeKind::Inside);
                p.text(r.left_center() + vec2(14.0, 0.0), Align2::LEFT_CENTER, n + 1, theme::mono(11.0), P.muted);
                p.text(r.left_center() + vec2(42.0, 0.0), Align2::LEFT_CENTER, words[n], theme::mono(16.0), P.strong);
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                done = ui::go(ui, "Check", t.tx("Já guardei as palavras", "I have kept the words"), true).clicked();
                copy = self.copy_button(ui, "words", t.t("passwords.copy"), false);
                self.copy_left(ui, t);
            });
        });
        if copy {
            self.copied(t, "words", &w);
        }
        if done {
            (self.words, self.fresh) = (None, true);
        }
    }

    // ---- open ----

    fn open(&mut self, ui: &mut Ui, t: &I18n) {
        if self.shared.old_waits.load(Relaxed) {
            self.old_vault(ui, t);
        }
        let shared = self.shared.clone();
        let list = lock(&shared.list);
        let bad = list.all.iter().filter(|r| r.weak || r.group.is_some()).count();
        let count = |name: &str, n: usize| if n > 0 { format!("{name}  {n}") } else { name.to_string() };
        let (all, care) = (count(t.tx("Senhas", "Passwords"), list.all.len()), count(t.tx("Avisos", "Warnings"), bad));
        ui::tabs_with(ui, &mut self.part, &[(Part::List, "KeyRound", &all), (Part::Care, "ShieldAlert", &care), (Part::Browser, "Globe", t.tx("Navegador", "Browser")), (Part::Safety, "Shield", t.tx("Segurança", "Security"))]);
        match self.part {
            Part::List => self.list(ui, t, &list),
            Part::Care => self.care(ui, t, &list, bad),
            Part::Browser => self.browser(ui, t),
            Part::Safety => self.safety(ui, t),
        }
    }

    /// The form, with the entry `id` or a new one. Another that has something typed comes first: nothing is thrown away.
    fn write(&mut self, t: &I18n, id: Option<&str>) {
        let shared = self.shared.clone();
        let Some(mut form) = free(&shared.form) else { return };
        let Some(v) = free(&shared.vault) else { return };
        let other = form.as_ref().filter(|f| f.0.as_deref() != id).map(|f| untouched(&v, f));
        if other == Some(false) {
            self.say(false, t.tx("Há uma senha não salva. Salve ou cancele antes de abrir outra.", "There is a password that is not saved. Save it or cancel before opening another."));
        } else if form.is_none() || other.is_some() {
            *form = match id {
                None => Some((None, Draft::default())),
                Some(id) => v.get(id).map(|e| (Some(e.id.clone()), Draft { site: e.site.clone(), username: e.username.clone(), password: Secret::default(), notes: e.notes.clone(), totp: e.totp.clone() })),
            };
            (self.made, self.see, self.fresh) = (false, None, id.is_none());
            self.turn += 1;
        }
        (self.writing, self.part, self.shown) = (form.is_some(), Part::List, None);
    }

    fn list(&mut self, ui: &mut Ui, t: &I18n, list: &List) {
        // what is being typed, for its line on top of the list
        let draft = free(&self.shared.form).map(|f| f.as_ref().map(|(id, d)| (id.is_some(), d.site.trim().to_string())));
        let typing = !matches!(draft, Some(None));
        if list.all.is_empty() && !typing {
            let (mut new, mut import, mut csv) = (false, false, false);
            ui::empty(ui, "KeyRound", t.tx("O cofre está vazio", "The vault is empty"), t.tx("Guarde a primeira senha, ou traga as que você já tem no navegador, em outro programa ou em um cofre do DarkHub.", "Keep your first password, or bring the ones you already have in the browser, in another program or in a DarkHub vault."), |ui| {
                new = ui::go(ui, "Plus", t.tx("Guardar uma senha", "Keep a password"), true).clicked();
                csv = ui::act(ui, "FileText", t.tx("Trazer de um CSV", "Bring from a CSV"), !self.job.running()).clicked();
                import = ui::act(ui, "Upload", t.t("passwords.import"), true).clicked();
            });
            if new {
                self.write(t, None);
            } else if csv {
                self.ask_csv(ui.ctx());
            } else if import {
                self.ask_file(ui.ctx());
            }
            return;
        }
        let q = nav::plain(&self.query);
        let found: Vec<&Row> = list.all.iter().filter(|r| q.split_whitespace().all(|w| r.find.contains(w))).collect();
        // the entry beside the list is always one of the list
        if !found.iter().any(|r| self.chosen.as_ref() == Some(&r.id)) && (!found.is_empty() || !list.all.iter().any(|r| self.chosen.as_ref() == Some(&r.id))) {
            self.chosen = found.first().map(|r| r.id.clone());
        }
        let all = ui.available_rect_before_wrap();
        let tall = room(ui).max(340.0);
        let left = Rect::from_min_size(all.min, vec2(if all.width() > 940.0 { 330.0 } else { 278.0 }, tall));
        let right = Rect::from_min_max(pos2(left.right() + 12.0, all.top()), pos2(all.right(), left.bottom()));
        ui.painter().add(ui::plate(left, P.card, P.line));

        let mut c = ui.new_child(UiBuilder::new().id_salt("vault-list").max_rect(left.shrink(10.0)).layout(Layout::top_down(Align::Min)));
        c.spacing_mut().item_spacing.y = 6.0;
        ui::search(&mut c, &mut self.query, t.tx("Buscar site ou usuário", "Search site or user"), f32::INFINITY);
        if let Some(Some((old, site))) = &draft {
            let name = if site.is_empty() { t.tx("Nova senha", "New password") } else { site };
            let r = ui::row(&mut c, "draft", &format!("{} {name}", t.tx("Não salvo:", "Not saved:")), self.writing, 48.0, |ui| {
                ui::glyph(ui, if *old { "Edit3" } else { "Plus" }, P.peach, 32.0);
                ui.add_space(4.0);
                ui::lines(ui, name, t.tx("Não salvo ainda", "Not saved yet"));
            });
            if r.clicked() {
                self.writing = true;
            }
        }
        if found.is_empty() {
            c.add_space(8.0);
            ui::help(&mut c, t.tx("Nada encontrado.", "Nothing found."));
        }
        let tall = c.available_height();
        egui::ScrollArea::vertical().id_salt("vault-rows").max_height(tall).auto_shrink([false; 2]).show(&mut c, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for r in &found {
                if entry_row(ui, t, r, !self.writing && self.chosen.as_ref() == Some(&r.id), |_| {}).clicked() {
                    (self.chosen, self.shown, self.writing) = (Some(r.id.clone()), None, false);
                }
            }
        });

        let back = ui.painter().add(Shape::Noop);
        let mut c = ui.new_child(UiBuilder::new().id_salt("vault-entry").max_rect(right.shrink2(vec2(20.0, 18.0))).layout(Layout::top_down(Align::Min)));
        if self.writing {
            self.entry_form(&mut c, t, right.bottom() - 18.0);
        } else if let Some(r) = self.chosen.as_ref().and_then(|id| list.all.iter().find(|r| r.id == *id)) {
            // the iris of the site, looking out of the corner
            let eye = right.right_top() + vec2(-70.0, 30.0);
            let clip = ui.painter().with_clip_rect(ui.clip_rect().intersect(right.shrink(1.0)));
            ui::engraving(&clip, eye, 30.0, 104.0, 90, r.tint.gamma_multiply(0.55), |q| {
                let d = q - eye;
                (1.0 - d.length() / 112.0).max(0.0) * (0.25 + 0.75 * (0.5 + 0.5 * d.normalized().dot(Vec2::angled(2.3))))
            });
            self.entry(&mut c, t, r, r.group.and_then(|g| list.groups.get(g)).map_or(0, Vec::len), right.bottom() - 18.0);
        }
        let used = Rect::from_min_max(right.min, pos2(right.right(), right.bottom().max(c.min_rect().bottom() + 18.0)));
        ui.painter().set(back, ui::plate(used, P.card, P.line));
        ui.allocate_rect(left.union(used), Sense::hover());
    }

    /// One entry: what it is called, and each part with its way out. `same`: how many have its password, when it is not the only one.
    fn entry(&mut self, ui: &mut Ui, t: &I18n, r: &Row, same: usize, bottom: f32) {
        let shared = self.shared.clone();
        let Some(v) = free(&shared.vault) else { return soon(ui) };
        let Some(e) = v.get(&r.id) else { return };
        let shown = self.shown.as_ref().is_some_and(|s| s.0 == e.id);
        let (mut copy, mut edit, mut site) = (None, false, false);
        ui.horizontal(|ui| {
            ui.set_height(58.0);
            let (at, _) = ui.allocate_exact_size(Vec2::splat(54.0), Sense::hover());
            mark(ui, at, &r.letter, r.tint);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let g = ui::text_in(ui, &r.name, theme::display(20.0), P.strong, ui.available_width() - 150.0, 1);
                    let (at, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
                    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, &r.name));
                    ui.painter().galley(at.min, g, P.strong);
                    site = bridge::entry_site(&e.site).is_some() && ui::icon_button(ui, "ExternalLink", t.tx("Abrir o site", "Open the site")).clicked();
                });
                ui.horizontal(|ui| {
                    let (_, c, word) = how(t, &e.password);
                    ui::badge(ui, word, c);
                    if same > 1 {
                        ui::badge(ui, &format!("{} {same} {}", t.tx("Igual em", "The same in"), t.tx("contas", "accounts")), P.warn);
                    }
                });
            });
        });
        ui.add_space(8.0);
        if !e.username.is_empty() {
            part(ui, 58.0, t.tx("Usuário", "User"), |ui| {
                if self.copy_button(ui, "user", t.tx("Copiar usuário", "Copy user"), false) {
                    copy = Some(("user", Secret::from(e.username.clone())));
                }
            }, |ui| _ = ui.add(egui::Label::new(RichText::new(&e.username).size(14.0).color(P.text)).truncate()));
        }
        if self.secret(ui, t, t.t("passwords.password"), &e.id, "pass", &e.password) {
            copy = Some(("pass", e.password.clone()));
        }
        if !e.previous.is_empty() {
            ui::fold(format!("{} ({})", t.tx("Senhas anteriores", "Previous passwords"), e.previous.len())).id_salt(("previous", &e.id)).show(ui, |ui| for (n, ((p, at), key)) in e.previous.iter().zip(OLD).enumerate() {
                let label = format!("{} {}", t.tx("Trocada em", "Replaced on"), day(t, *at, true));
                if ui.push_id(n, |ui| self.secret(ui, t, &label, &format!("{} {key}", e.id), key, p)).inner {
                    copy = Some((key, p.clone()));
                }
            });
        }
        if !e.totp.is_empty() {
            let now = chrono::Utc::now();
            if let Some((code, left, all)) = vault::totp(&e.totp, now.timestamp() as u64) {
                ui.ctx().request_repaint_after(Duration::from_millis(1000 - u64::from(now.timestamp_subsec_millis()).min(990)));
                let last = left <= 5;
                part(ui, 72.0, t.tx("Código de duas etapas", "Two-step code"), |ui| {
                    if self.copy_button(ui, "code", t.tx("Copiar código", "Copy code"), false) {
                        copy = Some(("code", code.clone().into()));
                    }
                    ui.add_space(4.0);
                    ui::ring(ui, 48.0, Some(left as f32 / all as f32), if last { P.warn } else { r.tint }, t.tx("Muda em", "It changes in"), &left.to_string());
                }, |ui| {
                    let (a, b) = code.split_at(code.len() / 2);
                    ui.label(RichText::new(format!("{a} {b}")).font(theme::mono(24.0)).color(if last { P.warn } else { P.strong }));
                });
            }
        }
        if !e.notes.is_empty() {
            let tall = if shown { ui::text_in(ui, &e.notes, FontId::proportional(13.0), P.text, ui.available_width(), 400).size().y + 40.0 } else { 58.0 };
            part(ui, tall, t.tx("Notas", "Notes"), |_| {}, |ui| {
                if shown {
                    ui.add(egui::Label::new(RichText::new(e.notes.as_str()).color(P.text)).wrap());
                } else {
                    ui.label(RichText::new(t.tx("Aparecem junto com a senha.", "Shown together with the password.")).color(P.muted));
                }
            });
        }
        let gap = bottom - 34.0 - ui.cursor().top();
        ui.add_space(gap.max(6.0));
        ui.horizontal(|ui| ui::at_right(ui, |ui| {
            if ui::risk(ui, "Trash2", t.t("passwords.delete"), !self.job.running()).clicked() {
                self.asked = Some(Asked::Delete(e.id.clone()));
            }
            edit = ui::act(ui, "Edit3", t.t("passwords.edit"), true).clicked();
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| if !self.copy_left(ui, t) && e.when() > 0 {
                let text = format!("{} {}", t.tx("Alterada em", "Changed on"), day(t, e.when(), false));
                ui.add(egui::Label::new(RichText::new(text).size(12.0).color(P.muted)).truncate());
            });
        }));
        if site {
            let s = e.site.trim();
            sys::open_url(&if s.contains("://") { s.to_string() } else { format!("https://{s}") });
        }
        drop(v);
        if edit {
            self.write(t, Some(&r.id));
        }
        if let Some((key, s)) = copy {
            self.copied(t, key, &s);
        }
    }

    /// A password, hidden until it is asked for: `id` is its name in `shown` and `key` its copy button. True: copy it.
    fn secret(&mut self, ui: &mut Ui, t: &I18n, label: &str, id: &str, key: &'static str, s: &str) -> bool {
        let (shown, main) = (self.shown.as_ref().is_some_and(|s| s.0 == id), key == "pass");
        let wide = (ui.available_width() - 190.0).max(120.0);
        let tall = if shown { cut(ui, s, 15.0, wide).size().y + 38.0 } else { 0.0 };
        let mut copy = false;
        part(ui, tall.max(58.0), label, |ui| {
            copy = self.copy_button(ui, key, t.t(if main { "passwords.copyPassword" } else { "passwords.copy" }), main);
            if ui::icon_button(ui, if shown { "EyeOff" } else { "Eye" }, t.t(if shown { "passwords.hide" } else { "passwords.reveal" })).clicked() {
                self.shown = (!shown).then(|| (id.to_string(), Instant::now()));
            }
        }, |ui| {
            if shown {
                ui.ctx().request_repaint_after(Duration::from_secs(1)); // it hides itself
                ui.label(cut(ui, s, 15.0, wide));
            } else {
                // always as many: the length is part of the secret
                ui.label(RichText::new("••••••••••••").font(theme::mono(15.0)).color(P.soft));
            }
        });
        copy
    }

    fn entry_form(&mut self, ui: &mut Ui, t: &I18n, bottom: f32) {
        let shared = self.shared.clone();
        // held to the end: a lock in the middle waits, and then takes what is here
        let Some(mut form) = free(&shared.form) else { return soon(ui) };
        let Some((id, d)) = form.as_mut() else { return self.writing = false };
        let (idle, saving) = (!self.job.running(), self.is(Doing::Save));
        let (mut save, mut cancel, mut copy, mut enter) = (false, false, false, false);
        let turn = self.turn;
        ui.add_enabled_ui(!saving, |ui| ui.push_id(turn, |ui| {
            ui.horizontal(|ui| {
                ui::glyph(ui, if id.is_some() { "Edit3" } else { "Plus" }, ui::here(ui.ctx()).tint, 40.0);
                ui.add_space(4.0);
                let title = if id.is_some() { format!("{} {}", t.tx("Editar senha de", "Edit password of"), name_of(&d.site)) } else { t.tx("Nova senha", "New password").into() };
                ui.add(egui::Label::new(RichText::new(title).font(theme::display(18.0)).color(P.strong)).truncate());
            });
            ui.add_space(6.0);
            ui.columns(2, |c| {
                let r = field(&mut c[0], t, &mut self.see, "site", t.t("passwords.site"), t.tx("exemplo.com", "example.com"), &mut d.site, false);
                if std::mem::take(&mut self.fresh) {
                    r.request_focus();
                }
                enter |= entered(&c[0], &r);
                r.on_hover_text(t.tx("Com o endereço (exemplo.com), a extensão do navegador encontra este login.", "With the address (example.com), the browser extension finds this login."));
                let r = field(&mut c[1], t, &mut self.see, "user", t.t("passwords.username"), "", &mut d.username, false);
                enter |= entered(&c[1], &r);
            });
            let hint = if id.is_some() { t.t("passwords.keepPassword") } else { "" };
            let r = field(ui, t, &mut self.see, "pass", t.t("passwords.password"), hint, &mut d.password, true);
            enter |= entered(ui, &r);
            self.made &= !r.changed();
            egui::Frame::new().fill(P.bg.gamma_multiply(0.6)).stroke(Stroke::new(1.0, P.line)).corner_radius(10).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let can = self.sets.contains(&true);
                let mut make = false;
                ui.horizontal(|ui| {
                    ui.set_min_height(44.0);
                    ui::at_right(ui, |ui| {
                        copy = self.copy_button(ui, "form", t.t("passwords.copyPassword"), false) && !d.password.is_empty() && idle;
                        make = ui::act(ui, "RotateCcw", t.tx("Gerar", "Generate"), can).clicked();
                    });
                    let (n, c, word) = how(t, &d.password);
                    let some = !d.password.is_empty();
                    ui::ring(ui, 44.0, some.then_some(n as f32 / 100.0), c, t.tx("Força", "Strength"), &if some { n.to_string() } else { String::new() });
                    ui.add_space(4.0);
                    ui.label(RichText::new(if some { word } else { t.tx("Força", "Strength") }).font(theme::semibold(13.5)).color(if some { c } else { P.muted }));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().slider_width = (ui.available_width() - 330.0).clamp(70.0, 150.0);
                    let r = ui.add(egui::Slider::new(&mut self.len, 8..=64).show_value(false));
                    crate::named(&r, t.tx("Tamanho da senha gerada", "Length of the generated password"));
                    let mut other = r.changed();
                    ui.label(RichText::new(format!("{} {}", self.len, t.tx("caracteres", "characters"))).font(theme::mono(12.0)).color(P.text));
                    ui.add_space(6.0);
                    for (on, name) in self.sets.iter_mut().zip(["a-z", "A-Z", "0-9", "!@#"]) {
                        if ui::pick(ui, *on, RichText::new(name).font(theme::mono(12.0))).clicked() {
                            (*on, other) = (!*on, true);
                        }
                    }
                    // one that was typed is never replaced by moving the slider
                    make |= other && self.made && self.sets.contains(&true);
                });
                if make {
                    (d.password, self.made) = (vault::generate(self.len, self.sets), true);
                }
            });
            ui.add_space(4.0);
            let l = ui.label(RichText::new(t.t("passwords.notes")).size(12.0).color(P.soft));
            ui.add(egui::TextEdit::multiline(&mut *d.notes).id_salt("notes").desired_rows(2).desired_width(f32::INFINITY).margin(10)).labelled_by(l.id);
            let now = chrono::Utc::now().timestamp() as u64;
            ui::fold(t.tx("Código de duas etapas", "Two-step code")).id_salt("totp").default_open(!d.totp.is_empty()).show(ui, |ui| {
                field(ui, t, &mut self.see, "totp", t.tx("Chave do autenticador ou link otpauth://", "Authenticator key or otpauth:// link"), "", &mut d.totp, true);
                match vault::totp(&d.totp, now) {
                    _ if d.totp.is_empty() => _ = ui::help(ui, t.tx("Guardar a chave junto da senha é prático, mas quem abrir o cofre terá as duas etapas.", "Keeping the key next to the password is practical, but whoever opens the vault has both steps.")),
                    Some((code, left, _)) => {
                        ui.ctx().request_repaint_after(Duration::from_secs(1));
                        ui.label(RichText::new(format!("{} {code}  ({left} s)", t.tx("Código agora:", "Code now:"))).font(theme::mono(13.0)).color(P.text));
                    }
                    None => _ = ui.label(RichText::new(t.tx("Esta chave não é válida.", "This key is not valid.")).color(P.bad)),
                }
            });
            let gap = bottom - 34.0 - ui.cursor().top();
            ui.add_space(gap.max(6.0));
            let ready = idle && !d.site.trim().is_empty() && (id.is_some() || !d.password.is_empty()) && (d.totp.is_empty() || vault::totp(&d.totp, now).is_some());
            ui.horizontal(|ui| {
                let name = if saving { t.tx("Salvando...", "Saving...") } else { t.tx("Salvar senha", "Save password") };
                save = (ui::go(ui, "Check", name, ready).clicked() || enter) && ready;
                cancel = ui::button(ui, t.t("passwords.cancelEdit"), idle).clicked();
                self.copy_left(ui, t);
            });
        }));
        let now = (save || copy).then(|| (id.clone(), d.clone()));
        if cancel {
            *form = None;
        }
        drop(form);
        if cancel {
            self.writing = false;
            // if it stays in the file, it is only offered again
            self.vault_job(ui.ctx(), t, Doing::Other, |s, _| { let _ = lock(&s.vault).keep_draft(None); Ok(Done::Nothing) });
        } else if let Some((id, d)) = now {
            let failed = |t: &I18n, e: Fail| Fail::Io(format!("{} {}", t.t("passwords.errSave"), why(t, &e)));
            if copy {
                self.copied(t, "form", &d.password);
                // it may already be in use on a site: from now on neither a lock nor a crash loses it
                return self.vault_job(ui.ctx(), t, Doing::Other, move |s, t| lock(&s.vault).keep_draft(Some((id, d))).map(|()| Done::Nothing).map_err(|e| failed(t, e)));
            }
            self.vault_job(ui.ctx(), t, Doing::Save, move |s, t| {
                let mut v = lock(&s.vault);
                let d = Draft { site: d.site.trim().into(), ..d };
                let id = match id.filter(|id| v.get(id).is_some()) {
                    Some(id) => v.update(&id, d).map(|()| id),
                    // the entry was deleted meanwhile, and its password with it
                    None if d.password.is_empty() => Err(Fail::Io(t.tx("Esta senha foi excluída. Digite a senha para guardar de novo.", "This password was deleted. Type the password to keep it again.").into())),
                    None => v.add(d).map(|()| v.entries().last().map(|e| e.id.clone()).unwrap_or_default()),
                }.map_err(|e| failed(t, e))?; // what was typed stays
                let _ = v.keep_draft(None); // if it stays, it is only offered again
                drop(v);
                *lock(&s.form) = None;
                Ok(Done::Saved(id))
            });
        }
    }

    /// What copies a secret; for two seconds it shows that it did.
    fn copy_button(&self, ui: &mut Ui, key: &'static str, name: &str, main: bool) -> bool {
        let done = self.copied.is_some_and(|c| c.0 == key && c.1.elapsed() < Duration::from_secs(2));
        let icon = if done { "Check" } else { "Copy" };
        if main { ui::go(ui, icon, name, true) } else { ui::act(ui, icon, name, true) }.clicked()
    }
    fn copied(&mut self, t: &I18n, key: &'static str, s: &str) {
        if (self.copy)(s) {
            self.copied = Some((key, Instant::now()));
        } else {
            self.say(false, t.t("passwords.errCopy"));
        }
    }
    /// How long the copy still lasts, where it was asked for. False: there is none.
    fn copy_left(&mut self, ui: &mut Ui, t: &I18n) -> bool {
        let Some((_, at)) = self.copied else { return false };
        let left = CLIPBOARD.saturating_sub(at.elapsed()).as_secs_f32();
        if left <= 0.0 {
            self.copied = None;
            return false;
        }
        ui.ctx().request_repaint_after(Duration::from_secs_f32((left.fract() + 0.01).min(1.0)));
        ui.horizontal(|ui| {
            ui::ring(ui, 30.0, Some(left / CLIPBOARD.as_secs_f32()), P.corona, t.tx("A cópia some em", "The copy is gone in"), &left.ceil().to_string());
            let text = RichText::new(t.tx("Copiado, some sozinho", "Copied, clears itself")).size(12.5).color(P.text);
            ui.add(egui::Label::new(text).truncate()).on_hover_text(t.tx("Fica fora do histórico do Windows (Win+V) e da nuvem.", "It stays out of the Windows history (Win+V) and the cloud."));
        });
        true
    }

    // ---- the other parts ----

    fn care(&mut self, ui: &mut Ui, t: &I18n, list: &List, bad: usize) {
        let all = list.all.len();
        if bad == 0 {
            let (title, text) = if all == 0 { (t.tx("Nada para conferir ainda", "Nothing to check yet"), "") } else { (t.tx("Nenhuma senha fraca ou repetida", "No weak or repeated password"), t.tx("Conferido aqui mesmo: nada sai do cofre.", "Checked right here: nothing leaves the vault.")) };
            return ui::empty(ui, "ShieldCheck", title, text, |_| {});
        }
        let share = (all - bad) as f32 / all as f32;
        let (same, weak) = (list.all.iter().filter(|r| r.group.is_some()).count(), list.all.iter().filter(|r| r.weak).count());
        ui::card(ui, |ui| ui.horizontal(|ui| {
            ui::ring(ui, 96.0, Some(share), if share < 0.5 { P.bad } else { P.warn }, t.tx("Sem aviso", "Without a warning"), &format!("{:.0}%", share * 100.0));
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.add_space(12.0);
                ui.label(RichText::new(format!("{} {} {all} {}", all - bad, t.tx("de", "of"), t.tx("senhas sem aviso", "passwords without a warning"))).font(theme::display(18.0)).color(P.strong));
                ui.label(RichText::new(t.tx("Comece pelas repetidas: se um site vaza, as outras contas abrem com ela.", "Start with the repeated ones: if one site leaks, the other accounts open with it.")).color(P.soft));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    for (n, name) in [(same, t.tx("repetidas", "repeated")), (weak, if weak == 1 { t.tx("fraca", "weak") } else { t.tx("fracas", "weak") })].into_iter().filter(|x| x.0 > 0) {
                        ui::badge(ui, &format!("{n} {name}"), P.warn);
                    }
                    ui::help(ui, t.tx("Conferido aqui mesmo: nada sai do cofre.", "Checked right here: nothing leaves the vault."));
                });
            });
        }));
        ui.add_space(4.0);
        let weak: Vec<usize> = (0..all).filter(|n| list.all[*n].weak).collect();
        let groups = list.groups.iter().map(|g| (format!("{} {}", g.len(), t.tx("contas com a mesma senha", "accounts with the same password")), g)).chain((!weak.is_empty()).then(|| (t.tx("Senhas fracas", "Weak passwords").to_string(), &weak)));
        let mut go = None;
        for (n, (title, places)) in groups.enumerate() {
            ui.push_id(n, |ui| ui::card(ui, |ui| {
                ui::section(ui, &title);
                ui.spacing_mut().item_spacing.y = 2.0;
                for r in places.iter().map(|n| &list.all[*n]) {
                    let mut change = false;
                    let open = entry_row(ui, t, r, false, |ui| change = ui::act(ui, "Edit3", t.tx("Trocar", "Change"), true).clicked()).clicked();
                    if open || change {
                        go = Some((r.id.clone(), change));
                    }
                }
            }));
        }
        if let Some((id, change)) = go {
            if change {
                self.write(t, Some(&id));
            }
            (self.chosen, self.part, self.query) = (Some(id), Part::List, String::new());
        }
    }

    fn look(&mut self, ctx: &egui::Context) {
        let r = self.registry();
        self.looking.start(ctx, move || Ok(Done::Browsers(bridge::BROWSERS.iter().map(|b| (b.0, r.status(b.0))).collect())));
    }

    fn register(&mut self, ctx: &egui::Context, t: &I18n, browser: &'static str, on: bool) {
        let (r, b, t) = (self.registry(), self.bridge.clone(), t.clone());
        (self.browsers, self.notice) = (None, None);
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

    fn browser(&mut self, ui: &mut Ui, t: &I18n) {
        if self.browsers.is_none() && !self.looking.running() {
            self.look(ui.ctx());
        }
        match self.bridge.as_ref().map(|b| b.look()) {
            Some(Some(now)) => self.link = now,
            _ => ui.ctx().request_repaint_after(Duration::from_millis(200)),
        }
        ui.horizontal(|ui| {
            ui::section(ui, t.tx("O navegador preenche, o cofre guarda", "The browser fills in, the vault keeps"));
            let on = self.link.0;
            ui::badge(ui, if on { t.tx("Ligado", "On") } else { t.tx("Desligado", "Off") }, if on { P.ok } else { P.muted });
        });
        ui::help(ui, t.tx("A conexão é só dentro deste PC, e a extensão não recebe nada com o cofre trancado.", "The link stays inside this PC, and the extension gets nothing while the vault is locked."));
        if !dh_core::user::is_at_desktop() {
            // the browser looks in the registry of its own account, and could not open the folder of the other one either
            ui::notice(ui, P.warn, t.tx("O DarkHub foi aberto com a senha de outra conta do Windows, por isso os navegadores desta conta não encontram este cofre.", "DarkHub was opened with the password of another Windows account, so the browsers of this account cannot find this vault."));
        }
        ui.add_space(4.0);
        let (mut act, tint) = (None, ui::here(ui.ctx()).tint);
        ui::spans(ui, 250.0, 3, &[(1, 214.0); 3], |ui, n| {
            let r = Rect::from_min_size(ui.max_rect().min, vec2(ui.available_width(), 214.0));
            ui.painter().add(ui::plate(r, P.card, P.line));
            let mut ui = ui.new_child(UiBuilder::new().max_rect(r.shrink(16.0)).layout(Layout::top_down(Align::Min)));
            let ui = &mut ui;
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
                ui.painter().circle(r.center(), 11.5, P.bg.lerp_to_gamma(tint, 0.16), Stroke::new(1.2, tint));
                ui.painter().text(r.center(), Align2::CENTER_CENTER, n + 1, theme::semibold(12.0), P.strong);
                ui.label(RichText::new([t.tx("Ligue o navegador", "Turn on the browser"), t.tx("Instale a extensão", "Install the extension"), t.tx("Pareie", "Pair")][n]).font(theme::semibold(14.0)).color(P.strong));
            });
            ui.add_space(4.0);
            match n {
                0 if self.browsers.is_none() => _ = ui::waiting(ui, t, None, 3, 34.0),
                0 => for (b, s) in self.browsers.iter().flatten() {
                    let name = match *b { "chrome" => "Google Chrome", "edge" => "Microsoft Edge", _ => "Mozilla Firefox" };
                    let state = if *s == Reg::Other { t.tx("Hoje fala com outro DarkHub", "Now talks to another DarkHub") } else { "" };
                    let mut on = *s == Reg::Ours;
                    ui.add_enabled_ui(!self.looking.running(), |ui| ui::setting(ui, "Globe", name, state, |ui| {
                        if ui::switch(ui, &mut on, name).changed() {
                            act = Some((*b, *s));
                        }
                    }));
                },
                1 => {
                    ui.label(RichText::new(t.tx("Chrome e Edge: abra chrome://extensions, ligue o Modo do desenvolvedor e use Carregar sem compactação.", "Chrome and Edge: open chrome://extensions, turn on Developer mode and use Load unpacked.")).size(12.5).color(P.soft));
                    ui.label(RichText::new(t.tx("Firefox: about:debugging, Carregar extensão temporária.", "Firefox: about:debugging, Load Temporary Add-on.")).size(12.5).color(P.soft));
                    ui.add_space(4.0);
                    if ui::act(ui, "FolderOpen", t.t("vaultx.openFolder"), true).clicked() {
                        match sys::bundled("browser-extension/manifest.json") {
                            Some(f) => _ = sys::open_path(f.parent().unwrap_or(&f)),
                            None => self.say(false, t.t("vaultx.folderMissing")),
                        }
                    }
                }
                _ => {
                    ui.label(RichText::new(t.tx("Na extensão, clique em \"Parear com o DarkHub\".", "In the extension, click \"Pair with DarkHub\".")).size(12.5).color(P.soft));
                    ui.label(RichText::new(t.tx("O DarkHub mostra um código de 6 dígitos: confirme só se for o mesmo da extensão.", "DarkHub shows a 6-digit code: confirm only if it is the one in the extension.")).size(12.5).color(P.soft));
                }
            }
        });
        match act {
            Some((b, Reg::Other)) => self.asked = Some(Asked::Replace(b)),
            Some((b, s)) => self.register(ui.ctx(), t, b, s == Reg::No),
            None => {}
        }
        ui.add_space(8.0);
        ui::section(ui, t.t("vaultx.clients"));
        if self.link.1.is_empty() {
            ui::help(ui, t.tx("Nenhum ainda.", "None yet."));
        }
        for (c, live) in &self.link.1 {
            let seen = if *live { t.tx("Conectado agora", "Connected now").to_string() } else { c.last_seen_at.map_or(t.t("vaultx.never").into(), |s| format!("{} {}", t.t("vaultx.lastSeen"), day(t, s, true))) };
            let line = format!("{}, {} {}. {seen}", c.browser, t.t("vaultx.pairedAt"), day(t, c.created_at, true));
            ui.horizontal(|ui| {
                ui.set_height(44.0);
                ui::at_right(ui, |ui| if ui::act(ui, "X", t.t("vaultx.revoke"), true).clicked() {
                    self.asked = Some(Asked::Revoke(c.id.clone()));
                });
                ui::glyph(ui, "Globe", if *live { P.ok } else { tint }, 34.0);
                ui.add_space(4.0);
                ui::lines(ui, &c.name, &line);
            });
        }
    }

    fn safety(&mut self, ui: &mut Ui, t: &I18n) {
        let mut act: Option<fn(&mut Self, &egui::Context, &I18n)> = None;
        let two = ui.available_width() > 860.0;
        let mut sides = |ui: &mut Ui, n: usize| {
            let idle = !self.job.running();
            let mut card = |ui: &mut Ui, title: &str, add: &mut dyn FnMut(&mut Ui, &mut Self)| {
                ui::card(ui, |ui| {
                    ui::section(ui, title);
                    ui.add_space(2.0);
                    ui.spacing_mut().item_spacing.y = 12.0;
                    add(ui, self);
                });
                ui.add_space(4.0);
            };
            if n == 0 {
                card(ui, t.tx("Trancar", "Lock"), &mut |ui, me| {
                    let now = me.shared.minutes.load(Relaxed);
                    let (mut min, name) = (now, |m| if m == 0 { t.tx("Nunca", "Never").to_string() } else { format!("{m} min") });
                    ui::setting(ui, "Timer", t.tx("Sem uso por", "Without use for"), t.tx("Também tranca quando o Windows é bloqueado ou vai dormir.", "It also locks when Windows is locked or goes to sleep."), |ui| {
                        ui::combo("auto").width(90.0).selected_text(name(min)).show_ui(ui, |ui| {
                            for m in [1, 5, 10, 30, 60, 240, 0] {
                                ui::choice(ui, &mut min, m, name(m));
                            }
                        });
                    });
                    if min != now {
                        me.shared.minutes.store(min, Relaxed);
                        if let Err(e) = settings::save("vault", &Prefs { auto_lock: min }) {
                            me.say(false, e.to_string());
                        }
                    }
                });
                card(ui, t.tx("O que abre o cofre", "What opens the vault"), &mut |ui, _| {
                    if ui::setting(ui, "KeyRound", t.t("passwords.masterPassword"), t.tx("Trocar também cria palavras de recuperação novas e apaga as cópias antigas deste cofre.", "Changing it also makes new recovery words and deletes the old copies of this vault."), |ui| ui::act(ui, "Edit3", t.tx("Trocar", "Change"), idle).clicked()) {
                        act = Some(|me, _, _| (me.window, me.notice, me.fresh) = (Some(Window::Master), None, true));
                    }
                    if ui::setting(ui, "List", t.t("passwords.recoveryTitle"), t.tx("As atuais param de funcionar.", "The current ones stop working."), |ui| ui::act(ui, "RotateCcw", t.tx("Gerar novas", "Make new ones"), idle).clicked()) {
                        act = Some(|me, _, _| (me.window, me.notice, me.fresh) = (Some(Window::Words), None, true));
                    }
                });
            } else {
                card(ui, t.tx("Cópias", "Copies"), &mut |ui, _| {
                    if ui::setting(ui, "Download", t.t("passwords.export"), t.tx("Um arquivo criptografado, para guardar em outro lugar.", "An encrypted file, to keep somewhere else."), |ui| ui::act(ui, "Save", t.tx("Salvar", "Save"), idle).clicked()) {
                        act = Some(|me, ctx, _| me.save_as.open(ctx, |d| d.set_file_name(format!("darkhub-vault-{}.dhv", chrono::Local::now().format("%Y-%m-%d"))).save_file()));
                    }
                    if ui::setting(ui, "Upload", t.t("passwords.import"), t.tx("Toma o lugar deste cofre, que fica guardado.", "It takes the place of this vault, which is kept."), |ui| ui::act(ui, "FolderOpen", t.tx("Escolher", "Choose"), idle).clicked()) {
                        act = Some(|me, ctx, _| me.ask_file(ctx));
                    }
                    if ui::setting(ui, "FileText", t.tx("Trazer de um CSV", "Bring from a CSV"), t.tx("O que o navegador, Bitwarden, 1Password ou KeePass exporta.", "What the browser, Bitwarden, 1Password or KeePass exports."), |ui| ui::act(ui, "FolderOpen", t.tx("Escolher", "Choose"), idle).clicked()) {
                        act = Some(|me, ctx, _| me.ask_csv(ctx));
                    }
                    if ui::setting(ui, "History", t.tx("Cópias guardadas", "Kept copies"), t.tx("O DarkHub faz uma antes de cada troca.", "DarkHub makes one before each replacement."), |ui| ui::act(ui, "RotateCcw", t.tx("Restaurar", "Restore"), idle).clicked()) {
                        act = Some(Self::ask_copies);
                    }
                });
                card(ui, t.tx("Outro PC", "Another PC"), &mut |ui, me| {
                    let away = me.trip.running();
                    if let Some(s) = me.sent.clone() {
                        ui.horizontal(|ui| {
                            ui::glyph(ui, "Send", P.ok, 32.0);
                            ui.add_space(4.0);
                            let until = chrono::DateTime::from_timestamp_millis(s.expires_at).map_or("--".into(), |d| d.with_timezone(&chrono::Local).format("%H:%M").to_string());
                            ui.label(RichText::new(format!("{} {until}", t.tx("No outro PC, use este código em Receber. Vale até", "On the other PC, use this code under Receive. Valid until"))).color(P.text));
                        });
                        ui.label(cut(ui, &s.code, 12.0, ui.available_width()));
                        ui.horizontal(|ui| {
                            if me.copy_button(ui, "trip", t.tx("Copiar código", "Copy code"), true) {
                                me.copied(t, "trip", &s.code);
                            }
                            me.copy_left(ui, t);
                            if ui::risk(ui, "Trash2", t.tx("Apagar do Susuya", "Delete from Susuya"), !away).clicked() {
                                let t = t.clone();
                                me.trip.start(ui.ctx(), move || match vault_transfer::remove(&s) {
                                    Ok(()) => Ok(Done::Removed),
                                    Err(e) => Err(e.of(&t).to_string()),
                                });
                            }
                        });
                    } else if away && me.window.is_none() {
                        ui.horizontal(|ui| me.travelling(ui, t));
                    } else if ui::setting(ui, "Send", t.tx("Enviar", "Send"), t.tx("Vai criptografado pelo Susuya e some em 1 hora.", "It goes encrypted through Susuya and is gone in 1 hour."), |ui| ui::act(ui, "Upload", t.tx("Gerar código", "Create code"), idle && !away).clicked()) {
                        act = Some(Self::send);
                    }
                    if ui::setting(ui, "Laptop", t.tx("Receber", "Receive"), t.tx("Com o código que o outro PC gerou.", "With the code that the other PC created."), |ui| ui::act(ui, "Download", t.tx("Usar código", "Use a code"), idle && !away).clicked()) {
                        act = Some(|me, _, _| (me.window, me.notice, me.fresh) = (Some(Window::Receive), None, true));
                    }
                });
            }
        };
        if two {
            ui.columns(2, |c| (0..2).for_each(|n| sides(&mut c[n], n)));
        } else {
            (0..2).for_each(|n| sides(ui, n));
        }
        if let Some(f) = act {
            f(self, ui.ctx(), t);
        }
        ui.horizontal(|ui| {
            ui::icon(ui, "ShieldCheck", 14.0, P.muted);
            ui::help(ui, t.tx("Protegido com AES-256-GCM e scrypt. O arquivo fica só neste PC.", "Protected with AES-256-GCM and scrypt. The file stays only on this PC."));
        });
    }

    fn windows(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(w) = self.window.take() else { return };
        let busy = self.job.running();
        let mut close = false;
        let m = ui::modal(ctx, Id::unique("vault-window")).show(ctx, |ui| {
            let wide = match w { Window::Master => 660.0, Window::Copies(_) => 560.0, _ => 460.0 };
            ui.set_width((ctx.content_rect().width() - 100.0).min(wide));
            let (icon, title, text) = match &w {
                Window::Master => ("KeyRound", t.tx("Trocar a senha mestra", "Change the master password"), t.tx("A atual e as palavras de recuperação de hoje param de funcionar, e as cópias antigas deste cofre são apagadas.", "The current one and today's recovery words stop working, and the old copies of this vault are deleted.")),
                Window::Words => ("List", t.tx("Gerar palavras de recuperação novas", "Make new recovery words"), t.tx("As atuais param de funcionar e as cópias antigas deste cofre são apagadas. A senha mestra continua a mesma.", "The current ones stop working and the old copies of this vault are deleted. The master password stays the same.")),
                Window::Receive => ("Laptop", t.tx("Receber de outro PC", "Receive from another PC"), t.tx("No outro PC: Senhas, Segurança, Gerar código.", "On the other PC: Passwords, Security, Create code.")),
                Window::Copies(_) => ("History", t.tx("Cópias guardadas", "Kept copies"), t.tx("Cada uma abre com a senha mestra daquele dia.", "Each one opens with the master password of that day.")),
            };
            ui.horizontal(|ui| {
                ui::glyph(ui, icon, ui::here(ctx).tint, 40.0);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui::section(ui, title);
                    ui.add(egui::Label::new(RichText::new(text).size(12.5).color(P.soft)).wrap());
                });
            });
            ui.add_space(8.0);
            if let Some((false, s, _)) = &self.notice {
                ui::notice(ui, P.bad, s);
                ui.add_space(4.0);
            }
            match &w {
                Window::Master => if self.new_master(ui, t, true, t.tx("Trocar a senha", "Change the password")) {
                    let (old, new) = (std::mem::take(&mut self.typed_words), self.master.clone());
                    self.vault_job(ctx, t, Doing::Other, move |s, _| lock(&s.vault).change_master(&old, &new).map(Done::Words));
                },
                Window::Words => {
                    let r = field(ui, t, &mut self.see, "current", t.tx("Senha mestra atual", "Current master password"), "", &mut self.typed_words, true);
                    if std::mem::take(&mut self.fresh) {
                        r.request_focus();
                    }
                    ui.horizontal(|ui| {
                        let ready = !busy && !self.typed_words.is_empty();
                        if (ui::go(ui, "RotateCcw", t.tx("Gerar palavras", "Make the words"), ready).clicked() || entered(ui, &r)) && ready {
                            let m = std::mem::take(&mut self.typed_words);
                            self.vault_job(ctx, t, Doing::Other, move |s, _| lock(&s.vault).renew_words(&m).map(Done::Words));
                        }
                        if busy {
                            ui::spinner(ui);
                        }
                    });
                }
                Window::Receive => {
                    let away = self.trip.running();
                    let r = ui.add_enabled_ui(!away, |ui| field(ui, t, &mut self.see, "transfer-code", t.tx("Código", "Code"), "dhv1....", &mut self.code, true)).inner;
                    if std::mem::take(&mut self.fresh) {
                        r.request_focus();
                    }
                    ui.horizontal(|ui| {
                        if away {
                            self.travelling(ui, t);
                        } else if ui::go(ui, "Download", t.tx("Receber o cofre", "Receive the vault"), vault_transfer::is_code(&self.code) && !busy).clicked() {
                            self.fetch(ctx, t);
                        }
                    });
                }
                Window::Copies(l) => _ = egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 320.0).max(140.0)).show(ui, |ui| for c in l {
                    let name = c.path.file_name().unwrap_or_default().to_string_lossy();
                    let why = match &*name {
                        n if n.contains("bak-pre-import") => t.tx("Antes de importar outro cofre", "Before importing another vault"),
                        n if n.contains("bak-pre-csv") => t.tx("Antes de trazer senhas de um CSV", "Before bringing passwords from a CSV"),
                        n if n.contains("bak-pre-merge") => t.tx("Antes de juntar senhas", "Before merging passwords"),
                        _ => t.tx("Antes de atualizar a proteção", "Before upgrading the protection"),
                    };
                    ui.push_id(&c.path, |ui| ui.horizontal(|ui| {
                        ui.set_height(44.0);
                        ui::at_right(ui, |ui| if ui::act(ui, "RotateCcw", t.tx("Restaurar", "Restore"), !busy).clicked() {
                            (self.asked, close) = (Some(Asked::Import(c.path.clone())), true);
                        });
                        ui::lines(ui, &chrono::DateTime::<chrono::Local>::from(c.when).format(t.tx("%d/%m/%Y %H:%M", "%Y-%m-%d %H:%M")).to_string(), why);
                    }));
                }),
            }
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| close |= ui::button(ui, t.tx("Fechar", "Close"), !busy).clicked());
        });
        close |= m.should_close() && !busy;
        if !close {
            self.window = Some(w);
        } else {
            if matches!(w, Window::Receive) {
                self.stop.store(true, Relaxed);
            }
            self.forget();
        }
    }

    fn questions(&mut self, ctx: &egui::Context, t: &I18n) {
        if self.job.running() {
            return; // what it answers would take the place of the one that runs
        }
        let Some(a) = self.asked.take() else { return };
        let (title, text, action) = match &a {
            Asked::Delete(id) => {
                let list = lock(&self.shared.list);
                let Some(r) = list.all.iter().find(|r| r.id == *id) else { return };
                (t.tx("Excluir esta senha?", "Delete this password?"), if r.user.is_empty() { format!("{}\n{}", r.name, t.tx("Não dá para desfazer.", "This cannot be undone.")) } else { t.t("passwords.confirmDelete").replace("{site}", &r.name).replace("{user}", &r.user) }, t.t("passwords.delete"))
            }
            Asked::Import(f) => (t.t("passwords.import"), format!("{}\n{}", f.display(), t.tx("Este arquivo toma o lugar do cofre desta edição. O cofre atual, se houver, fica guardado como cópia na mesma pasta.", "This file takes the place of this edition's vault. The current vault, if any, is kept as a copy in the same folder.")), t.tx("Importar", "Import")),
            Asked::Csv(c) => {
                let counts = [(t.tx("Novas", "New"), c.new.len()), (t.tx("Já no cofre, não se repetem", "Already in the vault, not repeated"), c.same), (t.tx("Sem senha ou sem site, ficam de fora", "Without a password or a site, left out"), c.bad)];
                let counts: String = counts.iter().map(|(name, n)| format!("{name}: {n}\n")).collect();
                (t.tx("Trazer estas senhas?", "Bring these passwords?"), format!("{counts}\n{}", delete_it(t, &c.file)), t.tx("Trazer", "Bring"))
            }
            Asked::Replace(_) => (t.t("vaultx.register"), t.tx("Este navegador hoje fala com outra edição do DarkHub. Ao registrar, a extensão passa a falar com esta. Se você remover o registro aqui, o anterior volta.", "This browser now talks to another DarkHub edition. After registering, the extension talks to this one. If you remove the registration here, the previous one comes back.").into(), t.t("vaultx.register")),
            Asked::Revoke(_) => (t.t("vaultx.revoke"), t.tx("Este navegador deixa de receber logins e precisa ser pareado de novo.", "This browser stops getting logins and must be paired again.").into(), t.t("vaultx.revoke")),
        };
        match ui::confirm(ctx, t, "vault-ask", title, &text, action) {
            None => self.asked = Some(a),
            Some(false) => {
                if let Asked::Import(f) = a && f.file_name().is_some_and(|n| n == RECEIVED) {
                    let _ = std::fs::remove_file(f); // the next start tries again
                }
            }
            Some(true) => match a {
                Asked::Delete(id) => self.vault_job(ctx, t, Doing::Other, move |s, t| {
                    let (mut form, mut v) = (lock(&s.form), lock(&s.vault));
                    let idle = form.as_ref().is_some_and(|f| f.0.as_ref() == Some(&id) && untouched(&v, f));
                    v.remove(&id).map_err(|e| Fail::Io(format!("{} {}", t.t("passwords.errDelete"), why(t, &e))))?;
                    if idle {
                        *form = None; // it has nothing else
                        let _ = v.keep_draft(None); // if it stays, it is only offered again
                    }
                    Ok(Done::Nothing)
                }),
                Asked::Csv(c) => self.vault_job(ctx, t, Doing::Other, move |s, t| {
                    let n = c.new.len();
                    lock(&s.vault).add_all(c.new)?;
                    Ok(Done::Said(format!("{}: {n}. {}", t.tx("Senhas trazidas", "Passwords brought"), delete_it(t, &c.file))))
                }),
                Asked::Import(f) => self.import(ctx, t, f),
                Asked::Replace(b) => self.register(ctx, t, b, true),
                Asked::Revoke(id) => if let Some(b) = self.bridge.clone() {
                    self.looking.start(ctx, move || b.revoke(&id).map(|()| Done::Nothing).map_err(|e| e.to_string()));
                },
            },
        }
    }
}

/// One entry in a list: its letter, what it is called and what there is to say about it. `add` puts more at the right.
fn entry_row(ui: &mut Ui, t: &I18n, r: &Row, on: bool, add: impl FnOnce(&mut Ui)) -> Response {
    ui::row(ui, &r.id, &format!("{}. {}", r.name, r.user), on, 48.0, |ui| {
        ui::at_right(ui, |ui| {
            add(ui);
            for (on, icon, c, text) in [
                (r.weak, "ShieldAlert", P.warn, t.tx("Senha fraca", "Weak password")),
                (r.group.is_some(), "Copy", P.warn, t.tx("Outra conta tem a mesma senha", "Another account has the same password")),
                (r.totp, "Timer", P.muted, t.tx("Tem código de duas etapas", "Has a two-step code")),
            ] {
                if on {
                    ui::icon(ui, icon, 14.0, c).on_hover_text(text);
                }
            }
        });
        let (at, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
        mark(ui, at, &r.letter, r.tint);
        ui.add_space(4.0);
        ui::lines(ui, &r.name, &r.user);
    })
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
                c.request_repaint_of(egui::ViewportId::ROOT);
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
                let _ = b.map(|b| b.start()); // the page shows "off" when this fails
            }
        });
    }

    fn open_tab(&mut self, tab: &str) {
        self.part = match tab {
            "warnings" => Part::Care,
            "browser" => Part::Browser,
            "security" => Part::Safety,
            _ => Part::List,
        };
        // the browsers can be seen without opening the vault; the others wait for it
        (self.wish, self.outside) = (Some(self.part), self.part == Part::Browser);
    }
    fn hidden(&mut self, _: &mut Cx) {
        (self.shown, self.window, self.fresh) = (None, None, true);
        self.forget();
    }

    /// What is typed in the form and not saved comes back with the next unlock.
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        let s = self.shared.clone();
        Some(Box::new(move || _ = s.lock_vault()))
    }

    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        (self.shared.open.load(Relaxed) != CLOSED).then(|| (t.tx("Aberto", "Open").into(), P.ok))
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        self.init(&ctx);
        for r in [self.job.poll(), self.trip.poll(), self.looking.poll()].into_iter().flatten() {
            self.receive(&ctx, r, t);
        }
        if let Some(f) = self.pick.poll() {
            self.asked = Some(Asked::Import(f));
        }
        if !self.job.running() && let Some(f) = self.pick_csv.poll() {
            self.read_csv(&ctx, t, f);
        }
        if !self.job.running() && let Some(f) = self.save_as.poll() {
            self.vault_job(&ctx, t, Doing::Other, move |s, t| {
                lock(&s.vault).export(&f)?;
                Ok(Done::Said(format!("{} {}", t.tx("Cópia salva. Ela abre com a senha mestra atual:", "Backup saved. It opens with the current master password:"), f.display())))
            });
        }
        if ui.input(|i| i.pointer.any_down() || !i.events.is_empty()) {
            *lock(&self.shared.used) = Instant::now();
        }
        self.shown.take_if(|s| s.1.elapsed() > REVEAL);
        self.notice.take_if(|n| n.0 && n.2.elapsed() > Duration::from_secs(15));
        let open = self.shared.open.load(Relaxed);
        if open == CLOSED {
            // locked by itself, maybe: nothing of the last time stays
            (self.shown, self.chosen, self.writing) = (None, None, false);
            self.query.clear();
            if std::mem::take(&mut self.was_open) {
                // a master password left half typed must not wait in sight; a code of another PC may
                let code = std::mem::take(&mut self.code);
                self.forget();
                self.code = code;
                self.window.take_if(|w| matches!(w, Window::Master | Window::Words));
                self.asked.take_if(|a| matches!(a, Asked::Csv(_))); // it holds passwords
            }
        } else {
            self.was_open = true;
            match free(&self.shared.vault) {
                Some(v) => {
                    let mut list = lock(&self.shared.list);
                    if list.rev != v.rev && v.unlocked() {
                        *list = List::of(&v);
                    }
                }
                None => ctx.request_repaint_after(Duration::from_millis(30)),
            }
        }
        let (words, known) = (self.words.is_some(), self.found.is_some());
        ui::head(ui, t, |ui| {
            if open != CLOSED && !words {
                if ui::act(ui, "Lock", t.tx("Trancar", "Lock"), true).clicked() {
                    (self.asked, self.notice) = (None, None);
                    // on its own thread, also while something else is being saved: it waits for it and then locks
                    let (s, c) = (self.shared.clone(), ctx.clone());
                    std::thread::spawn(move || {
                        s.lock_vault();
                        c.request_repaint_of(egui::ViewportId::ROOT);
                    });
                }
                if open == OPEN && !(self.part == Part::List && self.writing) && ui::act(ui, "Plus", t.tx("Nova senha", "New password"), true).clicked() {
                    self.write(t, None);
                }
            } else if open == CLOSED && !words && known {
                let (icon, name) = if self.outside { ("ArrowLeft", t.tx("Voltar ao cofre", "Back to the vault")) } else { ("Globe", t.tx("Navegador", "Browser")) };
                if ui::act(ui, icon, name, true).clicked() {
                    (self.outside, self.fresh) = (!self.outside, true);
                }
            }
        });
        let center = open == CLOSED && !words && !self.outside && self.found != Some(false); // there it stands under the field
        if let Some((ok, s, _)) = self.notice.as_ref().filter(|n| !center && (n.0 || self.window.is_none())) {
            ui::notice(ui, if *ok { P.ok } else { P.bad }, s);
            ui.add_space(4.0);
        }
        if words {
            self.new_words(ui, t);
        } else if open == BY_WORDS {
            let mut go = false;
            ui::card(ui, |ui| {
                ui.label(RichText::new(t.t("passwords.newMasterTitle")).font(theme::display(18.0)).color(P.strong));
                ui::help(ui, t.t("passwords.newMasterHint"));
                ui.add_space(12.0);
                go = self.new_master(ui, t, false, t.t("passwords.newMasterSave"));
            });
            if go {
                let new = std::mem::take(&mut self.master);
                self.vault_job(&ctx, t, Doing::Other, move |s, _| {
                    let r = lock(&s.vault).change_master("", &new)?;
                    s.opened();
                    Ok(Done::Words(r))
                });
            }
        } else if open == OPEN {
            self.open(ui, t);
        } else if self.outside {
            self.browser(ui, t);
        } else if self.found == Some(false) {
            self.first_use(ui, t);
        } else {
            self.closed(ui, t);
        }
        self.windows(&ctx, t);
        self.questions(&ctx, t);
    }
}

// ---- Windows ----

/// Sequence number of our copy, 0 when there is none.
static COPIED: AtomicU32 = AtomicU32::new(0);

/// Copies a secret out of the clipboard history and the cloud, and takes it back after a while.
pub fn copy_secret(s: &str) -> bool {
    let wide = Zeroizing::new(s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    let Some(n) = win::set_clipboard(Some(&wide)) else { return false };
    COPIED.store(n, Relaxed);
    std::thread::spawn(move || {
        std::thread::sleep(CLIPBOARD);
        // another program may be holding the clipboard: a password does not stay in it because of that
        while COPIED.load(Relaxed) == n && !clear_clipboard() {
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    true
}

/// False: our copy is still there, and could not be taken out now.
fn clear_clipboard() -> bool {
    take_back(&COPIED, win::clipboard_number, || win::set_clipboard(None).is_some())
}
fn take_back(ours: &AtomicU32, now: impl Fn() -> u32, clear: impl Fn() -> bool) -> bool {
    let n = ours.load(Relaxed);
    let gone = n == 0 || now() != n || clear();
    if gone {
        let _ = ours.compare_exchange(n, 0, Relaxed, Relaxed); // not a newer copy
    }
    gone
}

/// The question of the bridge, over any window: the page may not be open. Cancel is the default.
fn ask(q: Question, stop: &AtomicBool) -> bool {
    let t = I18n::new(settings::lang());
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
        wait(&mut h, "Create the vault");
        write(&mut h, "Master password", "senha inventada 1");
        write(&mut h, "Confirm password", "senha inventada 1");
        h.get_by_label("Create the vault").click();
        wait(&mut h, "I have kept the words");
        assert_eq!(h.state().words.as_ref().unwrap().split(' ').count(), 16);
        h.get_by_label("I have kept the words").click();
        wait(&mut h, "Open");
        write(&mut h, "Master password", "errada");
        h.get_by_label("Open").click();
        wait(&mut h, "Wrong password or words.");
        assert!(!h.state().back);
        // the right password over a damaged file says so and shows the way back; the wrong words stay to be mended
        let file = d.0.join("vault.dhv");
        let good = std::fs::read(&file).unwrap();
        let mut v: serde_json::Value = serde_json::from_slice(&good).unwrap();
        v["data"]["cipher"]["tagB64"] = "AAAAAAAAAAAAAAAAAAAAAA==".into();
        std::fs::write(&file, v.to_string()).unwrap();
        write(&mut h, "Master password", "senha inventada 1");
        h.get_by_label("Open").click();
        wait(&mut h, "The password is right, but what is in this file is damaged. Go back to a copy that was kept.");
        assert!(h.state().back);
        std::fs::write(&file, &good).unwrap();
        (h.state_mut().back, h.state_mut().by_words, h.state_mut().typed_words) = (false, true, ["ab"; 16].join(" ").into());
        h.run_steps(2);
        h.get_by_label("Open").click();
        wait(&mut h, "Wrong password or words.");
        assert_eq!(h.state().typed_words.split(' ').count(), 16);
        (h.state_mut().by_words, h.state_mut().typed_words) = (false, Secret::default());
        h.run_steps(2);
        write(&mut h, "Master password", "senha inventada 1");
        h.run_steps(8); // long enough for Ctrl+Z to remember it
        h.get_by_label("Open").click();
        wait(&mut h, "Keep a password");
        h.get_by_label("Keep a password").click();
        wait(&mut h, "Site / App");
        write(&mut h, "Site / App", "exemplo.com");
        write(&mut h, "Password", "segredo-inventado");
        h.get_by_label("Save password").click();
        wait(&mut h, "Reveal");
        assert!(h.query_by_label("segredo-inventado").is_none());
        h.get_by_label("Reveal").click();
        wait(&mut h, "segredo-inventado");
        h.get_by_label("Copy password").click();
        h.step();
        h.step();
        assert_eq!(*lock(&COPY), "segredo-inventado");
        // the password it had before is there too, hidden
        for p in ["nova-inventada", "segredo-inventado"] {
            let mut v = lock(&h.state().shared.vault);
            let id = v.entries()[0].id.clone();
            v.set_password(&id, p.to_string().into()).unwrap();
        }
        wait(&mut h, "Previous passwords (1)");
        h.get_by_label("Previous passwords (1)").click();
        wait(&mut h, "Copy");
        assert!(h.query_by_label("nova-inventada").is_none());
        h.get_by_label("Reveal").click();
        wait(&mut h, "nova-inventada");
        h.get_by_label("Copy").click();
        h.run_steps(2);
        assert_eq!(*lock(&COPY), "nova-inventada");
        // another account with the same password is a warning in both
        h.get_by_label("New password").click();
        wait(&mut h, "Site / App");
        write(&mut h, "Site / App", "outro.com");
        write(&mut h, "Password", "segredo-inventado");
        h.get_by_label("Save password").click();
        wait(&mut h, "Warnings  2");
        // what is typed and not saved waits in the list while another entry is looked at,
        h.get_by_label("New password").click();
        wait(&mut h, "Site / App");
        write(&mut h, "Password", "ainda-sem-site");
        h.get_by_role_and_label(Role::Button, "exemplo.com. ").click();
        wait(&mut h, "Reveal");
        assert!(!h.state().writing && h.query_by_label("Not saved: New password").is_some());
        // Ctrl+Z in the form of one entry does not bring what was typed for another
        h.get_by_role_and_label(Role::Button, "Not saved: New password").click();
        wait(&mut h, "Site / App");
        write(&mut h, "Site / App", "terceiro.com");
        h.run_steps(8);
        h.get_by_label("Cancel").click();
        wait(&mut h, "Edit");
        h.get_by_label("Edit").click();
        wait(&mut h, "Site / App");
        let site = lock(&h.state().shared.form).as_ref().unwrap().1.site.clone();
        h.get_by_label("Site / App").focus();
        h.run_steps(8);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(2);
        assert_eq!(lock(&h.state().shared.form).as_ref().unwrap().1.site, site);
        h.get_by_label("Cancel").click();
        wait(&mut h, "Reveal");
        h.get_by_label("New password").click();
        wait(&mut h, "Site / App");
        write(&mut h, "Password", "ainda-sem-site");
        // comes back after the lock, and is nowhere in between
        h.get_by_label("Lock").click();
        wait(&mut h, "Open");
        assert!(h.query_by_label("exemplo.com. ").is_none() && lock(&h.state().shared.vault).entries().is_empty() && lock(&h.state().shared.form).is_none() && lock(&h.state().shared.list).all.is_empty());
        // Ctrl+Z does not bring back the master password that opened it
        h.get_by_label("Master password").focus();
        h.run_steps(8);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(2);
        assert!(h.state().master.is_empty(), "the vault opens for whoever comes next");
        write(&mut h, "Master password", "senha inventada 1");
        h.get_by_label("Open").click();
        wait(&mut h, "Save password");
        assert_eq!(lock(&h.state().shared.form).as_ref().unwrap().1.password.as_str(), "ainda-sem-site");
        // leaving DarkHub keeps it too, and a master password typed in a window goes with the window
        h.state_mut().window = Some(Window::Master);
        h.state_mut().typed_words = "senha inventada 1".to_string().into();
        dh_core::Page::close(h.state_mut()).unwrap()();
        h.step();
        assert!(h.state().window.is_none() && h.state().typed_words.is_empty());
        write(&mut h, "Master password", "senha inventada 1");
        h.get_by_label("Open").click();
        wait(&mut h, "Save password");
        // a file that is not a vault does not lock this one
        let junk = d.0.join("junk.dhv");
        std::fs::write(&junk, "{}").unwrap();
        let ctx = h.ctx.clone();
        h.state_mut().import(&ctx, &I18n::new(Lang::En), junk);
        wait(&mut h, "This file is not a DarkHub vault or is damaged.");
        assert!(lock(&h.state().shared.vault).unlocked() && lock(&h.state().shared.form).is_some());
    }
    /// A vault with these entries (site, user, password), open in a page.
    fn page_with(d: &Dir, all: &[(&str, &str, &str)]) -> Page {
        let p = Page::at(d.0.clone(), d.0.join("none"), |_| true);
        {
            let mut v = lock(&p.shared.vault);
            Vault::create(&v.path, "senha inventada 1").unwrap();
            let o = vault::open_file(&v.path, &With::Master("senha inventada 1".to_string().into())).unwrap();
            v.enter(o).unwrap();
            for (site, user, pass) in all {
                v.add(Draft { site: (*site).into(), username: (*user).into(), password: pass.to_string().into(), ..Default::default() }).unwrap();
            }
        }
        p.shared.opened();
        p
    }
    #[test]
    fn editing_opens_the_entry_that_was_asked_for() {
        let d = Dir::new("edit");
        let mut p = page_with(&d, &[("a.com", "", "1"), ("b.com", "", "2")]);
        let t = I18n::new(Lang::En);
        let ids: Vec<String> = lock(&p.shared.vault).entries().iter().map(|e| e.id.clone()).collect();
        let site = |p: &Page| lock(&p.shared.form).as_ref().map(|f| f.1.site.clone()).unwrap();
        p.write(&t, Some(&ids[0]));
        p.write(&t, Some(&ids[1])); // the first one had nothing typed
        assert!(site(&p) == "b.com" && p.notice.is_none());
        lock(&p.shared.form).as_mut().unwrap().1.notes = "digitado".to_string().into();
        p.write(&t, Some(&ids[0]));
        assert!(site(&p) == "b.com" && p.writing && p.notice.as_ref().is_some_and(|n| !n.0));
        // the disk refuses it when the vault locks: that is said
        let path = lock(&p.shared.vault).path.clone();
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1).open(path).unwrap();
        assert!(p.shared.lock_vault() && lock(&p.shared.lost).is_some());
        drop(held);
    }
    #[test]
    fn a_csv_brings_only_what_is_new() {
        let d = Dir::new("csv");
        let mut p = page_with(&d, &[("exemplo.com", "ana", "1")]);
        let (ctx, t) = (egui::Context::default(), I18n::new(Lang::En));
        let f = d.0.join("senhas.csv");
        std::fs::write(&f, "name,url,username,password\n,https://www.exemplo.com/entrar,ana,1\n,https://exemplo.com,ana,2\n,https://exemplo.com/x,ana,2\n,http://10.0.0.1:81,ana,2\n,https://y.com,ana,\n").unwrap();
        let done = |p: &mut Page| loop {
            if let Some(r) = p.job.poll() {
                return p.receive(&ctx, r, &t);
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        p.read_csv(&ctx, &t, f.clone());
        done(&mut p);
        assert!(matches!(&p.asked, Some(Asked::Csv(c)) if (c.new.len(), c.same, c.bad) == (2, 2, 1)));
        assert_eq!(lock(&p.shared.vault).entries().len(), 1);
        std::fs::write(&f, "isto,nao\n1,2").unwrap();
        p.read_csv(&ctx, &t, f);
        done(&mut p);
        assert!(p.notice.as_ref().is_some_and(|n| !n.0 && n.1.contains("CSV")));
    }
    #[test]
    fn the_list_says_what_is_known_of_each_entry() {
        let d = Dir::new("rows");
        let p = d.0.join("vault.dhv");
        Vault::create(&p, "senha inventada 1").unwrap();
        let mut v = Vault::new(p.clone());
        v.enter(vault::open_file(&p, &With::Master("senha inventada 1".to_string().into())).unwrap()).unwrap();
        for (site, user, pass) in [("https://www.Exemplo.com/entrar", "ana", "igual"), ("Banco do João", "", "Uma Frase Comprida 9!"), ("mail.exemplo.com", "bia", "igual")] {
            v.add(Draft { site: site.into(), username: user.into(), password: pass.to_string().into(), ..Default::default() }).unwrap();
        }
        let l = List::of(&v);
        let rows: Vec<_> = l.all.iter().map(|r| (r.name.as_str(), r.letter.as_str(), r.weak, r.group)).collect();
        assert_eq!(rows, [("Banco do João", "B", false, None), ("exemplo.com", "E", true, Some(0)), ("mail.exemplo.com", "E", true, Some(0))]);
        assert!(l.groups == [[1, 2]] && l.all[1].tint == l.all[2].tint && l.all[0].find.contains("joao"));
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
    /// The password goes out of the clipboard even when another program was holding it, and what somebody else copied stays.
    #[test]
    fn a_copied_password_is_always_taken_back() {
        use std::cell::Cell;
        let (ours, held, cleared) = (AtomicU32::new(7), Cell::new(true), Cell::new(0));
        let clear = || !held.get() && { cleared.set(cleared.get() + 1); true };
        assert!(!take_back(&ours, || 7, clear) && ours.load(Relaxed) == 7, "it is tried again");
        held.set(false);
        assert!(take_back(&ours, || 7, clear) && ours.load(Relaxed) == 0 && cleared.get() == 1);
        ours.store(8, Relaxed);
        assert!(take_back(&ours, || 9, clear) && ours.load(Relaxed) == 0 && cleared.get() == 1, "of another program now");
        assert!(take_back(&ours, || 0, clear) && cleared.get() == 1);
    }
    #[test]
    fn the_question_shows_what_is_being_allowed() {
        let (_, s) = question_text(&I18n::new(Lang::Pt), &Question::Pair { code: "123 456".into(), name: "Meu Chrome".into(), browser: "chrome".into() });
        assert!(s.contains("123 456") && s.contains("Meu Chrome"));
        win::session_locked(); // only that reading it does not fail
    }
}
