//! Dashboard: state of the PC in one look, and the quick maintenance actions.
use crate::score::{self, Check};
use crate::{Msg, activity, memory, temp};
use dh_core::history::{Bucket, Metric};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Cx, sys};
use eframe::egui::{self, Color32, Mesh, Response, RichText, Sense, Shape, Stroke, Ui, WidgetInfo, Role, pos2, vec2};

enum Done {
    Cleaned(temp::Found, bool),
    Trimmed(memory::Trim),
    Point(Result<String, String>),
}

#[derive(Clone, Copy, PartialEq)]
enum Ask {
    Clean,
    Repair,
}

#[derive(Default)]
pub struct Page {
    junk: Option<temp::Found>,
    junk_job: Job<temp::Found>,
    checks: Option<Vec<Check>>,
    checks_job: Job<Vec<Check>>,
    action: Job<Done>,
    what: &'static str,
    recent: Option<Vec<activity::Entry>>,
    ask: Option<Ask>,
    recycle: bool,
    show_score: bool,
    /// What is shown is old: read it again, keeping it on screen meanwhile.
    stale: bool,
    /// The user went to Windows to fix something.
    fixing: bool,
    tip: crate::ours::Tip,
    msg: Msg,
}

/// Opens where Windows changes this protection.
fn fix(id: &str) -> bool {
    let dir = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32");
    match id {
        "firewall" => std::process::Command::new(dir.join("control.exe")).arg("firewall.cpl").spawn().is_ok(),
        _ => sys::open_path(&dir.join("UserAccountControlSettings.exe")),
    }
}

fn health(cx: &Cx, score: Option<u32>) -> (Vec<String>, bool) {
    let (t, s) = (cx.t, cx.sensors.snapshot());
    let pct = |k: &str, v: f32| format!("{} {}%", t.t(k), t.num(f64::from(v), 0));
    let mut l = vec![];
    if let Some(v) = s.cpu_load.filter(|v| *v >= 85.0) {
        l.push(pct("dashboard.cpu", v));
    }
    if let Some(v) = s.ram_pct().filter(|v| *v >= 90.0) {
        l.push(pct("dashboard.ram", v));
    }
    if s.disk_activity.is_some_and(|d| d >= 95.0) {
        l.push(pct("dashboard.diskActivity", 100.0));
    }
    for v in s.volumes.iter().filter(|v| v.total > 0 && v.mount.to_uppercase().starts_with("C:")) {
        let used = 100.0 - v.free as f32 * 100.0 / v.total as f32;
        if used >= 90.0 {
            l.push(t.t("dashboard.health.diskFull").replace("{n}", &t.num(f64::from(used), 0)));
        }
    }
    if let Some(n) = score.filter(|n| *n < 50) {
        l.push(format!("{} {n}/100", t.t("dashboard.securityShort")));
    }
    (l, s.ready)
}

/// One reading of the strip; the whole cell is the button.
fn cell(ui: &mut Ui, width: f32, label: &str, value: &str, sub: &str, color: Color32, tip: &str) -> Response {
    let (r, resp) = ui.allocate_exact_size(vec2(width, 78.0), Sense::click());
    let fill = P.card.lerp_to_gamma(P.raised, dh_core::motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), dh_core::motion::BASE));
    ui.painter().rect(r, 10.0, fill, Stroke::new(1.0, if resp.has_focus() { P.corona } else { P.line }), egui::StrokeKind::Inside);
    let p = ui.painter_at(r.shrink(6.0));
    let x = r.left() + 14.0;
    p.text(pos2(x, r.top() + 13.0), egui::Align2::LEFT_TOP, label, egui::FontId::proportional(12.0), P.muted);
    p.text(pos2(x, r.top() + 29.0), egui::Align2::LEFT_TOP, value, theme::mono(18.0), color);
    p.text(pos2(x, r.top() + 55.0), egui::Align2::LEFT_TOP, sub, egui::FontId::proportional(11.5), P.muted);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{label}: {value}. {tip}")));
    resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Line of the last minutes; the scale starts at zero so heights compare.
fn chart(ui: &mut Ui, s: &[Option<Bucket>], top: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), Sense::hover());
    let p = ui.painter_at(r.expand(1.0));
    for f in [0.0, 0.5, 1.0] {
        let y = r.bottom() - r.height() * f;
        p.line_segment([pos2(r.left(), y), pos2(r.right(), y)], Stroke::new(1.0, P.line.gamma_multiply(0.7)));
    }
    let n = s.len().max(2) - 1;
    let at = |i: usize, v: f32| pos2(r.left() + r.width() * i as f32 / n as f32, r.bottom() - r.height() * (v / top.max(0.001)).clamp(0.0, 1.0));
    for run in s.iter().enumerate().collect::<Vec<_>>().split(|x| x.1.is_none()) {
        let pts: Vec<_> = run.iter().filter_map(|(i, b)| b.map(|b| at(*i, b.avg))).collect();
        let mut m = Mesh::default();
        for (k, q) in pts.iter().enumerate() {
            m.colored_vertex(*q, P.corona.gamma_multiply(0.16));
            m.colored_vertex(pos2(q.x, r.bottom()), P.corona.gamma_multiply(0.02));
            if k > 0 {
                let v = (k * 2) as u32;
                m.add_triangle(v - 2, v - 1, v);
                m.add_triangle(v - 1, v, v + 1);
            }
        }
        p.add(Shape::mesh(m));
        match pts.len() {
            0 => {}
            1 => { p.circle_filled(pts[0], 1.5, P.corona); }
            _ => { p.add(Shape::line(pts, Stroke::new(1.6, P.corona))); }
        }
    }
}

fn ago(t: &I18n, at: i64) -> String {
    let m = (crate::now() - at).max(0) / 60_000;
    let (k, n) = match m {
        0 => return t.t("dashboard.ago.now").into(),
        1..60 => ("dashboard.ago.min", m),
        60..1440 => ("dashboard.ago.h", m / 60),
        _ => ("dashboard.ago.d", m / 1440),
    };
    t.t(k).replace("{n}", &n.to_string())
}

fn cleaned_text(t: &I18n, f: &temp::Found) -> String {
    let mut s = if f.files == 0 { t.t("dashboard.cleanNothing").to_string() } else { t.t("dashboard.cleanDone").replace("{n}", &f.files.to_string()).replace("{size}", &t.bytes(f.bytes as f64)) };
    if f.kept > 0 {
        s += " ";
        s += &t.t("dashboard.cleanSkipped").replace("{n}", &f.kept.to_string());
    }
    s
}

/// Restore point now. The answer is its number, checked in Windows' own list.
pub fn restore_point() -> Result<String, String> {
    if !sys::elevated() {
        return Err("administrator".into());
    }
    let o = crate::ps(&["restorePoint"], &serde_json::Value::Null, 300)?;
    o.lines().find_map(|l| l.strip_prefix("DHRP|")).map(|s| s.trim().to_string()).ok_or_else(|| "NO_RESTORE_POINT".into())
}

/// DISM and SFC in their own window, so the user follows them.
fn repair() -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    std::process::Command::new(format!(r"{root}\System32\cmd.exe")).raw_arg(format!(r#"/k ""{root}\System32\Dism.exe" /Online /Cleanup-Image /RestoreHealth & "{root}\System32\sfc.exe" /scannow""#)).creation_flags(0x10).spawn().map(|_| ())
}

impl Page {
    fn begin(&mut self, ctx: &egui::Context, what: &'static str, f: impl FnOnce() -> Done + Send + 'static) {
        if !self.action.running() {
            (self.what, self.msg) = (what, None);
            self.action.start(ctx, f);
        }
    }

    fn finish(&mut self, t: &I18n, d: Done) {
        let m = match d {
            Done::Cleaned(f, bin) => {
                self.junk = None;
                let mut s = cleaned_text(t, &f);
                activity::add(t.t("dashboard.cleanActivity"), &s);
                if self.recycle {
                    s += " ";
                    s += if bin { t.tx("A Lixeira foi esvaziada.", "The Recycle Bin was emptied.") } else { t.tx("A Lixeira não pôde ser esvaziada.", "The Recycle Bin could not be emptied.") };
                }
                (true, s)
            }
            Done::Trimmed(r) => match r.freed.map(|b| b >> 20) {
                None => (false, t.t("dashboard.ram.fail").into()),
                Some(0) => (true, t.t("dashboard.ram.nothing").into()),
                Some(n) => {
                    activity::add(t.t("dashboard.ram.activity"), &t.t("dashboard.ram.freed").replace("{n}", &n.to_string()));
                    (true, format!("{} {}", t.t("dashboard.ram.done").replace("{n}", &n.to_string()), t.tx("O efeito é temporário: cada programa volta a carregar o que precisar.", "The effect is temporary: each program loads back what it needs.")))
                }
            },
            Done::Point(Ok(n)) => {
                activity::add(t.t("dashboard.restore.done"), &format!("{} {n}", t.tx("Número", "Number")));
                (true, t.t("dashboard.restore.done").into())
            }
            Done::Point(Err(e)) => (false, format!("{} {}", t.t("dashboard.restore.fail"), crate::explain(t, &e))),
        };
        self.msg = Some(m);
        self.recent = None;
    }

    fn questions(&mut self, ctx: &egui::Context, t: &I18n) {
        match self.ask {
            Some(Ask::Clean) => {
                let f = self.junk.clone().unwrap_or_default();
                let mut text = format!("{} {} ({}{}).", t.tx("Apaga os arquivos temporários de programas e do Windows:", "Deletes temporary files of programs and Windows:"), f.files, if f.partial { "≥ " } else { "" }, t.bytes(f.bytes as f64));
                text += t.tx(" O que está em uso ou tem menos de 24 horas fica. Os arquivos não vão para a Lixeira.", " What is in use or less than 24 hours old stays. The files do not go to the Recycle Bin.");
                if self.recycle {
                    text += t.tx(" A Lixeira também será esvaziada, e o que está nela não volta.", " The Recycle Bin is emptied too, and what is in it does not come back.");
                }
                if let Some(yes) = ui::confirm(ctx, t, "dash-clean", t.t("dashboard.cleanJunk"), &text, t.t("dashboard.clean")) {
                    self.ask = None;
                    if yes {
                        let bin = self.recycle;
                        self.begin(ctx, "dashboard.clean.running", move || Done::Cleaned(temp::clean(), bin && empty_bin()));
                    }
                }
            }
            Some(Ask::Repair) => {
                let text = t.tx("Abre uma janela que confere e repara os arquivos do Windows (DISM e depois SFC). Leva de 10 a 40 minutos e usa a internet. Você pode continuar usando o PC.", "Opens a window that checks and repairs Windows' files (DISM, then SFC). It takes 10 to 40 minutes and uses the internet. You can keep using the PC.");
                if let Some(yes) = ui::confirm(ctx, t, "dash-repair", t.t("dashboard.repair.activity"), text, t.tx("Reparar", "Repair")) {
                    self.ask = None;
                    if yes {
                        self.msg = Some(match repair() {
                            Ok(()) => {
                                activity::add(t.t("dashboard.repair.activity"), t.t("dashboard.repair.sub"));
                                self.recent = None;
                                (true, t.t("dashboard.repair.started").into())
                            }
                            Err(e) => (false, format!("{} {e}", t.t("dashboard.repairFail"))),
                        });
                    }
                }
            }
            None => {}
        }
    }

    fn score_window(&mut self, ctx: &egui::Context, cx: &mut Cx) {
        let t = cx.t;
        let m = ui::modal(ctx, egui::Id::unique("dash-score")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui::section(ui, t.t("dashboard.securityScoreTitle"));
            let mut close = false;
            match &self.checks {
                None => { dh_core::ui::spinner(ui); }
                Some(c) => {
                    for k in c {
                        let (icon, color, state) = match k.ok {
                            Some(true) => ("CheckCircle2", P.ok, t.t("dashboard.protected")),
                            Some(false) => ("AlertTriangle", P.warn, t.t("dashboard.riskDetected")),
                            None => ("HelpCircle", P.muted, t.tx("Não foi possível ler", "Could not be read")),
                        };
                        ui.horizontal(|ui| {
                            ui::icon(ui, icon, 16.0, color);
                            let sub = [state, &k.detail, &t.t("dashboard.sec.weight").replace("{n}", &k.weight.to_string())].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
                            crate::row(ui, t.t(&format!("dashboard.sec.{}", k.id)), &sub, |ui| {
                                if k.ok == Some(false) && ui::button(ui, t.tx("Resolver", "Fix"), true).clicked() {
                                    if matches!(k.id, "firewall" | "uac") {
                                        if fix(k.id) {
                                            self.fixing = true;
                                        } else {
                                            self.msg = Some((false, crate::explain(t, "")));
                                        }
                                    } else {
                                        *cx.go = Some("security");
                                        close = true;
                                    }
                                }
                            });
                        });
                        ui.add_space(4.0);
                    }
                }
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui::button(ui, t.t("dashboard.sec.open"), true).clicked() {
                    if sys::open_settings("windowsdefender:") {
                        self.fixing = true;
                    } else {
                        self.msg = Some((false, t.tx("O aplicativo Segurança do Windows não está neste PC.", "The Windows Security app is not on this PC.").into()));
                        close = true;
                    }
                }
                if self.checks.is_some() && self.checks_job.running() {
                    dh_core::ui::spinner(ui);
                }
                if ui::button(ui, t.tx("Ler de novo", "Read again"), !self.checks_job.running()).clicked() {
                    self.checks = None;
                }
                close |= ui::button(ui, t.tx("Fechar", "Close"), true).clicked();
            });
            close
        });
        if m.inner || m.should_close() {
            self.show_score = false;
        }
    }
}

fn empty_bin() -> bool {
    use windows::Win32::UI::Shell::{SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW, SHQUERYRBINFO, SHQueryRecycleBinW};
    use windows::core::PCWSTR;
    unsafe {
        let _ = SHEmptyRecycleBinW(None, PCWSTR::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND); // fails when already empty
        let mut i = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
        SHQueryRecycleBinW(PCWSTR::null(), &mut i).is_ok() && i.i64NumItems == 0
    }
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        let here = ui.input(|i| i.focused);
        if self.fixing && !here {
            self.fixing = false;
            self.stale = true;
        }
        let again = self.stale && here;
        self.stale &= !again;
        if (self.junk.is_none() || again) && !self.junk_job.running() && !self.action.running() {
            self.junk_job.start(&ctx, temp::estimate);
        }
        if let Some(r) = self.junk_job.poll() {
            self.junk = Some(r.unwrap_or_default());
        }
        if (self.checks.is_none() || again) && !self.checks_job.running() {
            self.checks_job.start(&ctx, score::read);
        }
        if let Some(r) = self.checks_job.poll() {
            self.checks = Some(r.unwrap_or_default());
        }
        if let Some(r) = self.action.poll() {
            match r {
                Ok(d) => self.finish(t, d),
                Err(()) => self.msg = Some((false, crate::explain(t, ""))),
            }
        }
        let recent = self.recent.get_or_insert_with(activity::list).clone();
        self.questions(&ctx, t);
        if self.show_score {
            self.score_window(&ctx, cx);
        }

        ui::title(ui, t.t("dashboard.title"), t.t("dashboard.subtitle"));
        let (points, unknown) = self.checks.as_ref().map_or((None, 0), |c| score::total(c));
        let (bad, ready) = health(cx, points);
        ui.horizontal(|ui| {
            let (icon, color, text) = if !ready { ("Loader2", P.muted, t.t("dashboard.statusReading").to_string()) } else if bad.is_empty() { ("CheckCircle2", P.ok, t.t("dashboard.statusOptimal").into()) } else { ("AlertTriangle", P.warn, bad.join(" · ")) };
            if ready { ui::icon(ui, icon, 16.0, color); } else { dh_core::ui::spinner(ui); }
            ui.label(RichText::new(format!("{}: {text}", t.t("dashboard.status"))).color(if bad.is_empty() { P.soft } else { P.warn }));
        });
        ui.add_space(6.0);
        self.tip.show(ui, t);

        let s = cx.sensors.snapshot();
        let busy = self.action.running();
        let cleanable = self.junk.as_ref().is_some_and(|f| f.files > 0 || self.recycle);
        let pct = |v: Option<f32>| v.map_or("--".to_string(), |v| format!("{}%", t.num(f64::from(v), 0)));
        let rate = |v: Option<f64>| v.map_or("--".to_string(), |v| format!("{}/s", t.bytes(v)));
        let size = |b: u64| t.bytes(b as f64);
        let width = (ui.available_width() - 2.0 * 10.0) / 3.0;
        egui::Grid::new("dash-cells").spacing([10.0, 10.0]).show(ui, |ui| {
            if cell(ui, width, t.t("dashboard.cpu"), &pct(s.cpu_load), &s.cpu_name, P.strong, t.t("dashboard.cell.cpuTitle")).clicked() {
                *cx.go = Some("monitor");
            }
            if cell(ui, width, t.t("dashboard.ram"), &pct(s.ram_pct()), &format!("{} / {}", size(s.ram_used), size(s.ram_total)), P.strong, t.t("dashboard.cell.ramTitle")).clicked() {
                *cx.go = Some("monitor");
            }
            let (v, sub) = self.junk.as_ref().map_or(("...".into(), String::new()), |f| (format!("{}{}", if f.partial { "≥ " } else { "" }, size(f.bytes)), format!("{} {}", f.files, if f.files == 1 { t.tx("arquivo", "file") } else { t.tx("arquivos", "files") })));
            if cell(ui, width, t.t("dashboard.junk"), &v, &sub, P.strong, t.t("dashboard.cell.junkTitle")).clicked() && cleanable && !busy {
                self.ask = Some(Ask::Clean);
            }
            ui.end_row();
            let c = s.volumes.iter().find(|v| v.mount.to_uppercase().starts_with("C:"));
            let sub = c.map_or(String::new(), |c| format!("C: {} {}", size(c.free), t.tx("livres", "free")));
            if cell(ui, width, t.t("dashboard.diskActivity"), &pct(s.disk_activity), &sub, P.strong, t.t("dashboard.cell.diskTitle")).clicked() {
                *cx.go = Some("spacesniffer");
            }
            if cell(ui, width, t.t("dashboard.network"), &rate(s.net_down), &format!("{} {}", t.tx("envio", "upload"), rate(s.net_up)), P.strong, t.t("dashboard.cell.netTitle")).clicked() {
                *cx.go = Some("networktools");
            }
            let v = if self.checks.is_none() { "...".into() } else { points.map_or("--".into(), |p| format!("{p}/100")) };
            let color = points.map_or(P.strong, |p| if p < 50 { P.bad } else if p < 80 { P.warn } else { P.strong });
            let sub = if unknown > 0 { format!("{unknown} {}", t.tx("itens sem leitura", "items not read")) } else { String::new() };
            if cell(ui, width, t.t("dashboard.securityScore"), &v, &sub, color, t.t("dashboard.securityScoreSubtitle")).clicked() {
                self.show_score = true;
            }
            ui.end_row();
        });
        ui.add_space(12.0);

        ui::section(ui, t.t("dashboard.quickActions"));
        ui.horizontal_wrapped(|ui| {
            if ui::primary(ui, t.t("dashboard.cleanJunk"), !busy && cleanable).clicked() {
                self.ask = Some(Ask::Clean);
            }
            if ui::button(ui, t.t("dashboard.optimizeRam"), !busy).clicked() {
                self.begin(&ctx, "dashboard.ram.running", || Done::Trimmed(memory::trim(0)));
            }
            let admin = sys::elevated();
            let tip = t.tx("Precisa do DarkHub aberto como administrador.", "Needs DarkHub open as administrator.");
            if ui::button(ui, t.t("dashboard.createRestorePoint"), !busy && admin).on_disabled_hover_text(tip).clicked() {
                self.begin(&ctx, "dashboard.createRestorePoint", || Done::Point(restore_point()));
            }
            if ui::button(ui, t.t("dashboard.repairWindows"), !busy && admin).on_disabled_hover_text(tip).clicked() {
                self.ask = Some(Ask::Repair);
            }
            if ui::button(ui, t.t("nav.dlss5"), true).clicked() {
                *cx.go = Some("dlss5");
            }
        });
        dh_core::ui::check(ui, &mut self.recycle, t.tx("Esvaziar também a Lixeira ao limpar", "Also empty the Recycle Bin when cleaning"));
        ui::admin_gate(ui, t, "dashboard");
        if busy {
            ui.horizontal(|ui| {
                dh_core::ui::spinner(ui);
                ui.label(t.t(self.what));
            });
        }
        crate::message(ui, &self.msg);
        ui.add_space(12.0);

        ui::section(ui, t.tx("Última hora", "Last hour"));
        let h = cx.sensors.shared.lock().map(|g| [(Metric::CpuLoad, "CPU"), (Metric::GpuLoad, "GPU"), (Metric::RamUsed, "RAM"), (Metric::Kernel, "Drivers (DPC + ISR)")].map(|(m, n)| (m, n, g.1.series(m, 60.0, 60), g.1.last(m)))).ok();
        let gpu = s.main_gpu().map(|g| (g.name.clone(), g.temp));
        ui.columns(2, |cols| {
            for (i, (m, name, points, last)) in h.into_iter().flatten().enumerate() {
                let ui = &mut cols[i % 2];
                ui::card(ui, |ui| {
                    ui.horizontal(|ui| {
                        let l = ui.label(RichText::new(name).font(theme::medium(13.0)).color(P.strong));
                        if m == Metric::Kernel {
                            l.on_hover_text(t.tx("Tempo do processador gasto com drivers (DPC e ISR). Valores altos e constantes causam engasgos no jogo e estalos no som.", "Processor time spent on drivers (DPC and ISR). High, constant values cause stutter in games and crackling sound."));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let digits = usize::from(m == Metric::Kernel) * 2;
                            ui.label(RichText::new(last.map_or("--".into(), |v| format!("{}%", t.num(f64::from(v), digits)))).font(theme::mono(15.0)).color(P.strong));
                            if let Some(c) = gpu.as_ref().filter(|_| m == Metric::GpuLoad).and_then(|g| g.1) {
                                ui.label(RichText::new(format!("{} °C", t.num(f64::from(c), 0))).font(theme::mono(12.0)).color(P.muted));
                            }
                        });
                    });
                    let top = if m == Metric::Kernel { points.iter().flatten().map(|b| b.max).fold(5.0, f32::max) } else { 100.0 };
                    chart(ui, &points, top);
                });
                ui.add_space(8.0);
            }
        });

        ui::section(ui, t.t("dashboard.recent"));
        if recent.is_empty() {
            ui::help(ui, t.t("dashboard.noActivity"));
        }
        for e in recent.iter().take(6) {
            crate::row(ui, &e.title, &e.detail, |ui| {
                ui.label(RichText::new(ago(t, e.at)).size(12.0).color(P.muted));
            });
            ui.add_space(2.0);
        }
        if let Some(w) = dh_core::nav::WIDGETS.get() {
            (w.show)(ui, cx);
        }
    }
    fn hidden(&mut self, _: &mut Cx) {
        self.stale = true;
        if let Some(w) = dh_core::nav::WIDGETS.get() {
            (w.hidden)();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;
    #[test]
    fn how_long_ago() {
        let t = I18n::new(Lang::Pt);
        assert_eq!(ago(&t, crate::now() - 5 * 60_000), "há 5 min");
        assert_eq!(ago(&t, crate::now() - 50 * 3_600_000), "há 2 d");
        assert_eq!(ago(&t, crate::now() + 99_000), "agora mesmo");
    }
    #[test]
    fn says_what_was_left() {
        let t = I18n::new(Lang::Pt);
        let s = cleaned_text(&t, &temp::Found { files: 3, bytes: 2 << 20, kept: 4, partial: false });
        assert!(s.starts_with('3') && s.contains("4 ficaram: em uso"), "{s}");
    }
}
