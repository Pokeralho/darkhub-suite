//! The page: four tabs over the same processor, games and doors to Windows.
use crate::cores::{Config, Engine};
use crate::cpu::{self, Cpu};
use crate::games::{self, Game};
use crate::irq::{self, Device};
use crate::nvidia::{Driver, Nvapi};
use crate::power::{self, Plans};
use crate::priority;
use crate::reg::Root;
use crate::{cores_view, irq_view, nvidia_view, power_view};
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::ui::{self, Job};
use dh_core::{Background, Cx, nav};
use eframe::egui::{Color32, Context, Label, RichText, Role, Ui, WidgetInfo};
use std::sync::Arc;

#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub enum Tab {
    #[default]
    Cores,
    Irq,
    Power,
    Nvidia,
}

/// The doors to Windows, or others that a test opens.
#[derive(Clone)]
pub struct Doors {
    pub root: Root,
    pub plans: Arc<dyn Plans>,
    pub driver: fn() -> Option<Arc<dyn Driver>>,
    pub cpu: Option<Cpu>,
    pub devices: Option<Vec<Device>>,
    pub games: Option<Vec<Game>>,
}
impl Default for Doors {
    fn default() -> Self {
        Self { root: Root::machine(), plans: Arc::new(power::Windows), driver: || Nvapi::load().map(|n| Arc::new(n) as Arc<dyn Driver>), cpu: None, devices: None, games: None }
    }
}

/// What all tabs need.
pub struct Base {
    pub cpu: Cpu,
    pub games: Vec<(Game, priority::Now)>,
    /// Programs with the priority of DarkHub that are not in the list any more.
    pub left: Vec<String>,
    pub driver: Option<Arc<dyn Driver>>,
}

/// Something read on another thread, and the change that is being made to it.
pub struct Part<T> {
    pub got: Option<Result<T, String>>,
    pub look: Job<Result<T, String>>,
    pub doing: Job<Result<(), String>>,
    /// Why the last change failed.
    pub error: Option<String>,
}
impl<T> Default for Part<T> {
    fn default() -> Self {
        Self { got: None, look: Job::default(), doing: Job::default(), error: None }
    }
}
impl<T: Send + 'static> Part<T> {
    pub fn tick(&mut self, ctx: &Context, read: impl FnOnce() -> Result<T, String> + Send + 'static) {
        if let Some(r) = self.look.poll() {
            self.got = Some(r.unwrap_or_else(|()| Err("stopped".into())));
        }
        let changed = self.doing.poll();
        if let Some(r) = &changed {
            self.error = r.clone().unwrap_or_else(|()| Err("stopped".into())).err();
        }
        if (self.got.is_none() || changed.is_some()) && !self.look.running() {
            self.look.start(ctx, read);
        }
    }
    pub fn busy(&self) -> bool {
        self.look.running() || self.doing.running()
    }
    /// The change; the tab reads everything again after it.
    pub fn run(&mut self, ctx: &Context, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
        self.error = None;
        self.doing.start(ctx, f);
    }
    /// What went wrong with the last change, and the list on its way. `None`: nothing to draw yet.
    pub fn ready(&mut self, ui: &mut Ui, t: &I18n) -> Option<&T> {
        if let Some(e) = &self.error {
            ui::notice(ui, P.bad, &t.tx("Não deu certo: {e}", "It did not work: {e}").replace("{e}", &plain(t, e)));
            ui.add_space(6.0);
        }
        let failed = match &self.got {
            Some(Err(e)) => Some(plain(t, e)),
            _ => None,
        };
        if !matches!(self.got, Some(Ok(_))) && ui::waiting(ui, t, failed.as_deref(), 4, 64.0) {
            self.got = None;
        }
        self.got.as_ref()?.as_ref().ok()
    }
}
/// The errors that a person can do something about, in words.
fn plain(t: &I18n, e: &str) -> String {
    match e {
        "NVAPI -137" => t.tx("o driver pede que o DarkHub seja aberto como administrador", "the driver asks for DarkHub to be opened as administrator").into(),
        "NVAPI -160" => t.tx("este driver não conhece o ajuste; atualize o driver da placa", "this driver does not know the setting; update the driver of the card").into(),
        "NVAPI -167" => t.tx("outro perfil do driver já usa este programa", "another profile of the driver already uses this program").into(),
        "anti-cheat" => t.tx("este jogo tem anti-cheat, então o DarkHub não mexe nele", "this game has an anti-cheat, so DarkHub leaves it alone").into(),
        "stopped" => t.tx("a tarefa parou no meio; tente de novo", "the task stopped halfway; try again").into(),
        "the driver did not keep it" | "the plan did not stay active" | "the plan did not change" => t.tx("o valor lido de volta não é o pedido, então nada foi dado como feito", "the value read back is not the one asked for, so nothing was taken as done").into(),
        e => e.into(),
    }
}

pub fn small(ui: &mut Ui, text: &str, color: Color32) {
    ui.add(Label::new(RichText::new(text).size(12.5).color(color)).wrap());
}
/// The name of a list for who does not see it.
pub fn named(r: &eframe::egui::Response, name: &str) {
    r.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, name));
}
/// A small name with its value below.
pub fn fact(ui: &mut Ui, name: &str, value: &str, color: Color32) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        ui.label(RichText::new(name).size(11.5).color(P.muted));
        ui.add(Label::new(RichText::new(value).size(13.0).color(color)).wrap());
    });
}

#[derive(Default)]
pub struct Page {
    pub tab: Tab,
    pub doors: Doors,
    pub base: Part<Base>,
    pub engine: Arc<Engine>,
    pub cores: cores_view::View,
    pub irq: irq_view::View,
    pub power: power_view::View,
    pub nvidia: nvidia_view::View,
}

fn read(d: Doors, engine: &Engine) -> Result<Base, String> {
    engine.load();
    let cpu = d.cpu.or_else(cpu::read).ok_or("GetSystemCpuSetInformation")?;
    let mut l = d.games.unwrap_or_else(games::library);
    let c: Config = engine.config();
    for g in c.chosen.iter().chain(c.rules.iter().map(|r| &r.game)) {
        if !l.iter().any(|x| x.exe.eq_ignore_ascii_case(&g.exe)) {
            l.push(g.clone());
        }
    }
    let left = priority::left(&d.root, &l)?;
    let games = l.into_iter().map(|mut g| {
        g.guarded = Some(g.guarded.unwrap_or_else(|| games::guarded(&g.exe)));
        Ok((g.clone(), priority::read(&d.root, &g.exe)?))
    }).collect::<Result<_, String>>()?;
    Ok(Base { cpu, games, left, driver: (d.driver)() })
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        let (doors, engine) = (self.doors.clone(), self.engine.clone());
        self.base.tick(&ctx, move || read(doors, &engine));
        let busy = self.base.busy() || match self.tab {
            Tab::Cores => false,
            Tab::Irq => self.irq.part.busy(),
            Tab::Power => self.power.part.busy(),
            Tab::Nvidia => self.nvidia.part.busy(),
        };
        ui::head(ui, t, |ui| {
            if ui::again(ui, t, busy) {
                (self.base.got, self.irq.part.got, self.power.part.got, self.nvidia.part.got) = (None, None, None, None);
            }
            if ui::act(ui, "Gauge", t.tx("Antes e depois", "Before and after"), true).on_hover_text(t.tx("Meça o jogo sem e com o ajuste", "Measure the game without and with the setting")).clicked() {
                nav::go_to(cx, "benchmark", "");
            }
        });
        small(ui, t.tx("Para entusiastas que já fizeram o resto. O ganho costuma ser pequeno e muda de jogo para jogo: meça antes e depois. Nada muda sem o seu sim, e tudo volta ao que era.", "For enthusiasts who already did the rest. The gain is usually small and changes from game to game: measure before and after. Nothing changes without your yes, and everything goes back."), P.soft);
        ui.add_space(8.0);
        let card = matches!(&self.base.got, Some(Ok(b)) if b.driver.is_some());
        let mut tabs = vec![(Tab::Cores, "Cpu", t.tx("Núcleos por jogo", "Cores per game")), (Tab::Irq, "Route", t.tx("Interrupções", "Interrupts")), (Tab::Power, "Plug", t.tx("Energia", "Power"))];
        if card {
            tabs.push((Tab::Nvidia, "Gpu", t.tx("Placa NVIDIA", "NVIDIA card")));
        } else if self.tab == Tab::Nvidia && matches!(self.base.got, Some(Ok(_))) {
            self.tab = Tab::Cores;
        }
        ui::tabs_with(ui, &mut self.tab, &tabs);
        ui.add_space(10.0);
        let changing = self.base.doing.running();
        let Some(base) = self.base.ready(ui, t) else { return };
        match self.tab {
            Tab::Cores => {
                let todo = self.cores.show(ui, t, base, &self.engine, changing);
                if let Some((exe, on)) = todo {
                    let root = self.doors.root.clone();
                    self.base.run(&ctx, move || {
                        // asked again now: an update of the game may have brought it since the list was read
                        if on && games::guarded(&exe) { Err("anti-cheat".into()) } else { priority::set(&root, &exe, on) }
                    });
                }
                if std::mem::take(&mut self.cores.again) {
                    self.base.got = None;
                }
            }
            Tab::Irq => self.irq.show(ui, t, &base.cpu, &self.doors),
            Tab::Power => self.power.show(ui, t, &base.cpu, &self.doors),
            Tab::Nvidia => self.nvidia.show(ui, t, base),
        }
    }
    fn start(&mut self, ctx: &Context) {
        let (e, ctx) = (self.engine.clone(), ctx.clone());
        std::thread::spawn(move || {
            e.load();
            e.begin(move || ctx.request_repaint_of(eframe::egui::ViewportId::ROOT));
        });
    }
    fn open_tab(&mut self, tab: &str) {
        #[cfg(debug_assertions)]
        let tab = match tab.split_once(':') {
            // `--shot tuning x.png 4 cores:7950X3D`: another processor, with nothing real behind the buttons
            Some((tab, name)) => {
                self.doors = Doors { root: Root::test("shot"), plans: Arc::new(power::fake::Fake::new(name == "laptop")), cpu: cpu::made_up(name), devices: Some(irq::made_up()), ..Default::default() };
                self.base.got = None;
                tab
            }
            None => tab,
        };
        self.tab = match tab {
            "irq" => Tab::Irq,
            "power" => Tab::Power,
            "nvidia" => Tab::Nvidia,
            "cores" => Tab::Cores,
            _ => return,
        };
    }
    fn background(&self, t: &I18n) -> Option<Background> {
        let c = self.engine.config();
        let line = match c.rules.len() {
            0 => return None,
            _ if !c.on => t.tx("Pausado: os jogos usam os núcleos que o Windows escolher", "Paused: games use the cores that Windows chooses").into(),
            1 => t.tx("Um jogo com núcleos escolhidos", "One game with chosen cores").into(),
            n => t.tx("{n} jogos com núcleos escolhidos", "{n} games with chosen cores").replace("{n}", &n.to_string()),
        };
        Some(Background { on: c.on, line })
    }
    fn set_background(&mut self, on: bool, ctx: &Context) {
        let ctx = ctx.clone();
        self.engine.set(Config { on, ..self.engine.config() }, move || ctx.request_repaint_of(eframe::egui::ViewportId::ROOT));
    }
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        let e = self.engine.clone();
        Some(Box::new(move || e.stop()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::Choice;
    use crate::power::fake::Fake;
    use crate::testkit::{CARD, page, press, screen, wait};
    use dh_core::Page as _;
    use dh_core::i18n::Lang;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn a_choice_for_a_game_and_its_priority() {
        let _one = crate::testkit::alone();
        let root = Root::test("cores-page");
        let mut h = screen(page(Tab::Cores, "7950X3D", &root, Arc::new(Fake::new(false))), Lang::En);
        wait(&mut h, "CCD with 3D V-Cache");
        wait(&mut h, "CCD 1  ·  3D V-Cache 96 MB: 8 of 8 cores in use");
        assert!(h.query_by_label("High priority for Quake").is_some() && h.query_by_label("High priority for Valorant").is_none(), "one with an anti-cheat has no buttons");
        press(&mut h, "High priority for Quake");
        assert_eq!(priority::read(&root, "D:\\Quake.exe").unwrap(), priority::Now::Off, "nothing before the yes");
        press(&mut h, "Turn on");
        for _ in 0..300 {
            h.step();
            if priority::read(&root, "D:\\Quake.exe").unwrap() == priority::Now::On && !h.state().base.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(matches!(&h.state().base.got, Some(Ok(b)) if b.games[0].1 == priority::Now::On));
        press(&mut h, "High priority for Quake");
        for _ in 0..300 {
            h.step();
            if priority::read(&root, "D:\\Quake.exe").unwrap() == priority::Now::Off && !h.state().base.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(priority::read(&root, "D:\\Quake.exe").unwrap(), priority::Now::Off);
        root.delete();
    }
    /// A game that left the library, and one that got an anti-cheat after the yes: both can still be turned off.
    #[test]
    fn a_priority_always_has_a_way_back() {
        let _one = crate::testkit::alone();
        let root = Root::test("cores-left");
        let games = [r"D:\Sold.exe", r"D:\Valorant.exe"];
        for g in games {
            priority::set(&root, g, true).unwrap();
        }
        let mut h = screen(page(Tab::Cores, "5600X", &root, Arc::new(Fake::new(false))), Lang::En);
        for (g, name) in games.iter().zip(["Sold.exe", "Valorant"]) {
            press(&mut h, &format!("High priority for {name}"));
            for _ in 0..300 {
                h.step();
                if priority::read(&root, g).unwrap() == priority::Now::Off && !h.state().base.busy() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(priority::read(&root, g).unwrap(), priority::Now::Off, "{name}");
        }
        assert!(h.query_by_label("High priority for Sold.exe").is_none());
        root.delete();
    }
    #[test]
    fn the_background_line() {
        let t = I18n::new(Lang::En);
        let p = Page::default();
        assert!(p.background(&t).is_none(), "nothing in Settings without a rule");
        let mut c = p.engine.config();
        c.set(&Game { name: "x".into(), exe: r"D:\DarkHub-test\none.exe".into(), ..Default::default() }, Choice::OnePerCore);
        c.on = false;
        p.engine.set(c, || {});
        assert!(p.background(&t).is_some_and(|b| !b.on && b.line.starts_with("Paused")));
    }
    /// A program chosen by mistake goes away with its rule; the games of the library have no such button.
    #[test]
    fn a_chosen_program_leaves_the_list() {
        let _one = crate::testkit::alone();
        let root = Root::test("cores-chosen");
        let p = page(Tab::Cores, "7950X3D", &root, Arc::new(Fake::new(false)));
        let g = Game { name: "Wrong".into(), exe: r"D:\DarkHub-test\wrong.exe".into(), ..Default::default() };
        // paused: no thread looks at the programs of this PC
        let mut c = Config { on: false, chosen: vec![g.clone()], ..Default::default() };
        c.set(&g, Choice::Stacked);
        p.engine.set(c, || {});
        let mut h = screen(p, Lang::En);
        wait(&mut h, "Take off the list: Wrong");
        assert!(h.query_by_label("Take off the list: Quake").is_none());
        press(&mut h, "Take off the list: Wrong");
        for _ in 0..300 {
            h.step();
            if h.query_by_label("Take off the list: Wrong").is_none() && !h.state().base.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let c = h.state().engine.config();
        assert!(h.query_by_label("Take off the list: Wrong").is_none() && c.chosen.is_empty() && c.rules.is_empty());
        assert!(matches!(&h.state().base.got, Some(Ok(b)) if b.games.iter().all(|g| g.0.name != "Wrong")));
        root.delete();
    }
    #[test]
    fn a_processor_with_nothing_to_choose() {
        let root = Root::test("old-page");
        let mut h = screen(page(Tab::Cores, "old", &root, Arc::new(Fake::new(false))), Lang::Pt);
        wait(&mut h, "O Windows já faz certo aqui");
        assert!(h.query_by_label("Um thread por núcleo").is_none());
    }
    #[test]
    fn interrupts_only_after_the_yes_and_back() {
        let _one = crate::testkit::alone();
        let root = Root::test("irq-page");
        let mut h = screen(page(Tab::Irq, "9950X", &root, Arc::new(Fake::new(false))), Lang::En);
        wait(&mut h, "Suggestions for 2 parts");
        press(&mut h, "Apply the recommended");
        wait(&mut h, "interrupt by message (MSI), high priority, always on core 8");
        press(&mut h, "Cancel");
        assert!(crate::reg::kept("tuning-interrupts").is_empty());
        press(&mut h, "Apply the recommended");
        press(&mut h, "Apply");
        wait(&mut h, "Restart the PC");
        wait(&mut h, "It is already as recommended");
        press(&mut h, "Back to what it was");
        press(&mut h, "Put back");
        wait(&mut h, "Suggestions for 2 parts");
        wait(&mut h, "Restart the PC"); // the parts still work as changed
        root.delete();
    }
    /// A battery that is not of a laptop: the cores of the parts are chosen as on any desktop.
    #[test]
    fn a_ups_changes_nothing_in_the_interrupts() {
        let _one = crate::testkit::alone();
        let root = Root::test("irq-ups");
        let mut h = screen(page(Tab::Irq, "9950X", &root, Arc::new(Fake { laptop: false, ..Fake::new(true) })), Lang::En);
        wait(&mut h, "Suggestions for 2 parts");
        assert!(h.query_by_label_contains("On a laptop").is_none());
        press(&mut h, "Apply the recommended");
        wait(&mut h, "interrupt by message (MSI), high priority, always on core 8");
        root.delete();
    }
    #[test]
    fn the_plan_and_the_way_back() {
        let _one = crate::testkit::alone();
        let plans = Arc::new(Fake::new(false));
        let mut h = screen(page(Tab::Power, "7950X3D", &Root::test("power-page"), plans.clone()), Lang::Pt);
        wait(&mut h, "3D V-Cache e dois CCDs");
        press(&mut h, "Criar e usar o plano DarkHub");
        assert_eq!(plans.active().unwrap(), power::BALANCED);
        press(&mut h, "Usar o plano");
        press(&mut h, "Voltar para Balanced");
        assert_eq!(plans.active().unwrap(), power::OURS);
        press(&mut h, "Voltar");
        wait(&mut h, "Criar e usar o plano DarkHub");
        assert!(plans.active().unwrap() == power::BALANCED && !plans.exists(&power::OURS));
    }
    #[test]
    fn the_profile_of_the_driver() {
        let _one = crate::testkit::alone();
        let mut h = screen(page(Tab::Nvidia, "5600X", &Root::test("nvidia-page"), Arc::new(Fake::new(false))), Lang::En);
        wait(&mut h, "Low latency mode");
        assert!(h.query_by_label("Resizable BAR").is_none(), "only for a game");
        h.get_by_label("Apply").click();
        h.step();
        assert!(!h.state().nvidia.part.doing.running(), "nothing chosen");
        press(&mut h, "Power of the card: Normal");
        press(&mut h, "Maximum performance");
        press(&mut h, "Apply 1 change");
        wait(&mut h, "Changed by DarkHub");
        assert_eq!(CARD.0.lock().unwrap()[&1].own.len(), 1);
        press(&mut h, "Put all back as it was");
        for _ in 0..300 {
            h.step();
            if CARD.0.lock().unwrap()[&1].own.is_empty() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("it stayed");
    }
    /// Each tab in both languages, for each processor, wide and narrow: nothing falls.
    #[test]
    fn every_tab_draws() {
        for lang in [Lang::Pt, Lang::En] {
            for (cpu, tab, what) in [("14900K", Tab::Cores, "14900K"), ("7970X", Tab::Cores, "Threadripper"), ("laptop", Tab::Irq, "Realtek"), ("laptop", Tab::Power, "USB"), ("14900K", Tab::Power, "DarkHub"), ("old", Tab::Nvidia, "Driver 621.47")] {
                let mut h = screen(page(tab, cpu, &Root::test("draw"), Arc::new(Fake::new(cpu == "laptop"))), lang);
                wait(&mut h, what);
                h.set_size(eframe::egui::vec2(680.0, 900.0));
                h.run_steps(3);
            }
        }
    }
    #[test]
    fn without_the_card_the_tab_is_not_there() {
        let mut p = page(Tab::Nvidia, "5600X", &Root::test("no-card"), Arc::new(Fake::new(false)));
        p.doors.driver = || None;
        let mut h = screen(p, Lang::En);
        wait(&mut h, "Your games");
        assert!(h.query_by_label("NVIDIA card").is_none() && h.state().tab == Tab::Cores);
    }
}
