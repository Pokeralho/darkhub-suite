//! What is drawn.
use crate::app::{Act, App, Rename, loaned, named};
use crate::disk::{self, By, Entry, Kind, View};
use crate::loose;
use crate::pack::{self, To, Work};
use crate::shell;
use dh_core::theme::{self, P};
use dh_core::ui::{self, icon_at, text_in};
use dh_core::{eclipse, kit, motion};
use eframe::egui::*;
use std::path::{Path, PathBuf};

const SIDE: f32 = 208.0;
const LOOK: f32 = 276.0;
const ROW: f32 = 34.0;
const HEAD: f32 = 30.0;
/// The line over each group.
const PART: f32 = 36.0;
/// How much one of them takes, in the views where many are side by side.
fn cell_of(v: View) -> Option<Vec2> {
    match v {
        View::Huge => Some(vec2(268.0, 292.0)),
        View::Large => Some(vec2(180.0, 192.0)),
        View::Medium => Some(vec2(124.0, 132.0)),
        View::List => Some(vec2(250.0, 32.0)),
        View::Tiles => Some(vec2(280.0, 66.0)),
        View::Details => None,
    }
}
fn icons(v: View) -> bool {
    matches!(v, View::Huge | View::Large | View::Medium)
}

/// Where each file is, from the top of the list.
#[derive(Clone)]
pub struct Lay {
    cols: usize,
    step: Vec2,
    count: usize,
    /// The first of each group, and where it is. Never empty.
    tops: Vec<(usize, f32)>,
    high: f32,
}
impl Default for Lay {
    fn default() -> Self {
        Self::new(1, vec2(100.0, ROW), 0, &[])
    }
}
impl Lay {
    fn new(cols: usize, step: Vec2, count: usize, parts: &[(u8, usize)]) -> Self {
        let (mut y, mut tops) = (6.0, vec![]);
        let firsts: Vec<usize> = if parts.is_empty() { vec![0] } else { parts.iter().map(|p| p.1).collect() };
        for (k, first) in firsts.iter().enumerate() {
            if !parts.is_empty() {
                y += PART;
            }
            tops.push((*first, y));
            y += (firsts.get(k + 1).copied().unwrap_or(count) - first).div_ceil(cols) as f32 * step.y;
        }
        Self { cols, step, count, tops, high: y + 8.0 }
    }
    fn part(&self, n: usize) -> usize {
        self.tops.partition_point(|t| t.0 <= n).max(1) - 1
    }
    /// From here to there, the ones of a group.
    fn ends(&self, k: usize) -> (usize, usize) {
        (self.tops[k].0, self.tops.get(k + 1).map_or(self.count, |t| t.0))
    }
    fn spot(&self, n: usize) -> Rect {
        let (first, y) = self.tops[self.part(n)];
        let k = n - first;
        Rect::from_min_size(pos2(10.0 + (k % self.cols) as f32 * self.step.x, y + (k / self.cols) as f32 * self.step.y), self.step)
    }
    /// The ones between two heights.
    fn seen(&self, top: f32, bottom: f32) -> Vec<std::ops::Range<usize>> {
        (0..self.tops.len()).filter_map(|k| {
            let ((a, b), y) = (self.ends(k), self.tops[k].1);
            let line = |at: f32| ((at - y) / self.step.y).max(0.0);
            let r = (a + line(top) as usize * self.cols).min(b)..(a + line(bottom).ceil() as usize * self.cols).min(b);
            (!r.is_empty()).then_some(r)
        }).collect()
    }
    /// The one right over or under, also in another group.
    fn beside(&self, n: usize, down: bool) -> usize {
        let k = self.part(n);
        let (a, b) = self.ends(k);
        let (at, col, line, last) = (n - a, (n - a) % self.cols, (n - a) / self.cols, (b - a).max(1) - 1);
        if down {
            if at + self.cols <= last {
                return n + self.cols;
            } else if line < last / self.cols {
                return a + last;
            } else if k + 1 < self.tops.len() {
                let (a, b) = self.ends(k + 1);
                return (a + col).min(b - 1);
            }
        } else if at >= self.cols {
            return n - self.cols;
        } else if k > 0 {
            let (a, b) = self.ends(k - 1);
            return (a + (b - a - 1) / self.cols * self.cols + col).min(b - 1);
        }
        n
    }
}

/// It can be clicked and taken, and is not a stop of the Tab key: the arrows go through a list.
const HOLD: Sense = Sense::CLICK.union(Sense::DRAG);

#[derive(Default)]
pub struct Show {
    /// Where the list was drawn, and how many are on a line and on the screen: what the arrows count.
    list: Option<Rect>,
    lay: Lay,
    page: usize,
    /// The folder that came in, and when.
    came: (Option<PathBuf>, u64),
    /// The first tab in sight.
    first: usize,
    /// The name being written was on the screen.
    named: bool,
    /// How far the wheel went with Ctrl held.
    zoom: f32,
    /// The next one to get a name.
    pub then: Option<Rename>,
}

fn child(ui: &mut Ui, id: &str, r: Rect, l: Layout) -> Ui {
    ui.new_child(UiBuilder::new().id_salt(id).max_rect(r).layout(l))
}
/// Cut at the right, one line.
fn say(ui: &Ui, s: &str, f: FontId, c: Color32, at: Pos2, wide: f32) -> Rect {
    let g = text_in(ui, s, f, c, wide.max(1.0), 1);
    let r = Rect::from_min_size(pos2(at.x, at.y - g.size().y / 2.0), g.size());
    ui.painter().galley(r.min, g, c);
    r
}

/// A name that does not fit loses its middle: its end is what tells a picture from a program.
fn say_name(ui: &Ui, name: &str, f: FontId, c: Color32, at: Pos2, wide: f32) -> Rect {
    let whole = text_in(ui, name, f.clone(), c, f32::INFINITY, 1);
    let (a, end) = disk::split(name);
    if whole.size().x <= wide || end.is_empty() || end.chars().count() > 12 {
        return say(ui, name, f, c, at, wide);
    }
    let e = text_in(ui, end, f.clone(), c, f32::INFINITY, 1);
    let r = say(ui, a, f, c, at, wide - e.size().x);
    let to = pos2(r.right(), at.y - e.size().y / 2.0);
    let r = r.union(Rect::from_min_size(to, e.size()));
    ui.painter().galley(to, e, c);
    r
}

impl App {
    /// The keyboard, when nobody is writing.
    pub fn keys(&mut self, ctx: &Context, paste: bool) -> Vec<Act> {
        let mut a = vec![];
        if self.doomed.is_some() || self.risky.is_some() || self.word.is_some() || self.telling() || Popup::is_any_open(ctx) {
            return a;
        }
        // held a little longer, Ctrl+Z would take back all that was done today, and Ctrl+W close the window
        let writing = ctx.memory(|m| m.focused()).is_some();
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Key { key: k, repeat: true, modifiers, .. } if modifiers.command && matches!(k, Key::N | Key::T | Key::W | Key::H | Key::P) || !writing && matches!(k, Key::Z | Key::D | Key::Delete | Key::Enter | Key::F2 | Key::Backspace))));
        let key = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        let (c, cs, alt, no) = (Modifiers::CTRL, Modifiers::CTRL | Modifiers::SHIFT, Modifiers::ALT, Modifiers::NONE);
        for (m, k, act) in [
            (cs, Key::Tab, Act::Pick((self.now + self.tabs.len() - 1) % self.tabs.len())), (c, Key::Tab, Act::Pick((self.now + 1) % self.tabs.len())),
            (cs, Key::N, Act::Folder), (cs, Key::T, Act::Reopen), (c, Key::T, Act::Tab(None)), (c, Key::W, Act::Close(self.now)), (c, Key::L, Act::Address), (alt, Key::D, Act::Address), (no, Key::F4, Act::Address), (c, Key::F, Act::Find), (c, Key::E, Act::Find), (no, Key::F3, Act::Find),
            (alt, Key::ArrowLeft, Act::Back), (alt, Key::ArrowRight, Act::Next), (alt, Key::ArrowUp, Act::Up), (alt, Key::Enter, Act::Props(None)), (no, Key::F5, Act::Reload), (c, Key::R, Act::Reload),
            (c, Key::H, Act::Hidden), (c, Key::Num1, Act::View(View::Details)), (c, Key::Num2, Act::View(View::Medium)), (c, Key::P, Act::Preview),
        ] {
            if key(m, k) {
                a.push(act);
            }
        }
        for (b, act) in [(PointerButton::Extra1, Act::Back), (PointerButton::Extra2, Act::Next)] {
            if ctx.input(|i| i.pointer.button_pressed(b)) {
                a.push(act);
            }
        }
        if ctx.memory(|m| m.focused()).is_some() || self.rename.is_some() || self.address.is_some() || self.here().dir.is_none() {
            return a;
        }
        let (cut, copy) = ctx.input(|i| (i.events.iter().any(|e| matches!(e, Event::Cut)), i.events.iter().any(|e| matches!(e, Event::Copy))));
        // Shift+Delete is also "cut" to who writes; here it deletes for good
        let shift = ctx.input(|i| i.modifiers.shift);
        a.extend([(cut && shift, Act::Delete), (cut && !shift, Act::Cut), (copy, Act::Copy), (paste, Act::Paste)].into_iter().filter(|x| x.0).map(|x| x.1));
        for (m, k, act) in [
            (cs, Key::C, Act::Path), (c, Key::D, Act::Bin), (c, Key::A, Act::All), (c, Key::Z, Act::Undo), (no, Key::Enter, Act::Open), (Modifiers::SHIFT, Key::Delete, Act::Delete), (no, Key::Delete, Act::Bin), (no, Key::F2, Act::Rename), (no, Key::Backspace, Act::Back),
        ] {
            if key(m, k) {
                a.push(act);
            }
        }
        if key(no, Key::Escape) && self.drag.take().is_none() {
            if self.here().find.is_empty() { self.tab().none() } else {
                self.tab().find.clear();
                self.sifted();
            }
        }
        // the arrows: alone they choose, with Shift they extend
        let (cols, page) = (self.show.lay.cols.max(1) as isize, self.show.page.max(1) as isize);
        let lay = self.show.lay.clone();
        // with Ctrl the cursor walks alone, and the space bar takes or leaves the one it is on
        for (k, by) in [(Key::ArrowDown, cols), (Key::ArrowUp, -cols), (Key::ArrowRight, 1), (Key::ArrowLeft, -1)] {
            if (cols > 1 || !matches!(k, Key::ArrowLeft | Key::ArrowRight)) && !shift && key(c, k) {
                let t = self.tab();
                if let Some(last) = t.shown.len().checked_sub(1) {
                    t.cursor = Some(t.cursor.map_or(0, |c| (c as isize + by).clamp(0, last as isize) as usize));
                    t.follow = true;
                }
            }
        }
        if key(c, Key::Space) && let Some(n) = self.here().cursor {
            self.tab().toggle(n);
        }
        let steps = [(Key::ArrowDown, cols), (Key::ArrowUp, -cols), (Key::ArrowRight, 1), (Key::ArrowLeft, -1), (Key::PageDown, page * cols), (Key::PageUp, -page * cols), (Key::Home, isize::MIN / 4), (Key::End, isize::MAX / 4)];
        for (k, by) in steps {
            for (m, far) in [(Modifiers::SHIFT, true), (no, false)] {
                if (cols > 1 || !matches!(k, Key::ArrowLeft | Key::ArrowRight)) && key(m, k) {
                    let t = self.tab();
                    let last = t.shown.len() as isize - 1;
                    if last >= 0 {
                        let line = matches!(k, Key::ArrowDown | Key::ArrowUp) && lay.count == t.shown.len();
                        // where the last one was deleted, or left with Ctrl: the arrow begins on it
                        let begin = t.cursor.filter(|c| !far && matches!(k, Key::ArrowDown | Key::ArrowUp | Key::ArrowLeft | Key::ArrowRight) && *c <= last as usize && t.chosen().next().is_none());
                        let n = begin.unwrap_or_else(|| t.cursor.map_or(if by > 0 || k == Key::Home { 0 } else { last as usize }, |c| if line && c < lay.count { lay.beside(c, by > 0) } else { (c as isize + by).clamp(0, last) as usize }));
                        if far { t.range(n) } else { t.choose(n) }
                        t.follow = true;
                    }
                }
            }
        }
        // the first letters of a name
        let text: String = ctx.input(|i| i.events.iter().filter_map(|e| if let Event::Text(s) = e { Some(s.as_str()) } else { None }).collect());
        if !text.trim().is_empty() || !text.is_empty() && !self.typed.0.is_empty() {
            let now = ctx.input(|i| i.time);
            let same = now - self.typed.1 < 0.9;
            self.typed = (if same { format!("{}{}", self.typed.0, dh_core::nav::plain(&text)) } else { dh_core::nav::plain(&text) }, now);
            let what = self.typed.0.clone();
            let t = self.tab();
            // the same letter again: the next one with it
            let again = what.chars().all(|c| Some(c) == what.chars().next());
            let (from, what) = (t.cursor.map_or(0, |c| c + usize::from(again)), if again { what.chars().take(1).collect() } else { what });
            let n = t.shown.len();
            if let Some(k) = (0..n).map(|k| (from + k) % n).find(|k| t.at(*k).is_some_and(|e| dh_core::nav::plain(&e.name).starts_with(&what))) {
                t.choose(k);
                t.follow = true;
            }
        }
        a
    }

    pub fn draw(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        // where what is over the window would go, by where things were the last time
        let ctx = ui.ctx().clone();
        let guest = self.guests.lock().unwrap_or_else(|e| e.into_inner()).at.map(|[x, y]| pos2(x as f32, y as f32) / ctx.pixels_per_point());
        let mouse = guest.or_else(|| self.drag.as_ref().and_then(|_| ctx.input(|i| i.pointer.latest_pos())));
        self.over = mouse.and_then(|p| self.drops.iter().rev().find(|d| d.0.contains(p)).map(|d| d.1.clone()));
        self.drops.clear();

        let all = ui.max_rect();
        ui.painter().rect_filled(all, 0.0, P.bg);
        let (top, rest) = all.split_top_bottom_at_y(all.top() + 40.0);
        let (bar, rest) = rest.split_top_bottom_at_y(rest.top() + 46.0);
        let (body, foot) = rest.split_top_bottom_at_y(rest.bottom() - 30.0);
        let (side, main) = body.split_left_right_at_x(body.left() + SIDE);
        let wide = self.prefs.preview && self.here().dir.is_some() && main.width() > 640.0;
        let (list, look) = if wide { main.split_left_right_at_x(main.right() - LOOK) } else { (main, Rect::NOTHING) };
        self.head(&mut child(ui, "title", top, Layout::left_to_right(Align::Center)), acts);
        self.bar(&mut child(ui, "bar", bar, Layout::left_to_right(Align::Center)), acts);
        self.side(&mut child(ui, "side", side.shrink2(vec2(8.0, 0.0)), Layout::top_down(Align::Min)), acts);
        let sheet = Rect::from_min_max(list.min, pos2(if wide { list.right() - 6.0 } else { list.right() - 10.0 }, list.bottom()));
        ui.painter().rect(sheet, 12.0, P.panel, Stroke::new(1.0, P.line), StrokeKind::Inside);
        let mut c = child(ui, "main", sheet.shrink(1.0), Layout::top_down(Align::Min));
        c.shrink_clip_rect(sheet.shrink(1.0));
        self.show.named = false;
        if self.here().dir.is_none() { self.home(&mut c, acts) } else { self.folder_view(&mut c, acts) }
        self.left_name();
        if let Some(x) = self.show.then.take() {
            self.rename = Some(x);
            ctx.request_repaint();
        }
        if wide {
            let r = Rect::from_min_max(look.min, pos2(look.right() - 10.0, look.bottom()));
            ui.painter().rect(r, 12.0, P.panel, Stroke::new(1.0, P.line), StrokeKind::Inside);
            self.look_view(&mut child(ui, "look", r.shrink(16.0), Layout::top_down(Align::Min)), acts);
        }
        self.foot(&mut child(ui, "foot", foot.shrink2(vec2(16.0, 0.0)), Layout::left_to_right(Align::Center)), acts);
        self.toast(ui, sheet, acts);
        if let Some(l) = &self.doomed {
            let what = if l.len() == 1 { named(&l[0]) } else { format!("{} {}", l.len(), self.t.tx("itens", "items")) };
            let q = format!("{} {what}?", self.t.tx("Apagar de vez", "Delete for good"));
            if let Some(yes) = ui::confirm(&ctx, &self.t, "doomed", &q, if shell::binless(&l[0]) { self.t.tx("Este disco não tem Lixeira: não dá para desfazer.", "This disk has no Recycle Bin: it cannot be undone.") } else { self.t.tx("Não passa pela Lixeira e não dá para desfazer.", "It does not go to the Recycle Bin and cannot be undone.") }, self.t.tx("Apagar", "Delete")) {
                let l = self.doomed.take().unwrap_or_default();
                if yes {
                    self.work(shell::Do::Delete(l), crate::app::Did::Quiet);
                    self.tab().none();
                }
            }
        }
        if let Some(l) = &self.risky {
            let q = self.t.tx("Abrir um programa disfarçado?", "Open a disguised program?");
            let bad = l.iter().find(|p| disk::trick(&named(p))).map(|p| named(p)).unwrap_or_default();
            let text = format!("{bad}\n\n{}", self.t.tx("O nome parece de outro tipo de arquivo, mas ele roda no seu PC como programa. É assim que muitos vírus chegam. Abra só se você sabe de onde veio.", "The name looks like another kind of file, but it runs on your PC as a program. Many viruses come this way. Open it only if you know where it came from."));
            if let Some(yes) = ui::confirm(&ctx, &self.t, "risky", q, &text, self.t.tx("Abrir mesmo assim", "Open anyway")) {
                let l = self.risky.take().unwrap_or_default();
                if yes {
                    self.open(l, true);
                }
            }
        }
        self.word_view(&ctx);
        if self.doomed.is_none() && self.risky.is_none() && self.word.is_none() {
            self.tell(&ctx, main);
        }
        eclipse::resize_border(ui);
    }
    /// A name being written that went out of sight with the wheel is taken as it is, and one whose file is gone is forgotten:
    /// the keyboard waits for nobody.
    fn left_name(&mut self) {
        let Some(x) = self.rename.as_ref().filter(|_| !self.show.named) else { return };
        // it may be in the tab that was here a moment ago
        let there = self.tabs.iter().any(|t| t.list().iter().any(|e| e.path == x.path));
        if x.first && (there || self.here().loading) {
            return;
        }
        if there { self.end_name() } else { self.rename = None }
    }
    fn word_view(&mut self, ctx: &Context) {
        let Some(w) = &mut self.word else { return };
        let t = &self.t;
        let new = matches!(w.what, Work::In(..));
        let (name, look) = (named(&w.what.about()), matches!(w.what, Work::Look(_)));
        let m = ui::modal(ctx, Id::unique("word")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui::section(ui, if new { t.tx("Senha para o compactado", "Password for the archive") } else { t.tx("Este compactado tem senha", "This archive has a password") });
            ui.add(Label::new(RichText::new(name).color(P.soft)).truncate());
            ui.add_space(6.0);
            let r = ui.add(TextEdit::singleline(&mut w.text).password(true).hint_text(t.tx("Senha", "Password")).desired_width(f32::INFINITY).margin(vec2(10.0, 7.0)));
            if std::mem::take(&mut w.first) {
                r.request_focus();
            }
            if w.wrong && w.text.is_empty() {
                ui.label(RichText::new(t.tx("Senha errada. Tente de novo.", "Wrong password. Try again.")).color(P.bad));
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ok = ui::act(ui, if new { "FileArchive" } else { "FolderOpen" }, if new { t.tx("Compactar", "Compress") } else if look { t.tx("Abrir", "Open") } else { t.tx("Extrair", "Extract") }, !w.text.is_empty()).clicked();
                ((ok || enter) && !w.text.is_empty(), ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked())
            }).inner
        });
        let (yes, no) = m.inner;
        if yes && let Some(w) = self.word.take() {
            self.pack(vec![w.what], Some(w.text));
        } else if no || m.should_close() {
            self.word = None;
        }
        if self.word.is_none() {
            self.word = self.words.pop();
        }
    }

    /// The tabs, on the bar that moves the window.
    fn head(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let bar = ui.max_rect();
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        let r = ui.interact(bar, ui.scope_id().with("drag"), HOLD);
        if r.drag_started() {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
        if r.double_clicked() {
            ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
        }
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.add_space(16.0);
        ui::icon(ui, "DarkHubMark", 17.0, P.corona);
        ui.add_space(8.0);
        let room = bar.right() - 46.0 * 3.0 - 44.0 - ui.cursor().left();
        // more than there is room for: the ones near this one, and how many there are
        let all = self.tabs.len();
        let fit = if all as f32 * 50.0 > room { (((room - 34.0) / 50.0) as usize).clamp(1, all) } else { all };
        let first = self.show.first.clamp((self.now + 1).saturating_sub(fit), self.now).min(all - fit);
        self.show.first = first;
        let wide = ((room / fit as f32) - 4.0).clamp(46.0, 190.0).min(if fit < all { 46.0 } else { 190.0 });
        let (from, mut swap) = (ui.cursor().left(), None);
        for n in first..first + fit {
            let (r, _) = ui.allocate_exact_size(vec2(wide, 30.0), Sense::hover());
            let (id, on, name) = (Id::unique(("tab", self.tabs[n].id)), n == self.now, self.tabs[n].name(&self.t));
            let resp = ui.interact(r, id, HOLD);
            resp.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, &name));
            let over = self.tabs[n].dir.as_ref().is_some_and(|d| self.over.as_ref() == Some(d)) && !on;
            let hot = motion::on(ui.ctx(), id.with("hot"), resp.hovered() || over, motion::FAST);
            let lit = motion::on(ui.ctx(), id.with("on"), on, motion::BASE);
            ui.painter().rect(r, 9.0, P.bg.lerp_to_gamma(P.raised, (0.55 * hot).max(lit * 0.8)), Stroke::new(1.0, if over { P.corona } else { P.line_strong.gamma_multiply(lit) }), StrokeKind::Inside);
            let ink = P.muted.lerp_to_gamma(P.strong, lit.max(0.5 * hot));
            icon_at(ui, if self.tabs[n].dir.is_none() { "Home" } else { "Folder" }, pos2(r.left() + 17.0, r.center().y), 14.0, if on { P.corona } else { ink });
            let closes = self.tabs.len() > 1 && (wide > 80.0 || on && wide > 60.0) && (on || resp.contains_pointer());
            if wide > 60.0 {
                say(ui, &name, theme::medium(12.5), ink, pos2(r.left() + 30.0, r.center().y), r.width() - 36.0 - if closes { 20.0 } else { 4.0 });
            }
            if closes {
                let x = ui.interact(Rect::from_center_size(pos2(r.right() - 14.0, r.center().y), Vec2::splat(20.0)), id.with("x"), Sense::CLICK);
                x.widget_info(|| WidgetInfo::labeled(Role::Button, true, self.t.tx("Fechar aba", "Close tab")));
                ui.painter().rect_filled(x.rect, 6.0, P.line_strong.gamma_multiply(if x.hovered() { 0.8 } else { 0.0 }));
                icon_at(ui, "X", x.rect.center(), 11.0, if x.hovered() { P.strong } else { P.muted });
                if x.clicked() {
                    acts.push(Act::Close(n));
                }
            }
            if resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed()) && !on {
                acts.push(Act::Pick(n));
            }
            if resp.middle_clicked() {
                acts.push(Act::Close(n));
            }
            // taken by the mouse, it goes to where the mouse is
            if resp.dragged_by(PointerButton::Primary) && let Some(p) = ui.input(|i| i.pointer.latest_pos()) {
                let to = (((p.x - from) / (wide + 4.0)).max(0.0) as usize).min(fit - 1) + first;
                if to != n {
                    swap = Some((n, to));
                }
            }
            resp.context_menu(|ui| {
                ui.set_width(MENU);
                let t = &self.t;
                line(ui, "Plus", t.tx("Duplicar a aba", "Duplicate the tab"), "", acts, Act::Tab(self.tabs[n].dir.clone()));
                if !self.closed_none() {
                    line(ui, "RotateCcw", t.tx("Reabrir a última fechada", "Reopen the last closed one"), "Ctrl+Shift+T", acts, Act::Reopen);
                }
                ui.separator();
                line(ui, "X", t.tx("Fechar aba", "Close tab"), "Ctrl+W", acts, Act::Close(n));
                if self.tabs.len() > 1 {
                    line(ui, "XSquare", t.tx("Fechar as outras", "Close the others"), "", acts, Act::Others(n));
                }
            });
            if let Some(d) = self.tabs[n].dir.clone() {
                self.drops.push((r, d.clone()));
                resp.on_hover_text(d.display().to_string());
            }
        }
        if let Some((n, to)) = swap {
            let now = self.here_id();
            let t = self.tabs.remove(n);
            self.tabs.insert(to, t);
            self.now = self.tabs.iter().position(|t| Some(t.id) == now).unwrap_or(to);
        }
        if fit < all {
            ui.add_sized([30.0, 20.0], Label::new(RichText::new(all.to_string()).size(11.5).color(P.muted))).on_hover_text(self.t.tx("Abas abertas: Ctrl+Tab passa por todas", "Open tabs: Ctrl+Tab goes through all of them"));
        }
        let new = self.t.tx("Nova aba (Ctrl+T)", "New tab (Ctrl+T)");
        if ui::icon_button(ui, "Plus", new).clicked() {
            acts.push(Act::Tab(None));
        }
        let t = &self.t;
        let size = if max { ("Restore", t.tx("Restaurar", "Restore")) } else { ("Square", t.t("window.maximize")) };
        let mut c = child(ui, "buttons", bar, Layout::right_to_left(Align::Center));
        eclipse::window_buttons(&mut c, bar.height(), &[("X", t.t("window.close"), ViewportCommand::Close), (size.0, size.1, ViewportCommand::Maximized(!max)), ("Minus", t.t("window.minimize"), ViewportCommand::Minimized(true))]);
    }

    /// Back, forward, where this is, and the search.
    fn bar(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let all = ui.max_rect();
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.add_space(10.0);
        let h = self.here();
        for (icon, name, on, a) in [
            ("ArrowLeft", self.t.tx("Voltar", "Back"), !h.back.is_empty(), Act::Back),
            ("ArrowRight", self.t.tx("Avançar", "Forward"), !h.next.is_empty(), Act::Next),
            ("ChevronUp", self.t.tx("Pasta acima", "Folder above"), h.dir.is_some(), Act::Up),
            ("RefreshCw", self.t.tx("Atualizar", "Refresh"), true, Act::Reload),
        ] {
            if ui.add_enabled_ui(on, |ui| {
                ui.multiply_opacity(if on { 1.0 } else { 0.35 });
                ui::icon_button(ui, icon, name)
            }).inner.clicked() {
                acts.push(a);
            }
        }
        let left = all.left() + SIDE;
        let find = (all.width() * 0.22).clamp(150.0, 260.0);
        let right = all.right() - 10.0;
        // the search and the views
        let mut c = child(ui, "right", Rect::from_min_max(pos2(right - find - 156.0, all.top()), pos2(right, all.bottom())), Layout::right_to_left(Align::Center));
        c.spacing_mut().item_spacing.x = 4.0;
        let see = self.prefs.preview;
        if toggle(&mut c, "PanelLeft", self.t.tx("Painel de detalhes (Ctrl+P)", "Details panel (Ctrl+P)"), see) {
            acts.push(Act::Preview);
        }
        let view = self.here().order.view;
        if toggle(&mut c, "LayoutGrid", self.t.tx("Em grade (Ctrl+2)", "As a grid (Ctrl+2)"), icons(view)) {
            acts.push(Act::View(View::Medium));
        }
        if toggle(&mut c, "List", self.t.tx("Em lista (Ctrl+1)", "As a list (Ctrl+1)"), view == View::Details) {
            acts.push(Act::View(View::Details));
        }
        if self.here().dir.is_some() {
            let r = ui::icon_button(&mut c, "Sort", self.t.tx("Organizar esta pasta", "Arrange this folder"));
            Popup::menu(&r).show(|ui| {
                ui.set_width(MENU);
                self.arrange(ui, acts);
            });
        }
        c.add_space(4.0);
        if self.here().dir.is_some() {
            let hint = self.t.tx("Buscar nesta pasta", "Search this folder").to_string();
            let mut s = self.here().find.clone();
            let was = s.clone();
            let r = kit::search(&mut c, &mut s, &hint, find - 44.0);
            if std::mem::take(&mut self.to_find) {
                r.request_focus();
            }
            if s != was {
                self.tab().find = s;
                self.sifted();
            }
            if r.lost_focus() && c.input(|i| i.key_pressed(Key::Enter)) {
                acts.push(Act::Deep);
            } else if r.has_focus() && c.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown)) && !self.here().shown.is_empty() {
                r.surrender_focus();
                self.tab().choose(0);
                self.tab().follow = true;
            } else if r.lost_focus() && c.input(|i| i.key_pressed(Key::Escape)) {
                self.tab().find.clear();
                self.sifted();
            }
        }
        let end = c.min_rect().left() - 10.0;
        self.crumbs(ui, Rect::from_min_max(pos2(left, all.center().y - 17.0), pos2(end, all.center().y + 17.0)), acts);
    }

    fn crumbs(&mut self, ui: &mut Ui, r: Rect, acts: &mut Vec<Act>) {
        let writing = self.address.is_some();
        ui.painter().rect(r, 10.0, P.panel, Stroke::new(1.0, if writing { P.corona } else { P.line }), StrokeKind::Inside);
        if let Some(mut s) = self.address.take() {
            let mut c = child(ui, "address", r.shrink2(vec2(6.0, 2.0)), Layout::left_to_right(Align::Center));
            let id = Id::unique("address");
            let first = !c.memory(|m| m.has_focus(id)) && c.data(|d| d.get_temp::<bool>(id)).is_none();
            let mut o = TextEdit::singleline(&mut s).id(id).frame(Frame::NONE).desired_width(r.width()).font(theme::medium(13.0)).show(&mut c);
            if first {
                o.response.request_focus();
                o.state.cursor.set_char_range(Some(text::CCursorRange::two(text::CCursor::new(0), text::CCursor::new(s.chars().count()))));
                o.state.store(c.ctx(), id);
                c.data_mut(|d| d.insert_temp(id, true));
                self.address = Some(s);
            } else if o.response.lost_focus() {
                c.data_mut(|d| d.remove::<bool>(id));
                if c.input(|i| i.key_pressed(Key::Enter)) {
                    self.visit(s);
                }
            } else {
                self.address = Some(s);
            }
            return;
        }
        let empty = ui.interact(r, Id::unique("crumbs"), Sense::CLICK);
        if empty.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
        if empty.clicked() {
            acts.push(Act::Address);
        }
        let home = self.t.tx("Início", "Home").to_string();
        let mut l: Vec<(String, Option<PathBuf>)> = vec![(home, None)];
        if let Some(d) = &self.here().dir {
            let mut up: Vec<_> = d.ancestors().filter(|a| !a.as_os_str().is_empty()).map(|a| (named(a), Some(a.to_path_buf()))).collect();
            up.reverse();
            l.extend(up);
        }
        let font = theme::medium(12.5);
        let sizes: Vec<f32> = l.iter().enumerate().map(|(n, c)| if n == 0 { 30.0 } else { text_in(ui, &c.0, font.clone(), P.text, 220.0, 1).size().x + 14.0 }).collect();
        // the last ones are what matters; `...` stands for the others
        let (mut first, room) = (1, r.width() - 60.0);
        while first + 1 < l.len() && sizes[0] + sizes[first..].iter().map(|s| s + 14.0).sum::<f32>() > room {
            first += 1;
        }
        let (mut x, last) = (r.left() + 5.0, l.len() - 1);
        for (n, (name, to)) in l.into_iter().enumerate() {
            if n > 0 && n < first {
                if n == 1 {
                    ui::chevron(ui, pos2(x + 6.0, r.center().y), 0.0, P.faint);
                    say(ui, "…", font.clone(), P.muted, pos2(x + 14.0, r.center().y), 20.0);
                    x += 28.0;
                }
                continue;
            }
            if n > 0 {
                ui::chevron(ui, pos2(x + 6.0, r.center().y), 0.0, P.faint);
                x += 13.0;
            }
            let b = Rect::from_min_size(pos2(x, r.top() + 4.0), vec2(sizes[n].min(r.right() - x - 4.0), r.height() - 8.0));
            let resp = ui.interact(b, Id::unique(("crumb", n)), Sense::CLICK);
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
            let over = to.is_some() && self.over == to && n != last;
            let hot = motion::on(ui.ctx(), resp.id, resp.hovered() || over, motion::FAST);
            ui.painter().rect(b, 7.0, P.raised.gamma_multiply(hot), Stroke::new(1.0, if over { P.corona } else { Color32::TRANSPARENT }), StrokeKind::Inside);
            let ink = if n == last { P.strong } else { P.muted.lerp_to_gamma(P.strong, hot) };
            if n == 0 { icon_at(ui, "Home", b.center(), 14.0, ink) } else { say(ui, &name, font.clone(), ink, pos2(b.left() + 7.0, b.center().y), b.width() - 12.0); }
            if resp.clicked() {
                acts.push(to.clone().map_or(Act::Home, Act::Go));
            }
            if let Some(d) = to {
                if resp.middle_clicked() {
                    acts.push(Act::Tab(Some(d.clone())));
                }
                self.drops.push((b, d));
            }
            x = b.right() + 1.0;
        }
    }

    fn side(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let here = self.here().dir.clone();
        ScrollArea::vertical().id_salt("side").auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.set_width(SIDE - 18.0);
            if self.place(ui, "Home", self.t.tx("Início", "Home").to_string().as_str(), None, here.is_none(), None).clicked() {
                acts.push(Act::Home);
            }
            let places = self.places.clone();
            for (icon, p) in places.iter().skip(1) {
                let r = self.place(ui, icon, &place_name(&self.t, icon, p), Some(p), here.as_ref() == Some(p), None);
                self.place_does(&r, p, false, acts);
            }
            if !self.prefs.pins.is_empty() {
                label(ui, self.t.tx("Fixadas", "Pinned"));
                for p in self.prefs.pins.clone() {
                    let r = self.place(ui, "Pin", &named(&p), Some(&p), here.as_ref() == Some(&p), None);
                    self.place_does(&r, &p, true, acts);
                }
            }
            label(ui, self.t.tx("Discos", "Drives"));
            for d in self.drives.clone() {
                let on = here.as_ref().is_some_and(|h| h.starts_with(&d.root)) && !places.iter().skip(1).any(|p| Some(&p.1) == here.as_ref()) && !self.prefs.pins.iter().any(|p| Some(p) == here.as_ref());
                let r = self.place(ui, d.icon, &drive_name(&self.t, &d), Some(&d.root), on, used(&d));
                self.place_does(&r, &d.root, false, acts);
            }
            ui.add_space(8.0);
            let r = self.place(ui, "Trash2", self.t.tx("Lixeira", "Recycle Bin").to_string().as_str(), None, false, None);
            if r.clicked() {
                acts.push(Act::Trash);
            }
            r.context_menu(|ui| {
                ui.set_width(MENU);
                line(ui, "FolderOpen", self.t.tx("Abrir", "Open"), "", acts, Act::Trash);
                line(ui, "Eraser", self.t.tx("Esvaziar a Lixeira…", "Empty the Recycle Bin…"), "", acts, Act::EmptyTrash);
            });
            ui.add_space(10.0);
        });
    }
    /// One place at the side. `used`: how full a drive is.
    fn place(&mut self, ui: &mut Ui, icon: &'static str, name: &str, to: Option<&Path>, on: bool, used: Option<f32>) -> Response {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), if used.is_some() { 40.0 } else { 31.0 }), Sense::hover());
        let resp = ui.interact(r, Id::unique(("place", name, to)), Sense::click());
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, name));
        let over = to.is_some() && self.over.as_deref() == to;
        let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus() || over, motion::FAST);
        let lit = motion::on(ui.ctx(), resp.id.with("on"), on, motion::BASE);
        ui.painter().rect(r, 9.0, P.bg.lerp_to_gamma(P.raised, (0.6 * hot).max(0.75 * lit)), Stroke::new(1.0, if over || resp.has_focus() { P.corona } else { P.line_strong.gamma_multiply(lit) }), StrokeKind::Inside);
        let ink = P.soft.lerp_to_gamma(P.strong, lit.max(hot));
        let y = if used.is_some() { r.top() + 15.0 } else { r.center().y };
        icon_at(ui, icon, pos2(r.left() + 18.0, y), 15.0, P.soft.lerp_to_gamma(P.corona, lit));
        say(ui, name, theme::medium(12.5), ink, pos2(r.left() + 34.0, y), r.width() - 42.0);
        if let Some(u) = used {
            let b = Rect::from_min_size(pos2(r.left() + 34.0, r.bottom() - 11.0), vec2(r.width() - 46.0, 3.0));
            ui.painter().rect_filled(b, 2.0, P.line);
            ui.painter().rect_filled(Rect::from_min_size(b.min, vec2(b.width() * u, 3.0)), 2.0, if u > 0.92 { P.bad } else { P.soft });
        }
        if let Some(d) = to {
            self.drops.push((r.intersect(ui.clip_rect()), d.into())); // not under the bar, where the wheel took it
        }
        resp
    }
    fn place_does(&self, r: &Response, p: &Path, pinned: bool, acts: &mut Vec<Act>) {
        if r.clicked() {
            acts.push(Act::Go(p.into()));
        }
        if r.middle_clicked() {
            acts.push(Act::Tab(Some(p.into())));
        }
        r.context_menu(|ui| {
            ui.set_width(MENU);
            line(ui, "FolderPlus", self.t.tx("Abrir em nova aba", "Open in a new tab"), "", acts, Act::Tab(Some(p.into())));
            if pinned {
                line(ui, "X", self.t.tx("Desafixar", "Unpin"), "", acts, Act::Unpin(p.into()));
            }
            ui.separator();
            line(ui, "Info", self.t.tx("Propriedades", "Properties"), "", acts, Act::Props(Some(p.into())));
            // of a stick, also to take it out safely
            line(ui, "MoreHorizontal", self.t.tx("Mais opções do Windows", "More options of Windows"), "", acts, Act::More(Some(p.into())));
        });
    }

    /// Where a person begins: their folders, the disks and what was open lately.
    fn home(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        self.show.list = None;
        ScrollArea::vertical().id_salt("home").auto_shrink(false).show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 20, right: 22, top: 18, bottom: 20 }).show(ui, |ui| {
                let t = (self.t.tx("Suas pastas", "Your folders").to_string(), self.t.tx("Discos", "Drives").to_string(), self.t.tx("Abertas há pouco", "Opened lately").to_string(), self.t.tx("livres de", "free of").to_string());
                let show = |ui: &mut Ui, me: &mut Self, l: Vec<(&'static str, Color32, String, String, PathBuf, Option<f32>)>, acts: &mut Vec<Act>, min: f32| {
                    ui::grid(ui, min, l.len(), |ui, n| {
                        let (icon, tint, name, about, to, used) = &l[n];
                        let r = kit::tile(ui, icon, *tint, name, about, None);
                        if let Some(u) = used {
                            let b = Rect::from_min_size(pos2(r.rect.left() + 78.0, r.rect.bottom() - 17.0), vec2(r.rect.width() - 96.0, 4.0));
                            ui.painter().rect_filled(b, 2.0, P.line_strong);
                            ui.painter().rect_filled(Rect::from_min_size(b.min, vec2(b.width() * u, 4.0)), 2.0, if *u > 0.92 { P.bad } else { *tint });
                        }
                        if me.over.as_ref() == Some(to) {
                            ui.painter().rect_stroke(r.rect, 14.0, Stroke::new(1.5, P.corona), StrokeKind::Inside);
                        }
                        me.place_does(&r, to, false, acts);
                        me.drops.push((r.rect.intersect(ui.clip_rect()), to.clone()));
                    });
                };
                ui::section(ui, &t.0);
                ui.add_space(4.0);
                let tints = [P.corona, P.sky, P.lime, P.peach, P.teal, P.violet, P.rose];
                let mut l: Vec<_> = self.places.iter().zip(tints).map(|((i, p), c)| (*i, c, place_name(&self.t, i, p), short(p), p.clone(), None)).collect();
                l.extend(self.prefs.pins.iter().map(|p| ("Pin", P.corona, named(p), short(p), p.clone(), None)));
                show(ui, self, l, acts, 224.0);
                ui.add_space(16.0);
                ui::section(ui, &t.1);
                ui.add_space(4.0);
                let l: Vec<_> = self.drives.iter().map(|d| (d.icon, P.teal, drive_name(&self.t, d), if !d.shut { format!("{} {} {}\n", self.t.bytes(d.free as f64), t.3, self.t.bytes(d.all as f64)) } else if d.icon == "Network" { self.t.tx("O outro computador não respondeu", "The other computer did not answer").into() } else { self.t.tx("Trancado pelo BitLocker", "Locked by BitLocker").into() }, d.root.clone(), used(d))).collect();
                show(ui, self, l, acts, 260.0);
                let l: Vec<PathBuf> = self.prefs.recent.iter().filter(|p| !self.places.iter().any(|x| x.1 == **p) && p.parent().is_some()).take(8).cloned().collect();
                if !l.is_empty() {
                    ui.add_space(16.0);
                    ui::section(ui, &t.2);
                    ui.add_space(2.0);
                    for (n, p) in l.iter().enumerate() {
                        let r = kit::row(ui, ("recent", n), &named(p), false, 38.0, |ui| {
                            ui::icon(ui, "Folder", 16.0, P.corona);
                            ui.add_space(4.0);
                            ui.label(RichText::new(named(p)).font(theme::medium(13.0)).color(P.text));
                            ui.add(Label::new(RichText::new(short(p)).size(12.0).color(P.muted)).truncate());
                        });
                        self.place_does(&r, p, false, acts);
                        self.drops.push((r.rect.intersect(ui.clip_rect()), p.clone()));
                    }
                }
            });
        });
    }

    fn folder_view(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let all = ui.max_rect();
        let dir = self.here().dir.clone().unwrap_or_default();
        // what a search found is not all in this folder: let go beside the others, one would leave its own
        if self.here().hits.is_none() && !self.here().packed {
            self.drops.push((all, dir.clone()));
        }
        // the whole sheet, under everything: what is clicked beside the files
        let back = ui.interact(all, Id::unique("sheet"), HOLD);
        back.context_menu(|ui| self.menu_here(ui, &dir, acts));
        if self.over.as_ref() == Some(&dir) && self.drag.is_none() {
            ui.painter().rect_stroke(all.shrink(2.0), 11.0, Stroke::new(1.5, P.corona.gamma_multiply(0.7)), StrokeKind::Inside);
        }
        // one that opens comes in at once, and what was typed does not move it
        let key = (self.here().dir.clone(), self.here().id);
        if self.show.came != key && !self.here().loading {
            self.show.came = key.clone();
            let now = ui.input(|i| i.time); // before: one lock holds all of it
            ui.ctx().data_mut(|d| d.insert_temp(Id::unique("came"), now));
        }
        let since = ui.ctx().data(|d| d.get_temp::<f64>(Id::unique("came"))).map_or(1.0, |s| (ui.input(|i| i.time) - s) as f32);
        let e = if motion::full(ui.ctx()) { motion::out((since / motion::SLOW).min(1.0)) } else { 1.0 };
        if e < 1.0 {
            ui.ctx().request_repaint();
        }
        self.show.list = Some(all);
        let t = self.here();
        let quiet = |ui: &mut Ui, icon, title: &str, text: &str, more: &mut dyn FnMut(&mut Ui)| {
            let mut c = child(ui, "empty", Rect::from_min_max(pos2(all.left() + 20.0, all.top() + all.height() * 0.22), all.max), Layout::top_down(Align::Center));
            ui::empty(&mut c, icon, title, text, |ui| more(ui));
        };
        if let Some(e) = t.error.clone() {
            let w = self.t.tx("Abrir no Windows", "Open in Windows").to_string();
            return quiet(ui, "AlertCircle", self.t.tx("Não deu para abrir esta pasta", "This folder could not be opened"), &e, &mut |ui| if ui::act(ui, "ExternalLink", &w, true).clicked() { acts.push(Act::Windows) });
        }
        if t.shown.is_empty() {
            if t.loading || t.looking.is_some() {
                if since > 0.25 || t.looking.is_some() {
                    let mut c = child(ui, "wait", Rect::from_center_size(all.center(), vec2(30.0, 30.0)), Layout::top_down(Align::Center));
                    ui::spinner(&mut c);
                }
            } else if t.find.trim().is_empty() {
                quiet(ui, "FolderOpen", self.t.tx("Pasta vazia", "Empty folder"), self.t.tx("Solte arquivos aqui ou crie uma pasta com Ctrl+Shift+N.", "Drop files here or make a folder with Ctrl+Shift+N."), &mut |_| {});
            } else {
                let (deep, w) = (t.hits.is_some(), self.t.tx("Buscar nas pastas de dentro", "Search the folders inside").to_string());
                quiet(ui, "Search", self.t.tx("Nada com esse nome", "Nothing with that name"), if deep { self.t.tx("Nem nas pastas de dentro.", "Not in the folders inside either.") } else { self.t.tx("Nesta pasta.", "In this folder.") }, &mut |ui| if !deep && ui::act(ui, "FileSearch", &w, true).clicked() { acts.push(Act::Deep) });
            }
            self.band = None;
            if back.clicked() {
                self.tab().none();
            }
            return;
        }
        let (view, packed) = (t.order.view, t.packed);
        let mut area = all;
        if packed {
            let (line, rest) = area.split_top_bottom_at_y(area.top() + 42.0);
            area = rest;
            self.packed_line(&mut child(ui, "packed", line.shrink2(vec2(14.0, 6.0)), Layout::right_to_left(Align::Center)), acts);
        }
        let t = self.here();
        if !t.find.trim().is_empty() {
            let (line, rest) = area.split_top_bottom_at_y(area.top() + 38.0);
            area = rest;
            self.found_line(&mut child(ui, "found", line.shrink2(vec2(16.0, 4.0)), Layout::left_to_right(Align::Center)), acts);
        }
        if view == View::Details {
            let (head, rest) = area.split_top_bottom_at_y(area.top() + HEAD);
            area = rest;
            self.columns(ui, head, acts);
        }
        self.items(ui, area, &back, view, e, acts);
    }
    /// Inside an archive: what can be done here.
    fn packed_line(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let some = self.here().chosen().next().is_some();
        if ui::act(ui, "FolderOpen", self.t.tx("Extrair tudo", "Extract all"), true).clicked() {
            acts.push(Act::Unpack(To::Folder));
        }
        if some && ui::small(ui, self.t.tx("Extrair os escolhidos…", "Extract the chosen ones…")).clicked() {
            acts.push(Act::UnpackTo);
        }
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui::icon(ui, "FileArchive", 15.0, P.peach);
            ui.add(Label::new(RichText::new(self.t.tx("Dentro do compactado: abra, copie ou arraste para fora", "Inside the archive: open, copy or drag out")).size(12.0).color(P.soft)).truncate());
        });
    }
    fn found_line(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let t = self.here();
        let (n, more) = (t.shown.len(), t.more && t.hits.is_some());
        let word = if n == 1 { self.t.tx("resultado", "result") } else { self.t.tx("resultados", "results") };
        ui.label(RichText::new(format!("{} {word}", self.t.num(n as f64, 0))).font(theme::medium(12.5)).color(P.text));
        if more {
            ui.label(RichText::new(self.t.tx("e há mais: escreva mais uma palavra", "and there are more: write one more word")).size(12.0).color(P.warn));
        }
        if t.looking.is_some() {
            ui::spinner(ui);
        }
        if t.hits.is_none() && ui::small(ui, self.t.tx("Buscar nas pastas de dentro (Enter)", "Search the folders inside (Enter)")).clicked() {
            acts.push(Act::Deep);
        }
    }

    /// The edges of the columns at the right: changed, kind and size.
    fn edges(&self, r: Rect) -> [f32; 3] {
        let w = r.width();
        [r.right() - if w > 620.0 { 340.0 } else if w > 460.0 { 236.0 } else { 100.0 }, r.right() - if w > 620.0 { 200.0 } else { 100.0 }, r.right() - 100.0]
    }
    fn columns(&mut self, ui: &mut Ui, r: Rect, acts: &mut Vec<Act>) {
        let e = self.edges(r);
        let y = r.center().y + 1.0;
        let l = [(By::Name, self.t.tx("Nome", "Name"), r.left() + 16.0, e[0]), (By::Time, self.t.tx("Modificado", "Changed"), e[0], e[1]), (By::Kind, self.t.tx("Tipo", "Kind"), e[1], e[2]), (By::Size, self.t.tx("Tamanho", "Size"), e[2], r.right() - 14.0)];
        for (by, name, x0, x1) in l {
            if x1 - x0 < 30.0 {
                continue;
            }
            let b = Rect::from_min_max(pos2(x0, r.top() + 3.0), pos2(x1 - 6.0, r.bottom()));
            let resp = ui.interact(b, Id::unique(("column", name)), Sense::CLICK);
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
            let on = self.here().order.by == by;
            let ink = if on || resp.hovered() { P.text } else { P.muted };
            let s = say(ui, name, theme::medium(11.5), ink, pos2(x0, y), x1 - x0 - 16.0);
            if on {
                ui::chevron(ui, pos2(s.right() + 9.0, y), if self.here().order.down { 1.0 } else { -1.0 }, P.corona);
            }
            if resp.clicked() {
                acts.push(Act::Sort(by));
            }
        }
        ui.painter().hline(r.left() + 10.0..=r.right() - 10.0, r.bottom(), Stroke::new(1.0, P.line));
    }

    /// The files themselves. Only the ones on the screen cost anything.
    fn items(&mut self, ui: &mut Ui, area: Rect, back: &Response, view: View, came: f32, acts: &mut Vec<Act>) {
        self.show.list = Some(area);
        let (follow, to) = {
            let t = self.tab();
            (std::mem::take(&mut t.follow).then_some(t.cursor).flatten(), t.scroll_to.take())
        };
        let count = self.here().shown.len();
        let inner = area.width() - 20.0;
        let cell = cell_of(view);
        let cols = cell.map_or(1, |c| ((inner / c.x) as usize).max(1));
        let step = vec2(inner / cols as f32, cell.map_or(ROW, |c| c.y));
        let lay = Lay::new(cols, step, count, &self.here().parts);
        (self.show.lay, self.show.page) = (lay.clone(), ((area.height() / step.y) as usize).max(1));
        let mut c = child(ui, "items", area, Layout::top_down(Align::Min));
        let was = self.here().scroll;
        let mut s = ScrollArea::vertical().id_salt(("items", self.here().id)).auto_shrink(false);
        if let Some(n) = follow {
            let mut r = lay.spot(n);
            // the first ones come with the name of their group
            if !self.here().parts.is_empty() && n - lay.tops[lay.part(n)].0 < cols {
                r.min.y -= PART;
            }
            if r.top() < was + 4.0 || r.bottom() > was + area.height() - 4.0 {
                s = s.vertical_scroll_offset(if r.top() < was + 4.0 { r.top() - 6.0 } else { r.bottom() + 6.0 - area.height() }.max(0.0));
            }
        } else if let Some(y) = to {
            s = s.vertical_scroll_offset(y);
        }
        let out = s.show_viewport(&mut c, |ui, see| {
            ui.set_height(lay.high);
            let zero = ui.min_rect().min.to_vec2();
            ui.multiply_opacity(0.25 + 0.75 * came);
            let zero_seen = zero + vec2(0.0, 8.0 * (1.0 - came));
            for (k, (part, _)) in self.here().parts.clone().into_iter().enumerate() {
                let y = lay.tops[k].1 - PART;
                if y < see.bottom() && y + PART > see.top() {
                    self.part_line(ui, part, lay.ends(k), Rect::from_min_size(pos2(10.0, y), vec2(inner, PART)).translate(zero_seen));
                }
            }
            for n in lay.seen(see.top(), see.bottom()).into_iter().flatten() {
                self.item(ui, n, lay.spot(n).translate(zero_seen), view, back, acts);
            }
            self.banding(ui, back, zero, &lay);
        });
        self.tab().scroll = out.state.clamped_offset().y;
        // Ctrl and the wheel, as in the explorer of Windows: larger or smaller
        let turn: f32 = ui.input(|i| if i.pointer.latest_pos().is_some_and(|p| area.contains(p)) { i.events.iter().filter_map(|e| match e {
            Event::MouseWheel { unit, delta, modifiers, .. } if modifiers.command => Some(if *unit == MouseWheelUnit::Point { delta.y / 50.0 } else { delta.y }),
            _ => None,
        }).sum() } else { 0.0 });
        if turn != 0.0 {
            const WAYS: [View; 6] = [View::Details, View::List, View::Tiles, View::Medium, View::Large, View::Huge];
            self.show.zoom = if self.show.zoom * turn < 0.0 { turn } else { self.show.zoom + turn };
            if self.show.zoom.abs() >= 0.99 {
                let n = WAYS.iter().position(|v| *v == view).unwrap_or(0).saturating_add_signed(if self.show.zoom > 0.0 { 1 } else { -1 }).min(WAYS.len() - 1);
                self.show.zoom = 0.0;
                if WAYS[n] != view {
                    acts.push(Act::View(WAYS[n]));
                }
            }
        }
        if back.clicked() && !ui.input(|i| i.modifiers.command || i.modifiers.shift) {
            self.tab().none();
            self.tab().cursor = None;
        }
        if back.secondary_clicked() {
            self.tab().none();
        }
    }

    /// The name of a group. Clicked, it chooses all of it.
    fn part_line(&mut self, ui: &mut Ui, part: u8, (a, b): (usize, usize), r: Rect) {
        let name = part_name(&self.t, self.here().order.group.unwrap_or_default(), part);
        let id = Id::unique(("part", self.here().id, part));
        let resp = ui.interact(r.shrink2(vec2(0.0, 4.0)), id, Sense::CLICK);
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        let hot = motion::on(ui.ctx(), id, resp.hovered(), motion::FAST);
        let y = r.center().y + 3.0;
        let s = say(ui, name, theme::semibold(12.5), P.corona.lerp_to_gamma(P.strong, 0.4 * hot), pos2(r.left() + 8.0, y), r.width() * 0.6);
        let s = say(ui, &(b - a).to_string(), FontId::proportional(11.5), P.muted, pos2(s.right() + 8.0, y), 80.0);
        ui.painter().hline(s.right() + 10.0..=r.right() - 6.0, y, Stroke::new(1.0, P.line));
        if resp.clicked() && b > a {
            let t = self.tab();
            t.choose(a);
            t.range(b - 1);
        }
    }

    /// A rectangle drawn beside the files chooses the ones it touches.
    fn banding(&mut self, ui: &mut Ui, back: &Response, zero: Vec2, lay: &Lay) {
        let Some(p) = ui.input(|i| i.pointer.interact_pos()) else { return };
        if back.drag_started_by(PointerButton::Primary) && self.show.list.is_some_and(|l| l.contains(p)) {
            self.band = ui.input(|i| i.pointer.press_origin()).map(|o| o - zero);
        }
        let Some(from) = self.band else { return };
        if !back.dragged() {
            self.band = None;
            return;
        }
        // close to an edge, the list goes on by itself
        let see = ui.clip_rect();
        let pull = (p.y - see.bottom() + 12.0).max(0.0) - (see.top() + 12.0 - p.y).max(0.0);
        if pull != 0.0 {
            ui.scroll_with_delta_animation(vec2(0.0, -pull.clamp(-40.0, 40.0) * 0.35), style::ScrollAnimation::none());
            ui.ctx().request_repaint();
        }
        let r = Rect::from_two_pos(from, p - zero);
        let more = ui.input(|i| i.modifiers.command);
        let t = self.tab();
        if !more {
            t.none();
        }
        for n in lay.seen(r.top(), r.bottom()).into_iter().flatten() {
            let b = lay.spot(n).shrink(if lay.step.y > 50.0 { 8.0 } else { 2.0 });
            if b.intersects(r) && let Some(i) = t.shown.get(n).copied() {
                t.list_mut()[i].on = true;
            }
        }
        ui.painter().rect(r.translate(zero), 6.0, P.corona.gamma_multiply(0.08), Stroke::new(1.0, P.corona.gamma_multiply(0.5)), StrokeKind::Inside);
    }

    fn item(&mut self, ui: &mut Ui, n: usize, r: Rect, view: View, back: &Response, acts: &mut Vec<Act>) {
        let Some(e) = self.here().at(n).cloned() else { return };
        let id = Id::unique(("item", &e.path));
        let b = match view {
            View::Details => r.shrink2(vec2(0.0, 1.0)),
            View::List => r.shrink2(vec2(2.0, 1.0)),
            _ => r.shrink(4.0),
        };
        let resp = ui.interact(b, id, HOLD);
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, e.on, &e.name));
        let over = e.dir && self.over.as_ref() == Some(&e.path) && !(e.on && self.drag.is_some());
        let hot = motion::on(ui.ctx(), id.with("hot"), resp.contains_pointer() && self.band.is_none() && self.drag.is_none() || over, motion::FAST);
        let lit = motion::on(ui.ctx(), id.with("on"), e.on, motion::FAST);
        let cursor = self.here().cursor == Some(n);
        let fill = P.raised.gamma_multiply(0.65 * hot).lerp_to_gamma(P.corona.gamma_multiply(0.13 + 0.04 * hot), lit);
        let line = if over { P.corona } else { P.corona.gamma_multiply((0.34 * lit).max(if cursor { 0.22 } else { 0.0 })) };
        ui.painter().rect(b, if b.height() > 40.0 { 12.0 } else { 8.0 }, fill, Stroke::new(1.0, line), StrokeKind::Inside);
        // half there: hidden ones, and the ones that were cut
        let faint = e.hidden || self.cut.as_ref().is_some_and(|c| c.0.contains(&e.path));
        let was = ui.opacity();
        ui.multiply_opacity(if faint { 0.5 } else { 1.0 });
        let naming = self.rename.as_ref().is_some_and(|x| x.path == e.path);
        match view {
            View::Details => self.row(ui, &e, b, hot, naming),
            View::List | View::Tiles => self.tile(ui, &e, b, hot, naming),
            _ => self.cell(ui, &e, b, hot, naming),
        }
        ui.set_opacity(was);

        if e.dir && !self.here().packed {
            self.drops.push((b.intersect(ui.clip_rect()), e.path.clone()));
        }
        let (ctrl, shift, pressed) = ui.input(|i| (i.modifiers.command, i.modifiers.shift, i.pointer.primary_pressed()));
        if naming || back.dragged() {
            return;
        }
        if resp.is_pointer_button_down_on() && pressed {
            ui.memory_mut(|m| if let Some(f) = m.focused() { m.surrender_focus(f) });
            let t = self.tab();
            if shift { t.range(n) } else if ctrl { t.toggle(n) } else if !e.on { t.choose(n) } else { (t.cursor, t.anchor) = (Some(n), n) }
        }
        // one of many that are chosen, clicked and not taken anywhere
        if resp.clicked() && !ctrl && !shift && e.on {
            self.tab().choose(n);
        }
        if resp.double_clicked() && !ctrl && !shift {
            acts.push(Act::Open);
        }
        if resp.middle_clicked() && e.dir {
            acts.push(Act::Tab(Some(e.path.clone())));
        }
        if resp.drag_started_by(PointerButton::Primary) {
            self.drag = Some(self.here().paths()).filter(|l| !l.is_empty());
        }
        if resp.secondary_clicked() && !e.on {
            self.tab().choose(n);
        }
        resp.context_menu(|ui| self.menu_of(ui, &e, acts));
    }

    /// A picture of the file when there is one, the icon of its kind when not.
    pub fn face(&mut self, ui: &Ui, e: &Entry, r: Rect, side: i32, hot: f32, glyph: f32) {
        let pic = (e.kind.pictured() && !e.away && !self.here().packed).then(|| self.pic(&e.path, side, e.kind == Kind::App)).flatten();
        if let Some(t) = pic {
            let s = t.resolution_vec2();
            let k = (r.width() / s.x).min(r.height() / s.y).min(1.0); // a small picture is not blown up
            let to = Rect::from_center_size(r.center(), s * k);
            let round = if e.kind == Kind::App { 0.0 } else { (to.height() * 0.08).clamp(2.0, 8.0) };
            Image::new(&t).corner_radius(round).paint_at(ui, to);
            if e.kind == Kind::Video && r.height() > 40.0 {
                ui.painter().circle_filled(to.center(), 12.0, Color32::from_black_alpha(150));
                icon_at(ui, "PlayFill", to.center() + vec2(1.0, 0.0), 11.0, P.strong);
            }
        } else {
            ui::icon_lit(ui, e.kind.icon(), r.center(), glyph, e.kind.tint().lerp_to_gamma(P.strong, 0.2 * hot), hot);
        }
    }
    fn row(&mut self, ui: &mut Ui, e: &Entry, r: Rect, hot: f32, naming: bool) {
        let y = r.center().y;
        let side = if ui.pixels_per_point() > 1.3 { 48 } else { 32 };
        self.face(ui, e, Rect::from_center_size(pos2(r.left() + 19.0, y), Vec2::splat(22.0)), side, hot, 17.0);
        let edges = self.edges(r.expand2(vec2(10.0, 0.0)));
        let room = edges[0] - r.left() - 48.0;
        if naming {
            self.naming(ui, Rect::from_min_size(pos2(r.left() + 34.0, r.top() + 2.0), vec2(room.max(120.0), r.height() - 4.0)), false);
        } else {
            let s = self.name(ui, e, 13.0, hot, pos2(r.left() + 38.0, y), room);
            if !e.inside.is_empty() {
                say(ui, &e.inside, FontId::proportional(11.5), P.muted, pos2(s.right() + 10.0, y), room - s.width() - 10.0);
            }
        }
        let small = FontId::proportional(12.0);
        if edges[1] - edges[0] > 30.0 {
            say(ui, &e.when(&self.t), small.clone(), P.muted, pos2(edges[0], y), edges[1] - edges[0] - 6.0);
        }
        if edges[2] - edges[1] > 30.0 {
            say(ui, &self.kind(e), small.clone(), P.muted, pos2(edges[1], y), edges[2] - edges[1] - 6.0);
        }
        if e.away {
            icon_at(ui, "Cloud", pos2(edges[2] - 14.0, y), 13.0, P.sky);
        }
        if !e.dir {
            say(ui, &self.t.bytes(e.size as f64), small, P.muted, pos2(edges[2], y), 84.0);
        }
    }
    /// In one line. A program with the name of something else says so.
    fn name(&self, ui: &Ui, e: &Entry, size: f32, hot: f32, at: Pos2, wide: f32) -> Rect {
        let bad = !e.dir && disk::trick(&e.name);
        let x = if bad { 18.0 } else { 0.0 };
        if bad {
            icon_at(ui, "AlertTriangle", at + vec2(7.0, 0.0), 13.0, P.bad);
        }
        say_name(ui, &e.name, theme::medium(size), if bad { P.bad } else { P.text.lerp_to_gamma(P.strong, hot) }, at + vec2(x, 0.0), wide - x)
    }
    /// The picture at the left and the name beside it; under the name, when there is room, what it is.
    fn tile(&mut self, ui: &mut Ui, e: &Entry, r: Rect, hot: f32, naming: bool) {
        let tall = r.height() > 40.0;
        let (side, glyph) = if tall { (40.0, 24.0) } else { (20.0, 16.0) };
        self.face(ui, e, Rect::from_center_size(pos2(r.left() + side / 2.0 + 8.0, r.center().y), Vec2::splat(side)), if tall { 96 } else { 48 }, hot, glyph);
        let (x, y) = (r.left() + side + 16.0, r.center().y - if tall { 9.0 } else { 0.0 });
        let room = r.right() - x - 8.0;
        if naming {
            return self.naming(ui, Rect::from_center_size(pos2(x + room / 2.0, y), vec2(room + 6.0, 26.0)), false);
        }
        self.name(ui, e, if tall { 13.0 } else { 12.5 }, hot, pos2(x, y), room);
        if tall {
            let s = if e.dir { self.kind(e) } else { format!("{}, {}", self.kind(e), self.t.bytes(e.size as f64)) };
            say(ui, &s, FontId::proportional(11.5), P.muted, pos2(x, r.center().y + 10.0), room);
        }
    }
    fn cell(&mut self, ui: &mut Ui, e: &Entry, r: Rect, hot: f32, naming: bool) {
        let face = Rect::from_min_max(r.min + vec2(10.0, 9.0), pos2(r.right() - 10.0, r.bottom() - 42.0));
        let side = match face.height() * ui.pixels_per_point() {
            ..=96.0 => 128,
            ..=250.0 => 256,
            _ => 512,
        };
        if !e.kind.pictured() {
            // the orbit of the house, behind the kind of what it is
            kit::glyph_at(ui, e.kind.icon(), e.kind.tint(), Rect::from_center_size(face.center(), Vec2::splat((face.height() * 0.82).min(120.0))), hot);
        } else {
            self.face(ui, e, face, side, hot, (face.height() * 0.46).min(72.0));
        }
        let under = Rect::from_min_max(pos2(r.left() + 6.0, r.bottom() - 38.0), r.max - vec2(6.0, 4.0));
        if naming {
            return self.naming(ui, Rect::from_min_size(under.min, vec2(under.width(), 26.0)), true);
        }
        let bad = !e.dir && disk::trick(&e.name);
        let lay = |s: &str| {
            let mut job = text::LayoutJob::single_section(s.into(), TextFormat::simple(theme::medium(12.0), if bad { P.bad } else { P.text.lerp_to_gamma(P.strong, hot) }));
            job.wrap = text::TextWrapping { max_width: under.width(), max_rows: 2, break_anywhere: !e.name.contains(' '), ..Default::default() };
            job.halign = Align::Center;
            ui.ctx().fonts_mut(|f| f.layout_job(job))
        };
        let mut g = lay(&e.name);
        // too long: what goes is the middle, and never the end that tells what it is
        let (a, end) = disk::split(&e.name);
        let mut n = a.chars().count();
        while g.elided && n > 4 && !end.is_empty() && end.chars().count() <= 12 {
            n -= (n / 10).max(1);
            g = lay(&format!("{}…{end}", a.chars().take(n).collect::<String>()));
        }
        if bad {
            icon_at(ui, "AlertTriangle", r.left_top() + vec2(15.0, 15.0), 14.0, P.bad);
        }
        ui.painter().galley(pos2(under.center().x, under.top()), g, P.text);
        if e.away {
            icon_at(ui, "Cloud", r.right_top() + vec2(-15.0, 15.0), 13.0, P.sky);
        }
    }
    fn naming(&mut self, ui: &mut Ui, r: Rect, middle: bool) {
        let Some(mut x) = self.rename.take() else { return };
        self.show.named = true;
        let id = Id::unique("naming");
        let mut c = child(ui, "naming", r.shrink2(vec2(5.0, 0.0)), Layout::left_to_right(Align::Center));
        c.painter().rect(r, 6.0, P.bg, Stroke::new(1.0, P.corona), StrokeKind::Inside);
        let mut o = TextEdit::singleline(&mut x.text).id(id).frame(Frame::NONE).margin(Margin::ZERO).align(Align2::LEFT_CENTER).min_size(vec2(0.0, r.height())).desired_width(r.width() - 10.0).font(theme::medium(if middle { 12.0 } else { 13.0 })).show(&mut c);
        if std::mem::take(&mut x.first) {
            o.response.request_focus();
            // the name without what tells its kind
            let dot = x.text.rfind('.').filter(|d| *d > 0 && x.path.is_file()).map_or(x.text.chars().count(), |d| x.text[..d].chars().count());
            o.state.cursor.set_char_range(Some(text::CCursorRange::two(text::CCursor::new(0), text::CCursor::new(dot))));
            o.state.store(c.ctx(), id);
            c.ctx().request_repaint();
        } else if o.response.lost_focus() {
            let (no, enter, tab, back) = c.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter), i.key_pressed(Key::Tab), i.modifiers.shift));
            if no {
                return;
            }
            let ok = self.renamed(&x);
            if tab && ok && x.many.is_empty() {
                self.next_name(&x.path, back);
            } else if enter && !ok {
                self.rename = Some(Rename { first: true, ..x }); // it is written again, and not lost
            }
            return;
        }
        self.rename = Some(Rename { ..x });
    }
    fn kind(&self, e: &Entry) -> String {
        let s = match e.kind {
            Kind::Folder if e.link => self.t.tx("Link de pasta", "Folder link"),
            Kind::Folder => self.t.tx("Pasta", "Folder"),
            Kind::Image => self.t.tx("Imagem", "Picture"),
            Kind::Video => self.t.tx("Vídeo", "Video"),
            Kind::Music => self.t.tx("Áudio", "Audio"),
            Kind::Archive => self.t.tx("Compactado", "Archive"),
            Kind::Code => self.t.tx("Código", "Code"),
            Kind::Text => self.t.tx("Texto", "Text"),
            Kind::App => self.t.tx("Programa", "Program"),
            Kind::Disc => self.t.tx("Disco", "Disc image"),
            Kind::Other => self.t.tx("Arquivo", "File"),
        };
        if e.dir || e.ext().is_empty() || e.ext().len() > 6 { s.into() } else { self.t.tx("{s} {x}", "{x} {s}").replace("{x}", &e.ext().to_uppercase()).replace("{s}", s) }
    }

    fn menu_of(&self, ui: &mut Ui, e: &Entry, acts: &mut Vec<Act>) {
        let one = self.here().chosen().nth(1).is_none();
        let t = &self.t;
        ui.set_width(MENU);
        line(ui, if e.dir { "FolderOpen" } else { "ExternalLink" }, t.tx("Abrir", "Open"), "Enter", acts, Act::Open);
        if self.here().packed {
            if e.dir && one {
                line(ui, "Plus", t.tx("Abrir em nova aba", "Open in a new tab"), "", acts, Act::Tab(Some(e.path.clone())));
            }
            ui.separator();
            line(ui, "Folder", t.tx("Extrair para…", "Extract to…"), "", acts, Act::UnpackTo);
            line(ui, "Copy", t.tx("Copiar", "Copy"), "Ctrl+C", acts, Act::Copy);
            return line(ui, "Link", t.tx("Copiar o caminho", "Copy the path"), "Ctrl+Shift+C", acts, Act::Path);
        }
        if e.dir && one {
            line(ui, "Plus", t.tx("Abrir em nova aba", "Open in a new tab"), "", acts, Act::Tab(Some(e.path.clone())));
            line(ui, "Terminal", t.tx("Abrir no Terminal", "Open in Terminal"), "", acts, Act::Terminal);
            if self.prefs.pins.contains(&e.path) { line(ui, "X", t.tx("Desafixar", "Unpin"), "", acts, Act::Unpin(e.path.clone())) } else { line(ui, "Pin", t.tx("Fixar ao lado", "Pin at the side"), "", acts, Act::Pin(e.path.clone())) }
        } else if one {
            if ["exe", "msi", "bat", "cmd"].iter().any(|x| e.ext().eq_ignore_ascii_case(x)) {
                line(ui, "Shield", t.tx("Abrir como administrador", "Open as administrator"), "", acts, Act::Admin);
            }
            line(ui, "AppWindow", t.tx("Abrir com…", "Open with…"), "", acts, Act::With);
        }
        if one && self.code.is_some() && (e.dir || matches!(e.kind, Kind::Code | Kind::Text | Kind::Other)) {
            line(ui, "Code", t.tx("Abrir no VS Code", "Open in VS Code"), "", acts, Act::Code);
        }
        ui.separator();
        let packed: Vec<String> = self.here().chosen().filter(|e| !e.dir && pack::opens(&e.name)).map(|e| pack::stem(&e.path)).collect();
        if let Some(name) = packed.first() {
            line(ui, "FolderOpen", t.tx("Extrair aqui", "Extract here"), "", acts, Act::Unpack(To::Here));
            let to = if packed.len() == 1 { format!("{} “{name}”", t.tx("Extrair para", "Extract to")) } else { t.tx("Extrair cada um para a sua pasta", "Extract each to its own folder").into() };
            line(ui, "FolderPlus", &to, "", acts, Act::Unpack(To::Folder));
            line(ui, "Folder", t.tx("Extrair para…", "Extract to…"), "", acts, Act::UnpackTo);
        }
        more(ui, "FileArchive", t.tx("Compactar", "Compress"), |ui| {
            for (name, end, word) in [(t.tx("Em ZIP", "As ZIP"), ".zip", false), (t.tx("Em 7z, menor", "As 7z, smaller"), ".7z", false), (t.tx("Em ZIP com senha…", "As ZIP with a password…"), ".zip", true), (t.tx("Em 7z com senha…", "As 7z with a password…"), ".7z", true)] {
                line(ui, if word { "Lock" } else { "FileArchive" }, name, "", acts, Act::Pack(end, word));
            }
        });
        ui.separator();
        line(ui, "Scissors", t.tx("Recortar", "Cut"), "Ctrl+X", acts, Act::Cut);
        line(ui, "Copy", t.tx("Copiar", "Copy"), "Ctrl+C", acts, Act::Copy);
        if e.dir && one && shell::has_files() {
            line(ui, "Clipboard", t.tx("Colar aqui dentro", "Paste inside"), "", acts, Act::PasteIn(e.path.clone()));
        }
        line(ui, "Link", t.tx("Copiar o caminho", "Copy the path"), "Ctrl+Shift+C", acts, Act::Path);
        ui.separator();
        line(ui, "Edit3", if one { t.tx("Renomear", "Rename") } else { t.tx("Renomear todos", "Rename all") }, "F2", acts, Act::Rename);
        line(ui, "Trash2", t.tx("Mover para a Lixeira", "Move to the Recycle Bin"), "Del", acts, Act::Bin);
        ui.separator();
        line(ui, "Info", t.tx("Propriedades", "Properties"), "Alt+Enter", acts, Act::Props(None));
        line(ui, "MoreHorizontal", t.tx("Mais opções do Windows", "More options of Windows"), "", acts, Act::More(None));
    }
    fn menu_here(&self, ui: &mut Ui, dir: &Path, acts: &mut Vec<Act>) {
        let t = &self.t;
        ui.set_width(MENU);
        if self.here().packed {
            line(ui, "FolderPlus", t.tx("Extrair tudo", "Extract all"), "", acts, Act::Unpack(To::Folder));
            line(ui, "Link", t.tx("Copiar o caminho", "Copy the path"), "Ctrl+Shift+C", acts, Act::Path);
            ui.separator();
            self.arrange(ui, acts);
            ui.separator();
            return line(ui, "AppWindow", t.tx("Abrir no explorador do Windows", "Open in the explorer of Windows"), "", acts, Act::Windows);
        }
        line(ui, "FolderPlus", t.tx("Nova pasta", "New folder"), "Ctrl+Shift+N", acts, Act::Folder);
        line(ui, "FileText", t.tx("Novo arquivo de texto", "New text file"), "", acts, Act::File);
        if shell::has_files() {
            line(ui, "Clipboard", t.tx("Colar", "Paste"), "Ctrl+V", acts, Act::Paste);
        }
        if self.can_undo() {
            line(ui, "Undo2", t.tx("Desfazer", "Undo"), "Ctrl+Z", acts, Act::Undo);
        }
        ui.separator();
        line(ui, "Terminal", t.tx("Abrir no Terminal", "Open in Terminal"), "", acts, Act::Terminal);
        if self.code.is_some() {
            line(ui, "Code", t.tx("Abrir no VS Code", "Open in VS Code"), "", acts, Act::Code);
        }
        if !self.prefs.pins.iter().any(|p| p == dir) {
            line(ui, "Pin", t.tx("Fixar ao lado", "Pin at the side"), "", acts, Act::Pin(dir.into()));
        }
        line(ui, "Link", t.tx("Copiar o caminho", "Copy the path"), "Ctrl+Shift+C", acts, Act::Path);
        ui.separator();
        self.arrange(ui, acts);
        ui.separator();
        line(ui, "Info", t.tx("Propriedades", "Properties"), "Alt+Enter", acts, Act::Props(None));
        line(ui, "AppWindow", t.tx("Abrir no explorador do Windows", "Open in the explorer of Windows"), "", acts, Act::Windows);
    }

    /// How this folder is shown, as the menus of the explorer of Windows: it remembers each folder.
    fn arrange(&self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let (t, o) = (&self.t, self.here().order);
        let by = [(By::Name, t.tx("Nome", "Name")), (By::Time, t.tx("Data de modificação", "Date changed")), (By::Kind, t.tx("Tipo", "Kind")), (By::Size, t.tx("Tamanho", "Size"))];
        more(ui, "LayoutGrid", t.tx("Exibir", "View"), |ui| {
            for (v, s, k) in [(View::Huge, t.tx("Ícones extra grandes", "Extra large icons"), ""), (View::Large, t.tx("Ícones grandes", "Large icons"), ""), (View::Medium, t.tx("Ícones médios", "Medium icons"), "Ctrl+2"), (View::List, t.tx("Lista", "List"), ""), (View::Tiles, t.tx("Blocos", "Tiles"), ""), (View::Details, t.tx("Detalhes", "Details"), "Ctrl+1")] {
                line(ui, if o.view == v { "Check" } else { "" }, s, k, acts, Act::View(v));
            }
        });
        more(ui, "Sort", t.tx("Classificar por", "Sort by"), |ui| {
            for (b, s) in by {
                line(ui, if o.by == b { "Check" } else { "" }, s, "", acts, if o.by == b { Act::Down(o.down) } else { Act::Sort(b) });
            }
            ui.separator();
            line(ui, if o.down { "" } else { "Check" }, t.tx("Crescente", "Ascending"), "", acts, Act::Down(false));
            line(ui, if o.down { "Check" } else { "" }, t.tx("Decrescente", "Descending"), "", acts, Act::Down(true));
        });
        more(ui, "Layers", t.tx("Agrupar por", "Group by"), |ui| {
            line(ui, if o.group.is_none() { "Check" } else { "" }, t.tx("Nada", "Nothing"), "", acts, Act::Group(None));
            for (b, s) in by {
                line(ui, if o.group == Some(b) { "Check" } else { "" }, s, "", acts, Act::Group(Some(b)));
            }
        });
        line(ui, "", t.tx("Usar assim em todas as pastas", "Use this in every folder"), "", acts, Act::Same);
        line(ui, if self.prefs.hide { "" } else { "Check" }, t.tx("Ocultos à vista", "Hidden files in sight"), "Ctrl+H", acts, Act::Hidden);
    }

    /// What is chosen, larger, and what is known about it.
    fn look_view(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let mut l = self.here().chosen();
        let (one, two) = (l.next().cloned(), l.next().is_some());
        drop(l);
        if two {
            let (n, bytes) = self.here().chosen().fold((0, 0), |s, e| (s.0 + 1, s.1 + e.size));
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                kit::glyph(ui, "Layers", P.corona, 76.0);
                ui.add_space(8.0);
                ui.label(RichText::new(format!("{n} {}", self.t.tx("itens", "items"))).font(theme::display(17.0)).color(P.strong));
                ui.label(RichText::new(self.t.bytes(bytes as f64)).color(P.muted));
            });
            return;
        }
        let Some(e) = one else {
            let d = self.here().dir.clone().unwrap_or_default();
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                kit::glyph(ui, "FolderOpen", P.corona, 76.0);
                ui.add_space(8.0);
                ui.add(Label::new(RichText::new(named(&d)).font(theme::display(17.0)).color(P.strong)).wrap());
                if let Some(b) = &self.here().branch {
                    ui.add_space(4.0);
                    kit::badge(ui, b, P.sky);
                }
            });
            return;
        };
        let wide = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(wide, (ui.available_height() * 0.36).clamp(90.0, 230.0)), Sense::hover());
        if let Some(s) = self.look.text.clone().filter(|_| self.look.path.as_ref() == Some(&e.path)) {
            ui.painter().rect(r, 10.0, P.bg, Stroke::new(1.0, P.line), StrokeKind::Inside);
            let mut c = child(ui, "text", r.shrink(10.0), Layout::top_down(Align::Min));
            c.shrink_clip_rect(r.shrink(6.0));
            c.add(Label::new(RichText::new(s).font(theme::mono(10.5)).color(P.soft)).extend().selectable(false));
        } else if e.kind.pictured() {
            self.face(ui, &e, r.shrink(4.0), if e.kind == Kind::App { 128 } else { 512 }, 0.0, 60.0);
        } else {
            kit::glyph_at(ui, e.kind.icon(), e.kind.tint(), Rect::from_center_size(r.center(), Vec2::splat(88.0)), 0.0);
        }
        ui.add_space(8.0);
        ui.add(Label::new(RichText::new(&e.name).font(theme::semibold(14.5)).color(P.strong)).wrap_mode(TextWrapMode::Wrap));
        ui.add_space(2.0);
        if !e.dir && disk::trick(&e.name) {
            ui.add(Label::new(RichText::new(self.t.tx("Cuidado: é um programa com nome de outro tipo de arquivo.", "Careful: this is a program with the name of another kind of file.")).size(12.0).color(P.bad)).wrap());
            ui.add_space(4.0);
        }
        let mut rows = vec![(self.t.tx("Tipo", "Kind"), self.kind(&e))];
        if e.dir {
            let w = self.look.weight.filter(|_| self.look.path.as_ref() == Some(&e.path));
            rows.push((self.t.tx("Tamanho", "Size"), w.map_or("…".into(), |w| self.t.bytes(w.2 as f64))));
            rows.push((self.t.tx("Dentro", "Inside"), w.map_or("…".into(), |w| format!("{} {}, {} {}", w.0, self.t.tx("arquivos", "files"), w.1, self.t.tx("pastas", "folders")))));
        } else {
            rows.push((self.t.tx("Tamanho", "Size"), self.t.bytes(e.size as f64)));
        }
        rows.push((self.t.tx("Modificado", "Changed"), e.when(&self.t)));
        if !e.inside.is_empty() {
            rows.push((self.t.tx("Pasta", "Folder"), e.inside.clone())); // of a search: beside a long name it does not fit
        }
        for (k, v) in rows {
            let (r, _) = ui.allocate_exact_size(vec2(wide, 21.0), Sense::hover());
            say(ui, k, FontId::proportional(12.0), P.muted, r.left_center(), 86.0);
            say(ui, &v, FontId::proportional(12.0), P.text, r.left_center() + vec2(86.0, 0.0), wide - 86.0);
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            if ui::act(ui, "ExternalLink", self.t.tx("Abrir", "Open"), true).clicked() {
                acts.push(Act::Open);
            }
            if self.here().packed {
                if ui::act(ui, "FolderOpen", self.t.tx("Extrair para…", "Extract to…"), true).clicked() {
                    acts.push(Act::UnpackTo);
                }
                return;
            }
            if !e.dir && pack::opens(&e.name) && ui::act(ui, "FolderOpen", self.t.tx("Extrair", "Extract"), true).clicked() {
                acts.push(Act::Unpack(To::Folder));
            }
            if self.code.is_some() && (e.dir || matches!(e.kind, Kind::Code | Kind::Text)) && ui::act(ui, "Code", "VS Code", true).clicked() {
                acts.push(Act::Code);
            }
        });
    }

    fn foot(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let t = self.here();
        let small = |s: String, c| RichText::new(s).size(11.5).color(c);
        let n = t.shown.len();
        if t.dir.is_some() {
            ui.label(small(format!("{n} {}", if n == 1 { self.t.tx("item", "item") } else { self.t.tx("itens", "items") }), P.muted));
            let (k, bytes) = t.chosen().fold((0, 0), |s, e| (s.0 + 1, s.1 + e.size));
            if k > 0 {
                let s = format!("{k} {}{}", if k == 1 { self.t.tx("escolhido", "chosen") } else { self.t.tx("escolhidos", "chosen") }, if bytes > 0 { format!(", {}", self.t.bytes(bytes as f64)) } else { String::new() });
                ui.label(small(s, P.text));
            }
            if let Some(b) = &t.branch {
                ui::icon(ui, "Github", 12.0, P.sky);
                ui.label(small(b.clone(), P.sky));
            }
        }
        if self.busy > 0 {
            ui::spinner(ui);
            if let Some((j, name)) = self.jobs.first() {
                ui.label(small(format!("{name}, {}%", j.part.load(std::sync::atomic::Ordering::Relaxed)), P.text));
                if ui::small(ui, self.t.tx("Parar", "Stop")).clicked() {
                    acts.push(Act::Stop);
                }
            } else {
                ui.label(small(self.t.tx("Trabalhando…", "Working…").into(), P.text));
            }
        }
        // never without saying so: what cannot be seen is where bad things hide
        if self.prefs.hide && t.dir.is_some() {
            ui::icon(ui, "EyeOff", 13.0, P.warn);
            ui.label(small(self.t.tx("Arquivos ocultos fora da vista", "Hidden files out of sight").into(), P.warn));
            if ui::small(ui, self.t.tx("Mostrar", "Show them")).clicked() {
                acts.push(Act::Hidden);
            }
        }
        let t = self.here();
        let drive = t.dir.as_ref().and_then(|d| self.drives.iter().find(|x| d.starts_with(&x.root)));
        if let Some(d) = drive.filter(|_| ui.available_width() > 130.0) {
            let s = format!("{} {} {}", self.t.bytes(d.free as f64), self.t.tx("livres em", "free on"), d.root.display().to_string().trim_end_matches('\\'));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(small(s, P.muted)));
        }
    }

    fn toast(&mut self, ui: &mut Ui, sheet: Rect, acts: &mut Vec<Act>) {
        let now = ui.input(|i| i.time);
        let on = self.toast.as_ref().is_some_and(|t| now < t.2);
        let k = motion::on(ui.ctx(), Id::unique("toast"), on, motion::BASE);
        let Some((text, undo, until)) = self.toast.clone() else { return };
        if on {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64((until - now).max(0.02)));
        } else if k <= 0.0 {
            self.toast = None;
            return;
        }
        Area::new(Id::unique("toast-area")).order(Order::Foreground).pivot(Align2::CENTER_BOTTOM).fixed_pos(pos2(sheet.center().x, sheet.bottom() - 16.0 + 14.0 * (1.0 - k))).show(ui.ctx(), |ui| {
            ui.multiply_opacity(k);
            Frame::new().fill(P.raised).stroke(Stroke::new(1.0, P.line_strong)).corner_radius(12).inner_margin(Margin::symmetric(14, 9)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let g = text_in(ui, text.trim(), theme::medium(12.5), P.strong, sheet.width() - if undo { 170.0 } else { 80.0 }, 6);
                    let (r, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
                    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, text.trim()));
                    ui.painter().galley(r.min, g, P.strong);
                    if undo && ui::small(ui, self.t.tx("Desfazer", "Undo")).clicked() {
                        acts.push(Act::Undo);
                    }
                });
            });
        });
    }

    /// Files in the hand of the person, inside the window, and the ones that came from another.
    pub fn dragging(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let ctx = ui.ctx().clone();
        {
            let mut g = self.guests.lock().unwrap_or_else(|e| e.into_inner());
            g.to = self.over.clone().filter(|t| !g.files.iter().any(|f| t.starts_with(f)));
            if let Some(moves) = g.drop.take() {
                let g = std::mem::take(&mut *g);
                match (g.to, g.held, g.wrong) {
                    (_, _, Some(why)) => acts.push(Act::Unhanded(why)),
                    (Some(to), Some(h), _) => acts.push(Act::Take(h, to)),
                    (Some(to), None, _) => acts.push(Act::Drop(g.files, to, moves)),
                    // nobody will take what was written for this
                    _ => _ = loose::home(&g.files).map(|d| loose::leave(&d)),
                }
            }
        }
        let Some(l) = self.drag.clone() else { return };
        let (at, down, ctrl, shift) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down(), i.modifiers.ctrl, i.modifiers.shift));
        // another window may be in front of this one, right there or after Alt+Tab: the file is for that one
        let Some(p) = at.filter(|p| ctx.content_rect().contains(*p) && shell::under(self.window)) else {
            // Windows stops this window while it carries: one more picture first, without the name beside the mouse
            if !down {
                self.drag = None;
            } else if std::mem::replace(&mut self.out, true) {
                self.carry(&l);
            } else {
                ctx.request_repaint();
            }
            return;
        };
        self.out = false;
        let to = self.over.clone().filter(|t| !l.iter().any(|f| t.starts_with(f) || f.parent() == Some(t) && !ctrl));
        let moves = !loaned(&l[0]) && to.as_ref().is_some_and(|t| shell::moves(&l[0], t, ctrl, shift));
        if !down {
            self.drag = None;
            if let Some(t) = to {
                acts.push(Act::Drop(l, t, moves));
            }
            return;
        }
        ctx.set_cursor_icon(if to.is_none() { CursorIcon::Grabbing } else if moves { CursorIcon::Move } else { CursorIcon::Copy });
        let what = if l.len() == 1 { named(&l[0]) } else { format!("{} {}", l.len(), self.t.tx("itens", "items")) };
        let s = to.map_or(what.clone(), |t| format!("{} {}", if moves { self.t.tx("Mover para", "Move to") } else { self.t.tx("Copiar para", "Copy to") }, named(&t)));
        let paint = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("hand")));
        let g = text_in(ui, &s, theme::medium(12.5), P.strong, 260.0, 1);
        let r = Rect::from_min_size(p + vec2(14.0, 12.0), g.size() + vec2(24.0, 14.0));
        paint.rect(r, 10.0, P.raised, Stroke::new(1.0, P.corona.gamma_multiply(0.6)), StrokeKind::Inside);
        paint.galley(r.min + vec2(12.0, 7.0), g, P.strong);
        ctx.request_repaint();
    }
}

/// A small button that stays lit while it is on.
fn toggle(ui: &mut Ui, icon: &'static str, name: &str, on: bool) -> bool {
    let r = ui::icon_button(ui, icon, name);
    let k = motion::on(ui.ctx(), Id::unique(("toggle", icon)), on, motion::BASE);
    if k > 0.0 {
        ui.painter().rect_filled(Rect::from_center_size(pos2(r.rect.center().x, r.rect.bottom() + 1.0), vec2(14.0 * k, 2.0)), 1.0, P.corona);
    }
    r.clicked()
}
fn label(ui: &mut Ui, s: &str) {
    ui.add_space(10.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    say(ui, s, theme::medium(11.5), P.muted, r.left_center() + vec2(10.0, 0.0), r.width());
}
const MENU: f32 = 268.0;
/// One line of a menu, with its shortcut.
fn line(ui: &mut Ui, icon: &'static str, name: &str, keys: &str, acts: &mut Vec<Act>, act: Act) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::MenuItem, true, name));
    let hot = motion::on(ui.ctx(), resp.id, resp.hovered() || resp.has_focus(), motion::FAST);
    ui.painter().rect_filled(r, 7.0, P.raised.lerp_to_gamma(P.line_strong, 0.4).gamma_multiply(hot));
    let ink = P.text.lerp_to_gamma(P.strong, hot);
    if !icon.is_empty() {
        icon_at(ui, icon, pos2(r.left() + 16.0, r.center().y), 14.0, P.soft.lerp_to_gamma(P.corona, hot));
    }
    say(ui, name, theme::medium(12.5), ink, pos2(r.left() + 32.0, r.center().y), r.width() - 40.0);
    if !keys.is_empty() {
        let g = text_in(ui, keys, theme::mono(10.5), P.muted, 120.0, 1);
        ui.painter().galley(pos2(r.right() - 10.0 - g.size().x, r.center().y - g.size().y / 2.0), g, P.muted);
    }
    if resp.clicked() {
        acts.push(act);
        ui.close();
    }
}
/// A line that opens others beside it.
fn more(ui: &mut Ui, icon: &'static str, name: &str, inside: impl FnOnce(&mut Ui)) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::MenuItem, true, name));
    let open = containers::menu::MenuState::from_ui(ui, |s, _| s.open_item == Some(containers::menu::SubMenu::id_from_widget_id(resp.id)));
    let hot = motion::on(ui.ctx(), resp.id, open || resp.hovered() || resp.has_focus(), motion::FAST);
    ui.painter().rect_filled(r, 7.0, P.raised.lerp_to_gamma(P.line_strong, 0.4).gamma_multiply(hot));
    icon_at(ui, icon, pos2(r.left() + 16.0, r.center().y), 14.0, P.soft.lerp_to_gamma(P.corona, hot));
    say(ui, name, theme::medium(12.5), P.text.lerp_to_gamma(P.strong, hot), pos2(r.left() + 32.0, r.center().y), r.width() - 56.0);
    ui::chevron(ui, pos2(r.right() - 14.0, r.center().y), 0.0, P.muted.lerp_to_gamma(P.corona, hot));
    containers::menu::SubMenu::new().show(ui, &resp, |ui| {
        ui.set_width(MENU - 28.0);
        inside(ui);
    });
}
/// The parts of `disk::part`.
fn part_name(t: &dh_core::i18n::I18n, by: By, part: u8) -> &str {
    let l: &[(&str, &str)] = match by {
        By::Name => &[("0 a 9", "0 to 9"), ("A a H", "A to H"), ("I a P", "I to P"), ("Q a Z", "Q to Z"), ("Outros", "Others")],
        By::Time => &[("Hoje", "Today"), ("Ontem", "Yesterday"), ("No começo desta semana", "Earlier this week"), ("Na semana passada", "Last week"), ("No começo deste mês", "Earlier this month"), ("No mês passado", "Last month"), ("No começo deste ano", "Earlier this year"), ("Há muito tempo", "A long time ago")],
        By::Kind => &[("Pastas", "Folders"), ("Imagens", "Pictures"), ("Vídeos", "Videos"), ("Áudio", "Audio"), ("Compactados", "Archives"), ("Código", "Code"), ("Textos", "Texts"), ("Programas", "Programs"), ("Discos", "Disc images"), ("Outros", "Others")],
        By::Size => &[("Pastas", "Folders"), ("Vazios", "Empty"), ("Até 16 KB", "Up to 16 KB"), ("16 KB a 1 MB", "16 KB to 1 MB"), ("1 a 128 MB", "1 to 128 MB"), ("128 MB a 1 GB", "128 MB to 1 GB"), ("1 a 4 GB", "1 to 4 GB"), ("Mais de 4 GB", "Over 4 GB")],
    };
    l.get(part as usize).map_or("", |(pt, en)| t.tx(pt, en))
}
/// How full it is, when that is known.
fn used(d: &crate::disk::Drive) -> Option<f32> {
    (!d.shut).then(|| 1.0 - d.free as f32 / d.all.max(1) as f32)
}
fn drive_name(t: &dh_core::i18n::I18n, d: &crate::disk::Drive) -> String {
    let l = d.root.display().to_string();
    format!("{} ({})", if d.name.is_empty() { t.tx("Disco local", "Local disk") } else { &d.name }, l.trim_end_matches('\\'))
}
/// In the language of the person: on the disk most of them are in English.
fn place_name(t: &dh_core::i18n::I18n, icon: &str, p: &Path) -> String {
    match icon {
        "Monitor" => t.tx("Área de trabalho", "Desktop").into(),
        "Download" => "Downloads".into(),
        "FileText" => t.tx("Documentos", "Documents").into(),
        "Image" => t.tx("Imagens", "Pictures").into(),
        "Film" => t.tx("Vídeos", "Videos").into(),
        "Music" => t.tx("Músicas", "Music").into(),
        _ => named(p),
    }
}
/// Its place, without the beginning that all of them have.
fn short(d: &Path) -> String {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    match home.and_then(|h| d.strip_prefix(h).ok().map(|r| r.display().to_string())) {
        Some(r) if !r.is_empty() => format!("~\\{r}"),
        _ => d.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn groups_have_their_places() {
        let l = Lay::new(3, vec2(100.0, 50.0), 9, &[(0, 0), (4, 4)]);
        assert_eq!((l.spot(0).top(), l.spot(3).top(), l.spot(4).top()), (6.0 + PART, 56.0 + PART, 106.0 + 2.0 * PART));
        assert_eq!((l.spot(4).left(), l.spot(5).left()), (10.0, 110.0));
        assert_eq!(l.seen(0.0, 50.0), [0..3]);
        assert_eq!(l.seen(0.0, 1e6), [0..4, 4..9]);
        assert_eq!([(0, true), (1, true), (3, true), (4, false), (5, false), (8, true), (6, true)].map(|(n, d)| l.beside(n, d)), [3, 3, 4, 3, 3, 8, 8]);
        assert_eq!(Lay::new(1, vec2(100.0, 34.0), 0, &[]).seen(0.0, 100.0), []);
    }
}
