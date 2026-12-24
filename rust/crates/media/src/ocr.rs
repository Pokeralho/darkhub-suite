//! Text in pictures, read by the recognizer that comes with Windows or by Tesseract. No picture leaves the PC.
use crate::{img, region, tesseract, tool};
use dh_core::{Cx, i18n::I18n, theme::P, ui::{self, Job}};
use eframe::egui::{self, Ui};
use image::{DynamicImage, GrayImage, imageops};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::core::HSTRING;

struct Word {
    text: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}
type Line = Vec<Word>;

/// Tag and name, in the user's language, of what this Windows can read. The first is the user's own.
fn languages() -> Vec<(String, String)> {
    let all = || -> windows::core::Result<Vec<(String, String)>> {
        let own = OcrEngine::TryCreateFromUserProfileLanguages().and_then(|e| e.RecognizerLanguage()?.LanguageTag()).map(|s| s.to_string()).unwrap_or_default();
        let mut v = vec![];
        for l in OcrEngine::AvailableRecognizerLanguages()? {
            v.push((l.LanguageTag()?.to_string(), l.DisplayName()?.to_string()));
        }
        v.sort_by_key(|x| x.0 != own);
        Ok(v)
    };
    all().unwrap_or_default()
}

/// Grey, dark on light, full contrast and letters big enough: small or light-on-dark text is read badly.
fn prepare(i: &DynamicImage, contrast: bool, max: u32) -> GrayImage {
    let mut c = i.to_rgba8();
    for p in c.pixels_mut() {
        let a = u32::from(p.0[3]);
        for v in &mut p.0[..3] {
            *v = ((u32::from(*v) * a + 255 * (255 - a)) / 255) as u8;
        }
        p.0[3] = 255;
    }
    let mut g = DynamicImage::ImageRgba8(c).to_luma8();
    let (w, h) = g.dimensions();
    let k = if contrast && w < 1600 { (2400.0 / w as f32).min(3.0) } else { 1.0 };
    let k = k.min(max as f32 / w.max(h) as f32);
    if !(1.0..1.2).contains(&k) {
        let size = |v: u32| ((v as f32 * k) as u32).clamp(1, max);
        g = imageops::resize(&g, size(w), size(h), imageops::FilterType::CatmullRom);
    }
    if contrast {
        let mut n = [0u64; 256];
        g.pixels().for_each(|p| n[usize::from(p.0[0])] += 1);
        let all = u64::from(g.width()) * u64::from(g.height());
        // one pixel in a hundred at each end does not count
        let at = |it: &mut dyn FnMut() -> Option<usize>| {
            let mut sum = 0;
            std::iter::from_fn(it).find(|v| { sum += n[*v]; sum > all / 100 }).unwrap_or(0) as f32
        };
        let (mut up, mut down) = (0..256, (0..256).rev());
        let (lo, hi) = (at(&mut || up.next()), at(&mut || down.next()));
        let mean = n.iter().enumerate().map(|(v, c)| v as u64 * c).sum::<u64>() / all.max(1);
        for p in g.pixels_mut() {
            let v = if hi - lo > 8.0 { ((f32::from(p.0[0]) - lo) * 255.0 / (hi - lo)).clamp(0.0, 255.0) as u8 } else { p.0[0] };
            p.0[0] = if mean < 110 { 255 - v } else { v };
        }
    }
    g
}

/// `None` when Windows has no recognizer for the language.
fn read(i: &DynamicImage, lang: &str, contrast: bool) -> Result<Option<Vec<Line>>, String> {
    let g = prepare(i, contrast, OcrEngine::MaxImageDimension().map_err(|e| e.message())?);
    let go = || -> windows::core::Result<Vec<Line>> {
        let l = Language::CreateLanguage(&HSTRING::from(lang))?;
        let e = OcrEngine::TryCreateFromLanguage(&l)?;
        let d = DataWriter::new()?;
        d.WriteBytes(&g)?;
        let b = SoftwareBitmap::CreateCopyFromBuffer(&d.DetachBuffer()?, BitmapPixelFormat::Gray8, g.width() as i32, g.height() as i32)?;
        let mut v = vec![];
        for l in e.RecognizeAsync(&b)?.join()?.Lines()? {
            let mut line = vec![];
            for w in l.Words()? {
                let r = w.BoundingRect()?;
                line.push(Word { text: w.Text()?.to_string(), x: r.X, y: r.Y, w: r.Width, h: r.Height });
            }
            v.push(line);
        }
        Ok(v)
    };
    if !Language::CreateLanguage(&HSTRING::from(lang)).and_then(|l| OcrEngine::IsLanguageSupported(&l)).unwrap_or(false) {
        return Ok(None);
    }
    go().map(Some).map_err(|e| e.message())
}

/// `rows`: what is side by side stays in one line, for tables and screenshots. Otherwise the order Windows reads in, column by column.
fn text(lines: Vec<Line>, rows: bool) -> String {
    let mut v: Vec<(f32, f32, Line)> = lines.into_iter().filter(|l| !l.is_empty()).map(|l| (l.iter().map(|w| w.y).fold(f32::MAX, f32::min), l.iter().map(|w| w.y + w.h).fold(0.0, f32::max), l)).collect();
    if rows {
        v.sort_by(|a, b| (a.0 + a.1).total_cmp(&(b.0 + b.1)));
        let mut m: Vec<(f32, f32, Line)> = vec![];
        for (a, b, l) in v {
            match m.last_mut() {
                Some(r) if (a + b) / 2.0 < r.1 && (a + b) / 2.0 > r.0 => {
                    (r.0, r.1) = (r.0.min(a), r.1.max(b));
                    r.2.extend(l);
                }
                _ => m.push((a, b, l)),
            }
        }
        v = m;
        v.iter_mut().for_each(|r| r.2.sort_by(|a, b| a.x.total_cmp(&b.x)));
    }
    let mut out = String::new();
    let mut end = f32::MAX;
    for (a, b, l) in v {
        if !out.is_empty() {
            out.push('\n');
            // a gap as tall as the line starts another paragraph
            if a - end > (b - a) * 0.9 {
                out.push('\n');
            }
        }
        end = b;
        let mut x = None;
        for w in l {
            if let Some(x) = x {
                // three letters of distance: another column
                out.push_str(if rows && w.x - x > w.h * 1.5 { "    " } else { " " });
            }
            x = Some(w.x + w.w);
            out.push_str(&w.text);
        }
    }
    out
}

/// What was read, and how sure the recognizer is of it (Windows' does not say).
type Found = (String, Option<u8>);
/// Language file being downloaded: name, bytes, total.
type Loading = Arc<Mutex<Option<(String, u64, u64)>>>;

pub struct Page {
    /// Tesseract instead of Windows' recognizer.
    tess: bool,
    tess_lang: &'static str,
    tess_layout: u8,
    /// It came with this installation.
    tess_here: bool,
    /// Bytes of the chosen language that are not on this PC yet.
    to_load: u64,
    loading: Loading,
    cancel: Arc<AtomicBool>,
    /// The engine and figure of the text on the screen.
    sure: Option<(bool, Option<u8>)>,
    langs: Option<Vec<(String, String)>>,
    lang: String,
    contrast: bool,
    rows: bool,
    image: Option<(String, DynamicImage, egui::TextureHandle)>,
    next: Option<PathBuf>,
    open: Job<Result<Option<(String, DynamicImage)>, String>>,
    read: Job<Result<Option<Found>, String>>,
    out: String,
    /// What the recognizer gave: `out` differs once the user corrects it.
    got: String,
    /// The corrected text that another reading replaced.
    before: Option<String>,
    error: Option<String>,
    empty: bool,
}
impl Default for Page {
    fn default() -> Self {
        Self { tess: false, tess_lang: tesseract::LANGS[0].0, tess_layout: 3, tess_here: false, to_load: 0, loading: Loading::default(), cancel: Arc::default(), sure: None, langs: None, lang: String::new(), contrast: true, rows: false, image: None, next: None, open: Job::default(), read: Job::default(), out: String::new(), got: String::new(), before: None, error: None, empty: false }
    }
}
impl Page {
    fn load(&mut self, p: PathBuf, ctx: &egui::Context) {
        self.error = None;
        self.open.start(ctx, move || img::open(&p, (2000, 0), &AtomicBool::new(false)).map(|i| Some((tool::name(&p), i))));
    }
    /// Another text on the screen. One the user had corrected is kept aside.
    fn put(&mut self, s: String) {
        let old = std::mem::replace(&mut self.out, s.clone());
        if old != self.got && !old.trim().is_empty() && old != s {
            self.before = Some(old);
        }
        self.got = s;
    }
    fn set(&mut self, name: String, i: DynamicImage, ctx: &egui::Context, t: &I18n) {
        let small = i.thumbnail(1000, 700).to_rgba8();
        let tex = ctx.load_texture("ocr", egui::ColorImage::from_rgba_unmultiplied([small.width() as usize, small.height() as usize], &small), egui::TextureOptions::LINEAR);
        self.image = Some((name, i, tex));
        self.put(String::new()); // the text of the previous picture is not of this one
        self.run(ctx, t);
    }
    fn run(&mut self, ctx: &egui::Context, t: &I18n) {
        let Some((_, i, _)) = &self.image else { return };
        (self.error, self.empty, self.sure) = (None, false, None);
        let (i, c) = (i.clone(), self.contrast);
        if !self.tess {
            let (l, rows) = (self.lang.clone(), self.rows);
            self.read.start(ctx, move || Ok(read(&i, &l, c)?.map(|l| (text(l, rows), None))));
            return;
        }
        self.cancel.store(true, Relaxed); // one still running is of no use any more
        self.cancel = Arc::default();
        self.loading = Loading::default();
        let (l, layout, cancel, loading, t, ctx2) = (self.tess_lang, self.tess_layout, self.cancel.clone(), self.loading.clone(), I18n::new(t.lang), ctx.clone());
        self.read.start(ctx, move || {
            let put = |v| *loading.lock().unwrap_or_else(PoisonError::into_inner) = v;
            // far bigger than any screen, and still a picture it can take
            let g = prepare(&i, c, 10_000);
            let r = tesseract::read(&g, l, layout, &cancel, |name, n, all| {
                put(if n < all { Some((name.into(), n, all)) } else { None });
                ctx2.request_repaint();
            });
            put(None);
            r.map(Some).map_err(|e| e.text(&t))
        });
    }
    fn choices(&mut self, ui: &mut Ui, t: &I18n) {
        let langs = self.langs.clone().unwrap_or_default();
        let now = |p: &Self| (p.tess, p.tess_lang, p.tess_layout, p.lang.clone(), p.contrast, p.rows);
        let was = now(self);
        ui.horizontal_wrapped(|ui| {
            ui.label(t.tx("Reconhecedor", "Recognizer"));
            dh_core::ui::choice(ui, &mut self.tess, false, t.tx("Windows (rápido)", "Windows (fast)"));
            dh_core::ui::choice(ui, &mut self.tess, true, t.tx("Tesseract (mais idiomas)", "Tesseract (more languages)"));
        });
        ui.horizontal_wrapped(|ui| {
            let l = ui.label(t.t("ocr.language"));
            let combo = dh_core::ui::combo("ocr-lang").width(200.0);
            if self.tess {
                let name = |l: &str| tesseract::LANGS.iter().find(|x| x.0 == l).map_or("--", |x| t.t(x.1));
                combo.selected_text(name(self.tess_lang)).show_ui(ui, |ui| for (l, k) in tesseract::LANGS {
                    dh_core::ui::choice(ui, &mut self.tess_lang, l, t.t(k));
                }).response.labelled_by(l.id);
            } else {
                let name = langs.iter().find(|x| x.0 == self.lang).map_or("--", |x| &x.1);
                combo.selected_text(name).show_ui(ui, |ui| for (tag, name) in &langs {
                    dh_core::ui::choice(ui, &mut self.lang, tag.clone(), name);
                }).response.labelled_by(l.id);
            }
            dh_core::ui::check(ui, &mut self.contrast, t.t("ocr.preprocess"));
            ui.add_space(8.0);
            let l = ui.label(t.t("ocr.layout"));
            if self.tess {
                let name = tesseract::LAYOUTS.iter().find(|x| x.0 == self.tess_layout).map_or("--", |x| t.t(x.1));
                dh_core::ui::combo("ocr-layout").width(210.0).selected_text(name).show_ui(ui, |ui| for (n, k) in tesseract::LAYOUTS {
                    dh_core::ui::choice(ui, &mut self.tess_layout, n, t.t(k));
                }).response.labelled_by(l.id);
            } else {
                dh_core::ui::choice(ui, &mut self.rows, false, t.t("ocr.psm.auto"));
                dh_core::ui::choice(ui, &mut self.rows, true, t.tx("Tabela ou print", "Table or screenshot"));
            }
        });
        if was != now(self) {
            self.to_load = tesseract::missing(self.tess_lang);
            // nothing is downloaded just by looking at the options
            if !self.tess || self.tess_here && self.to_load == 0 {
                self.run(ui.ctx(), t);
            }
        }
        if self.tess {
            ui::help(ui, t.tx("O Tesseract roda neste PC e a imagem não sai dele. É mais lento que o do Windows.", "Tesseract runs on this PC and the picture never leaves it. It is slower than the Windows one."));
            if self.tess_here && self.to_load > 0 {
                ui::help(ui, &format!("{} {}.", t.tx("O idioma escolhido será baixado uma vez, ao extrair o texto:", "The chosen language is downloaded once, when you extract the text:"), t.bytes(self.to_load as f64)));
            }
            return;
        }
        dh_core::ui::fold(t.tx("Ler outros idiomas", "Read other languages")).show(ui, |ui| {
            ui::help(ui, t.tx(
                "O texto é lido pelo reconhecedor do próprio Windows. Ele cobre os idiomas instalados com reconhecimento de texto: em Configurações, adicione o idioma e, nas opções dele, o recurso Reconhecimento óptico de caracteres. Um idioma de alfabeto latino também lê os outros, mas pode errar acentos.",
                "Text is read by Windows' own recognizer. It covers the languages installed with text recognition: in Settings, add the language and, in its options, the Optical character recognition feature. One Latin-script language also reads the others, but may miss accents.",
            ));
            ui.horizontal(|ui| {
                if ui::button(ui, t.tx("Abrir Idioma e região", "Open Language & region"), true).clicked() {
                    dh_core::sys::open_settings("ms-settings:regionlanguage");
                }
                if ui::button(ui, t.tx("Procurar de novo", "Look again"), true).clicked() {
                    self.langs = None;
                }
            });
        });
    }
}

impl dh_core::Page for Page {
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        ui::title(ui, t.t("ocr.title"), t.t("ocr.subtitle"));
        if self.langs.is_none() {
            let l = languages();
            self.tess_here = tesseract::find().is_some();
            if !l.iter().any(|x| x.0 == self.lang) {
                self.lang = l.first().map(|x| x.0.clone()).unwrap_or_default();
            }
            self.langs = Some(l);
        }
        let stopped = || t.tx("A leitura parou por um erro interno.", "Reading stopped on an internal error.").to_string();
        if let Some(r) = self.open.poll() {
            match r {
                Ok(Ok(Some((n, i)))) => self.set(n, i, &ctx, t),
                Ok(Ok(None)) => {}
                Ok(Err(e)) => self.error = Some(e),
                Err(()) => self.error = Some(stopped()),
            }
        }
        if let Some(r) = self.read.poll() {
            match r {
                Ok(Ok(Some((s, sure)))) => {
                    self.put(s);
                    self.sure = Some((self.tess, sure));
                    self.to_load = 0;
                    self.empty = self.out.is_empty();
                }
                Ok(Ok(None)) => self.error = Some(t.tx("Este Windows não tem reconhecimento de texto para o idioma escolhido.", "This Windows has no text recognition for the chosen language.").into()),
                Ok(Err(e)) => self.error = Some(e),
                Err(()) => self.error = Some(stopped()),
            }
        }
        let (dropped, pasted) = ctx.input(|i| (i.raw.dropped_files.first().map(|f| f.path().to_path_buf()), i.events.iter().find_map(|e| if let egui::Event::PasteImage(p) = e { Some(p.clone()) } else { None })));
        let busy = self.open.running() || self.read.running();
        if let Some(p) = dropped.or_else(|| self.next.take()) {
            self.load(p, &ctx);
        }
        if let Some(p) = pasted {
            let b: Vec<u8> = p.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
            if let Some(i) = image::RgbaImage::from_raw(p.resolution()[0] as u32, p.resolution()[1] as u32, b) {
                self.set("Ctrl+V".into(), DynamicImage::ImageRgba8(i), &ctx, t);
            }
        }

        let ready = if self.tess { self.tess_here } else { !self.lang.is_empty() };
        let mut choose = false;
        ui.horizontal(|ui| {
            choose = ui::primary(ui, t.t("ocr.selectImage"), !busy && ready).clicked();
            if ui::button(ui, t.t("ocr.capture"), !busy && ready).on_hover_text(t.t("ocr.captureHelp")).clicked() {
                self.error = None;
                let help = t.tx("Arraste para marcar a área do texto. Esc ou o botão direito cancela.", "Drag to mark the area with the text. Esc or the right button cancels.").to_string();
                self.open.start(&ctx, move || {
                    let _aside = dh_core::sys::Aside::new();
                    Ok(region::pick(&help)?.map(|i| (String::new(), DynamicImage::ImageRgba8(i))))
                });
            }
            if self.image.is_some() {
                if ui::button(ui, t.t("ocr.extract"), !busy && ready).clicked() {
                    self.run(&ctx, t);
                }
                if ui::button(ui, t.t("ocr.removeImage"), !busy).clicked() {
                    self.image = None;
                }
            }
            if busy {
                dh_core::ui::spinner(ui);
                let now = self.loading.lock().unwrap_or_else(PoisonError::into_inner).clone();
                match now {
                    Some((name, n, all)) => ui::help(ui, &format!("{} {name}: {} / {}", t.tx("Baixando o idioma", "Downloading language"), t.bytes(n as f64), t.bytes(all as f64))),
                    None => ui::help(ui, t.t("ocr.extracting")),
                };
                if self.tess && self.read.running() && ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked() {
                    self.cancel.store(true, Relaxed);
                }
            }
        });
        if self.tess && !self.tess_here {
            ui::notice(ui, P.warn, &tesseract::Fail::Missing.text(t));
        }
        if !self.tess && self.langs.as_ref().is_some_and(Vec::is_empty) {
            ui::notice(ui, P.warn, t.tx("Este Windows não tem nenhum idioma com reconhecimento de texto instalado. Veja abaixo como instalar.", "This Windows has no language with text recognition installed. See below how to add one."));
        }
        self.choices(ui, t);
        if let Some(e) = &self.error {
            ui::notice(ui, P.bad, e);
        }
        if self.empty {
            ui::notice(ui, P.warn, t.tx("Nenhum texto encontrado nesta imagem.", "No text found in this picture."));
        }
        ui.add_space(6.0);
        ui.columns(2, |c| {
            ui::card(&mut c[0], |ui| match &self.image {
                Some((n, i, tex)) => {
                    ui::help(ui, &format!("{n}  {} x {}", i.width(), i.height()));
                    ui.add(egui::Image::new(tex).max_size(egui::vec2(ui.available_width(), 430.0)).corner_radius(6).alt_text(n));
                }
                None => {
                    ui.add_space(60.0);
                    ui.vertical_centered(|ui| {
                        ui::icon(ui, "ScanText", 28.0, P.muted);
                        ui.label(t.t("ocr.dragDrop"));
                        ui::help(ui, t.t("ocr.pasteHint"));
                    });
                    ui.add_space(60.0);
                    let r = ui.interact(ui.min_rect(), ui.scope_id().with("choose"), if !busy && ready { egui::Sense::click() } else { egui::Sense::hover() });
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !busy && ready, t.t("ocr.dragDrop")));
                    if r.has_focus() {
                        ui.painter().rect_stroke(r.rect, 8.0, egui::Stroke::new(1.0, P.corona), egui::StrokeKind::Inside);
                    }
                    choose |= r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
                }
            });
            ui::card(&mut c[1], |ui| {
                ui.horizontal(|ui| {
                    ui::section(ui, t.t("ocr.extractedTitle"));
                    if let Some((tess, n)) = self.sure.filter(|_| !self.out.is_empty()) {
                        let c = match n {
                            Some(80..) => P.ok,
                            Some(60..) => P.warn,
                            Some(_) => P.bad,
                            None => P.muted,
                        };
                        let n = n.map_or("--".into(), |n| n.to_string());
                        let s = t.t("ocr.confidence").replace(if n == "--" { "{n}%" } else { "{n}" }, &n);
                        ui.colored_label(c, s).on_hover_text(if tess { t.t("ocr.confidenceHelp") } else { t.tx("O reconhecedor do Windows não informa a confiança. O Tesseract informa.", "The Windows recognizer does not report its confidence. Tesseract does.") });
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui::button(ui, t.t("ocr.copyText"), !self.out.is_empty()).clicked() {
                            ctx.copy_text(self.out.clone());
                        }
                        if self.before.is_some() && ui::button(ui, t.tx("Voltar ao texto corrigido", "Back to the corrected text"), !busy).on_hover_text(t.tx("Traz de volta o texto que você tinha editado antes da última leitura.", "Brings back the text you had edited before the last reading.")).clicked() {
                            self.out = self.before.take().unwrap_or_default();
                            (self.sure, self.empty) = (None, false);
                        }
                    });
                });
                egui::ScrollArea::vertical().id_salt("ocr-out").max_height(430.0).show(ui, |ui| ui.add(egui::TextEdit::multiline(&mut self.out).hint_text(t.t("ocr.placeholder")).desired_width(f32::INFINITY).desired_rows(20)));
            });
        });
        if choose {
            let all: Vec<&str> = [img::NATIVE, img::RAW, img::OTHER].concat();
            if let Some(p) = rfd::FileDialog::new().add_filter(t.t("metax.familyImage"), &all).pick_file() {
                self.load(p, &ctx);
            }
        }
    }
    /// A path opens that picture.
    fn open_tab(&mut self, tab: &str) {
        self.next = Some(PathBuf::from(tab)).filter(|p| p.is_file());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn drawing(svg: &str) -> DynamicImage {
        let t = tool::Temp::new().unwrap();
        let f = t.0.join("a.svg");
        std::fs::write(&f, svg).unwrap();
        img::open(&f, (0, 0), &AtomicBool::new(false)).unwrap()
    }
    #[test]
    fn a_corrected_text_is_not_lost() {
        let mut p = Page::default();
        p.put("lido".into());
        p.put("lido de novo".into());
        assert_eq!(p.before, None); // nothing of the user's
        p.out = "corrigido".into();
        p.put(String::new());
        assert_eq!((p.out.as_str(), p.before.as_deref()), ("", Some("corrigido")));
        p.put("outra imagem".into());
        assert_eq!(p.before.as_deref(), Some("corrigido"));
    }
    #[test]
    fn reads_light_dark_small_and_tables() {
        let Some((lang, _)) = languages().into_iter().next() else {
            println!("no recognizer on this Windows: skipped");
            return;
        };
        println!("{:?}", languages());
        let page = |back: &str, ink: &str| drawing(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="620" height="150" font-family="Segoe UI" font-size="13" fill="{ink}"><rect width="620" height="150" fill="{back}"/><text x="20" y="30">Configuração concluída às 14:35 com 27 arquivos.</text><text x="20" y="50">The quick brown fox jumps over the lazy dog.</text><text x="20" y="110">Memória</text><text x="420" y="110">16384 MB</text></svg>"#));
        for (back, ink) in [("#ffffff", "#111111"), ("#101214", "#b9bec6"), ("none", "#000000")] {
            let l = read(&page(back, ink), &lang, true).unwrap().unwrap();
            let s = text(l, true);
            println!("{back}:\n{s}");
            for want in ["14:35 com 27 arquivos", "The quick brown fox jumps over the lazy dog", "16384 MB"] {
                // the recognizer now and then loses a space
                assert!(s.replace(' ', "").contains(&want.replace(' ', "")), "{back} {want}: {s}");
            }
            assert!(s.lines().any(|l| l.contains("Mem") && l.contains("16384")), "one row: {s}");
            assert!(s.contains("\n\n"), "paragraph: {s}");
        }
        assert_eq!(text(read(&drawing(r#"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50"/>"#), &lang, true).unwrap().unwrap(), false), "");
        assert!(read(&page("#fff", "#000"), "xx-XX", true).unwrap().is_none());
    }
    /// The real program, from `resources\\tesseract` beside the test or `vendor`; its language files come from the internet.
    #[test]
    fn tesseract_reads_and_says_how_sure() {
        if tesseract::find().is_none() {
            println!("tesseract is not here (fetch-tesseract.ps1): skipped");
            return;
        }
        let no = AtomicBool::new(false);
        let i = drawing(r##"<svg xmlns="http://www.w3.org/2000/svg" width="620" height="110" font-family="Segoe UI" font-size="16" fill="#b9bec6"><rect width="620" height="110" fill="#101214"/><text x="20" y="40">Configuração concluída às 14:35 com 27 arquivos.</text><text x="20" y="80">The quick brown fox jumps over the lazy dog.</text></svg>"##);
        let (s, sure) = tesseract::read(&prepare(&i, true, 10_000), "por+eng", 6, &no, |n, a, b| println!("{n} {a}/{b}")).unwrap();
        println!("{sure:?}\n{s}");
        assert!(s.contains("Configuração concluída às 14:35") && s.contains("quick brown fox") && sure.unwrap() > 70);
        assert_eq!(tesseract::missing("por+eng"), 0);
        // nothing to read: no text and no figure
        let blank = GrayImage::from_pixel(200, 80, image::Luma([255]));
        assert_eq!(tesseract::read(&blank, "eng", 3, &no, |_, _, _| {}).unwrap(), (String::new(), None));
        assert_eq!(tesseract::read(&blank, "eng", 3, &AtomicBool::new(true), |_, _, _| {}), Err(tesseract::Fail::Cancelled));
    }
}
