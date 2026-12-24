use crate::ciphers::{self, Bad, Guess};
use crate::devtools::{copyable, jwt};
use dh_core::theme::{self, P};
use dh_core::i18n::I18n;
use dh_core::{Cx, ui};
use eframe::egui::{self, RichText, Ui};
use zeroize::Zeroizing;

/// (id, catalogue key or the name itself, group)
const MODES: [(&str, &str, &str); 22] = [
    ("identify", "dec.mode.identify", "analyze"), ("hash", "dec.mode.hash", "analyze"),
    ("base64", "Base64", "encoding"), ("base64url", "Base64 URL-safe", "encoding"), ("base32", "Base32", "encoding"), ("base58", "Base58", "encoding"), ("hex", "dec.mode.hex", "encoding"), ("binary", "dec.mode.binary", "encoding"), ("url", "URL (percent)", "encoding"), ("html", "dec.mode.html", "encoding"), ("morse", "Morse", "encoding"),
    ("rot13", "ROT13", "classic"), ("rot47", "ROT47", "classic"), ("caesar", "dec.mode.caesar", "classic"), ("atbash", "Atbash", "classic"), ("vigenere", "Vigenère", "classic"), ("xor", "XOR (hex)", "classic"),
    ("aes-gcm", "dec.mode.gcm", "cipher"), ("aes", "AES-256-CBC (OpenSSL)", "cipher"), ("tripledes", "3DES (OpenSSL)", "cipher"), ("rabbit", "Rabbit (CryptoJS)", "cipher"), ("rc4", "RC4 (CryptoJS)", "cipher"),
];

fn mode_name<'a>(t: &'a I18n, id: &str) -> &'a str {
    match MODES.iter().find(|m| m.0 == id) {
        Some((_, k, _)) if k.starts_with("dec.") => t.t(k),
        Some((_, k, _)) => k,
        None => "JWT",
    }
}

#[derive(Default)]
pub struct Page {
    mode: Option<&'static str>,
    input: String,
    key: Zeroizing<String>,
    show_key: bool,
    output: Option<Result<String, Bad>>,
    job: ui::Job<Result<String, Bad>>,
    /// Input, key and mode the lists below were computed from.
    seen: Option<(String, Zeroizing<String>, &'static str)>,
    guesses: Vec<Guess>,
    token: Option<(String, String)>,
    table: Vec<(String, String)>,
}

impl Page {
    fn set(&mut self, mode: &'static str) {
        self.mode = Some(mode);
        self.output = None;
        self.job = ui::Job::default(); // what is still being worked out answers another question
        self.key = Zeroizing::default();
    }
    /// Hashes and guesses only when something changed, not on every frame.
    fn refresh(&mut self, mode: &'static str) {
        if self.seen.as_ref().is_some_and(|s| s.0 == self.input && s.1 == self.key && s.2 == mode) {
            return;
        }
        self.guesses = if mode == "identify" { ciphers::identify(&self.input) } else { vec![] };
        self.token = if mode == "identify" { jwt(&self.input).ok() } else { None };
        self.table = match mode {
            "hash" if !self.input.is_empty() => ciphers::hashes(self.input.as_bytes(), self.key.as_bytes()).into_iter().map(|(n, v)| (n.to_string(), v)).collect(),
            "caesar" if !self.input.trim().is_empty() && self.key.trim().is_empty() => ciphers::caesar_all(&self.input).into_iter().map(|(n, v)| (n.to_string(), v)).collect(),
            _ => vec![],
        };
        self.seen = Some((self.input.clone(), self.key.clone(), mode));
    }
}

impl dh_core::Page for Page {
    fn hidden(&mut self, _: &mut Cx) {
        *self = Self { mode: self.mode, ..Self::default() }; // a pasted secret does not stay behind
    }
    fn open_tab(&mut self, t: &str) {
        self.mode = MODES.iter().map(|m| m.0).find(|m| *m == t);
        self.input = "U2FsdGVkX19MbOCgZPbmAnSAhpxHLT2jjj2bahdOb34moHEBsZa7HP03xora0CV6".into();
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        if let Some(r) = self.job.poll() {
            self.output = Some(r.unwrap_or(Err(Bad::Format)));
        }
        let mode = self.mode.unwrap_or("identify");
        let secret = MODES.iter().any(|m| m.0 == mode && m.2 == "cipher");
        ui::title(ui, t.t("dec.title"), t.t("dec.subtitle"));
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                let l = ui.label(t.t("dec.format"));
                let mut next = mode;
                dh_core::ui::combo("dec-mode").width(300.0).height(520.0).selected_text(mode_name(t, mode)).show_ui(ui, |ui| {
                    let mut group = "";
                    for (id, _, g) in MODES {
                        if g != group {
                            group = g;
                            ui.label(RichText::new(t.t(&format!("dec.group.{g}"))).size(11.5).color(P.muted));
                        }
                        dh_core::ui::choice(ui, &mut next, id, mode_name(t, id));
                    }
                }).response.labelled_by(l.id);
                if next != mode {
                    self.set(next);
                }
            });
            let l = ui.label(t.t("dec.input"));
            let mut edited = ui.add(egui::TextEdit::multiline(&mut self.input).id_salt("dec-in").hint_text(t.t("dec.input.ph")).font(theme::mono(12.5)).desired_rows(6).desired_width(f32::INFINITY).margin(10)).labelled_by(l.id).changed();
            let key = match mode {
                "caesar" => "dec.key.shift",
                "vigenere" => "dec.key.word",
                "xor" => "dec.key.key",
                "hash" => "dec.key.hmac",
                _ if secret => "dec.key.password",
                _ => "",
            };
            if !key.is_empty() {
                ui.horizontal(|ui| {
                    let l = ui.label(t.t(key));
                    let hint = if mode == "caesar" { t.t("dec.key.shiftPh") } else { "" };
                    edited |= ui.add(egui::TextEdit::singleline(&mut *self.key).id_salt("dec-key").password(secret && !self.show_key).hint_text(hint).desired_width(300.0).margin(8)).labelled_by(l.id).changed();
                    if secret {
                        dh_core::ui::check(ui, &mut self.show_key, t.tx("Mostrar", "Show"));
                    }
                });
            }
            if edited {
                self.output = None; // it answered another question
                self.job = ui::Job::default();
            }
            if secret {
                ui::help(ui, t.t(if mode == "aes-gcm" { "dec.gcm.help" } else { "dec.legacy.help" }));
            }
            if !matches!(mode, "identify" | "hash") {
                ui.horizontal(|ui| {
                    let idle = !self.input.is_empty() && !self.job.running();
                    let (enc, dec) = if secret { ("dec.encrypt", "dec.decrypt") } else { ("dec.encode", "dec.decode") };
                    let d = ui::primary(ui, t.t(dec), idle).clicked();
                    let e = ui::button(ui, t.t(enc), idle).clicked();
                    if d || e {
                        let (s, k) = (self.input.clone(), self.key.clone());
                        self.output = None;
                        self.job.start(ui.ctx(), move || if secret { ciphers::cipher(mode, &s, e, &k) } else { ciphers::transform(mode, &s, e, &k) });
                    }
                    if self.job.running() {
                        dh_core::ui::spinner(ui);
                    }
                });
            }
        });
        self.refresh(mode);
        if mode == "identify" && !self.input.trim().is_empty() {
            if self.guesses.is_empty() {
                ui::help(ui, t.t("dec.identify.none"));
            }
            let mut open = None;
            ui.horizontal_wrapped(|ui| {
                for g in &self.guesses {
                    let (name, to) = match g {
                        Guess::Mode("jwt") => ("JWT".to_string(), None),
                        Guess::Mode(m) => (mode_name(t, m).to_string(), Some(*m)),
                        Guess::Cipher(n, m) => (format!("{}: {n}", t.t("dec.guess.cipher")), Some(*m)),
                        Guess::Hash(n) => (format!("{}: {n}", t.t("dec.guess.hash")), None),
                    };
                    if to.is_none() {
                        ui.label(name);
                    } else if ui::button(ui, &name, true).clicked() {
                        open = to;
                    }
                }
            });
            if self.guesses.iter().any(|g| matches!(g, Guess::Hash(_))) {
                ui::help(ui, t.t("dec.identify.hash"));
            }
            if let Some((h, p)) = &self.token {
                copyable(ui, t, t.t("dec.jwt.header"), h);
                copyable(ui, t, t.t("dec.jwt.payload"), p);
                ui::help(ui, t.t("dec.jwt.note"));
            }
            if let Some(m) = open {
                self.set(m);
            }
        }
        if mode == "hash" {
            if self.table.is_empty() {
                ui::help(ui, t.t("dec.hash.empty"));
            }
            for (n, v) in &self.table {
                copyable(ui, t, n, v);
            }
            ui::help(ui, t.t("dec.hash.keccak"));
        }
        if mode == "caesar" && !self.table.is_empty() {
            ui::card(ui, |ui| {
                ui::section(ui, t.t("dec.brute"));
                egui::Grid::new("caesar").num_columns(2).show(ui, |ui| {
                    for (n, v) in &self.table {
                        ui.label(RichText::new(n).font(theme::mono(12.0)).color(P.muted));
                        ui.add(egui::Label::new(RichText::new(v).font(theme::mono(12.0))).truncate().selectable(true));
                        ui.end_row();
                    }
                });
            });
        }
        let mut reuse = false;
        match &self.output {
            Some(Ok(s)) => {
                copyable(ui, t, t.t("dec.output"), s);
                // letters in the output mean it was decoded: then nothing was left out
                let lost = if mode == "morse" && !s.contains(char::is_alphanumeric) { ciphers::morse_lost(&self.input) } else { String::new() };
                if !lost.is_empty() {
                    ui::notice(ui, P.warn, &t.t("dec.morse.lost").replace("{chars}", &lost));
                }
                reuse = ui::button(ui, t.t("dec.useOutput"), !s.is_empty()).clicked();
            }
            Some(Err(Bad::Key)) if mode == "caesar" && self.key.trim().is_empty() => {} // the list of every shift is the answer
            Some(Err(Bad::Binary(h))) => {
                ui::notice(ui, P.warn, t.tx("A decodificação funcionou, mas o conteúdo não é texto (pode ser uma imagem, um arquivo compactado ou uma chave). Aqui está ele em hexadecimal.", "Decoding worked, but the content is not text (it may be an image, a compressed file or a key). Here it is in hexadecimal."));
                copyable(ui, t, "Hex", h);
            }
            Some(Err(e)) => ui::notice(ui, P.bad, t.t(if *e == Bad::Key { "dec.err.key" } else { "dec.err.format" })),
            None => {}
        }
        if reuse {
            if let Some(Ok(s)) = self.output.take() {
                self.input = s;
            }
        }
    }
}
