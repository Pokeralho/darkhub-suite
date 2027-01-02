//! From a picture to its text, with the recognizer that comes with Windows or with Tesseract. No picture leaves the PC.
use crate::{img, pdf, region, tesseract, tool};
use dh_core::{i18n::I18n, sys, work};
use eframe::egui::{ColorImage, Rect, pos2, vec2};
use image::{DynamicImage, GrayImage, RgbImage, imageops};
use serde::{Deserialize, Serialize};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::core::HSTRING;

/// A word, where it is in the picture and where it went in the text.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    /// In pixels while it is read; afterwards 0..1 of the width and the height of the picture.
    pub r: Rect,
    /// Its characters in the text. Empty: it is not there.
    pub at: Range<usize>,
    /// 0..100. Windows does not say.
    pub sure: Option<u8>,
}
impl Word {
    pub fn new(text: String, (x, y, w, h): (f32, f32, f32, f32), sure: Option<u8>) -> Self {
        Self { text, r: Rect::from_min_size(pos2(x, y), vec2(w, h)), at: 0..0, sure }
    }
}

/// What was read, and how sure of it the recognizer is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    pub text: String,
    pub words: Vec<Word>,
    pub sure: Option<u8>,
}

/// How the lines that Windows finds become a text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Flow {
    /// Rows when it is a table or a screen, otherwise columns.
    #[default]
    Auto,
    /// The order Windows reads in, column by column.
    Columns,
    /// What is side by side stays in one line.
    Rows,
}

/// How to read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Tesseract instead of the recognizer of Windows.
    pub tess: bool,
    /// The language for Windows, by its tag.
    pub lang: String,
    pub flow: Flow,
    pub tess_lang: String,
    pub tess_layout: u8,
    pub contrast: bool,
}
impl Default for Options {
    fn default() -> Self {
        Self { tess: false, lang: String::new(), flow: Flow::Auto, tess_lang: tesseract::LANGS[0].0.into(), tess_layout: 3, contrast: true }
    }
}
impl Options {
    /// What was saved may name a language that is gone, and what this PC does not have cannot be used.
    pub fn fit(&mut self, can: &Can) {
        if !can.langs.iter().any(|l| l.0 == self.lang) {
            self.lang = can.langs.first().map(|l| l.0.clone()).unwrap_or_default();
        }
        if !tesseract::LANGS.iter().any(|l| l.0 == self.tess_lang) {
            self.tess_lang = tesseract::LANGS[0].0.into();
        }
        if !tesseract::LAYOUTS.iter().any(|l| l.0 == self.tess_layout) {
            self.tess_layout = 3;
        }
        self.tess = can.tess && (self.tess || can.langs.is_empty());
    }
}

/// What this PC can read with. It asks Windows and the disk, so never in `show`.
#[derive(Clone, Default)]
pub struct Can {
    /// Tag and name, in the person's language, of what this Windows can read. The first is their own.
    pub langs: Vec<(String, String)>,
    /// Tesseract came with this installation.
    pub tess: bool,
    /// Bytes still to download for each of `tesseract::LANGS`.
    pub missing: Vec<u64>,
}
impl Can {
    pub fn look() -> Self {
        Self { langs: languages(), tess: tesseract::find().is_some(), missing: tesseract::LANGS.iter().map(|l| tesseract::missing(l.0)).collect() }
    }
    /// What the chosen language still has to download.
    pub fn to_load(&self, o: &Options) -> u64 {
        let n = tesseract::LANGS.iter().position(|l| o.tess && l.0 == o.tess_lang);
        n.and_then(|n| self.missing.get(n).copied()).unwrap_or(0)
    }
}

fn languages() -> Vec<(String, String)> {
    dh_core::sys::keep_com();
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

/// Without transparency, on white: that is how it is read and how it is shown.
fn flat(i: &DynamicImage) -> RgbImage {
    if !i.color().has_alpha() {
        return i.to_rgb8();
    }
    let c = i.to_rgba8();
    RgbImage::from_fn(c.width(), c.height(), |x, y| {
        let [r, g, b, a] = c.get_pixel(x, y).0;
        image::Rgb([r, g, b].map(|v| ((u32::from(v) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8))
    })
}

/// Grey, dark on light, full contrast and letters big enough: small or light-on-dark text is read badly.
fn prepare(i: &DynamicImage, contrast: bool, max: u32) -> GrayImage {
    let mut g = DynamicImage::ImageRgb8(flat(i)).to_luma8();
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

/// Windows loses letters, and whole short lines, that are close to the edge of the picture.
const EDGE: u32 = 60;
fn framed(g: &GrayImage) -> GrayImage {
    let mut n = [0u32; 256];
    g.pixels().for_each(|p| n[usize::from(p.0[0])] += 1);
    let paper = (0..=255u8).max_by_key(|v| n[usize::from(*v)]).unwrap_or(255);
    let mut f = GrayImage::from_pixel(g.width() + 2 * EDGE, g.height() + 2 * EDGE, image::Luma([paper]));
    imageops::replace(&mut f, g, EDGE.into(), EDGE.into());
    f
}

/// The pieces of a picture that is too tall to be read at once, by their rows: a whole conversation in one strip would
/// be made so small that nobody could read it. They are cut where there is nothing written.
fn cuts(i: &DynamicImage, contrast: bool, max: u32) -> Vec<(u32, u32)> {
    let (w, h) = (i.width(), i.height());
    let k = if contrast && w < 1600 { (2400.0 / w as f32).min(3.0) } else { 1.0 }.min(max as f32 / w as f32);
    if max as f32 / h as f32 >= k * 0.75 {
        return vec![(0, h)];
    }
    let tall = ((max as f32 / k) as u32).max(200);
    let g = i.to_luma8();
    // how much there is in a row
    let ink = |y: u32| (1..w).map(|x| u64::from(g.get_pixel(x, y).0[0].abs_diff(g.get_pixel(x - 1, y).0[0]))).sum::<u64>();
    let (mut v, mut from) = (vec![], 0);
    while h - from > tall {
        let (mut best, mut run) = ((0, u64::MAX, from + tall), 0);
        for y in from + tall * 3 / 4..from + tall {
            let n = ink(y);
            // the middle of the tallest gap, else the emptiest row
            run = if n <= u64::from(w) / 8 { run + 1 } else { 0 };
            if run > best.0 || best.0 == 0 && n < best.1 {
                best = (run, n, y + 1 - run / 2);
            }
        }
        v.push((from, best.2));
        from = best.2;
    }
    v.push((from, h));
    v
}

type Line = Vec<Word>;
/// The lines as Windows gives them. `None` when it has no recognizer for the language.
fn lines(g: &GrayImage, lang: &str) -> Result<Option<Vec<Line>>, String> {
    dh_core::sys::keep_com();
    if !Language::CreateLanguage(&HSTRING::from(lang)).and_then(|l| OcrEngine::IsLanguageSupported(&l)).unwrap_or(false) {
        return Ok(None);
    }
    let go = || -> windows::core::Result<Vec<Line>> {
        let l = Language::CreateLanguage(&HSTRING::from(lang))?;
        let e = OcrEngine::TryCreateFromLanguage(&l)?;
        let d = DataWriter::new()?;
        let g = framed(g);
        d.WriteBytes(&g)?;
        let b = SoftwareBitmap::CreateCopyFromBuffer(&d.DetachBuffer()?, BitmapPixelFormat::Gray8, g.width() as i32, g.height() as i32)?;
        let mut v = vec![];
        for l in e.RecognizeAsync(&b)?.join()?.Lines()? {
            let mut line = vec![];
            for w in l.Words()? {
                let r = w.BoundingRect()?;
                line.push(Word::new(w.Text()?.to_string(), ((r.X - EDGE as f32).max(0.0), (r.Y - EDGE as f32).max(0.0), r.Width, r.Height), None));
            }
            v.push(line);
        }
        Ok(v)
    };
    go().map(Some).map_err(|e| e.message())
}

/// Chinese and Japanese have no spaces between words, and Windows gives them letter by letter.
fn tight(a: Option<char>, b: Option<char>) -> bool {
    let c = |c: Option<char>| matches!(c, Some('\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}'));
    c(a) && c(b)
}

/// Short pieces side by side: a table, a menu beside its page. Two columns of an article have long lines.
fn table(v: &[(f32, f32, Line)]) -> bool {
    let beside = |n: usize, y: f32| v.iter().enumerate().any(|(m, l)| m != n && y > l.0 && y < l.1);
    let mut words: Vec<usize> = v.iter().enumerate().filter(|(n, l)| beside(*n, (l.0 + l.1) / 2.0)).map(|(_, l)| l.2.len()).collect();
    words.sort_unstable();
    words.len() > 3 && words.len() * 2 >= v.len() && words[words.len() / 2] <= 4
}

/// The text and its words in the order they are in it.
fn text(lines: Vec<Line>, flow: Flow) -> (String, Vec<Word>) {
    let mut v: Vec<(f32, f32, Line)> = lines.into_iter().filter(|l| !l.is_empty()).map(|l| (l.iter().map(|w| w.r.top()).fold(f32::MAX, f32::min), l.iter().map(|w| w.r.bottom()).fold(0.0, f32::max), l)).collect();
    let rows = flow == Flow::Rows || flow == Flow::Auto && table(&v);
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
        v.iter_mut().for_each(|r| r.2.sort_by(|a, b| a.r.left().total_cmp(&b.r.left())));
    }
    let mut gaps: Vec<f32> = v.windows(2).map(|w| w[1].0 - w[0].1).filter(|g| *g > 0.0).collect();
    gaps.sort_by(f32::total_cmp);
    // the rows of a table are far from each other, and all of them the same
    let usual = if gaps.len() > 1 { gaps[(gaps.len() - 1) / 2] } else { 0.0 };
    let (mut out, mut words) = (String::new(), vec![]);
    let mut end = f32::MAX;
    for (a, b, l) in v {
        if !out.is_empty() {
            out.push('\n');
            // a gap as tall as the line starts another paragraph
            if a - end > ((b - a) * 0.9).max(usual * 1.5) {
                out.push('\n');
            }
        }
        end = b;
        let mut x = None;
        for w in l {
            if let Some(x) = x {
                // three letters of distance: another column, also for a spreadsheet that it is pasted into
                if rows && w.r.left() - x > w.r.height() * 1.5 {
                    out.push('\t');
                } else if !tight(out.chars().next_back(), w.text.chars().next()) {
                    out.push(' ');
                }
            }
            x = Some(w.r.right());
            out.push_str(&w.text);
            words.push(w);
        }
    }
    (out, words)
}

/// Where each word is in the text. They come in the same order in both.
pub fn place(words: &mut [Word], text: &str) {
    let (mut byte, mut chars) = (0, 0);
    for w in words {
        // one that is not there must not take the place of the same word much later
        let Some(p) = text[byte..].find(&w.text).filter(|p| *p < 400) else { continue };
        let start = chars + text[byte..byte + p].chars().count();
        w.at = start..start + w.text.chars().count();
        (byte, chars) = (byte + p + w.text.len(), w.at.end);
    }
}

/// One picture, with what was chosen. `loading`: a file of the language on its way: name, bytes, all of them.
fn picture(i: &DynamicImage, o: &Options, t: &I18n, stop: &std::sync::atomic::AtomicBool, mut loading: impl FnMut(Option<(String, u64, u64)>)) -> Result<Found, String> {
    dh_core::sys::keep_com();
    // for Tesseract, far bigger than any screen and still a picture it can take
    let max = if o.tess { 10_000 } else { OcrEngine::MaxImageDimension().map_err(|e| e.message())?.saturating_sub(2 * EDGE) };
    let (wide, high) = (i.width() as f32, i.height() as f32);
    let all = cuts(i, o.contrast, max);
    let (mut found, mut whole) = (Found::default(), vec![]);
    let (mut sum, mut count) = (0.0, 0.0);
    for (a, b) in &all {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(tesseract::Fail::Cancelled.text(t));
        }
        let piece = (all.len() > 1).then(|| i.crop_imm(0, *a, i.width(), b - a));
        let g = prepare(piece.as_ref().unwrap_or(i), o.contrast, max);
        // from the pixels of the piece to the ones of the picture
        let k = vec2(wide / g.width() as f32, (b - a) as f32 / g.height() as f32);
        let back = |w: &mut Word| w.r = Rect::from_min_max((w.r.min.to_vec2() * k).to_pos2(), (w.r.max.to_vec2() * k).to_pos2()).translate(vec2(0.0, *a as f32));
        if o.tess {
            let mut f = tesseract::read(&g, &o.tess_lang, o.tess_layout, stop, |name, n, all| loading((n < all).then(|| (name.into(), n, all)))).map_err(|e| e.text(t))?;
            loading(None);
            if f.text.is_empty() {
                continue;
            }
            if !found.text.is_empty() {
                found.text.push('\n');
            }
            let from = found.text.chars().count();
            f.words.iter_mut().for_each(|w| {
                back(w);
                if !w.at.is_empty() {
                    w.at = w.at.start + from..w.at.end + from;
                }
            });
            if let Some(n) = f.sure {
                (sum, count) = (sum + f32::from(n) * f.words.len() as f32, count + f.words.len() as f32);
            }
            found.text += &f.text;
            found.words.append(&mut f.words);
        } else {
            let mut l = lines(&g, &o.lang)?.ok_or(t.tx("Este Windows não tem reconhecimento de texto para o idioma escolhido.", "This Windows has no text recognition for the chosen language."))?;
            l.iter_mut().flatten().for_each(back);
            whole.append(&mut l);
        }
    }
    if o.tess {
        found.sure = (count > 0.0).then(|| (sum / count).round() as u8);
    } else {
        (found.text, found.words) = text(whole, o.flow);
        place(&mut found.words, &found.text);
    }
    let size = vec2(wide, high);
    for w in &mut found.words {
        w.r = Rect::from_min_max((w.r.min.to_vec2() / size).to_pos2(), (w.r.max.to_vec2() / size).to_pos2());
    }
    Ok(found)
}

/// The words of a picture of a program, line by line, each with left, top, width and height in its pixels. For who looks for a
/// text in it: the auto clicker. What is far apart in the same row counts as two lines.
pub fn read_lines(i: &RgbImage, tess: bool, stop: &std::sync::atomic::AtomicBool) -> Result<Vec<Vec<(String, [i32; 4])>>, String> {
    static LANG: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let lang = if tess { String::new() } else { LANG.get_or_init(|| languages().into_iter().next().unwrap_or_default().0).clone() };
    let o = Options { tess, lang, flow: Flow::Rows, tess_layout: 11, ..Default::default() };
    let f = picture(&DynamicImage::ImageRgb8(i.clone()), &o, &I18n::new(dh_core::settings::lang()), stop, |_| {})?;
    let text: Vec<char> = f.text.chars().collect();
    let size = vec2(i.width() as f32, i.height() as f32);
    let (mut out, mut end): (Vec<Vec<_>>, usize) = (vec![], usize::MAX);
    for w in f.words {
        let near = text.get(end..w.at.start).is_some_and(|s| !s.contains(&'\n') && !s.contains(&'\t'));
        let (a, b) = (w.r.min.to_vec2() * size, w.r.size() * size);
        let word = (w.text, [a.x, a.y, b.x, b.y].map(|v| v.round() as i32));
        match out.last_mut() {
            Some(l) if near => l.push(word),
            _ => out.push(vec![word]),
        }
        end = if w.at.is_empty() { usize::MAX } else { w.at.end };
    }
    Ok(out)
}

/// What to read.
#[derive(Clone)]
pub enum Source {
    /// A picture or a PDF. The text that a PDF brings along is taken as it is.
    File(PathBuf),
    /// The pages of a PDF as pictures, also when it has a text of its own; or those of a TIFF.
    Pages(PathBuf),
    /// One that is open.
    Picture(Arc<DynamicImage>),
    /// One that was pasted.
    Pasted(ColorImage),
    /// A piece of the screen that the person marks; the words are what the screen says meanwhile.
    Screen(String),
}

/// What arrives while it works, in this order.
pub enum Piece {
    /// It is open: its name, and what reads it again another way.
    Open(String, Source),
    /// Something to look at: a picture, or a page of a PDF.
    Sheet(Sheet),
    /// A file of the language on its way.
    Loading(Option<(String, u64, u64)>),
    /// The text of the last sheet.
    Read(Found),
    /// The text that a PDF brings along.
    Own(String),
    /// The person marked nothing.
    Nothing,
    /// It could not be opened. What was on the screen stays there.
    Closed(String),
    /// It is open and could not be read.
    Fail(String),
}
/// A picture as it is shown.
pub struct Sheet {
    /// Which one, and how many there are.
    pub n: usize,
    pub of: usize,
    /// Pixels of the original.
    pub size: [u32; 2],
    pub small: ColorImage,
    /// The same, packed, to show it again. Empty when it is the only one.
    pub packed: Vec<u8>,
}
/// A page is shown at most this tall or wide. A whole book of them must fit in the memory.
const SHOWN: u32 = 1600;
impl Sheet {
    fn new(i: &DynamicImage, n: usize, of: usize) -> Self {
        let rgb = flat(&if i.width().max(i.height()) > SHOWN { i.thumbnail(SHOWN, SHOWN) } else { i.clone() });
        let mut packed = vec![];
        if of > 1 {
            // in memory: it cannot fail, and without it the page only cannot be shown again
            let _ = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut packed, 82).encode_image(&rgb);
        }
        Self { n, of, size: [i.width(), i.height()], small: color(&rgb), packed }
    }
}
fn color(i: &RgbImage) -> ColorImage {
    ColorImage::from_rgb([i.width() as usize, i.height() as usize], i)
}
pub fn unpack(packed: &[u8]) -> Option<ColorImage> {
    image::load_from_memory(packed).ok().map(|i| color(&i.to_rgb8()))
}

/// Opens and reads. Blocks: for a `Stream`.
pub fn go(from: Source, o: &Options, t: &I18n, out: &work::Out<Piece>) {
    let read = |i: &DynamicImage| {
        let r = picture(i, o, t, out.flag(), |l| _ = out.send(Piece::Loading(l)));
        out.send(match r {
            Ok(f) => Piece::Read(f),
            Err(e) => Piece::Fail(e),
        })
    };
    let open = |name: String, i: DynamicImage| {
        let i = Arc::new(i);
        out.send(Piece::Open(name, Source::Picture(i.clone())));
        if out.send(Piece::Sheet(Sheet::new(&i, 0, 1))) {
            read(&i);
        }
    };
    let r = match from {
        Source::Picture(i) => {
            read(&i);
            Ok(())
        }
        Source::Pasted(p) => {
            let b: Vec<u8> = p.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
            match image::RgbaImage::from_raw(p.width() as u32, p.height() as u32, b) {
                Some(i) => Ok(open(t.tx("Imagem colada", "Pasted picture").into(), i.into())),
                None => Err("size".into()),
            }
        }
        Source::Screen(help) => {
            let marked = {
                let _aside = sys::Aside::new();
                region::pick(&help)
            };
            marked.map(|i| match i {
                Some(i) => open(t.tx("Área da tela", "Screen area").into(), i.into()),
                None => _ = out.send(Piece::Nothing),
            })
        }
        Source::Pages(p) if tool::ext(&p) == "pdf" => pages(&p, true, t, out, read),
        Source::File(p) if tool::ext(&p) == "pdf" => pages(&p, false, t, out, read),
        Source::File(p) | Source::Pages(p) => match img::scanned(&p) {
            Some((b, all)) => scan(&p, b, &all, out, read),
            None => img::open(&p, (2000, 0), out.flag()).map(|i| open(tool::name(&p), i)),
        }.map_err(|e| {
            // Windows says why a file cannot be read; what is wrong inside one, only the decoders do, in English
            let why = if std::fs::File::open(&p).is_ok() { t.tx("O arquivo está danificado ou não é uma imagem", "The file is damaged, or is not a picture") } else { t.tx("O Windows não deixou ler o arquivo", "Windows did not let the file be read") };
            format!("{}: {why} ({e}).", tool::name(&p))
        }),
    };
    if let Err(e) = r {
        out.send(Piece::Closed(e));
    }
}

/// A TIFF of several pages.
fn scan(p: &Path, mut b: Vec<u8>, all: &[u64], out: &work::Out<Piece>, read: impl Fn(&DynamicImage) -> bool) -> Result<(), String> {
    work::quiet(); // it may be a book
    for (n, at) in all.iter().enumerate() {
        let i = match img::page(&mut b, *at, out.flag()) {
            _ if out.stopped() => break,
            i => i.map_err(|e| format!("p{}: {e}", n + 1))?,
        };
        if n == 0 {
            out.send(Piece::Open(tool::name(p), Source::Pages(p.into())));
        }
        if !out.send(Piece::Sheet(Sheet::new(&i, n, all.len()))) || !read(&i) {
            break;
        }
    }
    Ok(())
}
/// A PDF. `pictures`: read its pages also when it brings its own text.
fn pages(p: &Path, pictures: bool, t: &I18n, out: &work::Out<Piece>, read: impl Fn(&DynamicImage) -> bool) -> Result<(), String> {
    const ENOUGH: &str = "enough";
    work::quiet(); // it may be a book
    let own = if pictures { String::new() } else { pdf::text(p, out.flag()).map_err(|e| why(e, t))? };
    let letters = own.chars().filter(|c| !c.is_whitespace()).count();
    let r = pdf::pictures(p, out.flag(), |i, n, of| {
        let i = i.into();
        if n == 0 {
            out.send(Piece::Open(tool::name(p), Source::Pages(p.into())));
        }
        // a scanned document has at most its page numbers as text
        let has = letters >= 40 * of;
        let there = out.send(Piece::Sheet(Sheet::new(&i, n, of)));
        if has {
            out.send(Piece::Own(own.clone()));
        }
        if has || !there || !read(&i) { Err(ENOUGH.into()) } else { Ok(()) }
    });
    match r {
        Err(e) if e == ENOUGH || out.stopped() => Ok(()),
        r => r.map_err(|e| why(e, t)),
    }
}
/// What is wrong with a PDF, for the person.
pub fn why(e: String, t: &I18n) -> String {
    match e.as_str() {
        "password" => t.tx("Este PDF pede senha.", "This PDF asks for a password.").into(),
        "PDF" | "PDF?" | "bitmap" => t.tx("Este PDF está danificado ou não é um PDF.", "This PDF is damaged, or is not a PDF.").into(),
        "LibreOffice?" => t.tx("Falta uma parte do DarkHub que abre PDF. Reinstale o DarkHub.", "The part of DarkHub that opens PDF files is missing. Reinstall DarkHub.").into(),
        _ => match e.strip_prefix("PDF: ") {
            Some(n) => t.tx("A página {n} deste PDF está danificada.", "Page {n} of this PDF is damaged.").replace("{n}", n),
            None => e,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    /// Without `keep_com` the second question closes the whole program.
    #[test]
    fn windows_still_reads_after_another_thread_leaves_com() {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
        let ((up, ready), (go, wait)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let other = std::thread::spawn(move || unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
            up.send(()).unwrap();
            let _ = wait.recv();
            CoUninitialize();
        });
        ready.recv().unwrap();
        let before = std::thread::spawn(languages).join().unwrap();
        drop(go);
        other.join().unwrap();
        assert_eq!(std::thread::spawn(languages).join().unwrap(), before);
    }
    fn drawing(svg: &str) -> DynamicImage {
        let t = tool::Temp::new().unwrap();
        let f = t.0.join("a.svg");
        std::fs::write(&f, svg).unwrap();
        img::open(&f, (0, 0), &AtomicBool::new(false)).unwrap()
    }
    fn windows(i: &DynamicImage, o: &Options) -> Result<Found, String> {
        picture(i, o, &I18n::new(dh_core::i18n::Lang::Pt), &AtomicBool::new(false), |_| {})
    }

    #[test]
    fn reads_light_dark_small_and_tables() {
        let Some((lang, _)) = languages().into_iter().next() else {
            println!("no recognizer on this Windows: skipped");
            return;
        };
        println!("{:?}", languages());
        let o = Options { lang, flow: Flow::Rows, ..Default::default() };
        let page = |back: &str, ink: &str| drawing(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="620" height="150" font-family="Segoe UI" font-size="13" fill="{ink}"><rect width="620" height="150" fill="{back}"/><text x="20" y="30">Configuração concluída às 14:35 com 27 arquivos.</text><text x="20" y="50">The quick brown fox jumps over the lazy dog.</text><text x="20" y="110">Memória</text><text x="420" y="110">16384 MB</text></svg>"#));
        for (back, ink) in [("#ffffff", "#111111"), ("#101214", "#b9bec6"), ("none", "#000000")] {
            let f = windows(&page(back, ink), &o).unwrap();
            let s = &f.text;
            println!("{back}:\n{s}");
            for want in ["14:35 com 27 arquivos", "The quick brown fox jumps over the lazy dog", "16384 MB"] {
                // the recognizer now and then loses a space
                assert!(s.replace(' ', "").contains(&want.replace(' ', "")), "{back} {want}: {s}");
            }
            assert!(s.lines().any(|l| l.contains("Mem") && l.contains("16384")), "one row: {s}");
            assert!(s.contains("\n\n"), "paragraph: {s}");
            // every word knows its place in the text and in the picture
            let chars: Vec<char> = s.chars().collect();
            for w in &f.words {
                assert_eq!(chars[w.at.clone()].iter().collect::<String>(), w.text);
                assert!(w.r.min.x >= 0.0 && w.r.max.x <= 1.0 && w.r.min.y >= 0.0 && w.r.max.y <= 1.0, "{w:?}");
            }
            let w = f.words.iter().find(|w| w.text.contains("16384")).unwrap();
            assert!((w.r.min.x - 420.0 / 620.0).abs() < 0.02 && (w.r.max.y - 110.0 / 150.0).abs() < 0.05, "{w:?}");
        }
        assert_eq!(windows(&drawing(r#"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50"/>"#), &o).unwrap(), Found::default());
        assert!(windows(&page("#fff", "#000"), &Options { lang: "xx-XX".into(), ..o }).is_err());
    }

    /// A whole conversation in one strip: every line of it is read, and none is cut in two.
    #[test]
    fn a_very_tall_strip_is_read_whole() {
        let Some((lang, _)) = languages().into_iter().next() else { return };
        let n = 270;
        let body: String = (0..n).map(|n| format!(r#"<text x="30" y="{}">Mensagem numero {} da conversa</text>"#, 40 + n * 60, 1000 + n)).collect();
        let i = drawing(&format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="720" height="{0}" font-family="Segoe UI" font-size="21"><rect width="720" height="{0}" fill="#fff"/>{body}</svg>"##, n * 60));
        assert_eq!(i.height(), n * 60);
        let all = cuts(&i, true, 9880);
        assert!(all.len() > 3 && all.windows(2).all(|w| w[0].1 == w[1].0) && all[0].0 == 0 && all[all.len() - 1].1 == i.height(), "{all:?}");
        assert_eq!(cuts(&DynamicImage::new_rgb8(1080, 2400), true, 9880), [(0, 2400)]);
        let f = windows(&i, &Options { lang, ..Default::default() }).unwrap();
        let read = (0..n).filter(|n| f.text.contains(&(1000 + n).to_string())).count();
        assert!(read as u32 > n * 97 / 100, "{read} of {n}: {}", f.text);
        let w = f.words.iter().find(|w| w.text.contains("1250")).unwrap();
        assert!((w.r.max.y - (40.0 + 250.0 * 60.0) / (n * 60) as f32).abs() < 0.001, "{w:?}");
    }

    #[test]
    fn words_find_their_place_and_letters_without_spaces_stay_together() {
        let w = |s: &str, x: f32| Word::new(s.into(), (x, 0.0, 10.0, 10.0), None);
        let (s, v) = text(vec![vec![w("日", 0.0), w("本", 11.0), w("PC", 22.0)]], Flow::Auto);
        assert_eq!((s.as_str(), v.len()), ("日本 PC", 3));
        let mut v = vec![w("é", 0.0), w("nope", 0.0), w("às", 0.0), w("é", 0.0)];
        place(&mut v, "é  às é");
        assert_eq!(v.iter().map(|w| w.at.clone()).collect::<Vec<_>>(), [0..1, 0..0, 3..5, 6..7]);
    }

    #[test]
    fn a_table_is_seen_and_an_article_stays_in_columns() {
        let line = |s: &str, x: f32, y: f32| s.split(' ').enumerate().map(|(n, w)| Word::new(w.into(), (x + 30.0 * n as f32, y, 28.0, 10.0), None)).collect::<Line>();
        // Windows gives a table column by column
        let cells = |y0: f32| vec![line("Nome", 0.0, y0), line("Ana", 0.0, y0 + 40.0), line("Rui", 0.0, y0 + 80.0), line("Valor", 200.0, y0), line("R$ 7", 200.0, y0 + 40.0), line("R$ 9", 200.0, y0 + 80.0)];
        assert_eq!(text(cells(0.0), Flow::Auto).0, "Nome\tValor\nAna\tR$ 7\nRui\tR$ 9");
        assert_eq!(text(cells(0.0), Flow::Columns).0, "Nome\nAna\nRui\nValor\nR$ 7\nR$ 9");
        let long = "seis palavras em cada linha aqui";
        let article = vec![line(long, 0.0, 0.0), line(long, 0.0, 14.0), line(long, 0.0, 50.0), line(long, 220.0, 0.0), line(long, 220.0, 14.0)];
        assert_eq!(text(article, Flow::Auto).0, [long, long, "", long, long, long].join("\n"));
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
        let f = windows(&i, &Options { tess: true, tess_layout: 6, ..Default::default() }).unwrap();
        println!("{:?}\n{}", f.sure, f.text);
        assert!(f.text.contains("Configuração concluída às 14:35") && f.text.contains("quick brown fox") && f.sure.unwrap() > 70);
        let w = f.words.iter().find(|w| w.text == "quick").unwrap();
        assert_eq!(f.text.chars().skip(w.at.start).take(5).collect::<String>(), "quick");
        assert!(w.r.min.y > 0.5 && w.r.max.x < 0.25 && w.sure.is_some(), "{w:?}");
        assert_eq!(tesseract::missing("por+eng"), 0);
        // nothing to read: no text and no figure
        let blank = GrayImage::from_pixel(200, 80, image::Luma([255]));
        assert_eq!(tesseract::read(&blank, "eng", 3, &no, |_, _, _| {}).unwrap(), Found::default());
        assert_eq!(tesseract::read(&blank, "eng", 3, &AtomicBool::new(true), |_, _, _| {}), Err(tesseract::Fail::Cancelled));
    }

    #[test]
    fn what_was_saved_fits_this_pc() {
        let can = Can { langs: vec![("pt-BR".into(), "Português".into()), ("en-US".into(), "Inglês".into())], tess: true, missing: vec![7; tesseract::LANGS.len()] };
        let mut o = Options { tess: true, lang: "xx".into(), tess_lang: "nope".into(), tess_layout: 99, ..Default::default() };
        o.fit(&can);
        assert_eq!((o.tess, o.lang.as_str(), o.tess_lang.as_str(), o.tess_layout, can.to_load(&o)), (true, "pt-BR", "por+eng", 3, 7));
        o.fit(&Can { tess: false, ..can.clone() });
        assert!(!o.tess);
        // a Windows that reads nothing still has the other one
        o.fit(&Can { langs: vec![], ..can.clone() });
        assert!(o.tess && o.lang.is_empty());
        o.tess = false;
        assert_eq!(can.to_load(&o), 0);
    }

    /// A PDF with a text is taken as it is; one that is only a picture is read page by page.
    #[test]
    fn a_pdf_gives_its_own_text_or_is_read() {
        use std::time::{Duration, Instant};
        let dir = tool::Temp::new().unwrap();
        let t = I18n::new(dh_core::i18n::Lang::Pt);
        let Some((lang, _)) = languages().into_iter().next() else { return };
        let o = Options { lang, ..Default::default() };
        let run = |s: Source| {
            let (o, t, mut w) = (o.clone(), t.clone(), work::Stream::default());
            w.start(&eframe::egui::Context::default(), move |out| go(s, &o, &t, out));
            let (mut l, from) = (vec![], Instant::now());
            while w.running() && from.elapsed() < Duration::from_secs(60) {
                l.extend(w.poll());
                std::thread::sleep(Duration::from_millis(10));
            }
            l
        };
        // two pages: the text of one, and a picture of a text
        let shot = drawing(r##"<svg xmlns="http://www.w3.org/2000/svg" width="620" height="110" font-family="Segoe UI" font-size="22"><rect width="620" height="110" fill="#fff"/><text x="20" y="60">Recibo da oficina 4821</text></svg>"##);
        let jpeg = {
            let mut v = vec![];
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut v, 95).encode_image(&flat(&shot)).unwrap();
            v
        };
        let words = "O gato subiu no telhado e ficou olhando a rua inteira ate a noite chegar";
        let make = |text: bool| {
            let body: Vec<u8> = if text { format!("BT /F 12 Tf 10 60 Td ({words}) Tj ET").into() } else { b"620 0 0 110 0 0 cm /I Do".to_vec() };
            let mut b = b"%PDF-1.4\n".to_vec();
            let mut at = vec![];
            let mut add = |b: &mut Vec<u8>, head: &str, data: Option<&[u8]>| {
                at.push(b.len());
                b.extend(format!("{} 0 obj\n{head}", at.len()).bytes());
                if let Some(d) = data {
                    b.extend(b"stream\n");
                    b.extend(d);
                    b.extend(b"\nendstream");
                }
                b.extend(b"\nendobj\n");
            };
            add(&mut b, "<</Type/Catalog/Pages 2 0 R>>", None);
            add(&mut b, "<</Type/Pages/Kids[3 0 R]/Count 1>>", None);
            add(&mut b, "<</Type/Page/Parent 2 0 R/MediaBox[0 0 620 110]/Contents 4 0 R/Resources<</Font<</F 5 0 R>>/XObject<</I 6 0 R>>>>>>", None);
            add(&mut b, &format!("<</Length {}>>", body.len()), Some(&body));
            add(&mut b, "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>", None);
            add(&mut b, &format!("<</Type/XObject/Subtype/Image/Width 620/Height 110/ColorSpace/DeviceRGB/BitsPerComponent 8/Filter/DCTDecode/Length {}>>", jpeg.len()), Some(&jpeg));
            let x = b.len();
            b.extend(format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1).bytes());
            for a in &at {
                b.extend(format!("{a:010} 00000 n \n").bytes());
            }
            b.extend(format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{x}\n%%EOF", at.len() + 1).bytes());
            b
        };
        let (own, scan) = (dir.0.join("texto.pdf"), dir.0.join("foto.pdf"));
        std::fs::write(&own, make(true)).unwrap();
        std::fs::write(&scan, make(false)).unwrap();
        let l = run(Source::File(own.clone()));
        if let Some(Piece::Closed(e)) = l.first() {
            println!("no PDFium here: {e}");
            return;
        }
        assert!(matches!(&l[..], [Piece::Open(n, Source::Pages(_)), Piece::Sheet(s), Piece::Own(x)] if n == "texto.pdf" && s.of == 1 && x.contains(words)));
        // the same one, read as a picture
        assert!(matches!(&run(Source::Pages(own))[..], [Piece::Open(..), Piece::Sheet(_), Piece::Read(f)] if f.text.contains("gato") && !f.words.is_empty()));
        assert!(matches!(&run(Source::File(scan))[..], [Piece::Open(..), Piece::Sheet(_), Piece::Read(f)] if f.text.contains("4821")));
        let bad = dir.0.join("nada.pdf");
        std::fs::write(&bad, "x").unwrap();
        assert!(matches!(&run(Source::File(bad))[..], [Piece::Closed(e)] if e.contains("PDF")));
        // a picture: open, seen, read
        let p = dir.0.join("print.png");
        shot.save(&p).unwrap();
        let l = run(Source::File(p));
        assert!(matches!(&l[..], [Piece::Open(n, Source::Picture(_)), Piece::Sheet(s), Piece::Read(f)] if n == "print.png" && s.size == [620, 110] && f.text.contains("oficina")));
        assert!(matches!(&run(Source::File(dir.0.join("none.png")))[..], [Piece::Closed(_)]));
    }
}
