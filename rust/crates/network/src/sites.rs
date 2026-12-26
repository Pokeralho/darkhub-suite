//! LuluFlix, Juuzou and Anteiku: sites of DarkHub shown inside the app, as visitors with no door to the PC.
use crate::web::{Web, after_rest, rule, window};
use dh_core::proc::Busy;
use dh_core::theme::{self, P};
use dh_core::{Cx, motion, sys, ui};
use eframe::egui::{Align, Id, Layout, Rect, Response, RichText, Sense, Ui, UiBuilder, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// WebView2 shows nothing of a download once somebody listens to it, so this page does.
#[derive(Default)]
struct Downloads {
    /// Addresses on their way, each with the question on closing DarkHub.
    now: Vec<(String, Busy)>,
    last: Option<Result<PathBuf, ()>>,
}

/// A thing that stays for a while after it was left, on the thread of the window.
pub(crate) struct Rest<T> {
    pub(crate) it: Rc<RefCell<Option<T>>>,
    /// Counts the visits: who came back meanwhile keeps it.
    visit: Rc<Cell<u32>>,
}
impl<T: 'static> Rest<T> {
    pub(crate) fn new() -> Self {
        Self { it: Rc::default(), visit: Rc::default() }
    }
    pub(crate) fn come(&self) {
        self.visit.set(self.visit.get() + 1);
    }
    /// `may` is asked when the time is over: false keeps it for longer.
    pub(crate) fn leave(&self, mut may: impl FnMut(&T) -> bool + 'static) {
        self.come();
        // only the page owns it: a closed DarkHub closes it at once
        let (it, visit, mine) = (Rc::downgrade(&self.it), self.visit.clone(), self.visit.get());
        after_rest(move || {
            let Some(it) = it.upgrade().filter(|_| visit.get() == mine) else { return true };
            let Ok(mut i) = it.try_borrow_mut() else { return false };
            let go = i.as_ref().is_none_or(&mut may);
            let old = if go { i.take() } else { None };
            drop(i);
            drop(old);
            go
        });
    }
}

struct Site {
    id: &'static str,
    home: &'static str,
    /// Where it opens the first time.
    start: &'static str,
    /// Sites with a sign-in of their own do not share cookies with the others.
    profile: &'static str,
    down: Rc<RefCell<Downloads>>,
    web: Rest<Web>,
    /// On the screen since the page was opened.
    here: bool,
    /// Where the user was when the browser was closed.
    at: Rc<RefCell<Option<String>>>,
    error: Option<String>,
    /// The shape of the page is on screen: starting the browser stops the window for a moment, and it must say why.
    said: bool,
    /// When the browser started: what it shows before its first page is an empty window.
    since: Option<Instant>,
}

pub fn page(id: &'static str) -> Box<dyn dh_core::Page> {
    let (home, start, profile) = match id {
        "luluflix" => ("https://luluflix.darkhub.ink/", "", "media"),
        "anteiku" => ("https://anteiku.darkhub.ink/", "painel", "anteiku"), // signed out, the site shows the sign-in there
        _ => ("https://juuzou.darkhub.ink/", "", "media"),
    };
    Box::new(Site { id, home, start, profile, down: Rc::default(), web: Rest::new(), here: false, at: Rc::default(), error: None, said: false, since: None })
}

/// Another site inside this page, like the sign-in of Discord: the user sees whose page it is.
fn guest<'a>(url: &'a str, home: &str) -> Option<&'a str> {
    if url.starts_with(home) {
        return None;
    }
    let host = url.strip_prefix("https://").or(url.strip_prefix("http://"))?.split(['/', '?', '#']).next()?;
    Some(host.rsplit_once('@').map_or(host, |h| h.1)).filter(|h| !h.is_empty())
}

/// A button of the bar. No tooltip: the site is a window of its own and would cover it, so the bar itself says the name.
pub(crate) fn tool<'a>(ui: &mut Ui, icon: &'static str, name: &'a str, on: bool, say: &mut Option<&'a str>) -> bool {
    let r: Response = ui.add_enabled_ui(on, |ui| ui::small(ui, ui::icon_image(icon, 16.0, P.soft))).inner;
    crate::named(&r, name);
    if r.hovered() || r.has_focus() {
        *say = Some(name);
    }
    r.clicked()
}

/// A page that is still coming, in the shape most sites have.
pub(crate) fn shape(ui: &mut Ui, r: Rect) {
    ui.painter().add(ui::plate(r, P.card, P.line));
    let mut ui = ui.new_child(UiBuilder::new().id_salt("shape").max_rect(r.shrink(24.0)));
    ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
    let w = ui.available_width();
    ui::skeleton(&mut ui, vec2(w * 0.34, 26.0));
    ui::skeleton(&mut ui, vec2(w * 0.58, 14.0));
    ui.add_space(6.0);
    let rows = ((r.bottom() - ui.cursor().top() - 24.0) / 134.0) as usize;
    for _ in 0..rows.min(5) {
        ui.horizontal(|ui| for _ in 0..4 {
            ui::skeleton(ui, vec2((w - 42.0) / 4.0, 120.0));
        });
    }
}

impl dh_core::Page for Site {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        if !std::mem::replace(&mut self.here, true) {
            self.web.come();
        }
        let name = ui::here(&ctx);
        let (icon, tint) = (name.icon, name.tint);
        let title = t.t(&format!("{}.title", self.id)).to_string();
        let slot = self.web.it.clone();
        let mut slot = slot.borrow_mut();
        let failed = self.error.clone().or(slot.as_ref().and_then(Web::failed));
        let waits = failed.is_none() && slot.as_ref().is_none_or(Web::loading);
        let (mut reload, mut say) = (false, None);

        // ---- one line, and the site gets the rest
        ui.add_space(-12.0);
        ui.horizontal(|ui| {
            ui.set_height(32.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            ui::icon(ui, icon, 20.0, tint);
            ui.add_space(4.0);
            ui.label(RichText::new(&title).font(theme::semibold(16.0)).color(P.strong));
            ui.add_space(10.0);
            let back = slot.as_ref().is_some_and(|w| w.view.can_go_back().unwrap_or(false));
            if tool(ui, "ArrowLeft", t.tx("Voltar", "Back"), back, &mut say)
                && let Some(w) = &*slot
            {
                _ = w.view.go_back();
            }
            reload = tool(ui, "RefreshCw", t.t("common.reload"), true, &mut say);
            if tool(ui, "Home", t.tx("Página inicial", "Home page"), slot.is_some(), &mut say)
                && let Some(w) = &*slot
            {
                w.load(self.home);
            }
            let url = slot.as_ref().and_then(|w| w.view.url().ok());
            if tool(ui, "ExternalLink", t.tx("Abrir no navegador", "Open in the browser"), true, &mut say) {
                sys::open_url(url.as_deref().filter(|u| u.starts_with("https://")).unwrap_or(self.home));
            }
            ui.add_space(8.0);
            if waits {
                ui::spinner(ui);
            }
            if let Some(s) = say {
                ui.label(RichText::new(s).size(12.5).color(P.muted));
            } else if waits {
                ui.label(RichText::new(t.t("embedded.connecting").replace("{name}", &title)).size(12.5).color(P.muted));
            } else if let Some(h) = url.as_deref().and_then(|u| guest(u, self.home)) {
                ui::icon(ui, "Globe", 13.0, P.warn);
                ui.label(RichText::new(t.tx("Outro site: {h}", "Another site: {h}").replace("{h}", h)).size(12.5).color(P.warn));
            } else {
                ui.add(eframe::egui::Label::new(RichText::new(t.t(&format!("{}.subtitle", self.id))).size(12.5).color(P.muted)).truncate());
            }
        });
        self.downloads(ui, t);

        let r = {
            // to the edges of the page, not only to the margin of the text
            let (c, top) = (ui.clip_rect(), ui.cursor().top());
            let full = Rect::from_min_max(pos2(ui.max_rect().left() - 14.0, top), pos2(ui.max_rect().right() + 14.0, (c.bottom() - 12.0).max(top + 300.0)));
            ui.allocate_exact_size(vec2(ui.available_width(), (full.height() - 34.0).max(0.0)), Sense::hover());
            full.intersect(Rect::from_min_max(pos2(c.left() + 8.0, top), pos2(c.right() - 8.0, f32::INFINITY)))
        };
        if let Some(e) = failed {
            let mut u = ui.new_child(UiBuilder::new().id_salt("failed").max_rect(r).layout(Layout::top_down(Align::Center)));
            u.add_space((r.height() * 0.5 - 130.0).max(0.0));
            // no browser at all, or a page that did not come
            let (title, text) = if slot.is_none() { (t.tx("O navegador embutido não abriu", "The built-in browser did not open"), t.tx("O site abre também no seu navegador. O WebView2, do Windows, é o que falta aqui.", "The site opens in your browser too. WebView2, from Windows, is what is missing here.")) } else { (t.t("embedded.failedTitle"), t.t("embedded.failedBody")) };
            ui::empty(&mut u, "Globe", title, text, |ui| {
                reload |= ui::go(ui, "RefreshCw", t.t("common.retry"), true).clicked();
                if ui::act(ui, "ExternalLink", t.tx("Abrir no navegador", "Open in the browser"), true).clicked() {
                    sys::open_url(self.home);
                }
            });
            u.add_space(8.0);
            u.label(RichText::new(e).font(theme::mono(11.5)).color(P.faint));
        }
        if reload {
            self.error = None;
            match &*slot {
                Some(w) => w.reload(),
                None => self.said = false,
            }
        }
        if slot.is_none() && self.error.is_none() {
            shape(ui, r);
            if window().is_none() {
                ctx.request_repaint_after(Duration::from_millis(200)); // the window is not on screen yet
            } else if !std::mem::replace(&mut self.said, true) {
                ctx.request_repaint();
            } else {
                let start = self.at.take().unwrap_or(format!("{}{}", self.home, self.start));
                let (a, z, c) = (self.down.clone(), self.down.clone(), ctx.clone());
                let began = move |url: String, _: &mut PathBuf| {
                    a.borrow_mut().now.push((url, Busy::new("um download de um site do DarkHub", "a download from a DarkHub site")));
                    true
                };
                let ended = move |url: String, f: Option<PathBuf>, ok: bool| {
                    let mut d = z.borrow_mut();
                    if let Some(i) = d.now.iter().position(|x| x.0 == url) {
                        d.now.remove(i);
                    }
                    d.last = Some(f.filter(|_| ok).ok_or(()));
                    c.request_repaint();
                };
                match Web::open(&ctx, self.profile, rule, |b| b.with_url(start).with_download_started_handler(began).with_download_completed_handler(ended)) {
                    Ok(w) => (*slot, self.since) = (Some(w), Some(Instant::now())),
                    Err(e) => self.error = Some(e),
                }
            }
        }
        if let Some(w) = &mut *slot {
            // a slow site shows what it has after a moment
            if self.since.is_some_and(|s| w.loading() && s.elapsed() < Duration::from_secs(3)) {
                shape(ui, r);
                ctx.request_repaint_after(Duration::from_millis(100));
            } else {
                self.since = None;
                w.place(&ctx, r);
            }
        }
    }
    /// A page that was left makes no sound, and a while later uses no memory either; it opens again where it was.
    fn hidden(&mut self, _: &mut Cx) {
        (self.here, self.said) = (false, false);
        if let Some(w) = &mut *self.web.it.borrow_mut() {
            w.hide();
        }
        let (down, at, home) = (self.down.clone(), self.at.clone(), self.home);
        self.web.leave(move |w| {
            if !down.borrow().now.is_empty() {
                return false; // closing the page would cut the download
            }
            *at.borrow_mut() = w.view.url().ok().filter(|u| u.starts_with(home));
            true
        });
    }
}
impl Site {
    fn downloads(&self, ui: &mut Ui, t: &dh_core::i18n::I18n) {
        let mut d = self.down.borrow_mut();
        let close = if !d.now.is_empty() {
            ui.horizontal(|ui| {
                ui::spinner(ui);
                ui.label(RichText::new(t.tx("Baixando para a pasta Downloads. Você pode usar outras páginas.", "Downloading to the Downloads folder. You can use other pages.")).color(P.soft));
            });
            false
        } else if let Some(r) = &d.last {
            let e = motion::enter(ui.ctx(), Id::unique((self.id, "downloaded")), motion::BASE);
            motion::arriving(ui, e, -4.0, |ui| ui.horizontal(|ui| {
                match r {
                    Ok(f) => {
                        ui::icon(ui, "CheckCircle2", 15.0, P.ok);
                        ui.label(RichText::new(format!("{} {}", t.tx("Baixado:", "Downloaded:"), f.file_name().unwrap_or_default().to_string_lossy())).color(P.text));
                        if ui::small(ui, t.tx("Mostrar na pasta", "Show in folder")).clicked() {
                            sys::show_in_folder(f);
                        }
                    }
                    Err(()) => {
                        ui::icon(ui, "AlertCircle", 15.0, P.bad);
                        ui.label(RichText::new(t.tx("O download não terminou. Tente de novo na página.", "The download did not finish. Try again on the page.")).color(P.text));
                    }
                }
                ui::icon_button(ui, "X", t.tx("Fechar o aviso", "Close the notice")).clicked()
            }).inner)
        } else {
            false
        };
        if close {
            d.last = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page that was left keeps its browser for a while, unless something still needs it; who came back keeps it.
    #[test]
    fn a_left_page_closes_its_browser() {
        let late = Instant::now() + crate::web::REST + Duration::from_secs(5);
        let (r, busy) = (Rest::new(), Rc::new(Cell::new(true)));
        *r.it.borrow_mut() = Some("browser");
        let b = busy.clone();
        r.leave(move |_| !b.get());
        crate::web::sweep(Instant::now());
        crate::web::sweep(late);
        assert!(r.it.borrow().is_some(), "a download goes on");
        r.come();
        busy.set(false);
        crate::web::sweep(late);
        assert!(r.it.borrow().is_some(), "the person is back");
        r.leave(|_| true);
        crate::web::sweep(late);
        assert!(r.it.borrow().is_none());
    }
    #[test]
    fn whose_page_it_is() {
        let g = |u| super::guest(u, "https://anteiku.darkhub.ink/");
        assert_eq!((g("https://anteiku.darkhub.ink/painel"), g("about:blank"), g("https://")), (None, None, None));
        assert_eq!(g("https://discord.com/oauth2/authorize?x=https://anteiku.darkhub.ink/"), Some("discord.com"));
        assert_eq!(g("https://anteiku.darkhub.ink.evil.com/"), Some("anteiku.darkhub.ink.evil.com"));
        assert_eq!(g("https://anteiku.darkhub.ink@evil.com/a"), Some("evil.com"));
    }
}
