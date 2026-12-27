//! The page on a virtual screen, with nothing real behind it.
use crate::games::Game;
use crate::nvidia::fake::Fake as Card;
use crate::page::{Doors, Page, Tab};
use crate::power::fake::Fake as Plan;
use crate::reg::Root;
use crate::{cpu, irq};
use dh_core::sensors::Sensors;
use dh_core::{Cx, Page as _, i18n::{I18n, Lang}, theme, ui};
use egui_kittest::{Harness, kittest::Queryable};
use std::sync::{Arc, LazyLock};

pub static CARD: LazyLock<Card> = LazyLock::new(Card::default);

pub fn page(tab: Tab, cpu: &str, root: &Root, plans: Arc<Plan>) -> Page {
    let game = |name: &str, guarded| Game { name: name.into(), exe: format!(r"D:\Games\{name}\{name}.exe"), dir: String::new(), guarded: Some(guarded) };
    Page { tab, doors: Doors { root: root.clone(), plans, driver: || Some(Arc::new(CARD.clone())), cpu: cpu::made_up(cpu), devices: Some(irq::made_up()), games: Some(vec![game("Quake", false), game("Valorant", true)]) }, ..Default::default() }
}
pub fn screen(page: Page, lang: Lang) -> Harness<'static, Page> {
    let (t, sensors, mut first) = (I18n::new(lang), Sensors::start(|| {}), true);
    Harness::builder().with_size([1100.0, 1500.0]).build_ui_state(
        move |ui, page: &mut Page| {
            if std::mem::take(&mut first) {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
                ui::set_here(ui.ctx(), ui::Here { id: "tuning", icon: "Tune", tint: theme::P.sky });
            }
            page.show(ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None });
        },
        page,
    )
}
#[track_caller]
pub fn wait(h: &mut Harness<'static, Page>, what: &str) {
    for _ in 0..400 {
        h.step();
        if h.query_all_by_label_contains(what).next().is_some() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("{what} never showed");
}
#[track_caller]
pub fn press(h: &mut Harness<'static, Page>, what: &str) {
    wait(h, what);
    h.get_by_label(what).click();
    h.step();
    h.step();
}
/// The files of what was there are one of each, so the tests that write them take turns.
pub fn alone() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}
