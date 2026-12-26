//! One package on the screen: what it is and what it would change here, before anything changes.
use super::model::{self, Problem, Risk};
use super::{Preview, Row};
use crate::bits;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{sys, ui};
use eframe::egui::{self, Color32, FontId, RichText, Role, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};
use serde_json::Value;

/// A drawing for a package: the one its first screen asks for, or what its tags are about.
pub fn icon(pkg: &Value) -> &'static str {
    let tag = |all: &[&str]| pkg["tags"].as_array().is_some_and(|a| a.iter().any(|x| all.iter().any(|y| x == y)));
    match pkg["type"].as_str() {
        Some("extension") => pkg["contributes"]["pages"][0]["icon"].as_str().map_or("Puzzle", super::widgets::icon),
        _ if tag(&["gaming", "games", "fps"]) => "Gamepad2",
        _ if tag(&["laptop", "battery"]) => "Laptop",
        _ if tag(&["privacy", "telemetry"]) => "ShieldCheck",
        _ if tag(&["network", "internet"]) => "Network",
        Some("preset") => "Sliders",
        _ => "Package",
    }
}
pub fn kind<'a>(t: &'a I18n, pkg: &Value) -> &'a str {
    match pkg["type"].as_str() {
        Some("extension") => t.t("hub.type.extension"),
        Some("preset") => t.t("hub.type.preset"),
        _ => t.t("hub.type.module"),
    }
}
/// The colour is for a risk that deserves a look; a low one is quiet.
pub fn risk(t: &I18n, r: Risk) -> (&str, Color32) {
    match r {
        Risk::Low => (t.t("hub.risk.low"), P.muted),
        Risk::Medium => (t.t("hub.risk.medium"), P.warn),
        Risk::High => (t.t("hub.risk.high"), P.bad),
    }
}
pub fn by(t: &I18n, pkg: &Value) -> String {
    format!("{} @{}", t.t("hub.by"), pkg["author"]["github"].as_str().or(pkg["author"].as_str()).unwrap_or("?"))
}

/// A condition of a package in words. The rules write it as `ram.gb {"gte":16}`.
pub fn needs(t: &I18n, why: &str) -> String {
    let Some((k, v)) = why.split_once(' ').and_then(|(k, v)| Some((k, serde_json::from_str::<Value>(v).ok()?))) else { return why.into() };
    let one = |v: &Value| match v.as_str() {
        Some("laptop") => t.tx("notebook", "a laptop").into(),
        Some("desktop") => t.tx("computador de mesa", "a desktop").into(),
        Some("nvidia") => "NVIDIA".into(),
        Some("amd") => "AMD".into(),
        Some("intel") => "Intel".into(),
        _ => v.to_string(),
    };
    let what = v.as_array().map_or_else(|| one(&v), |a| a.iter().map(one).collect::<Vec<_>>().join(t.tx(" ou ", " or ")));
    let (from, only) = (v["gte"].as_u64(), v.is_object() && v.as_object().is_some_and(|o| o.len() == 1));
    let say = |pt: &str, en: &str| t.tx(pt, en).replace("{}", &what);
    match (k, from) {
        ("os.build", Some(n)) if only => t.tx("precisa do Windows build {} ou mais novo", "needs Windows build {} or newer").replace("{}", &n.to_string()),
        ("ram.gb", Some(n)) if only => t.tx("precisa de {} GB de memória ou mais", "needs {} GB of memory or more").replace("{}", &n.to_string()),
        ("chassis", _) => say("só para {}", "only for {}"),
        ("cpu.vendor", _) => say("só com processador {}", "only with an {} processor"),
        ("gpu.vendor", _) => say("só com placa de vídeo {}", "only with an {} graphics card"),
        ("gpu.dedicated", _) => if v == true { t.tx("precisa de placa de vídeo dedicada", "needs a dedicated graphics card") } else { t.tx("só sem placa de vídeo dedicada", "only without a dedicated graphics card") }.into(),
        ("net.wired", _) => if v == true { t.tx("só com internet por cabo", "only with a wired connection") } else { t.tx("só sem internet por cabo", "only without a wired connection") }.into(),
        ("darkos", _) => if v == true { t.tx("só no DarkOS", "only on DarkOS") } else { t.tx("só fora do DarkOS", "only outside DarkOS") }.into(),
        _ => why.into(),
    }
}

/// Icon, name, author and the words about its state. `more`: other badges.
pub fn title(ui: &mut Ui, t: &I18n, pkg: &Value, size: f32, badges: &[(String, Color32)]) {
    ui.horizontal(|ui| {
        ui::glyph(ui, icon(pkg), ui::here(ui.ctx()).tint, size);
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let name = Some(model::text(&pkg["name"], t.lang)).filter(|n| !n.is_empty()).unwrap_or(t.tx("Pacote sem nome", "Package without a name").into());
            ui.add(egui::Label::new(RichText::new(name).font(theme::display(18.0)).color(P.strong)).wrap());
            // a text that was pasted may have none of these
            let who = pkg["author"].is_object().then(|| by(t, pkg));
            let line: Vec<String> = who.into_iter().chain(pkg["version"].as_str().map(|v| format!("v{v}"))).chain(pkg["id"].as_str().map(String::from)).collect();
            if !line.is_empty() {
                ui.add(egui::Label::new(RichText::new(line.join(" · ")).size(12.0).color(P.muted)).truncate());
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
                if pkg["type"].is_string() {
                    ui::badge(ui, kind(t, pkg), P.soft);
                }
                for (s, c) in badges {
                    ui::badge(ui, s, *c);
                }
            });
        });
    });
}

/// How many things change, in words.
pub fn count(t: &I18n, p: &Preview) -> String {
    let n = |f: fn(&&Row) -> bool| p.rows.iter().filter(f).count();
    let (now, done, missing) = (n(|r| !r.done && !r.missing), n(|r| r.done), n(|r| r.missing));
    let mut all = vec![match now {
        0 => t.tx("nada a mudar", "nothing to change").to_string(),
        1 => t.tx("1 mudança", "1 change").into(),
        n => t.tx("{} mudanças", "{} changes").replace("{}", &n.to_string()),
    }];
    if done > 0 {
        all.push(if done == 1 { t.tx("1 já está assim", "1 is already so").into() } else { t.tx("{} já estão assim", "{} are already so").replace("{}", &done.to_string()) });
    }
    if missing > 0 {
        all.push(if missing == 1 { t.tx("1 não existe neste Windows", "1 does not exist in this Windows").into() } else { t.tx("{} não existem neste Windows", "{} do not exist in this Windows").replace("{}", &missing.to_string()) });
    }
    if p.rows.iter().any(|r| r.requires_reboot && !r.done && !r.missing) {
        all.push(t.tx("pede para reiniciar o Windows", "asks to restart Windows").into());
    }
    all.join(" · ")
}

/// One change: what, why, and how it is now and after. A line drawn by hand, so that names of any length keep the shape.
fn change(ui: &mut Ui, t: &I18n, r: &Row, ext: bool, first: bool) {
    let mark = match () {
        _ if ext && r.target.is_empty() => if r.group == t.tx("Permissão", "Permission") { "KeyRound" } else { "AppWindow" },
        _ if ext => "Globe",
        _ if r.group == t.tx("Registro", "Registry") => "Brackets",
        _ if r.group == t.tx("Serviço", "Service") => "Server",
        _ if r.group == t.tx("Tarefa agendada", "Scheduled task") => "Clock",
        _ => "Sliders",
    };
    let (word, color) = if r.missing { (t.tx("não existe aqui", "not on this PC"), P.muted) } else if r.done { (t.t("hub.already"), P.ok) } else { (t.t("hub.willChange"), P.corona) };
    let (word, color) = if ext { (r.group.as_str(), P.muted) } else { (word, color) };
    // the end of a path says what it is
    let (path, name) = if mark == "Brackets" || mark == "Clock" { r.title.rsplit_once('\\').unwrap_or(("", &r.title)) } else { ("", r.title.as_str()) };
    let wide = ui.available_width();
    let values = !ext && !r.missing;
    let slim = wide < 620.0;
    let badge = ui::text_in(ui, word, theme::medium(10.5), color, 130.0, 1);
    let now = values.then(|| ui::text_in(ui, r.current.as_deref().unwrap_or(t.t("hub.absent")), theme::mono(11.5), if r.done { P.soft } else { P.muted }, 150.0, 1));
    let after = (values && !r.done).then(|| ui::text_in(ui, &r.target, theme::mono(11.5), P.strong, 190.0, 1));
    let value_w = now.as_ref().map_or(0.0, |n| n.size().x) + after.as_ref().map_or(0.0, |a| a.size().x + 26.0);
    let badge_w = badge.size().x + 12.0;
    let right = badge_w + 14.0 + if slim { 0.0 } else { value_w + 14.0 };
    let room = (wide - 34.0 - right).max(80.0);
    let a = ui::text_in(ui, name, theme::medium(13.0), if r.missing { P.soft } else { P.text }, room, 2);
    let small = FontId::proportional(12.0);
    let note = if ext { r.target.as_str() } else { r.note.as_str() };
    let b = (!note.is_empty()).then(|| ui::text_in(ui, note, small.clone(), P.muted, wide - 34.0 - if slim { 0.0 } else { right }, 3));
    let c = (!path.is_empty()).then(|| ui::text_in(ui, path, theme::mono(11.0), P.faint, wide - 34.0 - if slim { 0.0 } else { right }, 1));
    let tall = |g: &Option<std::sync::Arc<egui::Galley>>| g.as_ref().map_or(0.0, |g| g.size().y + 2.0);
    let under = if slim && value_w > 0.0 { 18.0 } else { 0.0 };
    let h = a.size().y + tall(&b) + tall(&c) + under;
    let (rect, resp) = ui.allocate_exact_size(vec2(wide, h + 18.0), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{}: {}. {}{} {word}. {note}", r.group, r.title, now.as_ref().map(|n| n.text()).unwrap_or_default(), if after.is_some() { format!(" -> {}", r.target) } else { String::new() })));
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter();
    if !first {
        p.hline(rect.x_range(), rect.top(), Stroke::new(1.0, P.line));
    }
    let top = rect.top() + 9.0;
    let middle = top + a.size().y / 2.0;
    ui::icon_at(ui, mark, pos2(rect.left() + 11.0, middle.min(top + 9.0)), 15.0, if r.missing || r.done { P.faint } else { P.soft });
    let left = rect.left() + 34.0;
    let mut y = top;
    p.galley(pos2(left, y), a.clone(), P.text);
    y += a.size().y + 2.0;
    for g in [b, c].into_iter().flatten() {
        let h = g.size().y;
        p.galley(pos2(left, y), g, P.muted);
        y += h + 2.0;
    }
    let at = egui::Rect::from_min_size(pos2(rect.right() - badge_w, top - 1.0), badge.size() + vec2(12.0, 5.0));
    p.rect_filled(at, 6.0, color.gamma_multiply(0.13));
    p.galley(at.min + vec2(6.0, 2.5), badge, color);
    if let Some(now) = now {
        let mut x = if slim { left } else { at.left() - 14.0 - value_w };
        let line = if slim { y + 8.0 } else { at.center().y };
        let w = now.size().x;
        p.galley(pos2(x, line - now.size().y / 2.0), now, P.muted);
        if let Some(after) = after {
            x += w + 13.0;
            ui::icon_at(ui, "ArrowRight", pos2(x, line), 12.0, P.faint);
            p.galley(pos2(x + 13.0, line - after.size().y / 2.0), after, P.strong);
        }
    }
    if r.title.chars().count() > 40 || r.target.chars().count() > 24 {
        resp.on_hover_text(if r.target.is_empty() { r.title.clone() } else { format!("{}\n{} -> {}", r.title, r.current.as_deref().unwrap_or(t.t("hub.absent")), r.target) });
    }
}

/// Everything it would do here. The head of the package is drawn by who calls.
pub fn changes(ui: &mut Ui, t: &I18n, p: &Preview) {
    let ext = p.pkg["type"] == "extension";
    if let Some(why) = &p.not_for {
        ui::notice(ui, P.warn, &format!("{}: {}.", t.t("hub.notFor"), needs(t, why)));
    }
    ui.horizontal_wrapped(|ui| {
        ui::section(ui, if ext { t.tx("O que ela pode fazer", "What it can do") } else { t.t("hub.col.what") });
        if !ext {
            ui.label(RichText::new(count(t, p)).size(12.5).color(P.muted));
        }
    });
    if ext {
        ui::help(ui, t.t("ext.previewHint"));
    }
    ui::card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.set_width(ui.available_width());
        for (n, r) in p.rows.iter().enumerate() {
            change(ui, t, r, ext, n == 0);
        }
        if p.rows.is_empty() {
            ui::help(ui, t.tx("Nada se aplica a este PC.", "Nothing applies to this PC."));
        }
    });
    if !p.skipped.is_empty() {
        ui::fold(format!("{} ({})", t.t("hub.skipped"), p.skipped.len())).show(ui, |ui| {
            for r in &p.skipped {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{}: {}", r.group, r.title)).color(P.soft));
                    ui.label(RichText::new(needs(t, &r.target)).size(12.5).color(P.muted));
                });
            }
        });
    }
    if !p.findings.is_empty() {
        let bad = p.findings.iter().any(|f| f.high);
        ui::fold(RichText::new(format!("{} ({})", t.t("ext.findings"), p.findings.len())).color(if bad { P.warn } else { P.soft })).show(ui, |ui| {
            for f in p.findings.iter().take(20) {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(format!("{}:{}", f.file, f.line)).font(theme::mono(11.5)).color(P.muted));
                    ui.label(RichText::new(t.tx(f.pt, f.en)).color(if f.high { P.warn } else { P.soft }));
                });
            }
        });
    }
    let all: Vec<&str> = p.pkg["evidence"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if !all.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(t.t("hub.evidence")).size(12.5).color(P.muted));
            for u in all {
                let host = url::Url::parse(u).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| u.into());
                if ui::small(ui, (ui::icon_image("ExternalLink", 13.0, P.soft), host)).on_hover_text(u).clicked() {
                    sys::open_url(u);
                }
            }
        });
    }
}

/// Why it cannot be installed at all.
pub fn refused(ui: &mut Ui, t: &I18n, all: &[Problem]) {
    ui::notice(ui, P.bad, t.t("hub.invalid"));
    ui::card(ui, |ui| {
        ui.set_width(ui.available_width());
        for p in all {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&p.path).font(theme::mono(12.0)).color(P.muted));
                ui.label(p.say.of(t));
            });
        }
    });
}

/// One package of the catalogue. `note`: words at the bottom, with their colour. Clicked?
pub fn tile(ui: &mut Ui, t: &I18n, p: &Value, notes: &[(String, Color32)], installed: bool, fits: bool) -> bool {
    let name = model::text(&p["name"], t.lang);
    let about = model::text(&p["description"], t.lang);
    let words = format!("{name}. {}. {about}{}", kind(t, p), if installed { format!(" {}", t.t("hub.isInstalled")) } else { String::new() });
    bits::card(ui, 142.0, &words, false, |ui, hot| {
        let tint = ui::here(ui.ctx()).tint;
        let line = format!("{} · v{}", by(t, p), p["version"].as_str().unwrap_or("?"));
        let head = bits::title(ui, icon(p), if fits { tint } else { P.faint }, hot, &name, &line, false, if installed { 92.0 } else { 0.0 });
        let r = ui.max_rect();
        if installed {
            bits::light(ui, pos2(r.right(), head.center().y), Some(P.ok), t.t("hub.isInstalled"));
        }
        let g = ui::text_in(ui, &about, FontId::proportional(12.0), ui::quiet(hot), r.width(), 2);
        ui.painter().galley(pos2(r.left(), r.top() + 54.0), g, P.muted);
        let mut low = ui.new_child(egui::UiBuilder::new().id_salt("words").max_rect(egui::Rect::from_min_max(pos2(r.left(), r.bottom() - 20.0), r.max)).layout(egui::Layout::left_to_right(egui::Align::Center)));
        low.spacing_mut().item_spacing.x = 6.0;
        ui::badge(&mut low, kind(t, p), P.soft);
        for (s, c) in notes {
            if ui::text_in(&low, s, theme::medium(10.5), *c, f32::INFINITY, 1).size().x + 12.0 <= low.available_width() {
                ui::badge(&mut low, s, *c);
            }
        }
    }).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    #[test]
    fn conditions_in_words() {
        let t = I18n::new(Lang::Pt);
        for (a, b) in [
            (r#"ram.gb {"gte":16}"#, "precisa de 16 GB de memória ou mais"),
            (r#"chassis "laptop""#, "só para notebook"),
            (r#"gpu.vendor ["nvidia","amd"]"#, "só com placa de vídeo NVIDIA ou AMD"),
            ("darkos true", "só no DarkOS"),
            (r#"ram.gb {"gte":4,"lt":9}"#, r#"ram.gb {"gte":4,"lt":9}"#),
            ("precisa do DarkHub 2.0 ou mais novo", "precisa do DarkHub 2.0 ou mais novo"),
        ] {
            assert_eq!(needs(&t, a), b);
        }
    }
    #[test]
    fn every_package_has_a_drawing() {
        for p in super::super::SHIPPED.iter().map(|s| model::parse(s.1).unwrap()).chain(super::super::ext::shipped()) {
            assert!(ui::has_icon(icon(&p)), "{}", p["id"]);
        }
        for i in ["KeyRound", "AppWindow", "Globe", "Brackets", "Server", "Clock", "Sliders"] {
            assert!(ui::has_icon(i), "{i}");
        }
    }
}
