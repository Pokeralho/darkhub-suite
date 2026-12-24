//! The SFTP tab (this PC on one side, the server on the other) and the text editor.
use super::conn::{Link, RT};
use super::sftp::*;
use crate::{Say, lock, say};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{proc::Busy, sys};
use eframe::egui::{self, Color32, Key, Modifiers, RichText, Sense, Ui, vec2};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Side {
    path: String,
    typed: String,
    list: Vec<Entry>,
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
/// Items to send, with both folders as they were when it was asked.
struct Batch {
    up: bool,
    names: Vec<String>,
    local: String,
    remote: String,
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
    pub title: String,
    link: Arc<Link>,
    pub remote: Option<Arc<Remote>>,
    opening: Job<Result<Remote, RootError>>,
    side: [Side; 2],
    pub hidden_files: bool,
    transfers: Vec<Arc<Transfer>>,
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
    pub fn new(link: Arc<Link>, ctx: &egui::Context) -> Self {
        let home = std::env::var("USERPROFILE").unwrap_or_default();
        let mut me = Self {
            title: format!("SFTP {}", link.host.label),
            link,
            remote: None,
            opening: Job::default(),
            side: [Side { path: home, ..Default::default() }, Side::default()],
            hidden_files: false,
            transfers: vec![],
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
    pub fn busy(&self) -> bool {
        self.transfers.iter().any(|t| !t.finished())
    }
    /// Files open in Windows programs, which stop going to the server when this closes.
    pub fn watching(&self) -> bool {
        !self.watches.is_empty() || self.watch_job.running()
    }
    /// The server, while the connection is up and leads to the same account.
    pub fn alive(&self, like: &Link) -> Option<Arc<Remote>> {
        let (a, b) = (&self.link.host, &like.host);
        self.remote.clone().filter(|_| !self.link.closed() && (&a.hostname, a.port, &a.username) == (&b.hostname, b.port, &b.username))
    }
    fn open(&mut self, ctx: &egui::Context, root: bool, pw: Option<String>) {
        let l = self.link.clone();
        self.opening.start(ctx, move || RT.block_on(async { if root { Remote::open_root(l, pw).await } else { Remote::open(l).await.map_err(RootError::Other) } }));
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
                self.remote = Some(Arc::new(r));
                self.msg = None;
                self.go(ctx, REMOTE, first.then_some(home));
            }
            Some(Ok(Err(RootError::Password(wrong)))) => self.form = Some(Form::Sudo(String::new(), wrong)),
            Some(Ok(Err(RootError::Other(e)))) => self.msg = Some(Err(e)),
            Some(Err(())) => self.msg = Some(Err(died())),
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
                        s.list = l;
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
        s.list.sort_by(|a, b| {
            let o = match by {
                1 => a.size.cmp(&b.size),
                2 => a.mtime.cmp(&b.mtime),
                _ => std::cmp::Ordering::Equal,
            };
            let o = o.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            b.dir.cmp(&a.dir).then(if down { o.reverse() } else { o })
        });
    }

    /// Sends the chosen items to the other side, asking first about the ones that exist there.
    fn transfer(&mut self, ctx: &egui::Context, from: usize, names: Vec<String>) {
        let up = from == LOCAL;
        let b = Batch { up, names, local: self.side[LOCAL].path.clone(), remote: self.side[REMOTE].path.clone() };
        if b.names.is_empty() || b.local.is_empty() || b.remote.is_empty() {
            return;
        }
        let Some(r) = self.remote.clone() else { return };
        if let Some(bad) = b.names.iter().find(|n| !up && !local_name(n)) {
            self.msg = Some(Err(say!("Não baixado: \"{}\" não é um nome de arquivo válido no Windows.", "Not downloaded: \"{}\" is not a valid file name on Windows.", bad)));
            return;
        }
        let mut low = BTreeSet::new();
        if let Some(twin) = b.names.iter().find(|n| !up && !low.insert(n.to_lowercase())) {
            self.msg = Some(Err(say!("Não baixado: há dois itens \"{}\" que só mudam em maiúsculas, e no Windows seriam o mesmo. Baixe um de cada vez, em pastas diferentes.", "Not downloaded: there are two items \"{}\" that differ only in case, and on Windows they would be the same. Download one at a time, to different folders.", twin)));
            return;
        }
        self.msg = None;
        self.check.start(ctx, move || {
            let mut hit = vec![];
            for n in &b.names {
                let there = if up { RT.block_on(r.exists(&join(&b.remote, n)))? } else { Path::new(&b.local).join(n).symlink_metadata().is_ok() };
                if there {
                    hit.push(n.clone());
                }
            }
            Ok((hit, b))
        });
    }
    fn queue(&mut self, ctx: &egui::Context, b: Batch, policy: Policy) {
        let Some(r) = self.remote.clone() else { return };
        for n in &b.names {
            let t = Transfer::new(b.up, Path::new(&b.local).join(n), join(&b.remote, n), policy);
            self.transfers.push(t.clone());
            let (r, turn, ctx) = (r.clone(), self.turn.clone(), ctx.clone());
            let busy = Busy::new("transferências de arquivos por SFTP", "SFTP file transfers");
            // one at a time, in order: the mutex is fair
            RT.spawn(async move {
                let _busy = busy;
                let _turn = turn.lock().await;
                r.run(&t).await;
                ctx.request_repaint();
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
            let opened = got.and_then(|known| if sys::open_path(&file) { Ok(known) } else { Err(say!("O Windows não abriu {}.", "Windows did not open {}.", name)) });
            let known = opened.inspect_err(|_| _ = std::fs::remove_dir_all(&dir))?;
            Ok(watch(r, path, file, known, move || ctx2.request_repaint()))
        });
    }

    pub fn show(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        self.forms(&ctx, t);
        let root = self.remote.as_ref().is_some_and(|r| r.root);
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{}@{}", self.link.host.username, self.link.host.hostname)).color(P.muted));
            dh_core::ui::check(ui, &mut self.hidden_files, t.t("ssh.sftp.showHidden"));
            let idle = !self.opening.running() && !self.busy();
            if root {
                if ui::button(ui, t.t("ssh.root.leave"), idle).clicked() {
                    self.open(&ctx, false, None);
                }
            } else if ui::button(ui, t.t("ssh.root.start"), idle && self.remote.is_some()).on_hover_text(t.t("ssh.root.help")).clicked() {
                self.open(&ctx, true, None);
            }
            if self.opening.running() || self.act.running() || self.check.running() || self.watch_job.running() {
                dh_core::ui::spinner(ui);
            }
        });
        if root {
            ui::notice(ui, P.warn, t.t("ssh.root.banner"));
        }
        if self.link.closed() {
            ui::notice(ui, P.bad, t.tx("A conexão caiu. Conecte de novo no terminal deste servidor e use o botão SFTP dele.", "The connection dropped. Connect again in this server's terminal and use its SFTP button."));
        }
        if let Some(m) = &self.msg {
            match m {
                Ok(s) => ui::notice(ui, P.ok, s.of(t)),
                Err(s) => ui::notice(ui, P.bad, s.of(t)),
            }
        }
        let w = (ui.available_width() - 12.0) / 2.0;
        ui.horizontal_top(|ui| {
            for i in [LOCAL, REMOTE] {
                ui.allocate_ui(vec2(w, 460.0), |ui| ui.vertical(|ui| self.pane(ui, t, i)));
            }
        });
        for i in (0..self.watches.len()).rev() {
            let w = &self.watches[i];
            let (stop, again) = ui
                .horizontal(|ui| {
                    ui::icon(ui, "Eye", 14.0, P.muted);
                    ui.label(&w.name).on_hover_text(t.t("ssh.sftp.watching"));
                    let s = lock(&w.state);
                    match &s.last {
                        Ok(None) => ui.label(RichText::new(t.t("ssh.sftp.wWatching")).color(P.muted)),
                        Ok(Some(h)) => ui.label(RichText::new(t.t("ssh.sftp.wUploaded").replace("{t}", h)).color(P.ok)),
                        Err(e) => ui.label(RichText::new(e.of(t)).color(P.bad)),
                    };
                    let again = s.last.is_err() && dh_core::ui::small(ui, if s.clash { t.tx("Enviar mesmo assim", "Send anyway") } else { t.tx("Enviar de novo", "Send again") }).clicked();
                    (dh_core::ui::small(ui, t.t("ssh.sftp.stopWatch")).clicked(), again)
                })
                .inner;
            lock(&w.state).again |= again;
            if stop {
                if let Some(f) = w.unsent() {
                    self.msg = Some(Err(say!("As últimas mudanças não foram para o servidor. A cópia ficou em {}.", "The last changes did not go to the server. The copy stayed in {}.", f.display())));
                }
                self.watches.remove(i);
            }
        }
        self.show_transfers(ui, t);
    }

    fn pane(&mut self, ui: &mut Ui, t: &I18n, i: usize) {
        let ctx = ui.ctx().clone();
        ui.set_width(ui.available_width());
        ui.push_id(i, |ui| {
            let mut to = None;
            ui.horizontal(|ui| {
                ui::section(ui, if i == LOCAL { t.tx("Este PC", "This PC") } else { t.tx("Servidor", "Server") });
                if dh_core::ui::icon_button(ui, "ChevronUp", t.t("ssh.sftp.up")).clicked() {
                    to = Some(self.up(i));
                }
                if dh_core::ui::icon_button(ui, "RefreshCw", t.t("ssh.sftp.refresh")).clicked() {
                    to = Some(self.side[i].path.clone());
                }
                if dh_core::ui::icon_button(ui, "Home", t.t("ssh.sftp.home")).clicked() {
                    to = Some(if i == LOCAL { std::env::var("USERPROFILE").unwrap_or_default() } else { self.remote.as_ref().map(|r| r.home.clone()).unwrap_or_default() });
                }
                ui.menu_button(t.tx("Novo", "New"), |ui| {
                    for (k, l) in [(Kind::Folder, "ssh.sftp.mkdir"), (Kind::File, "ssh.sftp.newFile"), (Kind::Link, "ssh.sftp.symlink")] {
                        if (k != Kind::Link || i == REMOTE) && ui.button(t.t(l)).clicked() {
                            self.form = Some(self.text_form(k, "", String::new(), i));
                        }
                    }
                });
                if self.side[i].job.running() {
                    dh_core::ui::spinner(ui);
                }
            });
            let e = ui.add(egui::TextEdit::singleline(&mut self.side[i].typed).font(theme::mono(12.0)).desired_width(f32::INFINITY));
            e.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, t.t("ssh.sftp.path")));
            if e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                to = Some(self.side[i].typed.trim().to_string());
            }
            ui.horizontal(|ui| {
                crate::hinted(ui, egui::TextEdit::singleline(&mut self.side[i].filter).desired_width(150.0), t.t("ssh.snip.filter"));
                let n = self.side[i].sel.len();
                let b = if i == LOCAL { t.t("ssh.sftp.uploadSel") } else { t.t("ssh.sftp.downloadSel") };
                if ui::button(ui, b, n > 0 && self.remote.is_some() && !self.check.running()).clicked() {
                    let l = self.side[i].sel.iter().cloned().collect();
                    self.transfer(&ctx, i, l);
                }
                if n > 0 {
                    ui.label(RichText::new(format!("{n} {}", t.t("ssh.sftp.selected"))).color(P.muted));
                }
            });
            // header
            let w = ui.available_width();
            let cols = [w - 190.0, 80.0, 110.0];
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (k, l) in [(0, "ssh.sftp.name"), (1, "ssh.sftp.size"), (2, "ssh.sftp.modified")] {
                    let (by, down) = self.side[i].sort;
                    let mark = if by != k { "" } else if down { " ▾" } else { " ▴" };
                    let layout = egui::Layout::left_to_right(egui::Align::Center);
                    let b = egui::Label::new(RichText::new(format!("{}{mark}", t.t(l))).size(12.0).color(P.muted)).sense(Sense::click());
                    if ui.allocate_ui_with_layout(vec2(cols[k as usize], 18.0), layout, |ui| (ui.set_min_width(cols[k as usize]), ui.add_space(if k == 0 { 24.0 } else { 0.0 }), ui.add(b).clicked()).2).inner {
                        self.side[i].sort = (k, by == k && !down);
                        self.sort(i);
                    }
                }
            });
            let q = self.side[i].filter.to_lowercase();
            if self.side[i].list.len() > MAX_LIST {
                ui.label(RichText::new(t.tx("Pasta grande demais: a lista mostra só parte dos itens.", "Folder too large: the list shows only part of the items.")).color(P.warn));
            }
            let show: Vec<Entry> = self.side[i].list.iter().filter(|e| (self.hidden_files || !e.name.starts_with('.')) && (q.is_empty() || e.name.to_lowercase().contains(&q))).cloned().collect();
            if show.is_empty() && !self.side[i].job.running() {
                ui::help(ui, t.t(if q.is_empty() { "ssh.sftp.emptyDir" } else { "ssh.sftp.noResult" }));
            }
            let mut open = None;
            egui::ScrollArea::vertical().max_height(340.0).auto_shrink([false, false]).show_rows(ui, 22.0, show.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for e in &show[range] {
                    let on = self.side[i].sel.contains(&e.name);
                    let (rect, r) = ui.allocate_exact_size(vec2(w, 22.0), Sense::click());
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Row, true, on, &e.name));
                    let p = ui.painter_at(rect);
                    if on || r.hovered() || r.has_focus() {
                        p.rect_filled(rect, 4.0, if on { P.raised } else { P.card });
                    }
                    ui::icon_at(ui, if e.dir { "FolderOpen" } else if e.link { "Link" } else { "FileText" }, rect.left_center() + vec2(10.0, 0.0), 14.0, if e.dir { P.corona } else { P.muted });
                    let text = |x: f32, w: f32, s: String, c: Color32| {
                        let mut j = egui::text::LayoutJob::simple_singleline(s, egui::FontId::proportional(12.5), c);
                        j.wrap = egui::text::TextWrapping::truncate_at_width(w);
                        let g = p.layout_job(j);
                        p.galley(egui::pos2(rect.left() + x, rect.center().y - g.size().y / 2.0), g, c);
                    };
                    text(24.0, cols[0] - 30.0, e.name.clone(), P.text);
                    text(cols[0], cols[1], if e.dir { String::new() } else { t.bytes(e.size as f64) }, P.muted);
                    let d = chrono::DateTime::from_timestamp(e.mtime, 0).filter(|_| e.mtime > 0).map(|d| d.with_timezone(&chrono::Local).format("%d/%m/%y %H:%M").to_string());
                    text(cols[0] + cols[1], cols[2], d.unwrap_or("--".into()), P.muted);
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
                            if !m.ctrl {
                                s.sel.clear();
                            }
                            if !s.sel.remove(&e.name) {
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
            if let Some(e) = open {
                if e.dir {
                    to = Some(self.full(i, &e.name));
                } else if i == REMOTE {
                    self.edit = Some(self.full(i, &e.name));
                } else {
                    self.transfer(&ctx, i, vec![e.name]);
                }
            }
            // keys of the side used last, when nobody is typing
            if self.active == i && self.form.is_none() && !ctx.text_edit_focused() {
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Backspace)) {
                    to = Some(self.up(i));
                }
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5)) {
                    to = Some(self.side[i].path.clone());
                }
                if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
                    self.side[i].sel = show.iter().map(|e| e.name.clone()).collect();
                }
            }
            if let Some(p) = to {
                self.msg = None;
                self.go(&ctx, i, Some(p));
            }
        });
    }

    fn menu(&mut self, ui: &mut Ui, t: &I18n, i: usize, e: &Entry) {
        let ctx = ui.ctx().clone();
        let remote = i == REMOTE;
        let full = self.full(i, &e.name);
        if ui.button(t.t(if remote { "ssh.sftp.download" } else { "ssh.sftp.upload" })).clicked() {
            self.transfer(&ctx, i, self.side[i].sel.iter().cloned().collect());
        }
        if remote && !e.dir {
            if ui.button(t.t("ssh.sftp.edit")).clicked() {
                self.edit = Some(full.clone());
            }
            if ui.button(t.t("ssh.sftp.editExternal")).clicked() {
                self.external(&ctx, full.clone());
            }
        }
        if ui.button(t.t("ssh.sftp.renameF2")).clicked() {
            self.form = Some(self.text_form(Kind::Rename, &e.name, e.name.clone(), i));
        }
        if remote {
            if ui.button(t.t("ssh.sftp.duplicate")).on_hover_text(t.t("ssh.sftp.copyHelp")).clicked() {
                self.form = Some(self.text_form(Kind::Duplicate, &e.name, format!("{} (2)", e.name), i));
            }
            if ui.button(t.t("ssh.sftp.perms")).clicked() {
                self.form = Some(self.text_form(Kind::Chmod, &e.name, e.mode.map(|m| format!("{:o}", m & 0o7777)).unwrap_or_default(), i));
            }
            ui.label(RichText::new(format!("{} {}", t.t("ssh.sftp.owner"), e.owner)).size(12.0).color(P.muted));
        }
        if remote && e.dir && ui.button(t.t("ssh.sftp.calcSize")).clicked() {
            let (p, n) = (full.clone(), e.name.clone());
            self.run(&ctx, true, move |r| {
                let Some(r) = r else { return Ok(None) };
                let (f, b) = RT.block_on(r.measure(&p))?;
                let mb = b as f64 / 1048576.0;
                Ok(Some(say!("{}: {} arquivos, {:.1} MB", "{}: {} files, {:.1} MB", n, f, mb)))
            });
        }
        if ui.button(t.t("ssh.sftp.copyPath")).clicked() {
            ctx.copy_text(full);
        }
        ui.separator();
        if ui.button(RichText::new(t.t("ssh.delete")).color(P.bad)).clicked() {
            self.form = Some(self.delete_form(i));
        }
    }

    fn forms(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some(form) = self.form.take() else { return };
        match form {
            Form::Text(kind, of, mut text, remote, dir) => {
                let title = t.t(match kind {
                    Kind::Folder => "ssh.sftp.mkdir",
                    Kind::File => "ssh.sftp.newFile",
                    Kind::Link => "ssh.sftp.symlink",
                    Kind::Rename => "ssh.sftp.rename",
                    Kind::Duplicate => "ssh.sftp.duplicate",
                    Kind::Chmod => "ssh.sftp.perms",
                });
                let label = match kind {
                    Kind::Link => t.tx("Nome do link = caminho de destino (ex.: atual = /srv/v2)", "Link name = target path (e.g. current = /srv/v2)"),
                    Kind::Chmod => t.tx("Permissões em números, como 644 ou 755", "Permissions as numbers, like 644 or 755"),
                    _ => t.t("ssh.sftp.name"),
                };
                let mut done = false;
                let m = ui::modal(ctx, egui::Id::unique("sftp-text")).show(ctx, |ui| {
                    ui.set_width(380.0);
                    ui::section(ui, title);
                    let l = ui.label(label);
                    let e = ui.add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY)).labelled_by(l.id);
                    if kind == Kind::Chmod {
                        chmod_boxes(ui, t, &mut text);
                    } else if !e.lost_focus() && ui.memory(|m| m.focused().is_none()) {
                        e.request_focus();
                    }
                    let enter = e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        done = ui::primary(ui, t.t("ssh.done"), !text.trim().is_empty()).clicked() || enter;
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
                        if to.symlink_metadata().is_ok() {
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
                    ui::section(ui, &t.tx("{n} itens já existem no destino", "{n} items already exist at the destination").replace("{n}", &hit.len().to_string()));
                    ui.label(hit.iter().take(8).cloned().collect::<Vec<_>>().join(", ") + if hit.len() > 8 { ", ..." } else { "" });
                    ui.label(t.tx("Pastas são mescladas. Escolha o que fazer com os arquivos de mesmo nome. Substituir apaga a versão que está no destino.", "Folders are merged. Choose what to do with files of the same name. Replacing erases the version at the destination."));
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
            Form::Sudo(mut pw, wrong) => match password(ctx, t, t.t("ssh.root.askTitle"), t.t(if wrong { "ssh.root.wrongAsk" } else { "ssh.root.askText" }), &mut pw) {
                Some(true) => self.open(ctx, true, Some(pw)),
                Some(false) => {}
                None => self.form = Some(Form::Sudo(pw, wrong)),
            },
        }
    }

    fn show_transfers(&mut self, ui: &mut Ui, t: &I18n) {
        if self.transfers.is_empty() {
            return;
        }
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::section(ui, t.t("ssh.sftp.queue"));
                if dh_core::ui::small(ui, t.t("ssh.sftp.clear")).clicked() {
                    self.transfers.retain(|t| !t.finished());
                    self.finished = 0;
                }
            });
            for x in self.transfers.iter().rev().take(50) {
                let (done, total) = (x.done.load(Relaxed), x.total.load(Relaxed));
                let status = lock(&x.status).clone();
                ui.horizontal(|ui| {
                    ui::icon(ui, if x.up { "Upload" } else { "Download" }, 14.0, P.muted);
                    ui.add_sized([220.0, 18.0], egui::Label::new(x.name()).truncate());
                    match &status {
                        TStatus::Waiting => _ = ui.label(RichText::new(t.tx("na fila", "waiting")).color(P.muted)),
                        TStatus::Running => {
                            ui::bar(ui, if total > 0 { done as f32 / total as f32 } else { 0.0 }, P.corona, 140.0);
                            let mut s = lock(&x.speed);
                            let now = Instant::now();
                            let (at, from, rate) = s.unwrap_or((now, done, 0.0));
                            let dt = (now - at).as_secs_f64();
                            let rate = if dt >= 1.0 { (done - from) as f64 / dt } else { rate };
                            *s = Some(if dt >= 1.0 || s.is_none() { (now, done, rate) } else { (at, from, rate) });
                            ui.label(RichText::new(format!("{} / {}  {}/s", t.bytes(done as f64), t.bytes(total as f64), t.bytes(rate))).color(P.muted));
                        }
                        TStatus::Done => _ = ui.label(RichText::new(t.bytes(done as f64)).color(P.ok)),
                        TStatus::Cancelled => _ = ui.label(RichText::new(t.t("ssh.sftp.cancelled")).color(P.warn)),
                        TStatus::Failed(e) => _ = ui.label(RichText::new(e.of(t)).color(P.bad)),
                    }
                    let k = lock(&x.skipped);
                    if k.0 > 0 {
                        ui.label(RichText::new(format!("{} {}", k.0, t.t("ssh.sftp.skipped"))).color(P.muted));
                    }
                    if !k.1.is_empty() {
                        ui.label(RichText::new(t.t("ssh.sftp.unsafeSkipped").replace("{n}", &k.1.len().to_string())).color(P.warn)).on_hover_text(k.1.join("\n"));
                    }
                    if !x.finished() && dh_core::ui::small(ui, t.t("ssh.cancel")).clicked() {
                        x.cancel.store(true, Relaxed);
                    }
                });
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

/// Sends the copy back each time it is saved, unless the file changed on the server in between.
pub(super) fn watch(r: Arc<Remote>, path: String, file: PathBuf, mut known: Option<(u64, u32)>, wake: impl Fn() + Send + Sync + 'static) -> Watch {
    let state = Arc::new(Mutex::new(Outside { last: Ok(None), sent: local_stamp(&file), clash: false, again: false }));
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
            let force = {
                let mut s = lock(&s);
                std::mem::take(&mut s.again) && s.clash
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
                if dh_core::ui::check(ui, &mut on, l).changed() {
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

/// Asks for a password. `Some(true)`: use it.
pub fn password(ctx: &egui::Context, t: &I18n, title: &str, text: &str, pw: &mut String) -> Option<bool> {
    let m = ui::modal(ctx, egui::Id::unique("ssh-password")).show(ctx, |ui| {
        ui.set_width(400.0);
        ui::section(ui, title);
        ui.label(text);
        let e = ui.add(egui::TextEdit::singleline(pw).password(true).desired_width(f32::INFINITY));
        e.widget_info(|| egui::WidgetInfo::labeled(egui::Role::PasswordInput, true, t.t("ssh.key.password")));
        let enter = e.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if ui.memory(|m| m.focused().is_none()) && !enter {
            e.request_focus();
        }
        ui.horizontal(|ui| (ui::primary(ui, t.t("ssh.next"), !pw.is_empty()).clicked() || enter && !pw.is_empty(), ui::button(ui, t.t("ssh.cancel"), true).clicked())).inner
    });
    if m.inner.0 { Some(true) } else { (m.inner.1 || m.should_close()).then_some(false) }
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
            ui.horizontal(|ui| (dh_core::ui::spinner(ui), ui.label(&self.path)));
            return;
        }
        let (dirty, busy) = (self.dirty(), self.save.running());
        let ready = self.on_server.is_some();
        let save_key = ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S));
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            self.find.get_or_insert_default();
        }
        ui.horizontal_wrapped(|ui| {
            if ui::primary(ui, t.t("ssh.save"), ready && dirty && !busy && !self.locked).clicked() || save_key && dirty && !busy && !self.locked {
                self.write(&ctx, false);
            }
            if ui::button(ui, t.t("ssh.ed.reload"), !busy).clicked() {
                if dirty { self.reload = true } else { self.read(&ctx) }
            }
            if ui::button(ui, t.t("ssh.ed.find"), ready).clicked() {
                self.find = if self.find.is_some() { None } else { Some(Default::default()) };
            }
            dh_core::ui::check(ui, &mut self.wrap, t.t("ssh.ed.wrap"));
            dh_core::ui::check(ui, &mut self.locked, t.t("ssh.ed.lock"));
            if let Some(x) = &mut self.on_server {
                let r = dh_core::ui::combo("eol").selected_text(if x.crlf { "CRLF" } else { "LF" }).width(70.0).show_ui(ui, |ui| {
                    dh_core::ui::choice(ui, &mut x.crlf, false, "LF");
                    dh_core::ui::choice(ui, &mut x.crlf, true, "CRLF");
                });
                crate::named(&r.response, t.tx("Fim de linha", "Line ending"));
                ui.label(RichText::new(if x.latin1 { "Latin-1" } else if x.bom { "UTF-8 BOM" } else { "UTF-8" }).color(P.muted));
            }
            let e = crate::hinted(ui, egui::TextEdit::singleline(&mut self.goto).desired_width(50.0), t.tx("linha", "line")).on_hover_text(t.t("ssh.ed.goto"));
            if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::G)) {
                e.request_focus();
            }
            if e.lost_focus()
                && let Ok(n) = self.goto.trim().parse::<usize>()
            {
                let at = self.text.split_inclusive('\n').take(n.saturating_sub(1)).map(|l| l.chars().count()).sum();
                self.jump = Some((at, at));
                self.goto.clear();
            }
            if busy {
                dh_core::ui::spinner(ui);
            }
        });
        ui.label(RichText::new(format!("{}   {} {}, {} {}   {} {}", self.path, t.t("ssh.ed.ln"), self.cursor.0, t.t("ssh.ed.col"), self.cursor.1, self.text.split('\n').count(), t.t("ssh.ed.lines"))).font(theme::mono(11.5)).color(P.muted));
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
                keep = !dh_core::ui::small(ui, t.t("ssh.close")).clicked();
            });
            self.find = keep.then_some((q, with));
        }
        if ready {
            let h = (ui.clip_rect().bottom() - ui.cursor().top() - 30.0).max(320.0);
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
