//! Library: covers, playtime, launch with a profile, import from the stores.
use crate::discover::{self, Found};
use crate::fsx::{self, Fail, Res, fail};
use crate::library::{self, Game, Library, Profile};
use crate::optiscaler::{self, Choice, Gpu};
use crate::say::{Say, fill};
use crate::{covers, launch, optiscaler_page, saves};
use dh_core::Cx;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::{self, RichText, TextureHandle, Ui, vec2};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Default)]
enum View {
    #[default]
    Grid,
    Edit(Box<Game>, u8),
    Found(Vec<(Found, bool)>),
}
enum Event {
    Opened(String, Vec<Fail>),
    Closed(String, Res<Duration>, Res<Option<saves::Done>>),
}
type Cover = Option<([usize; 2], Vec<u8>, Option<PathBuf>)>;

#[derive(Default)]
pub struct Page {
    lib: Option<Library>,
    load: Job<Res<Library>>,
    unread: Option<Fail>,
    view: View,
    query: String,
    covers: HashMap<String, Option<TextureHandle>>,
    cover: Job<(String, Cover)>,
    find: Job<Vec<Found>>,
    file: Job<Option<PathBuf>>,
    /// Which field the chosen file or folder is for.
    field: u8,
    events: Option<mpsc::Receiver<Event>>,
    remove: Option<(String, String)>,
    say: Say,
}

fn hours(t: &I18n, secs: u64) -> String {
    if secs < 3600 { format!("{} {}", secs / 60, t.t("library.time.min")) } else { format!("{} {}", t.num(secs as f64 / 3600.0, 1), t.t("library.time.hrs")) }
}

/// Everything around one game: OptiScaler before, the profile during, the save backup after.
fn session(g: Game, gpu: Gpu, tx: mpsc::Sender<Event>, ctx: egui::Context) {
    let _busy = dh_core::proc::Busy::new("o acompanhamento do jogo aberto (horas, perfil e backup do save)", "following the open game (playtime, profile and save backup)");
    let mut early = vec![];
    if g.optiscaler.enabled && g.optiscaler.apply_on_launch {
        let dir = Some(g.optiscaler.target_dir.trim()).filter(|d| !d.is_empty()).map(PathBuf::from);
        let exe = Path::new(&g.exe_path);
        let r = match fsx::anticheat_near(dir.as_deref().or(exe.parent()).unwrap_or(exe)) {
            Some(a) => Err(fail("Este jogo tem anti-cheat, então o OptiScaler não é instalado sozinho:", "This game has an anti-cheat, so OptiScaler is not installed on its own:").with(a)),
            None => optiscaler::apply(exe, dir.as_deref(), &Choice::from(&g.optiscaler), gpu, true).map(|_| ()),
        };
        early.extend(r.err());
    }
    let (n, tx2, c2) = (g.name.clone(), tx.clone(), ctx.clone());
    let r = launch::play(&g, move |failed| {
        early.extend(failed);
        let _ = tx2.send(Event::Opened(n, early));
        c2.request_repaint();
    });
    // a game that stays open may be writing its save
    let s = if r.is_ok() && !launch::left() { saves::after_game(&g.name, Path::new(&g.exe_path)) } else { Ok(None) };
    let _ = tx.send(Event::Closed(g.name, r, s));
    ctx.request_repaint();
}

impl dh_core::Page for Page {
    fn start(&mut self, _: &egui::Context) {
        std::thread::spawn(launch::revert_leftovers);
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("library.title"), t.t("library.subtitle"));
        if let Some(e) = &self.unread {
            ui::notice(ui, P.bad, &e.text(t));
            if ui::button(ui, t.tx("Tentar de novo", "Try again"), true).clicked() {
                self.unread = None;
            }
            return;
        }
        if self.lib.is_none() && !self.load.running() {
            self.load.start(ui.ctx(), library::get);
        }
        if let Some(r) = self.load.poll() {
            match crate::say::settle(r) {
                Ok(l) => self.lib = Some(l),
                Err(e) => self.unread = Some(e),
            }
            ui.ctx().request_repaint();
        }
        self.events(t);
        self.picked(t);
        self.say.show(ui);
        let Some(lib) = self.lib.clone() else {
            dh_core::ui::spinner(ui);
            return;
        };
        match std::mem::take(&mut self.view) {
            View::Grid => self.grid(ui, cx, &lib),
            View::Edit(g, tab) => self.edit(ui, t, g, tab),
            View::Found(l) => self.found(ui, t, l),
        }
        if let Some((id, name)) = &self.remove {
            if let Some(yes) = ui::confirm(ui.ctx(), t, "game-remove", &format!("{} {name}?", t.tx("Tirar da biblioteca:", "Remove from the library:")), t.tx("Só o atalho e as horas jogadas saem daqui. O jogo e os saves continuam no PC.", "Only the shortcut and the playtime are removed. The game and its saves stay on the PC."), t.t("library.remove")) {
                if yes {
                    let id = id.clone();
                    self.change(t, |l| {
                        l.games.retain(|g| g.id != id);
                        Ok(())
                    });
                    self.view = View::Grid;
                }
                self.remove = None;
            }
        }
    }
}

impl Page {
    fn change<T>(&mut self, t: &I18n, f: impl FnOnce(&mut Library) -> Res<T>) -> Option<T> {
        let r = library::change(f);
        self.lib = Some(library::all());
        r.map_err(|e| self.say.bad(t, &e)).ok()
    }
    fn events(&mut self, t: &I18n) {
        let mut over = false;
        for e in self.events.iter().flat_map(|r| r.try_iter()).collect::<Vec<_>>() {
            self.lib = Some(library::all());
            match e {
                Event::Opened(n, f) if f.is_empty() => self.say.ok(format!("{n} {}", t.tx("aberto.", "opened."))),
                Event::Opened(n, f) => self.say.warn(format!("{n} {}\n{}", t.tx("aberto, com avisos:", "opened, with warnings:"), f.iter().map(|f| f.text(t)).collect::<Vec<_>>().join("\n"))),
                Event::Closed(n, r, s) => {
                    over = true;
                    match (r, s) {
                        (Err(e), _) => self.say.bad(t, &e),
                        (Ok(_), Err(e)) => self.say.warn(format!("{n}: {} {}", t.tx("o backup automático do save falhou.", "the automatic save backup failed."), e.text(t))),
                        (Ok(d), Ok(b)) => self.say.ok(format!("{n}: {}{}", hours(t, d.as_secs()), match b {
                            Some(saves::Done::New { .. }) => t.tx(". Save guardado.", ". Save backed up."),
                            Some(saves::Done::Nothing) => t.tx(". Nenhum save conhecido para guardar; adicione a pasta dele em Backup de Saves.", ". No known save to back up; add its folder in Save Backup."),
                            _ => "",
                        })),
                    }
                }
            }
        }
        if over {
            self.events = None;
        }
    }
    fn picked(&mut self, t: &I18n) {
        let Some(Ok(Some(p))) = self.file.poll() else { return };
        let s = p.display().to_string();
        match (&mut self.view, self.field) {
            (View::Edit(g, _), 1) => g.exe_path = s,
            (View::Edit(g, _), 2) => g.working_dir = s,
            (View::Edit(g, _), 3) => g.cover_path = s,
            (View::Edit(g, _), 4) => g.optiscaler.target_dir = s,
            (View::Grid, 0) => {
                let name = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                match Game::from_exe(&name, &p).tidy() {
                    Ok(g) => self.view = View::Edit(Box::new(g), 0),
                    Err(e) => self.say.bad(t, &e),
                }
            }
            _ => {}
        }
    }
    fn choose(&mut self, ctx: &egui::Context, t: &I18n, field: u8) {
        self.field = field;
        let title = match field {
            0 | 1 => t.t("library.dialog.exe"),
            3 => t.tx("Escolha a imagem da capa", "Choose the cover image"),
            4 => t.tx("Escolha a pasta onde instalar o OptiScaler", "Choose the folder to install OptiScaler in"),
            _ => t.t("library.dialog.dir"),
        }.to_string();
        self.file.start(ctx, move || {
            let d = rfd::FileDialog::new().set_title(title);
            match field {
                0 | 1 => d.add_filter(".exe", &["exe"]).pick_file(),
                3 => d.add_filter("PNG, JPG, WebP", &["png", "jpg", "jpeg", "webp"]).pick_file(),
                _ => d.pick_folder(),
            }
        });
    }

    /// One cover at a time: from disk when known, else looked up by Steam id or name.
    fn load_covers(&mut self, ctx: &egui::Context, games: &[&Game]) {
        if let Some(Ok((id, c))) = self.cover.poll() {
            let tex = c.map(|(size, rgba, found)| {
                if let Some(f) = found {
                    // remembered, so the next start does not look it up again
                    let _ = library::change(|l| {
                        if let Some(g) = l.games.iter_mut().find(|g| g.id == id && g.cover_path.is_empty()) {
                            g.cover_path = f.display().to_string();
                        }
                        Ok(())
                    });
                }
                ctx.load_texture(format!("cover-{id}"), egui::ColorImage::from_rgba_unmultiplied(size, &rgba), Default::default())
            });
            self.covers.insert(id, tex);
        }
        if self.cover.running() {
            return;
        }
        if let Some(g) = games.iter().find(|g| !self.covers.contains_key(&g.id)) {
            let g = (*g).clone();
            self.cover.start(ctx, move || {
                let has = Some(PathBuf::from(&g.cover_path)).filter(|p| p.is_file());
                let new = if has.is_none() { covers::find(&g.name, &g.steam_app_id) } else { None };
                let c = has.or(new.clone()).and_then(|p| covers::decode(&p)).map(|(s, b)| (s, b, new));
                (g.id, c)
            });
        }
    }

    fn grid(&mut self, ui: &mut Ui, cx: &mut Cx, lib: &Library) {
        let t = cx.t;
        if let Some(Ok(l)) = self.find.poll() {
            let have: HashSet<String> = lib.games.iter().map(|g| fsx::key(&g.exe_path)).collect();
            let l: Vec<_> = l.into_iter().filter(|f| f.exe.as_ref().is_some_and(|e| !have.contains(&fsx::key(e)))).map(|f| (f, true)).collect();
            if l.is_empty() {
                self.say.ok(t.tx("Nenhum jogo novo encontrado nas lojas.", "No new game found in the stores."));
            } else {
                self.view = View::Found(l);
            }
        }
        ui.horizontal(|ui| {
            if ui::primary(ui, t.t("library.btn.add"), !self.file.running()).clicked() {
                self.choose(ui.ctx(), t, 0);
            }
            if ui::button(ui, t.t(if self.find.running() { "library.btn.discovering" } else { "library.btn.discover" }), !self.find.running()).clicked() {
                self.say.clear();
                self.find.start(ui.ctx(), discover::all);
            }
            if self.find.running() {
                dh_core::ui::spinner(ui);
            }
            ui.add(egui::TextEdit::singleline(&mut self.query).hint_text(t.t("library.search.placeholder")).desired_width(ui.available_width().min(320.0)));
        });
        let playing = launch::now();
        if let Some(p) = &playing {
            ui::notice(ui, P.ok, &format!("{} {} ({})", t.tx("Jogando:", "Playing:"), p.name, hours(t, p.since.elapsed().as_secs())));
            let help = t.tx("Use se o jogo já fechou e um launcher ficou aberto. Guarda o tempo até aqui e desfaz o perfil; nenhum programa é fechado.", "Use it when the game has closed and a launcher stayed open. Keeps the time so far and undoes the profile; no program is closed.");
            if ui::button(ui, t.tx("Encerrar acompanhamento", "Stop following"), !launch::left()).on_hover_text(help).clicked() {
                launch::leave();
            }
            ui.ctx().request_repaint_after(Duration::from_secs(60));
        }
        let q = self.query.trim().to_lowercase();
        let mut games: Vec<&Game> = lib.games.iter().filter(|g| q.is_empty() || g.name.to_lowercase().contains(&q) || g.tags.iter().any(|x| x.to_lowercase().contains(&q))).collect();
        games.sort_by(|a, b| b.last_played_at.cmp(&a.last_played_at).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        if games.is_empty() {
            ui.add_space(24.0);
            if q.is_empty() {
                ui::section(ui, t.t("library.empty.title"));
                ui::help(ui, t.t("library.empty.desc"));
            } else {
                ui::help(ui, &format!("{} \"{}\".", t.t("library.empty.noMatch"), self.query.trim()));
            }
            return;
        }
        self.load_covers(ui.ctx(), &games);
        ui.add_space(4.0);
        let w = 158.0;
        let cols = ((ui.available_width() + 14.0) / (w + 14.0)).floor().max(1.0) as usize;
        let gpu = optiscaler::gpu(cx.sensors.snapshot().main_gpu().map_or("", |g| g.name.as_str()));
        egui::Grid::new("games").spacing([14.0, 18.0]).show(ui, |ui| {
            for (i, g) in games.iter().enumerate() {
                ui.vertical(|ui| {
                    ui.set_width(w);
                    let (r, _) = ui.allocate_exact_size(vec2(w, w * 1.5), egui::Sense::hover());
                    match self.covers.get(&g.id) {
                        Some(Some(tex)) => {
                            egui::Image::new(tex).fit_to_exact_size(r.size()).corner_radius(8.0).paint_at(ui, r);
                        }
                        c => {
                            ui.painter().rect_filled(r, 8.0, P.card);
                            ui::icon_at(ui, "Gamepad2", r.center(), 34.0, if c.is_some() { P.muted } else { P.faint });
                        }
                    }
                    ui.add(egui::Label::new(RichText::new(&g.name).font(theme::medium(13.0)).color(P.strong)).truncate()).on_hover_text(&g.name);
                    ui.label(RichText::new(if g.play_count == 0 { t.tx("nunca aberto aqui", "never opened here").into() } else { hours(t, g.playtime_seconds) }).size(11.5).color(P.muted));
                    ui.horizontal(|ui| {
                        // the name goes to screen readers: many buttons here share the same text
                        let b = ui::button(ui, t.t("library.play"), playing.is_none() && self.events.is_none());
                        b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} {}", t.t("library.play"), g.name)));
                        if b.clicked() {
                            let (tx, rx) = mpsc::channel();
                            self.events = Some(rx);
                            self.say.ok(t.t("library.launching"));
                            let (g, c) = ((*g).clone(), ui.ctx().clone());
                            std::thread::spawn(move || session(g, gpu, tx, c));
                        }
                        let e = ui::button(ui, t.tx("Editar", "Edit"), true);
                        e.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{} {}", t.tx("Editar", "Edit"), g.name)));
                        if e.clicked() {
                            self.say.clear();
                            self.view = View::Edit(Box::new((*g).clone()), 0);
                        }
                    });
                });
                if (i + 1) % cols == 0 {
                    ui.end_row();
                }
            }
        });
    }

    fn found(&mut self, ui: &mut Ui, t: &I18n, mut l: Vec<(Found, bool)>) {
        ui::section(ui, &fill(t.t("library.discovery.found"), &[("count", &l.len().to_string())]));
        let mut all = l.iter().all(|x| x.1);
        if dh_core::ui::check(ui, &mut all, t.t("library.discovery.selectAll")).changed() {
            l.iter_mut().for_each(|x| x.1 = all);
        }
        ui::card(ui, |ui| {
            for (f, on) in &mut l {
                ui.horizontal(|ui| {
                    dh_core::ui::check(ui, on, &f.name);
                    ui.label(RichText::new(f.store).color(P.muted));
                    ui.add(egui::Label::new(RichText::new(f.exe.as_ref().map(|e| e.display().to_string()).unwrap_or_default()).size(11.5).color(P.faint)).truncate());
                });
            }
        });
        let n = l.iter().filter(|x| x.1).count();
        let (go, back) = ui.horizontal(|ui| (ui::primary(ui, &format!("{} ({n})", t.t("library.discovery.import")), n > 0).clicked(), ui::button(ui, t.t("library.discovery.cancel"), true).clicked())).inner;
        if go {
            let new = l.iter().filter(|x| x.1).filter_map(|(f, _)| {
                let mut g = Game::from_exe(&f.name, f.exe.as_ref()?);
                g.steam_app_id = f.app_id.clone();
                Some(g)
            }).collect();
            if let Some(n) = self.change(t, |l| Ok(l.add_new(new))) {
                self.say.ok(format!("{n} {}", t.tx("jogos adicionados.", "games added.")));
            }
        } else if !back {
            self.view = View::Found(l);
        }
    }

    fn edit(&mut self, ui: &mut Ui, t: &I18n, mut g: Box<Game>, mut tab: u8) {
        let known = self.lib.as_ref().is_some_and(|l| l.get(&g.id).is_some());
        ui::section(ui, t.t(if known { "library.editGame" } else { "library.newGame" }));
        ui::tabs(ui, &mut tab, &[(0, t.t("library.tab.general")), (1, t.t("library.tab.profiles")), (2, t.t("library.tab.optiscaler"))]);
        let mut pick = None;
        ui::card(ui, |ui| match tab {
            0 => {
                let mut line = |ui: &mut Ui, label: &str, v: &mut String, field: Option<u8>| {
                    let l = ui.label(label);
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(v).desired_width(ui.available_width() - 110.0)).labelled_by(l.id);
                        if let Some(f) = field {
                            if ui::button(ui, t.t("dllinjector.browse"), !self.file.running()).clicked() {
                                pick = Some(f);
                            }
                        }
                    });
                };
                line(ui, t.t("library.form.name"), &mut g.name, None);
                line(ui, t.t("library.form.exe"), &mut g.exe_path, Some(1));
                line(ui, t.t("library.form.args"), &mut g.args, None);
                let mut tags = g.tags.join(",");
                line(ui, t.t("library.form.tags"), &mut tags, None);
                g.tags = tags.split(',').map(str::to_string).collect(); // tidied when saved, so a space can be typed
                dh_core::ui::fold(t.tx("Avançado", "Advanced")).show(ui, |ui| {
                    line(ui, t.t("library.form.workingDir"), &mut g.working_dir, Some(2));
                    line(ui, t.t("library.form.steamAppId"), &mut g.steam_app_id, None);
                    line(ui, t.tx("Capa (imagem)", "Cover (image)"), &mut g.cover_path, Some(3));
                });
            }
            1 => profiles(ui, t, &mut g),
            _ => {
                ui::help(ui, t.t("library.optiscaler.desc"));
                dh_core::ui::check(ui, &mut g.optiscaler.enabled, t.t("library.optiscaler.enable"));
                ui.add_enabled_ui(g.optiscaler.enabled, |ui| {
                    dh_core::ui::check(ui, &mut g.optiscaler.apply_on_launch, t.t("library.optiscaler.applyOnLaunch"));
                    let mut c = Choice::from(&g.optiscaler);
                    optiscaler_page::choices(ui, t, &mut c);
                    c.store(&mut g.optiscaler);
                    let l = ui.label(t.t("library.optiscaler.targetDir"));
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(&mut g.optiscaler.target_dir).hint_text(t.t("library.optiscaler.targetDirPlaceholder")).desired_width(ui.available_width() - 110.0)).labelled_by(l.id);
                        if ui::button(ui, t.t("dllinjector.browse"), !self.file.running()).clicked() {
                            pick = Some(4);
                        }
                    });
                });
            }
        });
        let (save, cancel, del) = ui.horizontal(|ui| (ui::primary(ui, t.t("library.save"), true).clicked(), ui::button(ui, t.t("library.cancel"), true).clicked(), known && ui::danger(ui, t.t("library.remove"), true).clicked())).inner;
        if del {
            self.remove = Some((g.id.clone(), g.name.clone()));
        }
        if cancel {
            self.say.clear();
            return;
        }
        if save {
            self.say.clear();
            let new = (*g).clone();
            if let Some(id) = self.change(t, |l| l.upsert(new)) {
                self.covers.remove(&id);
                return;
            }
        }
        self.view = View::Edit(g, tab);
        if let Some(f) = pick {
            self.choose(ui.ctx(), t, f);
        }
    }
}

fn profiles(ui: &mut Ui, t: &I18n, g: &mut Game) {
    ui::help(ui, t.tx("O perfil marcado como padrão vale enquanto o jogo está aberto. Ao fechar, tudo volta a ser como era.", "The profile marked as default applies while the game is open. When it closes, everything goes back to what it was."));
    let mut gone = None;
    for p in &mut g.profiles {
        ui.push_id(&p.id, |ui| {
            ui.separator();
            ui.horizontal(|ui| {
                let l = ui.label(t.t("library.profile.name"));
                ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(220.0)).labelled_by(l.id);
                dh_core::ui::radio(ui, &mut g.default_profile_id, p.id.clone(), t.t("library.profile.default"));
                if ui::button(ui, t.t("library.profiles.remove"), true).clicked() {
                    gone = Some(p.id.clone());
                }
            });
            dh_core::ui::check(ui, &mut p.power_plan_high, t.tx("Plano de energia de alto desempenho", "High performance power plan"));
            dh_core::ui::check(ui, &mut p.process_priority_high, t.tx("Prioridade alta para o jogo", "High priority for the game"));
            dh_core::ui::check(ui, &mut p.gpu_high_performance, t.tx("Usar a placa de vídeo mais rápida", "Use the fastest graphics card"));
            dh_core::ui::check(ui, &mut p.disable_fullscreen_optimizations, t.tx("Desligar as otimizações de tela cheia do Windows", "Turn off Windows fullscreen optimizations"));
            dh_core::ui::check(ui, &mut p.disable_mouse_acceleration, t.tx("Desligar a aceleração do mouse", "Turn off mouse acceleration"));
        });
    }
    if let Some(id) = gone {
        g.profiles.retain(|p| p.id != id);
        if g.default_profile_id == id {
            g.default_profile_id = g.profiles.first().map(|p| p.id.clone()).unwrap_or_default();
        }
    }
    if ui::button(ui, t.t("library.profiles.add"), g.profiles.len() < 20).clicked() {
        let p = Profile { id: library::new_id(), name: format!("{} {}", t.tx("Perfil", "Profile"), g.profiles.len() + 1), ..Default::default() };
        if g.profiles.is_empty() {
            g.default_profile_id = p.id.clone();
        }
        g.profiles.push(p);
    }
    ui::help(ui, t.tx("Ajustes de rede, limpeza de memória e ping do perfil antigo ficam no Latency Guardian.", "Network tweaks, memory cleaning and ping of the old profile live in the Latency Guardian."));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::harness;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn grid_and_editor() {
        let mut g = Game::from_exe("Alpha", Path::new(r"C:\Games\alpha.exe")).tidy().unwrap();
        g.playtime_seconds = 5400;
        g.play_count = 2;
        let b = Game::from_exe("Beta", Path::new(r"C:\Games\beta.exe")).tidy().unwrap();
        let covers = [(g.id.clone(), None), (b.id.clone(), None)].into();
        let mut h = harness(Page { lib: Some(Library { games: vec![b, g], imported: true }), covers, ..Default::default() });
        h.step();
        h.get_by_label("1,5 hrs");
        h.get_by_label("Jogar Beta");
        h.get_by_label("Editar Alpha").click();
        h.step();
        h.step();
        h.get_by_label("Perfis & Latência").click();
        h.step();
        h.step();
        h.get_by_label("Novo").click();
        h.step();
        h.step();
        let View::Edit(g, 1) = &h.state().view else { panic!() };
        assert!(g.name == "Alpha" && g.profiles.iter().any(|p| p.id == g.default_profile_id));
        h.get_by_label("Cancelar").click();
        h.step();
        h.step();
        assert!(matches!(h.state().view, View::Grid));
        h.state_mut().query = "bet".into();
        h.step();
        assert!(h.query_by_label("Editar Alpha").is_none());
        h.get_by_label("Editar Beta");
    }
}
