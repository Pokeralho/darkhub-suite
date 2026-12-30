//! The small panel over a game: the way back to DarkHub, and the few things that are adjusted while playing.
use crate::float::Sky;
use crate::glass::{Glass, Place};
use crate::layout::{self, READY};
use crate::overlay::{Engine, Order};
use crate::overlay_page::{card, level, places, state, title};
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::{motion, nav, ui};
use eframe::egui::{Key, Rect, RichText, Ui, UiBuilder, pos2, vec2};
use std::sync::Arc;
use std::time::Duration;

const WIDE: f32 = 472.0;
const PAD: f32 = 20.0;
/// Seconds to come and to go.
const FADE: f64 = 0.14;
/// Seconds without the keyboard after which it goes: Windows refused it, and it does not stay over a game that goes on.
const DEAF: f64 = 6.0;

#[derive(Default)]
struct Panel {
    /// When it came, and when it was told to go.
    since: Option<f64>,
    leaving: Option<f64>,
    /// It had the keyboard: losing it is a click somewhere else.
    held: bool,
    /// Last time the sample was asked to stay.
    kept: f64,
    tall: f32,
    /// The layouts of the user that it shows, by id: the same ones while it is open.
    own: Vec<String>,
}
/// How many of the user's layouts have room here.
const OWN: usize = 3;
/// Opens it over the middle of `area`, on the monitor `screen`: both in pixels of the desktop.
pub fn open(e: Arc<Engine>, area: [i32; 4], screen: [i32; 4], dpi: f32, t: I18n) -> Glass {
    let mut st = Panel::default();
    Glass::open("DarkHub Overlay Panel", Place { scale: dpi, through: false, keys: true, alpha: 0.0, ..Default::default() }, move |ui, place| st.paint(ui, place, &e, &t, (area, screen)))
}
/// Its corner and its scale: in the middle of the game, but whole on the monitor, and smaller where it does not fit.
fn fit((area, screen): ([i32; 4], [i32; 4]), scale: f32, tall: f32) -> ([i32; 2], f32) {
    const EDGE: f32 = 8.0;
    let size = [WIDE, tall];
    let most = [0, 1].map(|a| (screen[a + 2] - screen[a]) as f32 / (size[a] + 2.0 * EDGE)).into_iter().fold(f32::MAX, f32::min);
    let k = if most >= scale { scale } else { ((most * 20.0).floor() / 20.0).max(0.5) };
    let at = [0, 1].map(|a| {
        let (edge, size) = ((EDGE * k) as i32, (size[a] * k) as i32);
        let first = screen[a] + edge;
        ((area[a] + area[a + 2] - size) / 2).clamp(first, (screen[a + 2] - edge - size).max(first))
    });
    (at, k)
}
impl Panel {
    fn paint(&mut self, ui: &mut Ui, place: &mut Place, e: &Engine, t: &I18n, to: ([i32; 4], [i32; 4])) {
        let now = ui.input(|i| i.time);
        let since = *self.since.get_or_insert(now);
        self.held |= place.focused;
        let tall = self.tall;
        let mut go = self.content(ui, e, t, now);
        if (self.tall - tall).abs() > 0.5 {
            ui.ctx().request_discard("the panel was measured");
        }
        go |= ui.input(|i| i.key_pressed(Key::Escape)) || if self.held { !place.focused } else { now - since > DEAF };
        if !self.held {
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
        if go {
            self.leaving.get_or_insert(now);
        }
        let part = |from: f64| ((now - from) / FADE).clamp(0.0, 1.0) as f32;
        place.alpha = motion::out(part(since)) * self.leaving.map_or(1.0, |l| 1.0 - part(l));
        place.close = self.leaving.is_some() && place.alpha <= 0.0;
        if part(since) < 1.0 || self.leaving.is_some() {
            ui.ctx().request_repaint();
        }
        place.size = vec2(WIDE, self.tall);
        let rise = if motion::of_windows() == motion::Level::Full { (1.0 - place.alpha) * 10.0 } else { 0.0 };
        // it only gets smaller: a word that wraps in another place does not change it back and forth
        let (at, k) = fit(to, place.scale, self.tall);
        (place.at, place.scale) = ([at[0], at[1] + (rise * k) as i32], k);
    }
    /// True when it was told to close.
    fn content(&mut self, ui: &mut Ui, e: &Engine, t: &I18n, now: f64) -> bool {
        let (v, Some(was)) = (e.view(), e.config()) else { return true };
        let mut c = (*was).clone();
        let mut go = false;
        ui::set_here(ui.ctx(), ui::Here { id: "overlay", icon: "Overlay", tint: P.violet });
        let all = Rect::from_min_size(pos2(0.0, 0.0), vec2(WIDE, self.tall));
        ui.painter().add(ui::plate(all, P.panel, P.line_strong));
        let playing = v.who.is_some();
        // with no game there is still something to look at while it is adjusted
        if !playing && self.leaving.is_none() && now - self.kept > 1.0 {
            self.kept = now;
            e.send(Order::Preview(2.5));
        }
        let inner = Rect::from_min_size(pos2(PAD, PAD), vec2(WIDE - 2.0 * PAD, 4000.0));
        let used = ui.scope_builder(UiBuilder::new().max_rect(inner), |ui| {
            ui.horizontal(|ui| {
                ui.set_min_height(46.0);
                ui::at_right(ui, |ui| go |= ui::icon_button(ui, "X", t.tx("Fechar o painel", "Close the panel")).clicked());
                ui::glyph(ui, "Overlay", P.violet, 46.0);
                ui.add_space(5.0);
                let line = match (&v.now.frames, &v.who) {
                    (Some(f), Some(w)) => format!("{} · {:.0} FPS", w.name, f.fps),
                    (_, Some(_)) => state(t, &v, ""),
                    _ => t.tx("Números de exemplo", "Sample numbers").into(),
                };
                ui::lines(ui, t.tx("Overlay no jogo", "In-game overlay"), &line);
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui::go(ui, "DarkHubMark", t.tx("Voltar ao DarkHub", "Back to DarkHub"), true).clicked() {
                    nav::call("overlay", "");
                    go = true;
                }
                let hidden = playing && !v.phase.on_screen();
                let (icon, text) = if hidden { ("Eye", t.tx("Mostrar o overlay", "Show the overlay")) } else { ("EyeOff", t.tx("Esconder o overlay", "Hide the overlay")) };
                if ui::act(ui, icon, text, true).clicked() {
                    e.send(if playing { Order::Hide(!hidden) } else { Order::Preview(0.0) });
                    go = true;
                }
            });
            ui.add_space(14.0);
            ui.horizontal_top(|ui| {
                let half = (WIDE - 2.0 * PAD - 22.0) / 2.0;
                ui.vertical(|ui| {
                    ui.set_width(half);
                    let mut corner = c.look().corner;
                    if places(ui, t, &mut corner, half) {
                        c.set_corner(&corner);
                    }
                });
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    ui.set_width(half);
                    ui.spacing_mut().item_spacing.y = 12.0;
                    let mut look = c.look();
                    let old = look.clone();
                    let own = c.own().is_some();
                    level(ui, t.t("ovl.scale"), &mut look.size, if own { 0.4..=4.0 } else { 0.6..=2.5 });
                    level(ui, t.t("ovl.opacity"), &mut look.opacity, if own { 0.1..=1.0 } else { 0.2..=1.0 });
                    let boxed = own || c.current().0.theme.background_opacity > 0.0;
                    ui.add_enabled_ui(boxed, |ui| level(ui, t.t("ovl.background"), &mut look.back, 0.0..=1.0));
                    if look != old {
                        c.set_look(&look);
                    }
                });
            });
            ui.add_space(12.0);
            if self.own.is_empty() {
                // the one in use is always there, whatever its place in the list
                self.own = c.layouts.iter().take(OWN).map(|l| l.id.clone()).collect();
                if let Some(id) = c.own().map(|l| l.id.clone()).filter(|id| !self.own.contains(id)) {
                    self.own.truncate(OWN - 1);
                    self.own.push(id);
                }
            }
            let mine: Vec<_> = c.layouts.iter().filter(|l| self.own.contains(&l.id)).cloned().collect();
            let mut chosen = None;
            ui::grid(ui, 130.0, READY.len() + mine.len(), |ui, i| {
                let (l, name, on, pick) = match READY.get(i) {
                    Some((id, ..)) => (layout::ready(id).without(&c.settings.hidden), title(t, id), c.settings.layout == *id, (id.to_string(), String::new())),
                    None => {
                        let l = mine[i - READY.len()].clone();
                        let on = c.settings.layout == "custom" && c.active == l.id;
                        (l.clone(), l.name, on, ("custom".to_string(), l.id))
                    }
                };
                if card(ui, t, &l, &name, on, Sky::Dusk, 92.0).clicked() {
                    chosen = Some(pick);
                }
            });
            if let Some((layout, id)) = chosen {
                (c.settings.layout, c.active) = (layout, id);
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                let word = |ui: &mut Ui, s: &str| ui.label(RichText::new(s).size(12.0).color(P.muted));
                if v.keys[0].is_none() {
                    ui::keys(ui, &c.settings.hotkey);
                    word(ui, t.tx("mostra e esconde", "shows and hides"));
                    ui.add_space(8.0);
                }
                ui::keys(ui, "Esc");
                word(ui, t.tx("fecha", "closes"));
            });
        }).response.rect;
        self.tall = (used.bottom() + PAD).ceil();
        if c != *was {
            e.set(c);
        }
        go
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::{Phase, Program};
    use crate::overlay::{Config, View};
    use crate::raster::shots;
    use eframe::egui::{self, Vec2};
    /// In the middle of the game, and whole on its monitor whatever the game and the monitor are.
    #[test]
    fn stays_on_its_monitor() {
        const TALL: f32 = 560.0;
        let (main, left) = ([0, 0, 2560, 1440], [-1080, -672, 0, 1248]);
        assert_eq!(fit((main, main), 1.0, TALL), ([1044, 440], 1.0));
        assert_eq!(fit((left, left), 1.5, TALL), ([-894, -132], 1.5));
        // a small window in the corner; a laptop with big letters; a monitor on its side with letters bigger than it has room for
        assert_eq!(fit(([2300, 1200, 2560, 1440], main), 1.0, TALL), ([2560 - 8 - 472, 1440 - 8 - 560], 1.0));
        for (screen, dpi) in [([0, 0, 1366, 768], 1.5), ([-900, 0, 0, 1600], 3.0), ([0, 0, 1024, 600], 1.0), (left, 1.0)] {
            let (at, k) = fit((screen, screen), dpi, TALL);
            assert!(k <= dpi && at[0] >= screen[0] && at[1] >= screen[1] && at[0] + (WIDE * k) as i32 <= screen[2] && at[1] + (TALL * k) as i32 <= screen[3], "{screen:?} {dpi}: {at:?} {k}");
        }
    }
    #[test]
    fn the_layout_in_use_is_there() {
        let (t, e, mut p) = (I18n::new(dh_core::i18n::Lang::En), Engine::default(), Panel::default());
        let mut c = Config::default();
        c.layouts = ["a", "b", "c", "d", "e"].map(|i| layout::Layout { id: i.into(), name: i.into(), ..layout::preset("minimal") }).to_vec();
        (c.settings.layout, c.active) = ("custom".into(), "e".into());
        e.set(c.clone());
        shots::frame([900, 900], 1.0, |ui| _ = p.content(ui, &e, &t, 0.0));
        assert_eq!(p.own, ["a", "b", "e"]);
        // another one is chosen: they stay where they are
        c.active = "a".into();
        e.set(c);
        shots::frame([900, 900], 1.0, |ui| _ = p.content(ui, &e, &t, 0.0));
        assert_eq!(p.own, ["a", "b", "e"]);
    }
    /// It is as tall as what is in it, in both languages, and drawing it changes nothing. With a folder in `DH_RASTER`, a
    /// picture of it over a game to look at.
    #[test]
    fn fits_what_is_in_it() {
        for (lang, own) in [(dh_core::i18n::Lang::Pt, false), (dh_core::i18n::Lang::En, true)] {
            let (t, e) = (I18n::new(lang), Engine::default());
            let mut c = Config::default();
            if own {
                c.layouts.push(layout::Layout { id: "a".into(), name: "My own".into(), ..layout::preset("neon") });
            }
            e.set(c.clone());
            let who = Program { pid: 7, exe: "hl2.exe".into(), name: "Half-Life 2".into() };
            e.pretend(View { phase: Phase::Live, who: Some(who), now: layout::SAMPLE.clone(), ..Default::default() }, vec![]);
            let mut p = Panel::default();
            let k = 1.5;
            let (stage, mut last) = (vec2(620.0, 780.0), 0.0);
            let px = [stage.x, stage.y].map(|v| (v * k) as usize);
            let picture = shots::frame(px, k, |ui| {
                crate::float::scene(ui.painter(), Rect::from_min_size(egui::Pos2::ZERO, stage), Sky::Day);
                last = p.tall;
                let at = Rect::from_min_size(pos2(74.0, 40.0), Vec2::splat(4000.0));
                let shift = egui::emath::TSTransform::from_translation(at.min.to_vec2());
                let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("panel"));
                ui.ctx().set_transform_layer(layer, shift);
                ui.scope_builder(UiBuilder::new().layer_id(layer).max_rect(Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(4000.0))), |ui| p.content(ui, &e, &t, 0.0));
            });
            shots::save(&format!("panel-{}", t.tx("pt", "en")), px, &picture);
            let own = [(WIDE * k) as usize, (p.tall * k) as usize];
            let (_, took) = shots::timed(own, k, |ui| {
                p.content(ui, &e, &t, 0.0);
            });
            println!("panel {own:?}: content {:?}, pixels {:?}", took[0], took[1]);
            assert!(p.tall > 380.0 && p.tall < 700.0 && p.tall == last, "{} {last}", p.tall);
            assert!(*e.config().unwrap() == c);
        }
    }
}
