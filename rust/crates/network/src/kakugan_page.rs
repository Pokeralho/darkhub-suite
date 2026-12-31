//! The screen of Kakugan. Everything it knows comes from `Kg`, which works on threads.
use super::*;
use crate::bits;
use crate::picture::{From, Pictures};
use dh_core::{Background, motion, theme};
use eframe::egui::{Align, Color32, ColorImage, Id, Layout, Rect, Sense, Shape, Stroke, TextureHandle, UiBuilder, epaint, pos2, vec2};
use std::sync::OnceLock;

/// What the screen shows of the state, copied when nobody is changing it.
#[derive(Clone, Default)]
struct View {
    status: Option<Status>,
    offers: Vec<Offer>,
    me: Option<Me>,
    dash: Option<Dash>,
    names: BTreeMap<u64, String>,
    hits: Vec<Game>,
    msg: Option<Result<Say, Say>>,
    busy: bool,
    loaded: bool,
    ended: bool,
    /// Windows did not seal the session: it is not in the file.
    loose: bool,
    fresh: Option<Instant>,
    qr: Option<Attempt>,
    notify: bool,
    auto_pause: bool,
    signed: bool,
}
impl View {
    fn of(s: &State) -> Self {
        Self { status: s.status.clone(), offers: s.offers.clone(), me: s.me.clone(), dash: s.dash.clone(), names: s.names.clone(), hits: s.hits.clone(), msg: s.msg.clone(), busy: s.busy > 0, loaded: s.loaded, ended: s.ended, fresh: s.fresh, qr: s.qr.as_ref().map(|q| q.0.clone()), notify: s.d.notify, auto_pause: s.d.auto_pause, signed: s.token.is_some(), loose: s.token.is_some() && s.d.session.is_none() }
    }
    fn game(&self, id: u64) -> String {
        self.names.get(&id).cloned().unwrap_or(format!("App {id}"))
    }
}

struct Edit {
    id: String,
    name: String,
    list: Vec<u64>,
    find: String,
    /// The list was sent: the window closes when the site accepts it.
    saving: bool,
}

#[derive(Default)]
pub struct Page {
    k: Arc<OnceLock<Arc<Kg>>>,
    started: bool,
    v: View,
    login: (String, String),
    /// Asked to sign in with a field empty: the line under the buttons says which.
    missing: bool,
    codes: BTreeMap<String, String>,
    edit: Option<Edit>,
    typed: Option<Instant>,
    remove: Option<Account>,
    pics: Pictures,
    eye: Option<TextureHandle>,
}

fn date(s: &str, lang: Lang) -> String {
    chrono::DateTime::parse_from_rfc3339(s).map_or("--".into(), |d| d.with_timezone(&chrono::Local).format(if lang == Lang::Pt { "%d/%m/%Y" } else { "%Y-%m-%d" }).to_string())
}
pub(super) fn price(cents: i64) -> String {
    format!("R$ {},{:02}", cents / 100, cents % 100)
}
/// Payment, account creation and terms stay on the website.
fn site(path: &str) {
    sys::open_url(&format!("{SITE}{path}"));
}
/// The state of an account in words, and its light.
fn state(t: &I18n, a: &Account) -> (String, Option<Color32>) {
    let key = format!("kg.state.{}", a.state);
    let text = t.t(&key);
    let color = match a.state.as_str() {
        "online" => Some(P.ok),
        "connecting" => Some(P.warn),
        "paused" | "stopped" => None,
        _ => Some(P.warn),
    };
    (if text == key { a.state.clone() } else { text.into() }, color)
}
/// The eye of the service, as light: it takes the colour of the section.
fn eye() -> Option<ColorImage> {
    let i = image::load_from_memory(include_bytes!("../assets/kakugan.png")).ok()?.to_luma8();
    let size = [i.width() as usize, i.height() as usize];
    Some(ColorImage::new(size, i.pixels().map(|p| Color32::from_white_alpha(p.0[0])).collect()))
}

impl Page {
    /// A name and a password, on the card that says what this is.
    fn welcome(&mut self, ui: &mut Ui, t: &I18n, k: &Arc<Kg>) {
        let tall = if self.v.ended { 364.0 } else { 316.0 }; // the notice takes two lines on a small window
        let tint = ui::here(ui.ctx()).tint;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, P.line));
        // the picture at the left, going into the card
        let w = (r.width() * 0.46).min(470.0);
        let art = Rect::from_min_size(r.min, vec2(w, tall)).shrink(1.0);
        let tex = self.eye.get_or_insert_with(|| ui.ctx().load_texture("kakugan", eye().unwrap_or_default(), Default::default()));
        let e = motion::grow(ui.ctx(), Id::unique("kg-eye"), 0.6);
        let zoom = 1.12 - 0.12 * e;
        let wide = (art.width() / art.height() / 2.0 / zoom).min(1.0);
        let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(wide, 1.0 / zoom));
        ui.painter().add(Shape::Rect(epaint::RectShape::filled(art, egui::CornerRadius { nw: 11, sw: 11, ne: 0, se: 0 }, tint.gamma_multiply(0.85 * e)).with_texture(tex.id(), uv)));
        let fade = Rect::from_min_max(pos2(art.right() - w * 0.55, art.top()), art.max + vec2(1.0, 0.0));
        let mut m = epaint::Mesh::default();
        for (at, c) in [(fade.left_top(), Color32::TRANSPARENT), (fade.right_top(), P.card), (fade.right_bottom(), P.card), (fade.left_bottom(), Color32::TRANSPARENT)] {
            m.colored_vertex(at, c);
        }
        m.add_triangle(0, 1, 2);
        m.add_triangle(0, 2, 3);
        ui.painter().add(m);

        let inside = Rect::from_min_max(pos2(r.left() + w + 8.0, r.top() + 24.0), r.max - vec2(26.0, 14.0));
        let mut u = ui.new_child(UiBuilder::new().id_salt("welcome").max_rect(inside));
        let u = &mut u;
        u.spacing_mut().item_spacing.y = 5.0;
        u.label(RichText::new(t.tx("Sua Steam jogando 24 horas por dia", "Your Steam playing around the clock")).font(theme::display(20.0)).color(P.strong));
        u.add(egui::Label::new(RichText::new(t.tx("Horas e cartas no automático, num servidor que não desliga.", "Hours and cards by themselves, on a server that never turns off.")).color(P.muted)).wrap());
        u.add_space(6.0);
        if self.v.ended {
            ui::notice(u, P.warn, t.tx("Sua sessão terminou. Entre de novo para ver as contas e receber avisos.", "Your session ended. Sign in again to see the accounts and get warnings."));
        }
        let wide = u.available_width().min(380.0);
        let l = u.label(RichText::new("E-mail").size(12.0).color(P.muted));
        let mail = u.add(TextEdit::singleline(&mut self.login.0).char_limit(200).desired_width(wide)).labelled_by(l.id);
        let l = u.label(RichText::new(t.t("kg.login.password")).size(12.0).color(P.muted));
        let e = u.add(TextEdit::singleline(&mut self.login.1).password(true).char_limit(200).desired_width(wide)).labelled_by(l.id);
        let enter = e.lost_focus() && u.input(|i| i.key_pressed(egui::Key::Enter));
        u.add_space(4.0);
        u.horizontal(|ui| {
            let asked = ui::go(ui, "ArrowRight", t.t("kg.login.submit"), !self.v.busy).clicked() || enter && !self.v.busy;
            // the button is there from the start, and leads to what is missing
            let missing = if !self.login.0.contains('@') { Some(&mail) } else if self.login.1.is_empty() { Some(&e) } else { None };
            if asked && let Some(field) = missing {
                field.request_focus();
                self.missing = true;
            } else if asked {
                let body = json!({ "email": self.login.0.trim(), "password": std::mem::take(&mut self.login.1) });
                k.go(move |k| {
                    let me = k.ask("POST", "/api/auth/login", Some(body))?;
                    lock(&k.s).me = Some(me);
                    k.dashboard().map(|()| None)
                });
            }
            if ui::act(ui, "ExternalLink", t.t("kg.login.create"), true).clicked() {
                site("/criar-conta");
            }
        });
        let what = if !self.login.0.contains('@') { t.tx("Escreva o e-mail da sua conta do Kakugan.", "Type the e-mail of your Kakugan account.") } else if self.login.1.is_empty() { t.tx("Falta a senha do Kakugan.", "The password of Kakugan is missing.") } else { "" };
        self.missing &= !what.is_empty();
        let (text, color) = if self.missing { (what, P.warn) } else { (t.t("kg.login.note"), P.muted) };
        u.add(egui::Label::new(RichText::new(text).size(11.5).color(color)).wrap());
    }

    fn plans(&mut self, ui: &mut Ui, t: &I18n) {
        const MIN: f32 = 236.0;
        let tint = ui::here(ui.ctx()).tint;
        // every card as tall as the one with the most to say
        let all = ui.available_width();
        let cols = (((all + 10.0) / (MIN + 10.0)) as usize).clamp(1, self.v.offers.len());
        let w = (all - 10.0 * (cols - 1) as f32) / cols as f32 - 32.0;
        let words = |ui: &Ui, s: &str, w: f32, c: Color32| ui::text_in(ui, s, egui::FontId::proportional(12.5), c, w, 3);
        let tall = self.v.offers.iter().map(|p| {
            let f: f32 = p.features.iter().map(|f| words(ui, f, w - 22.0, P.soft).size().y + 6.0).sum();
            f + words(ui, &p.summary, w, P.muted).size().y
        }).fold(0.0, f32::max) + 158.0;
        ui::grid(ui, MIN, self.v.offers.len(), |ui, i| {
            let p = &self.v.offers[i];
            motion::staged(ui, |ui| {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
                let hot = ui::surface(ui, r, &resp, tint, p.highlight);
                let at = r.shrink2(vec2(16.0, 14.0));
                let name = ui::text_in(ui, &p.name, theme::semibold(14.5), P.strong, at.width() - if p.highlight { 90.0 } else { 0.0 }, 1);
                ui.painter().galley(at.min, name, P.strong);
                if p.highlight {
                    let mut c = ui.new_child(UiBuilder::new().id_salt("best").max_rect(Rect::from_min_size(at.min, vec2(at.width(), 20.0))).layout(Layout::right_to_left(Align::Center)));
                    ui::badge(&mut c, t.tx("recomendado", "recommended"), P.corona);
                }
                let mut y = at.top() + 26.0;
                let g = ui::text_in(ui, &price(p.price_cents), theme::display(26.0), if p.highlight { P.corona } else { P.strong }, at.width(), 1);
                let high = g.size().y;
                ui.painter().galley(pos2(at.left(), y), g, P.strong);
                y += high + 4.0;
                let g = words(ui, &p.summary, at.width(), ui::quiet(hot));
                let high = g.size().y;
                ui.painter().galley(pos2(at.left(), y), g, P.muted);
                y += high + 12.0;
                for f in &p.features {
                    let g = words(ui, f, at.width() - 22.0, P.soft);
                    let high = g.size().y;
                    ui::icon_at(ui, "Check", pos2(at.left() + 7.0, y + 8.0), 13.0, tint);
                    ui.painter().galley(pos2(at.left() + 22.0, y), g, P.soft);
                    y += high + 6.0;
                }
                let foot = Rect::from_min_max(pos2(at.left(), at.bottom() - 32.0), at.max);
                let mut c = ui.new_child(UiBuilder::new().id_salt("buy").max_rect(foot).layout(Layout::left_to_right(Align::Center)));
                // the id goes in an address
                let b = ui::act(&mut c, "ExternalLink", t.t("kg.buy"), !p.id.is_empty() && p.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
                crate::named(&b, &format!("{}: {}", t.t("kg.buy"), p.name));
                if b.clicked() {
                    site(&format!("/assinar/{}", p.id));
                }
            });
        });
    }

    /// What all the accounts are doing, in four numbers.
    fn numbers(&self, ui: &mut Ui, t: &I18n, d: &Dash) {
        let tint = ui::here(ui.ctx()).tint;
        let all: Vec<&Account> = d.accounts().collect();
        let on: Vec<&&Account> = all.iter().filter(|a| a.state == "online" && !a.playing_elsewhere).collect();
        let games: HashSet<u64> = on.iter().flat_map(|a| a.games.iter().copied()).collect();
        let farming: usize = on.iter().filter_map(|a| a.cards.as_ref()).map(|c| c.farming.len()).sum();
        let (cards, left) = all.iter().filter_map(|a| a.cards.as_ref()).fold((0, 0), |s, c| (s.0 + c.cards_left, s.1 + c.games_left));
        let need = all.iter().filter(|a| a.need().is_some() || a.state == "missing").count();
        let next = d.plans.iter().filter(|p| p.active).map(|p| p.expires_at.as_str()).min().unwrap_or_default();
        let hours: Vec<&Plan> = d.plans.iter().filter(|p| p.active && p.kind == "HOURS").collect();
        let n = |n: usize| n.to_string();
        let words = match need {
            0 => t.tx("contas farmando", "accounts farming").to_string(),
            1 => t.tx("1 conta espera por você", "1 account waits for you").into(),
            k => t.tx("{n} contas esperam por você", "{n} accounts wait for you").replace("{n}", &n(k)),
        };
        let mut cells = vec![
            ("Users", t.tx("Contas", "Accounts"), format!("{}/{}", on.len(), all.len()), words, None),
            ("Gamepad2", t.tx("Jogos no ar", "Games running"), n(games.len() + farming), t.tx("contando horas agora", "counting hours now").into(), None),
            ("Layers", t.tx("Cartas para cair", "Cards to drop"), cards.to_string(), t.tx("em {n} jogos", "in {n} games").replace("{n}", &left.to_string()), None),
        ];
        if hours.is_empty() {
            cells.push(("Clock", t.t("kg.until"), date(next, t.lang), t.tx("o plano que vence primeiro", "the plan that ends first").into(), None));
        } else {
            let (total, used) = hours.iter().fold((0, 0), |s, p| (s.0 + p.minutes_total, s.1 + p.minutes_used));
            let part = if total > 0 { used as f32 / total as f32 } else { 0.0 };
            cells.push(("Clock", t.tx("Horas restantes", "Hours left"), format!("{} h", ((total - used) / 60).max(0)), t.tx("de {n} h", "of {n} h").replace("{n}", &(total / 60).to_string()), Some(part.clamp(0.0, 1.0))));
        }
        ui::grid(ui, 170.0, cells.len(), |ui, i| {
            let (icon, label, value, detail, level) = &cells[i];
            ui::metric(ui, ui::Metric { icon, tint, label, value, detail, level: *level, alarm: level.is_some(), link: false });
        });
    }

    fn account(&mut self, ui: &mut Ui, t: &I18n, k: &Arc<Kg>, p: &Plan, a: &Account) {
        const SHOWN: usize = 5;
        let idle = !self.v.busy;
        let path = format!("/api/accounts/{}", enc(&a.id));
        let tint = ui::here(ui.ctx()).tint;
        let need = a.need();
        let cards = a.cards.as_ref().filter(|c| c.cards_left > 0 || !c.farming.is_empty());
        // hours of the chosen games, and the ones that drop cards now
        let mut run: Vec<(Option<u64>, String, i64)> = cards.iter().flat_map(|c| &c.farming).map(|g| (self.v.names.iter().find(|n| *n.1 == g.name).map(|n| *n.0), g.name.clone(), g.cards_remaining)).collect();
        run.extend(a.games.iter().map(|g| (Some(*g), self.v.game(*g), 0)));
        let chosen = p.kind != "CARDS";
        let tall = 84.0 + if run.is_empty() && !chosen { 0.0 } else { 62.0 } + if need.is_some() { 46.0 } else { 0.0 };
        motion::staged(ui, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), tall), Sense::hover());
            if !ui.is_rect_visible(r) {
                return;
            }
            ui::surface(ui, r, &resp, tint, false);
            let at = r.shrink2(vec2(16.0, 14.0));
            // ---- who, how it is, and the button that stops or starts it
            let top = Rect::from_min_size(at.min, vec2(at.width(), 56.0));
            let mut u = ui.new_child(UiBuilder::new().id_salt("who").max_rect(top).layout(Layout::left_to_right(Align::Center)));
            let u = &mut u;
            ui::at_right(u, |ui| {
                let flip = |field: &str, v: bool| k.change("PATCH", path.clone(), Some(json!({ field: v })), None);
                let paused = a.state == "paused";
                let stop = !paused;
                let can = idle && p.active;
                if bits::round(ui, if stop { "Pause" } else { "PlayFill" }, 46.0, can, !stop, &format!("{}: {}", t.t(if stop { "kg.pause" } else { "kg.resume" }), a.name())).clicked() {
                    flip("paused", !paused);
                }
                ui.add_space(2.0);
                bits::dots(ui, &t.tx("Opções de {n}", "Options of {n}").replace("{n}", a.name()), |ui| {
                    if (need.is_some() || matches!(a.state.as_str(), "missing" | "stopped")) && p.active && bits::item(ui, "QrCode", t.t("kg.relogin")) {
                        k.sign_in(json!({ "accountId": a.id }));
                    }
                    if idle && bits::item(ui, "Trash2", t.t("kg.remove")) {
                        self.remove = Some(a.clone());
                    }
                });
                ui.add_enabled_ui(idle, |ui| {
                    let r = ui::pick(ui, a.invisible, (ui::icon_image("EyeOff", 14.0, if a.invisible { P.strong } else { P.soft }), t.t("kg.invisible"))).on_hover_text(t.t("kg.invisibleHelp"));
                    if r.clicked() {
                        flip("invisible", !a.invisible);
                    }
                    if p.kind == "UNLIMITED" {
                        let name = t.tx("Cartas", "Cards");
                        let r = ui::pick(ui, a.farm_cards, (ui::icon_image("Layers", 14.0, if a.farm_cards { P.strong } else { P.soft }), name)).on_hover_text(t.tx("Fazer cair as cartas dos seus jogos", "Make the cards of your games drop"));
                        if r.clicked() {
                            flip("farmCards", !a.farm_cards);
                        }
                    }
                });
                if a.state == "missing" && ui::act(ui, "QrCode", t.tx("Entrar na Steam", "Sign in to Steam"), p.active).clicked() {
                    k.sign_in(json!({ "accountId": a.id }));
                }
            });
            self.pics.show(u, a.avatar.clone().filter(|x| x.starts_with("https://")).map(From::Web), 52.0, "User");
            u.add_space(4.0);
            let (l, right) = (u.cursor().left(), u.max_rect().right());
            let name = ui::text_in(u, a.name(), theme::semibold(15.0), P.strong, right - l, 1);
            let (words, color) = state(t, a);
            let words = if a.playing_elsewhere { t.t("kg.playingElsewhere").to_string() } else { words };
            let words = if a.name() == a.steam_login { words } else { format!("{words}  ·  {}", a.steam_login) };
            let line = ui::text_in(u, &words, egui::FontId::proportional(12.5), P.muted, right - l - 14.0, 1);
            let y = top.center().y - (name.size().y + 3.0 + line.size().y) / 2.0;
            let under = y + name.size().y + 3.0;
            let mid = under + line.size().y / 2.0;
            u.painter().galley(pos2(l, y), name, P.strong);
            u.painter().galley(pos2(l + 14.0, under), line, P.muted);
            match color {
                Some(c) => _ = (u.painter().circle_filled(pos2(l + 4.0, mid), 6.5, c.gamma_multiply(0.18)), u.painter().circle_filled(pos2(l + 4.0, mid), 3.5, c)),
                None => _ = u.painter().circle_stroke(pos2(l + 4.0, mid), 3.0, Stroke::new(1.2, P.faint)),
            }
            // ---- what Steam asked for
            let mut y = top.bottom() + 8.0;
            if let Some(need) = need {
                let line = Rect::from_min_size(pos2(at.left(), y), vec2(at.width(), 38.0));
                y += 46.0;
                ui.painter().rect_filled(line, 8.0, P.warn.gamma_multiply(0.10));
                let mut u = ui.new_child(UiBuilder::new().id_salt("need").max_rect(line.shrink2(vec2(10.0, 4.0))).layout(Layout::left_to_right(Align::Center)));
                let v = self.codes.entry(a.id.clone()).or_default();
                ui::icon(&mut u, "KeyRound", 15.0, P.warn);
                let l = u.label(RichText::new(t.t(&format!("kg.need.{need}"))).color(P.text));
                let e = u.add(TextEdit::singleline(v).password(need == "password").char_limit(if need == "password" { 128 } else { 5 }).desired_width(150.0)).labelled_by(l.id);
                let enter = e.lost_focus() && u.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui::act(&mut u, "ArrowRight", t.t("kg.send"), idle && !v.is_empty()).clicked() || enter) && idle && !v.is_empty() {
                    let body = json!({ "kind": need, "value": std::mem::take(v) });
                    k.change("POST", format!("{path}/login"), Some(body), Some(t.t("kg.inputSent").to_string().into()));
                }
            }
            // ---- what it plays
            if run.is_empty() && !chosen {
                return;
            }
            let line = Rect::from_min_max(pos2(at.left(), y), at.max);
            let mut u = ui.new_child(UiBuilder::new().id_salt("games").max_rect(line).layout(Layout::left_to_right(Align::Center)));
            u.spacing_mut().item_spacing.x = 8.0;
            ui::at_right(&mut u, |ui| {
                if chosen {
                    let b = ui::act(ui, "Gamepad2", t.tx("Escolher jogos", "Choose games"), true);
                    crate::named(&b, &format!("{}: {}", t.tx("Escolher jogos", "Choose games"), a.name()));
                    if b.clicked() {
                        self.edit = Some(Edit { id: a.id.clone(), name: a.name().into(), list: a.games.clone(), find: String::new(), saving: false });
                        k.forget_hits();
                    }
                }
                if let Some(c) = cards {
                    ui.label(RichText::new(format!("{} {} {} {}", c.cards_left, t.t("kg.cardsLeft"), c.games_left, t.t("kg.gamesWord"))).size(12.0).color(P.muted));
                }
            });
            if run.is_empty() {
                u.add(egui::Label::new(RichText::new(t.t("kg.noGames")).color(P.muted)).truncate());
            }
            let fit = (((u.available_width() - 40.0) / 107.0) as usize).clamp(1, SHOWN);
            for (id, name, left) in run.iter().take(fit) {
                let r = self.pics.show(&mut u, id.map(From::Steam), 46.0, "Gamepad2");
                if *left > 0 {
                    let g = ui::text_in(&u, &left.to_string(), theme::semibold(11.0), P.ink, 40.0, 1);
                    let tag = Rect::from_min_size(r.rect.right_top() + vec2(-g.size().x - 14.0, 4.0), g.size() + vec2(10.0, 3.0));
                    u.painter().rect_filled(tag, 5.0, P.corona);
                    u.painter().galley(tag.min + vec2(5.0, 1.5), g, P.ink);
                }
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
                r.on_hover_text(if *left > 0 { format!("{name}: {left} {}", t.tx("cartas para cair", "cards to drop")) } else { name.clone() });
            }
            if run.len() > fit {
                let rest: Vec<&str> = run[fit..].iter().map(|g| g.1.as_str()).collect();
                u.label(RichText::new(format!("+{}", rest.len())).font(theme::semibold(13.0)).color(P.soft)).on_hover_text(rest.join("\n"));
            }
        });
        ui.add_space(4.0);
    }

    /// The games that count hours on an account.
    fn games(&mut self, ui: &Ui, t: &I18n, k: &Arc<Kg>) {
        let idle = !self.v.busy;
        let Some(e) = &mut self.edit else { return };
        if e.saving && idle {
            e.saving = false;
            if !matches!(self.v.msg, Some(Err(_))) {
                self.edit = None;
                return;
            }
        }
        let (pics, v, typed) = (&mut self.pics, &self.v, &mut self.typed);
        let m = ui::modal(ui.ctx(), Id::unique("kg-games")).show(ui.ctx(), |ui| {
            ui.set_width(600.0);
            ui.horizontal(|ui| {
                ui::glyph(ui, "Gamepad2", ui::here(ui.ctx()).tint, 40.0);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.label(RichText::new(t.tx("Jogos de {n}", "Games of {n}").replace("{n}", &e.name)).font(theme::display(17.0)).color(P.strong));
                    ui.label(RichText::new(t.tx("{n} de {m} contando horas ao mesmo tempo", "{n} of {m} counting hours at the same time").replace("{n}", &e.list.len().to_string()).replace("{m}", &MAX_GAMES.to_string())).size(12.5).color(P.muted));
                });
            });
            ui.add_space(8.0);
            let r = ui::search(ui, &mut e.find, t.t("kg.searchGames"), 600.0);
            if r.changed() {
                *typed = Some(Instant::now());
            }
            // asks when the typing stops
            if let Some(at) = *typed {
                let left = Duration::from_millis(350).saturating_sub(at.elapsed());
                if left.is_zero() {
                    *typed = None;
                    let q = e.find.trim().to_string();
                    if q.chars().count() >= 2 {
                        k.go(move |k| {
                            let g: Vec<Game> = k.ask("GET", &format!("/api/steam/search?q={}", enc(&q)), None)?;
                            lock(&k.s).hits = g;
                            Ok(None)
                        });
                    } else {
                        k.forget_hits();
                    }
                } else {
                    ui.ctx().request_repaint_after(left);
                }
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(310.0).min_scrolled_height(310.0).auto_shrink([false, false]).show(ui, |ui| {
                ui.set_max_width(588.0);
                let mut line = |ui: &mut Ui, id: u64, name: &str, icon: &'static str, says: String, can: bool| {
                    ui.add_enabled_ui(can, |ui| ui::row(ui, id, &says, false, 52.0, |ui| {
                        ui::at_right(ui, |ui| ui::icon(ui, icon, 16.0, P.soft));
                        pics.show(ui, Some(From::Steam(id)), 36.0, "Gamepad2");
                        ui::lines(ui, name, &format!("AppID {id}"));
                    }).clicked()).inner
                };
                let found: Vec<&Game> = v.hits.iter().filter(|g| !e.list.contains(&g.id)).take(12).collect();
                if !e.find.trim().is_empty() && !found.is_empty() {
                    for g in found {
                        if line(ui, g.id, &g.name, "Plus", format!("{} {}", t.tx("Adicionar", "Add"), g.name), e.list.len() < MAX_GAMES) {
                            k.name(g.clone());
                            e.list.push(g.id);
                        }
                    }
                    ui.add_space(6.0);
                    ui::section(ui, t.tx("Escolhidos", "Chosen"));
                }
                if e.list.is_empty() {
                    ui::empty(ui, "Gamepad2", t.t("kg.noGames"), "", |_| {});
                }
                let mut out = None;
                for g in &e.list {
                    let name = v.game(*g);
                    if line(ui, *g, &name, "X", format!("{}: {name}", t.t("kg.removeGame")), true) {
                        out = Some(*g);
                    }
                }
                e.list.retain(|g| Some(*g) != out);
            });
            ui.add_space(10.0);
            if let Some(Err(m)) = &v.msg {
                ui::notice(ui, P.bad, m.of(t));
            }
            ui.horizontal(|ui| {
                if ui::go(ui, "Check", t.t("kg.save"), idle).clicked() {
                    e.saving = true;
                    k.change("PATCH", format!("/api/accounts/{}", enc(&e.id)), Some(json!({ "games": e.list })), None);
                }
                let close = ui::button(ui, t.t("kg.cancel"), true).clicked();
                if !idle {
                    ui::spinner(ui);
                }
                close
            }).inner
        });
        if m.inner || m.should_close() {
            self.edit = None;
        }
    }

    fn sign_in(&self, ui: &Ui, t: &I18n, k: &Arc<Kg>) {
        let Some(a) = &self.v.qr else { return };
        let m = ui::modal(ui.ctx(), Id::unique("kg-qr")).show(ui.ctx(), |ui| {
            ui.set_width(340.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(t.t("kg.qr.title")).font(theme::display(17.0)).color(P.strong));
                ui.add_space(2.0);
                ui.add(egui::Label::new(RichText::new(t.t("kg.qr.howto")).color(P.muted)).wrap());
                ui.add_space(10.0);
                ui.allocate_ui(vec2(340.0, 244.0), |ui| {
                    ui.set_min_height(244.0);
                    let wait = |ui: &mut Ui, icon: &'static str, color: Color32, s: &str| {
                        ui.add_space(66.0);
                        ui::glyph(ui, icon, color, 58.0);
                        ui.add_space(8.0);
                        ui.label(RichText::new(s).color(P.text));
                    };
                    match (&a.error, a.state.as_str(), &a.qr_url) {
                        (Some(e), _, _) => wait(ui, "AlertTriangle", P.bad, e),
                        (_, "failed", _) => wait(ui, "AlertTriangle", P.bad, t.t("kg.err.generic")),
                        (_, "scanned", _) => wait(ui, "Check", P.ok, t.t("kg.qr.scanned")),
                        (_, _, Some(u)) => crate::qr(ui, u, 240.0, t.t("kg.qr.alt")),
                        _ => _ = (ui.add_space(100.0), ui::spinner(ui)),
                    }
                });
                ui.add_space(10.0);
                ui::button(ui, t.t("kg.cancel"), true).clicked()
            }).inner
        });
        if m.inner || m.should_close() {
            k.stop_sign_in();
        }
    }

    fn options(&mut self, ui: &mut Ui, t: &I18n, k: &Arc<Kg>) {
        let (mut warn, mut pause) = (self.v.notify, self.v.auto_pause);
        ui::card(ui, |ui| {
            ui::setting(ui, "Bell", t.tx("Avisar perto do relógio", "Warn near the clock"), t.tx("Código da Steam, plano vencendo e farm fora do ar", "Steam code, a plan that ends and the farm offline"), |ui| ui::switch(ui, &mut warn, t.t("kg.pref.notify")));
            ui.add_space(4.0);
            ui::setting(ui, "Gamepad2", t.tx("Pausar enquanto você joga", "Pause while you play"), t.tx("Quando um jogo da Biblioteca do DarkHub abre, o farm espera ele fechar", "When a game of the DarkHub Library opens, the farm waits until it closes"), |ui| ui::switch(ui, &mut pause, t.tx("Pausar o farm enquanto um jogo da Biblioteca estiver aberto", "Pause the farm while a Library game is open")));
        });
        if (warn, pause) != (self.v.notify, self.v.auto_pause) {
            (self.v.notify, self.v.auto_pause) = (warn, pause);
            k.prefs(warn, pause);
        }
    }

    fn inside(&mut self, ui: &mut Ui, t: &I18n, k: &Arc<Kg>) {
        let Some(d) = self.v.dash.clone() else {
            for h in [88.0, 150.0, 150.0] {
                ui::skeleton(ui, vec2(ui.available_width(), h));
            }
            return;
        };
        if !d.asf_online {
            ui::notice(ui, P.warn, t.t("kg.asfDown"));
        }
        if d.plans.is_empty() {
            ui::empty(ui, "Layers", t.tx("Falta escolher um plano", "Choose a plan to start"), t.t("kg.noPlans"), |_| {});
        } else {
            self.numbers(ui, t, &d);
        }
        // one main button on the page: the first plan with room
        let mut main = true;
        for p in &d.plans {
            ui.add_space(8.0);
            ui.push_id(&p.id, |ui| {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 34.0), Layout::left_to_right(Align::Center), |ui| {
                    ui::at_right(ui, |ui| {
                        if p.active && p.accounts.len() < p.slots {
                            let text = t.t("kg.connect");
                            let b = if std::mem::take(&mut main) { ui::go(ui, "Plus", text, true) } else { ui::act(ui, "Plus", text, true) };
                            if b.clicked() {
                                k.sign_in(json!({ "planId": p.id }));
                            }
                        }
                    });
                    ui.label(RichText::new(&p.name).font(theme::semibold(15.0)).color(P.strong));
                    if !p.active {
                        ui::badge(ui, t.t("kg.expired"), P.warn);
                    }
                    let mut line = format!("{} {}  ·  {}/{} {}", t.t("kg.until"), date(&p.expires_at, t.lang), p.accounts.len(), p.slots, t.t("kg.accounts"));
                    if p.kind == "HOURS" {
                        line += &format!("  ·  {} {}", ((p.minutes_total - p.minutes_used) / 60).max(0), t.t("kg.hoursLeft"));
                    }
                    ui.add(egui::Label::new(RichText::new(line).size(12.5).color(P.muted)).truncate());
                });
                if p.accounts.is_empty() {
                    ui::help(ui, t.t("kg.noAccounts"));
                }
                for a in &p.accounts {
                    ui.push_id(&a.id, |ui| self.account(ui, t, k, p, a));
                }
            });
        }
        ui.add_space(8.0);
        self.options(ui, t, k);
        if !self.v.offers.is_empty() {
            ui.add_space(8.0);
            if d.plans.is_empty() {
                self.plans(ui, t);
            } else {
                ui::fold(t.t("kg.plans")).id_salt("kg-plans").show(ui, |ui| self.plans(ui, t));
            }
        }
    }
}

impl dh_core::Page for Page {
    /// Warnings and the pause during games work with any page open.
    fn start(&mut self, ctx: &egui::Context) {
        if std::mem::replace(&mut self.started, true) {
            return;
        }
        let (c, slot, pt) = (ctx.clone(), self.k.clone(), crate::lang() == Lang::Pt);
        // the session is a file that Windows opens: not on the thread of the window
        std::thread::spawn(move || {
            let w = c.clone();
            let k = Arc::new(Kg::open(settings::data_dir().join("kakugan.json"), &settings::electron_dir(), pt, move || w.request_repaint()));
            _ = slot.set(k.clone());
            c.request_repaint();
            k.watch();
        });
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let s = self.k.get()?.s.try_lock().ok()?;
        let d = s.dash.as_ref()?;
        let need = d.accounts().filter(|a| a.need().is_some() || a.state == "missing").count();
        let on = d.accounts().filter(|a| a.state == "online").count();
        match (need, on) {
            (1.., _) => Some((t.tx("espera por você", "waits for you").into(), P.warn)),
            (0, 0) => None,
            (_, 1) => Some((t.tx("1 conta farmando", "1 account farming").into(), P.ok)),
            (_, n) => Some((t.tx("{n} contas farmando", "{n} accounts farming").replace("{n}", &n.to_string()), P.ok)),
        }
    }
    /// The pause during games is what this PC does by itself.
    fn background(&self, t: &I18n) -> Option<Background> {
        // the view is only filled when the page is drawn, and this is asked for before that
        let (signed, on) = self.k.get().and_then(|k| k.s.try_lock().ok().map(|s| (s.token.is_some(), s.d.auto_pause))).unwrap_or((self.v.signed, self.v.auto_pause));
        signed.then(|| Background { on, line: t.tx("Pausa o farm do Kakugan enquanto um jogo da Biblioteca está aberto.", "Pauses the farm of Kakugan while a Library game is open.").into() })
    }
    fn set_background(&mut self, on: bool, _: &egui::Context) {
        if let Some(k) = self.k.get() {
            self.v.auto_pause = on;
            k.pause_in_games(on);
        }
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.start(ui.ctx());
        let k = self.k.get().cloned();
        if let Some(k) = &k {
            k.pt.store(t.lang == Lang::Pt, Relaxed);
            match k.s.try_lock() {
                Ok(s) => self.v = View::of(&s),
                Err(_) => ui.ctx().request_repaint(), // being written: what was there stays one more frame
            }
        }
        let up = self.v.dash.as_ref().map(|d| d.asf_online).or(self.v.status.as_ref().map(|s| s.asf_online));
        let (mut refresh, mut out) = (false, false);
        ui::head(ui, t, |ui| {
            let Some(_) = &k else { return };
            refresh = ui::again(ui, t, self.v.busy);
            if let Some(me) = &self.v.me {
                bits::dots(ui, t.tx("Conta do Kakugan", "Kakugan account"), |ui| {
                    ui.label(RichText::new(t.t("kg.signedAs")).size(11.5).color(P.muted));
                    ui.label(RichText::new(&me.name).font(theme::semibold(13.5)).color(P.strong));
                    ui.label(RichText::new(&me.email).size(12.0).color(P.muted));
                    ui.add_space(4.0);
                    if bits::item(ui, "ExternalLink", t.t("kg.openPanel")) {
                        site("/painel");
                    }
                    out = !self.v.busy && bits::item(ui, "LogOut", t.t("kg.logout"));
                });
            }
            if let Some(up) = up {
                ui.add_space(6.0);
                ui::badge(ui, t.t(if up { "kg.farmOnline" } else { "kg.farmOffline" }), if up { P.ok } else { P.warn });
            }
        });
        let Some(k) = k else {
            ui::skeleton(ui, vec2(ui.available_width(), 316.0));
            return;
        };
        if refresh || !self.v.loaded && !self.v.busy {
            k.go(|k| k.load().map(|()| None));
        }
        if out {
            k.sign_out();
        }
        // the accounts change by themselves
        if self.v.me.is_some() && !self.v.busy && ui.input(|i| i.focused) {
            match Duration::from_secs(30).checked_sub(self.v.fresh.map_or(Duration::MAX, |f| f.elapsed())) {
                Some(left) if !left.is_zero() => ui.ctx().request_repaint_after(left),
                _ => k.again(self.v.msg.clone()),
            }
        }
        if self.edit.is_none() && self.v.msg.is_some() {
            let mut m = self.v.msg.clone();
            bits::said(ui, t, &mut m);
            if m.is_none() {
                self.v.msg = None;
                k.go(|_| Ok(None));
            }
        }
        if self.v.loose {
            ui::notice(ui, P.warn, t.tx("O Windows não deixou guardar a sua sessão com segurança. Ao fechar o DarkHub, será preciso entrar de novo.", "Windows did not let your session be kept safely. After DarkHub closes, you will have to sign in again."));
        }
        if self.v.me.is_some() {
            self.inside(ui, t, &k);
        } else if self.v.loaded && self.v.signed {
            // still signed in: only the answer is missing
            ui::empty(ui, "Globe", t.tx("O Kakugan não respondeu", "Kakugan did not answer"), t.tx("Suas contas continuam no servidor. Aqui, a lista volta quando a conexão voltar.", "Your accounts go on at the server. Here, the list is back when the connection is."), |ui| {
                if ui::go(ui, "RefreshCw", t.tx("Tentar de novo", "Try again"), !self.v.busy).clicked() {
                    k.go(|k| k.load().map(|()| None));
                }
            });
        } else if self.v.loaded {
            self.welcome(ui, t, &k);
            if !self.v.offers.is_empty() {
                ui.add_space(10.0);
                ui::section(ui, t.t("kg.plans"));
                self.plans(ui, t);
            }
        } else {
            ui::skeleton(ui, vec2(ui.available_width(), 316.0));
            ui.add_space(10.0);
            ui::grid(ui, 236.0, 4, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), 240.0)));
        }
        ui.add_space(8.0);
        ui.horizontal_top(|ui| {
            ui::icon(ui, "Scale", 14.0, P.muted);
            ui.add(egui::Label::new(RichText::new(t.t("kg.risk")).size(12.0).color(P.muted)).wrap());
        });

        self.games(ui, t, &k);
        self.sign_in(ui, t, &k);
        if let Some(a) = &self.remove {
            let text = format!("{}\n{}", a.name(), t.tx("O Kakugan esquece esta conta e para de farmar nela. Para voltar, é preciso entrar com o QR Code de novo.", "Kakugan forgets this account and stops farming on it. To come back it must sign in with the QR code again."));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "kg-remove", t.tx("Remover a conta do Kakugan?", "Remove the account from Kakugan?"), &text, t.t("kg.removeConfirm")) {
                if yes {
                    k.change("DELETE", format!("/api/accounts/{}", enc(&a.id)), None, Some(t.t("kg.removed").to_string().into()));
                }
                self.remove = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    #[test]
    fn a_session_that_ended_fits_in_the_card() {
        for (lang, note) in [(Lang::Pt, "A sessão do Kakugan"), (Lang::En, "Your Kakugan session")] {
            let (dir, t) = (std::env::temp_dir().join(format!("dh-kg-ended-{}", std::process::id())), I18n::new(lang));
            let k = Arc::new(Kg::open(dir.join("kakugan.json"), &dir, lang == Lang::Pt, || {}));
            let mut first = true;
            let mut h = Harness::builder().with_size([826.0, 500.0]).build_ui_state(
                move |ui, p: &mut Page| {
                    if std::mem::take(&mut first) {
                        egui_extras::install_image_loaders(ui.ctx());
                        dh_core::theme::install(ui.ctx());
                        return;
                    }
                    p.welcome(ui, &t, &k);
                    ui.label("below");
                },
                Page { v: View { ended: true, ..Default::default() }, ..Default::default() },
            );
            h.run_steps(4);
            let (note, below) = (h.get_by_label_contains(note).rect(), h.get_by_label("below").rect());
            assert!(note.bottom() + 6.0 < below.top(), "{note:?} {below:?}");
            _ = std::fs::remove_dir_all(dir);
        }
    }
}
