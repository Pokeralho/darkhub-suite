//! Ciphers and hashes: says what a pasted text is and shows what is inside at once; encodings, ciphers with a password and hashes.
use crate::ciphers::{self, Bad, Guess};
use crate::devtools::jwt;
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::{Cx, ui};
use eframe::egui::{self, Align, Id, Layout, Rect, RichText, Ui, UiBuilder, pos2, vec2};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const ENCODINGS: [&str; 9] = ["base64", "base64url", "base32", "base58", "hex", "binary", "url", "html", "morse"];
const CLASSIC: [&str; 6] = ["rot13", "rot47", "caesar", "atbash", "vigenere", "xor"];
const CIPHERS: [&str; 5] = ["aes-gcm", "aes", "tripledes", "rabbit", "rc4"];
/// The same going and coming back.
const MIRROR: [&str; 3] = ["rot13", "rot47", "atbash"];
/// What the first view offers to try.
const SAMPLES: [(&str, &str, &str); 6] = [
    ("Base64", "Code", "T2zDoSwgbXVuZG8h"), ("JWT", "Key", "eyJhbGciOiJIUzI1NiJ9.eyJub21lIjoiQW5hIiwiYWRtaW4iOmZhbHNlfQ.c2ln"), ("Hash", "Fingerprint", "5f4dcc3b5aa765d61d8327deb882cf99"),
    ("Hex", "Hash", "4f 69 2c 20 74 75 64 6f 20 62 65 6d 3f"), ("URL", "Link", "caf%C3%A9%20com%20p%C3%A3o"), ("Morse", "Radio", ".- .--. . .-. - . / . -. - . .-."),
];

fn mode_name<'a>(t: &'a I18n, id: &'a str) -> &'a str {
    match id {
        "hex" => t.t("dec.mode.hex"),
        "binary" => t.t("dec.mode.binary"),
        "html" => t.t("dec.mode.html"),
        "caesar" => t.t("dec.mode.caesar"),
        "aes-gcm" => "AES-256-GCM",
        "aes" => "AES-256-CBC (OpenSSL)",
        "tripledes" => "3DES (OpenSSL)",
        "rabbit" => "Rabbit (CryptoJS)",
        "rc4" => "RC4 (CryptoJS)",
        "base64" => "Base64",
        "base64url" => "Base64 URL",
        "base32" => "Base32",
        "base58" => "Base58",
        "url" => "URL (%)",
        "morse" => "Morse",
        "rot13" => "ROT13",
        "rot47" => "ROT47",
        "atbash" => "Atbash",
        "vigenere" => "Vigenère",
        "xor" => "XOR (hex)",
        "jwt" => "JWT",
        _ => id,
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Part {
    #[default]
    Find,
    Encode,
    Cipher,
    Hash,
}

/// One question to the thread that works it out.
#[derive(Clone, PartialEq)]
struct Asked {
    part: Part,
    mode: &'static str,
    enc: bool,
    input: String,
    key: Zeroizing<String>,
}

enum Out {
    Found(Vec<(Guess, Option<Result<String, Bad>>)>, Option<(String, String)>),
    Text(Result<String, Bad>),
    /// Every shift of Caesar.
    Shifts(Vec<(i64, String)>),
    Hashes(Vec<(&'static str, String)>),
}

struct File {
    path: PathBuf,
    size: u64,
    done: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    /// Why it failed, and whether it is a folder.
    job: ui::Job<Result<Vec<(&'static str, String)>, (String, bool)>>,
    out: Option<Result<Vec<(&'static str, String)>, String>>,
}
impl Drop for File {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

pub struct Page {
    part: Part,
    /// The format of each of the two parts that have one, and which way.
    encoding: &'static str,
    cipher: &'static str,
    enc: bool,
    input: String,
    key: Zeroizing<String>,
    see: bool,
    job: ui::Job<Out>,
    asked: Option<Asked>,
    out: Option<Out>,
    /// Which of the guesses is on the screen.
    guess: usize,
    /// The hash, or the text, to compare with.
    other: String,
    file: Option<File>,
    pick: ui::Ask<PathBuf>,
    copied: Option<(Id, Instant)>,
    /// Goes up when the page is left: the fields are new ones, so Ctrl+Z does not bring back what was in them.
    visit: u32,
}
impl Default for Page {
    fn default() -> Self {
        Self { part: Part::Find, encoding: "base64", cipher: "aes-gcm", enc: true, input: String::new(), key: Zeroizing::default(), see: false, job: ui::Job::default(), asked: None, out: None, guess: 0, other: String::new(), file: None, pick: ui::Ask::default(), copied: None, visit: 0 }
    }
}

fn answer(a: &Asked) -> Out {
    match a.part {
        Part::Find => Out::Found(ciphers::read(&a.input), jwt(&a.input).ok()),
        Part::Encode if a.mode == "caesar" && !a.enc && a.key.trim().is_empty() => Out::Shifts(ciphers::caesar_all(&a.input)),
        Part::Encode => Out::Text(ciphers::transform(a.mode, &a.input, a.enc || MIRROR.contains(&a.mode), &a.key)),
        Part::Cipher => Out::Text(ciphers::cipher(a.mode, &a.input, a.enc, &a.key)),
        Part::Hash => Out::Hashes(ciphers::hashes(a.input.as_bytes(), a.key.as_bytes())),
    }
}

impl Page {
    /// The answer on the screen belonged to another question.
    fn fresh(&mut self) {
        (self.out, self.asked, self.job, self.guess) = (None, None, ui::Job::default(), 0);
    }
    fn go(&mut self, part: Part, mode: &'static str, enc: bool) {
        self.part = part;
        match part {
            Part::Encode => self.encoding = mode,
            Part::Cipher => self.cipher = mode,
            _ => {}
        }
        self.enc = enc;
        (self.key, self.other) = (Zeroizing::default(), String::new());
        self.fresh();
    }
    fn question(&self) -> Asked {
        let mode = match self.part { Part::Encode => self.encoding, Part::Cipher => self.cipher, _ => "" };
        Asked { part: self.part, mode, enc: self.enc, input: self.input.clone(), key: self.key.clone() }
    }
    fn ask(&mut self, ctx: &egui::Context) {
        let a = self.question();
        self.asked = Some(a.clone());
        self.job.start(ctx, move || answer(&a));
    }
    /// What needs no button is worked out while it is typed, one at a time.
    fn follow(&mut self, ctx: &egui::Context) {
        match self.job.poll() {
            Some(Ok(o)) => self.out = Some(o),
            Some(Err(())) => self.out = Some(Out::Text(Err(Bad::Format))),
            None => {}
        }
        if self.part == Part::Cipher || self.job.running() {
            return;
        }
        if self.input.trim().is_empty() {
            (self.out, self.asked) = (None, None);
        } else if self.asked.as_ref().is_none_or(|a| (a.part, a.mode, a.enc, &a.input, &a.key) != { let mode = if self.part == Part::Encode { self.encoding } else { "" }; (self.part, mode, self.enc, &self.input, &self.key) }) {
            self.ask(ctx);
        }
    }

    fn hash_file(&mut self, ctx: &egui::Context, path: PathBuf) {
        if self.part != Part::Hash {
            self.go(Part::Hash, "", true);
        }
        let mut f = File { size: 0, done: Arc::default(), stop: Arc::default(), job: ui::Job::default(), out: None, path };
        let (p, done, stop) = (f.path.clone(), f.done.clone(), f.stop.clone());
        f.job.start(ctx, move || ciphers::file_hashes(&p, &done, &stop).map_err(|e| (e.to_string(), p.is_dir())));
        self.file = Some(f);
    }

    /// A button that copies; for two seconds it shows that it did.
    fn copy(&mut self, ui: &mut Ui, t: &I18n, key: &str, text: &str, main: bool) {
        let id = Id::unique(("dec-copy", key));
        let icon = if self.copied.is_some_and(|c| c.0 == id && c.1.elapsed() < Duration::from_secs(2)) { "Check" } else { "Copy" };
        if if main { ui::go(ui, icon, t.t("dec.copy"), true) } else { ui::act(ui, icon, t.t("dec.copy"), true) }.clicked() {
            self.copy_now(ui, id, text);
        }
    }
    fn copy_now(&mut self, ui: &Ui, id: Id, text: &str) {
        ui.ctx().copy_text(text.to_string());
        self.copied = Some((id, Instant::now()));
        ui.ctx().request_repaint_after(Duration::from_millis(2050));
    }

    // ---- left ----

    fn left(&mut self, ui: &mut Ui, t: &I18n) {
        let (id, mut paste) = (Id::unique(("dec-in", self.visit)), false);
        ui.horizontal(|ui| {
            ui.set_height(32.0);
            ui::at_right(ui, |ui| {
                if !self.input.is_empty() && ui::icon_button(ui, "X", t.t("dec.clear")).clicked() {
                    self.input.clear();
                    self.fresh();
                }
                paste = ui::act(ui, "Clipboard", t.tx("Colar", "Paste"), true).clicked();
            });
            match self.part {
                Part::Find => ui::section(ui, t.tx("Cole qualquer coisa", "Paste anything")),
                Part::Hash => ui::section(ui, t.tx("Texto", "Text")),
                Part::Encode if MIRROR.contains(&self.encoding) => ui::section(ui, mode_name(t, self.encoding)),
                p => {
                    let (enc, dec) = if p == Part::Cipher { ("dec.encrypt", "dec.decrypt") } else { ("dec.encode", "dec.decode") };
                    let now = self.enc;
                    ui::choice(ui, &mut self.enc, true, t.t(enc));
                    ui::choice(ui, &mut self.enc, false, t.t(dec));
                    if now != self.enc {
                        self.fresh();
                    }
                }
            }
        });
        let below = match self.part {
            Part::Find => 0.0,
            Part::Encode => if matches!(self.encoding, "caesar" | "vigenere" | "xor") { 62.0 } else { 0.0 },
            Part::Cipher => 130.0,
            Part::Hash => 62.0 + 158.0,
        };
        let tall = (ui.available_height() - below).max(70.0);
        let r = area(ui, id, &mut self.input, t.t("dec.input.ph"), 13.0, tall);
        crate::named(&r, t.t("dec.input"));
        if paste {
            // all of it is chosen, so what comes takes its place; with nothing to paste it stays. After the field was
            // drawn: it lets go of the keyboard when something else is clicked
            let mut s = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            s.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(self.input.chars().count()))));
            egui::TextEdit::store_state(ui.ctx(), id, s);
            r.request_focus();
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        }
        if r.changed() {
            self.guess = 0;
            if self.part == Part::Cipher {
                self.fresh(); // it answered another question
            }
        }
        match self.part {
            Part::Encode if below > 0.0 => {
                let (name, hint) = match self.encoding {
                    "caesar" if self.enc => ("dec.key.shift", t.tx("Ex.: 3", "e.g. 3")),
                    "caesar" => ("dec.key.shift", t.t("dec.key.shiftPh")),
                    "vigenere" => ("dec.key.word", ""),
                    _ => ("dec.key.key", ""),
                };
                self.key_line(ui, t, t.t(name), hint, false);
            }
            Part::Hash => {
                self.key_line(ui, t, t.t("dec.key.hmac"), t.tx("Vazia: hash comum", "Empty: plain hash"), false);
                ui.add_space(4.0);
                if ui::drop_zone(ui, "FileDigit", t.tx("Hash de um arquivo", "Hash of a file"), t.tx("Solte aqui ou clique para escolher", "Drop it here or click to choose")).clicked() {
                    self.pick.open(ui.ctx(), |d| d.pick_file());
                }
            }
            Part::Cipher => {
                let enter = self.key_line(ui, t, t.t("dec.key.password"), "", true);
                ui.horizontal(|ui| {
                    ui.set_height(34.0);
                    let ready = !self.input.is_empty() && !self.key.is_empty() && !self.job.running();
                    let (icon, name) = if self.enc { ("Lock", "dec.encrypt") } else { ("Unlock", "dec.decrypt") };
                    if (ui::go(ui, icon, t.t(name), ready).clicked() || enter) && ready {
                        self.out = None;
                        self.ask(ui.ctx());
                    }
                    if self.job.running() {
                        ui::spinner(ui);
                    }
                });
                ui.horizontal(|ui| {
                    let gcm = self.cipher == "aes-gcm";
                    ui::help(ui, if gcm { t.tx("Senha errada dá erro, nunca lixo.", "A wrong password gives an error, never garbage.") } else { t.tx("Para abrir dados de outros programas.", "To open data of other programs.") });
                    ui::tip(ui, t.t(if gcm { "dec.gcm.help" } else { "dec.legacy.help" }));
                });
            }
            _ => {}
        }
    }
    /// The key, or the password. True: Enter.
    fn key_line(&mut self, ui: &mut Ui, t: &I18n, name: &str, hint: &str, secret: bool) -> bool {
        let l = ui.label(RichText::new(name).size(12.0).color(P.soft));
        ui.horizontal(|ui| {
            let wide = ui.available_width() - if secret { 40.0 } else { 0.0 };
            let r = ui.add(egui::TextEdit::singleline(&mut *self.key).id_salt("dec-key").password(secret && !self.see).hint_text(hint).desired_width(wide).margin(8)).labelled_by(l.id);
            if secret && ui::icon_button(ui, if self.see { "EyeOff" } else { "Eye" }, t.tx("Mostrar a senha", "Show the password")).clicked() {
                self.see = !self.see;
            }
            if secret && r.changed() {
                self.fresh();
            }
            r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
        }).inner
    }

    // ---- right ----

    fn right(&mut self, ui: &mut Ui, t: &I18n) {
        if self.part == Part::Hash {
            return self.hashes(ui, t);
        }
        let Some(out) = self.out.take() else {
            if self.part == Part::Find && self.input.trim().is_empty() {
                self.samples(ui, t);
            } else {
                nothing(ui, if self.part == Part::Cipher { "Lock" } else { "Code" }, t.tx("O resultado aparece aqui", "The result appears here"));
            }
            return;
        };
        match &out {
            Out::Found(all, token) => self.found(ui, t, all, token.as_ref()),
            Out::Shifts(all) => {
                ui::section(ui, t.t("dec.brute"));
                ui::help(ui, t.tx("Clique no que fizer sentido.", "Click the one that makes sense."));
                let mut take = None;
                egui::ScrollArea::vertical().id_salt("shifts").auto_shrink([false; 2]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for (n, s) in all {
                        let line: String = s.chars().take(120).map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
                        if ui::row(ui, n, &format!("{n}: {line}"), false, 32.0, |ui| {
                            word(ui, 26.0, RichText::new(n.to_string()).font(theme::mono(12.0)).color(P.muted));
                            ui.add(egui::Label::new(RichText::new(&line).font(theme::mono(12.5)).color(P.text)).truncate().selectable(false));
                        }).clicked() {
                            take = Some(*n);
                        }
                    }
                });
                if let Some(n) = take {
                    self.key = n.to_string().into();
                }
            }
            Out::Text(r) => {
                // letters in the output mean it was decoded: then nothing was left out
                let lost = if self.part == Part::Encode && self.encoding == "morse" && self.enc { ciphers::morse_lost(&self.input) } else { String::new() };
                if !lost.is_empty() {
                    ui::notice(ui, P.warn, &t.t("dec.morse.lost").replace("{chars}", &lost));
                }
                self.result(ui, t, r);
            }
            Out::Hashes(_) => {}
        }
        if self.out.is_none() && self.asked.is_some() {
            self.out = Some(out);
        }
    }

    /// A text that came out, with what to do with it, or why it did not.
    fn result(&mut self, ui: &mut Ui, t: &I18n, r: &Result<String, Bad>) {
        let (text, name) = match r {
            Ok(s) => (s, t.t("dec.output")),
            Err(Bad::Binary(h)) => {
                ui::notice(ui, P.warn, t.tx("Decodificou, mas não é texto: pode ser uma imagem, um arquivo ou uma chave. Em hexadecimal:", "It decoded, but it is not text: maybe an image, a file or a key. In hexadecimal:"));
                (h, "Hex")
            }
            // nothing was typed yet: a request, not an error
            Err(Bad::Key) if self.key.trim().is_empty() => return nothing(ui, "Key", match self.encoding { "caesar" => t.tx("Diga quantas letras andar, de 1 a 25.", "Say how many letters to move, 1 to 25."), _ => t.tx("Escreva a chave embaixo do texto.", "Write the key under the text.") }),
            Err(e) => {
                ui::notice(ui, P.bad, match (e, self.part) {
                    (Bad::Key, Part::Cipher) => t.tx("Senha errada, ou o texto foi alterado.", "Wrong password, or the text was changed."),
                    (Bad::Key, _) => t.tx("Esta chave não serve para este formato.", "This key does not work with this format."),
                    (_, Part::Cipher) => t.tx("Este texto não foi cifrado neste formato.", "This text was not encrypted in this format."),
                    _ => t.tx("Isto não é um texto neste formato.", "This is not a text in this format."),
                });
                return;
            }
        };
        let tall = (ui.available_height() - 44.0).max(60.0);
        output(ui, name, text, tall);
        let main = self.part != Part::Cipher;
        let mut reuse = false;
        ui.horizontal(|ui| {
            self.copy(ui, t, name, text, main);
            reuse = r.is_ok() && ui::act(ui, "ArrowLeft", t.t("dec.useOutput"), !text.is_empty()).clicked();
        });
        if reuse {
            self.input = text.clone();
            if self.part != Part::Find && !(self.part == Part::Encode && MIRROR.contains(&self.encoding)) {
                self.enc = !self.enc; // and back again
            }
            self.fresh();
        }
    }

    fn samples(&mut self, ui: &mut Ui, t: &I18n) {
        ui::section(ui, t.tx("Ele reconhece, por exemplo", "It recognizes, for example"));
        ui::help(ui, t.tx("Clique em um para ver. Nada sai deste PC.", "Click one to see. Nothing leaves this PC."));
        ui.spacing_mut().item_spacing.y = 3.0;
        for (name, icon, text) in SAMPLES {
            if ui::row(ui, name, name, false, 46.0, |ui| {
                ui::glyph(ui, icon, ui::here(ui.ctx()).tint, 30.0);
                ui.add_space(4.0);
                ui::lines(ui, name, text);
            }).clicked() {
                self.input = text.into();
            }
        }
    }

    fn found(&mut self, ui: &mut Ui, t: &I18n, all: &[(Guess, Option<Result<String, Bad>>)], token: Option<&(String, String)>) {
        let name = |g: &Guess| match g {
            Guess::Mode(m) => mode_name(t, m).to_string(),
            Guess::Cipher(n, _) | Guess::Hash(n) => (*n).to_string(),
        };
        let tint = ui::here(ui.ctx()).tint;
        let Some((g, out)) = all.get(self.guess).or(all.first()) else {
            ui.add_space((ui.available_height() * 0.5 - 90.0).max(0.0));
            let mut caesar = false;
            ui::empty(ui, "Search", t.tx("Nenhum formato conhecido", "No known format"), t.tx("Pode ser texto comum, ou uma cifra sem marca nenhuma.", "It may be plain text, or a cipher without any mark."), |ui| caesar = ui::act(ui, "RotateCcw", t.tx("Testar a cifra de César", "Try the Caesar cipher"), true).clicked());
            if caesar {
                self.go(Part::Encode, "caesar", false);
            }
            return;
        };
        ui.horizontal(|ui| {
            ui.set_height(50.0);
            let icon = match g { Guess::Mode("jwt") | Guess::Cipher(..) => "Key", Guess::Mode(_) => "Code", Guess::Hash(_) => "Fingerprint" };
            ui::glyph(ui, icon, tint, 48.0);
            ui.add_space(6.0);
            let kind = match g { Guess::Hash(_) => t.tx("Hash", "Hash"), Guess::Cipher(..) => t.tx("Cifrado com senha", "Encrypted with a password"), Guess::Mode("jwt") => t.tx("Token de acesso", "Access token"), Guess::Mode(_) => t.tx("Codificado", "Encoded") };
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add_space(3.0);
                ui.add(egui::Label::new(RichText::new(name(g)).font(theme::display(20.0)).color(P.strong)).truncate());
                ui.label(RichText::new(kind).size(12.0).color(P.muted));
            });
        });
        if all.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(t.tx("Ou:", "Or:")).size(12.0).color(P.muted));
                for (n, (o, _)) in all.iter().enumerate() {
                    let on = std::ptr::eq(o, g);
                    if !on && ui::pick(ui, on, name(o)).clicked() {
                        self.guess = n;
                    }
                }
            });
        }
        ui.add_space(2.0);
        match (g, out) {
            (_, Some(r)) => self.result(ui, t, r),
            (Guess::Mode(_), _) => if let Some((h, p)) = token {
                let tall = ui.available_height() - 110.0;
                for (name, text, share) in [(t.t("dec.jwt.header"), h, 0.36), (t.t("dec.jwt.payload"), p, 0.64)] {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(name).size(12.0).color(P.soft));
                        ui::at_right(ui, |ui| self.copy(ui, t, name, text, false));
                    });
                    output(ui, name, text, (tall * share).max(56.0));
                }
                ui::help(ui, t.tx("A assinatura não é conferida: isso pede a chave de quem emitiu.", "The signature is not checked: that takes the key of who issued it."));
            },
            (Guess::Cipher(_, m), _) => {
                ui::help(ui, t.tx("Só a senha usada para cifrar abre este texto.", "Only the password used to encrypt opens this text."));
                ui.add_space(4.0);
                if ui::go(ui, "Unlock", t.tx("Abrir com a senha", "Open with the password"), true).clicked() {
                    self.go(Part::Cipher, m, false);
                }
            }
            (Guess::Hash(_), _) => {
                ui.add(egui::Label::new(RichText::new(t.tx("Um hash não volta a ser texto. Dá para conferir se ele é de um texto que você conhece:", "A hash does not turn back into text. You can check whether it is of a text that you know:")).color(P.soft)).wrap());
                ui.add_space(4.0);
                let r = ui.add(egui::TextEdit::singleline(&mut self.other).id_salt("dec-known").hint_text(t.tx("Texto conhecido", "Known text")).desired_width(f32::INFINITY).margin(9));
                crate::named(&r, t.tx("Texto conhecido", "Known text"));
                if !self.other.is_empty() {
                    ui.horizontal(|ui| match ciphers::hashes(self.other.as_bytes(), b"").iter().find(|h| h.1 == self.input.trim().to_lowercase()) {
                        Some(h) => {
                            ui::badge(ui, t.tx("É deste texto", "It is of this text"), P.ok);
                            ui.label(RichText::new(h.0).color(P.text));
                        }
                        None => {
                            ui::badge(ui, t.tx("Não é deste texto", "It is not of this text"), P.warn);
                            if self.input.trim().len() == 32 {
                                ui::help(ui, t.tx("Conferido como MD5. NTLM tem a mesma forma e não é conferido aqui.", "Checked as MD5. NTLM looks the same and is not checked here."));
                            }
                        }
                    });
                }
            }
        }
    }

    fn hashes(&mut self, ui: &mut Ui, t: &I18n) {
        let mut close = false;
        if let Some(f) = &mut self.file {
            if let Some(r) = f.job.poll() {
                f.out = Some(r.unwrap_or_else(|()| Err((t.tx("A leitura parou no meio.", "The reading stopped halfway.").into(), false))).map_err(|(e, dir)| if dir { t.tx("Isto é uma pasta. Escolha um arquivo.", "This is a folder. Choose a file.").into() } else { e }));
                f.size = f.done.load(Relaxed);
            }
            let name = f.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let done = f.done.load(Relaxed);
            ui.horizontal(|ui| {
                ui.set_height(44.0);
                ui::at_right(ui, |ui| close = ui::icon_button(ui, "X", t.tx("Voltar ao texto", "Back to the text")).clicked());
                ui::glyph(ui, "FileDigit", ui::here(ui.ctx()).tint, 40.0);
                ui.add_space(4.0);
                ui::lines(ui, &name, &if f.out.is_none() { format!("{} {}", t.tx("Lendo:", "Reading:"), size(t, done)) } else { size(t, f.size) }).on_hover_text(f.path.display().to_string());
            });
            if f.out.is_none() {
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            if let Some(Err(e)) = &f.out {
                ui::notice(ui, P.bad, e);
            }
        }
        if close {
            self.file = None;
        }
        if self.file.is_none() && !matches!(self.out, Some(Out::Hashes(_))) {
            return nothing(ui, "Fingerprint", t.tx("Digite um texto ou solte um arquivo", "Type a text or drop a file"));
        }
        let name = t.tx("Comparar com o hash publicado", "Compare with the published hash");
        let r = ui.add(egui::TextEdit::singleline(&mut self.other).id_salt("dec-compare").hint_text(name).desired_width(f32::INFINITY).margin(9));
        crate::named(&r, name);
        let rows = match (&self.file, &self.out) {
            (Some(File { out: Some(Ok(v)), .. }), _) | (None, Some(Out::Hashes(v))) => v.clone(),
            (Some(File { out: Some(Err(_)), .. }), _) => return,
            (Some(_), _) => {
                for _ in 0..4 {
                    ui::skeleton(ui, vec2(ui.available_width(), 34.0));
                }
                return;
            }
            _ => vec![],
        };
        let wanted = ciphers::published(&self.other);
        let same = rows.iter().find(|r| Some(&r.1) == wanted.as_ref()).map(|r| r.0);
        if !self.other.trim().is_empty() {
            match (&wanted, same) {
                (_, Some(n)) => _ = ui::badge(ui, &format!("{} {n}", t.tx("Igual ao", "The same as")), P.ok),
                (Some(w), None) if !rows.iter().any(|r| r.1.len() == w.len()) => _ = ui::help(ui, t.tx("Este hash é de um tipo que não foi calculado aqui: não dá para comparar.", "This hash is of a kind that was not worked out here: it cannot be compared.")),
                (Some(_), None) => _ = ui::badge(ui, t.tx("Diferente de todos", "Different from all"), P.bad),
                (None, None) => _ = ui::help(ui, t.tx("Isto ainda não é um hash inteiro.", "This is not a whole hash yet.")),
            }
        }
        ui.add_space(2.0);
        egui::ScrollArea::vertical().id_salt("hashes").auto_shrink([false; 2]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (n, v) in &rows {
                let id = Id::unique(("dec-hash", n));
                let done = self.copied.is_some_and(|c| c.0 == id && c.1.elapsed() < Duration::from_secs(2));
                let r = ui::row(ui, n, &format!("{} {n}: {v}", t.t("dec.copy")), same == Some(*n), 34.0, |ui| {
                    ui::at_right(ui, |ui| ui::icon(ui, if done { "Check" } else { "Copy" }, 14.0, if done { P.ok } else { P.muted }));
                    word(ui, 92.0, RichText::new(*n).size(12.5).color(if same == Some(*n) { P.ok } else { P.soft }));
                    ui.add(egui::Label::new(RichText::new(v).font(theme::mono(12.0)).color(P.text)).truncate().selectable(false));
                });
                if r.clicked() {
                    self.copy_now(ui, id, v);
                }
            }
            if self.file.is_none() {
                ui.horizontal(|ui| {
                    ui::help(ui, t.tx("SHA3 e Keccak são diferentes", "SHA3 and Keccak are different"));
                    ui::tip(ui, t.t("dec.hash.keccak"));
                });
            }
        });
    }
}

fn size(t: &I18n, n: u64) -> String {
    let (v, u) = if n >= 1 << 30 { (n as f64 / (1u64 << 30) as f64, "GB") } else if n >= 1 << 20 { (n as f64 / (1u64 << 20) as f64, "MB") } else { (n as f64 / 1024.0, "KB") };
    let s = format!("{v:.1} {u}");
    if t.lang == dh_core::i18n::Lang::Pt { s.replace('.', ",") } else { s }
}
/// A place that is still empty: a sleeping eye, and what it waits for.
fn nothing(ui: &mut Ui, icon: &'static str, text: &str) {
    let c = ui.available_rect_before_wrap().center() - vec2(0.0, 24.0);
    let tint = ui::here(ui.ctx()).tint;
    ui::engraving(ui.painter(), c, 38.0, 74.0, 90, tint, |q| 0.06 + 0.26 * (0.5 + 0.5 * (q - c).normalized().dot(egui::Vec2::angled(-0.9))).powi(3));
    ui::glyph_at(ui, icon, tint, Rect::from_center_size(c, vec2(64.0, 64.0)), 0.0);
    ui.put(Rect::from_center_size(c + vec2(0.0, 96.0), vec2(ui.available_width(), 20.0)), egui::Label::new(RichText::new(text).color(P.muted)));
}
/// A name in a column of its own width.
fn word(ui: &mut Ui, width: f32, text: RichText) {
    ui.allocate_ui_with_layout(vec2(width, 28.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(width);
        ui.add(egui::Label::new(text).truncate().selectable(false));
    });
}
/// A field for a long text that keeps its height.
fn area(ui: &mut Ui, id: Id, text: &mut dyn egui::TextBuffer, hint: &str, size: f32, tall: f32) -> egui::Response {
    egui::ScrollArea::vertical().id_salt(id).max_height(tall).auto_shrink([false; 2]).show(ui, |ui| {
        let wide = ui.available_width();
        ui.add(egui::TextEdit::multiline(text).id(id).hint_text(hint).font(theme::mono(size)).desired_width(wide).min_size(vec2(wide, tall)).margin(11))
    }).inner
}
fn output(ui: &mut Ui, name: &str, text: &str, tall: f32) {
    let mut view = text;
    crate::named(&area(ui, Id::unique(("dec-out", name)), &mut view, "", if text.len() < 70 && !text.contains('\n') { 18.0 } else { 13.0 }, tall), name); // a short answer is said large
}

impl dh_core::Page for Page {
    fn hidden(&mut self, _: &mut Cx) {
        *self = Self { part: self.part, encoding: self.encoding, cipher: self.cipher, enc: self.enc, visit: self.visit + 1, ..Self::default() }; // a pasted secret does not stay behind
    }
    fn open_tab(&mut self, name: &str) {
        let of = |all: &[&'static str]| all.iter().copied().find(|m| *m == name);
        if let Some(m) = of(&ENCODINGS).or(of(&CLASSIC)) {
            self.go(Part::Encode, m, true);
        } else if let Some(m) = of(&CIPHERS) {
            self.go(Part::Cipher, m, true);
        } else {
            self.go(if name == "hash" { Part::Hash } else { Part::Find }, "", true);
        }
    }

    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (t, ctx) = (cx.t, ui.ctx().clone());
        if let Some(f) = self.pick.poll().or_else(|| ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()))) {
            self.hash_file(&ctx, f);
        }
        self.follow(&ctx);
        ui::head(ui, t, |_| {});
        let was = self.part;
        ui::tabs_with(ui, &mut self.part, &[(Part::Find, "Search", t.tx("Descobrir", "Find out")), (Part::Encode, "Code", t.t("dec.encode")), (Part::Cipher, "Lock", t.tx("Criptografar", "Encrypt")), (Part::Hash, "Fingerprint", "Hash")]);
        if was != self.part {
            let mode = if self.part == Part::Cipher { self.cipher } else { self.encoding };
            self.go(self.part, mode, self.enc);
        }
        let mut next = None;
        let mut chips = |ui: &mut Ui, name: &str, all: &[&'static str], now: &str| {
            ui.horizontal_wrapped(|ui| {
                if !name.is_empty() && ui.available_width() > 860.0 {
                    word(ui, 104.0, RichText::new(name).size(12.0).color(P.muted));
                }
                for m in all {
                    if ui::pick(ui, now == *m, mode_name(t, m)).clicked() && now != *m {
                        next = Some(*m);
                    }
                }
            });
        };
        match self.part {
            Part::Encode => {
                chips(ui, t.t("dec.group.encoding"), &ENCODINGS, self.encoding);
                chips(ui, t.t("dec.group.classic"), &CLASSIC, self.encoding);
            }
            Part::Cipher => chips(ui, "", &CIPHERS, self.cipher),
            _ => {}
        }
        if let Some(m) = next {
            self.go(self.part, m, self.enc);
        }
        ui.add_space(2.0);
        // the two halves fill what is left of the window, as if the page was not scrolled
        let tall = (ui.clip_rect().height() - 48.0 - (ui.cursor().top() - ui.max_rect().top())).max(310.0);
        let all = Rect::from_min_size(ui.available_rect_before_wrap().min, vec2(ui.available_width(), tall));
        let half = (all.width() - 12.0) / 2.0;
        for (n, x) in [all.left(), all.right() - half].into_iter().enumerate() {
            let r = Rect::from_min_size(pos2(x, all.top()), vec2(half, tall));
            ui.painter().add(ui::plate(r, P.card, P.line));
            let mut c = ui.new_child(UiBuilder::new().id_salt(("dec-half", n, self.visit)).max_rect(r.shrink(16.0)).layout(Layout::top_down(Align::Min)));
            if n == 0 { self.left(&mut c, t) } else { self.right(&mut c, t) }
        }
        ui.allocate_rect(all, egui::Sense::hover());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::Page as _;
    use dh_core::sensors::Sensors;
    use egui_kittest::{Harness, kittest::Queryable};

    /// What is pasted is named and opened by itself; a hash is compared; nothing stays behind.
    #[test]
    fn a_pasted_text_opens_by_itself() {
        let sensors = Sensors::start(|| {});
        let mut first = true;
        let mut h = Harness::builder().with_size(vec2(1100.0, 800.0)).build_ui_state(move |ui, p: &mut Page| {
            if std::mem::take(&mut first) {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
            }
            dh_core::Page::show(p, ui, &mut Cx { t: &I18n::new(dh_core::i18n::Lang::En), sensors: &sensors, go: &mut None });
        }, Page::default());
        let wait = |h: &mut Harness<'_, Page>, ok: &dyn Fn(&Page) -> bool| {
            for _ in 0..200 {
                h.step();
                if ok(h.state()) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("waited too long: {:?}", h.state().input);
        };
        h.state_mut().input = "o que estava aqui".into();
        h.get_by_label("Paste").click();
        h.run_steps(5);
        assert_eq!(h.state().input, "o que estava aqui"); // the clipboard may have nothing
        assert!(h.ctx.memory(|m| m.has_focus(Id::unique(("dec-in", 0u32)))));
        h.event(egui::Event::Paste("T2zDoSwgbXVuZG8h".into()));
        wait(&mut h, &|p| matches!(&p.out, Some(Out::Found(v, _)) if v[..] == [(Guess::Mode("base64"), Some(Ok("Olá, mundo!".into())))]));
        // Caesar without a shift tries them all, and the one that is clicked becomes the key
        h.state_mut().open_tab("caesar");
        (h.state_mut().input, h.state_mut().enc) = ("fdvd".into(), false);
        wait(&mut h, &|p| matches!(&p.out, Some(Out::Shifts(_))));
        h.step();
        h.get_by_label("3: casa").click();
        wait(&mut h, &|p| matches!(&p.out, Some(Out::Text(Ok(s))) if s == "casa"));
        h.state_mut().open_tab("hash");
        h.state_mut().other = "MD5 5F4DCC3B5AA765D61D8327DEB882CF99".into();
        h.state_mut().input = "password".into();
        wait(&mut h, &|p| matches!(&p.out, Some(Out::Hashes(_))));
        h.run_steps(8); // long enough for Ctrl+Z to remember it
        h.get_by_label("The same as MD5");
        // of a file there are four hashes: one of another kind is not "different"
        let d = crate::vault::tests::Dir::new("decfile");
        std::fs::write(d.0.join("a.bin"), "password").unwrap();
        let ctx = h.ctx.clone();
        h.state_mut().hash_file(&ctx, d.0.join("a.bin"));
        h.state_mut().other = "ab".repeat(48);
        wait(&mut h, &|p| p.file.as_ref().is_some_and(|f| f.out.is_some()));
        h.run_steps(2);
        h.get_by_label("This hash is of a kind that was not worked out here: it cannot be compared.");
        h.state_mut().other = "ab".repeat(32);
        h.run_steps(2);
        h.get_by_label("Different from all");
        h.state_mut().hash_file(&ctx, d.0.clone());
        wait(&mut h, &|p| p.file.as_ref().is_some_and(|f| f.out.is_some()));
        h.run_steps(2);
        h.get_by_label("This is a folder. Choose a file.");
        h.state_mut().file = None;
        h.run_steps(2);
        let sensors = Sensors::start(|| {});
        dh_core::Page::hidden(h.state_mut(), &mut Cx { t: &I18n::new(dh_core::i18n::Lang::En), sensors: &sensors, go: &mut None });
        assert!(h.state().input.is_empty() && h.state().other.is_empty() && h.state().out.is_none() && h.state().part == Part::Hash);
        // Ctrl+Z does not bring it back either
        let visit = h.state().visit;
        h.ctx.memory_mut(|m| m.request_focus(Id::unique(("dec-in", visit))));
        h.run_steps(8);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        h.run_steps(2);
        assert_eq!(h.state().input, "");
    }
}
