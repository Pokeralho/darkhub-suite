//! The windows that copying and deleting need, with the face of DarkHub: two with the same name, how far it is, what could not
//! be done, and closing in the middle.
use crate::app::{App, Did, named};
use crate::shell::Do;
use crate::task::{Answer, Ask, Clash, Now, Talk, What};
use dh_core::theme::{self, P};
use dh_core::ui::{self, text_in};
use dh_core::{i18n::I18n, motion};
use eframe::egui::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

/// What could not be done.
pub struct Failed {
    pub list: Vec<(PathBuf, String)>,
    pub again: Option<Do>,
    pub did: Did,
}
/// Quick things do not show how far they are.
const SOON: f64 = 0.7;
/// Whether it takes long enough to be told about.
pub fn long(t: &Talk) -> bool {
    t.now().began.is_some_and(|b| b.elapsed().as_secs_f64() > SOON)
}
/// `12 s`, `3 min`, `1 h 20 min`.
fn span(secs: f64) -> String {
    let s = secs.ceil() as u64;
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s.div_ceil(60)),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}
fn title(t: &I18n, n: &Now) -> String {
    let what = match n.what {
        What::Copy => t.tx("Copiando", "Copying"),
        What::Move => t.tx("Movendo", "Moving"),
        What::Bin => t.tx("Mandando para a Lixeira", "Moving to the Recycle Bin"),
        What::Delete => t.tx("Apagando", "Deleting"),
        What::Undo => t.tx("Desfazendo", "Undoing"),
        What::Other => t.tx("Trabalhando", "Working"),
    };
    match &n.to {
        Some(d) => format!("{what} {} {}", t.tx("para", "to"), named(d)),
        None => what.into(),
    }
}
/// `1,2 GB de 3 GB · 240 MB/s · faltam 12 s`
fn far(t: &I18n, n: &Now, held: bool) -> String {
    let mut l = vec![];
    if n.size.1 > 0 {
        l.push(format!("{} {} {}", t.bytes(n.size.0.min(n.size.1) as f64), t.tx("de", "of"), t.bytes(n.size.1 as f64)));
    } else if n.items.1 > 0 {
        l.push(format!("{} {} {}", n.items.0.min(n.items.1), t.tx("de", "of"), n.items.1));
    }
    if held {
        l.push(t.tx("em pausa", "paused").into());
    } else {
        if n.speed > 1.0 {
            l.push(format!("{}/s", t.bytes(n.speed)));
        }
        if let Some(s) = n.left() {
            l.push(t.tx("faltam {}", "{} left").replace("{}", &span(s)));
        }
    }
    if l.is_empty() { t.tx("Preparando…", "Getting ready…").into() } else { l.join(" · ") }
}

impl App {
    /// One of these is open, and the keyboard is for it.
    pub fn telling(&self) -> bool {
        self.leave || self.failed.is_some() || self.tasks.iter().any(|t| t.asked().is_some())
    }
    pub fn tell(&mut self, ctx: &Context, sheet: Rect) {
        self.cards(ctx, sheet);
        if self.leave {
            self.leaving_view(ctx);
        } else if let Some((talk, c)) = self.tasks.iter().find_map(|t| Some((t.clone(), t.asked()?))) {
            match c {
                Ask::Clash(c) => self.clash(ctx, &talk, &c),
                Ask::Admin(p, n) => self.admin(ctx, &talk, &p, n),
            }
        } else {
            self.failed_view(ctx);
        }
    }

    fn clash(&mut self, ctx: &Context, talk: &Arc<Talk>, c: &Clash) {
        let t = &self.t;
        let title = if c.there.dir { t.tx("Já existe uma pasta com este nome", "There is already a folder with this name") } else { t.tx("Já existe um arquivo com este nome", "There is already a file with this name") }.to_owned();
        let place = format!("{} {}", t.tx("Em", "In"), c.there.path.parent().map(named).unwrap_or_default());
        let (newer, bigger, equal) = (t.tx("mais novo", "newer").to_owned(), t.tx("maior", "larger").to_owned(), t.tx("Os dois têm o mesmo tamanho e a mesma data.", "Both have the same size and date.").to_owned());
        let words = [t.tx("O que está chegando", "The one that comes").to_owned(), t.tx("O que já está lá", "The one that is there").to_owned()];
        let m = ui::modal(ctx, Id::unique("clash")).show(ctx, |ui| {
            ui.set_width(520.0);
            ui::section(ui, &title);
            ui.add(Label::new(RichText::new(&c.from.name).font(theme::medium(13.0)).color(P.strong)).truncate());
            ui::help(ui, &place);
            ui.add_space(8.0);
            let (r, _) = ui.allocate_exact_size(vec2(520.0, 92.0), Sense::hover());
            let half = (r.width() - 10.0) / 2.0;
            for (n, (e, o)) in [(&c.from, &c.there), (&c.there, &c.from)].into_iter().enumerate() {
                let r = Rect::from_min_size(r.min + vec2(n as f32 * (half + 10.0), 0.0), vec2(half, r.height()));
                ui.painter().rect(r, 12.0, P.card, Stroke::new(1.0, P.line), StrokeKind::Inside);
                self.face(ui, e, Rect::from_center_size(pos2(r.left() + 40.0, r.center().y), Vec2::splat(52.0)), 96, 0.0, 30.0);
                let (x, wide) = (r.left() + 76.0, r.width() - 86.0);
                let put = |ui: &Ui, s: &str, f: FontId, c: Color32, y: f32| {
                    let g = text_in(ui, s, f, c, wide, 1);
                    ui.painter().galley(pos2(x, r.top() + y), g, c);
                };
                put(ui, &words[n], theme::medium(12.5), P.strong, 14.0);
                let good = |b: bool| if b { P.corona } else { P.soft };
                let size = if e.dir { self.t.tx("Pasta", "Folder").into() } else { self.t.bytes(e.size as f64) };
                let big = !e.dir && !o.dir && e.size > o.size;
                put(ui, &if big { format!("{size}, {bigger}") } else { size }, FontId::proportional(12.0), good(big), 38.0);
                // two seconds: what a FAT disk can tell apart
                let new = e.time > o.time + 20_000_000;
                let when = e.when(&self.t);
                put(ui, &if new { format!("{when}, {newer}") } else { when }, FontId::proportional(12.0), good(new), 58.0);
            }
            if !c.from.dir && c.from.size == c.there.size && c.from.time.abs_diff(c.there.time) <= 20_000_000 {
                ui.add_space(4.0);
                ui::help(ui, &equal);
            }
            ui.add_space(8.0);
            if c.left > 1 {
                let s = if c.left == 2 { self.t.tx("Fazer o mesmo com o outro", "Do the same with the other one").into() } else { format!("{} {}", self.t.tx("Fazer o mesmo com os outros", "Do the same with the other"), c.left - 1) };
                ui::check(ui, &mut self.every, s);
                ui.add_space(6.0);
            }
            let t = &self.t;
            ui.horizontal(|ui| {
                let mut a = None;
                if c.same && ui::danger(ui, t.tx("Substituir", "Replace"), true).clicked() {
                    a = Some(Answer::Replace);
                }
                if ui::button(ui, t.tx("Manter os dois", "Keep both"), true).clicked() {
                    a = Some(Answer::Both);
                }
                if ui::button(ui, t.tx("Pular", "Skip"), true).clicked() {
                    a = Some(Answer::Skip);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked() {
                        a = Some(Answer::Cancel);
                    }
                });
                a
            }).inner
        });
        // a click beside it is not an answer about the files of somebody
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        if let Some(a) = m.inner.or(esc.then_some(Answer::Cancel)) {
            let all = std::mem::take(&mut self.every) && c.left > 1;
            talk.answer(a, all);
            ctx.request_repaint();
        }
    }

    fn admin(&self, ctx: &Context, talk: &Talk, first: &Path, n: usize) {
        let t = &self.t;
        let m = ui::modal(ctx, Id::unique("admin")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui::section(ui, t.tx("Precisa de administrador", "It needs an administrator"));
            ui.add(Label::new(RichText::new(if n > 1 { format!("{} +{}", named(first), n - 1) } else { named(first) }).font(theme::medium(13.0)).color(P.strong)).truncate());
            ui::help(ui, t.tx("Esta pasta é protegida. O Windows vai pedir a sua confirmação.", "This folder is protected. Windows will ask you to confirm."));
            ui.add_space(8.0);
            ui.horizontal(|ui| (ui::button(ui, t.tx("Continuar", "Go on"), true).clicked(), ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked())).inner
        });
        let (yes, no) = m.inner;
        if yes || no || ctx.input(|i| i.key_pressed(Key::Escape)) {
            talk.answer(if yes { Answer::Replace } else { Answer::Cancel }, false);
            ctx.request_repaint();
        }
    }

    /// How far each one is, over the corner of the list. The rest of the window goes on working.
    fn cards(&mut self, ctx: &Context, sheet: Rect) {
        let l: Vec<Arc<Talk>> = self.tasks.iter().filter(|t| long(t) && t.asked().is_none()).take(3).cloned().collect();
        let k = motion::on(ctx, Id::unique("cards"), !l.is_empty(), motion::BASE);
        if l.is_empty() {
            return;
        }
        let more = self.tasks.len().saturating_sub(3);
        let wide = 330.0f32.min(sheet.width() - 24.0);
        Area::new(Id::unique("cards-area")).order(Order::Foreground).pivot(Align2::RIGHT_BOTTOM).fixed_pos(sheet.right_bottom() - vec2(12.0, 12.0 - 10.0 * (1.0 - k))).show(ctx, |ui| {
            ui.multiply_opacity(k);
            for talk in &l {
                let (n, held) = (talk.now(), talk.hold.load(Relaxed));
                Frame::new().fill(P.raised).stroke(Stroke::new(1.0, P.line_strong)).corner_radius(12).inner_margin(Margin::symmetric(14, 12)).show(ui, |ui| {
                    ui.set_width(wide - 28.0);
                    ui.add(Label::new(RichText::new(title(&self.t, &n)).font(theme::medium(13.0)).color(P.strong)).truncate());
                    ui.add(Label::new(RichText::new(if n.item.is_empty() { " " } else { &n.item }).size(12.0).color(P.muted)).truncate());
                    ui.add_space(4.0);
                    ui::bar(ui, n.part, if held { P.warn } else { P.corona }, wide - 28.0);
                    ui.add_space(4.0);
                    ui.add(Label::new(RichText::new(far(&self.t, &n, held)).size(12.0).color(P.text)).truncate());
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui::small(ui, if held { self.t.tx("Continuar", "Go on") } else { self.t.tx("Pausar", "Pause") }).clicked() {
                            talk.hold.store(!held, Relaxed);
                        }
                        let off = talk.stopped();
                        if ui::small(ui, if off { self.t.tx("Parando…", "Stopping…") } else { self.t.tx("Parar", "Stop") }).clicked() {
                            talk.stop.store(true, Relaxed);
                        }
                    });
                });
            }
            if more > 0 {
                ui::help(ui, &format!("+{more}"));
            }
        });
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }

    fn failed_view(&mut self, ctx: &Context) {
        let Some(f) = &self.failed else { return };
        let (t, n) = (&self.t, f.list.len());
        let q = if n == 1 { t.tx("Não deu certo com 1 item", "1 item could not be done").to_owned() } else { format!("{} {n} {}", t.tx("Não deu certo com", "Could not be done:"), t.tx("itens", "items")) };
        let m = ui::modal(ctx, Id::unique("failed")).show(ctx, |ui| {
            ui.set_width(460.0);
            ui::section(ui, &q);
            ui::help(ui, if n == 1 { t.tx("Ele ficou como estava:", "It stayed as it was:") } else { t.tx("Eles ficaram como estavam:", "They stayed as they were:") });
            ui.add_space(6.0);
            ScrollArea::vertical().max_height(230.0).show(ui, |ui| {
                ui.set_width(460.0);
                for (p, why) in f.list.iter().take(200) {
                    ui.add(Label::new(RichText::new(named(p)).font(theme::medium(12.5)).color(P.strong)).truncate()).on_hover_text(p.display().to_string());
                    if !why.is_empty() {
                        ui.add(Label::new(RichText::new(why).size(12.0).color(P.soft)).wrap());
                    }
                    ui.add_space(6.0);
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| (f.again.is_some() && ui::button(ui, t.tx("Tentar de novo", "Try again"), true).clicked(), ui::button(ui, t.tx("Fechar", "Close"), true).clicked())).inner
        });
        let (again, no) = m.inner;
        if again && let Some(Failed { again: Some(what), did, .. }) = self.failed.take() {
            self.work(what, did);
        } else if no || m.should_close() {
            self.failed = None;
        }
    }

    fn leaving_view(&mut self, ctx: &Context) {
        let t = &self.t;
        let m = ui::modal(ctx, Id::unique("leave")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui::section(ui, t.tx("Ainda não terminou", "It has not finished yet"));
            ui.label(t.tx("Há arquivos sendo copiados, movidos ou apagados agora.", "Files are being copied, moved or deleted right now."));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let end = ui::button(ui, t.tx("Fechar quando terminar", "Close when it ends"), true).clicked();
                let stop = ui::danger(ui, t.tx("Parar e fechar", "Stop and close"), true).clicked();
                (end, stop, ui::button(ui, t.tx("Voltar", "Go back"), true).clicked())
            }).inner
        });
        let (end, stop, back) = m.inner;
        if end || stop {
            self.leave = false;
            self.go_away(stop);
        } else if back || m.should_close() {
            (self.leave, self.leaving) = (false, false);
        } else if self.busy == 0 {
            self.go_away(true); // it ended while it was being asked
        }
    }
}
