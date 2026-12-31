//! Network area: diagnostics, SSH, downloads, sharing, catalogue sites and extensions. See rust/PORTING.md.
use dh_core::{Page, i18n::I18n, i18n::Lang};

mod bits;
mod downloads;
mod drops;
mod hotkey;
mod hub;
mod kakugan;
mod net;
mod networktools;
mod picture;
mod print;
mod share;
mod shot;
mod sites;
mod ssh;
pub mod vault_transfer;
pub mod web;

/// Menu id and page. Ids come from `dh_core::nav`.
pub fn pages() -> Vec<(&'static str, Box<dyn Page>)> {
    _ = dh_core::nav::WIDGETS.set(hub::WIDGETS); // set already: the same functions
    vec![("networktools", Box::<networktools::Tools>::default()), ("ssh", Box::<ssh::Ssh>::default()), ("downloads", Box::<downloads::Downloads>::default()), ("share", Box::<share::Page>::default()), ("kakugan", Box::<kakugan::Page>::default()), ("presets", Box::<hub::Page>::default()), ("luluflix", sites::page("luluflix")), ("juuzou", sites::page("juuzou")), ("anteiku", sites::page("anteiku"))]
}

/// A message made on another thread, which does not know the language of the screen.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Say {
    pt: String,
    en: String,
}
impl Say {
    pub fn new(pt: impl Into<String>, en: impl Into<String>) -> Self {
        Self { pt: pt.into(), en: en.into() }
    }
    pub fn of(&self, t: &I18n) -> &str {
        if t.lang == Lang::Pt { &self.pt } else { &self.en }
    }
}
macro_rules! say {
    ($pt:literal, $en:literal $(, $a:expr)* $(,)?) => { $crate::Say::new(format!($pt $(, $a)*), format!($en $(, $a)*)) };
}
pub(crate) use say;
/// Text that Windows or a server wrote.
impl From<String> for Say {
    fn from(s: String) -> Self {
        // what `proc::ps` says when a command gives no sign of life
        if let Some(more) = s.strip_prefix("timeout") {
            return say!("O Windows demorou demais para responder. Espere um pouco e tente de novo. {}", "Windows took too long to answer. Wait a little and try again. {}", more.trim());
        }
        Self { pt: s.clone(), en: s }
    }
}
impl From<std::io::Error> for Say {
    fn from(e: std::io::Error) -> Self {
        downloads::words(&e).into()
    }
}

/// The guard of a mutex, also after a thread died holding it.
pub(crate) fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A Windows notification: an icon in the tray for as long as the message lasts.
pub(crate) fn notify(title: &str, body: &str) {
    dh_core::sys::notify(title, body, false);
}

/// A name for a control without a visible label; its value is still read.
pub(crate) fn named(r: &eframe::egui::Response, name: &str) {
    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
}

/// A text field whose hint is also its name.
pub(crate) fn hinted(ui: &mut eframe::egui::Ui, e: eframe::egui::TextEdit, hint: &str) -> eframe::egui::Response {
    let r = ui.add(e.hint_text(hint));
    named(&r, hint);
    r
}

/// A line of a menu; the menu closes with the click.
pub(crate) fn menu_item(ui: &mut eframe::egui::Ui, icon: &'static str, text: &str, on: bool) -> bool {
    use eframe::egui::{Button, vec2};
    let yes = ui.add_enabled(on, Button::new((dh_core::ui::icon_image(icon, 15.0, dh_core::theme::P.soft), text)).frame_when_inactive(false).min_size(vec2(230.0, 32.0)).right_text("")).clicked();
    if yes {
        ui.close();
    }
    yes
}

/// A QR code drawn on a white square.
pub(crate) fn qr(ui: &mut eframe::egui::Ui, text: &str, side: f32, label: &str) {
    use eframe::egui::{Color32, Rect, Sense, vec2};
    let Ok(q) = qrcode::QrCode::new(text) else { return };
    let (r, resp) = ui.allocate_exact_size(vec2(side, side), Sense::hover());
    resp.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Image, true, label));
    let (n, p) = (q.width(), ui.painter());
    p.rect_filled(r, 6.0, Color32::WHITE);
    let cell = side / (n as f32 + 6.0); // three modules of margin on each side
    for (i, c) in q.to_colors().into_iter().enumerate() {
        if c == qrcode::Color::Dark {
            let at = r.min + vec2((i % n) as f32 + 3.0, (i / n) as f32 + 3.0) * cell;
            // slightly larger, so that no thin line shows between the squares
            p.rect_filled(Rect::from_min_size(at, vec2(cell + 0.3, cell + 0.3)), 0.0, Color32::BLACK);
        }
    }
}

/// For services with an API of their own: a refusal comes back with its body, and nothing is followed elsewhere.
pub(crate) fn api(limit: std::time::Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    ureq::Agent::config_builder().https_only(true).max_redirects(0).http_status_as_error(false).timeout_connect(Some(std::time::Duration::from_secs(20))).timeout_global(Some(limit)).user_agent("DarkHub").proxy(dh_core::web::proxy()).tls_config(tls).build().into()
}

/// The folder of the person. A test only has one of its own: what starts in Downloads or Pictures never gets to the real ones.
pub(crate) fn home() -> std::path::PathBuf {
    if dh_core::settings::testing() { dh_core::settings::data_dir().join("home") } else { std::env::var_os("USERPROFILE").map(Into::into).unwrap_or_default() }
}

/// The language of the app, for threads that write text without a screen.
pub(crate) fn lang() -> Lang {
    dh_core::settings::lang()
}

/// How soon a page that nobody touches asks to be drawn again, after it settled.
#[cfg(test)]
fn pace(page: &mut dyn Page) -> std::time::Duration {
    use eframe::egui;
    let ctx = egui::Context::default();
    egui_extras::install_image_loaders(&ctx);
    dh_core::theme::install(&ctx);
    let (t, sensors) = (I18n::new(Lang::Pt), dh_core::sensors::Sensors::start(|| {}));
    let mut wait = std::time::Duration::ZERO;
    for n in 0..12 {
        let i = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1100.0, 900.0))), time: Some(f64::from(n)), ..Default::default() };
        let mut o = ctx.run_ui(i, |ui| if n > 0 { page.show(ui, &mut dh_core::Cx { t: &t, sensors: &sensors, go: &mut None }) });
        o.textures_delta.clear();
        wait = o.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        std::thread::sleep(std::time::Duration::from_millis(40)); // what is read on other threads arrives
    }
    wait
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui;

    /// Every page and tab in both languages: nothing panics and every control has a name.
    #[test]
    fn pages_draw_and_controls_have_names() {
        use egui_kittest::{Harness, kittest::NodeT};
        let sensors = dh_core::sensors::Sensors::start(|| {});
        let mut bad = vec![];
        for lang in [Lang::Pt, Lang::En] {
            for (page, tabs) in [("networktools", &["", "route", "speed", "dns", "ports", "adapters", "tweaks"][..]), ("ssh", &["", "keys", "snippets", "tunnels", "known"]), ("downloads", &[""]), ("share", &[""]), ("kakugan", &[""]), ("presets", &["", "installed", "file", "ai"]), ("luluflix", &[""]), ("juuzou", &[""]), ("anteiku", &[""])] {
                for tab in tabs {
                    let mut p = pages().into_iter().find(|p| p.0 == page).unwrap().1;
                    p.open_tab(tab);
                    let (t, sensors) = (I18n::new(lang), sensors.clone());
                    let mut h = Harness::builder().with_size(egui::vec2(1100.0, 900.0)).build_ui_state(
                        move |ui, (p, ready): &mut (Box<dyn Page>, bool)| {
                            if !std::mem::replace(ready, true) {
                                egui_extras::install_image_loaders(ui.ctx());
                                dh_core::theme::install(ui.ctx());
                                return;
                            }
                            p.show(ui, &mut dh_core::Cx { t: &t, sensors: &sensors, go: &mut None });
                        },
                        (p, false),
                    );
                    // some pages read their file first
                    for _ in 0..20 {
                        h.step();
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    for n in h.root().children_recursive() {
                        let n = n.accesskit_node();
                        use egui::accesskit::Role::*;
                        if matches!(n.role(), Button | CheckBox | ComboBox | TextInput | MultilineTextInput | PasswordInput | Slider | SpinButton | RadioButton) && n.label().is_none_or(|l| l.is_empty()) {
                            bad.push(format!("{page}/{tab}: {:?} {:?}", n.role(), n.value()));
                        }
                    }
                }
            }
        }
        bad.sort();
        bad.dedup();
        assert!(bad.is_empty(), "{bad:#?}");
    }
}
