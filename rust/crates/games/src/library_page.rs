//! The library: the games of this PC by their art, one click from playing and from what DarkHub does for each of them.
use crate::discover::STORES;
use crate::fsx::{self, Fail, Res};
use crate::game_page::{self, Do, ago, store_name, time};
use crate::launch::{self, Event, Playing};
use crate::library::{self, Game, Library};
use crate::say::{Say, fill, settle};
use crate::{art, optiscaler, playtime, saves};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Ask, Job};
use dh_core::work::Stream;
use dh_core::{Cx, motion, nav, settings, sys};
use eframe::egui::{self, Align, Color32, Context, CornerRadius, FontId, Id, Key, Layout, Modifiers, Pos2, Rect, Response, RichText, Role, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Default, Debug)]
enum Order {
    #[default]
    Recent,
    Name,
    Most,
    Size,
}
/// How the person likes to see the games. Kept.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
struct View {
    order: Order,
    /// Width of a cover.
    size: f32,
    /// Hours of play after which a pause is suggested; 0: never.
    rest: u32,
}
impl Default for View {
    fn default() -> Self {
        Self { order: Order::Recent, size: 168.0, rest: 0 }
    }
}
/// Which games are in sight.
#[derive(Clone, PartialEq, Default, Debug)]
enum Only {
    #[default]
    All,
    /// Empty: added by hand.
    Store(String),
    Hidden,
}
/// What was done to the library, by id or by name.
enum Did {
    Added(String),
    Hidden(String),
    Removed(String),
    Shown(String),
}

#[derive(Default)]
pub struct Page {
    /// The library, the choices of this page and whether the file could be read.
    load: Job<(Res<Arc<Library>>, View)>,
    ready: bool,
    unread: Option<Fail>,
    view: View,
    kept: View,
    query: String,
    only: Only,
    /// What these choices show of this library, made again only when one of them changes.
    shown: Option<(Arc<Library>, (String, Only, Order), Vec<usize>)>,
    /// The stores are read once each time the page opens or the person comes back to the window.
    looked: bool,
    /// The next time is by the button: also the folders where there was no game before.
    asked_for: bool,
    finding: Stream<Res<()>>,
    /// One for each game that was opened: the save of the last one may still be copied when another opens.
    run: Vec<Stream<Event>>,
    change: Job<Res<Did>>,
    file: Ask<PathBuf>,
    /// Chosen by the person: it is in front.
    picked: String,
    /// The games in front, now and before, and how many times it changed.
    front: [String; 2],
    turns: usize,
    /// What the keyboard was on in the last frame.
    focus: Option<Id>,
    game: Option<game_page::Page>,
    /// Program of the game another page wants to see.
    want: Option<String>,
    /// Where the page goes, and where the covers were when a game was opened.
    jump: Option<f32>,
    back: f32,
    days: playtime::Kept,
    remove: Option<(String, String)>,
    say: Say,
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &Context) {
        std::thread::spawn(launch::leftovers);
        // here, because the app starts every page even when nobody opens it
        crate::pictures::start();
        self.read(ctx);
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        let (typed, open) = (self.game.as_mut().and_then(game_page::Page::unsaved), launch::now().is_some());
        (open || typed.is_some()).then(|| Box::new(move || {
            _ = typed.map(game_page::write);
            launch::end();
        }) as Box<dyn FnOnce() + Send>)
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.looked = false;
        if let Some(g) = &mut self.game {
            g.leave();
        }
        // what was new was seen
        if library::shared().is_some_and(|l| l.games.iter().any(|g| g.is_new)) {
            std::thread::spawn(|| library::change(|l| {
                l.games.iter_mut().for_each(|g| g.is_new = false);
                Ok(())
            }));
        }
    }
    fn open_tab(&mut self, tab: &str) {
        match tab.split_once(':') {
            Some(("game", exe)) => self.want = Some(exe.into()),
            Some(("find", q)) => (self.game, self.query) = (None, q.into()),
            _ => {}
        }
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        if let Some(p) = launch::now() {
            return Some(if p.waiting { (t.tx("Abrindo {n}", "Opening {n}"), P.corona) } else { (t.tx("Jogando {n}", "Playing {n}"), P.ok) }).map(|(s, c)| (s.replace("{n}", &p.name), c));
        }
        let n = library::shared()?.games.iter().filter(|g| !g.hidden).count();
        (n > 0).then(|| (count(t, n), P.muted))
    }
    fn widget(&mut self, ui: &mut Ui, cx: &mut Cx) {
        self.news(ui.ctx(), cx.t);
        let Some(l) = library::shared().filter(|_| self.ready) else { return };
        self.find(ui.ctx());
        let open = launch::now();
        if let Some(ask) = shelf(ui, cx.t, &l, open.as_ref()) {
            if let Do::Open(id) = &ask && let Some(g) = l.get(id) {
                nav::go_to(cx, "library", &format!("game:{}", g.exe_path));
            } else {
                self.act(ui, cx, &l, ask);
            }
        }
        self.say.show(ui);
        self.asked(ui, cx.t);
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.news(ui.ctx(), t);
        if let Some(e) = &self.unread {
            ui::head(ui, t, |_| {});
            if ui::waiting(ui, t, Some(&e.text(t)), 0, 0.0) {
                self.unread = None;
            }
            return;
        }
        let Some(l) = library::shared().filter(|_| self.ready) else { return coming(ui, self.view.size) };
        self.find(ui.ctx());
        if let Some(g) = self.want.take().and_then(|exe| l.games.iter().find(|g| fsx::key(&g.exe_path) == fsx::key(&exe))) {
            self.enter(g);
            self.back = 0.0;
        }
        let open = launch::now();
        let (top, jump) = (ui.max_rect().top(), self.jump.take());
        let ask = match &mut self.game {
            Some(p) if l.get(&p.id).is_some() => {
                // Escape first leaves the field, the menu or the question that is open
                let free = !p.typing && self.remove.is_none() && !egui::Popup::is_any_open(ui.ctx());
                let back = free && ui::back_keys(ui);
                p.show(ui, cx, &l, open.as_ref(), &self.say).or(back.then_some(Do::Back))
            }
            _ => {
                self.game = None;
                self.all(ui, t, &l, open.as_ref())
            }
        };
        if let Some(ask) = ask {
            if let Do::Open(_) = ask {
                self.back = game_page::place(ui, top);
            }
            self.act(ui, cx, &l, ask);
        }
        if let Some(y) = jump {
            game_page::jump(ui, top, y);
        }
        self.drops(ui);
        self.asked(ui, t);
    }
}

impl Page {
    fn read(&mut self, ctx: &Context) {
        self.load.start(ctx, || (library::get(), settings::load("library-view")));
    }
    /// What the threads have to say.
    fn news(&mut self, ctx: &Context, t: &I18n) {
        if !self.ready && self.unread.is_none() && !self.load.running() {
            self.read(ctx);
        }
        if let Some(r) = self.load.poll() {
            match r {
                Ok((Ok(_), v)) => {
                    (self.view, self.ready) = (View { size: v.size.clamp(120.0, 260.0), ..v }, true);
                    self.kept = self.view.clone();
                    playtime::set_rest(self.view.rest);
                }
                Ok((Err(e), _)) => self.unread = Some(e),
                Err(()) => self.unread = settle::<()>(Err(())).err(),
            }
        }
        let finding = self.finding.running();
        for r in self.finding.poll() {
            if let Err(e) = r {
                self.say.bad(t, &e);
            }
        }
        let mut died = finding && !self.finding.running() && self.finding.died();
        for mut run in std::mem::take(&mut self.run) {
            run.poll().into_iter().for_each(|e| self.event(t, e));
            if run.running() {
                self.run.push(run);
            } else {
                died |= run.died();
            }
        }
        if died {
            self.say.bad(t, &settle::<()>(Err(())).unwrap_err());
        }
        if let Some(r) = self.change.poll() {
            match settle(r) {
                Ok(Did::Added(id)) => {
                    self.game = None;
                    (self.picked, self.only, self.jump) = (id, Only::All, Some(0.0));
                    self.query.clear();
                    self.say.clear();
                }
                Ok(Did::Hidden(n)) => self.say.ok(fill(t.tx("{n} foi para Ocultos.", "{n} moved to Hidden."), &[("n", &n)])),
                Ok(Did::Removed(n)) => self.say.ok(fill(t.tx("{n} saiu da biblioteca.", "{n} left the library."), &[("n", &n)])),
                Ok(Did::Shown(n)) => self.say.ok(fill(t.tx("{n} voltou para a biblioteca.", "{n} is back in the library."), &[("n", &n)])),
                Err(e) => self.say.bad(t, &e),
            }
        }
        if let Some(f) = self.file.poll() {
            self.add(ctx, vec![f]);
        }
    }
    fn event(&mut self, t: &I18n, e: Event) {
        match e {
            Event::Opened(_, fails) if fails.is_empty() => self.say.clear(),
            Event::Opened(n, fails) => self.say.warn(format!("{}\n{}", fill(t.tx("{n} aberto, com avisos:", "{n} opened, with warnings:"), &[("n", &n)]), fails.iter().map(|f| f.text(t)).collect::<Vec<_>>().join("\n"))),
            Event::Closed(_, Err(e), _) => self.say.bad(t, &e),
            Event::Closed(_, Ok(d), _) if d.is_zero() => self.say.clear(),
            Event::Closed(n, Ok(_), Err(e)) => self.say.warn(format!("{n}: {} {}", t.tx("o backup automático do save falhou.", "the automatic save backup failed."), e.text(t))),
            Event::Closed(n, Ok(d), Ok(b)) => self.say.ok(format!("{n}: {}{}", time(t, d.as_secs()), match b {
                Some(saves::Done::New { .. }) => t.tx(". Save guardado.", ". Save backed up."),
                Some(saves::Done::Nothing) => t.tx(". Nenhum save conhecido para guardar; adicione a pasta dele em Backup de saves.", ". No known save to back up; add its folder in Save backup."),
                _ => ".",
            })),
        }
    }
    /// Reads the stores again. Not while a game is open: nothing of ours may take from it.
    fn find(&mut self, ctx: &Context) {
        if ctx.input(|i| i.events.contains(&egui::Event::WindowFocused(true))) {
            self.looked = false; // something may have been installed meanwhile
        }
        if !self.looked && !self.finding.running() && launch::now().is_none() {
            self.looked = true;
            art::again();
            let all = std::mem::take(&mut self.asked_for);
            self.finding.start(ctx, move |out| {
                dh_core::work::quiet();
                library::refresh(all, |r| _ = out.send(r));
            });
        }
    }
    fn change(&mut self, ctx: &Context, did: Did, f: impl FnOnce(&mut Library) + Send + 'static) {
        self.change.start(ctx, move || library::change(|l| {
            f(l);
            Ok(did)
        }));
    }
    fn add(&mut self, ctx: &Context, files: Vec<PathBuf>) {
        self.change.start(ctx, move || {
            // one that is no game does not keep the others out
            let (mut last, mut bad) = (None, None);
            for f in files {
                match game_page::add(&f) {
                    Ok(id) => last = Some(id),
                    Err(e) => bad = Some(e),
                }
            }
            bad.map_or(Ok(Did::Added(last.unwrap_or_default())), Err)
        });
    }
    fn choose(&mut self, ctx: &Context, t: &I18n) {
        if !self.file.running() {
            let title = t.tx("Programa ou atalho do jogo", "The game's program or shortcut").to_string();
            self.file.open(ctx, move |d| d.set_title(title).add_filter("exe, lnk, url", &["exe", "lnk", "url"]).pick_file());
        }
    }
    fn enter(&mut self, g: &Game) {
        self.picked = g.id.clone();
        self.front = [g.id.clone(), g.id.clone()]; // back from its page the art is already there
        self.game = Some(game_page::Page::new(g));
        self.jump = Some(0.0);
        self.say.clear();
    }

    fn act(&mut self, ui: &Ui, cx: &mut Cx, l: &Library, ask: Do) {
        let (ctx, t) = (ui.ctx(), cx.t);
        match ask {
            Do::Play(id) => {
                let Some(g) = self.game.as_ref().filter(|p| p.id == id).and_then(|p| p.changed()).or_else(|| l.get(&id)).cloned() else { return };
                match launch::claim(&g) {
                    Ok(place) => {
                        self.say.clear();
                        self.picked = id;
                        let gpu = optiscaler::gpu(cx.sensors.snapshot().main_gpu().map_or("", |g| g.name.as_str()));
                        let mut run = Stream::default();
                        run.start(ctx, move |out| launch::follow(g, place, gpu, |e| _ = out.send(e)));
                        self.run.push(run);
                    }
                    Err(e) => {
                        // the one that is open comes to the front, with the way to leave it
                        self.picked = launch::now().map(|p| p.id).unwrap_or_default();
                        self.say.bad(t, &e);
                    }
                }
            }
            Do::Leave => launch::leave(),
            Do::Open(id) => {
                if let Some(g) = l.get(&id) {
                    self.enter(g);
                }
                ctx.request_repaint();
            }
            Do::Back => {
                self.game = None;
                self.jump = Some(self.back);
                ctx.request_repaint();
            }
            Do::Remove(id) => match l.get(&id) {
                Some(g) if g.store.is_empty() => self.remove = Some((id, g.name.clone())),
                Some(g) => {
                    self.game = None;
                    if self.picked == id {
                        self.picked.clear(); // it leaves the top of the page too
                    }
                    self.change(ctx, Did::Hidden(g.name.clone()), move |l| l.remove(&id));
                }
                None => {}
            },
            Do::Show(id) => {
                let name = l.get(&id).map(|g| g.name.clone()).unwrap_or_default();
                self.change(ctx, Did::Shown(name), move |l| {
                    if let Some(g) = l.games.iter_mut().find(|g| g.id == id) {
                        g.hidden = false;
                    }
                });
            }
            Do::Address(a) => _ = sys::open_address(&a),
            Do::Folder(d) => _ = sys::open_path(&d),
        }
    }
    /// The question before a game added by hand is erased.
    fn asked(&mut self, ui: &Ui, t: &I18n) {
        let Some((id, name)) = &self.remove else { return };
        let text = t.tx("Só o atalho e as horas jogadas saem daqui. O jogo e os saves continuam no PC.", "Only the shortcut and the playtime are removed. The game and its saves stay on the PC.");
        if let Some(yes) = ui::confirm(ui.ctx(), t, "game-remove", &fill(t.tx("Tirar {n} da biblioteca?", "Remove {n} from the library?"), &[("n", name)]), text, t.tx("Tirar", "Remove")) {
            if yes {
                let (id, name) = (id.clone(), name.clone());
                self.game = None;
                self.change(ui.ctx(), Did::Removed(name), move |l| l.remove(&id));
            }
            self.remove = None;
        }
    }
    /// Programs and shortcuts let go over the page.
    fn drops(&mut self, ui: &Ui) {
        let files: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !files.is_empty() {
            self.add(ui.ctx(), files);
        }
    }

    // -------------------------------------------------------- all the games
    fn all(&mut self, ui: &mut Ui, t: &I18n, l: &Arc<Library>, open: Option<&Playing>) -> Option<Do> {
        if l.games.iter().all(|g| g.hidden) && self.only != Only::Hidden {
            self.nothing(ui, t, l);
            return None;
        }
        let mut ask = self.hero(ui, t, l, open);
        self.say.show(ui);
        ui.add_space(6.0);
        // who is looking for a game wants the games
        if self.query.trim().is_empty() && self.only == Only::All {
            if let Some(id) = playtime::library(ui, t, l, self.days.get(l, open, None), &mut self.view.rest) {
                ask = Some(Do::Open(id));
            }
            ui.add_space(6.0);
        }
        self.tools(ui, t, l);
        ui.add_space(12.0);
        let by = (self.query.clone(), self.only.clone(), self.view.order);
        let shown = match self.shown.take() {
            Some(s) if Arc::ptr_eq(&s.0, l) && s.1 == by => s.2,
            _ => list(l, &by.0, &by.1, by.2),
        };
        if shown.is_empty() {
            let text = if self.query.trim().is_empty() { t.tx("Nenhum jogo aqui", "No game here").to_string() } else { fill(t.tx("Nenhum jogo com “{q}”", "No game with “{q}”"), &[("q", self.query.trim())]) };
            ui::empty(ui, "Search", &text, t.tx("A busca olha o nome, a loja, as etiquetas e o programa.", "The search looks at the name, the store, the tags and the program."), |ui| {
                if ui::button(ui, t.tx("Mostrar todos", "Show all"), true).clicked() {
                    self.query.clear();
                    self.only = Only::All;
                }
            });
        } else {
            // another selection fades in; typing must not blink
            let e = motion::changed(ui.ctx(), Id::unique("library-list"), self.view.order as usize + 8 * match &self.only { Only::All => 0, Only::Hidden => 1, Only::Store(s) => 2 + s.len() + s.bytes().next().map_or(0, usize::from) });
            motion::arriving(ui, e, 6.0, |ui| ask = self.grid(ui, t, &shown, l, open).or(ask.take()));
        }
        self.shown = Some((l.clone(), by, shown));
        ask
    }

    /// The game in front: its art, what is known of it and the button to play.
    fn hero(&mut self, ui: &mut Ui, t: &I18n, l: &Library, open: Option<&Playing>) -> Option<Do> {
        let now = front(l, &self.picked, open);
        let id = now.map_or("", |g| g.id.as_str());
        if self.front[0] != id {
            self.front = [id.to_string(), std::mem::take(&mut self.front[0])];
            self.turns += 1;
        }
        let e = motion::enter(ui.ctx(), Id::unique(("library-front", self.turns)), motion::SLOW);
        let inner = game_page::stage(ui, now, l.get(&self.front[1]), e);
        let g = now?;
        let mut ask = None;
        let art = ui.interact(inner.expand2(vec2(28.0, 20.0)), Id::unique("library-art"), Sense::click());
        art.widget_info(|| WidgetInfo::labeled(Role::Button, true, fill(t.tx("Detalhes de {n}", "Details of {n}"), &[("n", &g.name)])));
        let h = motion::on(ui.ctx(), art.id, art.hovered(), motion::FAST);
        ui.painter().rect_filled(art.rect, 0.0, P.strong.gamma_multiply(0.04 * h));
        if art.clicked() {
            ask = Some(Do::Open(g.id.clone()));
        }
        ui.scope_builder(UiBuilder::new().max_rect(inner.with_max_y(inner.top() + 34.0)).layout(Layout::left_to_right(Align::Center)), |ui| {
            ui::glyph(ui, "LibraryBig", P.violet, 34.0);
            ui.label(RichText::new(nav::name(t, "library")).font(theme::display(19.0)).color(P.strong));
            ui.label(RichText::new(count(t, l.games.iter().filter(|g| !g.hidden).count())).size(12.5).color(P.soft));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui::act(ui, "Plus", t.tx("Adicionar jogo", "Add a game"), !self.file.running()).clicked() {
                    self.choose(ui.ctx(), t);
                }
                self.again(ui, t);
            });
        });
        let last = l.games.iter().filter(|g| !g.hidden).map(Game::last).max().unwrap_or(0);
        let rest = if last > 0 && g.last() == last { t.tx("Último jogado", "Last played") } else { store_name(t, g) };
        let (facts, low) = (game_page::facts_line(t, g), game_page::low(inner));
        ui.scope(|ui| {
            ui.multiply_opacity(e);
            game_page::words(ui, inner.with_min_y(inner.top() + 40.0).with_max_y(inner.bottom() - 56.0), g, game_page::state(t, g, open, rest), if low { &[] } else { &facts });
        });
        ui.scope_builder(UiBuilder::new().max_rect(inner.with_min_y(inner.bottom() - 42.0)).layout(Layout::left_to_right(Align::Center)), |ui| {
            ask = game_page::controls(ui, t, g, open).or(ask.take());
            if ui::act(ui, "SlidersHorizontal", t.tx("Detalhes", "Details"), true).clicked() {
                ask = Some(Do::Open(g.id.clone()));
            }
            if low {
                game_page::beside(ui, &facts);
            }
        });
        ask
    }
    fn again(&mut self, ui: &mut Ui, t: &I18n) {
        if self.finding.running() {
            ui::spinner(ui).on_hover_text(t.tx("Lendo as lojas deste PC", "Reading the stores of this PC"));
        } else if launch::now().is_none() && (game_page::on_art(ui, "RefreshCw", t.tx("Atualizar", "Refresh")).on_hover_text("F5").clicked() || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F5))) {
            (self.looked, self.asked_for) = (false, true);
        }
    }

    fn nothing(&mut self, ui: &mut Ui, t: &I18n, l: &Library) {
        ui::head(ui, t, |ui| {
            if ui::again(ui, t, self.finding.running()) {
                (self.looked, self.asked_for) = (false, true);
            }
        });
        self.say.show(ui);
        if self.finding.running() {
            ui.horizontal(|ui| {
                ui::spinner(ui);
                ui.label(RichText::new(t.tx("Procurando os jogos das lojas deste PC", "Looking for the games of the stores on this PC")).color(P.soft));
            });
            ui.add_space(8.0);
            return bones(ui, self.view.size);
        }
        ui.add_space(30.0);
        ui::empty(ui, "Gamepad2", t.tx("Nenhum jogo por aqui ainda", "No games here yet"), t.tx("Os jogos da Steam, Epic, GOG, Xbox, Riot, Ubisoft, EA e Battle.net aparecem sozinhos.", "Games from Steam, Epic, GOG, Xbox, Riot, Ubisoft, EA and Battle.net show up by themselves."), |ui| {
            let hidden = l.games.len();
            if hidden > 0 && ui::act(ui, "EyeOff", &format!("{} {hidden}", t.tx("Ocultos", "Hidden")), true).clicked() {
                self.only = Only::Hidden;
            }
        });
        if ui::drop_zone(ui, "Plus", t.tx("Adicionar um jogo", "Add a game"), t.tx("Solte aqui o programa ou o atalho dele, ou clique para escolher", "Drop its program or its shortcut here, or click to choose")).clicked() {
            self.choose(ui.ctx(), t);
        }
    }

    /// Search, which games, in which order and how large.
    fn tools(&mut self, ui: &mut Ui, t: &I18n, l: &Library) {
        let mut kinds = vec![(Only::All, t.tx("Todos", "All").to_string())];
        let stores: Vec<&str> = STORES.into_iter().chain([""]).filter(|s| l.games.iter().any(|g| !g.hidden && g.store == *s)).collect();
        if stores.len() > 1 {
            kinds.extend(stores.iter().map(|s| (Only::Store(s.to_string()), if s.is_empty() { t.tx("Adicionados", "Added") } else { s }.to_string())));
        }
        let hidden = l.games.iter().filter(|g| g.hidden).count();
        if hidden > 0 {
            kinds.push((Only::Hidden, format!("{} {hidden}", t.tx("Ocultos", "Hidden"))));
        }
        if !kinds.iter().any(|k| k.0 == self.only) {
            self.only = Only::All; // the last one of it is gone
        }
        ui.horizontal(|ui| {
            ui.set_min_height(34.0);
            ui::at_right(ui, |ui| {
                ui.spacing_mut().slider_width = 84.0;
                let s = ui.add(egui::Slider::new(&mut self.view.size, 120.0..=260.0).show_value(false)).on_hover_text(t.tx("Tamanho das capas", "Size of the covers"));
                s.ctx.accesskit_node_builder(s.id, |n| n.set_label(t.tx("Tamanho das capas", "Size of the covers")));
                ui::icon(ui, "LayoutGrid", 15.0, P.muted);
                ui.add_space(6.0);
                let names = [(Order::Recent, t.tx("Jogados por último", "Last played")), (Order::Name, t.tx("Nome", "Name")), (Order::Most, t.tx("Mais jogados", "Most played")), (Order::Size, t.tx("Tamanho no disco", "Size on disk"))];
                let now = names.iter().find(|n| n.0 == self.view.order).map_or("", |n| n.1);
                let c = ui::combo("library-order").width(150.0).selected_text(now).show_ui(ui, |ui| {
                    for (o, n) in names {
                        ui::choice(ui, &mut self.view.order, o, n);
                    }
                }).response;
                c.ctx.accesskit_node_builder(c.id, |n| n.set_label(t.tx("Ordem", "Order")));
                ui::icon(ui, "Sort", 15.0, P.muted);
            });
            let r = ui::search(ui, &mut self.query, t.tx("Buscar jogo", "Find a game"), 190.0);
            if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
                r.request_focus();
            }
            ui.add_space(4.0);
            if kinds.len() < 2 {
                return;
            }
            ui.spacing_mut().item_spacing.x = 6.0;
            if kinds.iter().map(|k| 40.0 + 7.0 * k.1.chars().count() as f32).sum::<f32>() < ui.available_width() {
                for (k, n) in kinds {
                    ui::choice(ui, &mut self.only, k, n);
                }
            } else {
                let now = kinds.iter().find(|k| k.0 == self.only).map(|k| k.1.clone()).unwrap_or_default();
                ui::combo("library-only").width(ui.available_width().clamp(90.0, 150.0)).selected_text(now).show_ui(ui, |ui| {
                    for (k, n) in kinds {
                        ui::choice(ui, &mut self.only, k, n);
                    }
                });
            }
        });
        if self.view != self.kept && !ui.input(|i| i.pointer.any_down()) {
            self.kept = self.view.clone();
            playtime::set_rest(self.view.rest);
            settings::save_later("library-view", &self.view);
        }
    }

    fn grid(&mut self, ui: &mut Ui, t: &I18n, shown: &[usize], l: &Library, open: Option<&Playing>) -> Option<Do> {
        const GAP: f32 = 16.0;
        let (at, seen, wide, n) = (ui.cursor().min, ui.clip_rect(), ui.available_width(), shown.len());
        let cols = (((wide + GAP) / (self.view.size + GAP)) as usize).max(1);
        let w = ((wide - GAP * (cols - 1) as f32) / cols as f32).min(self.view.size * 1.25);
        let tall = (w * 1.5).round();
        let place = |i: usize| {
            let (x, y) = ((i % cols) as f32 * (w + GAP), (i / cols) as f32 * (tall + GAP));
            Rect::from_min_max(at + vec2(x.round(), y), at + vec2((x + w).round(), y + tall))
        };
        let id = |i: usize| cell_id(&l.games[shown[i]].id);
        // a game to add has a place only where the last line has one
        let free = !n.is_multiple_of(cols) && self.only == Only::All && self.query.trim().is_empty();
        let ctx = ui.ctx().clone();

        let focus = ctx.memory(|m| m.focused());
        let mut key = focus.and_then(|f| (0..n).find(|i| id(*i) == f));
        if key.is_some() || focus.is_none() {
            let step = ui.input(|i| [Key::ArrowLeft, Key::ArrowRight, Key::ArrowUp, Key::ArrowDown].into_iter().find(|k| i.key_pressed(*k)));
            if let Some(step) = step {
                // the first press shows where it is
                let to = key.map_or_else(|| shown.iter().position(|i| l.games[*i].id == self.front[0]).unwrap_or(0), |i| moved(i, n, cols, step));
                key = Some(to);
                ctx.memory_mut(|m| {
                    m.move_focus(egui::FocusDirection::None); // or egui goes one further
                    m.request_focus(id(to));
                });
                ui.scroll_to_rect(place(to).expand(28.0), None);
            }
            if let Some(i) = key {
                ctx.memory_mut(|m| m.set_focus_lock_filter(id(i), egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
            }
        }
        let mut ask = None;
        for i in 0..n {
            // only what is seen, and a line more on each side so that Tab finds the next one
            if place(i).expand(tall).intersects(seen) || key == Some(i) {
                ask = motion::staged(ui, |ui| cell(ui, t, place(i), &l.games[shown[i]], open)).or(ask);
            }
        }
        // the game under the keyboard is the one in front
        let now = ctx.memory(|m| m.focused());
        if now != self.focus {
            self.focus = now;
            if let Some(i) = (0..n).find(|i| Some(id(*i)) == now) {
                self.picked = l.games[shown[i]].id.clone();
            }
        }
        if free {
            let r = place(n);
            let resp = ui.interact(r, Id::unique("library-add"), Sense::click());
            let name = t.tx("Adicionar jogo", "Add a game");
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
            let hot = motion::on(&ctx, resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::BASE);
            let c = P.muted.lerp_to_gamma(P.corona, hot);
            ui.painter().rect_filled(r, ROUND, P.card.gamma_multiply(0.35 + 0.4 * hot));
            dashes(ui.painter(), r.shrink(1.0), ROUND, Stroke::new(1.2, P.line_strong.lerp_to_gamma(P.corona, hot)));
            ui::icon_at(ui, "Plus", r.center() - vec2(0.0, 12.0), 26.0, c);
            let text = ui::text_in(ui, name, theme::medium(12.5), c, w - 20.0, 2);
            ui.painter().galley(pos2(r.center().x - text.size().x / 2.0, r.center().y + 10.0), text, c);
            if resp.clicked() {
                self.choose(&ctx, t);
            }
        }
        let lines = (n + usize::from(free)).div_ceil(cols) as f32;
        ui.allocate_space(vec2(wide, lines * (tall + GAP) - GAP));
        // Ctrl and the wheel, as in Explorer
        let zoom = ui.input(|i| i.zoom_delta());
        if zoom != 1.0 && ui.rect_contains_pointer(seen) {
            self.view.size = (self.view.size * zoom).clamp(120.0, 260.0);
        }
        ask
    }
}

const ROUND: f32 = 12.0;

fn cell_id(game: &str) -> Id {
    Id::unique(("library-game", game))
}
fn count(t: &I18n, n: usize) -> String {
    if n == 1 { t.tx("1 jogo", "1 game").into() } else { format!("{n} {}", t.tx("jogos", "games")) }
}
/// The game of the wide art: the one chosen, else the one that is open, else the last one played.
fn front<'a>(l: &'a Library, picked: &str, open: Option<&Playing>) -> Option<&'a Game> {
    let last = || l.games.iter().filter(|g| !g.hidden).max_by_key(|g| (!g.shop.gone, g.last(), g.created_at));
    l.get(picked).or_else(|| l.get(&open?.id)).or_else(last).or_else(|| l.games.first())
}
/// Which games are shown, by their place in the library. What is not on this PC goes last.
fn list(l: &Library, query: &str, only: &Only, order: Order) -> Vec<usize> {
    let words: Vec<String> = nav::plain(query).split_whitespace().map(String::from).collect();
    let mut v: Vec<(usize, String)> = l.games.iter().enumerate().filter(|(_, g)| match only {
        Only::All => !g.hidden,
        Only::Store(s) => !g.hidden && g.store == *s,
        Only::Hidden => g.hidden,
    }).filter_map(|(i, g)| {
        let exe = std::path::Path::new(&g.exe_path).file_stem().unwrap_or_default().to_string_lossy();
        let all = nav::plain(&format!("{} {} {} {exe}", g.name, g.store, g.tags.join(" ")));
        words.iter().all(|w| all.contains(w.as_str())).then(|| (i, nav::plain(&g.name)))
    }).collect();
    let g = |i: usize| &l.games[i];
    v.sort_by(|(a, an), (b, bn)| {
        let (a, b) = (g(*a), g(*b));
        a.shop.gone.cmp(&b.shop.gone).then_with(|| match order {
            // one that just came was not played yet, but it is what the person looks for
            Order::Recent => { let when = |g: &Game| Reverse(g.last().max(if g.is_new { g.created_at } else { 0 })); when(a).cmp(&when(b)) }
            Order::Name => std::cmp::Ordering::Equal,
            Order::Most => b.played().cmp(&a.played()),
            Order::Size => b.shop.size.cmp(&a.shop.size),
        }).then_with(|| an.cmp(bn))
    });
    v.into_iter().map(|x| x.0).collect()
}
/// Where an arrow goes from cover `i` of `n`, with `cols` in a line. Down from above a shorter last line goes to its end.
fn moved(i: usize, n: usize, cols: usize, key: Key) -> usize {
    match key {
        Key::ArrowLeft => i.saturating_sub(1),
        Key::ArrowRight => (i + 1).min(n - 1),
        Key::ArrowUp => i.checked_sub(cols).unwrap_or(i),
        _ if i / cols < (n - 1) / cols => (i + cols).min(n - 1),
        _ => i,
    }
}
/// Hours and the last time, for the little space over a cover.
fn short(t: &I18n, g: &Game) -> String {
    let mut v = vec![];
    if g.played() >= 60 {
        let h = time(t, g.played());
        v.push(if g.shop.other && g.shop.seconds >= g.playtime_seconds { format!("{h} {}", t.tx("em outra conta", "on another account")) } else { h });
    }
    if g.last() > 0 {
        v.push(ago(t, g.last()));
    }
    if v.is_empty() { store_name(t, g).into() } else { v.join(" · ") }
}

/// The outline of a place where something can be put.
fn dashes(p: &egui::Painter, r: Rect, round: f32, line: Stroke) {
    let mut edge = vec![];
    egui::epaint::tessellator::path::rounded_rectangle(&mut edge, egui::epaint::RoundedRect::new(r, round));
    edge.extend(edge.first().copied());
    p.extend(Shape::dashed_line(&edge, line, 6.0, 5.0));
}

/// A cover, `hot` of the way (0 to 1) into the light: closer, lit in its own colour, with its name and what is known of it.
/// Gives where it is now.
fn lit(ui: &Ui, place: Rect, g: &Game, about: &str, hot: f32, focus: bool) -> Rect {
    let (tint, p) = (art::tint(ui.ctx(), g), ui.painter());
    let r = place.translate(vec2(0.0, -3.0 * hot)).expand(2.0 * hot);
    if hot > 0.0 {
        p.add(egui::Shadow { offset: [0, 8], blur: 32, spread: 1, color: tint.gamma_multiply(0.34 * hot) }.as_shape(r, ROUND));
    }
    art::cover(ui, r, g, ROUND, 1.0 - hot);
    if g.shop.gone {
        p.rect_filled(r, ROUND, P.panel.gamma_multiply(0.66 - 0.3 * hot));
    }
    if hot > 0.0 {
        let small = r.width() < 130.0;
        art::dusk(ui, r.with_min_y(r.top() + r.height() * 0.30), CornerRadius { nw: 0, ne: 0, sw: ROUND as u8, se: ROUND as u8 }, P.bg.gamma_multiply(0.96 * hot));
        let (pad, wide) = (if small { 9.0 } else { 13.0 }, r.width() - if small { 18.0 } else { 26.0 });
        let line = ui::text_in(ui, about, FontId::proportional(if small { 10.5 } else { 11.5 }), P.soft.gamma_multiply(hot), wide, 2);
        let name = ui::text_in(ui, &g.name, theme::semibold(if small { 11.5 } else { 14.0 }), P.strong.gamma_multiply(hot), wide, 2);
        let y = r.bottom() - pad - line.size().y;
        p.galley(pos2(r.left() + pad, y - 2.0 - name.size().y), name, P.strong);
        p.galley(pos2(r.left() + pad, y), line, P.soft);
    }
    let edge = if focus { Stroke::new(2.0, P.corona) } else { Stroke::new(1.0, P.line_strong.gamma_multiply(0.7).lerp_to_gamma(tint, 0.85 * hot)) };
    p.rect_stroke(r, ROUND, edge, StrokeKind::Inside);
    r
}
/// A round button over art; `seen`: 0 to 1.
fn round(ui: &Ui, id: Id, c: Pos2, size: f32, seen: f32, icon: &'static str, name: &str) -> Response {
    let resp = ui.interact(Rect::from_center_size(c, Vec2::splat(size)), id, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let hot = motion::on(ui.ctx(), id.with("hot"), resp.hovered() || resp.has_focus(), motion::FAST);
    button(ui, c, size, seen, hot, icon);
    resp
}
fn button(ui: &Ui, c: Pos2, size: f32, seen: f32, hot: f32, icon: &'static str) {
    let radius = size / 2.0 * (0.90 + 0.06 * seen + 0.04 * hot);
    ui.painter().circle(c, radius, P.bg.gamma_multiply(0.74).lerp_to_gamma(P.corona, hot).gamma_multiply(seen), Stroke::new(1.3, P.corona.gamma_multiply((0.65 + 0.35 * hot) * seen)));
    // the middle of a triangle is left of the middle of its picture
    let nudge = if icon == "PlayFill" { size * 0.03 } else { 0.0 };
    ui::icon_at(ui, icon, c + vec2(nudge, 0.0), size * if size > 40.0 { 0.38 } else { 0.52 }, P.corona.lerp_to_gamma(P.ink, hot).gamma_multiply(seen));
}

/// One game of the page: its art, and under the mouse or the keyboard the ways to play it and to its menu.
fn cell(ui: &mut Ui, t: &I18n, place: Rect, g: &Game, open: Option<&Playing>) -> Option<Do> {
    let id = cell_id(&g.id);
    let (go, dots) = (id.with("go"), id.with("dots"));
    let resp = ui.interact(place, id, Sense::click());
    let about = short(t, g);
    let playing = open.filter(|p| p.id == g.id);
    let mark = if let Some(p) = playing { Some(if p.waiting { (t.tx("Abrindo", "Opening"), P.corona) } else { (t.tx("Jogando", "Playing"), P.ok) }) } else if g.shop.gone { Some((t.tx("Não instalado", "Not installed"), P.soft)) } else { g.is_new.then_some((t.tx("Novo", "New"), P.violet)) };
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}. {about}{}", g.name, mark.map(|m| format!(". {}", m.0)).unwrap_or_default())));
    if !ui.is_rect_visible(place) {
        return None;
    }
    // it stays lit over its own buttons and while its menu is open: the menu closes when its button is not drawn
    let ctx = ui.ctx().clone();
    let over = resp.contains_pointer() && ui.is_enabled() || resp.has_focus() || ctx.memory(|m| m.has_focus(go) || m.has_focus(dots)) || egui::Popup::is_id_open(&ctx, dots.with("popup")) || resp.context_menu_opened();
    let hot = motion::on(&ctx, id.with("hot"), over, motion::BASE);
    let r = lit(ui, place, g, &about, hot, resp.has_focus());
    let mut ask = None;
    if let Some((text, c)) = mark {
        let text = ui::text_in(ui, text, theme::medium(11.0), c, place.width() - 40.0, 1);
        // on the edge: inside it would cover the name on many covers
        let size = text.size() + vec2(16.0, 8.0);
        let b = Rect::from_min_size(r.left_top() + vec2(12.0, -size.y / 2.0), size);
        ui.painter().rect(b, 7.0, P.card, Stroke::new(1.0, c.gamma_multiply(0.55)), StrokeKind::Inside);
        ui.painter().galley(b.min + vec2(8.0, 4.0), text, c);
    }
    if hot > 0.7 {
        art::soon(&ctx, g); // a click opens its page
    }
    if over || hot > 0.0 {
        let (c, size) = (r.center() - vec2(0.0, r.height() * 0.05), (r.width() * 0.31).clamp(42.0, 62.0));
        if g.shop.gone {
            if g.store == "Steam" && !g.store_id.is_empty() && round(ui, go, c, size, hot, "Download", &fill(t.tx("Instalar {n}", "Install {n}"), &[("n", &g.name)])).clicked() {
                ask = Some(Do::Address(format!("steam://install/{}", g.store_id)));
            }
        } else if playing.is_none() && round(ui, go, c, size, hot, "PlayFill", &fill(t.tx("Jogar {n}", "Play {n}"), &[("n", &g.name)])).clicked() {
            ask = Some(Do::Play(g.id.clone()));
        }
        let d = round(ui, dots, r.right_top() + vec2(-24.0, 24.0), 30.0, hot, "MoreHorizontal", &fill(t.tx("Mais ações: {n}", "More actions: {n}"), &[("n", &g.name)]));
        if let Some(m) = egui::Popup::menu(&d).show(|ui| game_page::menu(ui, t, g, false)) {
            ask = m.inner.or(ask);
        }
    }
    // also over the button to play, which is in the middle of the cover
    resp.container_context_menu(|ui| ask = game_page::menu(ui, t, g, false).or(ask.take()));
    if resp.clicked() {
        let play = ui.input(|i| i.key_pressed(Key::Enter)) && !g.shop.gone && playing.is_none();
        ask = Some(if play { Do::Play(g.id.clone()) } else { Do::Open(g.id.clone()) });
    }
    ask
}

/// The last games, on the home page and on the page of their section: the first one wide, one click plays any of them.
fn shelf(ui: &mut Ui, t: &I18n, l: &Library, open: Option<&Playing>) -> Option<Do> {
    const TALL: f32 = 168.0;
    const GAP: f32 = 12.0;
    let on = |g: &Game| open.is_some_and(|p| p.id == g.id);
    let mut games: Vec<&Game> = l.games.iter().filter(|g| !g.hidden && !g.shop.gone).collect();
    games.sort_by_key(|g| Reverse((on(g), g.last(), g.created_at)));
    let first = *games.first()?;
    let mut ask = None;
    ui.add_space(6.0);
    ui::section(ui, if first.last() > 0 { t.tx("Continuar jogando", "Keep playing") } else { t.tx("Seus jogos", "Your games") });
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
    let w = (TALL / 1.5).round();
    let more = (((all.width() - 440.0) / (w + GAP)).max(0.0) as usize).min(games.len() - 1);
    let big = all.with_max_x(all.right() - more as f32 * (w + GAP));

    let resp = ui.interact(big, Id::unique("shelf-first"), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, fill(t.tx("Detalhes de {n}", "Details of {n}"), &[("n", &first.name)])));
    if resp.clicked() {
        ask = Some(Do::Open(first.id.clone()));
    }
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.contains_pointer() || resp.has_focus(), motion::BASE);
    let corners = CornerRadius::same(ROUND as u8);
    ui.painter().rect_filled(big, corners, P.card);
    art::wide(ui, big, first, corners, art::shown(ui, first));
    art::shade(ui, big, corners, P.card);
    let edge = if resp.has_focus() { P.corona } else { P.line.lerp_to_gamma(art::tint(ui.ctx(), first), 0.7 * hot) };
    ui.painter().rect_stroke(big, corners, Stroke::new(1.0, edge), StrokeKind::Inside);
    let inner = big.shrink2(vec2(20.0, 16.0));
    // the button stands on the right corner; how wide it is was measured in the last frame. While the game is open, how it
    // goes takes the whole line under the name
    let id = Id::unique("shelf-go");
    let need = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(120.0);
    let (room, line, left) = if on(first) { (inner.with_max_y(inner.bottom() - 52.0), None, inner.left()) } else { (inner.with_max_x(inner.right() - need - 16.0), Some(short(t, first)), inner.right() - need) };
    game_page::words(ui, room, first, game_page::state(t, first, open, store_name(t, first)), line.as_slice());
    let mut c = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(pos2(left, inner.bottom() - 42.0), inner.max)).layout(Layout::left_to_right(Align::Center)));
    ask = game_page::controls(&mut c, t, first, open).or(ask);
    let used = c.min_rect().width();
    if (used - need).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(id, used));
        ui.ctx().request_repaint();
    }

    for (n, g) in games.iter().skip(1).take(more).enumerate() {
        let place = Rect::from_min_size(pos2(big.right() + GAP + n as f32 * (w + GAP), all.top()), vec2(w, TALL));
        let resp = ui.interact(place, Id::unique(("shelf", &g.id)), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, fill(t.tx("Jogar {n}", "Play {n}"), &[("n", &g.name)])));
        let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.contains_pointer() || resp.has_focus() || resp.context_menu_opened(), motion::BASE);
        let r = lit(ui, place, g, &short(t, g), hot, resp.has_focus());
        if hot > 0.0 {
            button(ui, r.center() - vec2(0.0, r.height() * 0.12), 42.0, hot, hot, "PlayFill");
        }
        resp.context_menu(|ui| ask = game_page::menu(ui, t, g, false).or(ask.take()));
        if resp.clicked() {
            ask = Some(Do::Play(g.id.clone()));
        }
    }
    ask
}

/// The page while the library is read, in its own shape.
fn coming(ui: &mut Ui, size: f32) {
    let inner = game_page::stage(ui, None, None, 1.0);
    for (y, w, h) in [(inner.bottom() - 126.0, 280.0, 44.0), (inner.bottom() - 70.0, 190.0, 14.0), (inner.bottom() - 42.0, 120.0, 42.0)] {
        ui::skeleton(&mut ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(pos2(inner.left(), y), vec2(w, h)))), vec2(w, h));
    }
    ui.add_space(60.0);
    bones(ui, size);
}
/// The covers that are not there yet.
fn bones(ui: &mut Ui, size: f32) {
    ui.spacing_mut().item_spacing = Vec2::splat(16.0);
    let n = ((ui.available_width() + 16.0) / (size + 16.0)).max(1.0).floor();
    let w = ((ui.available_width() - 16.0 * (n - 1.0)) / n).min(size * 1.25);
    let lines = ((ui.clip_rect().bottom() - ui.cursor().top()) / (w * 1.5 + 16.0)).ceil().max(1.0);
    for _ in 0..lines as usize {
        ui.horizontal(|ui| (0..n as usize).for_each(|_| _ = ui::skeleton(ui, vec2(w, w * 1.5))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Shop;
    use crate::testing::harness;
    use egui_kittest::kittest::Queryable;
    use std::path::Path;

    fn game(name: &str, store: &str, last: i64) -> Game {
        Game { store: store.into(), store_id: if store.is_empty() { String::new() } else { name.into() }, last_played_at: last, ..Game::from_exe(name, Path::new(&format!(r"C:\Games\{name}.exe"))) }.tidy().unwrap()
    }
    #[test]
    fn what_is_shown_and_in_which_order() {
        let mut l = Library { games: vec![game("Alpha", "Steam", 10), game("Élan", "", 30), game("Beta", "Riot", 20), game("Gone", "Steam", 90), game("Secret", "Steam", 99)], ..Default::default() };
        l.games[0].playtime_seconds = 500;
        l.games[2].shop = Shop { size: 9, seconds: 900, ..Default::default() };
        l.games[3].shop.gone = true;
        l.games[4].hidden = true;
        l.games[0].tags = vec!["coop".into()];
        let names = |q: &str, only: Only, order: Order| list(&l, q, &only, order).into_iter().map(|i| l.games[i].name.as_str()).collect::<Vec<_>>();
        assert_eq!(names("", Only::All, Order::Recent), ["Élan", "Beta", "Alpha", "Gone"]);
        assert_eq!(names("", Only::All, Order::Name), ["Alpha", "Beta", "Élan", "Gone"]);
        assert_eq!(names("", Only::All, Order::Most), ["Beta", "Alpha", "Élan", "Gone"]);
        assert_eq!(names("", Only::All, Order::Size), ["Beta", "Alpha", "Élan", "Gone"]);
        assert_eq!(names("", Only::Store("Steam".into()), Order::Name), ["Alpha", "Gone"]);
        assert_eq!(names("", Only::Store(String::new()), Order::Name), ["Élan"]);
        assert_eq!(names("", Only::Hidden, Order::Name), ["Secret"]);
        // accents, tags, stores and several words
        assert_eq!([names("elan", Only::All, Order::Name), names("COOP alp", Only::All, Order::Name), names("riot", Only::All, Order::Name)], [vec!["Élan"], vec!["Alpha"], vec!["Beta"]]);
        assert!(names("zzz", Only::All, Order::Name).is_empty());
        assert_eq!(front(&l, "", None).unwrap().name, "Élan");
        assert_eq!(front(&l, &l.games[2].id, None).unwrap().name, "Beta");
        l.games[0].is_new = true; // just installed: made now
        assert_eq!(list(&l, "", &Only::All, Order::Recent)[0], 0);
    }
    #[test]
    fn arrows_over_the_covers() {
        // 0 1 2 3 / 4 5 6 7 / 8 9
        let go = |i, k| moved(i, 10, 4, k);
        assert_eq!([go(0, Key::ArrowLeft), go(3, Key::ArrowRight), go(9, Key::ArrowRight), go(2, Key::ArrowUp), go(6, Key::ArrowUp), go(1, Key::ArrowDown), go(7, Key::ArrowDown), go(9, Key::ArrowDown)], [0, 4, 9, 2, 2, 5, 9, 9]);
    }
    #[test]
    fn the_page_by_mouse_and_keyboard() {
        let _one = crate::testing::ONE_GAME.lock().unwrap_or_else(|e| e.into_inner());
        let (mut a, mut b, c) = (game("Alpha", "", 0), game("Beta", "Steam", 5), game("Gama", "", 3));
        (a.playtime_seconds, a.play_count, a.last_played_at) = (5400, 2, 1);
        b.shop.seconds = 360_000;
        b.shop.other = true;
        library::change(|l| {
            l.games = vec![a.clone(), b.clone(), c.clone()];
            Ok(())
        }).unwrap();
        let mut h = harness(Page { ready: true, looked: true, ..Default::default() });
        let wait = |h: &mut egui_kittest::Harness<'_, Page>, ok: &dyn Fn(&Page) -> bool| {
            for _ in 0..200 {
                h.step();
                if ok(h.state()) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("it did not come");
        };
        h.step();
        h.step();
        // hours of the two counts told apart, the last one played in front
        h.get_by_label_contains("Alpha. 1,5 h");
        h.get_by_label_contains("Beta. 100 h em outra conta");
        assert_eq!(h.state().front[0], b.id);
        // the way to play shows under the mouse
        assert!(h.query_by_label("Jogar Alpha").is_none());
        h.get_by_label_contains("Alpha. 1,5 h").hover();
        h.step();
        h.step();
        h.get_by_label("Jogar Alpha");
        // arrows choose what is in front: the first one shows where the keyboard is
        for g in [&b, &c, &a] {
            h.key_press(Key::ArrowRight);
            h.step();
            h.step();
            assert_eq!(h.state().front[0], g.id);
        }
        // Enter plays: this program does not exist, and that is said
        h.key_press(Key::Enter);
        wait(&mut h, &|p| format!("{:?}", p.say).contains("não está mais aqui"));
        assert!(h.state().game.is_none() && launch::now().is_none());
        // a click opens its page, Escape goes back
        h.get_by_label_contains("Alpha. 1,5 h").click_accesskit();
        h.step();
        h.step();
        assert!(h.state().game.is_some());
        h.get_by_role_and_label(egui::accesskit::Role::Switch, "Preparar o Windows para este jogo").click_accesskit();
        wait(&mut h, &|_| library::shared().unwrap().get(&a.id).unwrap().profile().is_some_and(|p| p.any()));
        // Escape first leaves the field, with what was typed in it, and then the page
        let tags = |h: &mut egui_kittest::Harness<'_, Page>, text: &str| {
            if h.query_by_role_and_label(egui::accesskit::Role::TextInput, "Etiquetas").is_none() {
                h.get_by_label("Avançado").click_accesskit();
                (0..30).for_each(|_| h.step());
            }
            h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Etiquetas").focus();
            h.step();
            h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Etiquetas").type_text(text);
            h.step();
            h.step();
        };
        let kept = |want: &'static [&'static str]| move |_: &Page| library::shared().unwrap().games.iter().any(|g| g.name == "Alpha" && g.tags == want);
        tags(&mut h, "rpg, coop");
        assert!(h.state().game.as_ref().is_some_and(|g| g.typing) && !kept(&["rpg", "coop"])(h.state()));
        h.key_press(Key::Escape);
        h.step();
        h.step();
        assert!(h.state().game.is_some());
        wait(&mut h, &kept(&["rpg", "coop"]));
        h.key_press(Key::Escape);
        h.step();
        h.step();
        assert!(h.state().game.is_none());
        // it is also kept when the page is left in the middle of a word
        h.get_by_label_contains("Alpha. 1,5 h").click_accesskit();
        h.step();
        h.step();
        tags(&mut h, ", sol");
        h.state_mut().game = None;
        wait(&mut h, &kept(&["rpg", "coop", "sol"]));
        h.get_by_label_contains("Alpha. 1,5 h").click_accesskit();
        h.step();
        h.step();
        h.get_by_label("Biblioteca").click_accesskit();
        h.step();
        h.step();
        assert!(h.state().game.is_none());
        // a search without an answer has a way out
        h.state_mut().query = "zzz".into();
        h.step();
        assert!(h.query_by_label_contains("Beta. 100 h").is_none());
        h.get_by_label("Mostrar todos").click_accesskit();
        h.step();
        h.step();
        h.get_by_label_contains("Beta. 100 h");
        // a game of a store is only hidden, and no longer the one on top
        h.state_mut().remove = None;
        h.state_mut().picked = b.id.clone();
        h.step();
        h.step();
        assert_eq!(h.state().front[0], b.id);
        h.get_by_label_contains("Beta. 100 h").click_secondary();
        (0..30).for_each(|_| h.step());
        h.get_by_label_contains("Ocultar").click();
        wait(&mut h, &|p| !p.change.running() && library::shared().unwrap().get(&b.id).unwrap().hidden && p.front[0] != b.id);
        h.step();
        assert!(h.query_by_label_contains("Beta. 100 h").is_none());
        h.get_by_label("Ocultos 1").click_accesskit();
        h.step();
        h.step();
        h.get_by_label_contains("Beta. 100 h");
    }
}
