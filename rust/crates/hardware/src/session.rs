//! A measurement: the lowest, the average and the highest of every reading between Start and Stop, kept so that two can be
//! compared (a game before and after a change). It counts on the sensor thread, with any page open.
use crate::monitor::{look, say};
use crate::watch::{self, number, quote};
use dh_core::history::{Metric, Row};
use dh_core::i18n::{I18n, Lang};
use dh_core::theme::{self, P};
use dh_core::ui::{self, Ask};
use dh_core::{settings, sys};
use eframe::egui::{self, Align2, Color32, FontId, RichText, Role, Sense, Ui, WidgetInfo, pos2, vec2};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

const FILE: &str = "monitor-sessions";
/// The oldest one leaves when there are more.
const KEEP: usize = 20;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Session {
    pub name: String,
    /// When it started, Unix ms: also what tells one from another.
    pub at: i64,
    pub seconds: u64,
    /// Lowest, average and highest, by the name of the reading. What this PC does not report is not here.
    pub of: BTreeMap<String, [f32; 3]>,
}
fn key(m: Metric) -> &'static str {
    m.key().rsplit('.').next().unwrap_or("")
}
impl Session {
    fn get(&self, m: Metric) -> Option<[f32; 3]> {
        self.of.get(key(m)).copied()
    }
    fn when(&self, t: &I18n) -> String {
        let f = if t.lang == Lang::Pt { "%d/%m/%Y %H:%M" } else { "%Y-%m-%d %H:%M" };
        chrono::DateTime::from_timestamp_millis(self.at).map_or(String::new(), |d| d.with_timezone(&chrono::Local).format(f).to_string())
    }
    fn label(&self, t: &I18n) -> String {
        if self.name.trim().is_empty() { self.when(t) } else { self.name.trim().into() }
    }
}

/// The one that is being made.
pub struct Going {
    at: i64,
    started: Instant,
    /// Lowest, sum, highest and how many.
    of: [Option<(f32, f64, f32, u32)>; Metric::ALL.len()],
}
impl Default for Going {
    fn default() -> Self {
        Self { at: chrono::Utc::now().timestamp_millis(), started: Instant::now(), of: [None; Metric::ALL.len()] }
    }
}
impl Going {
    pub fn add(&mut self, row: Row) {
        for (sum, v) in self.of.iter_mut().zip(row) {
            let Some(v) = v.filter(|v| v.is_finite()) else { continue };
            let s = sum.get_or_insert((v, 0.0, v, 0));
            *s = (s.0.min(v), s.1 + f64::from(v), s.2.max(v), s.3 + 1);
        }
    }
    /// `None`: it was stopped before the first reading.
    fn end(self) -> Option<Session> {
        let of: BTreeMap<_, _> = Metric::ALL.into_iter().zip(self.of).filter_map(|(m, s)| s.map(|s| (key(m).to_string(), [s.0, (s.1 / f64::from(s.3)) as f32, s.2]))).collect();
        (!of.is_empty()).then(|| Session { name: String::new(), at: self.at, seconds: self.started.elapsed().as_secs(), of })
    }
}

/// The ones of before, newest first.
pub fn load() -> Vec<Session> {
    settings::load(FILE)
}
/// Stops the one that is being made and keeps it. Its number, or why it could not be written: it stays on the screen anyway.
pub fn stop() -> (Option<i64>, std::io::Result<()>) {
    watch::with(|w| {
        let Some(s) = w.session.take().and_then(Going::end) else { return (None, Ok(())) };
        let at = s.at;
        put(&mut w.sessions, s);
        (Some(at), settings::save(FILE, &w.sessions))
    })
}
fn put(l: &mut Vec<Session>, s: Session) {
    l.insert(0, s);
    l.truncate(KEEP);
}

/// One line for each reading: with two sessions, both in the same line.
fn csv(l: &[&Session], t: &I18n) -> String {
    let english = t.lang == Lang::En;
    let sep = if english { "," } else { ";" };
    let mut head = vec![quote(t.tx("Leitura", "Reading")), quote(t.tx("Unidade", "Unit"))];
    head.extend(l.iter().flat_map(|s| [t.tx("mínimo", "lowest"), t.tx("média", "average"), t.tx("máximo", "highest")].map(|w| quote(&format!("{}: {w}", s.label(t))))));
    let mut out = format!("\u{feff}{}\r\n", head.join(sep));
    for m in Metric::ALL.into_iter().filter(|m| l.iter().any(|s| s.get(*m).is_some())) {
        let cells = l.iter().flat_map(|s| s.get(m).map_or([None; 3], |v| v.map(Some))).map(|v| number(v, english));
        out += &([quote(t.t(m.key())), quote(m.unit())].into_iter().chain(cells).collect::<Vec<_>>().join(sep) + "\r\n");
    }
    out
}

fn long(t: &I18n, s: u64) -> String {
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min {} s", s / 60, s % 60),
        _ => format!("{} h {} min", t.num((s / 3600) as f64, 0), s / 60 % 60),
    }
}
/// How much the second one is above or below the first, as the screen rounds it.
fn change(t: &I18n, m: Metric, a: Option<f32>, b: Option<f32>) -> String {
    let (Some(x), Some(y)) = (a, b) else { return "--".into() };
    if say(t, m, a) == say(t, m, b) {
        return "=".into();
    }
    format!("{}{}", if y > x { "+" } else { "-" }, say(t, m, Some((y - x).abs())))
}

/// The card in the history of the monitor.
#[derive(Default)]
pub struct Panel {
    /// The ones that are open, at most two.
    chosen: Vec<i64>,
    file: Ask<Result<PathBuf, String>>,
    said: Option<Result<PathBuf, String>>,
    forget: Option<i64>,
    failed: Option<String>,
}
impl Panel {
    pub fn show(&mut self, ui: &mut Ui, t: &I18n) {
        if let Some(r) = self.file.poll() {
            self.said = Some(r);
        }
        let going = watch::with(|w| w.session.as_ref().map(|g| g.started.elapsed().as_secs()));
        let mut l = vec![];
        ui::card(ui, |ui| {
            ui::setting(ui, "Timer", t.tx("Medir para comparar", "Measure to compare"), t.tx("Guarda o mínimo, a média e o máximo de cada leitura entre Começar e Parar. Meça antes e depois de uma mudança.", "Keeps the lowest, the average and the highest of each reading between Start and Stop. Measure before and after a change."), |ui| {
                if going.is_some() {
                    if ui::act(ui, "StopFill", t.tx("Parar", "Stop"), true).clicked() {
                        let (at, wrote) = stop();
                        self.failed = wrote.err().map(|e| e.to_string());
                        at.iter().for_each(|at| self.choose(*at));
                    }
                } else if ui::act(ui, "PlayFill", t.tx("Começar", "Start"), true).clicked() {
                    watch::with(|w| w.session = Some(Going::default()));
                }
            });
            if let Some(s) = going {
                ui.horizontal(|ui| {
                    ui::spinner(ui);
                    ui.label(format!("{} {}. {}", t.tx("Medindo há", "Measuring for"), long(t, s), t.tx("Pode sair desta página.", "You can leave this page.")));
                });
            }
            if let Some(e) = &self.failed {
                ui::notice(ui, P.bad, &format!("{} {e}", t.tx("Não foi possível guardar a medição:", "The measurement could not be kept:")));
            }
            l = watch::with(|w| w.sessions.clone());
            self.list(ui, t, &l);
            self.chosen.retain(|c| l.iter().any(|s| s.at == *c));
            // the older one first: before and after
            let mut open = self.chosen.clone();
            open.sort_unstable();
            if let [one] = open[..] && let Some(s) = l.iter_mut().find(|s| s.at == one) {
                self.name(ui, t, s);
            }
            let open: Vec<&Session> = open.iter().filter_map(|c| l.iter().find(|s| s.at == *c)).collect();
            if !open.is_empty() {
                table(ui, t, &open);
                self.save(ui, t, &open);
            }
        });
        if let Some(at) = self.forget {
            let name = l.iter().find(|s| s.at == at).map_or(String::new(), |s| s.label(t));
            if let Some(yes) = ui::confirm(ui.ctx(), t, "forget session", t.tx("Apagar esta medição?", "Delete this measurement?"), &name, t.tx("Apagar", "Delete")) {
                self.forget = None;
                if yes {
                    self.write(|l| l.retain(|s| s.at != at));
                }
            }
        }
    }
    /// Opens or closes one; a third one takes the place of the first.
    fn choose(&mut self, at: i64) {
        self.said = None;
        if self.chosen.contains(&at) {
            self.chosen.retain(|c| *c != at);
            return;
        }
        if self.chosen.len() == 2 {
            self.chosen.remove(0);
        }
        self.chosen.push(at);
    }
    fn write(&mut self, f: impl FnOnce(&mut Vec<Session>)) {
        watch::with(|w| {
            f(&mut w.sessions);
            settings::save_later(FILE, &w.sessions); // once for every letter of a name
        });
    }

    fn list(&mut self, ui: &mut Ui, t: &I18n, l: &[Session]) {
        let mut click = None;
        for s in l {
            let (on, name) = (self.chosen.contains(&s.at), s.label(t));
            let r = ui::row(ui, s.at, &format!("{name}, {}", long(t, s.seconds)), on, 34.0, |ui| {
                ui::at_right(ui, |ui| {
                    if ui::icon_button(ui, "Trash2", &format!("{}: {name}", t.tx("Apagar", "Delete"))).clicked() {
                        self.forget = Some(s.at);
                    }
                    let when = if s.name.trim().is_empty() { String::new() } else { format!("  ·  {}", s.when(t)) };
                    ui.label(RichText::new(format!("{}{when}", long(t, s.seconds))).size(12.0).color(P.muted));
                });
                ui::icon(ui, if on { "CheckCircle2" } else { "Clock" }, 15.0, if on { P.corona } else { P.muted });
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(&name).color(P.text)).truncate().selectable(false));
            });
            if r.clicked() {
                click = Some(s.at);
            }
        }
        if l.len() > 1 && self.chosen.len() < 2 {
            ui::help(ui, t.tx("Clique em duas medições para ver uma ao lado da outra.", "Click two measurements to see one beside the other."));
        }
        if let Some(at) = click {
            self.choose(at);
        }
    }
    fn name(&mut self, ui: &mut Ui, t: &I18n, s: &mut Session) {
        ui.horizontal(|ui| {
            let l = ui.label(RichText::new(t.tx("Nome", "Name")).color(P.muted));
            let hint = t.tx("Ex.: antes de trocar a pasta térmica", "E.g. before the new thermal paste");
            let r = ui.add(egui::TextEdit::singleline(&mut s.name).id_salt(("session", s.at)).char_limit(60).hint_text(hint).desired_width(320.0)).labelled_by(l.id);
            if r.changed() {
                let (at, name) = (s.at, s.name.clone());
                self.write(|l| l.iter_mut().filter(|x| x.at == at).for_each(|x| x.name = name.clone()));
            }
        });
    }
    fn save(&mut self, ui: &mut Ui, t: &I18n, l: &[&Session]) {
        ui.horizontal(|ui| {
            if ui::act(ui, "FileText", t.tx("Salvar planilha (CSV)", "Save as spreadsheet (CSV)"), !self.file.running()).clicked() {
                self.said = None;
                let (text, name) = (csv(l, t), t.tx("darkhub-medicao.csv", "darkhub-measurement.csv"));
                self.file.open(ui.ctx(), move |d| {
                    let to = d.add_filter("CSV", &["csv"]).set_file_name(name).save_file()?;
                    Some(std::fs::write(&to, text).map(|()| to).map_err(|e| e.to_string()))
                });
            }
            match &self.said {
                Some(Ok(f)) => {
                    if ui::act(ui, "FolderOpen", t.t("monitor.rec.show"), true).clicked() {
                        sys::show_in_folder(f);
                    }
                }
                Some(Err(e)) => _ = ui.add(egui::Label::new(RichText::new(e).color(P.bad)).wrap()),
                None => {}
            }
        });
    }
}

/// One session: lowest, average and highest. Two: the averages and the highest side by side, and how much the average changed.
fn table(ui: &mut Ui, t: &I18n, l: &[&Session]) {
    let (low, avg, high) = (t.t("monitor.lhm.min"), t.tx("Média", "Average"), t.t("monitor.lhm.max"));
    let quiet = |s: &str| (s.to_string(), P.muted);
    ui.add_space(4.0);
    let head = if let [a, b] = l { vec![(a.label(t), P.soft), (b.label(t), P.soft), quiet(t.tx("Mudou", "Change"))] } else { [low, avg, high].map(quiet).to_vec() };
    line(ui, None, "", &head, "");
    for m in Metric::ALL.into_iter().filter(|m| l.iter().any(|s| s.get(*m).is_some())) {
        let (name, of) = (t.t(m.key()), |s: &Session, n: usize| s.get(m).map(|v| v[n]));
        let cells: Vec<(String, Color32)> = match l {
            [a, b] => vec![(say(t, m, of(a, 1)), P.text), (say(t, m, of(b, 1)), P.text), (change(t, m, of(a, 1), of(b, 1)), P.strong)],
            _ => (0..3).map(|n| (say(t, m, of(l[0], n)), if n == 1 { P.strong } else { P.text })).collect(),
        };
        let more = if let [a, b] = l { format!("{high}: {}, {}", say(t, m, of(a, 2)), say(t, m, of(b, 2))) } else { String::new() };
        line(ui, Some(m), name, &cells, &more);
    }
    if l.len() == 2 {
        ui::help(ui, t.tx("São as médias. Passe o mouse em uma linha para ver os máximos.", "These are the averages. Hold the mouse over a line to see the highest ones."));
    }
}
/// A name and its numbers in columns.
fn line(ui: &mut Ui, m: Option<Metric>, name: &str, cells: &[(String, Color32)], more: &str) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
    let all = cells.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(", ");
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{name}: {all}")));
    let wide = (r.width() * 0.62 / cells.len() as f32).min(150.0);
    if let Some(m) = m {
        let (icon, tint) = look(m);
        ui.painter().line_segment([r.left_top(), r.right_top()], egui::Stroke::new(1.0, P.line));
        ui::icon_at(ui, icon, pos2(r.left() + 10.0, r.center().y), 14.0, tint);
        let g = ui::text_in(ui, name, FontId::proportional(12.5), P.soft, r.width() - wide * cells.len() as f32 - 34.0, 1);
        ui.painter().galley(pos2(r.left() + 26.0, r.center().y - g.size().y / 2.0), g, P.soft);
    }
    for (n, (s, c)) in cells.iter().rev().enumerate() {
        let font = if m.is_some() { theme::mono(12.5) } else { FontId::proportional(11.5) };
        let g = ui::text_in(ui, s, font, *c, wide - 12.0, 1);
        let at = Align2::RIGHT_CENTER.anchor_size(pos2(r.right() - 6.0 - wide * n as f32, r.center().y), g.size());
        ui.painter().galley(at.min, g, *c);
    }
    if !more.is_empty() {
        resp.on_hover_text(more);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(at: i64, rows: &[[Option<f32>; 2]]) -> Session {
        let mut g = Going { at, ..Default::default() };
        for [cpu, net] in rows {
            let mut r: Row = [None; Metric::ALL.len()];
            (r[Metric::CpuTemp as usize], r[Metric::NetDown as usize]) = (*cpu, *net);
            g.add(r);
        }
        g.end().unwrap()
    }
    #[test]
    fn counts_what_was_read_and_nothing_else() {
        let s = made(5, &[[Some(60.0), None], [Some(80.0), Some(1e6)], [None, Some(f32::NAN)], [Some(70.0), None]]);
        assert_eq!((s.get(Metric::CpuTemp), s.get(Metric::NetDown), s.get(Metric::GpuTemp)), (Some([60.0, 70.0, 80.0]), Some([1e6; 3]), None));
        assert!(Going::default().end().is_none(), "stopped before the first reading");
        let mut l = vec![];
        (0..30).for_each(|at| put(&mut l, Session { at, ..Default::default() }));
        assert_eq!((l.len(), l[0].at), (KEEP, 29));
        assert_eq!(serde_json::from_str::<Session>(&serde_json::to_string(&s).unwrap()).unwrap(), s);
    }
    #[test]
    fn two_side_by_side() {
        let t = I18n::new(Lang::Pt);
        let (a, b) = (Session { name: "Antes; \"velho\"".into(), ..made(1, &[[Some(80.5), None]]) }, Session { name: "Depois".into(), ..made(2, &[[Some(71.0), Some(2e6)]]) });
        let s = csv(&[&a, &b], &t);
        let lines: Vec<&str> = s.trim_start_matches('\u{feff}').lines().collect();
        assert_eq!(lines[0], "\"Leitura\";\"Unidade\";\"Antes; \"\"velho\"\": mínimo\";\"Antes; \"\"velho\"\": média\";\"Antes; \"\"velho\"\": máximo\";\"Depois: mínimo\";\"Depois: média\";\"Depois: máximo\"");
        assert!(lines.len() == 3 && lines[1].ends_with(";;;;2000000;2000000;2000000") && lines[2].ends_with("\"°C\";80,5;80,5;80,5;71;71;71"), "{lines:?}");
        assert_eq!(change(&t, Metric::CpuTemp, Some(80.0), Some(71.0)), "-9 °C");
        assert_eq!((change(&t, Metric::CpuTemp, Some(70.1), Some(70.3)), change(&t, Metric::CpuTemp, None, Some(1.0))), ("=".into(), "--".into()));
        assert_eq!((long(&t, 59), long(&t, 61), long(&t, 3_725)), ("59 s".into(), "1 min 1 s".into(), "1 h 2 min".into()));
        let mut p = Panel::default();
        [1, 2, 3, 2].iter().for_each(|n| p.choose(*n));
        assert_eq!(p.chosen, [3], "the third took the place of the first, and a second click closes");
    }
    #[test]
    fn measures_and_shows() {
        use egui_kittest::kittest::Queryable;
        watch::with(|w| w.sessions = vec![Session { seconds: 90, name: "Depois".into(), ..made(2, &[[Some(71.0), None]]) }, Session { seconds: 30, name: "Antes".into(), ..made(1, &[[Some(80.0), None]]) }]);
        let mut h = crate::testkit::screen(Shown(Panel::default()), Lang::Pt);
        h.run_steps(2);
        h.get_by_label("Antes, 30 s").click();
        h.run_steps(2);
        h.get_by_label("Nome");
        h.get_by_label("Temperatura da CPU: 80 °C, 80 °C, 80 °C");
        h.get_by_label("Depois, 1 min 30 s").click();
        h.run_steps(2);
        h.get_by_label("Temperatura da CPU: 80 °C, 71 °C, -9 °C");
        h.get_by_label("Começar").click();
        h.run_steps(2);
        assert!(watch::with(|w| w.session.is_some()));
        h.get_by_label("Parar");
        watch::with(|w| (w.session, w.sessions) = (None, vec![]));
    }
    struct Shown(Panel);
    impl dh_core::Page for Shown {
        fn show(&mut self, ui: &mut Ui, cx: &mut dh_core::Cx) {
            self.0.show(ui, cx.t);
        }
    }
}
