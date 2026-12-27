//! Text in pictures: the picture at the left, with the words that were recognised, and its text at the right.
use crate::recognize::{self, Can, Flow, Options, Piece, Source, Word};
use crate::{desk, img, sketch, tesseract};
use dh_core::theme::P;
use dh_core::ui::{self, Ask, Job};
use dh_core::{Cx, i18n::I18n, motion, settings, sys, work::Stream};
use eframe::emath::GuiRounding;
use eframe::egui::text::CCursor;
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{self, Align, Color32, ColorImage, Context, Event, Id, Layout, Rect, Response, Role, ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, WidgetInfo, pos2, text_selection::CCursorRange, vec2};
use std::ops::Range;
use std::path::PathBuf;

/// How the reading goes.
#[derive(Clone, Default, PartialEq)]
enum Now {
    /// What is on the screen is what there is.
    #[default]
    Rest,
    Busy,
    /// It was read, and there is nothing written in it.
    Empty,
    /// The person stopped it.
    Stopped,
    Failed(String),
    /// The chosen language is not on this PC, and nobody asked to download it yet: its size.
    Download(u64),
}

/// A picture that was read, or a page of a PDF.
struct Seen {
    size: [u32; 2],
    /// To show it again.
    packed: Vec<u8>,
    words: Vec<Word>,
    /// Where its text begins in the whole, in characters.
    from: usize,
}

/// The three ways to bring a picture.
#[derive(Clone, Copy)]
enum Way {
    Choose,
    Paste,
    Capture,
}

#[derive(Default)]
pub struct Page {
    o: Options,
    can: Option<Can>,
    /// What this PC can read with and, the first time, the options of the last time.
    look: Job<(Can, Option<Options>)>,
    ask: Ask<PathBuf>,
    /// To read as soon as it is known with what.
    next: Option<Source>,
    work: Stream<Piece>,
    now: Now,
    /// What was there before this reading, for one that comes to nothing.
    was: Now,
    /// What "read again" reads.
    source: Option<Source>,
    name: String,
    sheets: Vec<Seen>,
    /// Pages of the document, also the ones that are still to come.
    of: usize,
    /// The page on the screen, and whether it goes along with the reading.
    at: usize,
    follow: bool,
    tex: Option<TextureHandle>,
    turn: Job<(usize, Option<ColorImage>)>,
    loading: Option<(String, u64, u64)>,
    out: String,
    /// What the recognizer gave: `out` differs once the person corrects it.
    got: String,
    /// The corrected text that another reading replaced.
    before: Option<String>,
    /// How much of `out` is still as it was read.
    same: Same,
    sure: Option<u8>,
    /// The text came with the PDF: nothing was recognised.
    own: bool,
    error: Option<String>,
    /// When "paste" was clicked: the clipboard answers later, or not at all.
    asked: Option<f64>,
    /// The place of the text to go to.
    goal: Option<Range<usize>>,
    /// Where the text cursor was, to see it move.
    cursor: Option<usize>,
    /// The window about the languages of Windows.
    others: bool,
}

/// Characters that are equal at the start and at the end of two texts, and how many each text has.
#[derive(Clone, Copy, Default)]
struct Same {
    start: usize,
    end: usize,
    was: usize,
    is: usize,
}
impl Same {
    fn of(got: &str, out: &str) -> Self {
        let start = got.chars().zip(out.chars()).take_while(|(a, b)| a == b).count();
        let (was, is) = (got.chars().count(), out.chars().count());
        let end = got.chars().rev().zip(out.chars().rev()).take(was.min(is) - start).take_while(|(a, b)| a == b).count();
        Self { start, end, was, is }
    }
    /// Where characters of the first text are in the second one; not when somebody wrote there.
    fn moved(self, r: Range<usize>) -> Option<Range<usize>> {
        if r.is_empty() {
            None
        } else if r.end <= self.start {
            Some(r)
        } else if r.start + self.end >= self.was {
            Some(r.start + self.is - self.was..r.end + self.is - self.was)
        } else {
            None
        }
    }
}

const FIELD: &str = "ocr-text";

impl Page {
    /// Another text on the screen. One the person had corrected is kept aside.
    fn put(&mut self, s: String) {
        let old = std::mem::replace(&mut self.out, s.clone());
        if old != self.got && !old.trim().is_empty() && old != s {
            self.before = Some(old);
        }
        self.got = s;
        self.same = Same::of(&self.got, &self.out);
    }

    fn begin(&mut self, s: Source, ctx: &Context, t: &I18n) {
        self.error = None;
        if self.can.is_none() {
            self.next = Some(s); // it starts in a moment, when it is known what there is to read with
            return;
        }
        let was = std::mem::replace(&mut self.now, Now::Busy);
        if was != Now::Busy {
            self.was = was;
        }
        self.loading = None;
        let (o, t) = (self.o.clone(), t.clone());
        self.work.start(ctx, move |out| recognize::go(s, &o, &t, out));
    }
    /// Reads what is on the screen once more. `ask`: a language that is not here waits for the person.
    fn again(&mut self, ctx: &Context, t: &I18n, ask: bool) {
        let size = self.can.as_ref().map_or(0, |c| c.to_load(&self.o));
        if ask && size > 0 {
            self.work.stop();
            self.now = Now::Download(size);
        } else if let Some(s) = self.source.clone() {
            self.begin(s, ctx, t);
        }
    }

    fn arrive(&mut self, ctx: &Context, t: &I18n) {
        if self.can.is_none() && !self.look.running() {
            self.look.start(ctx, || (Can::look(), Some(settings::load("ocr"))));
        }
        match self.look.poll() {
            Some(Ok((can, saved))) => {
                if let Some(o) = saved {
                    self.o = o;
                }
                self.o.fit(&can);
                self.can = Some(can);
            }
            Some(Err(())) => self.can = Some(Can::default()),
            None => {}
        }
        if self.can.is_some() && let Some(s) = self.next.take() {
            self.begin(s, ctx, t);
        }
        if let Some(p) = self.ask.poll() {
            self.begin(Source::File(p), ctx, t);
        }
        if let Some(Ok((n, Some(i)))) = self.turn.poll() && n < self.sheets.len() {
            self.show_sheet(n, i, ctx);
        }
        let busy = self.work.running();
        for p in self.work.poll() {
            self.piece(p, ctx);
        }
        if busy && !self.work.running() && self.now == Now::Busy {
            self.now = if self.work.died() {
                Now::Failed(t.tx("A leitura parou por um erro interno.", "Reading stopped on an internal error.").into())
            } else if self.out.is_empty() {
                Now::Empty
            } else {
                Now::Rest
            };
        }
    }
    fn piece(&mut self, p: Piece, ctx: &Context) {
        match p {
            Piece::Open(name, s) => {
                (self.name, self.source) = (name, Some(s));
                self.sheets.clear();
                self.put(String::new()); // the text of the picture before is not of this one
                (self.sure, self.own, self.follow, self.tex) = (None, false, true, None);
            }
            Piece::Sheet(s) => {
                self.of = s.of;
                self.sheets.push(Seen { size: s.size, packed: s.packed, words: vec![], from: 0 });
                if self.follow {
                    self.show_sheet(s.n, s.small, ctx);
                }
            }
            Piece::Loading(l) => {
                if l.is_none() && let Some(c) = &mut self.can {
                    // it is on this PC now
                    let n = tesseract::LANGS.iter().position(|l| l.0 == self.o.tess_lang);
                    n.and_then(|n| c.missing.get_mut(n)).into_iter().for_each(|m| *m = 0);
                }
                self.loading = l;
            }
            Piece::Read(f) => {
                self.loading = None;
                let words = |s: &Seen| s.words.iter().filter(|w| w.sure.is_some()).count() as f32;
                let old: f32 = self.sheets.iter().map(words).sum();
                let Some(last) = self.sheets.last_mut() else { return };
                last.words = f.words;
                if self.of > 1 && !self.got.is_empty() {
                    if !f.text.is_empty() {
                        last.from = self.got.chars().count() + 2;
                        self.got += &format!("\n\n{}", f.text);
                        self.out.clone_from(&self.got);
                        self.same = Same::of(&self.got, &self.out);
                    }
                    // of all the pages, by how much is written in each one
                    let new = words(last);
                    self.sure = self.sure.zip(f.sure).map(|(a, b)| ((f32::from(a) * old + f32::from(b) * new) / (old + new)).round() as u8).or(self.sure).or(f.sure);
                } else {
                    last.from = 0;
                    self.sure = f.sure;
                    self.put(f.text);
                }
            }
            Piece::Own(s) => {
                self.own = true;
                self.put(s);
            }
            Piece::Nothing => self.now = std::mem::take(&mut self.was),
            Piece::Closed(e) => {
                self.now = std::mem::take(&mut self.was);
                self.error = Some(e);
            }
            Piece::Fail(e) => self.now = Now::Failed(e),
        }
    }
    fn show_sheet(&mut self, n: usize, i: ColorImage, ctx: &Context) {
        // much larger than the place it has: without its smaller copies the letters would flicker
        let o = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
        (self.at, self.tex) = (n, Some(ctx.load_texture("ocr", i, o)));
    }
    fn turn_to(&mut self, n: usize, ctx: &Context) {
        if let Some(s) = self.sheets.get(n).filter(|s| n != self.at && !s.packed.is_empty()) && !self.turn.running() {
            let b = s.packed.clone();
            self.turn.start(ctx, move || (n, recognize::unpack(&b)));
        }
    }

    /// What comes from outside the page: a file let go, a picture pasted.
    fn take(&mut self, ui: &Ui, t: &I18n) {
        let ctx = ui.ctx();
        if let Some(p) = desk::dropped(ui) {
            self.begin(Source::File(p), ctx, t);
        }
        let pasted = ctx.input(|i| i.events.iter().find_map(|e| if let Event::PasteImage(p) = e { Some(p.clone()) } else { None }));
        if let Some(p) = pasted {
            self.asked = None;
            self.begin(Source::Pasted((*p).clone()), ctx, t);
        }
        let Some(from) = self.asked else { return };
        // words in the clipboard are not for the field below, which may be in use
        let words = ctx.input_mut(|i| {
            let n = i.events.len();
            i.events.retain(|e| !matches!(e, Event::Paste(_)));
            n != i.events.len()
        });
        let late = ui.input(|i| i.time) - from > 0.6;
        if words || late {
            self.asked = None;
            self.error = Some(if words {
                t.tx("A área de transferência tem um texto, não uma imagem.", "The clipboard has a text, not a picture.")
            } else {
                t.tx("Não há imagem na área de transferência. Win+Shift+S copia um pedaço da tela.", "There is no picture in the clipboard. Win+Shift+S copies a piece of the screen.")
            }.into());
        } else {
            ctx.request_repaint_after_secs(0.1);
        }
    }
    fn bring(&mut self, w: Way, ui: &Ui, t: &I18n) {
        let ctx = ui.ctx();
        match w {
            Way::Choose => {
                let kind = t.tx("Imagem ou PDF", "Picture or PDF");
                let all: Vec<&str> = [img::NATIVE, &["pdf"], img::RAW, img::OTHER].concat();
                self.ask.open(ctx, move |d| d.add_filter(kind, &all).pick_file());
            }
            Way::Paste => {
                self.error = None;
                self.asked = Some(ui.input(|i| i.time));
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            }
            Way::Capture => {
                let help = t.tx("Arraste para marcar a área do texto. Esc ou o botão direito cancela.", "Drag to mark the area with the text. Esc or the right button cancels.");
                self.begin(Source::Screen(help.into()), ctx, t);
            }
        }
    }

    /// Nothing open yet: the three ways, each one with a drawing of what it does.
    fn ways(&self, ui: &mut Ui, t: &I18n) -> Option<Way> {
        let all = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), desk::room(ui, desk::DOCK)));
        let (big, side) = desk::split(all, 0.64);
        let half = ((side.height() - 10.0) / 2.0).round();
        let tint = ui::here(ui.ctx()).tint;
        let mut go = None;
        let card = |ui: &mut Ui, r: Rect, title: &str, size: f32, line: &str, draw: &dyn Fn(&Ui, Rect, f32, f32)| {
            motion::staged(ui, |ui| {
                let resp = ui.interact(r, ui.scope_id().with(title), Sense::click());
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{title}. {line}")));
                let hot = ui::surface(ui, r, &resp, tint, false);
                let move_ = motion::on(ui.ctx(), resp.id.with("go"), resp.hovered() || resp.has_focus(), 0.5);
                let top = desk::words(ui, r, title, size, line, hot);
                draw(ui, Rect::from_min_max(r.min + vec2(22.0, 18.0), pos2(r.right() - 22.0, top - 14.0)), hot, move_);
                resp.clicked()
            })
        };
        if card(ui, big, t.tx("Solte uma imagem ou um PDF aqui", "Drop a picture or a PDF here"), 17.0, t.tx("Ou clique para escolher: foto, print, RAW, documento escaneado", "Or click to choose one: photo, screenshot, RAW, scanned document"), &|ui, r, hot, go| {
            desk::dashes(ui, big, hot);
            sketch::read(ui, r.shrink2(vec2(14.0, 8.0)), tint, go);
        }) {
            go = Some(Way::Choose);
        }
        if card(ui, side.with_max_y(side.top() + half), t.tx("Colar", "Paste"), 14.5, t.tx("Um print ou uma imagem copiada", "A screenshot or a copied picture"), &|ui, r, _, go| sketch::keys(ui, r, tint, go)) {
            go = Some(Way::Paste);
        }
        if card(ui, side.with_min_y(side.bottom() - half), t.tx("Capturar da tela", "Capture the screen"), 14.5, t.tx("Marque um pedaço e ele é lido na hora", "Mark a piece and it is read at once"), &|ui, r, _, go| sketch::screen(ui, r, tint, go)) {
            go = Some(Way::Capture);
        }
        ui.allocate_rect(all, Sense::hover());
        go
    }

    /// The picture, with a box on each word that was recognised.
    fn picture(&mut self, ui: &mut Ui, t: &I18n) {
        let area = ui.available_rect_before_wrap();
        let Some(tex) = self.tex.clone() else {
            ui::skeleton(ui, area.size() - vec2(0.0, 4.0));
            return;
        };
        let (size, ppp) = (tex.resolution_vec2(), ui.pixels_per_point());
        let most = 2.0 / ppp; // a small piece of the screen stays sharp
        let mut k = (area.width() / size.x).min((area.height() - 16.0) / size.y).min(most);
        // a long strip, a whole conversation: as wide as it fits, and it scrolls
        if size.x * k < area.width() * 0.5 && size.x * k < size.x * most {
            k = (area.width() / size.x).min(most);
        }
        let tint = ui::here(ui.ctx()).tint;
        let busy = self.now == Now::Busy && self.at + 1 == self.sheets.len();
        let cursor = self.cursor.filter(|_| ui.ctx().memory(|m| m.has_focus(Id::unique(FIELD))));
        let mut chosen = None;
        ScrollArea::vertical().id_salt(("ocr-picture", self.at)).auto_shrink(false).show(ui, |ui| {
            let (all, _) = ui.allocate_exact_size(vec2(area.width(), (size.y * k + 16.0).max(area.height())), Sense::hover());
            let r = Rect::from_center_size(all.center(), size * k).round_to_pixels(ppp);
            egui::Image::new(&tex).corner_radius(4).paint_at(ui, r);
            // the picture takes the click: the place of a word is only there once the mouse is over it
            let seen = ui.interact(r, ui.scope_id().with("picture"), Sense::CLICK);
            seen.widget_info(|| WidgetInfo::labeled(Role::Image, true, &self.name));
            let Some(sheet) = self.sheets.get(self.at) else { return };
            // after the light went down, the words appear in the same order
            let come = motion::enter(ui.ctx(), ui.scope_id().with(("words", self.at, sheet.words.len(), busy)), 0.5);
            let mouse = ui.input(|i| i.pointer.hover_pos()).filter(|p| seen.contains_pointer() && r.contains(*p));
            let place = |w: &Word| Rect::from_min_max(r.lerp_inside(w.r.min.to_vec2()), r.lerp_inside(w.r.max.to_vec2())).expand2(vec2(1.0, 2.0));
            let over = mouse.and_then(|m| sheet.words.iter().position(|w| place(w).contains(m)));
            for (n, w) in sheet.words.iter().enumerate() {
                let b = place(w);
                if !ui.is_rect_visible(b) {
                    continue;
                }
                let v = ((come * 1.6 - w.r.center().y) * 2.5).clamp(0.0, 1.0);
                let c = trust(w.sure).unwrap_or(tint);
                let here = || cursor.is_some_and(|c| self.same.moved(sheet.from + w.at.start..sheet.from + w.at.end).is_some_and(|r| (r.start..=r.end).contains(&c)));
                let (fill, edge) = if over == Some(n) || here() { (0.30, P.corona) } else { (0.13, c.gamma_multiply(0.42 * v)) };
                ui.painter().rect(b, 2.0, c.gamma_multiply(fill * v), Stroke::new(1.0, edge), StrokeKind::Inside);
            }
            if let Some(w) = over.and_then(|n| sheet.words.get(n)) {
                let resp = ui.interact(place(w), ui.scope_id().with(("word", over)), Sense::hover());
                resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &w.text));
                resp.on_hover_ui(|ui| {
                    // as it is in the picture, large enough to compare
                    let part = Rect::from_min_max((w.r.min - vec2(5.0, 4.0) / size).max(pos2(0.0, 0.0)), (w.r.max + vec2(5.0, 4.0) / size).min(pos2(1.0, 1.0)));
                    let px = part.size() * size;
                    let (at, _) = ui.allocate_exact_size(px * (44.0 / px.y).min(340.0 / px.x).min(3.0), Sense::hover());
                    egui::Image::new(&tex).uv(part).corner_radius(3).paint_at(ui, at);
                    ui.label(egui::RichText::new(&w.text).font(dh_core::theme::semibold(15.0)).color(P.strong));
                    if let Some(n) = w.sure {
                        ui::help(ui, &t.t("ocr.confidence").replace("{n}", &n.to_string()));
                    }
                });
                if seen.clicked() {
                    chosen = self.same.moved(sheet.from + w.at.start..sheet.from + w.at.end);
                }
            }
            if busy {
                let go = if motion::flows(ui.ctx()) {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
                    (ui.input(|i| i.time) * 0.55 % 1.0) as f32
                } else {
                    0.6
                };
                sketch::beam(ui, r, r.top() + (r.height() + 60.0) * go, 60.0, tint);
            }
        });
        if chosen.is_some() {
            self.goal = chosen; // the word, chosen in the text to be corrected
        }
    }

    fn text(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let id = Id::unique(FIELD);
        let busy = self.now == Now::Busy;
        if self.out.is_empty() && self.got.is_empty() && self.now != Now::Rest {
            if busy {
                ui.add_space(14.0);
                for w in [0.72, 0.94, 0.86, 0.60, 0.90, 0.78, 0.42] {
                    ui::skeleton(ui, vec2(ui.available_width() * w, 13.0));
                    ui.add_space(3.0);
                }
                return;
            }
            return self.nothing(ui, t);
        }
        if let Now::Failed(e) = &self.now {
            ui.add_space(8.0);
            ui::notice(ui, P.bad, e);
        } else if let Now::Download(size) = self.now {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui::act(ui, "Download", t.tx("Baixar e ler", "Download and read"), true).clicked() {
                    self.again(&ctx, t, false);
                }
                ui::help(ui, &self.language(t, size));
            });
        }
        if self.own && !busy {
            // a page in the middle may be a photo, and the text of the PDF knows nothing of it
            let line = Rect::from_min_size(pos2(ui.max_rect().left(), ui.max_rect().bottom() - 34.0), vec2(ui.available_width(), 34.0));
            let mut foot = ui.new_child(egui::UiBuilder::new().id_salt("own").max_rect(line).layout(Layout::left_to_right(Align::Center)));
            ui::icon(&mut foot, "FileText", 14.0, P.muted);
            ui::help(&mut foot, t.tx("Este texto já vinha no PDF.", "This text came with the PDF."));
            if ui::small(&mut foot, t.tx("Ler as páginas como imagem", "Read the pages as pictures")).on_hover_text(t.tx("Para um PDF com páginas escaneadas", "For a PDF with scanned pages")).clicked() {
                self.again(&ctx, t, true);
            }
            ui.set_max_height(ui.available_height() - 38.0);
        }
        if busy {
            ui.multiply_opacity(0.55); // still the text of the last reading
        }
        // the click that chose the word also takes the keyboard from the text, and with it the selection
        let goal = if ui.input(|i| i.pointer.any_pressed() || i.pointer.any_released()) { ctx.request_repaint(); None } else { self.goal.take() };
        if let Some(r) = &goal {
            let mut s = TextEditState::load(&ctx, id).unwrap_or_default();
            s.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(r.start), CCursor::new(r.end))));
            s.store(&ctx, id);
            ctx.memory_mut(|m| m.request_focus(id));
        }
        let o = desk::field(ui, id, &mut self.out, t.tx("O texto aparece aqui.", "The text appears here."), !busy, goal.map(|r| r.start), &[]);
        if o.response.changed() {
            self.same = Same::of(&self.got, &self.out);
        }
        let cursor = o.cursor_range.map(|c| c.primary.index.0);
        if cursor != self.cursor {
            self.cursor = cursor;
            // the page of the PDF goes along with the text
            let page = cursor.and_then(|c| self.sheets.iter().rposition(|s| self.same.moved(s.from..s.from + 1).is_some_and(|r| r.start <= c)));
            if let Some(n) = page.filter(|_| !busy) {
                self.turn_to(n, &ctx);
            }
        }
    }
    fn language(&self, t: &I18n, size: u64) -> String {
        let name = tesseract::LANGS.iter().find(|l| l.0 == self.o.tess_lang).map_or("", |l| t.t(l.1));
        format!("{name}: {}, {}", t.bytes(size as f64), t.tx("uma vez só. A imagem não sai deste PC.", "only once. The picture never leaves this PC."))
    }
    /// No text: why, and what can be done.
    fn nothing(&mut self, ui: &mut Ui, t: &I18n) {
        ui.add_space(((ui.available_height() - 250.0) / 2.0).max(0.0));
        let retry = t.tx("Ler de novo", "Read again");
        let (icon, title, text, (act, word)) = match &self.now {
            Now::Empty => ("ScanText", t.tx("Nenhum texto nesta imagem", "No text in this picture"), t.tx("Se há texto nela, tente outro idioma ou outro reconhecedor abaixo.", "If there is text in it, try another language or another recognizer below.").to_string(), ("RefreshCw", retry)),
            Now::Stopped => ("Square", t.tx("Leitura parada", "Reading stopped"), String::new(), ("RefreshCw", retry)),
            Now::Failed(e) => ("AlertTriangle", t.tx("Não deu para ler", "It could not be read"), e.clone(), ("RefreshCw", retry)),
            Now::Download(size) => ("Download", t.tx("Falta baixar o idioma", "The language is not here yet"), self.language(t, *size), ("Download", t.tx("Baixar e ler", "Download and read"))),
            Now::Rest | Now::Busy => return,
        };
        let mut go = false;
        ui::empty(ui, icon, title, &text, |ui| go = ui::act(ui, act, word, true).clicked());
        if go {
            self.again(ui.ctx(), t, false);
        }
    }

    /// The line of options. True: something that changes the reading was changed.
    fn options(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(can) = self.can.clone() else {
            ui::spinner(ui);
            return;
        };
        let was = self.o.clone();
        let auto = t.tx("Layout automático", "Automatic layout");
        let wide = ((ui.available_width() - 330.0) / 3.0).clamp(112.0, 214.0);
        let list = |ui: &mut Ui, icon: &'static str, name: &str, now: &str, wide: f32, rows: &mut dyn FnMut(&mut Ui)| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
            ui::icon_at(ui, icon, r.center(), 15.0, P.muted);
            let r = ui.name_inputs(name, |ui| ui::combo(name.to_string()).width(wide).truncate().selected_text(now).show_ui(ui, |ui| {
                ui.set_min_width(290.0);
                rows(ui);
            }));
            r.response.on_hover_text(name);
        };
        let line = |ui: &mut Ui, id: &str, name: &str, about: &str, on: bool| -> Response { ui::row(ui, id, name, on, if about.is_empty() { 32.0 } else { 46.0 }, |ui| _ = ui::lines(ui, name, about)) };

        let windows = t.tx("OCR do Windows", "Windows OCR");
        list(ui, "Cpu", t.tx("Quem lê", "Who reads"), if self.o.tess { "Tesseract" } else { windows }, wide * 0.86, &mut |ui| {
            if line(ui, "windows", windows, t.tx("Rápido. Lê os idiomas instalados no Windows", "Fast. Reads the languages installed in Windows"), !self.o.tess).clicked() {
                self.o.tess = false;
            }
            let about = if can.tess { t.tx("Mais idiomas, e diz o quanto tem certeza. Mais lento", "More languages, and says how sure it is. Slower") } else { t.tx("Não veio nesta instalação do DarkHub", "It is missing from this DarkHub installation") };
            ui.add_enabled_ui(can.tess, |ui| if line(ui, "tesseract", "Tesseract", about, self.o.tess).clicked() {
                self.o.tess = true;
            });
        });
        if self.o.tess {
            let name = |l: &str| tesseract::LANGS.iter().find(|x| x.0 == l).map_or("--", |x| t.t(x.1));
            let now = name(&self.o.tess_lang);
            list(ui, "Languages", t.t("ocr.language"), now, wide, &mut |ui| for ((l, k), size) in tesseract::LANGS.iter().zip(&can.missing) {
                let about = if *size > 0 { format!("{} {}", t.tx("Baixa", "Downloads"), t.bytes(*size as f64)) } else { String::new() };
                let r = ui::row(ui, l, t.t(k), self.o.tess_lang == *l, 32.0, |ui| {
                    ui::at_right(ui, |ui| ui::help(ui, &about));
                    ui::lines(ui, t.t(k), "");
                });
                if r.clicked() {
                    self.o.tess_lang = (*l).into();
                }
            });
            let now = tesseract::LAYOUTS.iter().find(|x| x.0 == self.o.tess_layout && x.0 != 3).map_or(auto, |x| t.t(x.1));
            list(ui, "LayoutTemplate", t.t("ocr.layout"), now, wide, &mut |ui| for (n, k) in tesseract::LAYOUTS {
                if line(ui, k, t.t(k), "", self.o.tess_layout == n).clicked() {
                    self.o.tess_layout = n;
                }
            });
        } else {
            let now = can.langs.iter().find(|x| x.0 == self.o.lang).map_or(t.tx("Nenhum idioma", "No language"), |x| &x.1);
            list(ui, "Languages", t.t("ocr.language"), now, wide, &mut |ui| {
                for (tag, name) in &can.langs {
                    if line(ui, tag, name, "", self.o.lang == *tag).clicked() {
                        self.o.lang.clone_from(tag);
                    }
                }
                if line(ui, "others", t.tx("Outro idioma", "Another language"), t.tx("Como ler um que não está aqui", "How to read one that is not here"), false).clicked() {
                    self.others = true;
                }
            });
            let all = [
                (Flow::Auto, t.t("ocr.psm.auto"), t.tx("Percebe sozinho quando é uma tabela", "Sees by itself when it is a table")),
                (Flow::Columns, t.tx("Texto corrido", "Running text"), t.tx("Na ordem da leitura, coluna por coluna", "In reading order, column by column")),
                (Flow::Rows, t.tx("Tabela ou print", "Table or screenshot"), t.tx("Cada linha inteira. Cola em colunas numa planilha", "Each row whole. Pastes as columns in a spreadsheet")),
            ];
            let now = all.iter().find(|x| x.0 == self.o.flow && x.0 != Flow::Auto).map_or(auto, |x| x.1);
            list(ui, "LayoutTemplate", t.t("ocr.layout"), now, wide, &mut |ui| for (flow, name, about) in all {
                if line(ui, name, name, about, self.o.flow == flow).clicked() {
                    self.o.flow = flow;
                }
            });
        }
        let name = t.tx("Mais contraste", "More contrast");
        let why = t.tx("Clareia o fundo e aumenta letras pequenas antes de ler. Desligue se a imagem já é nítida e sai texto errado.", "Clears the background and enlarges small letters before reading. Turn it off when the picture is already sharp and the text comes out wrong.");
        ui::check(ui, &mut self.o.contrast, name).on_hover_text(why);
        if self.source.is_some() {
            ui::at_right(ui, |ui| if ui::act(ui, "RefreshCw", t.tx("Ler de novo", "Read again"), self.now != Now::Busy).clicked() {
                self.again(ui.ctx(), t, false);
            });
        }
        if was != self.o {
            settings::save_later("ocr", &self.o);
            // the text of a PDF does not depend on this, and nothing is downloaded just by looking at the options
            if !self.own {
                self.again(ui.ctx(), t, true);
            }
        }
    }

    /// How Windows gets another language, for who does not find theirs.
    fn languages(&mut self, ctx: &Context, t: &I18n) {
        // back from the settings of Windows: it may be there now
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::WindowFocused(true)))) {
            self.search(ctx);
        }
        let m = ui::modal(ctx, Id::unique("ocr-languages")).show(ctx, |ui| {
            ui.set_width(470.0);
            ui::section(ui, t.tx("Ler outro idioma", "Read another language"));
            ui.add(egui::Label::new(t.tx(
                "O Windows lê os idiomas instalados com reconhecimento de texto. Em Configurações, adicione o idioma e, nas opções dele, o recurso Reconhecimento óptico de caracteres. Um idioma de alfabeto latino também lê os outros, mas pode errar acentos.",
                "Windows reads the languages installed with text recognition. In Settings, add the language and, in its options, the Optical character recognition feature. One Latin-script language also reads the others, but may miss accents.",
            )).wrap());
            ui.add_space(4.0);
            let line = |ui: &mut Ui, icon: &'static str, name: &str, about: &str| ui::row(ui, icon, name, false, 52.0, |ui| {
                ui::icon(ui, icon, 18.0, ui::here(ui.ctx()).tint);
                ui.add_space(4.0);
                ui::lines(ui, name, about);
            }).clicked();
            if line(ui, "ExternalLink", t.tx("Abrir Idioma e região", "Open Language & region"), t.tx("Nas Configurações do Windows", "In the Windows Settings")) {
                sys::open_settings("ms-settings:regionlanguage");
            }
            if self.can.as_ref().is_some_and(|c| c.tess) && line(ui, "ScanText", t.tx("Usar o Tesseract", "Use Tesseract"), t.tx("Espanhol, francês, alemão, italiano, russo, japonês, chinês e coreano", "Spanish, French, German, Italian, Russian, Japanese, Chinese and Korean")) {
                self.o.tess = true;
                settings::save_later("ocr", &self.o);
                self.again(ctx, t, true);
                return true;
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui::act(ui, "RefreshCw", t.tx("Procurar de novo", "Look again"), !self.look.running()).clicked() {
                    self.search(ctx);
                }
                if self.look.running() {
                    ui::spinner(ui);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui::button(ui, t.tx("Fechar", "Close"), true).clicked()).inner
            }).inner
        });
        if m.inner || m.should_close() {
            self.others = false;
        }
    }
    fn search(&mut self, ctx: &Context) {
        if !self.look.running() {
            self.look.start(ctx, || (Can::look(), None));
        }
    }
}

/// The colour of a word that the recognizer doubts.
fn trust(sure: Option<u8>) -> Option<Color32> {
    match sure {
        Some(..60) => Some(P.bad),
        Some(60..80) => Some(P.warn),
        _ => None,
    }
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        self.arrive(&ctx, t);
        self.take(ui, t);
        // the first picture has its place while it opens; a piece of the screen has not been marked yet
        let there = !self.sheets.is_empty() || self.now == Now::Busy;
        let mut way = None;
        ui::head(ui, t, |ui| if there {
            for (icon, name, w) in [("ScreenRegion", t.tx("Capturar", "Capture"), Way::Capture), ("Clipboard", t.tx("Colar", "Paste"), Way::Paste), ("FolderOpen", t.tx("Abrir", "Open"), Way::Choose)] {
                if ui::act(ui, icon, name, true).clicked() {
                    way = Some(w);
                }
            }
        });
        if let Some(e) = &self.error {
            ui::notice(ui, P.bad, e);
        }
        if self.can.as_ref().is_some_and(|c| c.langs.is_empty() && !c.tess) {
            ui::notice(ui, P.warn, t.tx("Este Windows não tem nenhum idioma com reconhecimento de texto.", "This Windows has no language with text recognition."));
            if ui::act(ui, "Languages", t.tx("Como instalar um", "How to install one"), true).clicked() {
                self.others = true;
            }
        }
        if there {
            let all = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), desk::room(ui, desk::DOCK)));
            // a screen is wide, a page of a book is not
            let wide = self.sheets.first().is_some_and(|s| s.size[0] as f32 > s.size[1] as f32 * 1.25);
            let (left, right) = desk::split(all, if wide { 0.58 } else { 0.5 });
            let (mut close, mut stop, mut page) = (false, false, None);
            let me = std::cell::RefCell::new(&mut *self);
            desk::panel(ui, "picture", left, |ui| {
                let p = me.borrow();
                ui::at_right(ui, |ui| {
                    if !p.sheets.is_empty() {
                        close = ui::icon_button(ui, "X", t.t("ocr.removeImage")).clicked();
                    }
                    if p.sheets.len() > 1 {
                        if ui.add_enabled_ui(p.at + 1 < p.sheets.len(), |ui| ui::icon_button(ui, "ChevronRight", t.tx("Página seguinte", "Next page"))).inner.clicked() {
                            page = Some(p.at + 1);
                        }
                        ui.label(egui::RichText::new(format!("{} / {}", p.at + 1, p.of)).size(12.5).color(P.soft));
                        if ui.add_enabled_ui(p.at > 0, |ui| ui::icon_button(ui, "ChevronLeft", t.tx("Página anterior", "Previous page"))).inner.clicked() {
                            page = Some(p.at - 1);
                        }
                    }
                });
                ui::icon(ui, if p.of > 1 { "FileText" } else { "Image" }, 15.0, P.muted);
                if let Some(s) = p.sheets.get(p.at) {
                    let about = if p.of > 1 { format!("{} {}", p.of, t.tx("páginas", "pages")) } else { format!("{} x {}", s.size[0], s.size[1]) };
                    ui.scope(|ui| {
                        ui.set_max_width((ui.available_width() - 90.0).max(40.0));
                        ui.add(egui::Label::new(egui::RichText::new(&p.name).font(dh_core::theme::medium(13.0)).color(P.text)).truncate());
                    });
                    ui::help(ui, &about);
                } else {
                    ui::help(ui, t.tx("Abrindo", "Opening"));
                }
            }, |ui| me.borrow_mut().picture(ui, t));
            desk::panel(ui, "text", right, |ui| {
                let mut p = me.borrow_mut();
                let busy = p.now == Now::Busy;
                ui::at_right(ui, |ui| {
                    if busy {
                        stop = ui::act(ui, "Square", t.tx("Parar", "Stop"), true).clicked();
                        return;
                    }
                    desk::copy(ui, t, t.tx("Copiar texto", "Copy text"), true, !p.out.is_empty(), || p.out.clone());
                    if p.before.is_some() && ui::icon_button(ui, "Undo2", t.tx("Voltar ao texto que você tinha corrigido", "Back to the text you had corrected")).clicked() {
                        p.out = p.before.take().unwrap_or_default();
                        p.same = Same::of(&p.got, &p.out);
                        (p.sure, p.now) = (None, Now::Rest);
                    }
                });
                if busy {
                    ui::spinner(ui);
                    let text = match &p.loading {
                        Some((name, n, all)) => format!("{} {name}: {} / {}", t.tx("Baixando", "Downloading"), t.bytes(*n as f64), t.bytes(*all as f64)),
                        None if p.of > 1 && !p.sheets.is_empty() => format!("{} {} / {}", t.tx("Lendo a página", "Reading page"), p.sheets.len(), p.of),
                        None => t.tx("Lendo", "Reading").into(),
                    };
                    ui.add(egui::Label::new(egui::RichText::new(text).color(P.soft)).truncate());
                } else {
                    ui::section(ui, t.tx("Texto", "Text"));
                    if let Some(n) = p.sure.filter(|_| !p.out.is_empty()) {
                        ui::badge(ui, &t.t("ocr.confidence").replace("{n}", &n.to_string()), trust(Some(n)).unwrap_or(P.ok)).on_hover_text(t.t("ocr.confidenceHelp"));
                    }
                }
            }, |ui| me.borrow_mut().text(ui, t));
            ui.allocate_rect(all, Sense::hover());
            if stop {
                self.work.stop();
                // what was read of a document stays
                (self.now, self.loading) = (if self.out.is_empty() { Now::Stopped } else { Now::Rest }, None);
            }
            if let Some(n) = page {
                self.follow = false;
                self.turn_to(n, &ctx);
            }
            if close {
                self.work.stop();
                self.put(String::new());
                (self.source, self.tex, self.now, self.was, self.error, self.sure, self.own) = (None, None, Now::Rest, Now::Rest, None, None, false);
                self.sheets.clear();
            }
        } else {
            way = self.ways(ui, t);
        }
        if let Some(w) = way {
            self.bring(w, ui, t);
        }
        if self.others {
            self.languages(&ctx, t);
        }
        ui::dock(ui, "ocr", |ui| self.options(ui, t));
    }

    /// A path, alone or as `file:<path>`, opens that picture.
    fn open_tab(&mut self, tab: &str) {
        if let Some(p) = desk::handed(tab) {
            self.next = Some(Source::File(p));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_corrected_text_is_not_lost() {
        let mut p = Page::default();
        p.put("lido".into());
        p.put("lido de novo".into());
        assert_eq!(p.before, None); // nothing of the person's
        p.out = "corrigido".into();
        p.put(String::new());
        assert_eq!((p.out.as_str(), p.before.as_deref()), ("", Some("corrigido")));
        p.put("outra imagem".into());
        assert_eq!(p.before.as_deref(), Some("corrigido"));
    }

    #[test]
    fn words_keep_their_place_while_the_text_is_corrected() {
        let s = Same::of("um dois três", "um dez três");
        assert_eq!((s.moved(0..2), s.moved(3..7), s.moved(8..12), s.moved(4..4)), (Some(0..2), None, Some(7..11), None));
        let s = Same::of("aaa", "aaaa");
        assert_eq!(s.moved(0..3), Some(0..3));
        assert_eq!(Same::of("abc", "").moved(0..3), None);
        assert_eq!(Same::of("é ü", "é ü").moved(2..3), Some(2..3));
    }

    /// The text of every page of a scanned TIFF, one after the other, also when it is read again.
    #[test]
    fn a_scan_of_several_pages_is_one_text() {
        let Some((lang, _)) = Can::look().langs.into_iter().next() else { return };
        let dir = crate::tool::Temp::new().unwrap();
        let words = ["Recibo da oficina", "Troca de pneus", "Total pago"];
        let mut b = crate::img::tests::scan(&[(255, 320, 0); 3], true);
        for (n, w) in words.iter().enumerate() {
            let svg = dir.0.join("a.svg");
            std::fs::write(&svg, format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="30" font-family="Segoe UI" font-size="22"><rect width="320" height="30" fill="#fff"/><text x="20" y="22">{w}</text></svg>"##)).unwrap();
            let i = crate::img::open(&svg, (0, 0), &Default::default()).unwrap().to_luma8();
            let end = b.len() - (words.len() - 1 - n) * (2 + 10 * 12 + 4 + 320 * 30);
            b[end - 320 * 30..end].copy_from_slice(&i);
        }
        let f = dir.0.join("recibos.tif");
        std::fs::write(&f, b).unwrap();
        let (ctx, t, o) = (Context::default(), I18n::new(dh_core::i18n::Lang::Pt), recognize::Options { lang, ..Default::default() });
        for s in [Source::File(f.clone()), Source::Pages(f)] {
            let (mut p, mut w, o, t) = (Page::default(), Stream::default(), o.clone(), t.clone());
            w.start(&ctx, move |out| recognize::go(s, &o, &t, out));
            let from = std::time::Instant::now();
            while w.running() && from.elapsed().as_secs() < 60 {
                w.poll().into_iter().for_each(|x| p.piece(x, &ctx));
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(p.error.is_none() && p.name == "recibos.tif" && matches!(p.source, Some(Source::Pages(_))));
            assert_eq!((p.of, p.sheets.len(), p.out.as_str()), (3, 3, words.join("\n\n").as_str()));
            for (s, w) in p.sheets.iter().zip(words) {
                assert!(p.out.chars().skip(s.from).collect::<String>().starts_with(w));
            }
        }
    }

    /// A click on a word of the picture chooses it in the text.
    #[test]
    fn a_word_of_the_picture_is_found_in_the_text() {
        let mut p = Page { can: Some(Can::default()), ..Default::default() };
        p.o.tess = true;
        let mut h = crate::harness(p, I18n::new(dh_core::i18n::Lang::Pt));
        h.run_steps(2);
        let ctx = h.ctx.clone();
        let i = std::sync::Arc::new(image::DynamicImage::new_rgb8(400, 300));
        let small = ColorImage::filled([400, 300], Color32::WHITE);
        let mut w = Word::new("dois".into(), (0.4, 0.4, 0.2, 0.2), None);
        w.at = 3..7;
        for x in [Piece::Open("a.png".into(), Source::Picture(i)), Piece::Sheet(recognize::Sheet { n: 0, of: 1, size: [400, 300], small, packed: vec![] }), Piece::Read(recognize::Found { text: "um dois".into(), words: vec![w], sure: None })] {
            h.state_mut().piece(x, &ctx);
        }
        h.run_steps(3);
        use egui_kittest::kittest::Queryable;
        let at = h.get_by_role_and_label(egui::accesskit::Role::Image, "a.png").rect().center();
        h.hover_at(at); // and the press comes in the same frame
        for pressed in [true, false] {
            h.input_mut().events.push(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
            h.run_steps(2);
        }
        h.run_steps(2);
        let c = TextEditState::load(&h.ctx, Id::unique(FIELD)).and_then(|s| s.cursor.char_range()).unwrap();
        assert_eq!(c.as_sorted_char_range(), CCursor::new(3).index..CCursor::new(7).index);
        assert!(h.ctx.memory(|m| m.has_focus(Id::unique(FIELD))));
    }
}
