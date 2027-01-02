//! Save backup: every game with its art and its last copy, one click to keep another, and a page for the copies of each game.
use crate::fsx::{self, Fail, Res};
use crate::game_page::{ago, beside, files, jump, low, stage, upper, words};
use crate::library;
use crate::saves::{self, Custom, Done, Match, Row, Settings};
use crate::say::{Say, fill, settle};
use crate::{art, covers};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job, Metric};
use dh_core::work::{Out, Stream};
use dh_core::{Background, Cx, motion, nav, settings, sys};
use eframe::egui::{self, Align, Color32, Context, FontId, Layout, Margin, Rect, RichText, Sense, Ui, UiBuilder, Vec2, pos2, vec2};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// What a thread tells while it works.
enum Step {
    /// The list of games is downloaded (false) or read (true).
    List(bool),
    Row(Arc<Row>),
    /// The disk of the copies is not connected, or is again.
    Away(Option<PathBuf>),
    /// All games were looked at; how many the list knows.
    Over(Res<usize>),
    /// Working on this game now.
    At(String),
    Did(Res<Did>),
}
enum Did {
    Backup(String, Done),
    All { new: usize, same: usize, none: usize, failed: Vec<(String, Fail)>, stopped: bool },
    Restored(usize, usize, usize),
    Removed,
    Recycled(String),
}
enum Asked {
    Restore(Match, String, String),
    Delete(Match, String, String),
    /// All the copies of a game that is not on this PC any more.
    Recycle(Match),
}
/// What a chosen folder is for.
#[derive(Clone, PartialEq)]
enum For {
    Copies,
    /// The saves of this game.
    Saves(String),
}

#[derive(Default)]
pub struct Page {
    s: Option<Settings>,
    /// As they are on the disk.
    kept: Option<Settings>,
    load: Job<Settings>,
    /// `auto_on_exit` as soon as the file was read, also while nobody polls `load`.
    told: Arc<OnceLock<bool>>,
    save: Job<Res<()>>,
    /// Shared: a game with many copies is long, and is on the screen in every frame.
    rows: Vec<Arc<Row>>,
    known: usize,
    scan: Stream<Step>,
    scanned: bool,
    /// The last look could not get the list of games: nothing found says nothing.
    unlisted: bool,
    force: bool,
    /// Names that came in this look at the disk.
    seen: Vec<String>,
    list: Option<bool>,
    work: Stream<Step>,
    at: String,
    /// All the games, one after the other: set to end it after the one that is being kept.
    halt: Option<Arc<AtomicBool>>,
    away: Option<PathBuf>,
    /// Without a folder: the person closed the dialog.
    folder: ui::Ask<(For, Option<PathBuf>)>,
    /// Name of a game that did not show up, while it is typed.
    adding: Option<String>,
    /// Where a copy goes back to, for the question.
    places: Job<(Arc<Row>, usize, Vec<String>)>,
    asked: Option<Asked>,
    /// The game whose copies are on the screen.
    game: Option<String>,
    /// Program of the game another page wants to see.
    want: Option<String>,
    top: bool,
    say: Say,
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &Context) {
        let told = self.told.clone();
        self.load.start(ctx, move || {
            let s = saves::load();
            _ = told.set(s.auto_on_exit);
            s
        });
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.scanned = false; // games are played meanwhile
    }
    fn open_tab(&mut self, tab: &str) {
        self.want = tab.strip_prefix("game:").map(String::from);
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        self.s.as_ref()?.auto_on_exit.then(|| (t.tx("Automático", "Automatic").into(), P.ok))
    }
    fn background(&self, t: &I18n) -> Option<Background> {
        let on = self.s.as_ref().map(|s| s.auto_on_exit).or_else(|| self.told.get().copied())?;
        Some(Background { on, line: t.tx("Guarda o save quando um jogo aberto pela biblioteca fecha.", "Backs up the save when a game opened from the library closes.").into() })
    }
    fn set_background(&mut self, on: bool, ctx: &Context) {
        self.take();
        if let Some(s) = &mut self.s {
            s.auto_on_exit = on;
        }
        self.keep(ctx);
    }
    fn choose(&mut self, on: bool, _: &I18n, ctx: &Context) -> bool {
        self.take();
        let Some(s) = &mut self.s else { return false };
        s.auto_on_exit = on;
        if let Some(r) = self.save.poll() && !matches!(r, Ok(Ok(()))) {
            self.kept = None; // it is not on the disk: once more
        }
        self.keep(ctx);
        !self.save.running() && self.s == self.kept
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        self.news(&ctx, t);
        let Some(mut s) = self.s.clone() else {
            ui::head(ui, t, |_| {});
            return ui::grid(ui, 320.0, 6, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), CARD)));
        };
        if !self.scanned && !self.scan.running() && !self.work.running() {
            self.look(&ctx, &s);
        }
        self.arrive(t);
        let (at, jumps) = (ui.max_rect().top(), std::mem::take(&mut self.top));
        match self.game.as_ref().and_then(|n| self.rows.iter().find(|r| r.m.entry.name == *n)).cloned() {
            Some(r) => self.one(ui, t, &r, &mut s),
            None => self.all(ui, t, &mut s),
        }
        if jumps {
            jump(ui, at, 0.0);
        }
        if self.top {
            ctx.request_repaint();
        }
        self.form(&ctx, t);
        self.questions(&ctx, t, &s);
        self.s = Some(s);
        if !ui.input(|i| i.pointer.any_down()) {
            self.keep(&ctx);
        }
    }
}

const CARD: f32 = 148.0;

impl Page {
    /// Writes the settings, one time after the other.
    fn keep(&mut self, ctx: &Context) {
        if self.s != self.kept && !self.save.running() && let Some(s) = self.s.clone() {
            self.kept = self.s.clone();
            self.save.start(ctx, move || Ok(settings::save("saves", &s)?));
        }
    }
    fn take(&mut self) {
        if let Some(r) = self.load.poll() {
            let s = r.unwrap_or_default();
            (self.kept, self.s) = (Some(s.clone()), Some(s));
        }
    }
    fn news(&mut self, ctx: &Context, t: &I18n) {
        if self.s.is_none() && !self.load.running() {
            self.load.start(ctx, saves::load);
        }
        self.take();
        if let Some(Err(e)) = self.save.poll().map(settle) {
            self.say.bad(t, &e);
        }
        match self.places.poll() {
            Some(Ok((r, n, to))) if to.is_empty() && r.versions[n].info.registry.is_empty() => self.say.bad(t, &saves::lost()),
            Some(Ok((r, n, to))) => self.asked = Some(Asked::Restore(r.m.clone(), r.versions[n].id.clone(), before(t, &r, n, to))),
            Some(Err(())) => self.say.bad(t, &settle::<()>(Err(())).unwrap_err()),
            None => {}
        }
        let was = (self.scan.running(), self.work.running());
        let steps: Vec<Step> = self.scan.poll().into_iter().chain(self.work.poll()).collect();
        if (was.0 && !self.scan.running() && self.scan.died()) || (was.1 && !self.work.running() && self.work.died()) {
            self.list = None;
            self.at.clear();
            self.say.bad(t, &settle::<()>(Err(())).unwrap_err());
        }
        for step in steps {
            match step {
                Step::List(reading) => self.list = Some(reading),
                Step::At(n) => self.at = n,
                // it was connected after the page looked for the copies: they are looked for again
                Step::Away(d) => self.scanned &= std::mem::replace(&mut self.away, d.clone()).is_none() || d.is_some() || was.0,
                Step::Row(r) => {
                    self.list = None;
                    self.seen.push(r.m.entry.name.clone());
                    if r.m.gone && r.versions.is_empty() {
                        // its last copy left, and there is nothing else to show of it
                        self.rows.retain(|x| x.m.entry.name != r.m.entry.name);
                        self.top |= self.game.take_if(|g| *g == r.m.entry.name).is_some();
                        continue;
                    }
                    // a name somebody typed is the game's with other capitals
                    if let Some(g) = self.game.as_mut().filter(|g| saves::same_game(g, &r.m.entry.name)) {
                        g.clone_from(&r.m.entry.name);
                    }
                    match self.rows.iter_mut().find(|x| x.m.entry.name == r.m.entry.name) {
                        Some(x) => *x = r,
                        None => self.rows.push(r),
                    }
                    self.rows.sort_by_key(|r| r.game.name.to_lowercase());
                }
                Step::Over(r) => {
                    self.list = None;
                    if std::mem::replace(&mut self.unlisted, r.is_err()) && r.is_ok() {
                        self.say.clear();
                    }
                    match r {
                        Ok(n) => {
                            self.known = n;
                            let seen = std::mem::take(&mut self.seen);
                            self.rows.retain(|r| seen.contains(&r.m.entry.name));
                        }
                        Err(e) => self.say.bad(t, &e),
                    }
                }
                Step::Did(r) => {
                    self.at.clear();
                    self.did(t, r);
                }
            }
        }
        let chosen = self.folder.poll();
        if let Some((For::Saves(name), None)) = &chosen && self.game.as_ref() != Some(name) {
            self.adding = Some(name.clone()); // the name was typed: it is not lost with the dialog
        }
        if let Some((For::Saves(name), Some(p))) = &chosen && p.parent().is_none() {
            // the copy would be of everything in it, and a restore would take out what is new
            self.say.bad(t, &fsx::fail("Um disco inteiro não é uma pasta de saves. Escolha a pasta onde o jogo guarda os dele:", "A whole disk is not a folder of saves. Choose the folder where the game keeps its own:").with(p.display()));
            if self.game.as_ref() != Some(name) {
                self.adding = Some(name.clone());
            }
        } else if let Some((what, Some(p))) = chosen && let Some(s) = &mut self.s {
            let p = p.display().to_string();
            match what {
                For::Copies => {
                    let old = std::mem::replace(&mut s.backup_root, p);
                    if old != s.backup_root && self.rows.iter().any(|r| !r.versions.is_empty()) {
                        self.say.ok(format!("{} {old}", t.tx("As próximas cópias vão para a pasta nova. As antigas continuam em:", "New copies go to the new folder. The old ones are still in:")));
                    }
                }
                For::Saves(name) => {
                    match s.custom.iter_mut().find(|c| saves::same_game(&c.name, &name)) {
                        Some(c) if c.paths.contains(&p) => {}
                        Some(c) => c.paths.push(p),
                        None => s.custom.push(Custom { name: name.clone(), paths: vec![p] }),
                    }
                    self.game = Some(name);
                }
            }
            self.scanned = false;
        }
    }
    fn did(&mut self, t: &I18n, r: Res<Did>) {
        match r {
            Err(e) => self.say.bad(t, &e),
            Ok(Did::Backup(g, Done::Nothing)) => self.say.warn(format!("{g}: {}", t.tx("nenhum save encontrado ainda. Jogue uma vez e tente de novo.", "no save found yet. Play once and try again."))),
            Ok(Did::Backup(g, Done::Same)) => self.say.ok(fill(t.tx("{g}: nada mudou desde a última cópia.", "{g}: nothing changed since the last copy."), &[("g", &g)])),
            Ok(Did::Backup(g, Done::New { files, bytes })) => self.say.ok(fill(t.tx("{g}: save guardado ({w}).", "{g}: save backed up ({w})."), &[("g", &g), ("w", &size(t, files, bytes, true))])),
            Ok(Did::All { new, same, none, failed, stopped }) => {
                let mut s = match new {
                    0 if stopped => t.tx("Parado. Nenhuma cópia nova.", "Stopped. No new copy.").to_string(),
                    0 if same == 0 && !failed.is_empty() => t.tx("Nenhuma cópia nova.", "No new copy.").to_string(),
                    0 => t.tx("Nada mudou desde as últimas cópias.", "Nothing changed since the last copies.").to_string(),
                    1 => t.tx("1 jogo guardado.", "1 game backed up.").into(),
                    n => fill(t.tx("{n} jogos guardados.", "{n} games backed up."), &[("n", &n.to_string())]),
                };
                if new > 0 && same > 0 {
                    s += &format!(" {}", fill(t.tx("Sem mudança em {n}.", "No change in {n}."), &[("n", &same.to_string())]));
                }
                if none > 0 {
                    s += &format!(" {}", fill(t.tx("Ainda sem save: {n}.", "With no save yet: {n}."), &[("n", &none.to_string())]));
                }
                if stopped && new > 0 {
                    s += t.tx(" Parado antes do fim: os outros ficaram para depois.", " Stopped before the end: the others were left for later.");
                }
                if failed.is_empty() {
                    self.say.ok(s);
                } else {
                    self.say.warn(failed.iter().fold(s, |s, (g, e)| format!("{s}\n{g}: {}", e.text(t))));
                }
            }
            Ok(Did::Restored(n, skipped, out)) => {
                let mut s = if n > 0 { fill(t.tx("Save restaurado ({n}).", "Save restored ({n})."), &[("n", &files(t, n))]) } else { t.tx("Save restaurado.", "Save restored.").into() };
                if out > 0 {
                    s += &format!(" {}", fill(t.tx("O que foi criado depois desta cópia ({n}) saiu da pasta e está em “antes de restaurar”.", "What was made after this copy ({n}) left the folder and is under “before a restore”."), &[("n", &files(t, out))]));
                }
                if skipped > 0 {
                    s += &format!(" {}", fill(t.tx("Ficou de fora, porque o lugar não existe mais: {n}.", "Left out, because the place no longer exists: {n}."), &[("n", &files(t, skipped))]));
                    self.say.warn(s);
                } else {
                    self.say.ok(s);
                }
            }
            Ok(Did::Removed) => self.say.ok(t.tx("Cópia apagada.", "Copy deleted.")),
            Ok(Did::Recycled(g)) => self.say.ok(fill(t.tx("As cópias de {g} foram para a Lixeira.", "The copies of {g} went to the Recycle Bin."), &[("g", &g)])),
        }
    }
    /// Opens the game another page asked for. One whose saves nobody knows opens the form to choose their folder.
    fn arrive(&mut self, t: &I18n) {
        let Some(exe) = &self.want else { return };
        let found = self.rows.iter().find(|r| !exe.is_empty() && fsx::key(&r.game.exe_path) == fsx::key(exe) || fsx::inside(Path::new(exe), &r.m.found.dir)).map(|r| r.m.entry.name.clone());
        if found.is_none() && (self.scan.running() || !self.scanned) {
            return; // it may still come
        }
        if found.is_none() {
            let name = library::shared().and_then(|l| l.games.iter().find(|g| fsx::key(&g.exe_path) == fsx::key(exe)).map(|g| g.name.clone())).unwrap_or_default();
            let who = if name.is_empty() { t.tx("este jogo", "this game") } else { &name };
            self.say.warn(fill(t.tx("O DarkHub não sabe onde {n} guarda os saves. Escolha a pasta e ele cuida do resto.", "DarkHub does not know where {n} keeps its saves. Choose the folder and it does the rest."), &[("n", who)]));
            self.adding = Some(name);
        }
        (self.want, self.game, self.top) = (None, found, true);
    }

    // ----------------------------------------------------------------- work
    fn look(&mut self, ctx: &Context, s: &Settings) {
        let (s, force) = (s.clone(), std::mem::take(&mut self.force));
        self.scanned = true;
        self.seen.clear();
        self.scan.start(ctx, move |out| {
            dh_core::work::quiet();
            out.send(Step::Away(saves::away(&s)));
            let r = saves::scan(&s, force, &|reading| _ = out.send(Step::List(reading)), |r| out.send(Step::Row(Arc::new(r))));
            out.send(Step::Over(r));
        });
    }
    /// Does something with one game and looks at it again.
    fn run(&mut self, ctx: &Context, m: Match, s: &Settings, f: impl FnOnce(&Match, &Settings) -> Res<Did> + Send + 'static) {
        self.say.clear();
        self.at = m.entry.name.clone();
        let s = s.clone();
        self.work.start(ctx, move |out: &Out<Step>| {
            let _busy = busy();
            let r = f(&m, &s);
            out.send(Step::Away(saves::away(&s)));
            out.send(Step::Row(Arc::new(saves::row(m, &s))));
            out.send(Step::Did(r));
        });
    }
    fn backup(&mut self, ctx: &Context, r: &Row, s: &Settings) {
        let name = r.game.name.clone();
        self.run(ctx, r.m.clone(), s, |m, s| saves::backup(m, s, "").map(|d| Did::Backup(name, d)));
    }
    fn everything(&mut self, ctx: &Context, s: &Settings) {
        let (list, s): (Vec<Match>, _) = (self.rows.iter().filter(|r| can(r) && !r.m.gone).map(|r| r.m.clone()).collect(), s.clone());
        self.say.clear();
        let halt = Arc::new(AtomicBool::new(false));
        self.halt = Some(halt.clone());
        self.work.start(ctx, move |out: &Out<Step>| {
            let _busy = busy();
            let (mut new, mut same, mut none, mut failed, mut stopped) = (0, 0, 0, vec![], false);
            for m in list {
                stopped = halt.load(Relaxed);
                if stopped {
                    break;
                }
                out.send(Step::At(m.entry.name.clone()));
                match saves::backup(&m, &s, "") {
                    Ok(Done::Same) => same += 1,
                    Ok(Done::Nothing) => none += 1,
                    Ok(Done::New { .. }) => new += 1,
                    Err(e) => failed.push((m.entry.name.clone(), e)),
                }
                out.send(Step::Row(Arc::new(saves::row(m, &s))));
                if !failed.is_empty() && saves::away(&s).is_some() {
                    break; // the others would say the same
                }
            }
            out.send(Step::Away(saves::away(&s)));
            out.send(Step::Did(Ok(Did::All { new, same, none, failed, stopped })));
        });
    }
    fn choose(&mut self, ctx: &Context, t: &I18n, what: For) {
        if !self.folder.running() {
            let title = match what { For::Copies => t.tx("Pasta das cópias", "Backup folder"), For::Saves(_) => t.tx("Pasta onde o jogo guarda os saves", "Folder where the game keeps its saves") }.to_string();
            self.folder.open(ctx, move |d| d.set_title(title).pick_folder().map_or_else(|| Some((what.clone(), None)), |p| Some((what.clone(), Some(p)))));
        }
    }

    // ------------------------------------------------------------ all games
    fn all(&mut self, ui: &mut Ui, t: &I18n, s: &mut Settings) {
        let ctx = ui.ctx().clone();
        let idle = !self.work.running();
        self.halt.take_if(|_| idle);
        ui::head(ui, t, |ui| {
            if let Some(h) = &self.halt {
                let going = !h.load(Relaxed);
                if ui::act(ui, "StopFill", if going { t.tx("Parar", "Stop") } else { t.tx("Parando", "Stopping") }, going).on_hover_text(t.tx("A cópia deste jogo termina; as outras não começam", "The copy of this game ends; the others do not begin")).clicked() {
                    h.store(true, Relaxed);
                }
            } else if ui::go(ui, "Archive", t.tx("Guardar todos agora", "Back up all now"), idle && self.rows.iter().any(|r| can(r) && !r.m.gone)).clicked() {
                self.everything(&ctx, s);
            }
            if ui::again(ui, t, self.scan.running() || !idle) {
                (self.scanned, self.force) = (false, true);
            }
            if ui::act(ui, "FolderPlus", t.tx("Adicionar jogo", "Add a game"), true).clicked() {
                self.adding = Some(String::new());
            }
        });
        self.say.show(ui);
        self.off(ui, t);
        if let Some(reading) = self.list {
            ui::help(ui, if reading { t.tx("Lendo a lista de jogos…", "Reading the list of games…") } else { t.tx("Baixando a lista de onde cada jogo guarda os saves (uma vez por semana)…", "Downloading the list of where each game keeps its saves (once a week)…") });
        }
        self.numbers(ui, t, s);
        ui.add_space(12.0);
        if self.rows.iter().all(|r| r.m.gone) {
            if self.scan.running() {
                ui::grid(ui, 320.0, 6, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), CARD)));
            } else if self.unlisted {
                ui::empty(ui, "Wifi", t.tx("Não deu para procurar os saves", "Could not look for saves"), t.tx("A lista de onde cada jogo guarda os saves vem da internet. Veja se ela está ligada e tente de novo.", "The list of where each game keeps its saves comes from the internet. Check your connection and try again."), |ui| {
                    if ui::act(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), true).clicked() {
                        (self.scanned, self.force) = (false, true);
                    }
                });
            } else {
                ui::empty(ui, "Save", t.tx("Nenhum save encontrado ainda", "No save found yet"), t.tx("Os jogos deste PC aparecem aqui quando guardam alguma coisa. Se um deles faltar, aponte a pasta dos saves dele.", "The games of this PC show up here once they save something. If one is missing, point to the folder of its saves."), |ui| {
                    if ui::act(ui, "FolderPlus", t.tx("Adicionar jogo", "Add a game"), true).clicked() {
                        self.adding = Some(String::new());
                    }
                });
            }
        }
        let mut ask = None;
        let (gone, here): (Vec<usize>, Vec<usize>) = (0..self.rows.len()).partition(|n| self.rows[*n].m.gone);
        let (some, none): (Vec<usize>, Vec<usize>) = here.into_iter().partition(|n| can(&self.rows[*n]) || !self.rows[*n].versions.is_empty());
        ui::grid(ui, 320.0, some.len(), |ui, i| {
            let r = &self.rows[some[i]];
            if let Some(now) = card(ui, t, r, self.at == r.m.entry.name, idle) {
                ask = Some((some[i], now));
            }
        });
        if !none.is_empty() {
            ui.add_space(12.0);
            ui::section(ui, t.tx("Ainda sem save", "No save yet"));
            ui::grid(ui, 240.0, none.len(), |ui, i| {
                if small(ui, &self.rows[none[i]]) {
                    ask = Some((none[i], false));
                }
            });
        }
        if !gone.is_empty() {
            ui.add_space(12.0);
            ui::section(ui, t.tx("Cópias de jogos que não estão mais neste PC", "Copies of games that are no longer on this PC"));
            ui::grid(ui, 240.0, gone.len(), |ui, i| {
                if small(ui, &self.rows[gone[i]]) {
                    ask = Some((gone[i], false));
                }
            });
        }
        match ask {
            Some((n, true)) => self.backup(&ctx, &self.rows[n].clone(), s),
            Some((n, false)) => (self.game, self.top) = (Some(self.rows[n].m.entry.name.clone()), true),
            None => {}
        }
        ui.add_space(14.0);
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            let (folder, open) = (t.tx("Pasta das cópias", "Backup folder"), t.tx("Abrir", "Open"));
            ui::setting(ui, "FolderOpen", folder, &s.backup_root, |ui| {
                if ui::button(ui, t.tx("Trocar", "Change"), idle).clicked() {
                    self.choose(&ctx, t, For::Copies);
                }
                if ui::button(ui, open, true).clicked() {
                    sys::open_folder(Path::new(&s.backup_root));
                }
            });
            let keep = t.tx("Cópias de cada jogo", "Copies per game");
            ui::setting(ui, "Layers", keep, t.tx("As mais antigas saem quando passa disso. As feitas antes de restaurar ficam sempre.", "Beyond this, the oldest are deleted. The ones made before a restore always stay."), |ui| {
                let d = ui.add(egui::DragValue::new(&mut s.keep).range(1..=100));
                d.ctx.accesskit_node_builder(d.id, |n| n.set_label(keep));
            });
        });
        if self.known > 0 {
            ui.add_space(4.0);
            ui::help(ui, &fill(t.tx("Lugares dos saves de {n} jogos: projeto Ludusavi, com dados da PCGamingWiki (CC BY-NC-SA).", "Save locations of {n} games: the Ludusavi project, with data from PCGamingWiki (CC BY-NC-SA)."), &[("n", &t.num(self.known as f64, 0))]));
        }
    }

    /// Without their disk no copy is found, which is not the same as having none.
    fn off(&self, ui: &mut Ui, t: &I18n) {
        if let Some(d) = &self.away {
            ui::notice(ui, P.warn, &fill(t.tx("O disco das cópias ({d}) não está ligado. As cópias aparecem quando ele voltar; até lá, nada novo é guardado.", "The disk of the copies ({d}) is not connected. The copies show up when it is back; until then, nothing new is backed up."), &[("d", &d.display().to_string())]));
        }
    }

    /// How things are, at a glance, and the switch that makes it all happen by itself.
    fn numbers(&self, ui: &mut Ui, t: &I18n, s: &mut Settings) {
        let with: Vec<&Row> = self.rows.iter().map(|r| &**r).filter(|r| !r.m.gone && (can(r) || !r.versions.is_empty())).collect();
        let safe = with.iter().filter(|r| !r.versions.is_empty() && !r.changed).count();
        let copies: Vec<_> = self.rows.iter().flat_map(|r| r.versions.iter().map(|v| (v.info.at as i64, v.info.bytes, &r.game.name))).collect();
        let mut v = vec![];
        if !with.is_empty() {
            v.push(("ShieldCheck", t.tx("Saves em dia", "Saves up to date"), fill(t.tx("{a} de {b}", "{a} of {b}"), &[("a", &safe.to_string()), ("b", &with.len().to_string())]), String::new(), Some(safe as f32 / with.len() as f32), false));
        }
        if let Some(last) = copies.iter().max_by_key(|c| c.0) {
            v.push(("History", t.tx("Última cópia", "Last copy"), upper(&ago(t, last.0)), last.2.clone(), None, false));
            v.push(("HardDrive", t.tx("Espaço das cópias", "Space used"), t.bytes(copies.iter().map(|c| c.1).sum()), if copies.len() == 1 { t.tx("1 cópia", "1 copy").into() } else { format!("{} {}", copies.len(), t.tx("cópias", "copies")) }, None, true));
        }
        let all = v.len() + 1;
        ui::spans(ui, 215.0, all, &vec![(1, 88.0); all], |ui, n| {
            let Some((icon, label, value, detail, level, link)) = v.get(n) else { return auto(ui, t, &mut s.auto_on_exit) };
            if ui::metric(ui, Metric { icon, tint: P.violet, label, value, detail, level: *level, alarm: false, link: *link }).clicked() {
                sys::open_folder(Path::new(&s.backup_root));
            }
        });
    }

    // ------------------------------------------------------------- one game
    fn one(&mut self, ui: &mut Ui, t: &I18n, r: &Arc<Row>, s: &mut Settings) {
        let (ctx, name) = (ui.ctx().clone(), &r.m.entry.name);
        let idle = !self.work.running();
        let inner = stage(ui, Some(&r.game), None, 1.0);
        let free = self.asked.is_none() && self.adding.is_none();
        let mut back = free && ui::back_keys(ui);
        ui.scope_builder(UiBuilder::new().max_rect(inner.with_max_y(inner.top() + 32.0)).layout(Layout::left_to_right(Align::Center)), |ui| {
            back |= ui::act(ui, "ArrowLeft", nav::name(t, "savebackup"), true).clicked();
        });
        let mut line = vec![upper(&size(t, r.files, r.bytes, r.registry))];
        if r.registry && r.files > 0 {
            line.push(t.tx("e o registro do Windows", "and the Windows registry").into());
        }
        let ((safe, color), low) = (state(t, r), low(inner));
        words(ui, inner.with_min_y(inner.top() + 44.0).with_max_y(inner.bottom() - 56.0), &r.game, (&safe, color), if low { &[] } else { &line });
        ui.scope_builder(UiBuilder::new().max_rect(inner.with_min_y(inner.bottom() - 42.0)).layout(Layout::left_to_right(Align::Center)), |ui| {
            if self.at == *name {
                ui::spinner(ui);
                ui.label(RichText::new(t.tx("Trabalhando nos saves", "Working on the saves")).font(theme::medium(14.0)).color(P.strong));
            } else if ui::go(ui, "Archive", t.tx("Guardar agora", "Back up now"), idle && can(r)).clicked() {
                self.backup(&ctx, r, s);
            }
            if low {
                beside(ui, &line);
            }
        });
        ui.add_space(8.0);
        self.say.show(ui);
        self.off(ui, t);

        ui::section(ui, t.tx("Cópias", "Copies"));
        if r.versions.is_empty() {
            let how = if can(r) { t.tx("Guarde uma agora. Se o save se perder ou estragar, ele volta com um clique.", "Make one now. If the save gets lost or damaged, it comes back with one click.") } else { t.tx("Jogue uma vez. Quando o jogo salvar, a primeira cópia sai daqui com um clique.", "Play once. When the game saves, the first copy is one click away.") };
            ui::empty(ui, "Archive", t.tx("Nenhuma cópia ainda", "No copy yet"), how, |_| {});
        } else {
            ui::card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (n, v) in r.versions.iter().enumerate() {
                    let when = fsx::when(t, v.info.at as i64);
                    let kind = match v.info.label.as_str() {
                        "before-restore" => t.tx("antes de restaurar", "before a restore"),
                        "auto" => t.tx("automática", "automatic"),
                        l => l,
                    };
                    let line = [&*ago(t, v.info.at as i64), &size(t, v.info.files.len(), v.info.bytes, true), kind].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("   ·   ");
                    // the line only holds its buttons: it is not one itself
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 50.0), Layout::left_to_right(Align::Center), |ui| {
                        ui::at_right(ui, |ui| {
                            ui.add_space(4.0);
                            if ui::icon_button(ui, "Trash2", &fill(t.tx("Apagar a cópia de {d}", "Delete the copy of {d}"), &[("d", &when)])).clicked() && idle {
                                self.asked = Some(Asked::Delete(r.m.clone(), v.id.clone(), when.clone()));
                            }
                            if ui::act(ui, "RotateCcw", t.tx("Restaurar", "Restore"), idle).clicked() {
                                let (r, s) = (r.clone(), s.clone());
                                self.places.start(&ctx, move || {
                                    let to = places(&r, &s, n);
                                    (r, n, to)
                                });
                            }
                        });
                        ui::glyph(ui, if v.info.label == "before-restore" { "Shield" } else { "Archive" }, if n == 0 { P.violet } else { P.muted }, 34.0);
                        ui.add_space(4.0);
                        ui::lines(ui, &when, &line);
                    });
                }
            });
        }

        ui.add_space(10.0);
        ui::section(ui, t.tx("Onde estão os saves", "Where the saves are"));
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let own = |p: &Path| s.custom.iter().any(|c| saves::same_game(&c.name, name) && c.paths.iter().any(|x| fsx::key(x) == fsx::key(p)));
            let mut all = r.places.clone();
            // folders of the person that have nothing now
            all.extend(s.custom.iter().filter(|c| saves::same_game(&c.name, name)).flat_map(|c| &c.paths).map(PathBuf::from).filter(|p| !r.places.iter().any(|x| fsx::key(x) == fsx::key(p))));
            if all.is_empty() {
                ui::help(ui, if r.m.gone { t.tx("O jogo saiu deste PC, e não há saves dele nos lugares conhecidos.", "The game left this PC, and there are no saves of it in the known places.") } else { t.tx("O jogo ainda não guardou nada nos lugares conhecidos.", "The game has not saved anything in the known places yet.") });
            }
            let mut out = None;
            for p in &all {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::left_to_right(Align::Center), |ui| {
                    ui::at_right(ui, |ui| {
                        if own(p) && ui::icon_button(ui, "X", t.tx("Tirar esta pasta da lista. Saves e cópias ficam onde estão.", "Take this folder off the list. Saves and copies stay where they are.")).clicked() {
                            out = Some(p.clone());
                        }
                        if ui::icon_button(ui, "FolderOpen", t.tx("Abrir a pasta", "Open the folder")).clicked() {
                            sys::open_path(p);
                        }
                    });
                    ui::icon(ui, "Folder", 15.0, P.muted);
                    ui.add(egui::Label::new(RichText::new(p.display().to_string()).font(theme::mono(12.0)).color(P.soft)).truncate());
                });
            }
            if let Some(p) = out {
                s.custom.iter_mut().filter(|c| saves::same_game(&c.name, name)).for_each(|c| c.paths.retain(|x| fsx::key(x) != fsx::key(&p)));
                s.custom.retain(|c| !c.paths.is_empty());
                self.scanned = false;
            }
            ui.horizontal(|ui| {
                if ui::act(ui, "FolderPlus", t.tx("Adicionar outra pasta", "Add another folder"), true).clicked() {
                    self.choose(&ctx, t, For::Saves(name.clone()));
                }
                if !r.versions.is_empty() && ui::act(ui, "Archive", t.tx("Abrir a pasta das cópias", "Open the folder of the copies"), true).clicked() {
                    sys::open_path(&saves::game_dir(s, name));
                }
                if r.m.gone && !r.versions.is_empty() && ui::risk(ui, "Trash2", t.tx("Mandar todas para a Lixeira", "Send all to the Recycle Bin"), idle).clicked() {
                    self.asked = Some(Asked::Recycle(r.m.clone()));
                }
            });
        });
        if back {
            (self.game, self.top) = (None, true);
            self.say.clear();
        }
    }

    /// A game that did not show up: its name and the folder of its saves.
    fn form(&mut self, ctx: &Context, t: &I18n) {
        let Some(mut name) = self.adding.take() else { return };
        let m = ui::modal(ctx, egui::Id::unique("save-add")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui::section(ui, t.tx("Jogo que não apareceu", "A game that did not show up"));
            ui::help(ui, t.tx("Diga o nome dele e escolha a pasta onde ele guarda os saves.", "Give its name and choose the folder where it keeps its saves."));
            ui.add_space(4.0);
            let hint = t.tx("Nome do jogo", "Name of the game");
            let r = ui.add(egui::TextEdit::singleline(&mut name).hint_text(hint).char_limit(100).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 8)));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && !name.trim().is_empty();
            r.ctx.accesskit_node_builder(r.id, |n| n.set_label(hint));
            ui.add_space(8.0);
            ui.horizontal(|ui| (ui::go(ui, "FolderOpen", t.tx("Escolher a pasta", "Choose the folder"), !name.trim().is_empty()).clicked() || enter, ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked())).inner
        });
        let (go, no) = m.inner;
        if go {
            self.choose(ctx, t, For::Saves(name.trim().into()));
        } else if !no && !m.should_close() {
            self.adding = Some(name);
        }
    }

    fn questions(&mut self, ctx: &Context, t: &I18n, s: &Settings) {
        let answer = match &self.asked {
            None => return,
            Some(Asked::Restore(_, _, text)) => ui::confirm(ctx, t, "save-restore", t.tx("Restaurar esta cópia?", "Restore this copy?"), text, t.tx("Restaurar", "Restore")),
            Some(Asked::Delete(_, _, when)) => ui::confirm(ctx, t, "save-delete", &fill(t.tx("Apagar a cópia de {d}?", "Delete the copy of {d}?"), &[("d", when)]), t.tx("Esta cópia é apagada de vez. Os saves do jogo não mudam.", "This copy is deleted for good. The game's saves do not change."), t.tx("Apagar", "Delete")),
            Some(Asked::Recycle(m)) => ui::confirm(ctx, t, "save-recycle", &fill(t.tx("Mandar todas as cópias de {n} para a Lixeira?", "Send all copies of {n} to the Recycle Bin?"), &[("n", &m.entry.name)]), t.tx("Dá para trazer de volta pela Lixeira do Windows.", "They can be brought back from the Recycle Bin of Windows."), t.tx("Mandar para a Lixeira", "Send to the Recycle Bin")),
        };
        let Some(yes) = answer else { return };
        match self.asked.take().filter(|_| yes) {
            Some(Asked::Restore(m, id, _)) => self.run(ctx, m, s, move |m, s| saves::restore(m, s, &id).map(|(n, k, o)| Did::Restored(n, k, o))),
            Some(Asked::Delete(m, id, _)) => self.run(ctx, m, s, move |m, s| saves::remove(s, &m.entry.name, &id).map(|()| Did::Removed)),
            Some(Asked::Recycle(m)) => self.run(ctx, m, s, |m, s| saves::recycle(s, &m.entry.name).map(|()| Did::Recycled(m.entry.name.clone()))),
            None => {}
        }
    }
}

/// Closing DarkHub in the middle of a restore would leave a save half old and half new.
fn busy() -> dh_core::proc::Busy {
    dh_core::proc::Busy::long("a cópia ou a restauração de saves", "the backup or the restore of saves")
}
/// There is something to keep.
fn can(r: &Row) -> bool {
    r.files > 0 || r.registry
}
/// What there is to keep, or what a copy holds. Without files it may still be in the Windows registry.
fn size(t: &I18n, n: usize, bytes: f64, registry: bool) -> String {
    match n {
        0 if registry => t.tx("registro do Windows", "Windows registry").into(),
        0 => t.tx("nenhum arquivo agora", "no file now").into(),
        _ => format!("{}, {}", files(t, n), t.bytes(bytes)),
    }
}
/// Whether the last copy still stands for what the game has.
fn state(t: &I18n, r: &Row) -> (String, Color32) {
    match r.versions.first() {
        None if !can(r) => (t.tx("Ainda sem save", "No save yet").into(), P.muted),
        None => (t.tx("Sem cópia", "No copy").into(), P.warn),
        Some(_) if r.changed => (t.tx("Mudou depois da última cópia", "Changed after the last copy").into(), P.warn),
        Some(v) => (fill(t.tx("Guardado {d}", "Backed up {d}"), &[("d", &ago(t, v.info.at as i64))]), P.ok),
    }
}
/// The folders that copy `n` goes back to.
fn places(r: &Row, s: &Settings, n: usize) -> Vec<String> {
    let v = &r.versions[n];
    let mut all: Vec<PathBuf> = saves::targets(&r.m, &v.info, &saves::game_dir(s, &r.m.entry.name).join(&v.id)).into_iter().filter_map(|x| Some(x.1?.parent()?.to_path_buf())).collect();
    all.sort();
    // a folder says it for the ones inside it
    let mut to: Vec<PathBuf> = vec![];
    for p in all {
        if !to.iter().any(|t| fsx::key(t) == fsx::key(&p) || fsx::inside(&p, t)) {
            to.push(p);
        }
    }
    to.iter().map(|p| p.display().to_string()).collect()
}
/// The question before a restore: where the copy goes back to.
fn before(t: &I18n, r: &Row, n: usize, mut to: Vec<String>) -> String {
    let info = &r.versions[n].info;
    let more = to.len().saturating_sub(6);
    to.truncate(6);
    if more > 0 {
        to.push(format!("+{more}"));
    }
    if !info.registry.is_empty() {
        to.push(t.tx("Registro do Windows", "Windows registry").into());
    }
    let mut text = fill(t.tx("A cópia de {d} volta para:\n{w}\n\nO save de agora é guardado antes, como “antes de restaurar”.", "The copy from {d} goes back to:\n{w}\n\nThe current save is backed up first, as “before a restore”."), &[("d", &fsx::when(t, info.at as i64)), ("w", &to.join("\n"))]);
    if r.m.custom {
        text += t.tx("\n\nFeche o jogo antes: este foi adicionado por você, e o DarkHub pode não perceber que ele está aberto.", "\n\nClose the game first: you added this one, and DarkHub may not notice that it is open.");
    }
    text
}

/// The switch for the copies that make themselves, as large as the numbers beside it.
fn auto(ui: &mut Ui, t: &I18n, on: &mut bool) {
    motion::staged(ui, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 88.0), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, if *on { P.violet.gamma_multiply(0.6) } else { P.line }));
        let g = Rect::from_center_size(pos2(r.left() + 36.0, r.center().y), Vec2::splat(42.0));
        ui::glyph_at(ui, "Zap", P.violet, g, f32::from(u8::from(*on)) * 0.6);
        let name = t.tx("Guardar sozinho", "Automatic");
        let left = g.right() + 12.0;
        let wide = r.right() - 62.0 - left;
        let a = ui::text_in(ui, name, theme::semibold(14.0), P.strong, wide, 1);
        let b = ui::text_in(ui, t.tx("Quando o jogo fecha", "When the game closes"), FontId::proportional(12.0), P.muted, wide, 2);
        let y = r.center().y - (a.size().y + 2.0 + b.size().y) / 2.0;
        let second = y + a.size().y + 2.0;
        ui.painter().galley(pos2(left, y), a, P.strong);
        ui.painter().galley(pos2(left, second), b, P.muted);
        ui::switch(&mut ui.new_child(UiBuilder::new().max_rect(Rect::from_center_size(pos2(r.right() - 34.0, r.center().y), vec2(36.0, 20.0)))), on, name).on_hover_text(t.tx("Vale para os jogos abertos pela biblioteca do DarkHub.", "Works for the games opened from the DarkHub library."));
    });
}

/// A game with its cover and how safe its save is. Some(true): keep it now; Some(false): show its copies.
fn card(ui: &mut Ui, t: &I18n, r: &Row, busy: bool, idle: bool) -> Option<bool> {
    motion::staged(ui, |ui| {
        let name = &r.game.name;
        let (area, resp) = ui.allocate_exact_size(vec2(ui.available_width(), CARD), Sense::click());
        let (text, color) = state(t, r);
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name}. {text}")));
        let mut ask = resp.clicked().then_some(false);
        if !ui.is_rect_visible(area) {
            return ask;
        }
        let hot = ui::surface(ui, area, &resp, art::tint(ui.ctx(), &r.game), false);
        let cover = Rect::from_min_size(area.min + vec2(11.0, 11.0), vec2((CARD - 22.0) / 1.5, CARD - 22.0));
        covers::paint(ui, cover, &r.game, 8.0);
        let left = cover.right() + 16.0;
        let wide = area.right() - 30.0 - left;
        let mut y = area.top() + 16.0;
        for (s, f, c, rows, gap) in [
            (name.as_str(), theme::semibold(15.0), P.strong, 1, 3.0),
            (&upper(&size(t, r.files, r.bytes, r.registry)), FontId::proportional(12.0), P.muted, 1, 10.0),
        ] {
            let g = ui::text_in(ui, s, f, c, wide, rows);
            let h = g.size().y;
            ui.painter().galley(pos2(left, y), g, c);
            y += h + gap;
        }
        let g = ui::text_in(ui, &text, theme::medium(12.0), color, wide - 12.0, 1);
        ui.painter().circle_filled(pos2(left + 3.5, y + g.size().y / 2.0), 3.5, color);
        ui.painter().galley(pos2(left + 13.0, y), g, color);
        ui::chevron(ui, pos2(area.right() - 18.0 + 2.0 * hot, area.top() + 25.0), 0.0, P.muted.lerp_to_gamma(P.strong, hot));
        let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(left, area.bottom() - 46.0), pos2(area.right() - 12.0, area.bottom() - 14.0))).layout(Layout::left_to_right(Align::Center)));
        if busy {
            ui::spinner(&mut c);
            c.label(RichText::new(t.tx("Trabalhando…", "Working…")).color(P.soft));
        } else if can(r) {
            let b = ui::act(&mut c, "Archive", t.tx("Guardar agora", "Back up now"), idle);
            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, idle, fill(t.tx("Guardar agora: {n}", "Back up now: {n}"), &[("n", name)])));
            if b.clicked() {
                ask = Some(true);
            }
        }
        let n = r.versions.len();
        if n > 0 && !busy {
            c.add_space(4.0);
            c.label(RichText::new(if n == 1 { t.tx("1 cópia", "1 copy").to_string() } else { format!("{n} {}", t.tx("cópias", "copies")) }).size(12.0).color(P.muted));
        }
        ask
    })
}

/// A game that has nothing to keep yet. True when it was clicked.
fn small(ui: &mut Ui, r: &Row) -> bool {
    motion::staged(ui, |ui| {
        let (area, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 62.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &r.game.name));
        if ui.is_rect_visible(area) {
            let hot = ui::surface(ui, area, &resp, art::tint(ui.ctx(), &r.game), false);
            let cover = Rect::from_min_size(area.min + vec2(8.0, 7.0), vec2(32.0, 48.0));
            covers::paint(ui, cover, &r.game, 5.0);
            let (left, right) = (cover.right() + 12.0, area.right() - 18.0 + 2.0 * hot);
            let c = P.soft.lerp_to_gamma(P.strong, hot);
            let name = ui::text_in(ui, &r.game.name, theme::medium(13.0), c, right - 14.0 - left, 2);
            ui.painter().galley(pos2(left, area.center().y - name.size().y / 2.0), name, c);
            ui::chevron(ui, pos2(right, area.center().y), 0.0, P.muted.lerp_to_gamma(P.strong, hot));
        }
        resp.clicked()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsx::temp;
    use crate::testing::harness;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn backup_change_and_restore_on_the_screen() {
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp("saves-ui");
        let save = d.join("save");
        std::fs::create_dir_all(save.join("slot 1")).unwrap();
        std::fs::write(save.join("a.sav"), b"one").unwrap();
        std::fs::write(save.join("slot 1/b.sav"), b"b").unwrap();
        let s = Settings { backup_root: d.join("out").display().to_string(), imported: true, ..Default::default() };
        let m = Match { entry: saves::Entry { name: "Test Game".into(), files: vec![save.display().to_string().replace('\\', "/")], ..Default::default() }, custom: true, ..Default::default() };
        let row = saves::row(m, &s);
        assert_eq!((row.files, row.places.clone(), row.changed), (2, vec![save.clone()], false));
        let p = Page { rows: vec![Arc::new(row)], kept: Some(s.clone()), s: Some(s.clone()), scanned: true, ..Default::default() };
        let mut h = harness(p);
        let wait = |h: &mut egui_kittest::Harness<Page>, f: &dyn Fn(&Page) -> bool| {
            for _ in 0..300 {
                h.step();
                if f(h.state()) {
                    h.step();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            panic!("never happened: {} versions, asked {}, {:?}", h.state().rows[0].versions.len(), h.state().asked.is_some(), h.state().say);
        };
        h.step();
        h.step();
        h.get_by_label("Test Game. Sem cópia");
        // a folder was just chosen for it, under a name typed another way
        h.state_mut().game = Some("test game".into());
        h.get_by_label("Guardar agora: Test Game").click_accesskit();
        wait(&mut h, &|p| p.rows[0].versions.len() == 1 && !p.work.running());
        assert_eq!(h.state_mut().game.take().as_deref(), Some("Test Game"));
        h.step();
        h.step();
        h.get_by_label("Test Game. Guardado hoje").click_accesskit();
        std::fs::write(save.join("a.sav"), b"two").unwrap();
        wait(&mut h, &|p| p.game.is_some());
        h.get_by_label("Restaurar").click_accesskit();
        wait(&mut h, &|p| p.asked.is_some());
        assert_eq!(std::fs::read(save.join("a.sav")).unwrap(), b"two"); // nothing before the answer
        // where it goes, once: not the folders inside
        assert!(matches!(&h.state().asked, Some(Asked::Restore(_, _, q)) if q.contains(&save.display().to_string()) && !q.contains("slot 1")));
        h.get_all_by_label("Restaurar").last().unwrap().click_accesskit();
        wait(&mut h, &|p| p.rows[0].versions.len() == 2 && !p.work.running());
        assert_eq!(std::fs::read(save.join("a.sav")).unwrap(), b"one");
        // nothing of the settings was touched, so nothing was written
        assert!(h.state().s == Some(s) && h.state().s == h.state().kept);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn copies_of_a_game_that_left_have_their_own_place() {
        let version = || saves::Version { id: "20260131-235959".into(), info: saves::Info { files: vec![Default::default()], ..Default::default() } };
        let row = |n: &str, gone: bool| Arc::new(Row { m: Match { entry: saves::Entry { name: n.into(), ..Default::default() }, gone, ..Default::default() }, game: library::Game { name: n.into(), ..Default::default() }, versions: vec![version()], ..Default::default() });
        let s = Settings { backup_root: r"C:\nowhere\none".into(), imported: true, ..Default::default() };
        let mut h = harness(Page { rows: vec![row("Left", true), row("Mine", false)], kept: Some(s.clone()), s: Some(s), scanned: true, ..Default::default() });
        h.run_steps(2);
        h.get_by_label("Cópias de jogos que não estão mais neste PC");
        h.get_by_label_contains("Saves em dia: 1 de 1"); // it is not one of the games to keep up to date
        h.get_by_label("Left").click_accesskit();
        h.run_steps(3);
        // nobody knows where its saves go: it is said without a question that cannot be answered
        h.get_by_label("Restaurar").click_accesskit();
        for _ in 0..300 {
            h.step();
            if !h.state().places.running() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        h.run_steps(2);
        assert!(h.state().asked.is_none() && h.query_by_label_contains("Nada foi restaurado").is_some());
        h.get_by_label("Mandar todas para a Lixeira").click_accesskit();
        h.run_steps(3);
        assert!(matches!(h.state().asked, Some(Asked::Recycle(_))));
        h.get_by_label("Mandar todas as cópias de Left para a Lixeira?");
        h.get_by_label("Cancelar").click_accesskit();
        h.run_steps(3);
        assert!(h.state().asked.is_none() && h.state().rows.len() == 2);
    }
    /// All the games: it stops after the one that is being kept. And the disk of the copies that is not there is told.
    #[test]
    fn all_of_them_can_be_stopped_and_a_missing_disk_is_told() {
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        let d = temp("saves-all");
        std::fs::create_dir_all(d.join("save")).unwrap();
        std::fs::write(d.join(r"save\a.sav"), b"one").unwrap();
        let s = Settings { backup_root: d.join("out").display().to_string(), imported: true, ..Default::default() };
        let row = |n: usize| Arc::new(saves::row(Match { entry: saves::Entry { name: format!("Game {n:02}"), files: vec![d.join("save").display().to_string()], ..Default::default() }, custom: true, ..Default::default() }, &s));
        let mut h = harness(Page { rows: (0..40).map(row).collect(), kept: Some(s.clone()), s: Some(s.clone()), scanned: true, ..Default::default() });
        h.run_steps(2);
        h.get_by_label("Guardar todos agora").click_accesskit();
        h.run_steps(2);
        h.get_by_label("Parar").click_accesskit();
        for _ in 0..500 {
            h.step();
            if !h.state().work.running() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        h.run_steps(2);
        let kept = h.state().rows.iter().filter(|r| !r.versions.is_empty()).count();
        assert!(kept < 40 && h.query_by_label_contains("Parado").is_some(), "{kept}");
        h.get_by_label("Guardar todos agora");
        // a letter that no disk has
        let none = ('D'..='Z').rev().map(|c| format!(r"{c}:\")).find(|p| !Path::new(p).exists()).unwrap();
        let lost = Settings { backup_root: format!("{none}Saves"), ..s.clone() };
        assert!(saves::away(&s).is_none() && saves::away(&lost).as_deref() == Some(Path::new(&none)));
        let m = h.state().rows[0].m.clone();
        assert!(saves::backup(&m, &lost, "").err().unwrap().detail.contains(&none) && saves::restore(&m, &lost, "20260131-235959").unwrap_err().detail.contains(&none));
        h.state_mut().away = saves::away(&lost);
        h.run_steps(2);
        h.get_by_label_contains(&format!("O disco das cópias ({none}) não está ligado"));
        std::fs::remove_dir_all(d).unwrap();
    }
    /// The disk of the copies was connected with the page open: the notice goes away and the copies are looked for.
    #[test]
    fn a_disk_that_came_back_is_noticed() {
        let (ctx, t) = (Context::default(), I18n::new(dh_core::i18n::Lang::Pt));
        let s = Settings { imported: true, ..Default::default() };
        for (from_scan, away, looks) in [(false, None, true), (false, Some(PathBuf::from(r"Q:\")), false), (true, None, false)] {
            let mut p = Page { kept: Some(s.clone()), s: Some(s.clone()), scanned: true, away: Some(r"Q:\".into()), ..Default::default() };
            let d = away.clone();
            let end = Arc::new(AtomicBool::new(false));
            let e = end.clone();
            let sent = Arc::new(AtomicBool::new(false));
            let gone = sent.clone();
            let work = if from_scan { &mut p.scan } else { &mut p.work };
            work.start(&ctx, move |out| {
                out.send(Step::Away(d));
                gone.store(true, Relaxed);
                while !e.load(Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            });
            while !sent.load(Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            p.news(&ctx, &t);
            end.store(true, Relaxed);
            assert_eq!((&p.away, !p.scanned), (&away, looks));
        }
    }
    /// Every copy failed: it does not say that nothing changed.
    #[test]
    fn copies_that_all_failed_are_not_up_to_date() {
        for (lang, not, yes) in [(dh_core::i18n::Lang::Pt, "Nada mudou", "Nenhuma cópia nova."), (dh_core::i18n::Lang::En, "Nothing changed", "No new copy.")] {
            let mut p = Page::default();
            p.did(&I18n::new(lang), Ok(Did::All { new: 0, same: 0, none: 0, failed: vec![("A".into(), fsx::fail("x", "y"))], stopped: false }));
            let said = format!("{:?}", p.say);
            assert!(!said.contains(not) && said.contains(yes), "{said}");
        }
    }
    /// Without a mouse: Tab goes to the card, Enter opens it, Escape goes back.
    #[test]
    fn the_keyboard_alone_opens_a_game_and_goes_back() {
        let d = temp("saves-keys");
        std::fs::write(d.join("a.sav"), b"one").unwrap();
        let s = Settings { backup_root: r"C:\nowhere\none".into(), imported: true, ..Default::default() };
        let m = Match { entry: saves::Entry { name: "Only".into(), files: vec![d.join("a.sav").display().to_string()], ..Default::default() }, custom: true, ..Default::default() };
        let mut h = harness(Page { rows: vec![Arc::new(saves::row(m, &s))], kept: Some(s.clone()), s: Some(s), scanned: true, ..Default::default() });
        h.run_steps(3);
        for _ in 0..30 {
            if h.query_by(|n| n.is_focused() && n.label().is_some_and(|l| l.starts_with("Only."))).is_some() {
                break;
            }
            h.key_press(egui::Key::Tab);
            h.run_steps(2);
        }
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert_eq!(h.state().game.as_deref(), Some("Only"));
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
        assert!(h.state().game.is_none());
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn a_name_that_was_typed_is_not_lost_with_the_dialog() {
        let s = Settings { backup_root: r"C:\nowhere\none".into(), imported: true, ..Default::default() };
        let mut h = harness(Page { kept: Some(s.clone()), s: Some(s.clone()), scanned: true, ..Default::default() });
        let answer = |h: &mut egui_kittest::Harness<Page>, p: Option<&str>| {
            let (ctx, p) = (h.ctx.clone(), p.map(PathBuf::from));
            h.state_mut().adding = None;
            h.state_mut().folder.open(&ctx, move |_| Some((For::Saves("Pokémon".into()), p)));
            for _ in 0..200 {
                h.step();
                if !h.state().folder.running() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            h.run_steps(2);
        };
        answer(&mut h, None);
        assert!(h.state().adding.as_deref() == Some("Pokémon") && h.state().s.as_ref() == Some(&s));
        // a whole disk is no folder of saves
        answer(&mut h, Some(r"D:\"));
        assert!(h.state().adding.is_some() && h.state().s.as_ref() == Some(&s) && h.query_by_label_contains("Um disco inteiro").is_some());
        // another page asks for a game that is not in the library any more
        h.state_mut().adding = None;
        h.state_mut().want = Some(r"C:\nowhere\gone.exe".into());
        h.run_steps(2);
        h.get_by_label_contains("não sabe onde este jogo guarda os saves");
    }
    #[test]
    fn a_change_after_the_last_copy_is_told() {
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        let mut r = Row::default();
        assert_eq!(state(&t, &r), ("Ainda sem save".into(), P.muted));
        r.files = 2;
        assert_eq!(state(&t, &r).0, "Sem cópia");
        r.versions = vec![saves::Version { id: "x".into(), info: saves::Info { at: fsx::now_ms() as f64, ..Default::default() } }];
        assert_eq!(state(&t, &r), ("Guardado hoje".into(), P.ok));
        r.changed = true;
        assert_eq!(state(&t, &r), ("Mudou depois da última cópia".into(), P.warn));
        assert_eq!([size(&t, 1, 2048.0, false), size(&t, 0, 0.0, true), size(&t, 0, 0.0, false)], ["1 arquivo, 2 KB", "registro do Windows", "nenhum arquivo agora"]);
        r.versions[0].info.registry = vec![Default::default()];
        assert!(before(&t, &r, 0, vec![r"C:\a".into()]).contains(":\nC:\\a\nRegistro do Windows\n\n"));
    }
    #[test]
    fn a_choice_made_before_the_file_was_read_is_kept() {
        use dh_core::Page as _;
        let _one = crate::testing::ONE_BACKUP.lock().unwrap_or_else(|e| e.into_inner());
        assert!(settings::testing());
        let file = settings::data_dir().join("saves.json");
        let _ = std::fs::remove_file(&file);
        let (ctx, t) = (Context::default(), I18n::new(dh_core::i18n::Lang::En));
        let mut p = Page::default();
        assert!(!dh_core::Page::choose(&mut p, true, &t, &ctx) && p.background(&t).is_none());
        p.start(&ctx);
        let until = |f: &mut dyn FnMut() -> bool| assert!((0..2000).any(|_| f() || { std::thread::sleep(std::time::Duration::from_millis(5)); false }));
        until(&mut || p.background(&t).is_some()); // without being shown
        until(&mut || dh_core::Page::choose(&mut p, true, &t, &ctx));
        assert!(p.background(&t).unwrap().on && std::fs::read_to_string(&file).unwrap().contains(r#""autoOnExit": true"#));
        std::fs::remove_file(file).unwrap();
    }
}
