//! The SFTP tab (this PC on one side, the server on the other) and the text editor.
use super::conn::{Env, Link, RT, connect};
use super::forms::{password, title};
use super::sftp::*;
use super::vault::Host;
use crate::{Say, bits, lock, say};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{proc::Busy, sys};
use eframe::egui::{self, Align, Color32, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke, TextEdit, Ui, UiBuilder, pos2, vec2};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Side {
    path: String,
    typed: String,
    /// Shared: drawing 20,000 names does not copy them.
    list: Arc<Vec<Entry>>,
    sel: BTreeSet<String>,
    last: Option<String>,
    job: Job<(String, Result<Vec<Entry>, Say>)>,
    /// name, size, date
    sort: (u8, bool),
    filter: String,
}

enum Form {
    /// New folder, file, link target, name, permissions: `kind`, what it acts on, the text, the side and its folder.
    /// The folder is the one of when it was asked: the side may show another by the time of the answer.
    Text(Kind, String, String, bool, String),
    Conflict(Vec<String>, Batch),
    /// Side, folder, names, and whether there is a folder among them.
    Delete(bool, String, Vec<String>, bool),
    Sudo(String, bool),
}
/// What to send: where each item is, or will be, on this PC and on the server, as it was when it was asked.
struct Batch {
    up: bool,
    items: Vec<(PathBuf, String)>,
}
/// Items on their way from one side to the other with the mouse.
#[derive(Clone)]
struct Carry {
    from: usize,
    names: Vec<String>,
}
const ROW: f32 = 28.0;
/// Whether the list shows it: `q` is the filter, in small letters.
fn on_screen(e: &Entry, hidden: bool, q: &str) -> bool {
    (hidden || !e.name.starts_with('.')) && (q.is_empty() || e.name.to_lowercase().contains(q))
}
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Folder,
    File,
    Link,
    Rename,
    Duplicate,
    Chmod,
}

/// A file open in a Windows program: every save goes back to the server.
pub(super) struct Watch {
    name: String,
    file: PathBuf,
    pub(super) state: Arc<Mutex<Outside>>,
    task: tokio::task::JoinHandle<()>,
    _busy: Busy,
}
pub(super) struct Outside {
    /// Another one when the connection was made again.
    server: Arc<Remote>,
    /// When it last went, or what went wrong.
    pub(super) last: Result<Option<String>, Say>,
    /// The copy as it is on the server.
    sent: Option<(std::time::SystemTime, u64)>,
    /// The file changed on the server: only goes over it when the person says so.
    pub(super) clash: bool,
    pub(super) again: bool,
}
fn local_stamp(f: &Path) -> Option<(std::time::SystemTime, u64)> {
    let m = f.metadata().ok()?;
    Some((m.modified().ok()?, m.len()))
}
impl Watch {
    /// Where the copy stays when it has something that is not on the server.
    fn unsent(&self) -> Option<&Path> {
        let now = local_stamp(&self.file);
        (now.is_some() && now != lock(&self.state).sent).then_some(self.file.as_path())
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.task.abort();
        if self.unsent().is_none() {
            // only this copy's own folder; a program that still has it open keeps it there
            let _ = self.file.parent().map(std::fs::remove_dir_all);
        }
    }
}

/// What an action leaves behind: a message and which sides to read again.
type Done = Result<Option<Say>, Say>;

pub struct Files {
    env: Env,
    host: Host,
    link: Option<Arc<Link>>,
    pub remote: Option<Arc<Remote>>,
    opening: Job<Result<Remote, RootError>>,
    /// Why there is no server yet.
    failed: Option<Say>,
    side: [Side; 2],
    pub hidden_files: bool,
    transfers: Vec<Arc<Transfer>>,
    /// Those that ended well are listed too.
    all_transfers: bool,
    finished: usize,
    turn: Arc<tokio::sync::Mutex<()>>,
    act: Job<Done>,
    check: Job<Result<(Vec<String>, Batch), Say>>,
    watch_job: Job<Result<Watch, Say>>,
    msg: Option<Result<Say, Say>>,
    form: Option<Form>,
    watches: Vec<Watch>,
    active: usize,
    /// A file to open in the editor.
    pub edit: Option<String>,
}

impl Drop for Files {
    fn drop(&mut self) {
        self.transfers.iter().for_each(|t| t.cancel.store(true, Relaxed));
    }
}

const LOCAL: usize = 0;
const REMOTE: usize = 1;

impl Files {
    /// `link`: a connection that is open already.
    pub fn new(env: Env, host: Host, link: Option<Arc<Link>>, ctx: &egui::Context) -> Self {
        let home = std::env::var("USERPROFILE").unwrap_or_default();
        let mut me = Self {
            env,
            host,
            link,
            remote: None,
            opening: Job::default(),
            failed: None,
            side: [Side { path: home, ..Default::default() }, Side::default()],
            hidden_files: false,
            transfers: vec![],
            all_transfers: false,
            finished: 0,
            turn: Default::default(),
            act: Job::default(),
            check: Job::default(),
            watch_job: Job::default(),
            msg: None,
            form: None,
            watches: vec![],
            active: REMOTE,
            edit: None,
        };
        me.open(ctx, false, None);
        me.go(ctx, LOCAL, None);
        me
    }
    pub fn title(&self) -> &str {
        &self.host.label
    }
    pub fn busy(&self) -> bool {
        self.transfers.iter().any(|t| !t.finished())
    }
    /// Files open in Windows programs, which stop going to the server when this closes.
    pub fn watching(&self) -> bool {
        !self.watches.is_empty() || self.watch_job.running()
    }
    /// The server, while the connection is up and leads to the same account.
    pub fn alive(&self, like: &Link) -> Option<Arc<Remote>> {
        let (a, b) = (&self.host, &like.host);
        self.remote.clone().filter(|r| !r.link.closed() && (&a.hostname, a.port, &a.username) == (&b.hostname, b.port, &b.username))
    }
    fn open(&mut self, ctx: &egui::Context, root: bool, pw: Option<String>) {
        let (env, host, link) = (self.env.clone(), self.host.clone(), self.link.clone().filter(|l| !l.closed()));
        self.failed = None;
        self.opening.start(ctx, move || RT.block_on(async {
            let l = match link {
                Some(l) => l,
                None => Arc::new(connect(&env, &host, None).await.map_err(RootError::Other)?),
            };
            if root { Remote::open_root(l, pw).await } else { Remote::open(l).await.map_err(RootError::Other) }
        }));
    }
    /// Lists a folder; `None` lists the current one again.
    fn go(&mut self, ctx: &egui::Context, i: usize, to: Option<String>) {
        let p = to.unwrap_or(self.side[i].path.clone());
        if i == LOCAL {
            self.side[i].job.start(ctx, move || (p.clone(), local_list(Path::new(&p))));
        } else if let Some(r) = self.remote.clone() {
            self.side[i].job.start(ctx, move || RT.block_on(async { (p.clone(), r.list(&p).await) }));
        }
    }
    fn up(&self, i: usize) -> String {
        let p = &self.side[i].path;
        if i == REMOTE { parent(p) } else { Path::new(p).parent().map(|p| p.display().to_string()).unwrap_or_default() }
    }
    fn full(&self, i: usize, name: &str) -> String {
        full(i == REMOTE, &self.side[i].path, name)
    }
    fn text_form(&self, kind: Kind, of: &str, text: String, i: usize) -> Form {
        Form::Text(kind, of.into(), text, i == REMOTE, self.side[i].path.clone())
    }
    /// Nothing out of sight stays selected: deleting or sending would take it along.
    fn only_seen(&mut self, i: usize) {
        let (hidden, s) = (self.hidden_files, &mut self.side[i]);
        let q = s.filter.to_lowercase();
        s.sel = s.list.iter().filter(|e| s.sel.contains(&e.name) && on_screen(e, hidden, &q)).map(|e| e.name.clone()).collect();
    }
    fn delete_form(&self, i: usize) -> Form {
        let s = &self.side[i];
        Form::Delete(i == REMOTE, s.path.clone(), s.sel.iter().cloned().collect(), i == REMOTE && s.list.iter().any(|e| e.dir && !e.link && s.sel.contains(&e.name)))
    }
    /// Does something in the background; both sides are read again after it.
    /// `f` gets the server when `remote`, and `None` only for this PC.
    fn run(&mut self, ctx: &egui::Context, remote: bool, f: impl FnOnce(Option<Arc<Remote>>) -> Done + Send + 'static) {
        let r = self.remote.clone().filter(|_| remote);
        if remote && r.is_none() {
            // must never fall back to acting on this PC
            self.msg = Some(Err(say!("O servidor não está conectado.", "The server is not connected.")));
            return;
        }
        self.msg = None;
        self.act.start(ctx, move || f(r));
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let died = || say!("A tarefa parou sem resposta.", "The task stopped without an answer.");
        match self.opening.poll() {
            Some(Ok(Ok(r))) => {
                let first = self.side[REMOTE].path.is_empty();
                let home = r.home.clone();
                let r = Arc::new(r);
                self.link = Some(r.link.clone());
                for w in &self.watches {
                    let mut s = lock(&w.state);
                    s.server = r.clone();
                    s.again |= s.last.is_err() && !s.clash;
                }
                self.remote = Some(r);
                self.msg = None;
                self.go(ctx, REMOTE, first.then_some(home));
            }
            Some(Ok(Err(RootError::Password(wrong)))) => self.form = Some(Form::Sudo(String::new(), wrong)),
            Some(r) => {
                let e = if let Ok(Err(RootError::Other(e))) = r { e } else { died() };
                if self.remote.is_some() { self.msg = Some(Err(e)) } else { self.failed = Some(e) }
            }
            None => {}
        }
        for i in [LOCAL, REMOTE] {
            if let Some(r) = self.side[i].job.poll() {
                match r {
                    Ok((p, Ok(l))) => {
                        let s = &mut self.side[i];
                        if s.path != p {
                            s.sel.clear();
                            s.filter.clear();
                        }
                        s.typed = p.clone();
                        s.path = p;
                        s.sel.retain(|n| l.iter().any(|e| e.name == *n));
                        s.list = Arc::new(l);
                        self.sort(i);
                    }
                    Ok((_, Err(e))) => {
                        self.side[i].typed = self.side[i].path.clone();
                        self.msg = Some(Err(e));
                    }
                    Err(()) => self.msg = Some(Err(died())),
                }
            }
        }
        if let Some(r) = self.act.poll() {
            match r.unwrap_or_else(|_| Err(died())) {
                Ok(m) => self.msg = m.map(Ok),
                Err(e) => self.msg = Some(Err(e)),
            }
            self.go(ctx, LOCAL, None);
            self.go(ctx, REMOTE, None);
        }
        match self.check.poll() {
            Some(Ok(Ok((hit, b)))) if hit.is_empty() => self.queue(ctx, b, Policy::Fail),
            Some(Ok(Ok((hit, b)))) => self.form = Some(Form::Conflict(hit, b)),
            Some(Ok(Err(e))) => self.msg = Some(Err(e)),
            Some(Err(())) => self.msg = Some(Err(died())),
            None => {}
        }
        match self.watch_job.poll() {
            Some(Ok(Ok(w))) => self.watches.push(w),
            Some(Ok(Err(e))) => self.msg = Some(Err(e)),
            Some(Err(())) => self.msg = Some(Err(died())),
            None => {}
        }
        let n = self.transfers.iter().filter(|t| t.finished()).count();
        if n > self.finished {
            self.go(ctx, LOCAL, None);
            self.go(ctx, REMOTE, None);
        }
        self.finished = n;
        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    fn sort(&mut self, i: usize) {
        let s = &mut self.side[i];
        let (by, down) = s.sort;
        Arc::make_mut(&mut s.list).sort_by(|a, b| {
            let o = match by {
                1 => a.size.cmp(&b.size),
                2 => a.mtime.cmp(&b.mtime),
                _ => std::cmp::Ordering::Equal,
            };
            let o = o.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            b.dir.cmp(&a.dir).then(if down { o.reverse() } else { o })
        });
    }

    /// Sends the chosen items to the other side, or to its folder `into`, asking first about the ones that exist there.
    fn transfer(&mut self, ctx: &egui::Context, from: usize, names: Vec<String>, into: Option<&str>) {
        let up = from == LOCAL;
        let to = 1 - from;
        let dir = into.map_or_else(|| self.side[to].path.clone(), |f| self.full(to, f));
        if names.is_empty() || dir.is_empty() || self.side[from].path.is_empty() {
            return;
        }
        if let Some(bad) = names.iter().find(|n| !up && !local_name(n)) {
            self.msg = Some(Err(say!("Não baixado: \"{}\" não é um nome de arquivo válido no Windows.", "Not downloaded: \"{}\" is not a valid file name on Windows.", bad)));
            return;
        }
        let mut low = BTreeSet::new();
        if let Some(twin) = names.iter().find(|n| !up && !low.insert(n.to_lowercase())) {
            self.msg = Some(Err(say!("Não baixado: há dois itens \"{}\" que só mudam em maiúsculas, e no Windows seriam o mesmo. Baixe um de cada vez, em pastas diferentes.", "Not downloaded: there are two items \"{}\" that differ only in case, and on Windows they would be the same. Download one at a time, to different folders.", twin)));
            return;
        }
        let here = &self.side[from].path;
        let items = names.iter().map(|n| if up { (Path::new(here).join(n), join(&dir, n)) } else { (Path::new(&dir).join(n), join(here, n)) }).collect();
        self.start(ctx, Batch { up, items });
    }
    /// Files of this PC, from any folder, to the folder of the server on screen.
    fn bring(&mut self, ctx: &egui::Context, files: Vec<PathBuf>) {
        let dir = &self.side[REMOTE].path;
        if self.remote.is_none() || dir.is_empty() {
            self.msg = Some(Err(say!("O servidor não está conectado.", "The server is not connected.")));
            return;
        }
        let items = files.into_iter().filter_map(|f| f.file_name().map(|n| join(dir, &n.to_string_lossy())).map(|to| (f, to))).collect();
        self.start(ctx, Batch { up: true, items });
    }
    fn start(&mut self, ctx: &egui::Context, b: Batch) {
        let Some(r) = self.remote.clone() else { return };
        if self.check.running() {
            self.msg = Some(Err(say!("Estes arquivos ainda não foram: o DarkHub está conferindo os anteriores. Tente de novo em um instante.", "These files were not sent yet: DarkHub is still checking the ones before. Try again in a moment.")));
            return;
        }
        self.msg = None;
        self.check.start(ctx, move || {
            let mut hit = vec![];
            for (local, remote) in &b.items {
                let there = if b.up { RT.block_on(r.exists(remote))? } else { local.symlink_metadata().is_ok() };
                if there {
                    hit.push(base(remote).to_string());
                }
            }
            Ok((hit, b))
        });
    }
    fn queue(&mut self, ctx: &egui::Context, b: Batch, policy: Policy) {
        let Some(r) = self.remote.clone() else { return };
        for (local, remote) in b.items {
            let t = Transfer::new(b.up, local, remote, policy);
            self.transfers.push(t.clone());
            let (r, turn, ctx) = (r.clone(), self.turn.clone(), ctx.clone());
            let busy = Busy::long("transferências de arquivos por SFTP", "SFTP file transfers");
            // one at a time, in order: the mutex is fair
            RT.spawn(async move {
                let _busy = busy;
                let _turn = turn.lock().await;
                r.run(&t).await;
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            });
        }
    }

    fn external(&mut self, ctx: &egui::Context, path: String) {
        let Some(r) = self.remote.clone() else { return };
        let ctx2 = ctx.clone();
        self.watch_job.start(ctx, move || {
            let name = path.rsplit('/').next().unwrap_or_default().to_string();
            let dir = std::env::temp_dir().join("DarkHub SSH").join(super::vault::new_id());
            std::fs::create_dir_all(&dir)?;
            let file = dir.join(view_name(&name));
            let got = RT.block_on(async {
                // before the copy: a change while it comes down counts as a change
                let known = r.stamp(&path).await?;
                let t = Transfer::new(false, file.clone(), path.clone(), Policy::Fail);
                r.run(&t).await;
                if let TStatus::Failed(e) = &*lock(&t.status) { Err(e.clone()) } else { Ok(known) }
            });
            let opened = got.and_then(|known| if sys::open_and_wait(&file.display().to_string()) { Ok(known) } else { Err(say!("O Windows não abriu {}.", "Windows did not open {}.", name)) });
            let known = opened.inspect_err(|_| _ = std::fs::remove_dir_all(&dir))?;
            Ok(watch(r, path, file, known, move || ctx2.request_repaint_of(egui::ViewportId::ROOT)))
        });
    }

    pub fn show(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        self.forms(&ctx, t);
        let root = self.remote.as_ref().is_some_and(|r| r.root);
        let down = self.link.as_ref().is_some_and(|l| l.closed()) && self.remote.is_some();
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::left_to_right(Align::Center), |ui| {
            ui::at_right(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let idle = !self.opening.running() && !self.busy() && self.remote.is_some() && !down;
                ui.add_enabled_ui(idle, |ui| {
                    let name = if root { t.t("ssh.root.leave").to_string() } else { format!("{}. {}", t.t("ssh.root.start"), t.t("ssh.root.help")) };
                    if bits::toggle(ui, root, "ShieldAlert", &name).clicked() {
                        self.open(&ctx, !root, None);
                    }
                });
                if bits::toggle(ui, self.hidden_files, if self.hidden_files { "Eye" } else { "EyeOff" }, t.t("ssh.sftp.showHidden")).clicked() {
                    self.hidden_files = !self.hidden_files;
                    [LOCAL, REMOTE].into_iter().for_each(|i| self.only_seen(i));
                }
                if self.opening.running() || self.act.running() || self.check.running() || self.watch_job.running() {
                    ui::spinner(ui);
                }
            });
            let c = if down { P.bad } else if self.remote.is_some() { P.ok } else if self.opening.running() { P.warn } else { P.faint };
            let (at, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
            ui.painter().circle_filled(at.center(), 4.0, c);
            ui.label(RichText::new(&self.host.label).font(theme::semibold(14.0)).color(P.strong));
            ui.add(egui::Label::new(RichText::new(format!("{}@{}", if root { "root" } else { &self.host.username }, self.host.hostname)).font(theme::mono(11.5)).color(P.muted)).truncate());
        });
        if root {
            ui::notice(ui, P.warn, t.t("ssh.root.banner"));
        }
        if down && !self.opening.running() {
            egui::Frame::new().fill(P.bad.gamma_multiply(0.10)).stroke(Stroke::new(1.0, P.bad.gamma_multiply(0.35))).corner_radius(10).inner_margin(egui::Margin::symmetric(12, 7)).show(ui, |ui| ui.horizontal(|ui| {
                ui::icon(ui, "Plug", 16.0, P.bad);
                ui::at_right(ui, |ui| {
                    if ui::go(ui, "RefreshCw", t.t("ssh.term.reconnect"), true).clicked() {
                        self.open(&ctx, root, None);
                    }
                });
                ui.add(egui::Label::new(t.tx("A conexão caiu. O que estava na fila não foi enviado.", "The connection dropped. What was in the queue was not sent.")).truncate());
            }));
        }
        bits::said(ui, t, &mut self.msg);
        // files let go here from the Explorer go to the folder of the server
        let dropped: Vec<PathBuf> = if self.form.is_none() { ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect()) } else { vec![] };
        if !dropped.is_empty() {
            self.bring(&ctx, dropped);
        }

        const GAP: f32 = 10.0;
        let tray = self.tray_height();
        let size = vec2((ui.available_width() - GAP) / 2.0, (ui.clip_rect().bottom() - ui.cursor().top() - 24.0 - if tray > 0.0 { tray + GAP } else { 0.0 }).max(280.0));
        let at = ui.cursor().min;
        ui.allocate_space(vec2(ui.available_width(), size.y));
        let mut over = [None, None];
        for i in [LOCAL, REMOTE] {
            let r = Rect::from_min_size(at + vec2((size.x + GAP) * i as f32, 0.0), size);
            over[i] = self.pane(ui, t, i, r);
        }
        self.carry(ui, t, [LOCAL, REMOTE].map(|i| Rect::from_min_size(at + vec2((size.x + GAP) * i as f32, 0.0), size)), over);
        if tray > 0.0 {
            ui.add_space(GAP - ui.spacing().item_spacing.y);
            self.tray(ui, t, tray);
        }
    }

    /// What is dragged from one side to the other: `over` is the folder under the mouse on each side.
    fn carry(&mut self, ui: &mut Ui, t: &I18n, sides: [Rect; 2], over: [Option<String>; 2]) {
        let ctx = ui.ctx().clone();
        let Some(c) = egui::DragAndDrop::payload::<Carry>(&ctx) else { return };
        let Some(at) = ctx.pointer_interact_pos() else { return };
        let to = 1 - c.from;
        let there = sides[to].contains(at) && self.remote.is_some();
        let n = c.names.len();
        let what = if n == 1 { c.names[0].clone() } else { many(t, n) };
        let text = match &over[to] {
            Some(f) if there => format!("{what}  →  {f}"),
            _ => what,
        };
        if there {
            let tint = ui::here(&ctx).tint;
            ui.painter().add(ui::plate(sides[to], tint.gamma_multiply(0.05), tint));
        }
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("sftp-carry")));
        let g = ui::text_in(ui, &text, theme::medium(12.5), P.strong, 280.0, 1);
        let r = Rect::from_min_size(at + vec2(14.0, 10.0), vec2(g.size().x + 44.0, 32.0));
        p.rect(r, 9.0, P.raised, Stroke::new(1.0, P.line_strong), egui::StrokeKind::Inside);
        ui::icon_image(if to == REMOTE { "Upload" } else { "Download" }, 15.0, P.strong).paint_at(&ui.new_child(UiBuilder::new().layer_id(p.layer_id()).max_rect(r)), Rect::from_center_size(pos2(r.left() + 18.0, r.center().y), vec2(15.0, 15.0)));
        p.galley(pos2(r.left() + 32.0, r.center().y - g.size().y / 2.0), g, P.strong);
        ctx.set_cursor_icon(if there { egui::CursorIcon::Grabbing } else { egui::CursorIcon::NoDrop });
        if there && ctx.input(|i| i.pointer.any_released()) {
            egui::DragAndDrop::clear_payload(&ctx);
            self.transfer(&ctx, c.from, c.names.clone(), over[to].as_deref());
        }
    }

    /// One side. Gives the folder under what is being dragged.
    fn pane(&mut self, ui: &mut Ui, t: &I18n, i: usize, r: Rect) -> Option<String> {
        let ctx = ui.ctx().clone();
        ui.painter().add(ui::plate(r, P.card, P.line));
        let mut inside = ui.new_child(UiBuilder::new().id_salt(("side", i)).max_rect(r.shrink2(vec2(12.0, 10.0))).layout(Layout::top_down(Align::Min)));
        let ui = &mut inside;
        ui.set_clip_rect(ui.clip_rect().intersect(r));
        ui.spacing_mut().item_spacing.y = 6.0;
        let (mut to, mut over) = (None, None);
        let tint = ui::here(&ctx).tint;
        let ready = i == LOCAL || self.remote.is_some();
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::left_to_right(Align::Center), |ui| {
            ui::at_right(ui, |ui| if ready {
                ui.spacing_mut().item_spacing.x = 2.0;
                let new = ui::icon_button(ui, "Plus", t.tx("Criar aqui", "Create here"));
                egui::Popup::menu(&new).show(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (k, icon, l) in [(Kind::Folder, "FolderPlus", "ssh.sftp.mkdir"), (Kind::File, "FileText", "ssh.sftp.newFile"), (Kind::Link, "Link", "ssh.sftp.symlink")] {
                        if (k != Kind::Link || i == REMOTE) && bits::item(ui, icon, t.t(l)) {
                            self.form = Some(self.text_form(k, "", String::new(), i));
                        }
                    }
                });
                // F5 belongs to the side used last
                let busy = self.side[i].job.running();
                if if self.active == i || busy { ui::again(ui, t, busy) } else { ui::icon_button(ui, "RefreshCw", t.tx("Atualizar", "Refresh")).clicked() } {
                    to = Some(self.side[i].path.clone());
                }
                if ui::icon_button(ui, "Home", t.t("ssh.sftp.home")).clicked() {
                    to = Some(if i == LOCAL { std::env::var("USERPROFILE").unwrap_or_default() } else { self.remote.as_ref().map(|r| r.home.clone()).unwrap_or_default() });
                }
                if ui::icon_button(ui, "ChevronUp", t.t("ssh.sftp.up")).clicked() {
                    to = Some(self.up(i));
                }
            });
            ui::icon(ui, if i == LOCAL { "Laptop" } else { "Server" }, 17.0, tint);
            ui.add(egui::Label::new(RichText::new(if i == LOCAL { t.tx("Este PC", "This PC") } else { t.tx("Servidor", "Server") }).font(theme::semibold(13.5)).color(P.strong)).truncate());
        });
        if !ready {
            if self.offline(ui, t) {
                self.open(&ctx, false, None);
            }
            return None;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let look = (ui.available_width() * 0.34).clamp(96.0, 170.0);
            let e = ui.add(TextEdit::singleline(&mut self.side[i].typed).font(theme::mono(12.0)).margin(vec2(10.0, 8.0)).desired_width(ui.available_width() - look - 6.0));
            crate::named(&e, t.t("ssh.sftp.path"));
            if e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                to = Some(self.side[i].typed.trim().to_string());
            }
            if ui::search(ui, &mut self.side[i].filter, t.t("ssh.snip.filter"), look).changed() {
                self.only_seen(i);
            }
        });
        let w = ui.available_width();
        let cols = [w - if w > 430.0 { 196.0 } else { 80.0 }, 80.0, if w > 430.0 { 116.0 } else { 0.0 }];
        let (head, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
        let mut x = head.left();
        for (k, l) in [(0, "ssh.sftp.name"), (1, "ssh.sftp.size"), (2, "ssh.sftp.modified")] {
            let wide = cols[k as usize];
            if wide == 0.0 {
                continue;
            }
            let (by, down) = self.side[i].sort;
            let at = Rect::from_min_size(pos2(x, head.top()), vec2(wide, 20.0));
            x += wide;
            let resp = ui.interact(at, ui.scope_id().with(("sort", k)), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t.tx("Ordenar por {n}", "Sort by {n}").replace("{n}", t.t(l))));
            let c = if resp.hovered() || resp.has_focus() || by == k { P.text } else { P.muted };
            let g = ui::text_in(ui, t.t(l), egui::FontId::proportional(11.5), c, wide - if k == 0 { 46.0 } else if by == k { 18.0 } else { 4.0 }, 1);
            let from = at.left() + if k == 0 { 30.0 } else { 0.0 };
            let end = from + g.size().x;
            ui.painter().galley(pos2(from, at.center().y - g.size().y / 2.0), g, c);
            if by == k {
                ui::chevron(ui, pos2(end + 9.0, at.center().y), if down { 1.0 } else { -1.0 }, P.soft);
            }
            if resp.clicked() {
                self.side[i].sort = (k, by == k && !down);
                self.sort(i);
            }
        }
        let q = self.side[i].filter.to_lowercase();
        let hidden = self.hidden_files;
        if self.side[i].list.len() > MAX_LIST {
            ui.label(RichText::new(t.tx("Pasta grande demais: a lista mostra só parte dos itens.", "Folder too large: the list shows only part of the items.")).color(P.warn));
        }
        let all = self.side[i].list.clone();
        let show: Vec<&Entry> = all.iter().filter(|e| on_screen(e, hidden, &q)).collect();
        let mut open = None;
        let foot = Rect::from_min_max(pos2(r.left() + 12.0, r.bottom() - 42.0), pos2(r.right() - 12.0, r.bottom() - 8.0));
        let tall = foot.top() - ui.cursor().top() - 8.0;
        if show.is_empty() {
            if self.side[i].job.running() && self.side[i].list.is_empty() {
                for _ in 0..((tall / 34.0) as usize).min(9) {
                    ui::skeleton(ui, vec2(w, 26.0));
                }
            } else {
                ui.add_space((tall / 2.0 - 50.0).max(0.0));
                ui.vertical_centered(|ui| {
                    ui::icon(ui, if q.is_empty() { "FolderOpen" } else { "Search" }, 26.0, P.faint);
                    ui.label(RichText::new(t.t(if q.is_empty() { "ssh.sftp.emptyDir" } else { "ssh.sftp.noResult" })).color(P.muted));
                });
            }
        } else {
            let hand = egui::DragAndDrop::payload::<Carry>(&ctx).is_some_and(|c| c.from != i);
            egui::ScrollArea::vertical().id_salt("list").max_height(tall).auto_shrink([false, false]).show_rows(ui, ROW, show.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let w = ui.available_width();
                for e in show[range].iter().copied() {
                    let on = self.side[i].sel.contains(&e.name);
                    let (_, rect) = ui.allocate_space(vec2(w, ROW));
                    let r = ui.interact(rect, ui.scope_id().with(&e.name), Sense::click_and_drag());
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Row, true, on, &e.name));
                    let p = ui.painter_at(rect);
                    let target = hand && e.dir && ctx.pointer_interact_pos().is_some_and(|p| rect.contains(p));
                    if target {
                        over = Some(e.name.clone());
                    }
                    if on || r.hovered() || r.has_focus() || target {
                        p.rect_filled(rect, 6.0, if on || target { P.raised } else { P.raised.gamma_multiply(0.6) });
                    }
                    if on || target {
                        p.rect_filled(Rect::from_min_size(rect.min + vec2(0.0, 7.0), vec2(2.5, ROW - 14.0)), 1.0, tint);
                    }
                    ui::icon_at(ui, if e.link && !e.dir { "Link" } else if e.dir { "Folder" } else { file_icon(&e.name) }, rect.left_center() + vec2(16.0, 0.0), 15.0, if e.dir { P.corona } else { P.muted });
                    let text = |x: f32, w: f32, s: &str, c: Color32| {
                        let g = ui::text_in(ui, s, egui::FontId::proportional(12.5), c, w, 1);
                        p.galley(pos2(rect.left() + x, rect.center().y - g.size().y / 2.0), g, c);
                    };
                    text(30.0, cols[0] - 38.0, &e.name, if on { P.strong } else { P.text });
                    text(cols[0], cols[1] - 6.0, &if e.dir { String::new() } else { t.bytes(e.size as f64) }, P.muted);
                    if cols[2] > 0.0 {
                        let d = chrono::DateTime::from_timestamp(e.mtime, 0).filter(|_| e.mtime > 0).map(|d| d.with_timezone(&chrono::Local).format(t.tx("%d/%m/%y %H:%M", "%Y-%m-%d %H:%M")).to_string());
                        text(cols[0] + cols[1], cols[2], &d.unwrap_or("--".into()), P.muted);
                    }
                    if r.drag_started() {
                        self.active = i;
                        if !on {
                            self.side[i].sel = [e.name.clone()].into();
                        }
                        r.dnd_set_drag_payload(Carry { from: i, names: self.side[i].sel.iter().cloned().collect() });
                    }
                    if r.clicked() {
                        self.active = i;
                        r.request_focus();
                        let m = ui.input(|i| i.modifiers);
                        let s = &mut self.side[i];
                        if m.shift
                            && let Some(a) = s.last.as_ref().and_then(|l| show.iter().position(|e| e.name == *l))
                            && let Some(b) = show.iter().position(|x| x.name == e.name)
                        {
                            s.sel.extend(show[a.min(b)..=a.max(b)].iter().map(|e| e.name.clone()));
                        } else {
                            let only = s.sel.len() == 1 && on;
                            if !m.ctrl {
                                s.sel.clear();
                            }
                            if !(m.ctrl && s.sel.remove(&e.name) || !m.ctrl && only) {
                                s.sel.insert(e.name.clone());
                            }
                            s.last = Some(e.name.clone());
                        }
                    }
                    if r.secondary_clicked() && !self.side[i].sel.contains(&e.name) {
                        self.side[i].sel = [e.name.clone()].into();
                    }
                    if r.double_clicked() || r.has_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        open = Some(e.clone());
                    }
                    if r.has_focus() {
                        let (del, f2, f4) = ui.input(|i| (i.key_pressed(Key::Delete), i.key_pressed(Key::F2), i.key_pressed(Key::F4)));
                        if del && !self.side[i].sel.is_empty() {
                            self.form = Some(self.delete_form(i));
                        } else if f2 {
                            self.form = Some(self.text_form(Kind::Rename, &e.name, e.name.clone(), i));
                        } else if f4 && i == REMOTE && !e.dir {
                            self.edit = Some(self.full(i, &e.name));
                        }
                    }
                    r.context_menu(|ui| self.menu(ui, t, i, e));
                }
            });
        }
        // what is chosen, and where it can go
        ui.painter().hline(foot.x_range(), foot.top() - 3.0, Stroke::new(1.0, P.line));
        let mut u = ui.new_child(UiBuilder::new().id_salt("foot").max_rect(foot).layout(Layout::left_to_right(Align::Center)));
        let n = self.side[i].sel.len();
        ui::at_right(&mut u, |ui| {
            let (icon, b) = if i == LOCAL { ("Upload", t.tx("Enviar", "Upload")) } else { ("Download", t.tx("Baixar", "Download")) };
            let b = ui::act(ui, icon, b, n > 0 && self.remote.is_some() && !self.check.running());
            if b.on_disabled_hover_text(t.tx("Escolha um arquivo ou uma pasta na lista.", "Choose a file or a folder from the list.")).clicked() {
                let l = self.side[i].sel.iter().cloned().collect();
                self.transfer(&ctx, i, l, None);
            }
        });
        let bytes: u64 = self.side[i].list.iter().filter(|e| !e.dir && self.side[i].sel.contains(&e.name)).map(|e| e.size).sum();
        let line = match n {
            0 => many(t, show.len()),
            1 => t.tx("1 selecionado", "1 selected").into(),
            n => format!("{n} {}", t.t("ssh.sftp.selected")),
        };
        let line = if bytes > 0 { format!("{line}, {}", t.bytes(bytes as f64)) } else { line };
        u.add(egui::Label::new(RichText::new(line).size(12.0).color(P.muted)).truncate());
        if let Some(e) = open {
            if e.dir {
                to = Some(self.full(i, &e.name));
            } else if i == REMOTE {
                self.edit = Some(self.full(i, &e.name));
            } else {
                self.transfer(&ctx, i, vec![e.name], None);
            }
        }
        // keys of the side used last, when nobody is typing
        if self.active == i && self.form.is_none() && !ctx.text_edit_focused() {
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Backspace)) {
                to = Some(self.up(i));
            }
            if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
                self.side[i].sel = show.iter().map(|e| e.name.clone()).collect();
            }
        }
        if let Some(p) = to {
            self.msg = None;
            self.go(&ctx, i, Some(p));
        }
        over
    }

    /// The side of the server while there is none. True: try again.
    fn offline(&self, ui: &mut Ui, t: &I18n) -> bool {
        ui.add_space((ui.available_height() / 2.0 - 90.0).max(0.0));
        let mut again = false;
        ui.vertical_centered(|ui| match &self.failed {
            None => {
                ui::spinner(ui);
                ui.add_space(6.0);
                ui.label(RichText::new(t.tx("Conectando a {n}", "Connecting to {n}").replace("{n}", &self.host.label)).font(theme::semibold(14.0)).color(P.strong));
            }
            Some(e) => {
                ui::glyph(ui, "AlertCircle", P.warn, 48.0);
                ui.label(RichText::new(t.tx("Não conectou a {n}", "Could not connect to {n}").replace("{n}", &self.host.label)).font(theme::semibold(14.5)).color(P.strong));
                ui.add(egui::Label::new(RichText::new(e.of(t)).color(P.muted)).wrap());
                ui.add_space(6.0);
                ui::middle(ui, |ui| again = ui::go(ui, "RefreshCw", t.t("ssh.retry"), true).clicked());
            }
        });
        again
    }

    fn menu(&mut self, ui: &mut Ui, t: &I18n, i: usize, e: &Entry) {
        let ctx = ui.ctx().clone();
        ui.spacing_mut().item_spacing.y = 2.0;
        let remote = i == REMOTE;
        let full = self.full(i, &e.name);
        if bits::item(ui, if remote { "Download" } else { "Upload" }, t.t(if remote { "ssh.sftp.download" } else { "ssh.sftp.upload" })) {
            self.transfer(&ctx, i, self.side[i].sel.iter().cloned().collect(), None);
        }
        if remote && !e.dir {
            if bits::item(ui, "Edit3", t.t("ssh.sftp.edit")) {
                self.edit = Some(full.clone());
            }
            if bits::item(ui, "ExternalLink", t.t("ssh.sftp.editExternal")) {
                self.external(&ctx, full.clone());
            }
        }
        if bits::item(ui, "Type", t.t("ssh.sftp.renameF2")) {
            self.form = Some(self.text_form(Kind::Rename, &e.name, e.name.clone(), i));
        }
        if remote {
            if bits::item(ui, "Layers", t.t("ssh.sftp.duplicate")) {
                self.form = Some(self.text_form(Kind::Duplicate, &e.name, format!("{} (2)", e.name), i));
            }
            if bits::item(ui, "Lock", t.t("ssh.sftp.perms")) {
                self.form = Some(self.text_form(Kind::Chmod, &e.name, e.mode.map(|m| format!("{:o}", m & 0o7777)).unwrap_or_default(), i));
            }
        }
        if remote && e.dir && bits::item(ui, "Scale", t.t("ssh.sftp.calcSize")) {
            let (p, n, t) = (full.clone(), e.name.clone(), t.clone());
            self.run(&ctx, true, move |r| {
                let Some(r) = r else { return Ok(None) };
                let (f, b) = RT.block_on(r.measure(&p))?;
                Ok(Some(say!("{}: {} arquivos, {}", "{}: {} files, {}", n, f, t.bytes(b as f64))))
            });
        }
        if bits::item(ui, "Copy", t.t("ssh.sftp.copyPath")) {
            ctx.copy_text(full);
        }
        if bits::item(ui, "Trash2", t.t("ssh.delete")) {
            self.form = Some(self.delete_form(i));
        }
        if remote && !e.owner.is_empty() {
            ui.horizontal(|ui| (ui.add_space(8.0), ui.label(RichText::new(format!("{} {}", t.t("ssh.sftp.owner"), e.owner)).size(12.0).color(P.muted))));
        }
    }

    fn forms(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(form) = self.form.take() else { return };
        match form {
            Form::Text(kind, of, mut text, remote, dir) => {
                let (icon, name) = match kind {
                    Kind::Folder => ("FolderPlus", "ssh.sftp.mkdir"),
                    Kind::File => ("FileText", "ssh.sftp.newFile"),
                    Kind::Link => ("Link", "ssh.sftp.symlink"),
                    Kind::Rename => ("Type", "ssh.sftp.rename"),
                    Kind::Duplicate => ("Layers", "ssh.sftp.duplicate"),
                    Kind::Chmod => ("Lock", "ssh.sftp.perms"),
                };
                let name = t.t(name);
                let label = match kind {
                    Kind::Link => t.tx("Nome do link = caminho de destino (ex.: atual = /srv/v2)", "Link name = target path (e.g. current = /srv/v2)"),
                    Kind::Chmod => t.tx("Permissões em números, como 644 ou 755", "Permissions as numbers, like 644 or 755"),
                    _ => t.t("ssh.sftp.name"),
                };
                let mut done = false;
                let m = ui::modal(ctx, egui::Id::unique("sftp-text")).show(ctx, |ui| {
                    ui.set_width(400.0);
                    title(ui, icon, name);
                    let l = ui.label(RichText::new(label).size(12.0).color(P.muted));
                    let e = ui.add(TextEdit::singleline(&mut text).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0))).labelled_by(l.id);
                    if kind == Kind::Chmod {
                        chmod_boxes(ui, t, &mut text);
                    } else if !e.lost_focus() && ui.memory(|m| m.focused().is_none()) {
                        e.request_focus();
                    }
                    if kind == Kind::Duplicate {
                        ui::help(ui, t.t("ssh.sftp.copyHelp"));
                    }
                    let enter = e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let some = !text.trim().is_empty();
                        done = ui::primary(ui, t.t("ssh.done"), some).clicked() || enter && some;
                        ui::button(ui, t.t("ssh.cancel"), true).clicked()
                    })
                    .inner
                });
                if !done {
                    if !m.inner && !m.should_close() {
                        self.form = Some(Form::Text(kind, of, text, remote, dir));
                    }
                    return;
                }
                let name = text.trim().to_string();
                if !remote && !local_name(&name) {
                    self.msg = Some(Err(say!("\"{}\" não é um nome válido no Windows.", "\"{}\" is not a valid name on Windows.", name)));
                    return;
                }
                let (from, to) = (full(remote, &dir, &of), full(remote, &dir, &name));
                self.run(ctx, remote, move |r| {
                    if let Some(r) = r {
                        // a typed name with "/" would go to another folder without saying so
                        if name.contains('/') && !matches!(kind, Kind::Link | Kind::Chmod) {
                            return Err(say!("Nome inválido.", "Invalid name."));
                        }
                        RT.block_on(async {
                            match kind {
                                Kind::Folder => r.mkdir(&to).await,
                                Kind::File => r.touch(&to).await,
                                Kind::Rename => r.rename(&from, &to).await,
                                Kind::Duplicate => r.copy(&from, &to).await,
                                Kind::Chmod => r.chmod(&from, &name).await,
                                Kind::Link => match name.split_once('=') {
                                    Some((n, target)) if !n.trim().contains('/') && !target.trim().is_empty() => r.symlink(&join(&dir, n.trim()), target.trim()).await,
                                    _ => Err(say!("Escreva: nome = destino.", "Write: name = target.")),
                                },
                            }
                        })?;
                    } else {
                        let to = PathBuf::from(to);
                        writable(&to)?;
                        let rename = matches!(kind, Kind::Rename);
                        if rename {
                            deletable(Path::new(&from))?;
                        }
                        // only small and capital letters changed: that one is itself
                        if to.symlink_metadata().is_ok() && !(rename && from.to_lowercase() == to.to_string_lossy().to_lowercase()) {
                            return Err(say!("Já existe um item com esse nome.", "An item with that name already exists."));
                        }
                        match kind {
                            Kind::Folder => std::fs::create_dir(&to)?,
                            Kind::File => _ = std::fs::File::create_new(&to)?,
                            Kind::Rename => std::fs::rename(from, &to)?,
                            _ => {}
                        }
                    }
                    Ok(None)
                });
            }
            Form::Conflict(hit, b) => {
                let mut pick = None;
                let m = ui::modal(ctx, egui::Id::unique("sftp-conflict")).show(ctx, |ui| {
                    ui.set_width(460.0);
                    title(ui, "Layers", &if hit.len() == 1 { t.tx("1 item já existe no destino", "1 item already exists at the destination").to_string() } else { t.tx("{n} itens já existem no destino", "{n} items already exist at the destination").replace("{n}", &hit.len().to_string()) });
                    ui.label(hit.iter().take(8).cloned().collect::<Vec<_>>().join(", ") + if hit.len() > 8 { ", ..." } else { "" });
                    ui.label(t.tx("Pastas são mescladas. Escolha o que fazer com os arquivos de mesmo nome. Substituir apaga a versão que está no destino.", "Folders are merged. Choose what to do with files of the same name. Replacing erases the version at the destination."));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui::danger(ui, t.t("ssh.sftp.replace"), true).clicked() {
                            pick = Some(Policy::Overwrite);
                        }
                        if ui::button(ui, t.tx("Manter os existentes", "Keep the existing ones"), true).clicked() {
                            pick = Some(Policy::Skip);
                        }
                        ui::button(ui, t.t("ssh.cancel"), true).clicked()
                    })
                    .inner
                });
                match pick {
                    Some(p) => self.queue(ctx, b, p),
                    None if !m.inner && !m.should_close() => self.form = Some(Form::Conflict(hit, b)),
                    None => {}
                }
            }
            Form::Delete(remote, dir, names, folders) => {
                let q = match (remote, names.len()) {
                    (true, 1) => t.t("ssh.sftp.confirmDeleteRemote").replace("{n}", &names[0]),
                    (true, n) => t.t("ssh.sftp.confirmDeleteRemoteMany").replace("{n}", &n.to_string()),
                    (false, 1) => t.t("ssh.sftp.confirmDeleteLocal").replace("{n}", &names[0]),
                    (false, n) => t.t("ssh.sftp.confirmDeleteLocalMany").replace("{n}", &n.to_string()),
                };
                let text = if folders { format!("{}\n{}", names.join(", "), t.tx("Pastas são apagadas com tudo o que há dentro.", "Folders are deleted with everything inside.")) } else { names.join(", ") };
                match ui::confirm(ctx, t, "sftp-delete", &q, &text, t.t("ssh.delete")) {
                    Some(true) => {
                        let all: Vec<String> = names.iter().map(|n| full(remote, &dir, n)).collect();
                        self.run(ctx, remote, move |r| {
                            match r {
                                Some(r) => RT.block_on(async {
                                    for p in &all {
                                        r.delete(p).await?;
                                    }
                                    Ok::<_, Say>(())
                                })?,
                                None => local_delete(&all.iter().map(PathBuf::from).collect::<Vec<_>>())?,
                            }
                            Ok(None)
                        });
                    }
                    Some(false) => {}
                    None => self.form = Some(Form::Delete(remote, dir, names, folders)),
                }
            }
            Form::Sudo(mut pw, wrong) => match password(ctx, t, t.t("ssh.root.askTitle"), t.t(if wrong { "ssh.root.wrongAsk" } else { "ssh.root.askText" }), &mut pw, None) {
                Some(true) => self.open(ctx, true, Some(pw)),
                Some(false) => {}
                None => self.form = Some(Form::Sudo(pw, wrong)),
            },
        }
    }

    /// The transfers that are listed: those that ended well only when asked for.
    fn listed(&self) -> Vec<Arc<Transfer>> {
        self.transfers.iter().rev().filter(|x| self.all_transfers || !matches!(*lock(&x.status), TStatus::Done) || lock(&x.skipped).0 > 0 || !lock(&x.skipped).1.is_empty()).take(50).cloned().collect()
    }
    fn tray_height(&self) -> f32 {
        if self.transfers.is_empty() && self.watches.is_empty() {
            return 0.0;
        }
        46.0 + 32.0 * (self.listed().len() + self.watches.len()).min(4) as f32
    }
    /// What goes on under the two sides: files open in Windows programs and transfers.
    fn tray(&mut self, ui: &mut Ui, t: &I18n, tall: f32) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, P.line));
        let mut inside = ui.new_child(UiBuilder::new().id_salt("tray").max_rect(r.shrink2(vec2(12.0, 8.0))).layout(Layout::top_down(Align::Min)));
        let ui = &mut inside;
        ui.spacing_mut().item_spacing.y = 0.0;
        let going = self.transfers.iter().filter(|x| !x.finished()).count();
        let done = self.transfers.iter().filter(|x| matches!(*lock(&x.status), TStatus::Done)).count();
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::left_to_right(Align::Center), |ui| {
            ui::at_right(ui, |ui| if !self.transfers.is_empty() {
                if self.transfers.len() > going && ui::small(ui, t.t("ssh.sftp.clear")).clicked() {
                    self.transfers.retain(|t| !t.finished());
                    self.finished = 0;
                }
                if done > 0 && ui::small(ui, if self.all_transfers { t.tx("Esconder concluídas", "Hide finished") } else { t.tx("Ver concluídas", "Show finished") }).clicked() {
                    self.all_transfers = !self.all_transfers;
                }
            });
            ui::icon(ui, if self.transfers.is_empty() { "Eye" } else { "ArrowDownUp" }, 15.0, ui::here(ui.ctx()).tint);
            ui.label(RichText::new(if self.transfers.is_empty() { t.tx("Abertos em programas do Windows", "Open in Windows programs") } else { t.t("ssh.sftp.queue") }).font(theme::semibold(13.0)).color(P.strong));
            if !self.transfers.is_empty() {
                let words = match (going, done) {
                    (0, 1) => t.tx("1 concluída", "1 finished").into(),
                    (0, n) => t.tx("{n} concluídas", "{n} finished").replace("{n}", &n.to_string()),
                    (n, 0) => t.tx("{n} em andamento", "{n} in progress").replace("{n}", &n.to_string()),
                    (n, d) => t.tx("{n} em andamento, {d} concluídas", "{n} in progress, {d} finished").replace("{n}", &n.to_string()).replace("{d}", &d.to_string()),
                };
                ui.add(egui::Label::new(RichText::new(words).size(12.0).color(P.muted)).truncate());
            }
        });
        let list = self.listed();
        egui::ScrollArea::vertical().id_salt("list").max_height(tall - 44.0).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for i in (0..self.watches.len()).rev() {
                let w = &self.watches[i];
                let (last, clash) = {
                    let s = lock(&w.state);
                    (s.last.clone(), s.clash)
                };
                let (mut stop, mut again) = (false, false);
                line(ui, |ui| {
                    ui::at_right(ui, |ui| {
                        stop = ui::small(ui, t.t("ssh.sftp.stopWatch")).clicked();
                        again = last.is_err() && ui::small(ui, if clash { t.tx("Enviar mesmo assim", "Send anyway") } else { t.tx("Enviar de novo", "Send again") }).clicked();
                    });
                    ui::icon(ui, "ExternalLink", 14.0, P.muted).on_hover_text(t.t("ssh.sftp.watching"));
                    ui.label(&w.name).on_hover_text(t.t("ssh.sftp.watching"));
                    let (text, c) = match &last {
                        Ok(None) => (t.t("ssh.sftp.wWatching").to_string(), P.muted),
                        Ok(Some(h)) => (t.t("ssh.sftp.wUploaded").replace("{t}", h), P.ok),
                        Err(e) => (e.of(t).to_string(), P.bad),
                    };
                    ui.add(egui::Label::new(RichText::new(text).size(12.0).color(c)).truncate());
                });
                lock(&w.state).again |= again;
                if stop {
                    if let Some(f) = w.unsent() {
                        self.msg = Some(Err(say!("As últimas mudanças não foram para o servidor. A cópia ficou em {}.", "The last changes did not go to the server. The copy stayed in {}.", f.display())));
                    }
                    self.watches.remove(i);
                }
            }
            for x in &list {
                transfer_line(ui, t, x);
            }
        });
    }

    /// The connection used here, for the editor tab.
    pub fn editor(&self, path: String, ctx: &egui::Context) -> Option<Editor> {
        Some(Editor::new(self.remote.clone()?, path, ctx))
    }
}

fn full(remote: bool, dir: &str, name: &str) -> String {
    if remote { join(dir, name) } else { Path::new(dir).join(name).display().to_string() }
}

/// A thin line of the tray.
fn line(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let (_, r) = ui.allocate_space(vec2(ui.available_width(), 32.0));
    let mut u = ui.new_child(UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)));
    add(&mut u);
}
fn transfer_line(ui: &mut Ui, t: &I18n, x: &Transfer) {
    let (done, total) = (x.done.load(Relaxed), x.total.load(Relaxed));
    let status = lock(&x.status).clone();
    line(ui, |ui| {
        ui::at_right(ui, |ui| {
            if !x.finished() && ui::icon_button(ui, "X", &format!("{} {}", t.t("ssh.cancel"), x.name())).clicked() {
                x.cancel.store(true, Relaxed);
            }
            let (text, c) = match &status {
                TStatus::Waiting => (t.tx("na fila", "waiting").to_string(), P.muted),
                TStatus::Running => {
                    let mut s = lock(&x.speed);
                    let now = Instant::now();
                    let (at, from, rate) = s.unwrap_or((now, done, 0.0));
                    let dt = (now - at).as_secs_f64();
                    let rate = if dt >= 1.0 { (done - from) as f64 / dt } else { rate };
                    *s = Some(if dt >= 1.0 || s.is_none() { (now, done, rate) } else { (at, from, rate) });
                    (format!("{} / {}  {}/s", t.bytes(done as f64), t.bytes(total as f64), t.bytes(rate)), P.muted)
                }
                TStatus::Done => (t.bytes(done as f64), P.ok),
                TStatus::Cancelled => (t.t("ssh.sftp.cancelled").to_string(), P.warn),
                TStatus::Failed(e) => (e.of(t).to_string(), P.bad),
            };
            let room = ui.available_width() * 0.6;
            let g = ui::text_in(ui, &text, egui::FontId::proportional(12.0), c, room, 1);
            let cut = g.elided;
            let r = ui.add(egui::Label::new(g));
            if cut {
                r.on_hover_text(&text);
            }
            let k = lock(&x.skipped);
            if k.0 > 0 {
                ui.label(RichText::new(format!("{} {}", k.0, t.t("ssh.sftp.skipped"))).size(12.0).color(P.muted));
            }
            if !k.1.is_empty() {
                ui.label(RichText::new(t.t("ssh.sftp.unsafeSkipped").replace("{n}", &k.1.len().to_string())).size(12.0).color(P.warn)).on_hover_text(k.1.join("\n"));
            }
            if status == TStatus::Running {
                ui::bar(ui, if total > 0 { done as f32 / total as f32 } else { 0.0 }, ui::here(ui.ctx()).tint, 130.0);
            }
        });
        ui::icon(ui, if x.up { "Upload" } else { "Download" }, 14.0, P.muted);
        ui.add(egui::Label::new(x.name()).truncate());
    });
}
fn many(t: &I18n, n: usize) -> String {
    if n == 1 { t.tx("1 item", "1 item").into() } else { format!("{n} {}", t.t("ssh.sftp.items")) }
}
fn file_icon(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|x| x.1.to_lowercase()).as_deref().unwrap_or_default() {
        "zip" | "gz" | "tgz" | "xz" | "bz2" | "zst" | "7z" | "rar" | "tar" | "deb" | "rpm" => "FileArchive",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "bmp" | "avif" => "FileImage",
        "mp4" | "mkv" | "webm" | "mov" | "avi" => "Film",
        "mp3" | "flac" | "wav" | "ogg" | "m4a" => "Music",
        "sh" | "py" | "js" | "ts" | "tsx" | "rs" | "c" | "h" | "cpp" | "cs" | "go" | "php" | "rb" | "css" | "html" | "json" | "yml" | "yaml" | "toml" | "xml" | "conf" | "cfg" | "ini" | "sql" | "ps1" | "bat" => "FileCode",
        "txt" | "md" | "log" | "pdf" | "doc" | "docx" | "csv" => "FileText",
        _ => "File",
    }
}

/// Sends the copy back each time it is saved, unless the file changed on the server in between.
pub(super) fn watch(r: Arc<Remote>, path: String, file: PathBuf, mut known: Option<(u64, u32)>, wake: impl Fn() + Send + Sync + 'static) -> Watch {
    let state = Arc::new(Mutex::new(Outside { server: r, last: Ok(None), sent: local_stamp(&file), clash: false, again: false }));
    let (s, f, name) = (state.clone(), file.clone(), base(&path).to_string());
    let mut last = local_stamp(&f);
    let task = RT.spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let now = local_stamp(&f);
            let again = lock(&s).again;
            if now == last && !again || now.is_none() {
                continue;
            }
            // the program may still be writing
            tokio::time::sleep(Duration::from_millis(400)).await;
            if local_stamp(&f) != now {
                continue;
            }
            last = now;
            let (r, force) = {
                let mut s = lock(&s);
                let force = std::mem::take(&mut s.again) && s.clash;
                (s.server.clone(), force)
            };
            let there = r.stamp(&path).await;
            let clash = !force && there.as_ref().is_ok_and(|x| *x != known);
            let done = match there {
                Err(e) => Err(e),
                Ok(_) if clash => Err(say!("O arquivo mudou no servidor desde que foi aberto. Nada foi enviado.", "The file changed on the server since it was opened. Nothing was sent.")),
                Ok(_) => {
                    let t = Transfer::new(true, f.clone(), path.clone(), Policy::Overwrite);
                    r.run(&t).await;
                    let status = lock(&t.status).clone();
                    if let TStatus::Failed(e) = status {
                        Err(e)
                    } else {
                        // unknown counts as changed: the next save asks
                        known = r.stamp(&path).await.unwrap_or(None);
                        Ok(Some(chrono::Local::now().format("%H:%M:%S").to_string()))
                    }
                }
            };
            {
                let mut s = lock(&s);
                if done.is_ok() {
                    s.sent = now;
                }
                (s.last, s.clash) = (done, clash);
            }
            wake();
        }
    });
    Watch { name, file, state, task, _busy: Busy::new("arquivos do servidor abertos no app do Windows", "server files open in a Windows program") }
}

/// The nine boxes of rwx, tied to the digits.
fn chmod_boxes(ui: &mut Ui, t: &I18n, text: &mut String) {
    let Ok(mut m) = u32::from_str_radix(text, 8) else { return };
    let before = m;
    egui::Grid::new("chmod").num_columns(4).show(ui, |ui| {
        for (row, who) in ["ssh.sftp.owner", "ssh.sftp.groupPerm", "ssh.sftp.others"].into_iter().enumerate() {
            ui.label(t.t(who));
            for (bit, l) in [(4, t.tx("ler", "read")), (2, t.tx("gravar", "write")), (1, t.tx("executar", "execute"))] {
                let mask = bit << (6 - 3 * row);
                let mut on = m & mask != 0;
                if ui::check(ui, &mut on, l).changed() {
                    m ^= mask;
                }
            }
            ui.end_row();
        }
    });
    if m != before {
        *text = format!("{m:03o}");
    }
}

fn unsaved() -> Busy {
    Busy::new("texto não salvo no editor do SFTP", "unsaved text in the SFTP editor")
}

pub struct Editor {
    r: Arc<Remote>,
    path: String,
    /// As it is on the server, except `crlf`, which is what the next save writes.
    on_server: Option<Text>,
    crlf: bool,
    text: String,
    load: Job<Result<Text, Say>>,
    /// While it runs, and until its answer is seen, a failure keeps DarkHub asking before it closes.
    save: Job<(Result<Saved, Say>, Option<Busy>)>,
    /// What is being saved.
    sent: Option<(String, bool)>,
    /// There is text that no save has taken.
    busy: Option<Busy>,
    msg: Option<Result<Say, Say>>,
    conflict: Option<bool>,
    reload: bool,
    pub locked: bool,
    wrap: bool,
    find: Option<(String, String)>,
    cursor: (usize, usize),
    jump: Option<(usize, usize)>,
    goto: String,
}

impl Editor {
    /// Where the cursor is, and how the file is written.
    fn foot(&mut self, ui: &mut Ui, t: &I18n) {
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::left_to_right(Align::Center), |ui| {
            ui::at_right(ui, |ui| if let Some(x) = &mut self.on_server {
                let r = ui::combo("eol").selected_text(if x.crlf { "CRLF" } else { "LF" }).width(70.0).show_ui(ui, |ui| {
                    ui::choice(ui, &mut x.crlf, false, "LF");
                    ui::choice(ui, &mut x.crlf, true, "CRLF");
                });
                crate::named(&r.response, t.t("ssh.ed.eol"));
                ui.label(RichText::new(if x.latin1 { "Latin-1" } else if x.bom { "UTF-8 BOM" } else { "UTF-8" }).size(12.0).color(P.muted));
            });
            let e = crate::hinted(ui, TextEdit::singleline(&mut self.goto).desired_width(88.0), t.tx("ir à linha", "go to line")).on_hover_text(t.t("ssh.ed.goto"));
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::G)) {
                e.request_focus();
            }
            if e.lost_focus()
                && let Ok(n) = self.goto.trim().parse::<usize>()
            {
                let at = self.text.split_inclusive('\n').take(n.saturating_sub(1)).map(|l| l.chars().count()).sum();
                self.jump = Some((at, at));
                self.goto.clear();
            }
            ui.label(RichText::new(format!("{} {}, {} {}  ·  {} {}", t.t("ssh.ed.ln"), self.cursor.0, t.t("ssh.ed.col"), self.cursor.1, self.text.split('\n').count(), t.t("ssh.ed.lines"))).font(theme::mono(11.5)).color(P.muted));
        });
    }
    fn new(r: Arc<Remote>, path: String, ctx: &egui::Context) -> Self {
        let mut me = Self { r, path, on_server: None, crlf: false, text: String::new(), load: Job::default(), save: Job::default(), sent: None, busy: None, msg: None, conflict: None, reload: false, locked: false, wrap: false, find: None, cursor: (1, 1), jump: None, goto: String::new() };
        me.read(ctx);
        me
    }
    fn read(&mut self, ctx: &egui::Context) {
        let (r, p) = (self.r.clone(), self.path.clone());
        self.load.start(ctx, move || RT.block_on(r.read_text(&p)));
    }
    pub fn title(&self) -> String {
        format!("{}{}", if self.dirty() { "● " } else { "" }, self.path.rsplit('/').next().unwrap_or_default())
    }
    pub fn dirty(&self) -> bool {
        self.on_server.as_ref().is_some_and(|t| t.text != self.text || t.crlf != self.crlf)
    }
    pub fn link(&self) -> &Link {
        &self.r.link
    }
    /// Goes on with another connection to the same server.
    pub fn attach(&mut self, r: Arc<Remote>) {
        self.r = r;
        self.msg = None;
    }
    fn hold(&mut self) {
        let left = match &self.sent {
            Some((text, crlf)) if self.save.running() => *text != self.text || self.on_server.as_ref().is_some_and(|t| t.crlf != *crlf),
            _ => self.dirty(),
        };
        if left != self.busy.is_some() {
            self.busy = left.then(unsaved);
        }
    }
    fn write(&mut self, ctx: &egui::Context, force: bool) {
        let Some(t) = &self.on_server else { return };
        let (r, t) = (self.r.clone(), Text { text: self.text.clone(), ..t.clone() });
        self.msg = None;
        self.sent = Some((t.text.clone(), t.crlf));
        let busy = unsaved();
        self.save.start(ctx, move || {
            let r = RT.block_on(r.save_text(&t, force));
            let left = (!matches!(r, Ok(Saved::Ok(_)))).then_some(busy);
            (r, left)
        });
    }

    pub fn show(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        match self.load.poll() {
            Some(Ok(Ok(x))) => {
                self.text = x.text.clone();
                self.locked = x.binary;
                self.crlf = x.crlf;
                self.on_server = Some(x);
            }
            Some(Ok(Err(e))) => self.msg = Some(Err(e)),
            Some(Err(())) => self.msg = Some(Err(say!("A leitura parou.", "Reading stopped."))),
            None => {}
        }
        match self.save.poll() {
            Some(Ok((Ok(Saved::Ok(x)), _))) => {
                let h = chrono::Local::now().format("%H:%M:%S");
                self.msg = Some(Ok(say!("Salvo às {}.", "Saved at {}.", h)));
                self.crlf = x.crlf;
                // the line ending may have been changed again meanwhile
                let crlf = self.on_server.as_ref().map_or(x.crlf, |t| t.crlf);
                self.on_server = Some(Text { crlf, ..x });
            }
            Some(Ok((Ok(Saved::Changed), _))) => self.conflict = Some(false),
            Some(Ok((Ok(Saved::Deleted), _))) => self.conflict = Some(true),
            Some(Ok((Err(e), _))) => self.msg = Some(Err(e)),
            Some(Err(())) => self.msg = Some(Err(say!("A gravação parou.", "Saving stopped."))),
            None => {}
        }
        if self.load.running() {
            ui.horizontal(|ui| (ui::spinner(ui), ui.label(&self.path)));
            return;
        }
        let (dirty, busy) = (self.dirty(), self.save.running());
        let ready = self.on_server.is_some();
        let save_key = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S));
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            self.find.get_or_insert_default();
        }
        ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::left_to_right(Align::Center), |ui| {
            ui::at_right(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if ui::go(ui, "Save", t.t("ssh.save"), ready && dirty && !busy && !self.locked).clicked() || save_key && dirty && !busy && !self.locked {
                    self.write(&ctx, false);
                }
                if ui::icon_button(ui, "RefreshCw", t.t("ssh.ed.reload")).clicked() && !busy {
                    if dirty { self.reload = true } else { self.read(&ctx) }
                }
                if bits::toggle(ui, self.find.is_some(), "Search", t.t("ssh.ed.find")).clicked() && ready {
                    self.find = if self.find.is_some() { None } else { Some(Default::default()) };
                }
                if bits::toggle(ui, self.wrap, "PanelLeft", t.t("ssh.ed.wrap")).clicked() {
                    self.wrap = !self.wrap;
                }
                if bits::toggle(ui, self.locked, if self.locked { "Lock" } else { "Unlock" }, t.t("ssh.ed.lock")).clicked() {
                    self.locked = !self.locked;
                }
                if busy {
                    ui::spinner(ui);
                }
            });
            ui::icon(ui, "FileText", 16.0, ui::here(&ctx).tint);
            ui.label(RichText::new(base(&self.path)).font(theme::semibold(14.0)).color(P.strong));
            if dirty {
                ui::badge(ui, t.t("ssh.ed.unsaved"), P.warn);
            }
            ui.add(egui::Label::new(RichText::new(parent(&self.path)).font(theme::mono(11.5)).color(P.muted)).truncate());
        });
        if self.link().closed() {
            ui::notice(ui, P.bad, t.tx("A conexão caiu. O texto continua aqui: conecte de novo no terminal deste servidor, abra o SFTP dele e salve.", "The connection dropped. The text is still here: connect again in this server's terminal, open its SFTP and save."));
        }
        match &self.msg {
            Some(Ok(m)) => ui::notice(ui, P.ok, m.of(t)),
            Some(Err(m)) => ui::notice(ui, P.bad, m.of(t)),
            None => {}
        }
        if self.on_server.as_ref().is_some_and(|x| x.binary) {
            ui::notice(ui, P.warn, t.t("ssh.ed.binary"));
        }
        if let Some((mut q, mut with)) = self.find.take() {
            let mut keep = true;
            ui.horizontal(|ui| {
                let e = crate::hinted(ui, egui::TextEdit::singleline(&mut q).desired_width(180.0), t.tx("Buscar", "Find"));
                let next = ui::button(ui, t.tx("Próximo", "Next"), !q.is_empty()).clicked() || e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                crate::hinted(ui, egui::TextEdit::singleline(&mut with).desired_width(180.0), t.t("ssh.sftp.replace"));
                let n = if q.is_empty() { 0 } else { self.text.matches(q.as_str()).count() };
                if ui::button(ui, &t.tx("Substituir todos ({n})", "Replace all ({n})").replace("{n}", &n.to_string()), n > 0 && !self.locked).clicked() {
                    self.text = self.text.replace(&q, &with);
                }
                if next && n > 0 {
                    let from = self.jump_from();
                    let b = self.text.char_indices().nth(from).map_or(self.text.len(), |x| x.0);
                    let at = self.text[b..].find(&q).map(|i| i + b).or(self.text.find(&q)).expect("counted above");
                    let c = self.text[..at].chars().count();
                    self.jump = Some((c, c + q.chars().count()));
                }
                keep = !ui::small(ui, t.t("ssh.close")).clicked();
            });
            self.find = keep.then_some((q, with));
        }
        if ready {
            let h = (ui.clip_rect().bottom() - ui.cursor().top() - 68.0).max(300.0);
            let font = theme::mono(13.0);
            let out = egui::ScrollArea::both().id_salt("editor").max_height(h).auto_shrink([false, false]).show(ui, |ui| {
                // shortcut: egui lays the whole text out on each change; past a few MB typing gets slow, then use a rope editor
                let e = egui::TextEdit::multiline(&mut self.text).id_salt(&self.path).font(font).code_editor().interactive(!self.locked).desired_width(if self.wrap { ui.available_width() } else { f32::INFINITY }).min_size(vec2(0.0, h - 4.0));
                let mut o = e.show(ui);
                if let Some((a, b)) = self.jump.take() {
                    let r = egui::text::CCursorRange::two(egui::text::CCursor::new(a), egui::text::CCursor::new(b));
                    o.state.cursor.set_char_range(Some(r));
                    o.state.clone().store(ui.ctx(), o.response.id);
                    o.response.request_focus();
                    ui.scroll_to_rect(o.galley.pos_from_cursor(egui::text::CCursor::new(a)).translate(o.galley_pos.to_vec2()), Some(egui::Align::Center));
                }
                o.cursor_range
            });
            if let Some(c) = out.inner {
                let n = c.primary.index;
                let before: String = self.text.chars().take(usize::from(n)).collect();
                self.cursor = (before.matches('\n').count() + 1, before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1);
            }
            self.foot(ui, t);
        }
        if self.reload {
            match ui::confirm(&ctx, t, "ed-reload", t.t("ssh.ed.reload"), t.t("ssh.ed.confirmReload"), t.t("ssh.ed.discardReload")) {
                Some(yes) => {
                    self.reload = false;
                    if yes {
                        self.read(&ctx);
                    }
                }
                None => {}
            }
        }
        if let Some(gone) = self.conflict {
            let mut pick = 0;
            let m = ui::modal(&ctx, egui::Id::unique("ed-conflict")).show(&ctx, |ui| {
                ui.set_width(460.0);
                ui::section(ui, t.t(if gone { "ssh.ed.deletedTitle" } else { "ssh.ed.conflictTitle" }));
                ui.label(t.t(if gone { "ssh.ed.deletedText" } else { "ssh.ed.conflictText" }));
                ui.horizontal(|ui| {
                    if ui::danger(ui, t.t(if gone { "ssh.ed.recreate" } else { "ssh.ed.overwrite" }), true).clicked() {
                        pick = 1;
                    }
                    if !gone && ui::button(ui, t.t("ssh.ed.discardReload"), true).clicked() {
                        pick = 2;
                    }
                    if ui::button(ui, t.t("ssh.cancel"), true).clicked() {
                        pick = 3;
                    }
                });
            });
            if pick > 0 || m.should_close() {
                self.conflict = None;
            }
            match pick {
                1 => self.write(&ctx, true),
                2 => self.read(&ctx),
                _ => {}
            }
        }
        self.hold();
    }
    /// Character where the search goes on: after the cursor.
    fn jump_from(&self) -> usize {
        let line: usize = self.text.split_inclusive('\n').take(self.cursor.0 - 1).map(|l| l.chars().count()).sum();
        line + self.cursor.1 - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_filter_hides_is_not_selected() {
        let d = std::env::temp_dir().join(format!("dh-sel-{}", std::process::id()));
        let env = Env { store: Arc::new(super::super::vault::Store::open(d.join("vault.json"))), asks: Default::default(), wake: Arc::new(|| {}), logs: d.join("logs"), interactive: false };
        let mut f = Files::new(env, Host { hostname: "127.0.0.1".into(), port: 1, ..Default::default() }, None, &egui::Context::default());
        let e = |n: &str| Entry { name: n.into(), ..Default::default() };
        f.side[REMOTE].list = Arc::new(vec![e(".env"), e("Notas.txt"), e("site.conf")]);
        f.side[REMOTE].sel = [".env", "Notas.txt", "site.conf"].map(String::from).into();
        f.hidden_files = true;
        f.side[REMOTE].filter = "NOT".into();
        f.only_seen(REMOTE);
        assert_eq!(f.side[REMOTE].sel, ["Notas.txt".to_string()].into());
        f.side[REMOTE].filter.clear();
        f.side[REMOTE].sel = [".env", "site.conf"].map(String::from).into();
        f.hidden_files = false;
        f.only_seen(REMOTE);
        assert!(matches!(f.delete_form(REMOTE), Form::Delete(true, _, l, false) if l == ["site.conf"]));
    }
}
