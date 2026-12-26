//! What extensions add outside their own page: screens in the menu and cards on the dashboard.
use super::frame::Frame;
use super::page::LIVE;
use super::{Hub, Record, ext, model};
use crate::lock;
use dh_core::theme::{self, P};
use dh_core::{Cx, nav, ui};
use dh_core::i18n::Lang;
use eframe::egui::{self, RichText, Sense, Ui, vec2};
use serde_json::Value;
use std::cell::RefCell;
use std::sync::Mutex;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

pub const WIDGETS: nav::Widgets = nav::Widgets { show, hidden };

pub fn icon(name: &str) -> &'static str {
    match name {
        "chart" => "Activity",
        "gauge" => "Gauge",
        "cpu" => "Cpu",
        "gamepad" => "Gamepad2",
        "wrench" => "Wrench",
        "shield" => "Shield",
        "bolt" | "star" => "Zap",
        "globe" => "Globe",
        "music" => "Music",
        "image" => "Image",
        "code" => "Code",
        "list" => "List",
        "clock" => "Clock",
        "folder" => "FolderOpen",
        _ => "Package",
    }
}
fn parts<'a>(r: &'a Record, kind: &str) -> impl Iterator<Item = (usize, &'a Value)> {
    r.pkg["contributes"][kind].as_array().filter(|_| r.is_ext()).into_iter().flatten().enumerate()
}
/// Menu id, extension and number of every screen of the installed extensions.
pub fn screens(all: &[Record]) -> impl Iterator<Item = (String, &str, usize, &Value)> {
    all.iter().flat_map(|r| {
        let id = r.pkg["id"].as_str().unwrap_or_default();
        parts(r, "pages").map(move |(n, p)| (format!("ext__{}__{}", id.replace('.', "_"), p["id"].as_str().unwrap_or_default()), id, n, p))
    })
}
/// Puts the screens in the menu whenever the list of packages changes.
pub fn publish(hub: &Hub) {
    static SEEN: Mutex<Option<u64>> = Mutex::new(None);
    let now = hub.change.load(Relaxed);
    if lock(&SEEN).replace(now) == Some(now) {
        return;
    }
    let title = |p: &Value| [Lang::Pt, Lang::En].map(|l| model::text(&p["title"], l));
    nav::set_extra(screens(&hub.list()).map(|(id, _, _, p)| nav::Extra { id: nav::extra_id(&id), icon: icon(p["icon"].as_str().unwrap_or_default()), title: title(p) }).collect());
}

struct Card {
    ext: String,
    n: usize,
    title: String,
    name: String,
    pkg: Value,
    height: f32,
    frame: Option<Result<Frame, String>>,
    since: Option<Instant>,
}
#[derive(Default)]
struct Cards {
    /// Which list of packages, and in which language.
    of: Option<(u64, Lang)>,
    all: Vec<Card>,
    /// Counts the times the dashboard was left: who came back soon finds the cards as they were.
    visit: u32,
    away: bool,
}
// a browser belongs to the thread of the window
thread_local!(static CARDS: RefCell<Cards> = RefCell::default());

/// The dashboard was left: the cards are quiet, and after a while they use no memory.
fn hidden() {
    let mine = CARDS.with_borrow_mut(|c| {
        c.all.iter_mut().for_each(|c| if let Some(Ok(f)) = &mut c.frame { f.web.hide() });
        c.visit += u32::from(!c.away);
        (!std::mem::replace(&mut c.away, true) && c.all.iter().any(|c| c.frame.is_some())).then_some(c.visit)
    });
    let Some(mine) = mine else { return };
    crate::web::after_rest(move || {
        if CARDS.with_borrow(|c| c.away && c.visit == mine) {
            end();
        }
        true
    });
}
/// Closes every card now: DarkHub is closing, and they go before its window.
pub fn end() {
    // closing a browser lets Windows deliver other messages, so nothing is borrowed meanwhile
    let old: Vec<_> = CARDS.with_borrow_mut(|c| c.all.iter_mut().filter_map(|c| c.frame.take()).collect());
    drop(old);
}
fn show(ui: &mut Ui, cx: &mut Cx) {
    let Some(l) = LIVE.get() else { return };
    CARDS.with_borrow_mut(|c| {
        c.away = false;
        let of = Some((l.hub.change.load(Relaxed), cx.t.lang));
        if c.of != of {
            let same_lang = c.of.is_some_and(|o| o.1 == cx.t.lang);
            let mut old = std::mem::take(&mut c.all);
            c.of = of;
            for r in l.hub.list() {
                for (n, w) in parts(&r, "widgets") {
                    let ext = r.pkg["id"].as_str().unwrap_or_default().to_string();
                    let kept = old.iter().position(|o| same_lang && o.ext == ext && o.n == n && o.pkg == r.pkg);
                    c.all.push(match kept {
                        Some(i) => old.swap_remove(i),
                        None => Card { title: model::text(&w["title"], cx.t.lang), name: model::text(&r.pkg["name"], cx.t.lang), pkg: r.pkg.clone(), ext, n, height: 160.0, frame: None, since: None },
                    });
                }
            }
        }
        if c.all.is_empty() {
            return;
        }
        ui.add_space(12.0);
        let columns = if ui.available_width() >= 680.0 { 2 } else { 1 };
        // a stuck one only delays the rest
        let mut busy = c.all.iter().any(|c| matches!(&c.frame, Some(Ok(f)) if f.web.loading()) && c.since.is_some_and(|s| s.elapsed() < Duration::from_secs(5)));
        if busy {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        for row in c.all.chunks_mut(columns) {
            ui.columns(columns, |cols| {
                for (ui, card) in cols.iter_mut().zip(row) {
                    ui::card(ui, |ui| draw(ui, cx, &l.hub, card, &mut busy));
                }
            });
            ui.add_space(8.0);
        }
    });
}
fn draw(ui: &mut Ui, cx: &mut Cx, hub: &std::sync::Arc<Hub>, c: &mut Card, busy: &mut bool) {
    ui.horizontal_wrapped(|ui| {
        ui::icon(ui, super::preview::icon(&c.pkg), 16.0, P.soft);
        ui.label(RichText::new(&c.title).font(theme::medium(13.0)).color(P.strong));
        ui.label(RichText::new(format!("· {}", c.name)).color(P.muted).size(12.5));
    });
    let (at, _) = ui.allocate_exact_size(vec2(ui.available_width(), c.height), Sense::hover());
    let seen = at.intersect(ui.clip_rect());
    if c.frame.is_none() {
        // starting a browser takes a moment: one at a time, in the window that is already on screen, and only when seen
        if *busy || !seen.is_positive() {
            return;
        }
        if crate::web::window().is_none() {
            ui.ctx().request_repaint_after(Duration::from_millis(200));
            return;
        }
        *busy = true;
        c.since = Some(Instant::now());
        c.frame = Some(Frame::open(ui.ctx(), hub, &c.ext, "widgets", c.n, cx.t.lang));
        ui.ctx().request_repaint();
    }
    let error = match c.frame.as_ref() {
        Some(Err(e)) => Some(e.clone()),
        Some(Ok(f)) => f.web.failed(),
        None => None,
    };
    if let Some(e) = error {
        ui.put(at, egui::Label::new(RichText::new(format!("{}: {e}", cx.t.t("ext.loadError"))).color(P.warn)).wrap());
        return;
    }
    let Some(Ok(f)) = &mut c.frame else { return };
    if f.sensors() {
        *lock(&hub.sensors) = ext::readings(&cx.sensors.snapshot());
    }
    f.deliver();
    f.web.place_in(ui.ctx(), at, ui.clip_rect());
    if let Some(h) = lock(&f.said).height.take() {
        c.height = h;
        ui.ctx().request_repaint();
    }
    f.wishes(cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_ids() {
        let all: Vec<Record> = ext::shipped().into_iter().map(|p| serde_json::from_value(serde_json::json!({ "pkg": p, "risk": "low", "at": "" })).unwrap()).collect();
        let ids: Vec<String> = screens(&all).map(|s| s.0).collect();
        assert!(ids.iter().any(|i| i.starts_with("ext__pokeralho_conta-gotas__")), "{ids:?}");
        for i in ["puzzle", "chart", "gauge", "cpu", "gamepad", "wrench", "shield", "bolt", "globe", "music", "image", "code", "list", "star", "clock", "folder"] {
            assert!(ui::has_icon(icon(i)), "{i}");
        }
    }
}
