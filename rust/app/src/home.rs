use dh_core::Cx;
use dh_core::motion;
use dh_core::theme::{self, P};
use dh_core::ui;
use eframe::egui::{self, Color32, Mesh, Pos2, RichText, Sense, Shape, Ui, vec2};

/// The brand mark as a dial: the bead travels clockwise from the top (0%) as the value grows.
pub fn eclipse_gauge(ui: &mut Ui, value: Option<f32>, label: &str, detail: &str, size: f32) {
    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::splat(size), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, format!("{label}: {}", value.map_or("--".into(), |v| format!("{v:.0}%")))));
    let color = match value {
        None => P.line_strong,
        Some(v) if v > 85.0 => P.warn,
        _ => P.corona,
    };
    let goal = value.unwrap_or(0.0).clamp(0.0, 100.0);
    // memory wobbles by a fraction every second: gliding each time would keep the graphics card drawing for nothing
    let shown = ui.data(|d| d.get_temp::<f32>(resp.id)).unwrap_or(0.0);
    let secs = if (goal - shown).abs() > 2.0 { 0.6 } else { 0.0 };
    // the first time it runs from the top to the value
    let arrive = motion::enter(ui.ctx(), resp.id.with("arrive"), 0.9);
    let pct = motion::to(ui.ctx(), resp.id.with("to"), goal, secs);
    ui.data_mut(|d| d.insert_temp(resp.id, pct));
    let pct = pct * arrive;
    let turn = pct * 3.6_f32.to_radians();
    let k = size / 200.0;
    let c = rect.center();
    // outer circle r=88; inner circle r=81 centred 5.5 towards the bead, so the ring is thinnest there
    let at = |a: f32, r: f32, dy: f32| -> Pos2 {
        let (x, y) = (r * a.sin(), -r * a.cos() + dy);
        let (s, co) = turn.sin_cos();
        c + vec2(x * co - y * s, x * s + y * co) * k
    };
    let gap = 16.0f32 / 86.0; // clear space around the bead
    let n = 160;
    let mut m = Mesh::default();
    let feather = 0.8;
    for i in 0..=n {
        let a = gap + (std::f32::consts::TAU - 2.0 * gap) * i as f32 / n as f32;
        for (p, col) in [(at(a, 88.0 + feather, 0.0), Color32::TRANSPARENT), (at(a, 88.0, 0.0), color), (at(a, 81.0, -5.5), color), (at(a, 81.0 - feather, -5.5), Color32::TRANSPARENT)] {
            m.colored_vertex(p, col);
        }
        if i > 0 {
            let b = i * 4;
            for j in 0..3 {
                m.add_triangle(b - 4 + j, b - 3 + j, b + j);
                m.add_triangle(b - 3 + j, b + j, b + 1 + j);
            }
        }
    }
    let p = ui.painter();
    p.line_segment([c + vec2(0.0, -99.0) * k, c + vec2(0.0, -94.0) * k], egui::Stroke::new(1.5, P.faint));
    p.add(Shape::mesh(m));
    p.circle_filled(at(0.0, 86.0, 0.0), 10.5 * k, color);
    let text = |dy: f32, s: String, f: egui::FontId, col| p.text(c + vec2(0.0, dy), egui::Align2::CENTER_CENTER, s, f, col);
    text(-29.0, label.into(), egui::FontId::proportional(12.0), P.muted);
    text(-1.0, value.map_or("--".into(), |v| format!("{v:.0}%")), theme::display(34.0), P.strong);
    text(28.0, detail.into(), theme::mono(12.0), P.soft);
}

pub fn show(ui: &mut Ui, cx: &mut Cx) {
    let s = cx.sensors.snapshot();
    let t = cx.t;
    ui.horizontal_top(|ui| {
        let left = ui.available_width() - 230.0;
        ui.allocate_ui(vec2(left, 200.0), |ui| {
            ui.vertical(|ui| {
                ui.set_width(left);
                ui.add_space(8.0);
                ui.label(RichText::new(t.t("home.title")).font(theme::display(35.0)).color(P.strong));
                ui.scope(|ui| {
                    ui.set_max_width(480.0);
                    ui.label(RichText::new(t.t("home.subtitle")).size(14.0).color(P.soft));
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if ui::primary(ui, t.t("nav.optimizer"), true).clicked() {
                        *cx.go = Some("optimizer");
                    }
                    if ui::button(ui, t.t("nav.library"), true).clicked() {
                        *cx.go = Some("library");
                    }
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 32.0;
                    for (k, v) in [(t.t("home.processor").to_string(), s.cpu_name.clone()), (t.t("monitor.hist.m.gpuLoad").to_string(), s.main_gpu().map(|g| format!("{} · {}", g.name, g.load.map_or("--".into(), |l| format!("{l:.0}%")))).unwrap_or("--".into())), (t.tx("Sistema", "System").to_string(), s.os.clone())] {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(RichText::new(k).size(12.0).color(P.muted));
                            ui.label(RichText::new(v).font(theme::medium(13.0)).color(P.text));
                        });
                    }
                });
            });
        });
        eclipse_gauge(ui, s.ram_pct(), t.tx("Memória em uso", "Memory in use"), &format!("{} / {}", t.bytes(s.ram_used as f64), t.bytes(s.ram_total as f64)), 200.0);
    });
    ui.add_space(24.0);
    let cards = [
        ("monitor", "Monitor", t.tx("Sensores em tempo real com histórico de uma hora: CPU, GPU, memória, discos e rede.", "Live sensors with an hour of history: CPU, GPU, memory, drives and network.")),
        ("spacesniffer", "LayoutGrid", t.tx("Mostra o que ocupa espaço em qualquer unidade ou pasta.", "Shows what takes up space on any drive or folder.")),
        ("cleaner", "Eraser", t.tx("Analisa primeiro e só apaga depois que você confirma.", "Looks first and deletes only after you confirm.")),
        ("devtools", "Code", t.tx("JSON, Base64, hashes, JWT, regex, cron, cores e mais. Tudo local.", "JSON, Base64, hashes, JWT, regex, cron, colours and more. All local.")),
    ];
    for pair in cards.chunks(2) {
        ui.columns(2, |cols| {
            for (ui, (id, icon, text)) in cols.iter_mut().zip(pair) {
                let name = t.t(dh_core::nav::find(id).expect("listed in the menu").key);
                let r = ui.scope_builder(egui::UiBuilder::new().id_salt(id).sense(Sense::click()), |ui| {
                    let hot = motion::on(ui.ctx(), ui.response().id.with("hot"), ui.response().hovered() || ui.response().has_focus(), motion::BASE);
                    let line = if ui.response().has_focus() { P.corona } else { P.line.lerp_to_gamma(P.line_strong, hot) };
                    motion::staged(ui, |ui| egui::Frame::new().fill(P.card.lerp_to_gamma(P.raised, hot)).stroke(egui::Stroke::new(1.0, line)).corner_radius(14).inner_margin(20).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height(92.0);
                        ui::icon(ui, icon, 18.0, P.soft.lerp_to_gamma(P.corona, hot));
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(RichText::new(name).font(theme::display(16.0)).color(P.strong)).selectable(false));
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| ui.add(egui::Label::new(RichText::new(*text).color(P.soft)).selectable(false).wrap()));
                    }));
                }).response;
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("{name}. {text}")));
                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    *cx.go = Some(id);
                }
            }
        });
        ui.add_space(4.0);
    }
}
