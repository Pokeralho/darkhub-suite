//! Documents: LibreOffice for the office formats, PDFium for the inside of a PDF, the browser of Windows for pages, and plain code for data.
use crate::{page, pdf, textfile, tool};
use base64::Engine as _;
use regex::Regex;
use serde_json::{Map, Number, Value};
use std::collections::HashMap;
use std::io::Read;
use std::os::windows::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex, TryLockError};
use std::time::Duration;

type R<T> = Result<T, String>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Family {
    Writer,
    Calc,
    Impress,
    Draw,
}
use Family::*;

const OFFICE: [(Family, &[&str], &[&str]); 4] = [
    (Writer, &["doc", "docx", "docm", "dot", "dotx", "dotm", "odt", "ott", "fodt", "rtf", "wpd", "wps", "abw", "zabw", "lwp", "hwp", "pages", "sxw", "wri"], &["pdf", "docx", "doc", "odt", "rtf", "txt", "html", "epub"]),
    (Calc, &["xls", "xlsx", "xlsm", "xlsb", "xlt", "xltx", "ods", "ots", "fods", "numbers", "sxc", "dbf", "slk", "wk1", "wks"], &["pdf", "xlsx", "xls", "ods", "csv", "html"]),
    (Impress, &["ppt", "pptx", "pptm", "pps", "ppsx", "pot", "potx", "odp", "otp", "fodp", "key", "sxi"], &["pdf", "pptx", "ppt", "odp"]),
    (Draw, &["vsd", "vsdx", "vdx", "odg", "fodg", "cdr", "pub", "wpg"], &["pdf", "odg", "png", "svg"]),
];
const MARKDOWN: &[&str] = &["md", "markdown", "mdown", "mkd"];
const HTML: &[&str] = &["html", "htm", "xhtml"];
const TEXT: &[&str] = &["txt", "text", "log"];
const TABLE: &[&str] = &["csv", "tsv"];
const REST: &[&str] = &["pdf", "epub", "json", "yaml", "yml"];

pub fn inputs() -> Vec<&'static str> {
    OFFICE.iter().map(|o| o.1).chain([MARKDOWN, HTML, TEXT, TABLE, REST]).flatten().copied().collect()
}

/// What `--convert-to` needs: the filter by name where the extension alone is ambiguous.
fn export(f: Family, to: &str) -> String {
    let filter = match (f, to) {
        (Writer, "pdf") => "writer_pdf_Export",
        (Calc, "pdf") => "calc_pdf_Export",
        (Impress, "pdf") => "impress_pdf_Export",
        (Draw, "pdf") => "draw_pdf_Export",
        (_, "docx") => "MS Word 2007 XML",
        (_, "doc") => "MS Word 97",
        (_, "odt") => "writer8",
        (_, "rtf") => "Rich Text Format",
        (_, "txt") => "Text (encoded):UTF8",
        (Writer, "html") => "HTML (StarWriter):EmbedImages",
        (_, "epub") => "EPUB",
        (_, "xlsx") => "Calc Office Open XML",
        (_, "xls") => "MS Excel 97",
        (_, "ods") => "calc8",
        // comma, quotes, UTF-8, every sheet
        (_, "csv") => "Text - txt - csv (StarCalc):44,34,76,1,,0,false,true,false,false,false,-1",
        (_, "html") => "HTML (StarCalc)",
        (_, "pptx") => "Impress Office Open XML",
        (_, "ppt") => "MS PowerPoint 97",
        (_, "odp") => "impress8",
        (_, "odg") => "draw8",
        (_, "png") => "draw_png_Export",
        _ => "draw_svg_Export",
    };
    format!("{to}:{filter}")
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Engine {
    /// LibreOffice, with the filter that opens the file when its name is not enough.
    Office(Family, &'static str),
    /// The browser of Windows prints it.
    Page,
    Pdf,
    Own,
}
type Route = (&'static str, Engine);

fn routes(ext: &str) -> Vec<Route> {
    const FROM_HTML: &str = "HTML (StarWriter)";
    let mut r: Vec<Route> = vec![];
    if let Some((f, _, out)) = OFFICE.iter().find(|o| o.1.contains(&ext)) {
        r.extend(out.iter().map(|o| (*o, Engine::Office(*f, ""))));
    }
    let writer = |list: &[&'static str], open| list.iter().map(|o| (*o, Engine::Office(Writer, open))).collect::<Vec<_>>();
    if ext == "pdf" {
        r.extend([("txt", Engine::Pdf), ("png", Engine::Pdf), ("jpg", Engine::Pdf)]);
        r.extend(writer(&["docx", "odt"], "writer_pdf_import"));
        r.push(("odg", Engine::Office(Draw, "")));
    } else if MARKDOWN.contains(&ext) {
        r.extend([("html", Engine::Own), ("pdf", Engine::Page), ("txt", Engine::Own)]);
        r.extend(writer(&["docx", "odt"], FROM_HTML));
    } else if HTML.contains(&ext) {
        r.extend([("pdf", Engine::Page), ("txt", Engine::Own)]);
        r.extend(writer(&["docx", "odt", "rtf", "doc", "epub"], FROM_HTML));
    } else if TEXT.contains(&ext) {
        r.extend([("pdf", Engine::Page), ("html", Engine::Own)]);
        r.extend(writer(&["docx", "odt", "rtf"], "Text (encoded):UTF8"));
    } else if ext == "epub" {
        r.extend([("html", Engine::Own), ("txt", Engine::Own), ("pdf", Engine::Page)]);
    } else if TABLE.contains(&ext) {
        r.push(("json", Engine::Own));
        r.extend(["xlsx", "ods", "xls", "pdf", "html"].map(|o| (o, Engine::Office(Calc, "csv"))));
    } else if ext == "json" {
        r.extend(["csv", "xml", "yaml"].map(|o| (o, Engine::Own)));
    } else if ext == "yaml" || ext == "yml" {
        r.push(("json", Engine::Own));
    }
    r
}
/// Whether LibreOffice, or the library that reads PDF and comes in its folder, does this one.
pub fn by_office(ext: &str, to: &str) -> bool {
    routes(ext).iter().any(|r| r.0 == to && matches!(r.1, Engine::Office(..) | Engine::Pdf))
}
/// What every one of these files can become.
pub fn targets<'a>(exts: impl Iterator<Item = &'a str>) -> Vec<&'static str> {
    let mut all: Option<Vec<&str>> = None;
    for e in exts {
        let r = routes(e);
        let has = |o: &&'static str| r.iter().any(|x| x.0 == *o);
        all = Some(match all {
            None => r.iter().map(|x| x.0).collect(),
            Some(mut a) => {
                a.retain(has);
                a
            }
        });
    }
    all.unwrap_or_default()
}

fn re(r: &str) -> Regex {
    Regex::new(r).expect("fixed pattern")
}
macro_rules! rx {
    ($r:expr) => {{
        static X: LazyLock<Regex> = LazyLock::new(|| re($r));
        &*X
    }};
}

// ---- pages

const CSS: &str = r#"body{font-family:"Segoe UI",Arial,sans-serif;max-width:820px;margin:2rem auto;padding:0 1rem;line-height:1.6;color:#1f2328}
pre,code{font-family:Consolas,"Cascadia Mono",monospace;background:#f6f8fa;border-radius:4px}pre{padding:12px;overflow:auto;white-space:pre-wrap}
code{padding:.1em .3em}table{border-collapse:collapse}td,th{border:1px solid #d0d7de;padding:4px 8px}img{max-width:100%}
blockquote{border-left:4px solid #d0d7de;margin:0;padding:0 1em;color:#59636e}h1,h2{border-bottom:1px solid #d8dee4;padding-bottom:.3em}"#;

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
/// The policy keeps the page still in any browser, whatever the cleaning may have missed.
fn wrap(title: &str, body: &str, css: &str) -> String {
    format!(r#"<!DOCTYPE html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="script-src 'none'; object-src 'none'"><title>{}</title><style>{}</style></head><body>{body}</body></html>"#, escape(title), css.replace("</", "<\\/"))
}
/// Formatting stays; whatever could run or load goes.
fn clean(html: &str) -> String {
    let mut b = ammonia::Builder::default();
    b.add_generic_attributes(["class", "id", "style"]).add_tags(["section", "input"]).add_tag_attributes("input", ["type", "checked", "disabled"]).add_url_schemes(["data"]).link_rel(None);
    b.clean(html).to_string()
}
fn markdown(file: &Path) -> R<String> {
    use pulldown_cmark::{Options, Parser, html};
    let s = text_of(file)?;
    let mut h = String::new();
    html::push_html(&mut h, Parser::new_ext(&s, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS));
    Ok(wrap(&tool::stem(file), &clean(&h), CSS))
}
/// The text in whatever encoding it was saved.
fn text_of(file: &Path) -> R<String> {
    match textfile::read(file, 200 << 20)? {
        Some(t) => Ok(t.text),
        None => Err("text?".into()),
    }
}
/// Same, minding the encoding the page declares.
fn html_of(file: &Path) -> R<String> {
    let b = std::fs::read(file).map_err(|e| e.to_string())?;
    if std::str::from_utf8(&b).is_err() && !b.starts_with(&[0xff, 0xfe]) && !b.starts_with(&[0xfe, 0xff]) {
        let head = String::from_utf8_lossy(&b[..b.len().min(2048)]).into_owned();
        if let Some(e) = rx!(r#"(?i)charset\s*=\s*["']?([\w-]+)"#).captures(&head).and_then(|c| encoding_rs::Encoding::for_label(c[1].as_bytes())) {
            return Ok(e.decode(&b).0.into_owned());
        }
    }
    text_of(file)
}
/// The visible text, with a line for each block.
fn plain(html: &str) -> String {
    const LINE: &str = "\u{e000}";
    const TAB: &str = "\u{e001}";
    let s = rx!(r"(?is)<head\b.*?</head\s*>|<script\b.*?</script\s*>|<style\b.*?</style\s*>|<!--.*?-->").replace_all(html, "");
    // inside <pre> the line breaks are the text
    let s = rx!(r"(?is)<pre\b.*?</pre\s*>").replace_all(&s, |c: &regex::Captures| c[0].replace("\r\n", LINE).replace('\n', LINE).replace(' ', "\u{e002}") + LINE);
    let s = rx!(r"\s+").replace_all(&s, " ");
    let s = rx!(r"(?i)</t[dh]\s*>").replace_all(&s, TAB);
    let s = rx!(r"(?i)<li\b[^>]*>").replace_all(&s, "$0- ");
    let s = rx!(r"(?i)<br\s*/?>|</(p|div|h[1-6]|li|tr|blockquote|section|article|ul|ol|table|dt|dd)\s*>").replace_all(&s, LINE);
    // without any tag allowed, what is left is the text with four entities
    let s = ammonia::Builder::empty().clean(&s).to_string();
    let s = s.replace(LINE, "\n").replace(TAB, "\t").replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
    let s = s.lines().map(|l| l.trim_end().strip_prefix(' ').unwrap_or(l.trim_end())).collect::<Vec<_>>().join("\n").replace('\u{e002}', " ");
    rx!(r"\n{3,}").replace_all(&s, "\n\n").trim().to_string()
}
/// For LibreOffice, which would fetch what a page points to: nothing from the network, and pictures still found from the folder of the page.
fn offline(html: &str, dir: &Path) -> String {
    // the text is UTF-8 by now, whatever the page declared
    let s = rx!(r"(?i)<base\b[^>]*>|<meta\b[^>]*charset[^>]*>").replace_all(html, "");
    let s = rx!(r#"(?is)<(img|link|iframe|frame|embed|object|source|audio|video|track|input|script)\b[^>]*?=\s*["']?\s*(https?:|ftp:|file:|//|\\\\)[^>]*>"#).replace_all(&s, "");
    let s = rx!(r#"(?i)\bbackground\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)|url\s*\(\s*["']?\s*(https?:|ftp:|file:|//|\\\\)[^)]*\)|@import[^;]*;"#).replace_all(&s, "");
    let base = format!(r#"<meta charset="utf-8"><base href="{}/">"#, page::url(dir));
    match rx!(r"(?i)<head\b[^>]*>").find(&s) {
        Some(m) => format!("\u{feff}{}{base}{}", &s[..m.end()], &s[m.end()..]),
        None => format!("\u{feff}<html><head>{base}</head>{s}</html>"),
    }
}

/// The whole book in one page that needs no other file.
fn epub(file: &Path) -> R<String> {
    let s = |e: zip::result::ZipError| e.to_string();
    let mut z = zip::ZipArchive::new(std::fs::File::open(file).map_err(|e| e.to_string())?).map_err(s)?;
    let mut left: u64 = 1 << 30;
    let mut get = |name: &str| -> Option<Vec<u8>> {
        let name = percent(name);
        let mut b = vec![];
        z.by_name(&name).ok()?.take(left).read_to_end(&mut b).ok()?;
        left = left.saturating_sub(b.len() as u64);
        Some(b)
    };
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').to_string();
    let attr = |tag: &str, a: &str| re(&format!(r#"(?i)\s{a}\s*=\s*["']([^"']*)["']"#)).captures(tag).map(|c| c[1].replace("&amp;", "&"));
    let container = get("META-INF/container.xml").map(text).ok_or("EPUB: container.xml")?;
    let opf_at = attr(&container, "full-path").ok_or("EPUB: container.xml")?;
    let opf = get(&opf_at).map(text).ok_or("EPUB: OPF")?;
    let items: HashMap<String, String> = rx!(r"(?i)<(?:\w+:)?item\b[^>]*>").find_iter(&opf).filter_map(|m| Some((attr(m.as_str(), "id")?, join(&opf_at, &attr(m.as_str(), "href")?)))).collect();
    let title = rx!(r"(?is)<dc:title[^>]*>(.*?)</dc:title>").captures(&opf).map_or_else(|| tool::stem(file), |c| plain(&c[1]));
    let mut css = String::from(CSS);
    let mut sheets: Vec<&String> = items.values().filter(|h| h.to_lowercase().ends_with(".css")).collect();
    sheets.sort();
    for h in sheets {
        css += "\n";
        css += &get(h).map(text).unwrap_or_default();
    }
    let mut parts = vec![];
    for m in rx!(r"(?i)<(?:\w+:)?itemref\b[^>]*>").find_iter(&opf) {
        let Some((doc, b)) = attr(m.as_str(), "idref").and_then(|i| items.get(&i)).and_then(|h| Some((h, get(h)?))) else { continue };
        let b = text(b);
        let body = rx!(r"(?is)<body\b[^>]*>(.*)</body\s*>").captures(&b).map_or(b.as_str(), |c| c.get(1).expect("group").as_str());
        // covers are often a picture inside a drawing
        let body = rx!(r#"(?is)<(?:\w+:)?image\b[^>]*?\s(?:xlink:)?href\s*=\s*["']([^"']+)["'][^>]*>"#).replace_all(body, r#"<img src="$1">"#);
        let body = rx!(r#"(?is)(<img\b[^>]*?\ssrc\s*=\s*)["']([^"']+)["']"#).replace_all(&body, |c: &regex::Captures| {
            let src = &c[2];
            if src.starts_with("data:") {
                return c[0].to_string();
            }
            let at = join(doc, &src.replace("&amp;", "&"));
            let mime = match tool::ext(Path::new(&at)).as_str() { "png" => "png", "jpg" | "jpeg" => "jpeg", "gif" => "gif", "svg" => "svg+xml", "webp" => "webp", _ => "" };
            match get(&at) {
                Some(b) if !mime.is_empty() => format!(r#"{}"data:image/{mime};base64,{}""#, &c[1], base64::engine::general_purpose::STANDARD.encode(b)),
                _ => format!(r#"{}"""#, &c[1]),
            }
        });
        parts.push(format!(r#"<section class="epub-chapter">{}</section>"#, clean(&body)));
    }
    if parts.is_empty() {
        return Err("EPUB: 0".into());
    }
    Ok(wrap(&title, &parts.join("\n<hr style=\"break-after:page;border:0\">\n"), &css))
}
fn percent(s: &str) -> String {
    if !s.contains('%') {
        return s.into();
    }
    let b = s.as_bytes();
    let mut v = vec![];
    let mut i = 0;
    while i < b.len() {
        match (b[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok()) {
            Some(c) => {
                v.push(c);
                i += 3;
            }
            None => {
                v.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8(v).unwrap_or_else(|_| s.into())
}
/// `href` as seen from the file `from`, inside the archive.
fn join(from: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or("");
    let mut v: Vec<&str> = if href.starts_with('/') { vec![] } else { from.split('/').collect() };
    v.pop();
    for x in href.split('/') {
        match x {
            "" | "." => {}
            ".." => drop(v.pop()),
            x => v.push(x),
        }
    }
    v.join("/")
}

// ---- data

/// The separator of the first line with something in it.
fn separator(text: &str) -> u8 {
    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let mut n = [(b',', 0), (b';', 0), (b'\t', 0), (b'|', 0)];
    let mut quoted = false;
    for c in line.bytes() {
        quoted ^= c == b'"';
        if let Some(x) = n.iter_mut().find(|x| x.0 == c && !quoted) {
            x.1 += 1;
        }
    }
    n.iter().rev().max_by_key(|x| x.1).filter(|x| x.1 > 0).map_or(b',', |x| x.0)
}
/// The text of a table and its separator. A first line "sep=;" is an order for Excel, and not data.
fn table(file: &Path, ext: &str) -> R<(String, u8)> {
    let s = text_of(file)?;
    if let Some((order, rest)) = s.split_once('\n') && let [b's' | b'S', b'e' | b'E', b'p' | b'P', b'=', sep] = order.trim_matches(['\r', ' ', '"']).as_bytes() {
        return Ok((rest.into(), *sep));
    }
    let sep = if ext == "tsv" { b'\t' } else { separator(&s) };
    Ok((s, sep))
}
/// The decimal mark that a value can only have, when it is written as a number: "1.50" and "1,234.56", but not "1.234".
fn mark(x: &str) -> Option<char> {
    let x = x.trim().trim_start_matches(['+', '-']).trim_end_matches('%');
    let (last, n) = (x.rfind(['.', ','])?, x.chars().filter(|c| ".,".contains(*c)).count());
    let (whole, part) = (&x[..last], &x[last + 1..]);
    let (this, other) = if x[last..].starts_with('.') { ('.', ',') } else { (',', '.') };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let groups = |s: &str| s.split(other).enumerate().all(|(i, g)| digits(g) && if i == 0 { g.len() < 4 } else { g.len() == 3 });
    (digits(part) && if n == 1 { digits(whole) && (part.len() != 3 || whole.starts_with('0') || whole.len() > 3) } else { groups(whole) }).then_some(this)
}
/// How a sheet reads the columns, in the words of the filter of LibreOffice: "column/2,language". `dot`: this Windows writes 1.5.
/// Codes stay as they are written: a postal code loses its first zero as a number, the number of a card or of an invoice its last
/// digits, a phone its plus. And a table with the other decimal mark says its language, or its numbers would become text, or others.
fn reading(s: &str, sep: u8, dot: bool) -> String {
    let code = |x: &str| {
        let x = x.trim();
        let digits = x.strip_prefix('+').unwrap_or(x);
        !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && (x.starts_with('+') || digits.len() > 1 && digits.starts_with('0') || digits.len() > 15)
    };
    let (mut codes, mut money) = (std::collections::BTreeSet::new(), vec![]);
    let (mut dots, mut commas, mut month_first) = (false, false, false);
    for row in csv::ReaderBuilder::new().has_headers(false).flexible(true).delimiter(sep).from_reader(s.as_bytes()).records().map_while(Result::ok) {
        for (i, x) in row.iter().enumerate() {
            if code(x) {
                codes.insert(i + 1);
            } else if x.contains(['$', '\u{20ac}', '\u{a3}']) {
                money.push(i + 1);
            } else if let Some(m) = mark(x) {
                (dots, commas) = (dots || m == '.', commas || m == ',');
            } else if let Some((_, rest)) = x.split_once('/') {
                month_first |= rest.split('/').next().and_then(|d| d.parse::<u8>().ok()).is_some_and(|d| (13..=31).contains(&d));
            }
        }
    }
    let language = match (dots, commas) {
        (true, false) if !dot => if month_first { ",1033" } else { ",2057" },
        (false, true) if dot => ",1046",
        _ => "",
    };
    // the dollars of the file would come out in the currency of this Windows
    if !language.is_empty() {
        codes.extend(money);
    }
    codes.iter().map(|i| format!("{i}/2")).collect::<Vec<_>>().join("/") + language
}
/// Whether this Windows writes 1.5, and not 1,5.
fn dots_here() -> bool {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_NOUSEROVERRIDE, LOCALE_SDECIMAL};
    let mut b = [0; 8];
    unsafe { GetLocaleInfoEx(windows::core::PCWSTR::null(), LOCALE_SDECIMAL | LOCALE_NOUSEROVERRIDE, Some(&mut b)) };
    b[0] != u16::from(b',')
}
fn csv_to_json(s: &str, sep: u8) -> R<Value> {
    let mut r = csv::ReaderBuilder::new().has_headers(false).flexible(true).delimiter(sep).from_reader(s.as_bytes());
    let mut rows = r.records().map(|r| r.map_err(|e| e.to_string()));
    let mut keys: Vec<String> = vec![];
    for (i, k) in rows.next().transpose()?.iter().flatten().enumerate() {
        // two columns with the same name are two columns
        let k = if k.trim().is_empty() { format!("col{}", i + 1) } else { k.trim().into() };
        let name = (1..).map(|n| if n == 1 { k.clone() } else { format!("{k}_{n}") }).find(|k| !keys.contains(k)).expect("endless");
        keys.push(name);
    }
    let mut out = vec![];
    for row in rows {
        let row = row?;
        for i in keys.len()..row.len() {
            keys.push(format!("col{}", i + 1));
        }
        out.push(Value::Object(keys.iter().enumerate().map(|(i, k)| (k.clone(), Value::String(row.get(i).unwrap_or("").into()))).collect()));
    }
    Ok(Value::Array(out))
}
fn word(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}
fn json_to_csv(v: &Value) -> R<Vec<u8>> {
    let rows: Vec<&Value> = v.as_array().map_or_else(|| vec![v], |a| a.iter().collect());
    let mut keys: Vec<&str> = vec![];
    let mut seen = std::collections::HashSet::new();
    for k in rows.iter().flat_map(|r| r.as_object().map_or_else(|| vec!["value"], |o| o.keys().map(String::as_str).collect())) {
        if seen.insert(k) {
            keys.push(k);
        }
    }
    let mut w = csv::WriterBuilder::new().terminator(csv::Terminator::CRLF).from_writer(vec![0xef, 0xbb, 0xbf]); // Excel needs the mark
    let e = |e: csv::Error| e.to_string();
    w.write_record(&keys).map_err(e)?;
    for r in rows {
        w.write_record(keys.iter().map(|k| r.as_object().map_or_else(|| if *k == "value" { word(r) } else { String::new() }, |o| o.get(*k).map(word).unwrap_or_default()))).map_err(e)?;
    }
    w.into_inner().map_err(|e| e.to_string())
}
fn xml(v: &Value, tag: &str, out: &mut String) {
    let mut t: String = tag.chars().map(|c| if c.is_alphanumeric() || "_.-".contains(c) { c } else { '_' }).collect();
    if !t.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        t.insert(0, '_');
    }
    if v.is_null() {
        *out += &format!("<{t}/>");
        return;
    }
    *out += &format!("<{t}>");
    match v {
        Value::Array(a) => a.iter().for_each(|v| xml(v, "item", out)),
        Value::Object(o) => o.iter().for_each(|(k, v)| xml(v, k, out)),
        // control characters do not exist in XML
        v => *out += &escape(&word(v)).replace(|c: char| c < ' ' && !"\t\n\r".contains(c), ""),
    }
    *out += &format!("</{t}>");
}
fn to_yaml(v: &Value) -> serde_yaml_ng::Value {
    use serde_yaml_ng::Value as Y;
    match v {
        Value::Null => Y::Null,
        Value::Bool(b) => Y::Bool(*b),
        Value::String(s) => Y::String(s.clone()),
        Value::Number(n) => match (n.as_u64(), n.as_i64(), n.as_f64()) {
            (Some(n), ..) => Y::Number(n.into()),
            (_, Some(n), _) => Y::Number(n.into()),
            (.., Some(n)) => Y::Number(n.into()),
            _ => Y::String(n.to_string()),
        },
        Value::Array(a) => Y::Sequence(a.iter().map(to_yaml).collect()),
        Value::Object(o) => Y::Mapping(o.iter().map(|(k, v)| (Y::String(k.clone()), to_yaml(v))).collect()),
    }
}
fn from_yaml(v: serde_yaml_ng::Value) -> Value {
    use serde_yaml_ng::Value as Y;
    match v {
        Y::Null => Value::Null,
        Y::Bool(b) => Value::Bool(b),
        Y::String(s) => Value::String(s),
        Y::Number(n) => n.as_u64().map(Number::from).or_else(|| n.as_i64().map(Number::from)).or_else(|| Number::from_f64(n.as_f64()?)).map_or_else(|| Value::String(n.to_string()), Value::Number),
        Y::Sequence(s) => Value::Array(s.into_iter().map(from_yaml).collect()),
        Y::Mapping(m) => Value::Object(m.into_iter().map(|(k, v)| (match from_yaml(k) { Value::String(s) => s, k => k.to_string() }, from_yaml(v))).collect::<Map<_, _>>()),
        Y::Tagged(t) => from_yaml(t.value),
    }
}

fn own(file: &Path, from: &str, to: &str) -> R<Vec<u8>> {
    let json = |v: &Value| serde_json::to_vec_pretty(v).map_err(|e| e.to_string());
    let html = |h: R<String>| h.map(|h| if to == "txt" { plain(&h) } else { h }.into_bytes());
    if MARKDOWN.contains(&from) {
        return html(markdown(file));
    }
    if HTML.contains(&from) {
        return html(html_of(file));
    }
    if from == "epub" {
        return html(epub(file));
    }
    if TABLE.contains(&from) {
        let (s, sep) = table(file, from)?;
        return json(&csv_to_json(&s, sep)?);
    }
    let s = text_of(file)?;
    match (from, to) {
        ("yaml" | "yml", _) => {
            let mut y: serde_yaml_ng::Value = serde_yaml_ng::from_str(&s).map_err(|e| e.to_string())?;
            y.apply_merge().map_err(|e| e.to_string())?;
            json(&from_yaml(y))
        }
        ("json", _) => {
            let v: Value = serde_json::from_str(&s).map_err(|e| e.to_string())?;
            match to {
                "csv" => json_to_csv(&v),
                "yaml" => serde_yaml_ng::to_string(&to_yaml(&v)).map(String::into_bytes).map_err(|e| e.to_string()),
                _ => {
                    let mut o = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
                    xml(&v, "root", &mut o);
                    Ok(o.into_bytes())
                }
            }
        }
        _ => Ok(wrap(&tool::name(file), &format!(r#"<pre style="background:none;font-size:10.5pt">{}</pre>"#, escape(&s)), CSS).into_bytes()),
    }
}

// ---- the queue

pub enum Event {
    Working,
    Done(Vec<PathBuf>),
    Failed(String),
}

/// The results of one could be taken for the other's: "a-Sheet.csv" and "a_html_1.png" are of "a", or of a file named so.
fn alike(a: &str, b: &str) -> bool {
    let of = |a: &str, b: &str| b.strip_prefix(a).is_some_and(|r| r.is_empty() || r.starts_with(['-', '_']));
    of(a, b) || of(b, a)
}

struct Item {
    n: usize,
    src: PathBuf,
    base: String,
}

/// Every file to `to`, inside `dir`. `names` gives each its reserved name; `home` keeps the profiles of LibreOffice and of the browser.
pub fn convert(files: &[PathBuf], to: &str, names: &[PathBuf], home: &Path, cancel: &AtomicBool, tell: &(dyn Fn(usize, Event) + Sync)) -> R<()> {
    let Some(dir) = names.first().and_then(|n| n.parent()) else { return Ok(()) };
    let tmp = tool::Temp::beside(dir)?;
    // files that LibreOffice can open and save the same way go in one start of the program
    let mut groups: Vec<(String, String, Vec<Item>)> = vec![];
    for (n, f) in files.iter().enumerate() {
        if cancel.load(Relaxed) {
            return Err("cancelled".into());
        }
        let ext = tool::ext(f);
        let Some((_, engine)) = routes(&ext).into_iter().find(|r| r.0 == to) else {
            tell(n, Event::Failed(format!(".{ext} -> .{to}")));
            continue;
        };
        let work = tmp.0.join(n.to_string());
        std::fs::create_dir(&work).map_err(|e| e.to_string())?;
        let e = |e: std::io::Error| e.to_string();
        // read here as text and handed over in UTF-8: LibreOffice would take any other encoding for it
        let copy = |name: String, s: String| {
            let p = work.join(name);
            std::fs::write(&p, s).map(|()| p).map_err(e)
        };
        let one = |out: PathBuf| tool::place(&out, &names[n]).map(|()| vec![names[n].clone()]);
        let r = match engine {
            Engine::Office(family, open) => {
                let (mut src, mut filter) = (Ok(f.clone()), open.to_string());
                if open == "csv" {
                    src = table(f, &ext).and_then(|(s, sep)| {
                        filter = format!("Text - txt - csv (StarCalc):{sep},34,76,1,{}", reading(&s, sep, dots_here()));
                        // the whole order to a program of Windows has 32,767 characters at most
                        if filter.len() > 30_000 { Err("columns".into()) } else { copy(format!("{}.csv", tool::stem(f)), s) }
                    });
                } else if MARKDOWN.contains(&ext.as_str()) || HTML.contains(&ext.as_str()) {
                    let here = f.parent().unwrap_or(dir);
                    src = if MARKDOWN.contains(&ext.as_str()) { markdown(f) } else { html_of(f) }.and_then(|h| copy(format!("{}.html", tool::stem(f)), offline(&h, here)));
                } else if TEXT.contains(&ext.as_str()) {
                    src = text_of(f).and_then(|s| copy(format!("{}.txt", tool::stem(f)), s));
                } else if garbage(f, &ext) {
                    src = Err("office".into());
                }
                match src {
                    Ok(src) => {
                        let (out, base) = (export(family, to), tool::stem(&src).to_lowercase());
                        // the results take the name of the source: two with alike names cannot go together
                        match groups.iter_mut().find(|g| g.0 == filter && g.1 == out && fits(&g.2, &src) && g.2.iter().all(|i| !alike(&i.base, &base))) {
                            Some(g) => g.2.push(Item { n, src, base }),
                            None => groups.push((filter, out, vec![Item { n, src, base }])),
                        }
                        continue;
                    }
                    Err(e) => Err(e),
                }
            }
            Engine::Pdf if to == "txt" => {
                tell(n, Event::Working);
                pdf::text(f, cancel).and_then(|s| {
                    if s.is_empty() {
                        return Err("no-text".into());
                    }
                    let p = work.join("a");
                    std::fs::write(&p, s).map_err(e)?;
                    one(p)
                })
            }
            Engine::Pdf => {
                tell(n, Event::Working);
                pictures(f, to, &work, &names[n], cancel)
            }
            Engine::Page => {
                tell(n, Event::Working);
                print(f, &ext, &work, home, cancel).and_then(one)
            }
            Engine::Own => {
                tell(n, Event::Working);
                own(f, &ext, to).and_then(|b| {
                    let p = work.join("a");
                    std::fs::write(&p, b).map_err(e)?;
                    one(p)
                })
            }
        };
        match r {
            Err(e) if e == "cancelled" => return Err(e),
            Err(e) => tell(n, Event::Failed(e)),
            Ok(v) => tell(n, Event::Done(v)),
        }
    }
    for (g, (open, out, items)) in groups.iter().enumerate() {
        items.iter().for_each(|i| tell(i.n, Event::Working));
        let made = tmp.0.join(format!("lo{g}"));
        std::fs::create_dir(&made).map_err(|e| e.to_string())?;
        let r = office(items.iter().map(|i| i.src.as_path()), open, out, &made, home, cancel);
        if cancel.load(Relaxed) {
            return Err("cancelled".into());
        }
        let list: Vec<PathBuf> = std::fs::read_dir(&made).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
        for i in items {
            tell(i.n, match collect(&list, i, to, &names[i.n]) {
                Ok(v) => Event::Done(v),
                Err(e) if e.is_empty() && secret(&i.src) => Event::Failed("password-office".into()),
                Err(e) if e.is_empty() => Event::Failed(r.as_ref().map_or_else(Clone::clone, Clone::clone)),
                Err(e) => Event::Failed(e),
            });
        }
    }
    Ok(())
}

/// Whether one more file goes in the same start of LibreOffice: Windows takes 32,767 characters, and some are for the rest of the line.
fn fits(items: &[Item], src: &Path) -> bool {
    let long = |p: &Path| p.as_os_str().encode_wide().count() + 3;
    items.iter().map(|i| long(&i.src)).sum::<usize>() + long(src) < 28_000
}
/// Puts what LibreOffice made for one file in its place. An empty error means that it made nothing.
fn collect(list: &[PathBuf], i: &Item, to: &str, name: &Path) -> R<Vec<PathBuf>> {
    let low = |p: &Path| tool::name(p).to_lowercase();
    let dir = name.parent().unwrap_or(Path::new(""));
    if let Some(main) = list.iter().find(|p| low(p) == format!("{}.{to}", i.base)) {
        tool::place(main, name)?;
        let mut v = vec![name.to_path_buf()];
        // a spreadsheet page keeps its pictures beside it, by name: one that exists stays as it is
        for x in list.iter().filter(|p| *p != main && low(p).starts_with(&format!("{}_", i.base))) {
            let to = dir.join(tool::name(x));
            if tool::place(x, &to).is_ok() {
                v.push(to);
            }
        }
        return Ok(v);
    }
    // one file for each sheet: "name-Sheet.csv"
    let mut sheets: Vec<&PathBuf> = list.iter().filter(|p| low(p).starts_with(&format!("{}-", i.base)) && tool::ext(p) == to).collect();
    sheets.sort();
    let mut v = vec![];
    for x in sheets {
        let to = tool::free_name(dir, &tool::stem(x), to, &mut vec![]);
        tool::place(x, &to)?;
        v.push(to);
    }
    if v.is_empty() { Err(String::new()) } else { Ok(v) }
}

/// Whether what is inside cannot be a document of this kind: LibreOffice would print the bytes as if they were a text, page after page.
fn garbage(f: &Path, ext: &str) -> bool {
    let mut b = vec![];
    let zipped = ext == "rtf" || ["doc", "dot", "xls", "xlt", "ppt", "pps", "pot"].iter().any(|k| ext.strip_prefix(k).is_some_and(|r| r == "x" || r == "m")) || ["odt", "ott", "ods", "ots", "odp", "otp"].contains(&ext);
    zipped && std::fs::File::open(f).is_ok_and(|f| f.take(4096).read_to_end(&mut b).is_ok()) && b.contains(&0) && ![&b"PK"[..], b"\xd0\xcf", b"\xff\xfe", b"\xfe\xff"].iter().any(|k| b.starts_with(k))
}
/// Whether a document is closed by a password: Office puts it whole inside another file, and OpenDocument says it in its list.
fn secret(f: &Path) -> bool {
    let Ok(mut z) = std::fs::File::open(f) else { return false };
    let mut b = vec![];
    if (&mut z).take(8).read_to_end(&mut b).is_ok() && b == b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1" {
        let name: Vec<u8> = "EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes).collect();
        return z.take(256 << 20).read_to_end(&mut b).is_ok() && b.windows(name.len()).any(|w| w == name);
    }
    let mut s = String::new();
    zip::ZipArchive::new(z).is_ok_and(|mut z| z.by_name("META-INF/manifest.xml").is_ok_and(|f| f.take(16 << 20).read_to_string(&mut s).is_ok())) && s.contains("encryption-data")
}
/// Returns what the program said, for when a file is missing.
fn office<'a>(files: impl Iterator<Item = &'a Path>, open: &str, out: &str, dir: &Path, home: &Path, cancel: &AtomicBool) -> Result<String, String> {
    static ONE: Mutex<()> = Mutex::new(()); // one at a time for each profile
    let _one = loop {
        match ONE.try_lock() {
            Ok(g) => break g,
            Err(TryLockError::Poisoned(e)) => break e.into_inner(),
            Err(_) if cancel.load(Relaxed) => return Err("cancelled".into()),
            Err(_) => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    let mut c = tool::gentle(&tool::soffice().ok_or("office-missing")?);
    c.arg(format!("-env:UserInstallation={}", page::url(&home.join("lo-profile"))));
    c.args(["--headless", "--invisible", "--nologo", "--norestore", "--nolockcheck", "--nodefault", "--nofirststartwizard"]);
    if !open.is_empty() {
        c.arg(format!("--infilter={open}"));
    }
    c.args(["--convert-to", out, "--outdir"]).arg(dir);
    let mut n = 0;
    for f in files {
        c.arg(f);
        n += 1;
    }
    let o = tool::run(c, vec![], Duration::from_secs(60 * (3 + n)), cancel)?;
    let said = format!("{}\n{}", o.stderr, String::from_utf8_lossy(&o.stdout));
    let bad: Vec<&str> = said.lines().filter(|l| l.to_lowercase().contains("error")).collect();
    Err(if bad.is_empty() { "office".into() } else { tool::last_lines(&bad.join("\n"), 1) })
}

fn pictures(f: &Path, to: &str, work: &Path, name: &Path, cancel: &AtomicBool) -> R<Vec<PathBuf>> {
    let dir = name.parent().unwrap_or(Path::new(""));
    let (mut v, mut taken) = (vec![], vec![]);
    let r = pdf::pictures(f, cancel, |i, n, all| {
        let p = work.join("page");
        if to == "jpg" {
            let e = jpeg_encoder::Encoder::new_file(&p, 90).map_err(|e| e.to_string())?;
            let size = |v: u32| u16::try_from(v).map_err(|e| e.to_string());
            e.encode(&i, size(i.width())?, size(i.height())?, jpeg_encoder::ColorType::Rgb).map_err(|e| e.to_string())?;
        } else {
            i.save_with_format(&p, image::ImageFormat::Png).map_err(|e| e.to_string())?;
        }
        let to = if all == 1 { name.to_path_buf() } else { tool::free_name(dir, &format!("{}-p{:03}", tool::stem(name), n + 1), to, &mut taken) };
        tool::place(&p, &to)?;
        v.push(to);
        Ok(())
    });
    match r {
        Ok(()) if v.is_empty() => Err("PDF: 0".into()),
        Ok(()) => Ok(v),
        Err(e) => {
            // half a document is not a result
            v.iter().for_each(|p| drop(std::fs::remove_file(p)));
            Err(e)
        }
    }
}

fn print(f: &Path, ext: &str, work: &Path, home: &Path, cancel: &AtomicBool) -> R<PathBuf> {
    let here = f.parent().ok_or("path")?;
    let made = if MARKDOWN.contains(&ext) {
        // pictures written beside the text are still found
        Some(markdown(f)?.replacen("<head>", &format!(r#"<head><base href="{}/">"#, page::url(here)), 1))
    } else if ext == "epub" {
        Some(epub(f)?)
    } else if TEXT.contains(&ext) {
        Some(String::from_utf8_lossy(&own(f, ext, "html")?).into_owned())
    } else {
        None
    };
    let src = match &made {
        Some(h) => {
            let p = work.join("page.html");
            std::fs::write(&p, h).map_err(|e| e.to_string())?;
            p
        }
        None => f.to_path_buf(),
    };
    let out = work.join("page.pdf");
    if page::available() {
        page::to_pdf(&src, &[here.to_path_buf()], &out, &home.join("webview"), cancel)?;
        return Ok(out);
    }
    // a Windows without WebView2: LibreOffice prints it, with a simpler look
    let h = html_of(&src)?;
    let s = work.join("simple.html");
    std::fs::write(&s, offline(&h, here)).map_err(|e| e.to_string())?;
    let r = office([s.as_path()].into_iter(), "HTML (StarWriter)", "pdf:writer_pdf_Export", work, home, cancel);
    let p = work.join("simple.pdf");
    if p.is_file() { Ok(p) } else { Err(r.unwrap_or_else(|e| e)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_document_with_a_password_says_so() {
        let t = tool::Temp::new().unwrap();
        let f = t.0.join("a.docx");
        let name: Vec<u8> = "EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let head = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";
        for (b, is) in [([&head[..], &[0; 600], &name].concat(), true), ([&head[..], &[0; 600]].concat(), false), (b"x".to_vec(), false)] {
            std::fs::write(&f, b).unwrap();
            assert_eq!(secret(&f), is);
        }
        for (s, is) in [("<manifest:encryption-data/>", true), ("<manifest:file-entry/>", false)] {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&f).unwrap());
            z.start_file("META-INF/manifest.xml", zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut z, s.as_bytes()).unwrap();
            z.finish().unwrap();
            assert_eq!(secret(&f), is);
        }
    }
    #[test]
    fn alike_names_go_apart() {
        assert!(alike("vendas", "vendas-2024") && alike("a_b", "a") && alike("a", "a"));
        // a start of the program has a limit of length
        let i = |n: usize| Item { n, src: format!(r"C:\{}.docx", "a".repeat(190)).into(), base: String::new() };
        assert!(fits(&[], &i(0).src) && fits(&(0..100).map(i).collect::<Vec<_>>(), &i(0).src) && !fits(&(0..150).map(i).collect::<Vec<_>>(), &i(0).src));
        assert!(!alike("vendas", "vendas2") && !alike("vendas-1", "vendas-2"));
    }

    #[test]
    fn what_can_become_what() {
        assert_eq!(targets(["docx", "odt"].into_iter())[0], "pdf");
        assert_eq!(targets(["xlsx", "csv"].into_iter()), ["pdf", "xlsx", "xls", "ods", "html"]);
        assert!(targets(["docx", "json"].into_iter()).is_empty() && targets(["exe"].into_iter()).is_empty());
        for i in inputs() {
            let r = routes(i);
            assert!(!r.is_empty(), "{i}");
            assert!(r.iter().enumerate().all(|(n, a)| r[..n].iter().all(|b| a.0 != b.0)), "{i}");
        }
    }
    #[test]
    fn data_goes_and_comes_back() {
        assert_eq!((separator("a;b;\"c,d,e,f\"\n"), separator("a\tb"), separator("abc")), (b';', b'\t', b','));
        assert_eq!(reading("a;b;c;d;e\r\n0,5;01310;10;+5511999998888;0\r\n1;2;4111111111111111;x;-3\r\n", b';', false), "2/2/3/2/4/2");
        for (x, m) in [("1.50", Some('.')), ("-1,234.56", Some('.')), ("0.125", Some('.')), ("5,5%", Some(',')), ("1.234,56", Some(',')), ("1.234", None), ("1,234", None), ("1.2.3", None), ("192.168.0.10", None), ("a.5", None), ("12", None), (".", None)] {
            assert_eq!(mark(x), m, "{x}");
        }
        // the table of a program read in a Windows of Brazil, and the other way round
        let us = "a,b,c,d\n1.5,\"1,234\",$10.00,2/12/2026\n";
        assert_eq!((reading(us, b',', false), reading(us, b',', true)), ("3/2,2057".into(), String::new()));
        assert_eq!(reading(&us.replace("2/12", "2/22"), b',', false), "3/2,1033");
        assert_eq!((reading("a;b\n1,50;R$ 3,00", b';', true), reading("a;b\n1,50;R$ 3,00", b';', false)), ("2/2,1046".into(), String::new()));
        let v = csv_to_json("nome;idade;nome\r\n\"Zé \"\"X\"\"; Silva\";30;b\r\nAna;\"1\n2\"\r\n", b';').unwrap();
        assert_eq!(v, serde_json::json!([{"nome": "Zé \"X\"; Silva", "idade": "30", "nome_2": "b"}, {"nome": "Ana", "idade": "1\n2", "nome_2": ""}]));
        let c = String::from_utf8(json_to_csv(&serde_json::json!([{"a": 1, "b": [1, 2]}, {"a": "x,y", "c": null}, 5])).unwrap()).unwrap();
        assert_eq!(c, "\u{feff}a,b,c,value\r\n1,\"[1,2]\",,\r\n\"x,y\",,,\r\n,,,5\r\n");
        let j: Value = serde_json::from_str(r#"{"z":1,"a b":[true,null,-2,1.5,18446744073709551615],"t":"<&> yes"}"#).unwrap();
        let y = serde_yaml_ng::to_string(&to_yaml(&j)).unwrap();
        assert_eq!(from_yaml(serde_yaml_ng::from_str(&y).unwrap()), j, "{y}");
        let mut x = String::new();
        xml(&j, "root", &mut x);
        assert_eq!(x, "<root><z>1</z><a_b><item>true</item><item/><item>-2</item><item>1.5</item><item>18446744073709551615</item></a_b><t>&lt;&amp;&gt; yes</t></root>");
    }
    #[test]
    fn pages_are_harmless_and_readable() {
        let c = clean(r#"<p onclick="x()" class="a">Oi<scr<script>x</script>ipt>alert(1)</script><a href="java&#115;cript:x()">l</a><img src="data:image/png;base64,AA" onerror=x></p>"#);
        assert!(!c.contains("onclick") && !c.contains("onerror") && !c.contains("<script") && !c.contains("javascript:") && c.contains("class=\"a\"") && c.contains("data:image"), "{c}");
        let p = plain("<head><title>T</title></head><h1>Olá &amp; ma&ccedil;&atilde;</h1>\n<p>um\n  dois<br>três &lt;b&gt;</p><ul><li>x</li><li>y</li></ul><table><tr><td>1</td><td>2</td></tr></table><pre>a\n   b</pre><script>no</script>");
        assert_eq!(p, "Olá & maçã\num dois\ntrês <b>\n- x\n- y\n\n1\t2\n\na\n   b");
        let o = offline(r#"<html><head><base href="http://e.com/"></head><img src="http://e.com/x.png"><img src='a.png'><td background="//e/x"><p style="background:url(//e/x)">oi</p><a href="http://e.com">l</a>"#, Path::new(r"C:\a b"));
        assert!(o.contains(r#"<base href="file:///C:/a%20b/">"#) && o.contains("a.png") && !o.contains("x.png") && !o.contains("//e/x") && o.contains("<a href="), "{o}");
        assert_eq!((join("OEBPS/t/c.xhtml", "../i/x.png#a"), join("c.opf", "a.html")), ("OEBPS/i/x.png".into(), "a.html".into()));
    }

    /// Real files of the PC that develops this: `DARKHUB_DOCS` is their folder and the results stay in `DARKHUB_OUT`.
    #[test]
    #[ignore = "needs a folder of samples"]
    fn real_files() {
        let (Some(from), Some(out)) = (std::env::var_os("DARKHUB_DOCS"), std::env::var_os("DARKHUB_OUT")) else { return };
        let out = PathBuf::from(out);
        let files: Vec<PathBuf> = std::fs::read_dir(from).unwrap().flatten().map(|e| e.path()).filter(|p| !routes(&tool::ext(p)).is_empty()).collect();
        for to in ["pdf", "txt", "png", "docx", "html"] {
            let v: Vec<PathBuf> = files.iter().filter(|f| routes(&tool::ext(f)).iter().any(|r| r.0 == to)).cloned().collect();
            let mut taken = vec![];
            let names: Vec<PathBuf> = v.iter().map(|f| tool::free_name(&out, &format!("{}-{}", tool::stem(f), tool::ext(f)), to, &mut taken)).collect();
            let t = std::time::Instant::now();
            convert(&v, to, &names, &out.join("home"), &AtomicBool::new(false), &|n, e| match e {
                Event::Working => {}
                Event::Done(d) => println!("{:6.1}s {} -> {to}: {} file(s)", t.elapsed().as_secs_f64(), tool::name(&v[n]), d.len()),
                Event::Failed(e) => println!("{:6.1}s {} -> {to}: FAILED {e}", t.elapsed().as_secs_f64(), tool::name(&v[n])),
            })
            .unwrap();
        }
    }

    fn book(p: &Path) {
        let mut z = zip::ZipWriter::new(std::fs::File::create(p).unwrap());
        let mut png = vec![];
        image::RgbImage::from_pixel(4, 4, image::Rgb([200, 0, 0])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let files: [(&str, &[u8]); 5] = [
            ("META-INF/container.xml", b"<container><rootfiles><rootfile full-path=\"O/c.opf\"/></rootfiles></container>"),
            ("O/c.opf", "<package><metadata><dc:title>Livro é bom</dc:title></metadata><manifest><item id='a' href='t/a%20b.xhtml'/><item id=\"b\" href=\"t/b.xhtml\"/></manifest><spine><itemref idref=\"b\"/><itemref idref='a'/></spine></package>".as_bytes()),
            ("O/t/a b.xhtml", b"<html><body><p>second</p></body></html>"),
            ("O/t/b.xhtml", b"<html><body><svg><image xlink:href='../i.png'/></svg><p>first</p><script>x</script></body></html>"),
            ("O/i.png", &png),
        ];
        for (n, b) in files {
            z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b).unwrap();
        }
        z.finish().unwrap();
    }

    /// Every route from each kind of source, with the real programs. Office files come from the first conversions.
    #[test]
    fn every_route_works() {
        let t = tool::Temp::new().unwrap();
        let no = AtomicBool::new(false);
        let home = t.0.join("home");
        let src = t.0.join("çom espaço");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.md"), "# Título\n\nOlá **mundo** ação\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n![x](i.png)\n").unwrap();
        image::RgbImage::from_pixel(30, 30, image::Rgb([0, 150, 0])).save(src.join("i.png")).unwrap();
        std::fs::write(src.join("b.html"), b"<html><head><meta charset=iso-8859-1></head><h1>Ol\xe1 mundo a\xe7\xe3o</h1><img src=i.png></html>").unwrap();
        std::fs::write(src.join("c.txt"), b"Ol\xe1 mundo a\xe7\xe3o\r\n  dois\r\n").unwrap();
        std::fs::write(src.join("d.csv"), "nome;valor;cep;conta\r\nOlá mundo ação;1,5;01310;12345678901234567890\r\n").unwrap();
        std::fs::write(src.join("e.json"), r#"[{"nome":"Olá mundo ação","n":1}]"#).unwrap();
        std::fs::write(src.join("f.yaml"), "nome: Olá mundo ação\n").unwrap();
        book(&src.join("g.epub"));
        const NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" office:version="1.2""#;
        for (name, kind, tag) in [("h.fodp", "presentation", "presentation"), ("i.fodg", "graphics", "drawing")] {
            std::fs::write(src.join(name), format!(r#"<?xml version="1.0" encoding="UTF-8"?><office:document {NS} office:mimetype="application/vnd.oasis.opendocument.{kind}"><office:body><office:{tag}><draw:page draw:name="p"><draw:frame svg:x="2cm" svg:y="2cm" svg:width="12cm" svg:height="3cm"><draw:text-box><text:p>Olá mundo ação</text:p></draw:text-box></draw:frame></draw:page></office:{tag}></office:body></office:document>"#)).unwrap();
        }
        let state = Mutex::new(vec![]);
        let run = |files: &[PathBuf], to: &str| -> Vec<Result<Vec<PathBuf>, String>> {
            let out = t.0.join("out");
            std::fs::create_dir_all(&out).unwrap();
            let mut taken = vec![];
            let names: Vec<PathBuf> = files.iter().map(|f| tool::free_name(&out, &tool::stem(f), to, &mut taken)).collect();
            *state.lock().unwrap() = files.iter().map(|_| Err("nothing told".to_string())).collect();
            let r: R<()> = convert(files, to, &names, &home, &no, &|n, e| match e {
                Event::Working => {}
                Event::Done(v) => state.lock().unwrap()[n] = Ok(v),
                Event::Failed(e) => state.lock().unwrap()[n] = Err(e),
            });
            r.unwrap();
            std::mem::take(&mut *state.lock().unwrap())
        };
        // the text of a result, to know that what matters arrived
        let words = |p: &Path| -> String {
            match tool::ext(p).as_str() {
                "pdf" => pdf::text(p, &no).unwrap(),
                "pptx" | "odp" | "docx" | "odt" | "xlsx" | "ods" | "epub" | "odg" => {
                    let mut z = zip::ZipArchive::new(std::fs::File::open(p).unwrap()).unwrap();
                    let mut s = String::new();
                    for i in 0..z.len() {
                        let mut f = z.by_index(i).unwrap();
                        let n = f.name().unwrap().into_owned();
                        if n.ends_with("xml") || n.ends_with("xhtml") {
                            f.read_to_string(&mut s).unwrap();
                        }
                    }
                    s
                }
                "ppt" | "doc" | "xls" => String::from_utf16_lossy(&std::fs::read(p).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) + &encoding_rs::WINDOWS_1252.decode(&std::fs::read(p).unwrap()).0,
                "rtf" => std::fs::read_to_string(p).unwrap().replace("\\'e1", "á").replace("\\'e7", "ç").replace("\\'e3", "ã").replace("\\u225\\'e1", "á"),
                _ => std::fs::read_to_string(p).unwrap_or_default(),
            }
        };
        let mut made: HashMap<String, PathBuf> = HashMap::new();
        let mut queue: Vec<PathBuf> = ["a.md", "b.html", "c.txt", "d.csv", "e.json", "f.yaml", "g.epub", "h.fodp", "i.fodg"].iter().map(|n| src.join(n)).collect();
        let mut tried = vec![];
        let mut bad = vec![];
        let mut i = 0;
        while i < queue.len() {
            let f = queue[i].clone();
            i += 1;
            for (to, engine) in routes(&tool::ext(&f)) {
                tried.push((tool::ext(&f), to));
                match run(std::slice::from_ref(&f), to).remove(0) {
                    Err(e) => bad.push(format!("{} -> {to} ({engine:?}): {e}", tool::name(&f))),
                    Ok(v) => {
                        let w = words(&v[0]);
                        let want = if tool::name(&f).starts_with('g') { "first" } else { "mundo" };
                        println!("{} -> {to}: {} file(s), {} bytes", tool::name(&f), v.len(), v[0].metadata().unwrap().len());
                        if !["png", "jpg", "svg", "odg", "rtf"].contains(&to) && !(w.contains(want) || w.contains("Ol\u{e1}")) {
                            bad.push(format!("{} -> {to}: text lost: {}", tool::name(&f), w.chars().take(300).collect::<String>()));
                        }
                        // a sheet does not make numbers of codes
                        if tool::name(&f) == "d.csv" && ["xlsx", "ods", "html"].contains(&to) && !(w.contains("01310") && w.contains("12345678901234567890")) {
                            bad.push(format!("d.csv -> {to}: a code became a number"));
                        }
                        // the encodings
                        if ["txt", "html", "json", "csv", "xml", "yaml", "pdf", "docx", "odt", "xlsx", "ods", "pptx", "odp"].contains(&to) && want == "mundo" && !w.contains("ção") && !w.contains("&ccedil;") {
                            bad.push(format!("{} -> {to}: accents lost: {}", tool::name(&f), w.chars().take(300).collect::<String>()));
                        }
                        // one source of each office format
                        if ["docx", "doc", "odt", "rtf", "xlsx", "pdf", "odg", "pptx", "ppt"].contains(&to) && !made.contains_key(to) {
                            made.insert(to.into(), v[0].clone());
                            queue.push(v[0].clone());
                        }
                    }
                }
            }
        }
        println!("{} routes", tried.len());
        assert!(bad.is_empty(), "{}", bad.join("\n"));

        // two with the same name in one queue, a broken one between them, and nothing replaced
        let other = src.join("x");
        std::fs::create_dir(&other).unwrap();
        std::fs::copy(src.join("c.txt"), other.join("c.txt")).unwrap();
        std::fs::write(src.join("z.json"), "{").unwrap();
        std::fs::write(t.0.join("out/c.docx"), "mine").unwrap();
        let r = run(&[src.join("c.txt"), src.join("z.json"), other.join("c.txt")], "docx");
        assert!(r[0].is_ok() && r[1].is_err() && r[2].is_ok() && r[0] != r[2], "{r:?}");
        assert_eq!(std::fs::read(t.0.join("out/c.docx")).unwrap(), b"mine");
        assert!(run(&[src.join("z.json")], "yaml")[0].is_err());
        // two sheets
        std::fs::write(src.join("two.fods"), r#"<?xml version="1.0"?><office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" office:version="1.2" office:mimetype="application/vnd.oasis.opendocument.spreadsheet"><office:body><office:spreadsheet><table:table table:name="Um"><table:table-row><table:table-cell office:value-type="string"><text:p>one</text:p></table:table-cell></table:table-row></table:table><table:table table:name="Dois"><table:table-row><table:table-cell office:value-type="string"><text:p>two</text:p></table:table-cell></table:table-row></table:table></office:spreadsheet></office:body></office:document>"#).unwrap();
        let r = run(&[src.join("two.fods")], "csv").remove(0).unwrap();
        assert_eq!(r.len(), 2, "{r:?}");
        // numbers with either decimal mark are numbers in any Windows, and the order for Excel is not a line of the table
        std::fs::write(src.join("us.csv"), "a,b,c\n1.5,\"1,234.56\",12/31/2026\n").unwrap();
        std::fs::write(src.join("br.csv"), "sep=;\r\na;b;c\r\n1,5;1.234,56;31/12/2026\r\n").unwrap();
        for r in run(&[src.join("us.csv"), src.join("br.csv")], "xlsx") {
            let w = words(&r.unwrap()[0]);
            assert!(["<v>1.5</v>", "<v>1234.56</v>", "<v>46387</v>"].iter().all(|v| w.contains(v)) && !w.contains("sep="), "{w}");
        }
        assert_eq!(std::fs::read_to_string(&run(&[src.join("br.csv")], "json").remove(0).unwrap()[0]).unwrap().split_whitespace().collect::<String>(), r#"[{"a":"1,5","b":"1.234,56","c":"31/12/2026"}]"#);
        // a sheet as Excel 2 made it, which programs of shops still write
        let row = |id: u16, b: &[u8]| [&id.to_le_bytes()[..], &(b.len() as u16).to_le_bytes(), b].concat();
        std::fs::write(src.join("loja.xls"), [row(9, &[2, 0, 16, 0]), row(4, b"\0\0\0\0\0\0\0\x04Nome"), row(3, &[&[1, 0, 0, 0, 0, 0, 0][..], &10.5f64.to_le_bytes()].concat()), row(10, &[])].concat()).unwrap();
        let r = std::fs::read_to_string(&run(&[src.join("loja.xls")], "csv").remove(0).unwrap()[0]).unwrap();
        assert!(r.contains("Nome") && r.contains("10"), "{r}");
        std::fs::write(src.join("wide.csv"), vec!["007"; 6000].join(",")).unwrap();
        assert_eq!(run(&[src.join("wide.csv")], "xlsx").remove(0).unwrap_err(), "columns");
        assert!(std::fs::read_dir(t.0.join("out")).unwrap().flatten().all(|e| !tool::name(&e.path()).starts_with('.')), "no leftovers");
    }
}
