//! Crashes: a verdict, the last 30 days, and a card for each thing that went wrong with what to do about it.
use crate::crashes::{self, Case, DAYS, Dump, Found, Group, Kind, Now};
use crate::crashes_words::{self as words, Go, Say};
use crate::pieces::{self, many};
use crate::security::look::ago;
use crate::{Msg, explain, message, when};
use chrono::TimeZone;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{Cx, motion, nav, sys, ui};
use dh_optimizer::win;
use eframe::egui::{self, Color32, Context, FontId, Label, Rect, RichText, Role, Sense, Ui, Vec2, WidgetInfo, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Default)]
enum Tab {
    #[default]
    Pc,
    Programs,
    Files,
}
#[derive(Default)]
pub struct Page {
    tab: Tab,
    /// Came from another page: the tab is not chosen again by what was found.
    asked: bool,
    /// Days ago, of the day that was clicked in the timeline.
    day: Option<i64>,
    open: Option<String>,
    /// What came after this is marked as new. Taken when the page opens, for as long as it is in front.
    before: Option<i64>,
    msg: Msg,
}

/// The kinds of the timeline, the worst first.
const KINDS: [Kind; 7] = [Kind::Blue, Kind::Hardware, Kind::Disk, Kind::Off, Kind::Gpu, Kind::Stall, Kind::Program];
fn tint(k: Kind) -> Color32 {
    match k {
        Kind::Blue | Kind::Hardware => P.bad,
        Kind::Disk | Kind::Off | Kind::Gpu => P.warn,
        Kind::Stall | Kind::Program => P.soft,
    }
}
/// Days between the day of `ms` and today, by the clock of the PC.
fn days_ago(ms: i64) -> i64 {
    chrono::Local.timestamp_millis_opt(ms).single().map_or(i64::MAX, |d| (chrono::Local::now().date_naive() - d.date_naive()).num_days())
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &Context) {
        crashes::start(ctx);
    }
    fn hidden(&mut self, _cx: &mut Cx) {
        if self.before.take().is_some() {
            crashes::saw();
        }
        (self.day, self.msg) = (None, None);
    }
    fn open_tab(&mut self, tab: &str) {
        self.tab = match tab {
            "programs" => Tab::Programs,
            "files" => Tab::Files,
            _ => Tab::Pc,
        };
        self.asked = !tab.is_empty();
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let (n, blue) = crashes::new(&crashes::now());
        // while the page is in front they are being seen
        (n > 0 && self.before.is_none()).then(|| (many(n, t.tx("{n} novo", "{n} new"), t.tx("{n} novos", "{n} new")), if blue { P.bad } else { P.warn }))
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        crashes::start(ui.ctx());
        let now = crashes::now();
        self.draw(ui, cx, &now);
    }
}

impl Page {
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, now: &Now) {
        let t = cx.t;
        ui::head(ui, t, |ui| {
            if ui::again(ui, t, now.busy) {
                crashes::again();
            }
        });
        let Some(f) = now.found.as_deref() else {
            let e = now.error.as_ref().map(|e| wrong(t, e));
            if ui::waiting(ui, t, e.as_deref(), 5, 64.0) {
                crashes::again();
            }
            return;
        };
        if self.before.is_none() {
            self.before = Some(now.seen);
            let of = |p: bool| f.groups.iter().any(|g| (g.last().kind == Kind::Program) == p);
            if !std::mem::take(&mut self.asked) && !of(false) && of(true) {
                self.tab = Tab::Programs;
            }
        }
        if let Some(e) = &now.error {
            ui::notice(ui, P.warn, &format!("{} {}", t.tx("Não deu para ler de novo; isto é o de antes.", "It could not be read again; this is from before."), wrong(t, e)));
            ui.add_space(6.0);
        }
        let (color, title, line) = words::verdict(t, f);
        let icon = if color == P.ok { "CheckCircle2" } else { "Shatter" };
        pieces::hero(ui, color, icon, None, &title, &line, |ui| {
            if ui::go(ui, "Copy", t.tx("Copiar relatório", "Copy report"), true).on_hover_text(t.tx("Um texto para quem for ajudar você, sem o seu nome nem as suas pastas.", "A text for whoever helps you, without your name or your folders.")).clicked() {
                ui.ctx().copy_text(words::report(t, f, &pc(cx)));
                self.msg = Some((true, t.tx("Relatório copiado. Cole onde for pedir ajuda.", "Report copied. Paste it where you ask for help.").into()));
            }
        });
        message(ui, &self.msg);
        ui.add_space(4.0);
        self.days(ui, t, f);
        ui.add_space(8.0);
        let count = |p: bool| f.groups.iter().filter(|g| (g.last().kind == Kind::Program) == p).count();
        let with = |s: &str, n: usize| if n == 0 { s.to_string() } else { format!("{s} ({n})") };
        let names = [with(t.tx("Windows e peças", "Windows and hardware"), count(false)), with(t.tx("Programas e jogos", "Programs and games"), count(true)), with(t.tx("Arquivos de erro", "Crash files"), f.dumps.len())];
        ui::tabs_with(ui, &mut self.tab, &[(Tab::Pc, "Shatter", &names[0]), (Tab::Programs, "AppWindow", &names[1]), (Tab::Files, "FileText", &names[2])]);
        match self.tab {
            Tab::Files => files(ui, cx, f),
            tab => self.list(ui, cx, f, tab == Tab::Programs),
        }
    }

    /// Thirty days, today at the right: what happened in each one, by its icon. A click shows only that day.
    fn days(&mut self, ui: &mut Ui, t: &I18n, f: &Found) {
        let mut by: Vec<Vec<(Kind, usize)>> = vec![vec![]; DAYS as usize];
        for c in f.groups.iter().flat_map(|g| &g.0) {
            let Some(d) = usize::try_from(days_ago(c.at)).ok().and_then(|n| by.get_mut(n)) else { continue };
            match d.iter_mut().find(|k| k.0 == c.kind) {
                Some(k) => k.1 += 1,
                None => d.push((c.kind, 1)),
            }
        }
        by.iter_mut().for_each(|d| d.sort_by_key(|k| KINDS.iter().position(|x| *x == k.0)));
        ui::card(ui, |ui| {
            let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::hover());
            let wide = all.width() / DAYS as f32;
            let today = chrono::Local::now().date_naive();
            for (n, kinds) in by.iter().enumerate() {
                let r = Rect::from_min_size(pos2(all.right() - wide * (n + 1) as f32, all.top()), vec2(wide, all.height())).shrink2(vec2(1.5, 0.0));
                let date = today - chrono::Days::new(n as u64);
                let known = (n as i64) <= f.days;
                let day = match n {
                    0 => t.tx("hoje", "today").to_string(),
                    1 => t.tx("ontem", "yesterday").into(),
                    _ => date.format(t.tx("%d/%m", "%m-%d")).to_string(),
                };
                let what = match (kinds.is_empty(), known) {
                    (false, _) => kinds.iter().map(|(k, n)| format!("{n} {}", words::kind(t, *k, *n))).collect::<Vec<_>>().join(", "),
                    (_, true) => t.tx("nada", "nothing").into(),
                    _ => t.tx("o registro não vai até aqui", "the record does not reach here").into(),
                };
                let on = self.day == Some(n as i64);
                let resp = ui.interact(r, ui.scope_id().with(("day", n)), if kinds.is_empty() { Sense::hover() } else { Sense::click() });
                resp.widget_info(|| WidgetInfo::selected(if kinds.is_empty() { Role::Label } else { Role::Button }, true, on, format!("{day}: {what}")));
                let hot = motion::on(ui.ctx(), resp.id.with("hot"), !kinds.is_empty() && (resp.contains_pointer() || resp.has_focus()), motion::FAST);
                let cell = r.with_max_y(r.bottom() - 18.0);
                let fill = if on { P.raised } else { P.bg.gamma_multiply(if known { 0.7 } else { 0.25 }).lerp_to_gamma(P.raised, hot) };
                ui.painter().rect(cell, 7.0, fill, egui::Stroke::new(1.0, if on || resp.has_focus() { P.corona } else { P.line.gamma_multiply(if known { 1.0 } else { 0.4 }) }), egui::StrokeKind::Inside);
                let size = 15.0f32.min(cell.width() - 4.0);
                // three fit; the rest is in the words
                let shown = kinds.len().min(3);
                for (i, (k, _)) in kinds.iter().take(3).enumerate() {
                    let y = cell.center().y + (i as f32 - (shown - 1) as f32 / 2.0) * (size + 5.0);
                    ui::icon_at(ui, words::icon(*k), pos2(cell.center().x, y), size, tint(*k));
                }
                if n % 7 == 0 {
                    let g = ui::text_in(ui, &day, FontId::proportional(10.5), P.muted, 60.0, 1);
                    let x = (r.center().x - g.size().x / 2.0).clamp(all.left(), all.right() - g.size().x);
                    ui.painter().galley(pos2(x, cell.bottom() + 4.0), g, P.muted);
                }
                if resp.clicked() {
                    self.day = (!on).then_some(n as i64);
                    // to the list that has it
                    let programs = kinds.iter().all(|k| k.0 == Kind::Program);
                    if self.day.is_some() && (self.tab == Tab::Files || programs || self.tab == Tab::Programs && !kinds.iter().any(|k| k.0 == Kind::Program)) {
                        self.tab = if programs { Tab::Programs } else { Tab::Pc };
                    }
                }
                resp.on_hover_text(format!("{} · {what}", if n < 2 { format!("{day}, {}", date.format(t.tx("%d/%m", "%m-%d"))) } else { day }));
            }
            let there: Vec<Kind> = KINDS.into_iter().filter(|k| by.iter().flatten().any(|x| x.0 == *k)).collect();
            if !there.is_empty() {
                ui.add_space(2.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    for k in there {
                        ui::icon(ui, words::icon(k), 13.0, tint(k));
                        ui.label(RichText::new(words::kind(t, k, 1)).size(11.5).color(P.muted));
                        ui.add_space(9.0);
                    }
                });
            }
        });
    }

    fn list(&mut self, ui: &mut Ui, cx: &mut Cx, f: &Found, programs: bool) {
        let t = cx.t;
        if let Some(d) = self.day {
            let date = (chrono::Local::now().date_naive() - chrono::Days::new(d as u64)).format(t.tx("%d/%m", "%m-%d")).to_string();
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{} {date}.", t.tx("Só o dia", "Only"))).color(P.soft));
                if ui::act(ui, "X", t.tx("Mostrar os 30 dias", "Show all 30 days"), true).clicked() {
                    self.day = None;
                }
            });
            ui.add_space(4.0);
        }
        let on = |c: &Case| self.day.is_none_or(|d| days_ago(c.at) == d);
        let groups: Vec<&Group> = f.groups.iter().filter(|g| (g.last().kind == Kind::Program) == programs && g.0.iter().any(on)).collect();
        if groups.is_empty() {
            if self.day.is_some() {
                return ui::empty(ui, "Calendar", t.tx("Nada disto nesse dia", "None of this on that day"), t.tx("Outros dias podem ter. Mostre os 30 dias para ver.", "Other days may have some. Show all 30 days to see."), |_| {});
            }
            let (icon, title, text) = if programs {
                ("AppWindow", t.tx("Nenhum programa fechou sozinho", "No program closed by itself"), t.tx("Quando um programa ou um jogo fechar por um erro ou parar de responder, ele aparece aqui.", "When a program or a game closes because of an error or stops answering, it shows here."))
            } else {
                ("CheckCircle2", t.tx("O Windows e as peças estão bem", "Windows and the hardware are fine"), t.tx("Telas azuis, desligamentos de repente e erros de disco, vídeo e memória aparecem aqui.", "Blue screens, sudden shutdowns and errors of disk, graphics and memory show here."))
            };
            ui::empty(ui, icon, title, text, |_| {});
            return;
        }
        // the first one explains itself without a click
        let first = groups[0].id();
        let open = self.open.clone().unwrap_or(first);
        for g in groups {
            let id = g.id();
            if self.one(ui, cx, g, open == id) {
                self.open = Some(if open == id { String::new() } else { id });
            }
            ui.add_space(3.0);
        }
    }

    /// True: its line was clicked.
    fn one(&mut self, ui: &mut Ui, cx: &mut Cx, g: &Group, open: bool) -> bool {
        let t = cx.t;
        let s = words::say(t, g);
        let (c, n) = (g.last(), g.0.len());
        let new = self.before.is_some_and(|b| c.at > b);
        let mut line = many(n, t.tx("1 vez", "Once"), t.tx("{n} vezes, a última", "{n} times, the last")) + " " + &ago(t, c.at);
        let drive = (c.kind == Kind::Disk).then(|| c.what.parse().ok()).flatten().and_then(|n: u32| {
            let s = cx.sensors.snapshot();
            s.drives.iter().find(|d| d.number == n).map(|d| s.drive_name(d))
        });
        if let Some(d) = drive {
            line = format!("{d} · {line}");
        }
        let mut hit = false;
        pieces::group(ui, |ui| {
            let r = ui::row(ui, &s.title, &format!("{}. {line}", s.title), open, 52.0, |ui| {
                ui::at_right(ui, |ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                    ui::chevron(ui, r.center(), motion::on(ui.ctx(), ui.scope_id().with("turn"), open, motion::FAST), P.muted);
                    if new {
                        ui::badge(ui, t.tx("Novo", "New"), P.warn);
                    }
                });
                ui::glyph(ui, s.icon, s.color, 34.0);
                ui.add_space(4.0);
                ui::lines(ui, &s.title, &line);
            });
            hit = r.clicked();
            if open {
                egui::Frame::new().inner_margin(egui::Margin { left: 54, right: 14, top: 4, bottom: 10 }).show(ui, |ui| self.body(ui, cx, g, &s));
            }
        });
        hit
    }

    fn body(&mut self, ui: &mut Ui, cx: &mut Cx, g: &Group, s: &Say) {
        let t = cx.t;
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 5.0;
        let text = |ui: &mut Ui, s: &str| ui.add(Label::new(RichText::new(s).color(P.text)).wrap());
        let head = |ui: &mut Ui, s: &str| ui.label(RichText::new(s).font(theme::semibold(12.0)).color(P.soft));
        text(ui, &s.what);
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            head(ui, t.tx("Causa", "Cause"));
            ui::badge(ui, s.sure.word(t), s.sure.color());
        });
        text(ui, &s.cause);
        ui.add_space(3.0);
        head(ui, t.tx("O que fazer", "What to do"));
        text(ui, s.todo);
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            for go in &s.go {
                let (icon, name) = go.face(t);
                if ui::act(ui, icon, name, true).clicked() {
                    match *go {
                        Go::Page(page, tab) => nav::go_to(cx, page, tab),
                        // its window asks when to restart: nothing happens before that
                        Go::Memory => {
                            let r = std::process::Command::new(win::system32("mdsched.exe")).current_dir(win::system32("")).spawn();
                            self.msg = r.err().map(|e| (false, explain(t, &e.to_string())));
                        }
                    }
                }
            }
            if let Some(f) = &g.last().file && ui::act(ui, "FolderOpen", t.tx("Mostrar o arquivo", "Show the file"), true).clicked() {
                sys::show_in_folder(f);
            }
        });
        if g.last().kind == Kind::Program && g.last().code != 0 && s.go.is_empty() {
            ui::help(ui, t.tx("Se ele fecha sempre, o relatório ajuda quem fez o programa a achar o erro.", "If it always closes, the report helps who made the program to find the error."));
        }
        ui.add_space(2.0);
        let times: Vec<String> = g.0.iter().take(6).map(|c| when(t, c.at)).collect();
        let more = if g.0.len() > times.len() { format!(" +{}", g.0.len() - times.len()) } else { String::new() };
        ui.add(Label::new(RichText::new(times.join("   ") + &more).size(12.0).color(P.muted)).wrap());
        if !s.detail.is_empty() {
            ui.add(Label::new(RichText::new(s.detail.join("   ")).font(theme::mono(11.5)).color(P.muted)).wrap());
        }
    }
}

fn wrong(t: &I18n, e: &str) -> String {
    if e == "timeout" {
        return t.tx("O registro do Windows demorou demais para responder.", "The record of Windows took too long to answer.").into();
    }
    format!("{} {}", t.tx("O registro de eventos do Windows não abriu. O serviço Log de Eventos precisa estar ligado.", "The event log of Windows did not open. The Windows Event Log service must be on."), if e.is_empty() { String::new() } else { format!("({e})") }).trim().into()
}

/// What the PC is, for the report.
fn pc(cx: &Cx) -> Vec<(&'static str, String)> {
    let (t, s) = (cx.t, cx.sensors.snapshot());
    let gpu = s.main_gpu().map_or(String::new(), |g| if g.driver.is_empty() { g.name.clone() } else { format!("{}, driver {}", g.name, g.driver) });
    let ram = if s.ram_total > 0 { t.bytes(s.ram_total as f64) } else { String::new() };
    vec![("Windows", format!("{} ({})", s.os, win::windows_build())), ("CPU", s.cpu_name.clone()), ("GPU", gpu), ("RAM", ram)]
}

fn files(ui: &mut Ui, cx: &mut Cx, f: &Found) {
    let t = cx.t;
    if f.no_dumps {
        ui::notice(ui, P.warn, t.tx("O Windows está configurado para não guardar nenhum arquivo quando dá tela azul. Assim só sobra o código.", "Windows is set to keep no file when there is a blue screen. Then only the code is left."));
        ui.add_space(4.0);
    }
    if f.closed {
        ui::notice(ui, P.muted, t.tx("O Windows só mostra parte destes arquivos a um administrador.", "Windows only shows part of these files to an administrator."));
        ui.add_space(4.0);
    }
    if f.dumps.is_empty() {
        ui::empty(ui, "FileText", t.tx("Nenhum arquivo de erro", "No crash file"), t.tx("O Windows guarda um arquivo quando dá tela azul. Ele serve para quem entende achar o culpado.", "Windows keeps a file when there is a blue screen. With it, someone who knows can find the culprit."), |_| {});
        return;
    }
    let total: u64 = f.dumps.iter().map(|d| d.size).sum();
    ui.horizontal(|ui| {
        ui::at_right(ui, |ui| {
            if ui::act(ui, "Eraser", t.tx("Apagar na Limpeza", "Delete in Cleaner"), true).clicked() {
                nav::go_to(cx, "cleaner", "files");
            }
        });
        let line = format!("{} {}. {}", many(f.dumps.len(), t.tx("1 arquivo,", "1 file,"), t.tx("{n} arquivos,", "{n} files,")), t.bytes(total as f64), t.tx("Guarde enquanto procura a causa; depois pode apagar.", "Keep them while you look for the cause; then they can go."));
        ui.add(Label::new(RichText::new(line).size(12.5).color(P.muted)).truncate());
    });
    ui.add_space(4.0);
    pieces::group(ui, |ui| f.dumps.iter().for_each(|d| file(ui, t, d)));
}
fn file(ui: &mut Ui, t: &I18n, d: &Dump) {
    let name = d.path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let what = match (d.head, d.live) {
        (Some(h), _) => format!("0x{:X}{}", h.code, words::stop(h.code).map_or(String::new(), |s| format!(" {}", s.name))),
        (_, true) => t.tx("De um driver que travou por um momento", "Of a driver that hung for a moment").into(),
        _ if name.eq_ignore_ascii_case("MEMORY.DMP") => t.tx("A memória inteira do Windows na última tela azul", "All the memory of Windows at the last blue screen").into(),
        _ => t.tx("De uma tela azul", "Of a blue screen").into(),
    };
    let line = format!("{what} · {} · {}", t.bytes(d.size as f64), when(t, d.head.map_or(d.at, |h| h.at)));
    let r = ui::row(ui, &d.path, &format!("{name}. {line}"), false, 50.0, |ui| {
        ui::at_right(ui, |ui| ui::icon(ui, "FolderOpen", 16.0, P.muted));
        ui::glyph(ui, if d.live { "Bug" } else { "Shatter" }, P.soft, 32.0);
        ui.add_space(4.0);
        ui::lines(ui, &name, &line);
    });
    if r.on_hover_text(t.tx("Mostrar na pasta", "Show in its folder")).clicked() {
        sys::show_in_folder(&d.path);
    }
}
