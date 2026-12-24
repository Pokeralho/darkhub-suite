//! LuluFlix, Juuzou and Anteiku: sites of DarkHub shown inside the app, as visitors with no door to the PC.
use crate::web::{Web, rule};
use dh_core::proc::Busy;
use dh_core::theme::P;
use dh_core::{Cx, ui};
use eframe::egui::{RichText, Ui, vec2};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

/// WebView2 shows nothing of a download once somebody listens to it, so this page does.
#[derive(Default)]
struct Downloads {
    /// Addresses on their way, each with the question on closing DarkHub.
    now: Vec<(String, Busy)>,
    last: Option<Result<PathBuf, ()>>,
}

struct Site {
    id: &'static str,
    home: &'static str,
    /// Where it opens the first time.
    start: &'static str,
    /// Sites with a sign-in of their own do not share cookies with the others.
    profile: &'static str,
    down: Rc<RefCell<Downloads>>,
    web: Option<Web>,
    /// Where the user was when the page was closed.
    at: Option<String>,
    error: Option<String>,
    /// "Connecting" is on screen: starting the browser stops the window for a moment, and it must say why.
    said: bool,
}

pub fn page(id: &'static str) -> Box<dyn dh_core::Page> {
    let (home, start, profile) = match id {
        "luluflix" => ("https://luluflix.darkhub.ink/", "", "media"),
        "anteiku" => ("https://anteiku.darkhub.ink/", "painel", "anteiku"), // signed out, the site shows the sign-in there
        _ => ("https://juuzou.darkhub.ink/", "", "media"),
    };
    Box::new(Site { id, home, start, profile, down: Default::default(), web: None, at: None, error: None, said: false })
}

/// Another site inside this page, like the sign-in of Discord: the user sees whose page it is.
fn guest<'a>(url: &'a str, home: &str) -> Option<&'a str> {
    if url.starts_with(home) {
        return None;
    }
    let host = url.strip_prefix("https://").or(url.strip_prefix("http://"))?.split(['/', '?', '#']).next()?;
    Some(host.rsplit_once('@').map_or(host, |h| h.1)).filter(|h| !h.is_empty())
}

impl dh_core::Page for Site {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let [name, sub] = ["title", "subtitle"].map(|k| format!("{}.{k}", self.id));
        let name = t.t(&name);
        ui::title(ui, name, t.t(&sub));
        let mut reload = false;
        ui.horizontal(|ui| {
            let back = self.web.as_ref().is_some_and(|w| w.view.can_go_back().unwrap_or(false));
            if ui::button(ui, t.tx("Voltar", "Back"), back).clicked()
                && let Some(w) = &self.web
            {
                _ = w.view.go_back();
            }
            reload = ui::button(ui, t.t("common.reload"), true).clicked();
            if ui::button(ui, t.tx("Página inicial", "Home page"), self.web.is_some()).clicked()
                && let Some(w) = &self.web
            {
                w.load(self.home);
            }
            if self.error.is_none() && self.web.as_ref().is_none_or(Web::loading) {
                dh_core::ui::spinner(ui);
                ui.label(t.t("embedded.connecting").replace("{name}", name));
            }
            if let Some(h) = self.web.as_ref().and_then(|w| w.view.url().ok()).as_deref().and_then(|u| guest(u, self.home)) {
                ui::icon(ui, "Globe", 13.0, P.muted);
                ui.label(RichText::new(h).color(P.muted)).on_hover_text(t.tx("Você está em outro site.", "You are on another site."));
            }
        });
        {
            let d = self.down.borrow();
            if !d.now.is_empty() {
                ui.horizontal(|ui| {
                    dh_core::ui::spinner(ui);
                    ui.label(t.tx("Baixando para a pasta Downloads. Você pode usar outras páginas.", "Downloading to the Downloads folder. You can use other pages."));
                });
            } else if let Some(r) = &d.last {
                ui.horizontal(|ui| match r {
                    Ok(f) => {
                        ui.label(RichText::new(format!("{} {}", t.tx("Baixado:", "Downloaded:"), f.file_name().unwrap_or_default().to_string_lossy())).color(P.ok));
                        if dh_core::ui::small(ui, t.tx("Mostrar na pasta", "Show in folder")).clicked() {
                            dh_core::sys::show_in_folder(f);
                        }
                    }
                    Err(()) => _ = ui.label(RichText::new(t.tx("O download não terminou. Tente de novo na página.", "The download did not finish. Try again on the page.")).color(P.bad)),
                });
            }
        }
        let size = vec2(ui.available_width(), (ui.clip_rect().bottom() - ui.cursor().top() - 24.0).max(320.0));
        let failed = self.error.clone().or(self.web.as_ref().and_then(Web::failed));
        if let Some(e) = failed {
            ui::card(ui, |ui| {
                ui.horizontal(|ui| (ui::icon(ui, "AlertTriangle", 18.0, P.bad), ui::section(ui, t.t("embedded.failedTitle"))));
                ui.label(t.t("embedded.failedBody"));
                ui::help(ui, &e);
                reload |= ui::primary(ui, t.t("common.retry"), true).clicked();
            });
        }
        if reload {
            self.error = None;
            match &self.web {
                Some(w) => w.reload(),
                None => self.said = false,
            }
        }
        if self.web.is_none() && self.error.is_none() && !std::mem::replace(&mut self.said, true) {
            ui.ctx().request_repaint();
        } else if self.web.is_none() && self.error.is_none() {
            let start = self.at.take().unwrap_or(format!("{}{}", self.home, self.start));
            let (a, z, c) = (self.down.clone(), self.down.clone(), ui.ctx().clone());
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
            match Web::open(ui.ctx(), self.profile, rule, |b| b.with_url(start).with_download_started_handler(began).with_download_completed_handler(ended)) {
                Ok(w) => self.web = Some(w),
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(w) = &mut self.web {
            let (r, _) = ui.allocate_exact_size(size, eframe::egui::Sense::hover());
            w.place(ui.ctx(), r);
        }
    }
    /// A closed page makes no sound and uses no memory; it opens again where it was.
    fn hidden(&mut self, _: &mut Cx) {
        if !self.down.borrow().now.is_empty()
            && let Some(w) = &mut self.web
        {
            return w.hide(); // closing the page would cut the download
        }
        self.said = false;
        self.at = self.web.take().and_then(|w| w.view.url().ok()).filter(|u| u.starts_with(self.home));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn whose_page_it_is() {
        let g = |u| super::guest(u, "https://anteiku.darkhub.ink/");
        assert_eq!((g("https://anteiku.darkhub.ink/painel"), g("about:blank"), g("https://")), (None, None, None));
        assert_eq!(g("https://discord.com/oauth2/authorize?x=https://anteiku.darkhub.ink/"), Some("discord.com"));
        assert_eq!(g("https://anteiku.darkhub.ink.evil.com/"), Some("anteiku.darkhub.ink.evil.com"));
        assert_eq!(g("https://anteiku.darkhub.ink@evil.com/a"), Some("evil.com"));
    }
}
