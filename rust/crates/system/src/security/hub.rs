//! The first view: a shield in four pieces, one for each layer, the layers with their switches, and the tools.
use super::*;
use dh_core::{motion, nav, theme};
use eframe::egui::epaint::CubicBezierShape;
use eframe::egui::{Align, FontId, Layout, Mesh, Pos2, Rect, Role, Sense, Shape, Stroke, UiBuilder, WidgetInfo, pos2, vec2};
use std::sync::LazyLock;

/// Height of the shield card, and of the four layers beside it.
const TALL: f32 = 272.0;

/// The pieces of the shield, in the order of `Layer::ALL` and the units of its icon (24 x 24): the outline, from the corner
/// where the four meet, and the middle.
static PIECES: LazyLock<[(Vec<Pos2>, Pos2); 4]> = LazyLock::new(|| {
    let curve = |p: [(f32, f32); 4]| CubicBezierShape::from_points_stroke(p.map(|(x, y)| pos2(x, y)), false, Color32::TRANSPARENT, Stroke::NONE);
    let sides = [curve([(12.0, 1.4), (14.6, 3.4), (17.8, 4.4), (21.4, 4.4)]), curve([(21.4, 4.4), (21.8, 12.6), (18.6, 19.0), (12.0, 22.6)])];
    let right: Vec<Pos2> = sides.iter().flat_map(|c| (0..24).map(|i| c.sample(i as f32 / 24.0))).collect();
    // the lead between the pieces
    const GAP: f32 = 0.36;
    let (x, y) = (12.0 + GAP, 11.5);
    [(false, true), (true, true), (false, false), (true, false)].map(|(to_right, above)| {
        let corner = pos2(x, y + if above { -GAP } else { GAP });
        // cut by the two leads: first the one that stands, then the one that lies
        let mut p = cut(&right, |p| p.x - corner.x);
        p = cut(&p, |p| if above { corner.y - p.y } else { p.y - corner.y });
        let at = (0..p.len()).min_by(|a, b| p[*a].distance_sq(corner).total_cmp(&p[*b].distance_sq(corner))).unwrap_or(0);
        p.rotate_left(at);
        if !to_right {
            p.iter_mut().for_each(|p| p.x = 24.0 - p.x);
        }
        let mid = middle_of(&p);
        (p, mid)
    })
});
/// The part of a closed shape where `inside` is not negative.
fn cut(p: &[Pos2], inside: impl Fn(Pos2) -> f32) -> Vec<Pos2> {
    let mut out = vec![];
    for (i, a) in p.iter().enumerate() {
        let b = p[(i + 1) % p.len()];
        let (u, v) = (inside(*a), inside(b));
        if u >= 0.0 {
            out.push(*a);
        }
        if u * v < 0.0 {
            out.push(a.lerp(b, u / (u - v)));
        }
    }
    out
}
fn middle_of(p: &[Pos2]) -> Pos2 {
    let (mut area, mut sum) = (0.0, vec2(0.0, 0.0));
    for (i, a) in p.iter().enumerate() {
        let b = p[(i + 1) % p.len()];
        let k = a.x * b.y - b.x * a.y;
        area += k;
        sum += k * (a.to_vec2() + b.to_vec2());
    }
    (sum / (3.0 * area)).to_pos2()
}

/// How lit a piece is: what works in full shines, half of it glimmers.
fn light(how: How) -> f32 {
    match how {
        How::On => 1.0,
        How::Partial => 0.42,
        _ => 0.0,
    }
}

/// The shield as coloured glass around `c`. Gives the piece under the mouse and the one that was clicked.
fn shield(ui: &Ui, t: &I18n, c: Pos2, tall: f32, layers: &[State; 4], over: Option<Layer>) -> (Option<Layer>, Option<Layer>) {
    let k = tall / 21.2;
    let at = |p: Pos2| c + k * (p - pos2(12.0, 12.0));
    let (mut under, mut hit) = (None, None);
    for (n, which) in Layer::ALL.into_iter().enumerate() {
        let (shape, mid) = &PIECES[n];
        let shape: Vec<Pos2> = shape.iter().map(|p| at(*p)).collect();
        // the card beside it says the same: not one more stop of the Tab key
        let resp = ui.interact(Rect::from_points(&shape), ui.scope_id().with(("piece", n)), Sense::CLICK);
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}: {}", which.name(t), layers[n].word)));
        if resp.contains_pointer() {
            under = Some(which);
        }
        if resp.clicked() {
            hit = Some(which);
        }
        let v = motion::to(ui.ctx(), resp.id.with("lit"), light(layers[n].how), motion::SLOW);
        let h = motion::on(ui.ctx(), resp.id.with("hot"), resp.contains_pointer() || over == Some(which), motion::BASE);
        let tint = which.tint();
        let dark = P.bg.lerp_to_gamma(P.raised, 0.7);
        let (deep, rim) = (dark.lerp_to_gamma(tint, 0.05 + 0.17 * v + 0.05 * h), dark.lerp_to_gamma(tint, 0.10 + 0.52 * v + 0.14 * h));
        let mut m = Mesh::default();
        m.colored_vertex(shape[0], deep);
        shape[1..].iter().for_each(|p| m.colored_vertex(*p, rim));
        for i in 1..shape.len() as u32 - 1 {
            m.add_triangle(0, i, i + 1);
        }
        ui.painter().add(Shape::mesh(m));
        let edge = P.line_strong.lerp_to_gamma(tint, (0.25 + 0.75 * v).max(0.8 * h));
        ui.painter().add(Shape::closed_line(shape, Stroke::new(1.4, edge)));
        ui::icon_at(ui, which.icon(), at(*mid), 2.9 * k, P.faint.lerp_to_gamma(P.strong, (0.25 + 0.75 * v).max(0.7 * h)));
    }
    (under, hit)
}

/// The switch of a layer: whether it is on, and whether it can be moved here. `None`: it has none.
pub(super) fn switch_of(s: &Seen, which: Layer, how: How) -> Option<(bool, bool)> {
    match which {
        Layer::Sites => {
            let on = how == How::On;
            // a filter that was there before DarkHub is not DarkHub's to take away
            Some((on, if on { s.dns_kept || s.hosts.as_ref().is_ok_and(|h| h.community.is_some()) } else { s.cards.as_ref().is_ok_and(|c| !c.is_empty()) }))
        }
        Layer::Attacks => s.fire.as_ref().ok().map(|(b, _)| (b.rules > 0 && b.on == b.rules, true)),
        Layer::Files => Some((s.guard != Guard::Off, true)),
        Layer::Windows => None,
    }
}

/// What is missing, each one with its tick. `Some(true)`: turn the ticked ones on.
pub(super) fn question(ctx: &egui::Context, t: &I18n, plan: &mut [(Step, bool)]) -> Option<bool> {
    let m = ui::modal(ctx, egui::Id::unique("sec-plan")).show(ctx, |ui| {
        ui.set_width(560.0);
        ui::section(ui, t.tx("Ligar o que falta", "Turn on what is missing"));
        ui::help(ui, t.tx("Tire o que não quiser. Tudo pode ser desligado depois, aqui mesmo.", "Untick what you do not want. All of it can be turned off later, right here."));
        ui.add_space(4.0);
        let room = (ui.ctx().content_rect().height() - 230.0).max(150.0);
        egui::ScrollArea::vertical().max_height(room).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (n, (step, on)) in plan.iter_mut().enumerate() {
                let (name, about) = step.words(t);
                let r = ui::row(ui, ("step", n), name, *on, 46.0, |ui| {
                    ui::check(ui, on, "").widget_info(|| WidgetInfo::labeled(Role::CheckBox, true, name));
                    ui::glyph(ui, step.layer().icon(), step.layer().tint(), 30.0);
                    ui.add_space(4.0);
                    ui::lines(ui, name, about);
                });
                if r.clicked() {
                    *on = !*on;
                }
            }
        });
        ui.add_space(8.0);
        let n = plan.iter().filter(|p| p.1).count();
        ui.horizontal(|ui| (ui::go(ui, "ShieldCheck", &format!("{} ({n})", t.tx("Ligar", "Turn on")), n > 0).clicked(), ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked())).inner
    });
    let (yes, no) = m.inner;
    if yes { Some(true) } else { (no || m.should_close()).then_some(false) }
}

impl Page {
    pub(super) fn hub(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::head(ui, t, |ui| {
            if self.seen.reading() || self.hard.reading() {
                ui::spinner(ui);
            } else if ui::icon_button(ui, "RefreshCw", t.t("secx.refresh")).clicked() {
                self.seen.again();
                self.hard.again();
            }
        });
        look::said(ui, t, &mut self.msg);
        let layers = self.layers(t);
        let old = self.seen.get().is_some_and(|s| s.hosts.as_ref().is_ok_and(|h| h.old_shield));
        if old && look::warn(ui, t.t("secx.legacy.title"), t.tx("Um bloco antigo do DarkHub ainda está no arquivo hosts. O DNS com filtro faz o trabalho dele.", "An old DarkHub block is still in the hosts file. The DNS with a filter does its job."), Some(("Trash2", t.t("secx.legacy.remove"), !self.busy()))) {
            let ok = t.t("secx.legacy.removed").to_string();
            self.go(ui.ctx(), move |_| hosts::change(|h| hosts::strip(&h.text, hosts::OLD_SHIELD)).map(|()| Done::said(ok)));
        }
        if old {
            ui.add_space(6.0);
        }

        // the shield, and beside it what each piece is
        let (at, wide) = (ui.cursor().min, ui.available_width());
        let left = if wide > 900.0 { 262.0 } else { 224.0 };
        let mut open = None;
        let r = Rect::from_min_size(at, vec2(left, TALL));
        let mut under = self.summary(&mut ui.new_child(UiBuilder::new().id_salt("shield").max_rect(r)), t, r, &layers, &mut open);
        let cell = vec2((wide - left - 20.0) / 2.0, (TALL - 10.0) / 2.0);
        for (n, which) in Layer::ALL.into_iter().enumerate() {
            let r = Rect::from_min_size(at + vec2(left + 10.0 + (n % 2) as f32 * (cell.x + 10.0), (n / 2) as f32 * (cell.y + 10.0)), cell);
            let mut ui = ui.new_child(UiBuilder::new().id_salt(("layer", n)).max_rect(r));
            let resp = self.layer(&mut ui, t, which, &layers[n]);
            if resp.contains_pointer() {
                under = Some(which);
            }
            if resp.clicked() {
                open = Some(which);
            }
        }
        ui.allocate_rect(Rect::from_min_size(at, vec2(wide, TALL)), Sense::hover());
        self.over = under;
        if let Some(o) = open {
            self.to(o.view());
        }

        ui.add_space(6.0);
        self.link_field(ui, t);
        ui.add_space(10.0);
        ui::section(ui, t.tx("Conferir este PC", "Check this PC"));
        let s = self.seen.get();
        let trackers = s.and_then(|s| s.hosts.as_ref().ok()).filter(|h| h.trackers).map(|h| h.blocked.to_string());
        let rules = s.map(|s| s.rules.phishing_domains.len() + s.rules.keywords.len() + s.rules.brands.len() + s.rules.file_hashes.len()).filter(|n| *n > 0).map(|n| n.to_string());
        let tools: [(View, &str, &str, &str, Option<(&str, Color32)>); 4] = [
            (View::Programs, "Cpu", t.tx("Programas abertos", "Open programs"), t.tx("Procura sinais estranhos no que está rodando", "Looks for odd signs in what is running"), None),
            (View::Network, "Network", t.tx("Conexões", "Connections"), t.tx("Quem fala com a internet agora", "What talks to the internet now"), None),
            (View::Trackers, "EyeOff", t.tx("Rastreadores", "Trackers"), t.tx("Barra quem segue você entre sites", "Bars who follows you between sites"), trackers.as_deref().map(|s| (s, P.ok))),
            (View::Rules, "SlidersHorizontal", t.tx("Regras próprias", "Own rules"), t.tx("O que mais conta como perigoso para você", "What else counts as dangerous to you"), rules.as_deref().map(|s| (s, P.muted))),
        ];
        let mut to = None;
        let tint = ui::here(ui.ctx()).tint;
        ui::grid(ui, 236.0, tools.len(), |ui, n| {
            let (view, icon, name, about, badge) = tools[n];
            if ui::tile(ui, icon, tint, name, about, badge).clicked() {
                to = Some(view);
            }
        });
        if let Some(v) = to {
            self.to(v);
        }

        ui.add_space(6.0);
        ui::section(ui, t.tx("Outras defesas", "Other defences"));
        let defender = self.seen.get().and_then(|s| s.defender).map(|on| if on { (t.tx("Ligado", "On"), P.ok) } else { (t.tx("Desligado", "Off"), P.muted) });
        let others: [(&str, &str, &str, Option<(&str, Color32)>); 4] = [
            ("Shield", "Defender", t.tx("O antivírus que vem no Windows", "The antivirus that comes with Windows"), defender),
            ("ShieldCheck", nav::name(t, "realtime"), t.tx("Arquivos que chegam, quarentena e memória", "Files that arrive, quarantine and memory"), None),
            ("Clock", nav::name(t, "maintenance"), t.tx("Pode baixar as listas de novo sozinha", "Can download the lists again by itself"), None),
            ("ExternalLink", t.tx("No Windows", "In Windows"), t.tx("Abre a Segurança do Windows", "Opens Windows Security"), None),
        ];
        ui::grid(ui, 236.0, others.len(), |ui, n| {
            let (icon, name, about, badge) = others[n];
            if ui::tile(ui, icon, P.muted.lerp_to_gamma(tint, 0.35), name, about, badge).clicked() {
                match n {
                    0 => nav::go_to(cx, "optimizer", "defender"),
                    1 => nav::go_to(cx, "realtime", ""),
                    2 => nav::go_to(cx, "maintenance", ""),
                    _ => {
                        sys::open_settings("windowsdefender:");
                    }
                }
            }
        });
    }

    /// The shield, how many pieces of it are lit, and the button for the rest.
    fn summary(&mut self, ui: &mut Ui, t: &I18n, r: Rect, layers: &[State; 4], open: &mut Option<Layer>) -> Option<Layer> {
        ui.painter().add(ui::plate(r, P.card, P.line));
        let on = layers.iter().filter(|s| s.how == How::On).count();
        let reading = layers.iter().any(|s| s.how == How::Reading);
        let share: f32 = layers.iter().map(|s| light(s.how)).sum::<f32>() / 4.0;
        let c = pos2(r.center().x, r.top() + 84.0);
        let inside = ui.painter().with_clip_rect(r.shrink(1.0).intersect(ui.clip_rect()));
        ui::engraving(&inside, c, 62.0, 132.0, 84, P.iris, |p| (0.05 + 0.13 * share) * (1.0 - (p - c).length() / 140.0).max(0.0) * 2.0);
        ui::glow(ui, r.shrink(1.0), c, 150.0, ui::here(ui.ctx()).tint, 0.03 + 0.10 * share);
        let (under, hit) = shield(ui, t, c, 134.0, layers, self.over);
        *open = open.or(hit);
        let say = |text: &str, font: FontId, color: Color32, y: f32| {
            let g = ui::text_in(ui, text, font, color, r.width() - 24.0, 1);
            ui.painter().galley(pos2(r.center().x - g.size().x / 2.0, y), g, color);
        };
        let count = format!("{on} {} 4", t.tx("de", "of"));
        if self.seen.get().is_none() && !self.seen.lost() {
            say(t.tx("Conferindo...", "Checking..."), theme::display(19.0), P.soft, r.top() + 168.0);
        } else {
            say(&count, theme::display(24.0), P.strong, r.top() + 162.0);
            say(if reading { t.tx("camadas ligadas, conferindo o resto", "layers on, checking the rest") } else { t.tx("camadas ligadas", "layers on") }, FontId::proportional(12.5), P.muted, r.top() + 194.0);
        }
        let name = ui.allocate_rect(Rect::from_min_size(pos2(r.left() + 12.0, r.top() + 162.0), vec2(r.width() - 24.0, 50.0)), Sense::hover());
        name.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{count} {}", t.tx("camadas ligadas", "layers on"))));
        let foot = Rect::from_min_max(pos2(r.left() + 12.0, r.bottom() - 52.0), pos2(r.right() - 12.0, r.bottom() - 12.0));
        let mut ui = ui.new_child(UiBuilder::new().id_salt("foot").max_rect(foot).layout(Layout::top_down(Align::Center)));
        if self.busy() {
            let last = self.work.last();
            ui::middle(&mut ui, |ui| {
                ui::spinner(ui);
                let g = ui::text_in(ui, &last, FontId::proportional(12.0), P.soft, foot.width() - 40.0, 2);
                ui.label(g);
            });
            return under;
        }
        let steps = self.seen.get().map(|s| missing(s, self.hard.get(), t)).unwrap_or_default();
        if !steps.is_empty() {
            if ui::go(&mut ui, "ShieldCheck", t.tx("Ligar o que falta", "Turn on what is missing"), !reading).clicked() {
                self.plan = Some(steps.into_iter().map(|s| (s, true)).collect());
            }
        } else if on == 4 {
            ui.add_space(8.0);
            ui::help(&mut ui, t.tx("Tudo o que o DarkHub acrescenta está ligado", "All that DarkHub adds is on"));
        }
        under
    }

    /// One layer: what it is, what it does now, and its switch.
    fn layer(&mut self, ui: &mut Ui, t: &I18n, which: Layer, st: &State) -> egui::Response {
        let r = ui.max_rect();
        let resp = ui.allocate_rect(r, Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{}. {}. {}", which.name(t), st.word, st.line)));
        let hot = ui::surface(ui, r, &resp, which.tint(), self.over == Some(which));
        let g = Rect::from_center_size(pos2(r.left() + 36.0, r.top() + 36.0), egui::Vec2::splat(42.0));
        ui::glyph_at(ui, which.icon(), if st.how == How::Off { which.tint().lerp_to_gamma(P.faint, 0.35) } else { which.tint() }, g, hot);
        let left = g.right() + 12.0;
        let doing = self.doing == Some(which) && self.busy();

        let head = Rect::from_min_max(pos2(left, r.top() + 14.0), pos2(r.right() - 16.0, r.top() + 36.0));
        let mut right = ui.new_child(UiBuilder::new().id_salt("switch").max_rect(head).layout(Layout::right_to_left(Align::Center)));
        if doing {
            ui::spinner(&mut right);
        } else if let Some((mut on, can)) = self.seen.get().and_then(|s| switch_of(s, which, st.how)) {
            let free = !self.busy();
            let r = right.add_enabled_ui(can && free, |ui| ui::switch(ui, &mut on, which.name(t))).inner;
            if r.changed() {
                self.switch(ui.ctx(), t, which, on);
            }
            if !can && free {
                r.on_disabled_hover_text(if on { t.tx("Este DNS já estava aqui antes do DarkHub. Abra para trocar.", "This DNS was here before DarkHub. Open to change it.") } else { t.tx("Nenhuma rede conectada agora.", "No network connected now.") });
            }
        } else {
            ui::chevron(&right, pos2(head.right() - 6.0, head.center().y), 0.0, P.muted.lerp_to_gamma(P.strong, hot));
            right.add_space(12.0);
        }
        let room = right.min_rect().left() - left - 10.0;
        let name = ui::text_in(ui, which.name(t), theme::semibold(14.0), P.strong, room, 1);
        ui.painter().galley(pos2(left, r.top() + 15.0), name, P.strong);
        let word = ui::text_in(ui, &st.word, theme::medium(10.5), st.color(), room, 1);
        let mark = Rect::from_min_size(pos2(left, r.top() + 37.0), word.size() + vec2(12.0, 5.0));
        ui.painter().rect_filled(mark, 6.0, st.color().gamma_multiply(0.13));
        ui.painter().galley(mark.min + vec2(6.0, 2.5), word, st.color());

        let quiet = ui::quiet(hot);
        let line = if doing { self.work.last() } else { st.line.clone() };
        let about = ui::text_in(ui, &line, FontId::proportional(12.5), quiet, r.width() - 32.0, 3);
        ui.painter().galley(pos2(r.left() + 16.0, r.top() + 72.0), about, quiet);
        resp
    }

    /// Paste a link and see at once what it is.
    fn link_field(&mut self, ui: &mut Ui, t: &I18n) {
        look::group(ui, |ui| {
            ui.horizontal(|ui| {
                ui.set_height(44.0);
                ui.add_space(8.0);
                ui::glyph(ui, "Link", ui::here(ui.ctx()).tint, 34.0);
                ui.add_space(4.0);
                if self.link_box(ui, t) {
                    self.to(View::Links);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_shield_is_cut_in_four_pieces() {
        let whole = Rect::from_min_max(pos2(2.0, 1.4), pos2(22.0, 22.7));
        for (n, (p, mid)) in PIECES.iter().enumerate() {
            assert!(p.len() > 8 && p.iter().all(|p| whole.contains(*p)), "{n}");
            let r = Rect::from_points(p);
            assert!(r.contains(*mid));
            assert_eq!((mid.x > 12.0, mid.y > 11.5), (n % 2 == 1, n > 1), "{n}: same places as the cards");
            // the fan of triangles goes from the corner where the four meet
            assert!((p[0] - pos2(12.0, 11.5)).length() < 0.6, "{n} {:?}", p[0]);
        }
    }

    #[test]
    fn a_switch_only_undoes_what_darkhub_did() {
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        let mut s = super::super::tests::bare();
        assert_eq!(switch_of(&s, Layer::Sites, sites(&t, &s).how), Some((false, true)));
        s.cards = Ok(vec![super::super::tests::filtered("Wi-Fi")]);
        assert_eq!(switch_of(&s, Layer::Sites, sites(&t, &s).how), Some((true, false)), "the filter was there before");
        s.dns_kept = true;
        assert_eq!(switch_of(&s, Layer::Sites, sites(&t, &s).how), Some((true, true)));
        s.cards = Ok(vec![]);
        s.dns_kept = false;
        assert_eq!(switch_of(&s, Layer::Sites, sites(&t, &s).how), Some((false, false)));
        assert_eq!(switch_of(&s, Layer::Windows, How::On), None);
    }
}
