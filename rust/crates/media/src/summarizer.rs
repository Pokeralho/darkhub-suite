//! Picks the most representative sentences of a text, on this PC, in the original order.
use crate::textfile;
use dh_core::Cx;
use dh_core::theme::P;
use dh_core::ui::{self, Job};
use eframe::egui::{self, Ui};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

static STOP: LazyLock<HashSet<&str>> = LazyLock::new(|| {
    "que não uma uns umas para por com sem dos das nos nas aos como mais menos muito muita muitos muitas já sim ser estar ter foi são era eram está estão tem têm seu sua seus suas ele ela eles elas isso isto este esta esse essa estes estas esses essas aquele aquela pelo pela pelos pelas num numa entre sobre até quando onde também mas nem pois porque ainda depois antes cada todo toda todos todas outro outra outros outras qual quais quem mesmo mesma foram será pode podem havia \
     and the for with are was were that this these those from have has had not but you your his her its our their they them she him will would can could been being which who what when where there here than then also into about over such some any all other more most only very one".split_whitespace().collect()
});
const ABBREVIATIONS: [&str; 34] = ["sr", "sra", "srs", "dr", "dra", "prof", "profa", "eng", "av", "ex", "pág", "págs", "art", "nº", "n", "vs", "cia", "ltda", "etc", "obs", "tel", "séc", "min", "máx", "aprox", "mr", "mrs", "ms", "st", "e.g", "i.e", "jr", "fig", "no"];

pub fn sentences(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut now = String::new();
    let mut close = |now: &mut String| {
        if now.chars().any(char::is_alphanumeric) {
            out.push(std::mem::take(now));
        }
        now.clear();
    };
    for line in text.lines().map(str::trim) {
        // an empty line, a list item or a heading ends what came before
        let item = line.starts_with(['-', '*', '•', '#']) || line.split_once(['.', ')']).is_some_and(|(n, r)| !n.is_empty() && n.len() < 4 && r.starts_with(' ') && n.bytes().all(|b| b.is_ascii_digit()));
        if line.is_empty() || item {
            close(&mut now);
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        for (i, w) in words.iter().enumerate() {
            if !now.is_empty() {
                now.push(' ');
            }
            now.push_str(w);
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

pub fn summarize(text: &str, max: usize) -> String {
    let s = sentences(text);
    if s.len() <= max {
        return s.join("\n\n");
    }
    let tokens: Vec<_> = s.iter().map(|x| words(x)).collect();
    let mut freq: HashMap<&str, f64> = HashMap::new();
    for w in tokens.iter().flatten() {
        *freq.entry(w).or_default() += 1.0;
    }
    // the +4 keeps a two-word sentence from winning with one common word
    let score = |i: usize| tokens[i].iter().map(|w| freq[w.as_str()]).sum::<f64>() / (tokens[i].len() as f64 + 4.0);
    let mut order: Vec<usize> = (0..s.len()).collect();
    order.sort_by(|a, b| score(*b).total_cmp(&score(*a)).then(a.cmp(b)));
    let mut seen = HashSet::new();
    order.retain(|i| seen.insert(s[*i].to_lowercase())); // repeated log lines once
    order.truncate(max);
    order.sort_unstable();
    order.iter().map(|i| s[*i].as_str()).collect::<Vec<_>>().join("\n\n")
}

pub struct Page {
    text: String,
    counted: (String, usize),
    summary: String,
    max: usize,
    job: Job<String>,
    error: Option<String>,
    /// An opened file, waiting for the answer on the text it would replace.
    next: Option<String>,
    /// The last summary is the whole text.
    whole: bool,
}
impl Default for Page {
    fn default() -> Self {
        Self { text: String::new(), counted: Default::default(), summary: String::new(), max: 6, job: Job::default(), error: None, next: None, whole: false }
    }
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("summarizer.title"), t.t("summarizer.subtitle"));
        if let Some(r) = self.job.poll() {
            match r {
                Ok(s) => self.summary = s,
                Err(()) => self.error = Some(t.tx("O resumo parou por um erro interno.", "Summarizing stopped on an internal error.").into()),
            }
        }
        if self.counted.0 != self.text {
            self.counted = (self.text.clone(), sentences(&self.text).len());
        }
        let n = self.counted.1;
        ui.horizontal(|ui| {
            if ui::button(ui, t.t("summarizer.open"), true).clicked() {
                if let Some(f) = rfd::FileDialog::new().set_title(t.t("summarizer.openTitle")).add_filter("Text", &["txt", "md", "log", "json", "csv", "srt"]).add_filter("*", &["*"]).pick_file() {
                    self.error = None;
                    match textfile::read(&f, 5 << 20) {
                        Ok(Some(x)) => self.next = Some(x.text),
                        Ok(None) => self.error = Some(t.t("textx.notText").into()),
                        Err(e) => self.error = Some(e),
                    }
                }
            }
            let l = ui.label(t.t("summarizer.size"));
            ui.add(egui::Slider::new(&mut self.max, 1..=20)).labelled_by(l.id);
            if ui::primary(ui, t.t("summarizer.summarize"), n > 0 && !self.job.running()).clicked() {
                (self.error, self.whole, self.summary) = (None, n <= self.max, String::new());
                let (s, m) = (self.text.clone(), self.max);
                self.job.start(ui.ctx(), move || summarize(&s, m));
            }
        });
        if self.next.is_some() {
            let yes = if self.text.trim().is_empty() { Some(true) } else {
                ui::confirm(ui.ctx(), t, "sum-open", t.tx("Substituir o texto atual?", "Replace the current text?"), t.tx("O arquivo aberto entra no lugar do texto que está na tela, que não fica guardado.", "The opened file takes the place of the text on the screen, which is not kept."), t.tx("Substituir", "Replace"))
            };
            match yes {
                Some(true) => (self.text, self.summary, self.whole) = (self.next.take().unwrap_or_default(), String::new(), false),
                Some(false) => self.next = None,
                None => {}
            }
        }
        if let Some(e) = &self.error {
            ui::notice(ui, P.bad, e);
        }
        if self.whole && !self.summary.is_empty() {
            ui::notice(ui, P.warn, t.tx("O texto não tem mais frases do que o tamanho escolhido, por isso aparece inteiro. Diminua o tamanho para resumir.", "The text has no more sentences than the chosen size, so all of it is shown. Lower the size to summarize."));
        }
        ui.add_space(6.0);
        ui.columns(2, |c| {
            ui::card(&mut c[0], |ui| {
                ui.horizontal(|ui| {
                    ui::section(ui, t.t("summarizer.text"));
                    ui::help(ui, &t.t("summarizer.sentencesCount").replace("{n}", &n.to_string()));
                });
                egui::ScrollArea::vertical().id_salt("sum-in").max_height(430.0).show(ui, |ui| ui.add(egui::TextEdit::multiline(&mut self.text).hint_text(t.t("summarizer.textPlaceholder")).desired_width(f32::INFINITY).desired_rows(22)));
            });
            ui::card(&mut c[1], |ui| {
                ui.horizontal(|ui| {
                    ui::section(ui, t.t("summarizer.summary"));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(!self.summary.is_empty(), egui::Button::new(t.t("summarizer.copy"))).clicked() {
                            ui.ctx().copy_text(self.summary.clone());
                        }
                    });
                });
                egui::ScrollArea::vertical().id_salt("sum-out").max_height(430.0).show(ui, |ui| ui.add(egui::TextEdit::multiline(&mut self.summary.as_str()).hint_text(t.t("summarizer.summaryPlaceholder")).desired_width(f32::INFINITY).desired_rows(22)));
            });
        });
        ui::help(ui, t.tx("São frases do próprio texto, escolhidas pelas palavras que mais se repetem. Nada é reescrito nem enviado.", "These are sentences of the text itself, chosen by its most repeated words. Nothing is rewritten or sent."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn splits_like_a_reader() {
        assert_eq!(sentences("O Sr. Silva pagou R$ 3.50. Saiu\ncedo! Foi, p. ex., ao mercado. J. R. R. Tolkien escreveu."), ["O Sr. Silva pagou R$ 3.50.", "Saiu cedo!", "Foi, p. ex., ao mercado.", "J. R. R. Tolkien escreveu."]);
        assert_eq!(sentences("# Título\nTexto um.\n\n- item a\n- item b\n1. passo\n---\n"), ["# Título Texto um.", "- item a", "- item b", "1. passo"]);
        assert!(sentences(" \n ... ").is_empty());
    }
    #[test]
    fn opening_a_file_asks_before_replacing() {
        use egui_kittest::kittest::Queryable;
        let page = Page { text: "meu texto".into(), next: Some("do arquivo".into()), ..Default::default() };
        let mut h = crate::harness(page, dh_core::i18n::I18n::new(dh_core::i18n::Lang::Pt));
        h.run_steps(3);
        assert_eq!(h.state().text, "meu texto");
        h.get_by_label("Cancelar").click();
        h.run_steps(3);
        assert!(h.state().next.is_none() && h.state().text == "meu texto");
        h.state_mut().next = Some("do arquivo".into());
        h.run_steps(3);
        h.get_by_label("Substituir").click();
        h.run_steps(3);
        assert_eq!(h.state().text, "do arquivo");
    }
    #[test]
    fn keeps_what_matters_in_order() {
        let s = "O foguete usa motores potentes. Ontem choveu. O foguete levou os motores ao espaço. O foguete levou os motores ao espaço. Comi pão. Os motores do foguete pousaram.";
        assert_eq!(summarize(s, 3), "O foguete usa motores potentes.\n\nO foguete levou os motores ao espaço.\n\nOs motores do foguete pousaram.");
        assert_eq!(summarize("Um. Dois.", 6), "Um.\n\nDois.");
    }
}
