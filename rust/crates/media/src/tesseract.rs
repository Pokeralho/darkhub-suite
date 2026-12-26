//! The Tesseract recognizer: more languages than Windows has installed, and how sure it is of what it read. It runs on this
//! PC; only its language files come from the internet, once each.
use crate::recognize::{Found, Word, place};
use crate::tool;
use dh_core::{i18n::I18n, proc, settings, web};
use image::GrayImage;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// SHA-256 and name of every file that runs; `fetch-tesseract.ps1` ships the same list.
const FILES: &str = include_str!("tesseract.sha256");
/// Languages as tesseract writes them, and the text key of their name. Same list as the Electron edition, but with
/// Portuguese before English: the first one weighs more, and with English first "às" loses its accent.
pub const LANGS: [(&str, &str); 11] = [
    ("por+eng", "ocr.langPorEng"), ("por", "ocr.langPor"), ("eng", "ocr.langEng"), ("spa+eng", "ocr.langSpa"), ("fra+eng", "ocr.langFra"), ("deu+eng", "ocr.langDeu"),
    ("ita+eng", "ocr.langIta"), ("rus+eng", "ocr.langRus"), ("jpn+eng", "ocr.langJpn"), ("chi_sim+eng", "ocr.langChi"), ("kor+eng", "ocr.langKor"),
];
pub const LAYOUTS: [(u8, &str); 5] = [(3, "ocr.psm.auto"), (4, "ocr.psm.column"), (6, "ocr.psm.block"), (7, "ocr.psm.line"), (11, "ocr.psm.sparse")];

/// A language file: the package's hash and size, then the ones of what is in it.
struct Data {
    name: &'static str,
    gz: (&'static str, u64),
    raw: (&'static str, u64),
}
const DATA: [Data; 10] = [
    Data { name: "eng", gz: ("45b4cb346724ac1774f1c36f42f182b887bcdb28ebe63e6fff90ac41f3fcff91", 2_952_873), raw: ("5dc5d8d640a212c9d6184921ba103b186f50e0fed9ee716c53e6b312b400d747", 5_199_098) },
    Data { name: "por", gz: ("dacebc1386ddaaf8389f81094236cca0d690897cde693d48cbdaa881c86e2b4c", 1_392_239), raw: ("42fab1f017aedab69b92bdecc01bbb11166cd3b177575612ee860f8e2825ece0", 2_422_444) },
    Data { name: "spa", gz: ("40be52f97b5d4eb7460073dc1f94cd546b27150333c0bf854ed7e7132db6bceb", 2_100_190), raw: ("0062377729b81cc268b1822f09eb1c08c09f3f7f1c6b422540b51555a7eeea70", 3_379_457) },
    Data { name: "fra", gz: ("d611139672b3752c7097e671e4a1d9209dfd37f2aeb081ef6487fba3351e9255", 707_406), raw: ("bf83833fa957ff0076f6aa93f69e3bdf7b014dea829ea0c0d6be6b48a3ceef6d", 1_248_107) },
    Data { name: "deu", gz: ("306c4280d0cbed46fbff727486bd43b92730181bae80f56941a091f363bdf28b", 1_333_102), raw: ("a1b72cc25753eac167edfef5af4448a8dc34973503a2265c34c84520f896eb03", 2_070_514) },
    Data { name: "ita", gz: ("f702fcfad297ce028ede3626d1467b67939f23ff23595f9badd54681cf25a4d3", 1_660_998), raw: ("36ec897f5f1f489b257801881286167a79b99a16040c6fbc7e3e30f03821b10b", 3_126_172) },
    Data { name: "rus", gz: ("f51f5edc992249ff9b70a227b22f242dfa47b2b1bbc7ae0ea74908640c101f6a", 2_679_598), raw: ("eb9be824435f6bb0f993925acb85fd842c8418d6db7613c818e749e619a1ad6d", 5_053_706) },
    Data { name: "jpn", gz: ("2b63ebfbf1484de4a08ce53b29ef98a1c17658a93cbd38acb665d7d316d0be88", 2_030_256), raw: ("1a0175291ea145d4a66be681d1084496f10af938aacab247c5d40b31359a604e", 3_039_374) },
    Data { name: "chi_sim", gz: ("b8a23f10c7de500891eb458a8adc9cc58ab7f242f08b7d149f5e9aea4ad5db7c", 1_718_768), raw: ("9784f7c917c546424b690fcde708ce1f604a4393d08bb51ddab146d7d7c794e6", 2_471_033) },
    Data { name: "kor", gz: ("78c21276ab14c9bb734d83be1055d9fe5469a4e7e977c51ad385be5737e61126", 1_572_336), raw: ("ec1749377d49ac38fb3d3cd05dd5e2a53359d329f359762bc638a81132109992", 2_208_378) },
];
const VERSION: &str = "1.0.0/4.0.0_best_int";

pub fn find() -> Option<PathBuf> {
    tool::shipped("tesseract/tesseract.exe", "vendor/tesseract/tesseract.exe")
}
fn folder() -> PathBuf {
    settings::data_dir().join("tessdata")
}
fn data(langs: &str) -> impl Iterator<Item = &'static Data> {
    langs.split('+').filter_map(|l| DATA.iter().find(|d| d.name == l))
}
fn sized(f: &Path, size: u64) -> bool {
    f.metadata().is_ok_and(|m| m.is_file() && m.len() == size)
}
/// Bytes still to download for these languages; the files of the Electron edition count as here.
pub fn missing(langs: &str) -> u64 {
    let places = [folder(), settings::electron_dir().join("tessdata")];
    data(langs).filter(|d| !places.iter().any(|p| sized(&p.join(format!("{}.traineddata", d.name)), d.raw.1))).map(|d| d.gz.1).sum()
}

#[derive(Debug, PartialEq)]
pub enum Fail {
    Missing,
    Changed(String),
    Download(String),
    Timeout,
    Cancelled,
    Other(String),
}
impl Fail {
    pub fn text(&self, t: &I18n) -> String {
        match self {
            Self::Missing => t.tx("O Tesseract não veio nesta instalação do DarkHub. Use o reconhecedor do Windows ou reinstale o DarkHub.", "Tesseract is missing from this DarkHub installation. Use the Windows recognizer or reinstall DarkHub.").into(),
            Self::Changed(f) => format!("{} {f}", t.tx("Arquivo do Tesseract alterado ou corrompido, ele não foi executado. Reinstale o DarkHub:", "A Tesseract file was changed or is corrupted, so it was not run. Reinstall DarkHub:")),
            Self::Download(e) => format!("{} {e}", t.tx("Não foi possível baixar o arquivo do idioma:", "The language file could not be downloaded:")),
            Self::Timeout => t.tx("A leitura passou de 3 minutos e foi parada. Tente uma área menor da imagem.", "Reading took over 3 minutes and was stopped. Try a smaller part of the picture.").into(),
            Self::Cancelled => t.tx("Leitura cancelada.", "Reading cancelled.").into(),
            Self::Other(e) => format!("Tesseract: {e}"),
        }
    }
}

/// Every file that will run is the one that was published. Checked once while the app is open.
fn check(exe: &Path) -> Result<(), Fail> {
    static GOOD: Mutex<Option<PathBuf>> = Mutex::new(None);
    let mut good = GOOD.lock().unwrap_or_else(PoisonError::into_inner);
    if good.as_deref() == Some(exe) {
        return Ok(());
    }
    let dir = exe.parent().ok_or(Fail::Missing)?;
    for l in FILES.lines() {
        let (hash, name) = l.split_once(char::is_whitespace).expect("a hash and a name");
        let name = name.trim();
        if web::sha256_file(&dir.join(name)).ok().as_deref() != Some(hash) {
            return Err(Fail::Changed(name.into()));
        }
    }
    *good = Some(exe.into());
    Ok(())
}

/// Puts a language file in our folder: ours, the one the Electron edition downloaded, or a new one.
fn fetch(d: &Data, cancel: &AtomicBool, progress: &mut dyn FnMut(&str, u64, u64)) -> Result<(), Fail> {
    let other = |e: &dyn std::fmt::Display| Fail::Other(e.to_string());
    let dir = folder();
    let file = dir.join(format!("{}.traineddata", d.name));
    let same = |f: &Path| sized(f, d.raw.1) && web::sha256_file(f).is_ok_and(|h| h == d.raw.0);
    if same(&file) {
        return Ok(());
    }
    std::fs::create_dir_all(&dir).map_err(|e| other(&e))?;
    let old = settings::electron_dir().join("tessdata").join(format!("{}.traineddata", d.name));
    let bytes = if same(&old) {
        std::fs::read(&old).map_err(|e| other(&e))?
    } else {
        let gz = dir.join(format!("{}.gz", d.name));
        let url = format!("https://cdn.jsdelivr.net/npm/@tesseract.js-data/{}@{VERSION}/{}.traineddata.gz", d.name, d.name);
        web::download(&url, &gz, Some(d.gz.0), d.gz.1, cancel, |n, _| progress(d.name, n, d.gz.1)).map_err(|e| if cancel.load(Relaxed) { Fail::Cancelled } else { Fail::Download(e) })?;
        let mut v = vec![];
        let r = std::fs::File::open(&gz).and_then(|f| std::io::Read::read_to_end(&mut std::io::Read::take(flate2::read::GzDecoder::new(f), d.raw.1 + 1), &mut v));
        let _ = std::fs::remove_file(&gz);
        r.map_err(|e| Fail::Download(e.to_string()))?;
        v
    };
    settings::write_atomic(&file, &bytes).map_err(|e| other(&e))?;
    if same(&file) { Ok(()) } else { Err(Fail::Download("SHA-256".into())) }
}

/// The words it saw, where, and how sure it was of each one.
fn words(tsv: &str) -> Vec<Word> {
    tsv.lines().filter_map(|l| {
        let c: Vec<&str> = l.split('\t').collect();
        if c.len() != 12 || c[0] != "5" || c[11].trim().is_empty() {
            return None;
        }
        let n = |i: usize| c[i].parse::<f32>().ok();
        let sure = n(10).filter(|c| (0.0..=100.0).contains(c)).map(|c| c.round() as u8);
        Some(Word::new(c[11].trim().into(), (n(6)?, n(7)?, n(8)?, n(9)?), sure))
    }).collect()
}
/// Mean of how sure it was of each word, 0 to 100.
fn confidence(words: &[Word]) -> Option<u8> {
    let v: Vec<f32> = words.iter().filter_map(|w| w.sure).map(f32::from).collect();
    (!v.is_empty()).then(|| (v.iter().sum::<f32>() / v.len() as f32).round() as u8)
}

/// The text and how sure it is of it; no figure when there is no text.
pub fn read(image: &GrayImage, langs: &str, layout: u8, cancel: &AtomicBool, mut progress: impl FnMut(&str, u64, u64)) -> Result<Found, Fail> {
    let other = |e: &dyn std::fmt::Display| Fail::Other(e.to_string());
    let exe = find().ok_or(Fail::Missing)?;
    check(&exe)?;
    for d in data(langs) {
        fetch(d, cancel, &mut progress)?;
    }
    let mut png = std::io::Cursor::new(vec![]);
    image.write_to(&mut png, image::ImageFormat::Png).map_err(|e| other(&e))?;
    let dir = folder();
    let tmp = tool::Temp::beside(&dir).map_err(|e| other(&e))?;
    // paths go relative: the program does not open every accented name
    let out = format!("{}/out", tool::name(&tmp.0));
    // it opens a picture that came from anywhere: not with the rights of DarkHub
    let mut c = proc::for_user(&exe);
    proc::gentle(&mut c);
    c.current_dir(&dir).env_remove("TESSDATA_PREFIX").args(["stdin", &out, "-l", langs, "--tessdata-dir", ".", "--psm", &layout.to_string(), "--oem", "1"]);
    c.args(["-c", "preserve_interword_spaces=1", "-c", "tessedit_create_txt=1", "-c", "tessedit_create_tsv=1"]);
    let r = tool::run(c, png.into_inner(), Duration::from_secs(180), cancel).map_err(|e| match e.as_str() {
        "cancelled" => Fail::Cancelled,
        "timeout" => Fail::Timeout,
        _ => Fail::Other(e),
    })?;
    if !r.ok() {
        return Err(Fail::Other(r.why()));
    }
    let file = |e: &str| std::fs::read(tmp.0.join(format!("out.{e}"))).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| other(&e));
    let text = file("txt")?.trim_matches(['\n', '\r', '\x0c', ' ']).replace("\r\n", "\n");
    let mut words = words(&file("tsv")?);
    place(&mut words, &text);
    Ok(Found { sure: confidence(&words), text, words })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lists_are_complete() {
        for (l, k) in LANGS {
            assert_eq!(data(l).count(), l.split('+').count(), "{l}");
            for lang in [dh_core::i18n::Lang::Pt, dh_core::i18n::Lang::En] {
                assert_ne!(I18n::new(lang).t(k), k);
            }
        }
        for l in FILES.lines() {
            let (h, n) = l.split_once(char::is_whitespace).unwrap();
            assert!(h.len() == 64 && !n.trim().is_empty() && !n.contains(['/', '\\']), "{l}");
        }
        assert!(FILES.contains("tesseract.exe") && FILES.lines().count() == 34);
    }
    #[test]
    fn confidence_counts_words_only() {
        let row = |level: &str, conf: &str, text: &str| format!("{level}\t1\t1\t1\t1\t1\t7\t8\t20\t10\t{conf}\t{text}\n");
        let tsv = format!("level\tpage_num\n{}{}{}{}", row("4", "-1", ""), row("5", "90.4", "a"), row("5", "70", "b"), row("5", "95", " "));
        let w = words(&tsv);
        assert_eq!((w.len(), w[0].text.as_str(), w[0].sure, confidence(&w)), (2, "a", Some(90), Some(80)));
        assert_eq!((w[0].r.min, w[0].r.max), (eframe::egui::pos2(7.0, 8.0), eframe::egui::pos2(27.0, 18.0)));
        assert!(words("nope\n5\t1").is_empty() && confidence(&[]).is_none());
    }
    #[test]
    fn a_changed_file_never_runs() {
        let t = tool::Temp::new().unwrap();
        for l in FILES.lines() {
            std::fs::write(t.0.join(l.split_once(char::is_whitespace).unwrap().1.trim()), "x").unwrap();
        }
        assert!(matches!(check(&t.0.join("tesseract.exe")), Err(Fail::Changed(_))));
    }
}
