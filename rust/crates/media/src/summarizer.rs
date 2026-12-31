//! Picks the most representative sentences of a text, on this PC, in the original order, and shows where each one came from.
use crate::{desk, pdf, recognize, sketch, textfile, tool};
use dh_core::theme::{self, P};
use dh_core::ui::{self, Ask, Job};
use dh_core::{Cx, i18n::I18n, motion};
use eframe::egui::text::CCursor;
use eframe::egui::{self, Align, Color32, Context, Id, Layout, Rect, Sense, Ui, UiBuilder, pos2, vec2};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;

static STOP: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "que não uma uns umas para por com sem dos das nos nas aos como mais menos muito muita muitos muitas já sim ser estar ter foi são era eram está estão tem têm seu sua seus suas ele ela eles elas isso isto este esta esse essa estes estas esses essas aquele aquela pelo pela pelos pelas num numa entre sobre até quando onde também mas nem pois porque ainda depois antes cada todo toda todos todas outro outra outros outras qual quais quem mesmo mesma foram será pode podem havia \
     and the for with are was were that this these those from have has had not but you your his her its our their they them she him will would can could been being which who what when where there here than then also into about over such some any all other more most only very one".split_whitespace().collect()
});
const ABBREVIATIONS: [&str; 34] = ["sr", "sra", "srs", "dr", "dra", "prof", "profa", "eng", "av", "ex", "pág", "págs", "art", "nº", "n", "vs", "cia", "ltda", "etc", "obs", "tel", "séc", "min", "máx", "aprox", "mr", "mrs", "ms", "st", "e.g", "i.e", "jr", "fig", "no"];

/// A sentence, and the bytes of the text it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Sentence {
    text: String,
    at: Range<usize>,
}

pub fn sentences(text: &str) -> Vec<Sentence> {
    let mut out = vec![];
    let mut now = Sentence { text: String::new(), at: 0..0 };
    let mut close = |now: &mut Sentence| {
        if now.text.chars().any(char::is_alphanumeric) {
            out.push(now.clone());
        }
        now.text.clear();
    };
    for line in text.lines().map(str::trim) {
        // an empty line, a list item or a heading ends what came before
        let item = line.starts_with(['-', '*', '•', '#']) || line.split_once(['.', ')']).is_some_and(|(n, r)| !n.is_empty() && n.len() < 4 && r.starts_with(' ') && n.bytes().all(|b| b.is_ascii_digit()));
        if line.is_empty() || item {
            close(&mut now);
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        for (i, w) in words.iter().enumerate() {
            let at = w.as_ptr() as usize - text.as_ptr() as usize;
            if now.text.is_empty() {
                now.at.start = at;
            } else {
                now.text.push(' ');
            }
            now.text.push_str(w);
            now.at.end = at + w.len();
            let bare = w.trim_end_matches(['"', '\'', ')', '”', '’', '»']);
            let word = bare.trim_end_matches('.').trim_start_matches(['(', '"', '“']).to_lowercase();
            let next = words.get(i + 1).and_then(|n| n.chars().find(|c| c.is_alphanumeric()));
            let short = bare.ends_with('.') && !bare.ends_with("..") && ((ABBREVIATIONS.contains(&word.as_str()) && next.is_some()) || (word.chars().count() == 1 && word.chars().all(char::is_alphabetic)) || next.is_some_and(char::is_lowercase) || (i == 0 && item));
            if bare.ends_with(['.', '!', '?', '…']) && !short {
                close(&mut now);
            }
        }
    }
    close(&mut now);
    out
}

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().split(|c: char| !(c.is_alphanumeric() || c == '-')).filter(|w| w.chars().count() >= 3 && !STOP.contains(w)).map(Into::into).collect()
}

/// Which sentences say the most about the text, in the order of the text.
pub fn choose(s: &[Sentence], max: usize) -> Vec<usize> {
    if s.len() <= max {
        return (0..s.len()).collect();
    }
    let tokens: Vec<_> = s.iter().map(|x| words(&x.text)).collect();
    let mut freq: HashMap<&str, f64> = HashMap::new();
    for w in tokens.iter().flatten() {
        *freq.entry(w).or_default() += 1.0;
    }
    // the +4 keeps a two-word sentence from winning with one common word
    let score = |i: usize| tokens[i].iter().map(|w| freq[w.as_str()]).sum::<f64>() / (tokens[i].len() as f64 + 4.0);
    let mut order: Vec<(f64, usize)> = (0..s.len()).map(|i| (score(i), i)).collect();
    order.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut seen = HashSet::new();
    order.retain(|(_, i)| seen.insert(s[*i].text.to_lowercase())); // repeated log lines once
    let mut order: Vec<usize> = order.into_iter().take(max).map(|x| x.1).collect();
    order.sort_unstable();
    order
}

/// The files that a text can be taken from.
const PAPER: &[&str] = &["txt", "md", "log", "csv", "srt", "json", "pdf", "docx"];

/// The words of a file. Blocks.
fn open(f: &Path, t: &I18n) -> Result<String, String> {
    let s = match tool::ext(f).as_str() {
        "pdf" => pdf::text(f, &AtomicBool::new(false)).map_err(|e| recognize::why(e, t))?,
        "docx" => docx(f).ok_or_else(|| t.tx("Este DOCX está danificado ou protegido por senha.", "This DOCX is damaged, or protected by a password."))?,
        e => {
            let s = textfile::read(f, 5 << 20)?.ok_or_else(|| t.t("textx.notText"))?.text;
            if e == "srt" { spoken(&s) } else { s }
        }
    };
    if s.trim().is_empty() {
        return Err(t.tx("Não há texto neste arquivo. Se é um documento escaneado, use Texto de imagem.", "There is no text in this file. For a scanned document, use Text from pictures.").into());
    }
    Ok(s)
}
/// What is said in a file of subtitles, without the numbers and the times.
fn spoken(s: &str) -> String {
    let l: Vec<&str> = s.lines().collect();
    let time = |n: usize| l.get(n).is_some_and(|x| x.contains("-->"));
    l.iter().enumerate().filter(|(n, x)| !x.trim().is_empty() && !time(*n) && !(time(n + 1) && x.trim().bytes().all(|b| b.is_ascii_digit()))).map(|x| x.1.trim()).collect::<Vec<_>>().join("\n")
}
/// The paragraphs of a Word document.
fn docx(f: &Path) -> Option<String> {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(f).ok()?)).ok()?;
    let mut x = String::new();
    // the size that the archive declares is not to be believed
    z.by_name("word/document.xml").ok()?.take(64 << 20).read_to_string(&mut x).ok()?;
    let (mut out, mut again) = (String::new(), false);
    for part in x.split('<').skip(1) {
        let (tag, text) = part.split_once('>')?;
        match tag.split([' ', '/']).find(|w| !w.is_empty()).unwrap_or("") {
            // the same text box once more, for an older Word
            "mc:Fallback" => again = !tag.starts_with('/') && !tag.ends_with('/'),
            _ if again => {}
            // with attributes it is a stop of the ruler, and not a tab in the text
            "w:tab" if tag.contains('=') => {}
            "w:p" if tag.starts_with('/') => out.push_str("\n\n"),
            "w:tab" => out.push('\t'),
            "w:br" => out.push('\n'),
            "w:t" => out.push_str(text),
            _ => {}
        }
    }
    Some([("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&amp;", "&")].iter().fold(out.trim().to_string(), |s, (a, b)| s.replace(a, b)))
}

/// What the summary was made of.
#[derive(Default)]
struct Made {
    /// Sentences of the whole text.
    of: usize,
    chosen: Vec<Sentence>,
    /// The chosen ones as one text, and the characters of each one in it.
    text: String,
    at: Vec<Range<usize>>,
    /// Characters of the summary for each hundred of the text.
    share: f32,
}
impl Made {
    fn of(text: &str, max: usize) -> Self {
        let all = sentences(text);
        let chosen: Vec<Sentence> = choose(&all, max).into_iter().map(|i| all[i].clone()).collect();
        let (mut out, mut at, mut end) = (String::new(), vec![], 0);
        for c in &chosen {
            if !out.is_empty() {
                out.push_str("\n\n");
                end += 2;
            }
            out.push_str(&c.text);
            at.push(end..end + c.text.chars().count());
            end = at.last().map_or(0, |r| r.end);
        }
        Self { of: all.len(), chosen, at, share: 100.0 * out.len() as f32 / text.trim().len().max(1) as f32, text: out }
    }
}

pub struct Page {
    text: String,
    /// The file it came from.
    name: String,
    /// The text that another one replaced, and its name.
    before: Option<(String, String)>,
    /// Counts the changes of the text.
    turn: u64,
    max: usize,
    made: Made,
    /// The change and the length that `made`, or the job that is working, is about.
    about: (u64, usize),
    job: Job<Made>,
    ask: Ask<PathBuf>,
    opening: Job<(String, Result<String, String>)>,
    error: Option<String>,
    /// The sentence that was clicked in the summary, and where to go in the text to see it.
    seen: Option<usize>,
    /// Handed over by another page, before there was a screen.
    next: Option<PathBuf>,
    goal: Option<usize>,
}
impl Default for Page {
    fn default() -> Self {
        Self { text: String::new(), name: String::new(), before: None, turn: 0, max: 6, made: Made::default(), about: (0, 6), job: Job::default(), ask: Ask::default(), opening: Job::default(), error: None, seen: None, next: None, goal: None }
    }
}

const TEXT: &str = "summarizer-text";

impl Page {
    fn put(&mut self, text: String, name: String) {
        let old = (std::mem::replace(&mut self.text, text), std::mem::replace(&mut self.name, name));
        if !old.0.trim().is_empty() {
            self.before = Some(old);
        }
        (self.turn, self.error) = (self.turn + 1, None);
    }
    fn open(&mut self, f: PathBuf, ctx: &Context, t: &I18n) {
        let t = t.clone();
        self.opening.start(ctx, move || (tool::name(&f), open(&f, &t)));
    }
    fn arrive(&mut self, ui: &Ui, t: &I18n) {
        let ctx = ui.ctx();
        if let Some(f) = desk::dropped(ui).or_else(|| self.next.take()).or_else(|| self.ask.poll()) {
            self.open(f, ctx, t);
        }
        match self.opening.poll() {
            Some(Ok((name, Ok(s)))) => self.put(s, name),
            Some(Ok((name, Err(e)))) => self.error = Some(format!("{name}: {e}")),
            Some(Err(())) => self.error = Some(t.tx("A leitura parou por um erro interno.", "Reading stopped on an internal error.").into()),
            None => {}
        }
        match self.job.poll() {
            Some(Ok(m)) => {
                self.made = m;
                self.seen = None;
            }
            Some(Err(())) => self.error = Some(t.tx("O resumo parou por um erro interno.", "Summarizing stopped on an internal error.").into()),
            None => {}
        }
        // it follows what is written and the length that is chosen; a change while it works waits for its end
        if self.about != (self.turn, self.max) && !self.job.running() {
            self.about = (self.turn, self.max);
            let (s, m) = (self.text.clone(), self.max);
            self.job.start(ctx, move || Made::of(&s, m));
        }
    }

    /// The long text at the left, with a light behind what the summary took from it.
    fn source(&mut self, ui: &mut Ui, t: &I18n, over: Option<usize>) {
        let here = ui.max_rect();
        let tint = ui::here(ui.ctx()).tint;
        // what was chosen from another text means nothing in this one
        let marks: Vec<(Range<usize>, Color32)> = if self.about.0 == self.turn && !self.job.running() {
            self.made.chosen.iter().enumerate().map(|(n, s)| (s.at.clone(), tint.gamma_multiply(if over.or(self.seen) == Some(n) { 0.42 } else { 0.15 }))).collect()
        } else {
            vec![]
        };
        let goal = self.goal.take();
        let o = desk::field(ui, Id::unique(TEXT), &mut self.text, "", true, goal, &marks);
        o.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, t.t("summarizer.text")));
        if o.response.changed() {
            self.turn += 1;
        }
        if self.text.is_empty() {
            let r = Rect::from_center_size(here.center(), vec2(here.width().min(420.0), 236.0));
            let mut ui = ui.new_child(UiBuilder::new().id_salt("first").max_rect(r).layout(Layout::top_down(Align::Min)));
            let line = t.tx("Escreva aqui, ou solte um TXT, Markdown, PDF ou DOCX.", "Write here, or drop a TXT, Markdown, PDF or DOCX.");
            ui::empty(&mut ui, "FileText", t.tx("Cole um texto longo", "Paste a long text"), line, |ui| {
                if ui::go(ui, "Clipboard", t.tx("Colar", "Paste"), true).clicked() {
                    // it arrives as a paste of the keyboard, for who has the focus
                    ui.memory_mut(|m| m.request_focus(Id::unique(TEXT)));
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                }
                if ui::act(ui, "FolderOpen", t.tx("Abrir arquivo", "Open a file"), !self.opening.running()).clicked() {
                    self.pick(ui.ctx(), t);
                }
            });
        }
    }
    fn pick(&mut self, ctx: &Context, t: &I18n) {
        let kind = t.tx("Texto, PDF ou Word", "Text, PDF or Word");
        let any = t.t("textx.filter.any").to_string();
        self.ask.open(ctx, move |d| d.add_filter(kind, PAPER).add_filter(any, &["*"]).pick_file());
    }

    /// The summary at the right. Gives the sentence under the mouse.
    fn result(&mut self, ui: &mut Ui, t: &I18n) {
        if self.made.chosen.is_empty() {
            let r = ui.max_rect();
            let (wide, tint) = (r.width().min(400.0), ui::here(ui.ctx()).tint);
            let all = Rect::from_center_size(r.center(), vec2(wide, r.height().min(330.0)));
            let top = desk::words(ui, all, t.tx("O resumo aparece aqui", "The summary appears here"), 16.0, t.tx("Ele muda enquanto você escreve", "It changes while you write"), 0.0);
            sketch::gist(ui, Rect::from_min_max(all.min, pos2(all.right(), top - 18.0)).shrink2(vec2(20.0, 0.0)), tint, 0.5);
            return;
        }
        let area = ui.available_rect_before_wrap();
        let o = desk::field(ui, Id::unique("summarizer-summary"), &mut self.made.text.as_str(), "", true, None, &[]);
        o.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, t.t("summarizer.summary")));
        // each sentence has its line at the left, which lights up with its place in the text
        let mouse = ui.input(|i| i.pointer.hover_pos()).filter(|p| area.contains(*p) && o.response.contains_pointer());
        let p = ui.painter().with_clip_rect(ui.clip_rect().intersect(area.expand2(vec2(10.0, 0.0))));
        let mut over = None;
        for (n, r) in self.made.at.iter().enumerate() {
            let y = |c: usize| o.galley.pos_from_cursor(CCursor::new(c)).translate(o.galley_pos.to_vec2());
            let (a, b) = (y(r.start).top(), y(r.end).bottom());
            if mouse.is_some_and(|m| (a - 6.0..b + 6.0).contains(&m.y)) {
                over = Some(n);
            }
            let hot = motion::on(ui.ctx(), Id::unique(("summary-line", n)), over == Some(n) || self.seen == Some(n), motion::FAST);
            p.rect_filled(Rect::from_min_max(pos2(area.left() - 7.0, a + 2.0), pos2(area.left() - 4.0, b - 2.0)), 1.5, P.line_strong.lerp_to_gamma(ui::here(ui.ctx()).tint, 0.35 + 0.65 * hot));
        }
        if o.response.clicked() && let Some(n) = over {
            self.seen = Some(n);
            self.goal = self.text.get(..self.made.chosen[n].at.start).map(|s| s.chars().count());
        }
        ui.data_mut(|d| d.insert_temp(Id::unique("summary-over"), over));
    }
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        self.arrive(ui, t);
        let mut open = false;
        ui::head(ui, t, |ui| if !self.text.is_empty() {
            open = ui::act(ui, "FolderOpen", t.t("summarizer.open"), !self.opening.running()).clicked();
        });
        if open {
            self.pick(ui.ctx(), t);
        }
        if let Some(e) = &self.error {
            ui::notice(ui, P.bad, e);
        }
        let all = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), desk::room(ui, desk::DOCK)));
        let (left, right) = desk::split(all, 0.54);
        // one frame late: the summary comes after the text it lights up
        let over = ui.data_mut(|d| d.remove_temp::<Option<usize>>(Id::unique("summary-over"))).flatten();
        let me = std::cell::RefCell::new(&mut *self);
        desk::panel(ui, "text", left, |ui| {
            let mut p = me.borrow_mut();
            ui::at_right(ui, |ui| {
                if !p.text.is_empty() && ui::icon_button(ui, "X", t.tx("Limpar o texto", "Clear the text")).clicked() {
                    p.put(String::new(), String::new());
                }
                if p.before.is_some() && ui::icon_button(ui, "Undo2", t.tx("Voltar ao texto anterior", "Back to the previous text")).clicked() && let Some((s, n)) = p.before.take() {
                    p.put(s, n);
                }
            });
            if p.opening.running() {
                ui::spinner(ui);
                ui::help(ui, t.tx("Abrindo", "Opening"));
                return;
            }
            ui::icon(ui, "FileText", 15.0, P.muted);
            let name = if p.name.is_empty() { t.t("summarizer.text") } else { &p.name };
            ui.scope(|ui| {
                ui.set_max_width((ui.available_width() - 84.0).max(40.0));
                ui.add(egui::Label::new(egui::RichText::new(name).font(theme::semibold(13.5)).color(P.strong)).truncate());
            });
            if p.made.of > 0 && !p.text.is_empty() {
                ui::help(ui, &t.t("summarizer.sentencesCount").replace("{n}", &t.num(p.made.of as f64, 0)));
            }
        }, |ui| me.borrow_mut().source(ui, t, over));
        desk::panel(ui, "summary", right, |ui| {
            let p = me.borrow();
            let some = !p.made.chosen.is_empty();
            ui::at_right(ui, |ui| if some {
                desk::copy(ui, t, t.t("summarizer.copy"), true, true, || p.made.text.clone());
            });
            ui::section(ui, t.t("summarizer.summary"));
            if some {
                ui::tip(ui, t.tx("São frases do próprio texto, escolhidas pelas palavras que mais se repetem. Clique em uma para ver onde ela está.", "These are sentences of the text itself, chosen by its most repeated words. Click one to see where it is."));
                if p.job.running() {
                    ui::spinner(ui);
                }
            }
        }, |ui| me.borrow_mut().result(ui, t));
        ui.allocate_rect(all, Sense::hover());

        ui::dock(ui, "summary", |ui| {
            let l = ui.label(egui::RichText::new(t.tx("Tamanho", "Length")).font(theme::medium(13.0)).color(P.text));
            // always shorter than the text
            let most = if self.made.of == 0 { 20 } else { (self.made.of - 1).clamp(1, 40) };
            let mut n = self.max.min(most);
            ui.spacing_mut().slider_width = (ui.available_width() * 0.3).clamp(120.0, 300.0);
            let shown = if self.made.chosen.is_empty() { n } else { self.made.chosen.len() }; // two sentences are not made shorter
            let word = if shown == 1 { t.tx("frase", "sentence") } else { t.tx("frases", "sentences") };
            if ui.add_enabled(most > 1, egui::Slider::new(&mut n, 1..=most).show_value(false)).labelled_by(l.id).changed() {
                self.max = n;
            }
            ui.label(egui::RichText::new(format!("{shown} {word}")).font(theme::semibold(13.0)).color(P.strong));
            if !self.made.chosen.is_empty() {
                ui::help(ui, &format!("{} {}", t.num(f64::from(self.made.share.min(100.0)), 0) + "%", t.tx("do texto", "of the text")));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let s = t.tx("São frases do próprio texto. Nada é reescrito nem enviado.", "Sentences of the text itself. Nothing is rewritten or sent.");
                ui.add(egui::Label::new(egui::RichText::new(s).size(12.0).color(P.muted)).truncate());
            });
        });
    }

    /// A path, alone or as `file:<path>`, opens that file.
    fn open_tab(&mut self, tab: &str) {
        if let Some(p) = desk::handed(tab) {
            self.next = Some(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn of(s: &str) -> Vec<String> {
        sentences(s).into_iter().map(|x| x.text).collect()
    }
    #[test]
    fn splits_like_a_reader() {
        assert_eq!(of("O Sr. Silva pagou R$ 3.50. Saiu\ncedo! Foi, p. ex., ao mercado. J. R. R. Tolkien escreveu."), ["O Sr. Silva pagou R$ 3.50.", "Saiu cedo!", "Foi, p. ex., ao mercado.", "J. R. R. Tolkien escreveu."]);
        assert_eq!(of("# Título\nTexto um.\n\n- item a\n- item b\n1. passo\n---\n"), ["# Título Texto um.", "- item a", "- item b", "1. passo"]);
        assert!(of(" \n ... ").is_empty());
        // each one knows the place it came from, also over two lines
        let s = "Açaí é bom.  Saiu\n cedo! Fim.";
        assert_eq!(sentences(s).iter().map(|x| &s[x.at.clone()]).collect::<Vec<_>>(), ["Açaí é bom.", "Saiu\n cedo!", "Fim."]);
    }
    #[test]
    fn keeps_what_matters_in_order() {
        let s = "O foguete usa motores potentes. Ontem choveu. O foguete levou os motores ao espaço. O foguete levou os motores ao espaço. Comi pão. Os motores do foguete pousaram.";
        let m = Made::of(s, 3);
        assert_eq!(m.text, "O foguete usa motores potentes.\n\nO foguete levou os motores ao espaço.\n\nOs motores do foguete pousaram.");
        assert_eq!((m.of, m.at[1].clone()), (6, 33..70));
        assert_eq!(m.text.chars().skip(33).take(37).collect::<String>(), "O foguete levou os motores ao espaço.");
        assert_eq!(Made::of("Um. Dois.", 6).text, "Um.\n\nDois.");
        assert_eq!(Made::of("", 6).of, 0);
    }
    #[test]
    fn the_summary_follows_the_text_and_a_replaced_text_comes_back() {
        use egui_kittest::kittest::Queryable;
        let mut p = Page::default();
        p.put("Meu texto fala de gatos. Os gatos dormem. Ontem choveu.".into(), String::new());
        p.max = 1;
        let mut h = crate::harness(p, I18n::new(dh_core::i18n::Lang::Pt));
        let settle = |h: &mut egui_kittest::Harness<Page>| for _ in 0..200 {
            h.run_steps(1);
            if !h.state().job.running() && h.state().about.0 == h.state().turn {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        settle(&mut h);
        assert!(h.state().made.of == 3 && h.state().made.chosen.len() == 1 && h.state().made.text.contains("gatos"));
        h.state_mut().put("Do arquivo.".into(), "a.txt".into());
        settle(&mut h);
        assert_eq!(h.state().made.text, "Do arquivo.");
        h.get_by_label("Voltar ao texto anterior").click();
        settle(&mut h);
        assert!(h.state().text.starts_with("Meu texto") && h.state().name.is_empty());
        // and forth again
        assert_eq!(h.state().before.as_ref().map(|b| b.1.as_str()), Some("a.txt"));
    }
    #[test]
    fn a_word_document_gives_its_paragraphs() {
        use std::io::Write;
        let d = tool::Temp::new().unwrap();
        let f = d.0.join("a.docx");
        let mut z = zip::ZipWriter::new(std::fs::File::create(&f).unwrap());
        z.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(b"<?xml version=\"1.0\"?><w:document><w:body><w:p><w:pPr><w:tabs><w:tab w:val=\"left\" w:pos=\"720\"/></w:tabs></w:pPr><w:r><w:t>Ol\xc3\xa1 &amp; bem</w:t></w:r><w:r><w:t xml:space=\"preserve\"> vindo.</w:t></w:r></w:p><w:p/><mc:Fallback><w:p><w:r><w:t>Dois</w:t></w:r></w:p></mc:Fallback><w:p><w:r><w:t>Dois&lt;3</w:t><w:tab/><w:t>.</w:t></w:r></w:p></w:body></w:document>").unwrap();
        z.finish().unwrap();
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        assert_eq!(open(&f, &t).unwrap(), "Olá & bem vindo.\n\nDois<3\t.");
        std::fs::write(&f, "x").unwrap();
        assert!(open(&f, &t).unwrap_err().contains("DOCX"));
        assert_eq!(spoken("1\n00:00:00,000 --> 00:00:01,000\nOi, eu\nsou\n\n2\n00:00:02,000 --> 00:00:03,000\n42\n"), "Oi, eu\nsou\n42");
        let e = d.0.join("vazio.txt");
        std::fs::write(&e, " \n").unwrap();
        assert!(open(&e, &t).is_err());
    }
}
