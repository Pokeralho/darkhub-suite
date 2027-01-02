//! Strings shared with the Electron edition (exported by `rust/export-assets.mjs`).
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Pt,
    En,
}
impl Lang {
    /// Portuguese on a Windows in Portuguese, English on any other.
    pub fn of_windows() -> Self {
        // the tests read the screens in Portuguese, on a Windows of any language
        if crate::settings::testing() {
            return Self::Pt;
        }
        const PORTUGUESE: u16 = 0x16;
        if unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff == PORTUGUESE { Self::Pt } else { Self::En }
    }
}

/// What a translator gets: `texts`, the English texts that only this edition has, and `unused`, the shared keys that no
/// page of it shows. Kept in step with the code by a test of the app (`the_template_has_every_text`).
#[derive(serde::Serialize, serde::Deserialize, PartialEq, Debug)]
pub struct Template {
    pub texts: std::collections::BTreeSet<String>,
    pub unused: std::collections::BTreeSet<String>,
}
impl Template {
    pub fn load() -> Self {
        serde_json::from_str(include_str!("../assets/i18n/template.json")).expect("bundled template is valid JSON")
    }
}

/// One language, read from the program once.
fn catalogue(lang: Lang) -> &'static HashMap<String, String> {
    static PT: OnceLock<HashMap<String, String>> = OnceLock::new();
    static EN: OnceLock<HashMap<String, String>> = OnceLock::new();
    let load = |s: &str| serde_json::from_str(s).expect("bundled strings are valid JSON");
    match lang {
        Lang::Pt => PT.get_or_init(|| load(include_str!("../assets/i18n/pt-BR.json"))),
        Lang::En => EN.get_or_init(|| load(include_str!("../assets/i18n/en-US.json"))),
    }
}

/// A clone costs nothing: work on another thread takes one, with the imported translation.
#[derive(Clone)]
pub struct I18n {
    pub lang: Lang,
    /// A translation the user imported: wins over the built-in one.
    /// The texts live until the app closes, because `tx` gives them out like the ones written in the code.
    custom: Arc<HashMap<String, &'static str>>,
}

impl I18n {
    pub fn new(lang: Lang) -> Self {
        Self { lang, custom: Default::default() }
    }
    /// JSON object of key and text. A file with nothing of DarkHub is refused (`Err("")`) and what was in use stays.
    pub fn import(&mut self, json: &[u8]) -> Result<usize, String> {
        let m: HashMap<String, String> = serde_json::from_slice(crate::settings::no_bom(json)).map_err(|e| e.to_string())?;
        let own = Template::load().texts;
        let known: Vec<_> = m.into_iter().filter(|(k, v)| (catalogue(Lang::En).contains_key(k) || own.contains(k)) && !v.trim().is_empty()).collect();
        if known.is_empty() {
            return Err(String::new());
        }
        self.custom = Arc::new(known.into_iter().map(|(k, v)| (k, &*v.leak())).collect());
        Ok(self.custom.len())
    }
    pub fn imported(&self) -> bool {
        !self.custom.is_empty()
    }
    pub fn clear_import(&mut self) {
        self.custom = Default::default();
    }
    /// The English texts, as a model to translate.
    pub fn model(&self) -> String {
        let own = Template::load();
        let mut m: std::collections::BTreeMap<_, _> = catalogue(Lang::En).iter().filter(|(k, _)| !own.unused.contains(*k)).collect();
        m.extend(own.texts.iter().map(|s| (s, s)));
        serde_json::to_string_pretty(&m).unwrap_or_default()
    }
    /// The key of every shared text.
    pub fn keys(&self) -> impl Iterator<Item = &'static String> {
        catalogue(Lang::En).keys()
    }
    /// A string of the shared catalogue; the key itself shows up when it does not exist (caught by the tests).
    pub fn t<'a>(&'a self, key: &'a str) -> &'a str {
        self.custom.get(key).copied().or_else(|| catalogue(self.lang).get(key).map(String::as_str)).unwrap_or(key)
    }
    /// A string that only this edition has. Translations find it by the English text.
    pub fn tx<'a>(&self, pt: &'a str, en: &'a str) -> &'a str {
        if let Some(s) = self.custom.get(en) { s } else if self.lang == Lang::Pt { pt } else { en }
    }
    /// A number with the decimal separator of the language.
    pub fn num(&self, v: f64, digits: usize) -> String {
        let s = format!("{v:.digits$}");
        let (neg, s) = s.strip_prefix('-').map_or((false, s.as_str()), |r| (true, r));
        let (int, frac) = s.split_once('.').unwrap_or((s, ""));
        let (group, dec) = if self.lang == Lang::Pt { ('.', ',') } else { (',', '.') };
        let mut out = String::new();
        for (i, c) in int.chars().enumerate() {
            if i > 0 && (int.len() - i) % 3 == 0 {
                out.push(group);
            }
            out.push(c);
        }
        if !frac.is_empty() {
            out.push(dec);
            out.push_str(frac);
        }
        // -0.4 with no decimals is a zero like any other
        if neg && s.bytes().any(|c| (b'1'..=b'9').contains(&c)) { format!("-{out}") } else { out }
    }
    pub fn bytes(&self, b: f64) -> String {
        const U: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
        let (mut v, mut i) = (b, 0);
        while v >= 1023.5 && i < U.len() - 1 {
            v /= 1024.0;
            i += 1;
        }
        format!("{} {}", self.num(v, if i > 1 && v < 100.0 { 1 } else { 0 }), U[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers_follow_the_language() {
        let mut i = I18n::new(Lang::Pt);
        assert_eq!(i.num(1234567.891, 2), "1.234.567,89");
        assert_eq!(i.num(-1234.0, 0), "-1.234");
        assert_eq!(i.bytes(1536.0 * 1024.0), "1,5 MB");
        assert_eq!((i.num(-0.4, 0), i.num(-0.4, 1)), ("0".into(), "-0,4".into()));
        assert_eq!((i.bytes(1048570.0), i.bytes(1023.0)), ("1,0 MB".into(), "1.023 B".into()));
        i.lang = Lang::En;
        assert_eq!(i.num(1234.5, 1), "1,234.5");
    }
    #[test]
    fn a_translation_covers_both_kinds_of_text_and_survives_a_wrong_file() {
        let mut i = I18n::new(Lang::Pt);
        let m: HashMap<String, String> = serde_json::from_str(&i.model()).unwrap();
        assert!(m.contains_key("Cancel") && m.contains_key("nav.settings"));
        assert_eq!(i.import(br#"{"Cancel":"Cancelar!","nav.settings":"Ajustes","other":"x"}"#), Ok(2));
        assert_eq!((i.tx("Cancelar", "Cancel"), i.t("nav.settings"), i.tx("Sair", "Quit")), ("Cancelar!", "Ajustes", "Sair"));
        assert_eq!(i.import(br#"{"other":"x"}"#), Err(String::new()));
        assert!(i.import(b"[]").is_err());
        assert_eq!(i.t("nav.settings"), "Ajustes");
    }
    #[test]
    fn catalogues_have_the_same_keys() {
        let (pt, en) = (catalogue(Lang::Pt), catalogue(Lang::En));
        assert!(pt.len() > 6000);
        assert!(pt.keys().all(|k| en.contains_key(k)) && pt.len() == en.len());
    }
}
