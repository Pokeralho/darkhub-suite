//! Live sensors, parts and processes of this PC.
use crate::facts::{self, Facts};
use crate::installer;
use crate::stress::{self, End, Test};
use crate::watch::{self, Alerts};
use dh_core::Cx;
use dh_core::i18n::I18n;
use dh_core::history::{Bucket, History, Metric, stats};
use dh_core::sensors::{Sensors, Snapshot};
use dh_core::theme::{self, P};
use dh_core::ui;
use eframe::egui::{self, Color32, Mesh, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Overview,
    Cpu,
    Gpu,
    Ram,
    Storage,
    Network,
    Temps,
    History,
    Latency,
    Procs,
    Sensors,
    System,
}

#[derive(Default)]
pub struct Page {
    tab: Tab,
    minutes: u32,
    filter: String,
    by_mem: bool,
    find: String,
    find_driver: String,
    facts: Option<Facts>,
    facts_job: ui::Job<Facts>,
    live_job: ui::Job<(Vec<facts::Card>, Vec<facts::Screen>, Vec<facts::Adapter>)>,
    live_at: Option<std::time::Instant>,
    smart: Option<Result<Vec<serde_json::Value>, String>>,
    smart_job: ui::Job<Result<Vec<serde_json::Value>, String>>,
    copied: Option<std::time::Instant>,
    saving: ui::Job<Option<std::path::PathBuf>>,
    /// The save dialog opens after the sensor lock is released.
    save: bool,
    ending: Option<(u32, String)>,
    end_job: ui::Job<(String, Result<(), String>)>,
    ended: Option<(String, Result<(), String>)>,
    stress_minutes: u64,
    install_ask: bool,
    install: ui::Job<Result<bool, String>>,
    installed: Option<Result<bool, String>>,
    failed: Option<String>,
}

fn opt(t: &I18n, v: Option<f32>, digits: usize, unit: &str) -> String {
    v.map_or("--".into(), |v| format!("{}{}{unit}", t.num(f64::from(v), digits), if unit == "%" { "" } else { " " }))
}

fn format_metric(t: &I18n, m: Metric, v: Option<f32>) -> String {
    match (m.unit(), v) {
        (_, None) => "--".into(),
        ("B/s", Some(v)) => format!("{}/s", t.bytes(f64::from(v))),
        ("MHz", v) => opt(t, v, 0, "MHz"),
        (u, v) => opt(t, v, 1, u),
    }
}

/// Line with the min/max of each point as a lighter band. The scale starts at zero, so heights compare.
fn chart(ui: &mut Ui, s: &[Option<Bucket>], top: f32, height: f32) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let p = ui.painter_at(r.expand(1.0));
    for f in [0.0, 0.5, 1.0] {
        let y = r.bottom() - r.height() * f;
        p.line_segment([pos2(r.left(), y), pos2(r.right(), y)], Stroke::new(1.0, P.line.gamma_multiply(0.7)));
    }
    let n = s.len().max(2);
    let x = |i: usize| r.left() + r.width() * i as f32 / (n - 1) as f32;
    let y = |v: f32| r.bottom() - r.height() * (v / top.max(0.001)).clamp(0.0, 1.0);
    let mut i = 0;
    while i < s.len() {
        let Some(_) = s[i] else {
            i += 1;
            continue;
        };
        let end = (i..s.len()).find(|j| s[*j].is_none()).unwrap_or(s.len());
        let run: Vec<Bucket> = s[i..end].iter().flatten().copied().collect();
        let mut m = Mesh::default();
        for (k, b) in run.iter().enumerate() {
            m.colored_vertex(pos2(x(i + k), y(b.max)), P.corona.gamma_multiply(0.18));
            m.colored_vertex(pos2(x(i + k), y(b.min)), P.corona.gamma_multiply(0.18));
            if k > 0 {
                let v = (k * 2) as u32;
                m.add_triangle(v - 2, v - 1, v);
                m.add_triangle(v - 1, v, v + 1);
            }
        }
        p.add(Shape::mesh(m));
        let pts: Vec<_> = run.iter().enumerate().map(|(k, b)| pos2(x(i + k), y(b.avg))).collect();
        if pts.len() == 1 { p.circle_filled(pts[0], 1.5, P.corona); } else { p.add(Shape::line(pts, Stroke::new(1.6, P.corona))); }
        i = end;
    }
    if let Some(pos) = resp.hover_pos() {
        let i = (((pos.x - r.left()) / r.width() * (n - 1) as f32).round() as usize).min(s.len().saturating_sub(1));
        if let Some(b) = s.get(i).copied().flatten() {
            p.line_segment([pos2(x(i), r.top()), pos2(x(i), r.bottom())], Stroke::new(1.0, P.faint));
            p.circle_filled(pos2(x(i), y(b.avg)), 3.5, P.corona);
            resp.on_hover_text_at_pointer(RichText::new(format!("{:.1}  ({:.1} - {:.1})", b.avg, b.min, b.max)).font(theme::mono(12.0)));
        }
    }
}

/// Percentages use 0-100; the rest, a little above the highest reading.
fn scale(m: Metric, s: &[Option<Bucket>]) -> f32 {
    match m.unit() {
        "%" if m != Metric::Kernel => 100.0,
        "°C" => 100.0,
        _ => stats(s).map_or(1.0, |b| (b.max * 1.15).max(if m == Metric::Kernel { 5.0 } else { 1.0 })),
    }
}

fn metric_card(ui: &mut Ui, t: &I18n, h: &History, m: Metric, seconds: f64, height: f32) {
    let s = h.series(m, seconds, if seconds > 60.0 { 240 } else { 60 });
    ui::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(t.t(m.key())).color(P.soft));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(format_metric(t, m, h.last(m))).font(theme::mono(17.0)).color(P.strong)));
        });
        chart(ui, &s, scale(m, &s), height);
        let b = stats(&s);
        ui.horizontal_wrapped(|ui| {
            for (k, v) in [(t.tx("Mín", "Min"), b.map(|b| b.min)), (t.tx("Média", "Avg"), b.map(|b| b.avg)), (t.tx("Máx", "Max"), b.map(|b| b.max))] {
                // one piece, so a narrow card moves the pair to the next line instead of growing past its column
                let mut j = egui::text::LayoutJob::default();
                j.append(k, 0.0, egui::TextFormat::simple(egui::FontId::proportional(11.5), P.muted));
                j.append(&format_metric(t, m, v), 6.0, egui::TextFormat::simple(theme::mono(11.5), P.text));
                ui.add(egui::Label::new(j).extend());
            }
        });
    });
}

fn grid(ui: &mut Ui, n: usize, count: usize, mut cell: impl FnMut(&mut Ui, usize)) {
    for row in 0..count.div_ceil(n) {
        ui.columns(n, |c| {
            for (k, ui) in c.iter_mut().enumerate() {
                if row * n + k < count {
                    cell(ui, row * n + k);
                }
            }
        });
    }
}

impl Page {
    fn procs(&mut self, ui: &mut Ui, t: &I18n, s: &Snapshot) {
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text(t.tx("Filtrar por nome ou PID", "Filter by name or PID")).desired_width(260.0).margin(8));
            crate::name(&r, egui::Role::TextInput, t.tx("Filtrar por nome ou PID", "Filter by name or PID"));
            ui::tabs(ui, &mut self.by_mem, &[(false, "CPU"), (true, t.tx("Memória", "Memory"))]);
        });
        let q = self.filter.to_lowercase();
        let mut list: Vec<_> = s.procs.iter().filter(|p| p.pid != 0 && (q.is_empty() || p.name.to_lowercase().contains(&q) || p.pid.to_string() == q)).collect();
        list.sort_by(|a, b| if self.by_mem { b.mem.cmp(&a.mem) } else { b.cpu.total_cmp(&a.cpu).then(b.mem.cmp(&a.mem)) });
        if s.procs.is_empty() {
            ui::help(ui, t.t("monitor.hist.empty"));
            return;
        }
        const SHOWN: usize = 60;
        let mut count = format!("{} {}", list.len(), if list.len() == 1 { t.tx("processo", "process") } else { t.tx("processos", "processes") });
        if list.len() > SHOWN {
            count += &t.tx(", mostrando os {n} que mais usam. Filtre para achar os outros.", ", showing the {n} that use the most. Filter to find the others.").replace("{n}", &SHOWN.to_string());
        }
        ui::help(ui, &count);
        match &self.ended {
            Some((name, Ok(()))) => ui::notice(ui, P.ok, &format!("{name}: {}", t.tx("encerrado.", "ended."))),
            Some((name, Err(e))) => ui::notice(ui, if e == "gone" { P.muted } else { P.bad }, &format!("{name}: {}", end_error(t, e, dh_core::sys::elevated()))),
            None => {}
        }
        if list.is_empty() {
            return;
        }
        ui::card(ui, |ui| {
            for p in list.iter().take(SHOWN) {
                ui.horizontal(|ui| {
                    ui.add_sized(vec2(64.0, 18.0), egui::Label::new(RichText::new(p.pid.to_string()).font(theme::mono(12.0)).color(P.muted)));
                    ui.label(&p.name);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let b = ui.add_enabled(!protected(p.pid, &p.name) && !self.end_job.running(), egui::Button::new(RichText::new(t.tx("Encerrar", "End")).size(12.0)));
                        b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, b.enabled(), format!("{} {}", t.tx("Encerrar", "End"), p.name)));
                        if b.clicked() {
                            self.ending = Some((p.pid, p.name.clone()));
                        }
                        ui.add_sized(vec2(90.0, 18.0), egui::Label::new(RichText::new(t.bytes(p.mem as f64)).font(theme::mono(12.0))));
                        ui.add_sized(vec2(70.0, 18.0), egui::Label::new(RichText::new(opt(t, Some(p.cpu), 1, "%")).font(theme::mono(12.0)).color(if p.cpu > 25.0 { P.warn } else { P.text })));
                    });
                });
            }
        });
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, _: &egui::Context) {
        watch::start();
    }

    fn open_tab(&mut self, t: &str) {
        self.tab = match t {
            "cpu" => Tab::Cpu,
            "gpu" | "displays" => Tab::Gpu,
            "ram" => Tab::Ram,
            "storage" => Tab::Storage,
            "network" => Tab::Network,
            "temps" => Tab::Temps,
            "history" => Tab::History,
            "latency" => Tab::Latency,
            "procs" => Tab::Procs,
            "sensors" => Tab::Sensors,
            "os" | "mobo" => Tab::System,
            _ => return,
        };
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        if self.facts.is_none() && !self.facts_job.running() {
            self.facts_job.start(&ctx, facts::read);
        }
        if let Some(r) = self.facts_job.poll() {
            self.facts = Some(r.unwrap_or_default());
        }
        if let Some(r) = self.end_job.poll() {
            self.ended = r.ok();
        }
        if let Some(r) = self.install.poll() {
            self.installed = Some(r.unwrap_or(Err(String::new())));
            cx.sensors.advanced.restart();
        }
        if let Some(r) = self.live_job.poll() {
            if let (Ok(r), Some(f)) = (r, &mut self.facts) {
                (f.cards, f.screens, f.adapters) = r;
            }
            self.live_at = Some(std::time::Instant::now());
        }
        // a cable or a display can change while the tab is open
        if matches!(self.tab, Tab::Gpu | Tab::Network) && self.facts.is_some() && !self.live_job.running() && self.live_at.is_none_or(|a| a.elapsed().as_secs() >= 5) {
            self.live_job.start(&ctx, facts::live);
        }
        if let Some(r) = self.smart_job.poll() {
            self.smart = Some(r.unwrap_or(Err(String::new())));
        }
        if self.tab == Tab::Storage && self.smart.is_none() && !self.smart_job.running() {
            self.smart_job.start(&ctx, crate::disk::smart);
        }
        if let Some(Ok(Some(f))) = self.saving.poll() {
            let english = t.lang == dh_core::i18n::Lang::En;
            watch::with(|w| w.start_recording(f, english));
        }
        ui::title(ui, t.t("nav.monitor"), t.tx("Sensores, peças e processos deste PC em tempo real.", "This PC's sensors, parts and processes, live."));
        ui::tabs(ui, &mut self.tab, &[
            (Tab::Overview, t.t("monitor.tab.overview")),
            (Tab::Temps, t.t("monitor.tab.temps")),
            (Tab::Cpu, t.t("monitor.tab.cpu")),
            (Tab::Gpu, t.tx("Vídeo e monitores", "Graphics and displays")),
            (Tab::Ram, t.t("monitor.tab.ram")),
            (Tab::Storage, t.t("monitor.tab.storage")),
            (Tab::Network, t.t("monitor.tab.network")),
            (Tab::Procs, t.t("monitor.tab.procs")),
            (Tab::History, t.t("monitor.tab.history")),
            (Tab::Latency, t.t("monitor.tab.latency")),
            (Tab::Sensors, t.t("monitor.tab.sensors")),
            (Tab::System, t.tx("Placa-mãe e Windows", "Motherboard and Windows")),
        ]);
        cx.sensors.want_procs.store(self.tab == Tab::Procs, std::sync::atomic::Ordering::Relaxed);
        let guard = cx.sensors.shared.lock().unwrap_or_else(|e| e.into_inner());
        let (s, h) = &*guard;
        if !s.ready {
            ui::help(ui, t.t("monitor.hist.empty"));
            return;
        }
        if self.facts.is_none() && matches!(self.tab, Tab::Cpu | Tab::Gpu | Tab::Ram | Tab::Network | Tab::System) {
            ui::help(ui, t.tx("Lendo as peças deste PC...", "Reading the parts of this PC..."));
        }
        let none = Facts::default();
        let f = self.facts.as_ref().unwrap_or(&none);
        match self.tab {
            Tab::Overview => {
                let mut m = vec![Metric::CpuLoad, Metric::RamUsed, Metric::GpuLoad, Metric::GpuTemp, Metric::DiskActivity, Metric::Kernel];
                if s.cpu_temp.is_some() {
                    m[5] = Metric::CpuTemp;
                }
                grid(ui, if ui.available_width() < 720.0 { 2 } else { 3 }, m.len(), |ui, i| metric_card(ui, t, h, m[i], 60.0, 54.0));
                if let Some(why) = no_cpu_temp(t, s, cx.sensors) {
                    ui::help(ui, &format!("{}: --  {why}", t.t("monitor.hist.m.cpuTemp")));
                }
                ui.horizontal(|ui| {
                    // without the parts the report would be half empty
                    if ui::button(ui, t.t("monitor.copyReport"), self.facts.is_some()).clicked() {
                        ctx.copy_text(report(t, s, f));
                        self.copied = Some(std::time::Instant::now());
                    }
                    if self.copied.is_some_and(|c| c.elapsed().as_secs() < 5) {
                        ui.label(RichText::new(t.tx("Relatório copiado.", "Report copied.")).color(P.ok));
                    }
                });
            }
            Tab::Temps => temps(ui, t, s, h, cx.sensors),
            Tab::Cpu => {
                cpu(ui, t, s, h, f);
                self.stress(ui, t, s);
            }
            Tab::Gpu => gpu(ui, t, s, h, f),
            Tab::Ram => ram(ui, t, s, h, f),
            Tab::Storage => storage(ui, t, s, h, self.smart.as_ref()),
            Tab::Network => network(ui, t, h, f),
            Tab::History => {
                self.watching(ui, t, s, cx.sensors);
                if self.minutes == 0 {
                    self.minutes = 5;
                }
                ui::section(ui, t.t("monitor.hist.title"));
                ui.horizontal(|ui| ui::tabs(ui, &mut self.minutes, &[(5, "5 min"), (15, "15 min"), (60, "60 min")]));
                ui::help(ui, t.t("monitor.hist.help"));
                let secs = f64::from(self.minutes) * 60.0;
                let (seen, missing): (Vec<Metric>, Vec<Metric>) = Metric::ALL.iter().partition(|m| stats(&h.series(**m, 3600.0, 1)).is_some());
                grid(ui, 2, seen.len(), |ui, i| metric_card(ui, t, h, seen[i], secs, 64.0));
                if !missing.is_empty() {
                    let names: Vec<&str> = missing.iter().map(|m| t.t(m.key())).collect();
                    ui::help(ui, &format!("{} {}. {}", t.t("monitor.hist.missing"), names.join(", "), t.t("monitor.hist.missingHow")));
                }
            }
            Tab::Latency => self.latency(ui, t, s, h),
            Tab::Procs => self.procs(ui, t, s),
            Tab::Sensors => self.sensors(ui, t, s, cx.sensors),
            Tab::System => system(ui, t, s, f),
        }
        drop(guard);
        // what can open a window of Windows waits for the user: never with the sensors locked
        if self.tab == Tab::Temps {
            self.advanced(ui, t, cx.sensors);
        }
        if std::mem::take(&mut self.save) {
            let name = format!("DarkHub-sensores-{}.csv", chrono::Local::now().format("%Y-%m-%d-%H%M"));
            self.saving.start(&ctx, move || rfd::FileDialog::new().set_file_name(name).add_filter("CSV", &["csv"]).save_file());
        }
        self.questions(&ctx, t);
    }

    fn hidden(&mut self, cx: &mut Cx) {
        cx.sensors.want_procs.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Why the processor temperature is not shown, if it is not.
fn no_cpu_temp(t: &I18n, s: &Snapshot, x: &Sensors) -> Option<String> {
    if s.cpu_temp.is_some() {
        return None;
    }
    Some(if !x.advanced.enabled() {
        t.tx("Os sensores avançados estão desligados (aba Temperaturas).", "The advanced sensors are off (Temperatures tab).").into()
    } else if !dh_core::sys::elevated() {
        t.t("monitor.adv.needsAdmin").into()
    } else {
        match &s.advanced {
            None => x.advanced.error().unwrap_or_else(|| t.t("monitor.adv.waiting").into()),
            Some(a) if !a.pawnio => t.t("monitor.adv.needsPawnio").into(),
            Some(_) => t.t("monitor.hw.temps.noSensor").into(),
        }
    })
}

/// Drivers against the time of the processor. One busy core is enough to make sound pop, and the average hides it.
/// 0 normal, 1 above, 2 very high.
fn kernel_level(total: f32, core: f32) -> u8 {
    if total >= 8.0 || core >= 30.0 { 2 } else { u8::from(total >= 3.0 || core >= 15.0) }
}

/// `end_process` answers with codes: the text depends on the language and the rights.
fn end_error(t: &I18n, e: &str, elevated: bool) -> String {
    match e {
        "gone" => t.tx("já estava encerrado.", "it had already ended.").into(),
        "access" if elevated => t.tx("o Windows negou mesmo com administrador: o programa é protegido (antivírus, anticheat ou parte do sistema).", "Windows refused even with administrator: the program is protected (antivirus, anti-cheat or part of the system).").into(),
        "access" => t.tx("o Windows negou. Abra o DarkHub como administrador, se o programa for seu.", "Windows refused. Open DarkHub as administrator if the program is yours.").into(),
        "critical" => t.tx("o Windows depende dele: encerrar causaria tela azul.", "Windows depends on it: ending it would cause a blue screen.").into(),
        "timeout" => t.tx("o Windows aceitou, mas o programa ainda não fechou depois de 5 segundos.", "Windows accepted, but the program has not closed after 5 seconds.").into(),
        "other" => t.tx("já tinha fechado, e outro programa usa esse número agora. Nada foi encerrado.", "it had already closed, and another program uses that number now. Nothing was ended.").into(),
        e => e.into(),
    }
}

/// Windows and this app cannot go on without these.
fn protected(pid: u32, name: &str) -> bool {
    const KEEP: [&str; 14] = ["system", "registry", "memory compression", "secure system", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "lsaiso.exe", "svchost.exe", "fontdrvhost.exe", "dwm.exe"];
    pid <= 4 || pid == std::process::id() || KEEP.contains(&name.to_lowercase().as_str())
}

/// Ends the process only if that number still belongs to the program the user chose.
fn end_process(pid: u32, name: &str) -> Result<(), String> {
    use windows::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::*;
    use windows::core::{BOOL, PWSTR};
    if protected(pid, name) {
        return Err("critical".into());
    }
    unsafe {
        let p = OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid).map_err(|e| if e.code() == ERROR_INVALID_PARAMETER.to_hresult() { "gone" } else { "access" }.to_string())?;
        let go = || {
            // still listed because someone holds it, but it is over
            if WaitForSingleObject(p, 0) == WAIT_OBJECT_0 {
                return Err("gone".into());
            }
            let mut b = [0u16; 1024];
            let mut n = b.len() as u32;
            QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).map_err(|e| e.to_string())?;
            let path = String::from_utf16_lossy(&b[..n as usize]);
            if !path.rsplit('\\').next().is_some_and(|f| f.eq_ignore_ascii_case(name)) {
                return Err("other".into());
            }
            let mut critical = BOOL(0);
            // ending a critical process is a blue screen
            if IsProcessCritical(p, &mut critical).is_err() || critical.as_bool() {
                return Err("critical".into());
            }
            TerminateProcess(p, 1).map_err(|_| "access".to_string())?;
            if WaitForSingleObject(p, 5000) == WAIT_OBJECT_0 { Ok(()) } else { Err("timeout".into()) }
        };
        let r = go();
        let _ = CloseHandle(p);
        r
    }
}

impl Page {
    fn questions(&mut self, ctx: &egui::Context, t: &I18n) {
        if let Some((pid, name)) = self.ending.clone() {
            let q = format!("{} {name}?", t.tx("Encerrar", "End"));
            let text = format!("PID {pid}. {}", t.tx("O programa fecha na hora e o que não foi salvo se perde.", "The program closes at once and anything not saved is lost."));
            if let Some(yes) = ui::confirm(ctx, t, "end", &q, &text, t.tx("Encerrar", "End")) {
                self.ending = None;
                if yes {
                    self.ended = None;
                    self.end_job.start(ctx, move || {
                        let r = end_process(pid, &name);
                        (name, r)
                    });
                }
            }
        }
        if self.install_ask {
            let text = t.tx("O DarkHub baixa o PawnIO 2.2.0 do autor (namazso, GitHub), confere o SHA-256 e a assinatura e instala o driver. Ele fica instalado até você removê-lo em Aplicativos do Windows.", "DarkHub downloads PawnIO 2.2.0 from its author (namazso, GitHub), checks the SHA-256 and the signature and installs the driver. It stays installed until you remove it in Windows Apps.");
            if let Some(yes) = ui::confirm(ctx, t, "pawnio", &format!("{}?", t.t("monitor.adv.installPawnio")), text, t.t("monitor.adv.installPawnio")) {
                self.install_ask = false;
                if yes {
                    self.install.start(ctx, || installer::install_pawnio(&Default::default()));
                }
            }
        }
    }

    /// Outside the sensor lock: "reopen as administrator" waits for the question of Windows.
    fn advanced(&mut self, ui: &mut Ui, t: &I18n, x: &Sensors) {
        ui::card(ui, |ui| {
            ui::section(ui, t.t("monitor.adv.title"));
            let (on, driver) = (x.advanced.enabled(), x.advanced.sample().map(|a| a.pawnio));
            ui::help(ui, t.t(if !on { "monitor.adv.off2" } else if driver == Some(true) { "monitor.adv.onFull" } else { "monitor.adv.onPartial" }));
            if let Some(e) = x.advanced.error().filter(|_| on) {
                ui::notice(ui, P.warn, &e);
            }
            ui.horizontal_wrapped(|ui| {
                if ui::button(ui, t.t(if on { "monitor.adv.disable" } else { "monitor.adv.enable" }), true).clicked() {
                    self.failed = x.advanced.set_enabled(!on).err().map(|e| e.to_string());
                }
                if on && driver == Some(false) {
                    let admin = ui::admin_gate(ui, t, "monitor");
                    if ui::button(ui, t.t("monitor.adv.installPawnio"), admin && !self.install.running()).clicked() {
                        self.install_ask = true;
                    }
                } else if on && !dh_core::sys::elevated() {
                    ui::admin_gate(ui, t, "monitor");
                }
                if self.install.running() {
                    dh_core::ui::spinner(ui);
                    ui.label(t.t("monitor.adv.installing"));
                }
            });
            match &self.installed {
                Some(Ok(true)) => ui::notice(ui, P.warn, t.t("monitor.adv.reboot")),
                Some(Ok(false)) => ui::notice(ui, P.ok, t.tx("Driver instalado. Os sensores da CPU e da placa-mãe aparecem em alguns segundos.", "Driver installed. The CPU and motherboard sensors appear in a few seconds.")),
                Some(Err(e)) => ui::notice(ui, P.bad, &format!("{} {e}", t.t("monitor.adv.installFail"))),
                None => {}
            }
            if let Some(e) = &self.failed {
                ui::notice(ui, P.bad, e);
            }
        });
    }

    fn stress(&mut self, ui: &mut Ui, t: &I18n, s: &Snapshot) {
        ui::card(ui, |ui| {
            ui::section(ui, t.tx("Teste de estresse da CPU", "CPU stress test"));
            let (hot, own) = stress::stop_at(s.advanced.as_ref().and_then(|a| a.cpu_limit));
            let limit = if own { t.tx("o limite deste processador", "the limit of this processor") } else { t.tx("limite de segurança do teste", "safety limit of the test") };
            ui::help(ui, &format!("{} {hot:.0} °C ({limit}), {}", t.tx("Ocupa todos os núcleos e confere cada resultado: um erro indica overclock ou tensão instável. Para sozinho ao chegar a", "Keeps every core busy and checks each result: an error points to an unstable overclock or voltage. It stops by itself at"), t.tx("mesmo com outra página aberta ou o DarkHub minimizado.", "even with another page open or DarkHub minimised.")));
            if s.cpu_temp.is_none() {
                ui::help(ui, t.tx("Sem a temperatura da CPU, essa parada automática não funciona. Acompanhe por outro meio.", "Without the CPU temperature, that automatic stop does not work. Watch it by other means."));
            }
            stress::current(|test| {
                let running = test.as_mut().is_some_and(Test::running);
                if self.stress_minutes == 0 {
                    self.stress_minutes = 5;
                }
                ui.horizontal_wrapped(|ui| {
                    if running {
                        if ui::danger(ui, t.tx("Parar", "Stop"), true).clicked() {
                            test.iter().for_each(Test::stop);
                        }
                    } else {
                        ui::tabs(ui, &mut self.stress_minutes, &[(1, "1 min"), (5, "5 min"), (15, "15 min"), (30, "30 min")]);
                        if ui::button(ui, t.tx("Começar", "Start"), true).clicked() {
                            *test = Some(Test::start(std::time::Duration::from_secs(self.stress_minutes * 60), s.cores.len()));
                        }
                    }
                });
                let Some(x) = test else { return };
                let secs = x.elapsed().as_secs();
                if running {
                    let w = ui.available_width();
                    ui::bar(ui, x.elapsed().as_secs_f32() / x.length.as_secs_f32(), P.corona, w);
                } else {
                    let (c, text) = match x.end() {
                        End::Finished => (P.ok, t.tx("Terminou sem erros.", "Finished with no errors.")),
                        End::Stopped => (P.muted, t.tx("Parado por você, sem erros até ali.", "Stopped by you, no errors up to then.")),
                        End::Hot if own => (P.warn, t.tx("Parado: a CPU chegou ao próprio limite de temperatura e reduz o clock para se proteger. Confira o cooler e a pasta térmica.", "Stopped: the CPU reached its own temperature limit and lowers its clock to protect itself. Check the cooler and the thermal paste.")),
                        End::Hot => (P.warn, t.tx("Parado no limite de segurança do teste, sem erros até ali. Vários processadores atuais são feitos para trabalhar perto dessa temperatura: só confira o cooler se ela for mais alta do que era antes.", "Stopped at the safety limit of the test, no errors up to then. Several current processors are made to work near this temperature: only check the cooler if it is higher than it used to be.")),
                        End::Wrong => (P.bad, t.tx("A CPU errou um cálculo: está instável. Volte o overclock ou a tensão ao padrão.", "The CPU got a calculation wrong: it is unstable. Return the overclock or voltage to stock.")),
                    };
                    ui::notice(ui, c, text);
                }
                ui::facts(ui, "stress", &[
                    (t.tx("Tempo", "Time").into(), format!("{}:{:02}", secs / 60, secs % 60)),
                    (t.tx("Pontuação (cálculos por segundo)", "Score (calculations per second)").into(), t.num(x.score(), 0)),
                    (t.tx("Temperatura máxima", "Highest temperature").into(), opt(t, x.hottest, 0, "°C")),
                    (t.tx("Clock mais baixo sob carga", "Lowest clock under load").into(), opt(t, x.slowest, 0, "MHz")),
                ]);
            });
        });
    }

    /// Alerts and recording.
    fn watching(&mut self, ui: &mut Ui, t: &I18n, s: &Snapshot, x: &Sensors) {
        let mut a = watch::with(|w| w.alerts());
        let before = a.clone();
        ui::card(ui, |ui| {
            ui::section(ui, t.t("monitor.alerts.title"));
            ui::help(ui, t.t("monitor.alerts.help"));
            dh_core::ui::check(ui, &mut a.on, t.tx("Avisar quando passar do limite", "Warn me above the limit"));
            // an alert without a reading never fires: say it here
            let r = s.row();
            let none = |m: Metric, pt, en| r[m as usize].is_none().then(|| t.tx(pt, en).to_string());
            let blind = [
                no_cpu_temp(t, s, x),
                none(Metric::GpuTemp, "A placa de vídeo não informa a temperatura.", "The graphics card does not report its temperature."),
                none(Metric::DiskTemp, "Nenhum disco informa a temperatura.", "No drive reports its temperature."),
            ];
            for ((name, v, range, d), blind) in [(t.t("monitor.hw.temps.cpu"), &mut a.cpu, Alerts::CPU, 90), (t.t("monitor.hw.temps.gpu"), &mut a.gpu, Alerts::GPU, 85), (t.t("monitor.alerts.disk"), &mut a.disk, Alerts::DISK, 65)].into_iter().zip(blind) {
                ui.horizontal_wrapped(|ui| {
                    let mut on = v.is_some();
                    let l = dh_core::ui::check(ui, &mut on, name);
                    if l.changed() {
                        *v = on.then_some(d);
                    }
                    if let Some(v) = v {
                        ui.add(egui::DragValue::new(v).range(range).suffix(" °C")).labelled_by(l.id);
                        if let Some(why) = blind {
                            ui.label(RichText::new(format!("{} {why}", t.tx("Não vai avisar:", "Will not warn:"))).size(12.5).color(P.warn));
                        }
                    }
                });
            }
            if a != before {
                self.failed = watch::with(|w| w.set_alerts(a)).err().map(|e| e.to_string());
            }
            if let Some(e) = &self.failed {
                ui::notice(ui, P.bad, e);
            }
        });
        ui::card(ui, |ui| {
            ui::section(ui, t.t("monitor.rec.title"));
            ui::help(ui, t.t("monitor.rec.help"));
            let (now, last, error) = watch::with(|w| (w.recording.as_ref().map(|r| (r.rows, r.file.clone())), w.last_file.clone(), w.error.clone()));
            if let Some((rows, file)) = now {
                ui.label(format!("{rows} {} {}", t.t("monitor.rec.rows"), file.display()));
                if ui::button(ui, t.t("monitor.rec.stop"), true).clicked() {
                    watch::with(|w| w.stop_recording());
                }
                return;
            }
            self.save |= ui::button(ui, t.t("monitor.rec.start"), !self.saving.running()).clicked();
            if let Some(e) = error {
                ui::notice(ui, P.bad, &format!("{} {e}", t.t("monitor.rec.failed")));
            }
            if let Some(f) = last {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("{} {}", t.t("monitor.rec.saved"), f.display()));
                    if ui::button(ui, t.t("monitor.rec.show"), true).clicked() {
                        dh_core::sys::show_in_folder(&f);
                    }
                });
            }
        });
    }

    fn sensors(&mut self, ui: &mut Ui, t: &I18n, s: &Snapshot, x: &Sensors) {
        let go = |ui: &mut Ui, tab: &mut Tab| {
            if ui::button(ui, t.tx("Abrir a aba Temperaturas", "Open the Temperatures tab"), true).clicked() {
                *tab = Tab::Temps;
            }
        };
        let Some(a) = &s.advanced else {
            if !x.advanced.enabled() {
                ui::help(ui, t.t("monitor.lhm.off"));
            } else if let Some(e) = x.advanced.error() {
                ui::notice(ui, P.bad, &format!("{} {e}", t.tx("Os sensores avançados não abriram. Desligue e ligue de novo na aba Temperaturas.", "The advanced sensors did not start. Turn them off and on in the Temperatures tab.")));
            } else {
                ui.horizontal(|ui| {
                    dh_core::ui::spinner(ui);
                    ui.label(t.t("monitor.adv.waiting"));
                });
                return;
            }
            go(ui, &mut self.tab);
            return;
        };
        if !a.ring0 {
            ui::notice(ui, P.warn, t.t(if a.pawnio || !dh_core::sys::elevated() { "monitor.lhm.needsAdmin" } else { "monitor.lhm.needsPawnio" }));
            go(ui, &mut self.tab);
        }
        ui.horizontal_wrapped(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut self.find).hint_text(t.t("monitor.lhm.filter")).desired_width(260.0).margin(8));
            crate::name(&r, egui::Role::TextInput, t.t("monitor.lhm.filter"));
            if ui::button(ui, t.t("monitor.lhm.reset"), true).clicked() {
                watch::with(|w| w.extremes.clear());
            }
        });
        let all = watch::flat(s);
        ui::help(ui, &t.t("monitor.lhm.summary").replace("{n}", &all.len().to_string()).replace("{h}", &a.all.len().to_string()));
        let q = self.find.to_lowercase();
        let mut names = all.iter();
        let mut any = false;
        watch::with(|w| {
            for (i, hw) in a.all.iter().enumerate() {
                // `flat` lists them in this same order
                let rows: Vec<_> = hw.sensors.iter().zip(names.by_ref()).filter(|(_, (k, _))| q.is_empty() || k.to_lowercase().contains(&q)).collect();
                if rows.is_empty() {
                    continue;
                }
                any = true;
                dh_core::ui::fold(RichText::new(format!("{} ({})", hw.name, rows.len())).font(theme::semibold(13.5))).id_salt(("hw", i, &q)).default_open(!q.is_empty() || i < 3).show(ui, |ui| {
                    egui::Grid::new(("sensors", i)).num_columns(5).spacing([22.0, 4.0]).striped(true).show(ui, |ui| {
                        for k in ["", "monitor.lhm.sensor", "monitor.lhm.value", "monitor.lhm.min", "monitor.lhm.max"] {
                            ui.label(RichText::new(if k.is_empty() { "" } else { t.t(k) }).size(11.5).color(P.muted));
                        }
                        ui.end_row();
                        let mut kind = "";
                        for (r, (key, _)) in rows {
                            let title = format!("monitor.lhm.type.{}", r.kind);
                            ui.label(RichText::new(if kind == r.kind { "" } else { t.t(&title) }).size(12.0).color(P.muted));
                            kind = &r.kind;
                            ui.label(&r.name);
                            let e = w.extremes.get(key);
                            for v in [Some(r.value), e.map(|e| e.0), e.map(|e| e.1)] {
                                ui.label(RichText::new(reading(t, &r.kind, v)).font(theme::mono(12.0)));
                            }
                            ui.end_row();
                        }
                    });
                });
            }
        });
        if !any {
            ui::help(ui, t.t("monitor.lhm.noMatch"));
        }
    }
}

fn temps(ui: &mut Ui, t: &I18n, s: &Snapshot, h: &History, x: &Sensors) {
    let level = |v: Option<f32>, warm, hot| match v { Some(v) if v >= hot => P.bad, Some(v) if v >= warm => P.warn, _ => P.strong };
    ui::card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 36.0;
            ui::stat(ui, t.t("monitor.hw.temps.cpu"), &opt(t, s.cpu_temp, 0, "°C"), level(s.cpu_temp, 80.0, 90.0));
            if let Some(g) = s.main_gpu() {
                ui::stat(ui, t.t("monitor.hw.temps.gpu"), &opt(t, g.temp, 0, "°C"), level(g.temp, 75.0, 85.0));
                if g.hotspot.is_some() {
                    ui::stat(ui, t.t("monitor.adv.hotspot"), &opt(t, g.hotspot, 0, "°C"), level(g.hotspot, 90.0, 100.0));
                }
                if g.mem_temp.is_some() {
                    ui::stat(ui, t.t("monitor.adv.vram"), &opt(t, g.mem_temp, 0, "°C"), level(g.mem_temp, 90.0, 100.0));
                }
            }
            for d in &s.drives {
                ui::stat(ui, &d.model, &opt(t, d.temp, 0, "°C"), level(d.temp, 60.0, 70.0));
            }
        });
        if let Some(why) = no_cpu_temp(t, s, x) {
            ui::help(ui, &format!("{}: --  {why}", t.t("monitor.hist.m.cpuTemp")));
        }
    });
    let m: Vec<Metric> = [Metric::CpuTemp, Metric::GpuTemp, Metric::GpuHotspot, Metric::DiskTemp].into_iter().filter(|m| h.last(*m).is_some()).collect();
    grid(ui, 2, m.len(), |ui, i| metric_card(ui, t, h, m[i], 300.0, 64.0));
    if let Some(a) = s.advanced.as_ref().filter(|a| a.ring0) {
        let rows = |v: &[(String, f32)], digits, unit: &str| v.iter().map(|(n, v)| (n.clone(), opt(t, Some(*v), digits, unit))).collect::<Vec<_>>();
        for (title, empty, rows) in [
            (t.t("monitor.adv.cores"), "", rows(&a.core_temps, 0, "°C")),
            (t.t("monitor.adv.fans"), t.t("monitor.adv.noFans"), rows(&a.fans, 0, "RPM")),
            (t.t("monitor.adv.volts"), t.t("monitor.adv.noVolts"), rows(&a.volts, 3, "V")),
        ] {
            if rows.is_empty() && empty.is_empty() {
                continue;
            }
            ui::card(ui, |ui| {
                ui::section(ui, title);
                if rows.is_empty() { ui::help(ui, empty); } else { ui::facts(ui, title, &rows); }
            });
        }
    }
}

/// Units of LibreHardwareMonitor.
fn reading(t: &I18n, kind: &str, v: Option<f32>) -> String {
    let (digits, unit) = match kind {
        "Temperature" => (1, "°C"),
        "Voltage" => (3, "V"),
        "Current" => (2, "A"),
        "Power" => (1, "W"),
        "Energy" => (0, "mWh"),
        "Clock" => (0, "MHz"),
        "Frequency" => (0, "Hz"),
        "Fan" => (0, "RPM"),
        "Load" | "Control" | "Level" | "Humidity" => (1, "%"),
        "Data" => (1, "GB"),
        "SmallData" => (0, "MB"),
        "Throughput" => return v.map_or("--".into(), |v| format!("{}/s", t.bytes(f64::from(v)))),
        "TimeSpan" => (0, "s"),
        "Noise" => (0, "dBA"),
        "Flow" => (0, "L/h"),
        _ => (2, ""),
    };
    opt(t, v, digits, unit).trim_end().into()
}

fn date(t: &I18n, mdy: &str) -> String {
    // the registry and the firmware both use month-day-year
    match mdy.split(['-', '/']).collect::<Vec<_>>()[..] {
        [m, d, y] if t.lang == dh_core::i18n::Lang::Pt => format!("{d}/{m}/{y}"),
        [m, d, y] => format!("{y}-{m}-{d}"),
        _ => mdy.into(),
    }
}

fn network(ui: &mut Ui, t: &I18n, h: &History, f: &Facts) {
    grid(ui, 2, 2, |ui, i| metric_card(ui, t, h, [Metric::NetDown, Metric::NetUp][i], 60.0, 110.0));
    ui::help(ui, t.tx("Soma das placas físicas. VPN e redes virtuais não contam duas vezes.", "Sum of the physical adapters. VPN and virtual networks are not counted twice."));
    for (i, a) in f.adapters.iter().enumerate() {
        ui::card(ui, |ui| {
            ui::section(ui, &a.name);
            ui::facts(ui, &format!("net{i}"), &[
                (t.tx("Placa", "Adapter").into(), a.device.clone()),
                (t.t("monitor.hw.net.linkStatus").into(), if a.up { if a.bits > 0 { format!("{} Mbps", t.num(a.bits as f64 / 1e6, 0)) } else { String::new() } } else { t.t("monitor.hw.net.disconnected").into() }),
                (t.t("monitor.hw.net.adapterType").into(), if a.wifi { "Wi-Fi" } else { "Ethernet" }.into()),
                ("IP".into(), a.ips.join("\n")),
                (t.t("monitor.hw.net.mac").into(), a.mac.clone()),
            ]);
        });
    }
}

fn ram(ui: &mut Ui, t: &I18n, s: &Snapshot, h: &History, f: &Facts) {
    metric_card(ui, t, h, Metric::RamUsed, 60.0, 90.0);
    ui::card(ui, |ui| ui::facts(ui, "ram", &[
        (t.tx("Em uso", "In use").into(), t.bytes(s.ram_used as f64)),
        (t.tx("Disponível", "Available").into(), t.bytes(s.ram_total.saturating_sub(s.ram_used) as f64)),
        (t.tx("Instalada (utilizável)", "Installed (usable)").into(), t.bytes(s.ram_total as f64)),
        (t.tx("Arquivo de paginação", "Page file").into(), if s.page_total == 0 { t.tx("Desligado", "Off").into() } else { format!("{} / {}", s.page_used.map_or("--".into(), |v| t.bytes(v as f64)), t.bytes(s.page_total as f64)) }),
    ]));
    let m = &f.firmware.modules;
    if let Some(slow) = m.iter().find(|m| m.rated.zip(m.running).is_some_and(|(r, n)| r > n + 50)) {
        // notebook and soldered memory has no such profile
        let why = if slow.form == "DIMM" { t.tx("Se a BIOS oferecer o perfil XMP/EXPO, ative-o para usar a velocidade do módulo.", "If the BIOS offers the XMP/EXPO profile, turn it on to use the module's speed.") } else { t.tx("Em notebooks, o processador ou o fabricante costuma limitar essa velocidade.", "On laptops, the processor or the maker usually limits this speed.") };
        ui::help(ui, &format!("{}: {} < {} MT/s. {}", slow.slot, slow.running.unwrap_or(0), slow.rated.unwrap_or(0), why));
    }
    grid(ui, 2, m.len(), |ui, i| {
        let m = &m[i];
        ui::card(ui, |ui| {
            ui::section(ui, &m.slot);
            if m.size == 0 {
                ui::help(ui, t.tx("Vazio", "Empty"));
                return;
            }
            ui::facts(ui, &format!("dimm{i}"), &[
                (t.t("monitor.hw.ram.size").into(), format!("{} {} {}", t.bytes(m.size as f64), m.kind, m.form)),
                (t.t("monitor.hw.ram.effectiveFreq").into(), m.running.or(m.rated).map_or(String::new(), |v| format!("{v} MT/s"))),
                (t.t("monitor.hw.manufacturer").into(), m.maker.clone()),
                (t.tx("Modelo", "Part number").into(), m.part.clone()),
                (t.tx("Tensão", "Voltage").into(), opt(t, m.volts, 2, "V")),
            ]);
        });
    });
}

fn system(ui: &mut Ui, t: &I18n, s: &Snapshot, f: &Facts) {
    let w = &f.firmware;
    ui::card(ui, |ui| {
        ui::section(ui, t.t("monitor.hw.mobo.baseboard"));
        ui::facts(ui, "board", &[
            (t.t("monitor.hw.manufacturer").into(), w.board_maker.clone()),
            (t.tx("Modelo", "Model").into(), w.board.clone()),
            (t.t("monitor.hw.mobo.revision").into(), w.board_version.clone()),
            (t.tx("Computador", "Computer").into(), w.system.clone()),
            (t.t("monitor.hw.mobo.biosVendor").into(), w.bios_maker.clone()),
            (t.t("monitor.hw.mobo.biosVersion").into(), w.bios_version.clone()),
            (t.t("monitor.hw.mobo.releaseDate").into(), date(t, &w.bios_date)),
        ]);
        dh_core::ui::fold(t.t("monitor.hw.mobo.serial")).show(ui, |ui| ui.label(if w.board_serial.is_empty() { "--" } else { &w.board_serial }));
    });
    ui::card(ui, |ui| {
        ui::section(ui, t.t("monitor.tab.os"));
        let (d, hh, m) = (s.uptime / 86400, s.uptime / 3600 % 24, s.uptime / 60 % 60);
        ui::facts(ui, "os", &[
            (t.tx("Sistema", "System").into(), s.os.clone()),
            (t.t("monitor.hw.os.displayVersion").into(), format!("{} {}", f.os_version, f.os_edition).trim().into()),
            (t.t("monitor.hw.os.mainBuild").into(), f.os_build.clone()),
            (t.tx("Nome do computador", "Computer name").into(), s.host.clone()),
            (t.tx("Ligado há", "Uptime").into(), format!("{d}d {hh}h {m}min")),
        ]);
    });
    ui::card(ui, |ui| {
        ui::section(ui, t.tx("Consumo do DarkHub, com o leitor de sensores", "What DarkHub uses, with its sensor reader"));
        ui::facts(ui, "own", &[("CPU".into(), opt(t, s.own_cpu, 1, "%")), ("RAM".into(), t.bytes(s.own_mem as f64))]);
    });
}

/// Plain text with the parts and the current readings: no serial numbers, addresses or names.
fn report(t: &I18n, s: &Snapshot, f: &Facts) -> String {
    let w = &f.firmware;
    let mut o = format!("DarkHub\nWindows {} ({})\nCPU: {} | {} | {}\n", f.os_version, f.os_build, s.cpu_name, opt(t, s.cpu_load, 0, "%"), opt(t, s.cpu_temp, 0, "°C"));
    o += &format!("{}: {} {} | BIOS {} {}\n", t.t("monitor.tab.mobo"), w.board_maker, w.board, w.bios_version, date(t, &w.bios_date));
    o += &format!("RAM: {} / {}\n", t.bytes(s.ram_used as f64), t.bytes(s.ram_total as f64));
    for m in w.modules.iter().filter(|m| m.size > 0) {
        o += &format!("  {}: {} {} {} MT/s {} {}\n", m.slot, t.bytes(m.size as f64), m.kind, m.running.or(m.rated).unwrap_or(0), m.maker, m.part);
    }
    for g in &s.gpus {
        o += &format!("GPU: {} | {} | {} | driver {}\n", g.name, opt(t, g.load, 0, "%"), opt(t, g.temp, 0, "°C"), if g.driver.is_empty() { "--" } else { &g.driver });
    }
    for d in &s.drives {
        o += &format!("{}: {} {} {} | {}\n", t.t("rescue.disk"), d.model, d.bus, d.size.map_or("--".into(), |b| t.bytes(b as f64)), opt(t, d.temp, 0, "°C"));
    }
    for d in &f.screens {
        o += &format!("{}: {} {} x {} @ {} Hz {}\n", t.t("monitor.tab.displays"), d.name, d.width, d.height, t.num(d.hz, 0), d.link);
    }
    o
}

fn cpu(ui: &mut Ui, t: &I18n, s: &Snapshot, h: &History, f: &Facts) {
    ui::section(ui, &s.cpu_name);
    let m: Vec<Metric> = [Metric::CpuLoad, Metric::CpuClock, Metric::CpuTemp, Metric::CpuPower].into_iter().filter(|m| h.last(*m).is_some()).collect();
    grid(ui, 2, m.len(), |ui, i| metric_card(ui, t, h, m[i], 60.0, 90.0));
    ui::card(ui, |ui| {
        ui::help(ui, &format!("{} {} · {} threads", s.cores_physical.map_or("--".into(), |c| c.to_string()), t.tx("núcleos", "cores"), s.cores.len()));
        grid(ui, 4, s.cores.len(), |ui, i| {
            let v = s.cores[i];
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{i:>2}")).font(theme::mono(12.0)).color(P.muted));
                let w = ui.available_width() - 50.0;
                ui::bar(ui, v / 100.0, if v > 90.0 { P.warn } else { P.corona }, w);
                ui.label(RichText::new(format!("{v:.0}%")).font(theme::mono(12.0)));
            });
        });
        if let Some(a) = s.advanced.as_ref().filter(|a| !a.core_clocks.is_empty()) {
            ui.add_space(4.0);
            ui.label(RichText::new(a.core_clocks.iter().map(|(n, v)| format!("{n} {v:.0} MHz")).collect::<Vec<_>>().join("   ")).font(theme::mono(11.5)).color(P.soft));
        }
    });
    ui::card(ui, |ui| {
        let w = &f.firmware;
        let kb = |v: u64| if v == 0 { String::new() } else { t.bytes((v * 1024) as f64) };
        ui::facts(ui, "cpu", &[
            (t.t("monitor.hw.cpu.familyModelStepping").into(), f.cpu_id.clone()),
            (t.t("monitor.hw.cpu.socket").into(), w.socket.clone()),
            (t.t("monitor.hw.cpu.baseFreq").into(), f.cpu_base.map_or(String::new(), |v| format!("{v} MHz"))),
            (t.tx("Máxima informada pela BIOS", "Maximum reported by the BIOS").into(), w.cpu_max.map_or(String::new(), |v| format!("{v} MHz"))),
            ("Cache L1".into(), kb(w.cache[0])),
            ("Cache L2".into(), kb(w.cache[1])),
            ("Cache L3".into(), kb(w.cache[2])),
        ]);
    });
}

fn gpu(ui: &mut Ui, t: &I18n, s: &Snapshot, h: &History, f: &Facts) {
    if s.gpus.is_empty() {
        ui::help(ui, t.tx("Nenhuma placa de vídeo encontrada.", "No graphics card found."));
    }
    for (i, g) in s.gpus.iter().enumerate() {
        ui::card(ui, |ui| {
            ui::section(ui, &g.name);
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 36.0;
                ui::stat(ui, t.tx("Uso", "Load"), &opt(t, g.load, 0, "%"), P.strong);
                ui::stat(ui, t.tx("Temperatura", "Temperature"), &opt(t, g.temp, 0, "°C"), match g.temp { Some(v) if v >= 85.0 => P.bad, Some(v) if v >= 75.0 => P.warn, _ => P.strong });
                ui::stat(ui, "Clock", &opt(t, g.clock, 0, "MHz"), P.strong);
                ui::stat(ui, t.tx("Potência", "Power"), &opt(t, g.power, 1, "W"), P.strong);
                ui::stat(ui, t.tx("Ventoinha", "Fan"), &g.fan_rpm.filter(|v| *v > 0.0).map_or_else(|| opt(t, g.fan, 0, "%"), |r| format!("{} · {r:.0} RPM", opt(t, g.fan, 0, "%"))), P.strong);
            });
            ui.add_space(6.0);
            let vram = match (g.vram_used, g.vram_total) {
                (Some(u), Some(tot)) => format!("{} / {}", t.bytes(u as f64), t.bytes(tot as f64)),
                (None, Some(tot)) => t.bytes(tot as f64),
                _ => String::new(),
            };
            ui::facts(ui, &format!("gpu{i}"), &[
                (t.tx("Memória de vídeo", "Video memory").into(), vram),
                (t.tx("Clock da memória", "Memory clock").into(), opt(t, g.mem_clock, 0, "MHz")),
                (t.tx("Limite de potência", "Power limit").into(), opt(t, g.power_limit, 0, "W")),
                (t.t("monitor.adv.hotspot").into(), opt(t, g.hotspot, 0, "°C")),
                (t.t("monitor.adv.vram").into(), opt(t, g.mem_temp, 0, "°C")),
                ("Driver".into(), {
                    let c = f.cards.iter().find(|c| c.name == g.name || c.name.contains(&g.name));
                    let version = if g.driver.is_empty() { c.map_or(String::new(), |c| c.driver.clone()) } else { g.driver.clone() };
                    c.map_or(version.clone(), |c| format!("{version} · {} · {}", date(t, &c.date), c.provider))
                }),
            ]);
        });
    }
    grid(ui, 2, 2, |ui, i| metric_card(ui, t, h, [Metric::GpuLoad, Metric::GpuTemp][i], 60.0, 80.0));
    grid(ui, 2, f.screens.len(), |ui, i| {
        let d = &f.screens[i];
        ui::card(ui, |ui| {
            ui::section(ui, &t.t("monitor.hw.displays.title").replace("{n}", &(i + 1).to_string()).replace("{name}", &d.name));
            if d.primary {
                ui::help(ui, t.t("monitor.hw.displays.primary"));
            }
            ui::facts(ui, &format!("screen{i}"), &[
                (t.t("monitor.hw.displays.currentRes").into(), format!("{} x {}", d.width, d.height)),
                (t.t("monitor.hw.displays.refreshRate").into(), format!("{} Hz", t.num(d.hz, 1))),
                (t.tx("Melhor modo", "Best mode").into(), d.best.map_or(String::new(), |b| format!("{} x {} · {} Hz", b.0, b.1, b.2))),
                (t.t("monitor.hw.displays.connection").into(), d.link.into()),
            ]);
            // the panel can do more than Windows is using
            if d.best.is_some_and(|b| (b.0, b.1) == (d.width, d.height) && f64::from(b.2) > d.hz + 5.0) {
                ui.label(RichText::new(t.tx("O monitor aceita uma taxa maior. Mude em Configurações, Tela, Tela avançada.", "The display accepts a higher rate. Change it in Settings, Display, Advanced display.")).color(P.warn));
            }
        });
    });
}

fn storage(ui: &mut Ui, t: &I18n, s: &Snapshot, h: &History, smart: Option<&Result<Vec<serde_json::Value>, String>>) {
    metric_card(ui, t, h, Metric::DiskActivity, 60.0, 60.0);
    let rate = |v: Option<f64>| v.map_or("--".into(), |v| format!("{}/s", t.bytes(v)));
    ui::help(ui, &format!("{} {}   ·   {} {}", t.tx("Leitura", "Read"), rate(s.disk_read), t.tx("Gravação", "Write"), rate(s.disk_write)));
    grid(ui, 2, s.drives.len(), |ui, i| {
        let d = &s.drives[i];
        ui::card(ui, |ui| {
            ui::section(ui, &d.model);
            ui::help(ui, &format!("{} · {}", if d.bus.is_empty() { "--" } else { d.bus }, d.size.map_or("--".into(), |b| t.bytes(b as f64))));
            ui.label(RichText::new(opt(t, d.temp, 0, "°C")).font(theme::mono(17.0)).color(if d.temp.is_some_and(|v| v >= 65.0) { P.bad } else { P.strong }));
            if let Some(u) = d.used {
                ui::help(ui, &format!("{} {u}%", t.tx("Vida útil consumida:", "Rated life used:")));
            } else if d.temp.is_none() {
                ui::help(ui, if dh_core::sys::elevated() { t.tx("Este disco não informa a temperatura.", "This drive does not report its temperature.") } else { t.tx("Este disco não informa a temperatura sem administrador.", "This drive does not report its temperature without administrator.") });
            }
        });
    });
    if let Some(Err(e)) = smart {
        ui::notice(ui, P.warn, &format!("{} {e}", t.tx("Não deu para ler a saúde dos discos (SMART).", "Could not read the drive health (SMART).")));
    } else if smart.is_none() {
        ui.horizontal(|ui| {
            dh_core::ui::spinner(ui);
            ui.label(t.tx("Lendo a saúde dos discos (SMART)...", "Reading the drive health (SMART)..."));
        });
    }
    if let Some(Ok(list)) = smart.filter(|r| r.as_ref().is_ok_and(|l| !l.is_empty())) {
        dh_core::ui::fold(t.t("rescue.smart.title")).show(ui, |ui| {
            for d in list {
                ui::section(ui, d["model"].as_str().unwrap_or("--"));
                crate::disk_page::smart_facts(ui, t, d);
                ui.add_space(8.0);
            }
        });
    }
    ui::card(ui, |ui| {
        for v in &s.volumes {
            let used = v.total.saturating_sub(v.free);
            let f = used as f32 / v.total.max(1) as f32;
            ui.horizontal(|ui| {
                ui.label(RichText::new(&v.mount).font(theme::semibold(13.0)).color(P.strong));
                ui.label(RichText::new(format!("{} {}", v.label, v.fs)).color(P.muted));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(RichText::new(format!("{} {} {}", t.bytes(v.free as f64), t.t("home.freeOf"), t.bytes(v.total as f64))).font(theme::mono(12.0))));
            });
            let w = ui.available_width();
            ui::bar(ui, f, if f > 0.95 { P.bad } else if f > 0.88 { P.warn } else { P.corona }, w);
            ui.add_space(6.0);
        }
    });
}

impl Page {
    fn latency(&mut self, ui: &mut Ui, t: &I18n, s: &Snapshot, h: &History) {
        let level = s.kernel().zip(s.kernel_peak.as_ref()).map(|(total, core)| kernel_level(total, core.1));
        let (c, text): (Color32, _) = match level {
            None => (P.muted, t.t("monitor.hw.lat.noCounter")),
            Some(2) => (P.bad, t.tx("Muito alto: um driver ocupa o processador e pode causar engasgos e estalos no som.", "Very high: a driver keeps the processor busy and can cause stutter and audio pops.")),
            Some(1) => (P.warn, t.tx("Acima do normal. Se durar, atualize os drivers de rede, áudio e vídeo.", "Above normal. If it lasts, update the network, audio and video drivers.")),
            _ => (P.ok, t.tx("Normal: os drivers quase não ocupam o processador.", "Normal: drivers barely use the processor.")),
        };
        ui::notice(ui, c, text);
        ui::help(ui, t.tx("Mede quanto do tempo do processador os drivers ocupam, a cada segundo. Não mede quanto dura cada chamada: um atraso isolado de poucos milissegundos pode não aparecer aqui.", "It measures how much processor time drivers take, every second. It does not measure how long each call lasts: a single delay of a few milliseconds may not show here."));
        metric_card(ui, t, h, Metric::Kernel, 60.0, 110.0);
        ui::card(ui, |ui| {
            ui::facts(ui, "lat", &[
                (t.tx("Núcleo mais ocupado por drivers", "Core most used by drivers").into(), s.kernel_peak.as_ref().map_or("--".into(), |(n, v)| format!("{n} · {}", opt(t, Some(*v), 2, "%")))),
                (t.t("monitor.hw.lat.dpcQueued").into(), opt(t, s.dpcs, 0, "/s")),
                (t.t("monitor.hw.lat.dpcTime").into(), opt(t, s.dpc, 2, "%")),
                (t.tx("Interrupções por segundo", "Interrupts per second").into(), opt(t, s.interrupts, 0, "/s")),
                (t.t("monitor.hw.lat.isrTime").into(), opt(t, s.isr, 2, "%")),
            ]);
            let mut line: Vec<Option<Bucket>> = watch::with(|w| w.dpcs.iter().map(|v| v.map(|v| Bucket { min: v, avg: v, max: v })).collect());
            if let Some(b) = stats(&line) {
                line.splice(0..0, vec![None; 60 - line.len().min(60)]); // the right edge is now
                ui.add_space(6.0);
                ui::help(ui, t.t("monitor.hw.lat.history"));
                chart(ui, &line, (b.max * 1.15).max(1000.0), 64.0);
            }
        });
        ui::card(ui, |ui| self.kernel_drivers(ui, t));
        dh_core::ui::fold(t.t("monitor.hw.lat.whatTitle")).id_salt("what is dpc").show(ui, |ui| {
            for keys in [&["p1a", "p1b", "p1c"][..], &["p2a", "", "p2b"], &["tipLabel", " ", "tipBody"]] {
                let text: String = keys.iter().map(|k| match *k {
                    "" => "DPC (Deferred Procedure Call)".into(),
                    " " => " ".into(),
                    k => t.t(&format!("monitor.hw.lat.{k}")).to_string(),
                }).collect();
                ui.add(egui::Label::new(RichText::new(text).size(12.5).color(P.soft)).wrap());
            }
        });
    }

    fn kernel_drivers(&mut self, ui: &mut Ui, t: &I18n) {
        let all = self.facts.as_ref().map_or(&[][..], |f| &f.drivers);
        let q = self.find_driver.trim().to_lowercase();
        let list: Vec<&facts::Driver> = all.iter().filter(|d| d.name.to_lowercase().contains(&q) || d.display.to_lowercase().contains(&q)).collect();
        ui::section(ui, &t.t("monitor.hw.lat.drivers").replace("{shown}", &list.len().to_string()).replace("{total}", &all.len().to_string()));
        let hint = t.t("monitor.hw.lat.driverSearch");
        let r = ui.add(egui::TextEdit::singleline(&mut self.find_driver).hint_text(hint).desired_width(360.0).margin(8));
        crate::name(&r, egui::Role::TextInput, hint);
        if list.is_empty() {
            ui::help(ui, if self.facts.is_none() { t.t("monitor.hw.lat.readingDrivers") } else if all.is_empty() { "--" } else { t.t("monitor.hw.lat.noDrivers") });
            return;
        }
        let w = ui.available_width() - 40.0;
        ui.spacing_mut().item_spacing.y = 2.0;
        let high = ui.spacing().interact_size.y;
        let row = |ui: &mut Ui, cells: [RichText; 3]| {
            ui.horizontal(|ui| {
                for (c, part) in cells.into_iter().zip([0.18, 0.36, 0.46]) {
                    ui.allocate_ui_with_layout(vec2(w * part, high), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_width(w * part);
                        ui.add(egui::Label::new(c).truncate());
                    });
                }
            });
        };
        row(ui, ["monitor.procs.name", "monitor.hw.lat.colDisplayName", "monitor.hw.lat.colPath"].map(|k| RichText::new(t.t(k)).size(11.5).color(P.muted)));
        egui::ScrollArea::vertical().id_salt("kernel drivers").max_height(320.0).min_scrolled_height(320.0).auto_shrink([false, true]).show_rows(ui, high, list.len(), |ui, range| {
            for d in &list[range] {
                let or = |s: &str| if s.is_empty() { "--".to_string() } else { s.to_string() };
                row(ui, [RichText::new(&d.name).font(theme::mono(12.0)).color(P.strong), RichText::new(or(&d.display)).size(12.5), RichText::new(or(&d.path)).font(theme::mono(11.5)).color(P.soft)]);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ends_only_the_chosen_program() {
        let mut c = dh_core::proc::hidden("ping.exe").args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let pid = c.id();
        assert!(end_process(pid, "other.exe").is_err(), "the number now belongs to another program");
        assert!(c.try_wait().unwrap().is_none());
        end_process(pid, "ping.exe").unwrap();
        assert_eq!(end_process(pid, "ping.exe"), Err("gone".into()), "over, but this test still holds it");
        c.wait().unwrap();
        assert_eq!(end_process(0xffff_fff0, "ping.exe"), Err("gone".into()));
        for (pid, name) in [(4, "System"), (900, "lsass.exe"), (std::process::id(), "me.exe"), (900, "CSRSS.exe")] {
            assert!(protected(pid, name));
        }
        assert!(!protected(900, "notepad.exe"));
    }
    #[test]
    fn one_busy_core_counts() {
        assert_eq!([(0.5, 2.0), (1.0, 16.0), (2.0, 40.0), (3.5, 5.0), (9.0, 12.0)].map(|(a, b)| kernel_level(a, b)), [0, 1, 2, 1, 2]);
    }
    #[test]
    fn units_and_dates() {
        let (pt, en) = (I18n::new(dh_core::i18n::Lang::Pt), I18n::new(dh_core::i18n::Lang::En));
        assert_eq!((reading(&pt, "Voltage", Some(1.25)), reading(&en, "Fan", Some(900.0)), reading(&pt, "Load", None)), ("1,250 V".into(), "900 RPM".into(), "--".into()));
        assert_eq!((date(&pt, "11-28-2026"), date(&en, "11/28/2026"), date(&pt, "")), ("28/11/2026".into(), "2026-11-28".into(), "".into()));
    }
}
