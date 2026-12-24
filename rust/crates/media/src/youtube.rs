use dh_core::Cx;
use crate::ytlogin::{self, Login};
use crate::ytdlp::{self, AUDIO, BROWSERS, CLIENTS, CONTAINERS, Done, Fail, Info, Options, Progress, SPONSOR};
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use eframe::egui::{self, RichText, Ui};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

pub struct Page {
    url: String,
    o: Options,
    /// The choices as they are on the disk.
    saved: Option<Options>,
    /// An error that a login may solve opens that section once.
    login: bool,
    /// The analysed address: that is what gets downloaded, even if the field changes afterwards.
    info: Option<(String, Info)>,
    look: Job<Result<Info, Fail>>,
    looking: String,
    /// The first search also downloads yt-dlp.
    installing: bool,
    down: Job<Result<Done, Fail>>,
    cancel: Arc<AtomicBool>,
    progress: Arc<Mutex<Progress>>,
    done: Option<Done>,
    error: Option<Fail>,
    /// The risk of signing in is on screen.
    ask: bool,
    sign: Option<Login>,
    signed: bool,
    engine: Option<String>,
    engine_job: Job<Result<Option<String>, Fail>>,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            url: String::new(),
            o: Options::default(),
            saved: None,
            login: false,
            info: None,
            look: Job::default(),
            looking: String::new(),
            installing: false,
            down: Job::default(),
            cancel: Arc::default(),
            progress: Arc::default(),
            done: None,
            error: None,
            ask: false,
            sign: None,
            signed: false,
            engine: None,
            engine_job: Job::default(),
        }
    }
}

fn tools() -> PathBuf {
    dh_core::settings::data_dir().join("tools")
}

fn clock(s: f64) -> String {
    let s = s as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn more(ui: &mut Ui, t: &dh_core::i18n::I18n, o: &mut Options, info: &Info) {
    let field = |ui: &mut Ui, label: &str, value: &mut String, hint: &str, width: f32| {
        let l = ui.label(label);
        ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(width).margin(6)).labelled_by(l.id)
    };
    if !o.audio {
        ui.horizontal_wrapped(|ui| {
            ui.label(t.t("ytx.codec"));
            for c in ["best", "h264", "av1"] {
                ui.add_enabled_ui(!(c == "h264" && o.container == "webm"), |ui| dh_core::ui::choice(ui, &mut o.codec, c.into(), t.t(&format!("ytx.codec.{c}"))));
            }
        });
        if !info.formats.is_empty() {
            ui.horizontal(|ui| {
                let l = ui.label(t.t("youtube.customFormatOption"));
                let name = |f: &ytdlp::Format| if f.bytes > 0.0 { format!("{} · {} · {}", f.id, f.text, t.bytes(f.bytes)) } else { format!("{} · {}", f.id, f.text) };
                let now = info.formats.iter().find(|f| f.id == o.format).map_or_else(|| t.t("youtube.browserDisabled").to_string(), name);
                dh_core::ui::combo("yt-format").selected_text(now).width(330.0).show_ui(ui, |ui| {
                    dh_core::ui::choice(ui, &mut o.format, String::new(), t.t("youtube.browserDisabled"));
                    for f in &info.formats {
                        dh_core::ui::choice(ui, &mut o.format, f.id.clone(), name(f));
                    }
                }).response.labelled_by(l.id);
            });
        }
        ui.add_enabled_ui(o.subtitles, |ui| ui.horizontal(|ui| {
            dh_core::ui::check(ui, &mut o.auto_subtitles, t.t("ytx.autoSubs"));
            field(ui, t.t("ytx.subLangsHelp"), &mut o.languages, "pt.*,en.*", 130.0);
        }));
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(t.t("ytx.chapters"));
        for (v, k) in [("", "ytx.chapters.none"), ("embed", "ytx.chapters.embed"), ("split", "ytx.chapters.split")] {
            dh_core::ui::choice(ui, &mut o.chapters, v.into(), t.t(k));
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("SponsorBlock");
        for c in SPONSOR {
            let mut on = o.sponsor.iter().any(|x| x == c);
            if dh_core::ui::check(ui, &mut on, t.t(&format!("ytx.sb.{c}"))).changed() {
                o.sponsor.retain(|x| x != c);
                if on {
                    o.sponsor.push(c.into());
                }
            }
        }
    });
    if !o.sponsor.is_empty() {
        ui.horizontal(|ui| {
            dh_core::ui::radio(ui, &mut o.sponsor_mark, false, t.t("ytx.sb.remove"));
            dh_core::ui::radio(ui, &mut o.sponsor_mark, true, t.t("ytx.sb.mark"));
        });
    }
    if !info.playlist {
        ui.horizontal(|ui| {
            ui.label(t.t("ytx.trim"));
            field(ui, t.t("ytx.trimStart"), &mut o.from, "0:00", 60.0);
            field(ui, t.t("ytx.trimEnd"), &mut o.to, t.t("ytx.trimEndPh"), 60.0);
        });
    }
    ui.horizontal(|ui| {
        field(ui, t.t("ytx.rate"), &mut o.rate, t.t("ytx.ratePh"), 80.0).on_hover_text(t.t("ytx.rateHelp"));
        ui::help(ui, t.t("ytx.rateHelp"));
    });
    ui.horizontal_wrapped(|ui| {
        dh_core::ui::check(ui, &mut o.skip_done, t.t("ytx.skip")).on_hover_text(t.t("ytx.skipHelp"));
        dh_core::ui::check(ui, &mut o.cover_file, t.t("ytx.thumbFile"));
        dh_core::ui::check(ui, &mut o.description, t.t("ytx.desc"));
    });
}

impl Page {
    /// Google's page in place of the downloader.
    fn signing(&mut self, ui: &mut Ui, t: &dh_core::i18n::I18n) {
        let Some(l) = &mut self.sign else { return };
        let mut close = false;
        ui.horizontal(|ui| {
            close = ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked();
            if l.web.loading() {
                dh_core::ui::spinner(ui);
            }
            ui::icon(ui, "Lock", 14.0, P.muted);
            ui.label(RichText::new(l.site()).font(theme::mono(12.0)).color(P.soft));
        });
        if let Some(e) = l.web.failed() {
            ui::notice(ui, P.bad, &e);
            if ui::primary(ui, t.t("common.retry"), true).clicked() {
                l.web.reload();
            }
        }
        let size = egui::vec2(ui.available_width(), (ui.clip_rect().bottom() - ui.cursor().top() - 24.0).max(320.0));
        let (r, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        l.web.place(ui.ctx(), r);
        match l.done(ui.ctx(), &tools()) {
            Ok(true) => {
                (self.signed, close) = (true, true);
                (self.o.cookies_browser, self.o.cookies_file) = (None, None);
            }
            Ok(false) => {}
            Err(e) => {
                self.error = Some(Fail { code: "unknown", detail: e });
                close = true;
            }
        }
        if close {
            self.sign = None;
        }
    }
}

impl dh_core::Page for Page {
    fn start(&mut self, _: &egui::Context) {
        ytlogin::sweep(&tools());
    }
    /// Google's page is a window of its own: it would stay on top of the other pages.
    fn hidden(&mut self, _: &mut Cx) {
        self.sign = None;
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        ui::title(ui, t.t("nav.youtube"), t.t("youtube.subtitle"));
        if self.saved.is_none() {
            self.o = dh_core::settings::load("youtube");
            self.saved = Some(self.o.clone());
            ytlogin::sweep(&tools());
            self.signed = ytlogin::signed(&tools());
        }
        if self.sign.is_some() {
            return self.signing(ui, t);
        }
        if let Some(r) = self.look.poll() {
            match r {
                Ok(Ok(i)) => {
                    self.o.playlist = i.playlist && !ytdlp::one_video(&self.looking);
                    self.o.items.clear();
                    self.o.from.clear();
                    self.o.to.clear();
                    self.o.format.clear();
                    self.info = Some((std::mem::take(&mut self.looking), i));
                }
                Ok(Err(f)) => self.error = Some(f),
                Err(()) => self.error = Some(Fail { code: "unknown", detail: String::new() }),
            }
        }
        if let Some(r) = self.down.poll() {
            match r {
                Ok(Ok(d)) => self.done = Some(d),
                Ok(Err(f)) => self.error = Some(f),
                Err(()) => self.error = Some(Fail { code: "unknown", detail: String::new() }),
            }
        }
        if let Some(r) = self.engine_job.poll() {
            match r {
                Ok(Ok(v)) => self.engine = v,
                Ok(Err(f)) => self.error = Some(f),
                Err(()) => {}
            }
        }
        if let Some(f) = &self.error {
            self.login |= ["bot", "age", "private", "cookies-browser", "cookies-missing"].contains(&f.code);
        }
        let busy = self.look.running() || self.down.running();
        ui.horizontal(|ui| {
            let w = ui.available_width() - 116.0;
            let r = ui.add_enabled(!busy, egui::TextEdit::singleline(&mut self.url).hint_text(t.t("youtube.placeholder")).desired_width(w).margin(9));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let main = self.info.is_none();
            let text = t.t(if self.look.running() { "youtube.analyzing" } else { "youtube.search" });
            let can = !busy && !self.url.trim().is_empty();
            if self.look.running() {
                let stopping = self.cancel.load(Relaxed);
                if ui::button(ui, t.t(if stopping { "conv.cancelling" } else { "common.cancel" }), !stopping).clicked() {
                    self.cancel.store(true, Relaxed);
                }
                dh_core::ui::spinner(ui).on_hover_text(text);
                return;
            }
            let hit = if main { ui::primary(ui, text, can) } else { ui::button(ui, text, can) }.clicked();
            if (hit || enter) && can {
                self.error = None;
                self.done = None;
                self.info = None;
                match ytdlp::clean_url(&self.url) {
                    None => self.error = Some(Fail { code: "bad-url", detail: String::new() }),
                    Some(u) => {
                        self.looking = u.clone();
                        self.cancel = Arc::default();
                        self.installing = !ytdlp::installed(&tools());
                        let (o, c) = (self.o.clone(), self.cancel.clone());
                        self.look.start(ui.ctx(), move || ytdlp::lookup(&tools(), &u, &o, &c));
                    }
                }
            }
        });
        if self.look.running() && self.installing {
            ui::help(ui, t.tx("Primeiro uso: baixando também o motor de download (yt-dlp).", "First use: also downloading the download engine (yt-dlp)."));
        }
        if let Some(f) = &self.error {
            let key = |p: &str| format!("youtube.{p}.{}", f.code);
            if f.code == "cancelled" {
                ui::notice(ui, P.muted, &if self.info.is_some() { format!("{} {}", t.t("youtube.cancelled"), t.tx("O que já baixou ficou na pasta em arquivos .part: baixe de novo para continuar, ou apague-os.", "What was already downloaded stayed in the folder as .part files: download again to go on, or delete them.")) } else { t.tx("Análise cancelada.", "Search cancelled.").to_string() });
            } else {
                let (k, h) = (key("err"), key("errHint"));
                let mut s = t.t(&k).to_string();
                if t.t(&h) != h {
                    s = format!("{s} {}", t.t(&h));
                }
                ui::notice(ui, P.bad, &s);
                if !f.detail.is_empty() {
                    dh_core::ui::fold(t.t("youtube.errDetail")).show(ui, |ui| ui.label(RichText::new(&f.detail).font(theme::mono(12.0)).color(P.soft)));
                }
            }
        }
        if let Some(d) = &self.done {
            let n = d.files.len();
            let none = d.failed == 0 && n == 0 && d.there == 0;
            let text = if none { t.tx("Nada foi baixado: nenhum item corresponde ao que você escolheu.", "Nothing was downloaded: no item matches what you chose.").to_string() } else if d.failed > 0 { t.t("youtube.partial").replace("{count}", &n.to_string()).replace("{failed}", &d.failed.to_string()) } else if n == 0 { t.t(if d.there > 1 || self.o.skip_done { "youtube.nothingNew" } else { "youtube.alreadyThere" }).to_string() } else if n == 1 { t.t("youtube.savedOne").to_string() } else { t.t("youtube.savedMany").replace("{count}", &n.to_string()) };
            ui::notice(ui, if d.failed > 0 || none { P.warn } else { P.ok }, &text);
            if !d.why.is_empty() {
                dh_core::ui::fold(t.t("youtube.errDetail")).id_salt("yt-failed").show(ui, |ui| d.why.iter().for_each(|w| drop(ui.label(RichText::new(w).font(theme::mono(12.0)).color(P.soft)))));
            }
            if let Some(f) = d.files.last() {
                if ui::button(ui, t.t("youtube.showInFolder"), true).clicked() {
                    dh_core::sys::show_in_folder(f);
                }
            }
        }
        if self.down.running() {
            let p = self.progress.lock().unwrap_or_else(|e| e.into_inner()).clone();
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            ui::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(t.t(&format!("youtube.stage.{}", if p.stage.is_empty() { "preparing" } else { p.stage })));
                    if p.items > 1 {
                        ui.label(RichText::new(format!("{} / {}", p.item, p.items)).color(P.muted));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.0}%", p.percent)).font(theme::mono(14.0)).color(P.strong));
                        if let Some(s) = p.speed {
                            ui.label(RichText::new(format!("{}/s", t.bytes(s))).font(theme::mono(12.0)));
                        }
                        if let Some(e) = p.eta {
                            ui.label(RichText::new(format!("{} {}", t.t("youtube.remaining"), clock(e))).size(12.0).color(P.muted));
                        }
                    });
                });
                let w = ui.available_width();
                ui::bar(ui, p.percent as f32 / 100.0, P.corona, w);
                if !self.o.from.trim().is_empty() || !self.o.to.trim().is_empty() {
                    ui::help(ui, t.tx("Só um trecho: a barra anda apenas no fim.", "Only a part: the bar moves just at the end."));
                }
                ui.add_space(4.0);
                if ui::danger(ui, t.t("youtube.cancelDownload"), true).clicked() {
                    self.cancel.store(true, Relaxed);
                }
            });
        }
        if let Some((url, info)) = &self.info {
            ui::card(ui, |ui| {
                ui.horizontal_top(|ui| {
                if let Some(b) = &info.picture {
                    ui.add(egui::Image::from_bytes(format!("bytes://yt-{:x}", egui::Id::unique(url).value()), b.clone()).fit_to_exact_size(egui::vec2(160.0, 90.0)).corner_radius(8));
                }
                ui.vertical(|ui| {
                ui::section(ui, &info.title);
                let mut line = vec![info.author.clone()];
                if info.playlist {
                    line.push(format!("{} {}", info.count, t.t("youtube.songsVideos")));
                } else {
                    if info.seconds > 0.0 {
                        line.push(clock(info.seconds));
                    }
                    if info.views > 0.0 {
                        line.push(format!("{} {}", t.num(info.views, 0), t.t("youtube.views")));
                    }
                }
                line.retain(|x| !x.is_empty());
                ui::help(ui, &line.join(" · "));
                });
                });
                ui.add_space(8.0);
                ui.add_enabled_ui(!busy, |ui| {
                    let o = &mut self.o;
                    ui::tabs(ui, &mut o.audio, &[(false, t.t("youtube.video")), (true, t.t("youtube.audio"))]);
                    ui.horizontal_wrapped(|ui| {
                        if o.audio {
                            for x in AUDIO {
                                dh_core::ui::choice(ui, &mut o.sound, x.into(), x.to_uppercase());
                            }
                            return;
                        }
                        ui.add_enabled_ui(o.format.is_empty(), |ui| {
                            for v in [0, 2160, 1440, 1080, 720, 480] {
                                let name = if v == 0 { t.tx("Melhor", "Best").to_string() } else { format!("{v}p") };
                                let ok = info.playlist || info.max_height == 0 || v <= info.max_height;
                                ui.add_enabled_ui(ok, |ui| dh_core::ui::choice(ui, &mut o.height, v, name).on_disabled_hover_text(t.t("youtube.overMax")));
                            }
                        });
                        ui.add_space(12.0);
                        for c in CONTAINERS {
                            dh_core::ui::choice(ui, &mut o.container, c.into(), c.to_uppercase());
                        }
                    });
                    let note = if !o.audio { "youtube.videoNote" } else { match o.sound.as_str() { "mp3" => "youtube.mp3Note", "flac" | "wav" => "youtube.losslessNote", _ => "youtube.nativeNote" } };
                    ui::help(ui, t.t(note));
                    ui.horizontal_wrapped(|ui| {
                        dh_core::ui::check(ui, &mut o.cover, t.t("youtube.embedThumbnail"));
                        dh_core::ui::check(ui, &mut o.tags, t.t("youtube.embedMetadata"));
                        if !o.audio {
                            dh_core::ui::check(ui, &mut o.subtitles, t.t("ytx.subs"));
                        }
                    });
                    if info.playlist {
                        ui.horizontal_wrapped(|ui| {
                            dh_core::ui::radio(ui, &mut o.playlist, true, t.t("youtube.downloadEntirePlaylist"));
                            dh_core::ui::radio(ui, &mut o.playlist, false, if ytdlp::one_video(url) { t.tx("Só este vídeo", "This video only") } else { t.t("youtube.downloadFirstOnly") });
                            if o.playlist {
                                let l = ui.label(t.t("ytx.items"));
                                ui.add(egui::TextEdit::singleline(&mut o.items).hint_text("1-10,15,20-").desired_width(120.0).margin(6)).labelled_by(l.id);
                            }
                        });
                    }
                    dh_core::ui::fold(t.t("ytx.more")).show(ui, |ui| more(ui, t, o, info));
                    ui.horizontal(|ui| {
                        if ui::button(ui, t.t("youtube.selectFolder"), true).clicked() {
                            if let Some(d) = rfd::FileDialog::new().set_directory(&o.dir).pick_folder() {
                                o.dir = d;
                            }
                        }
                        ui.label(RichText::new(o.dir.display().to_string()).font(theme::mono(12.0)).color(P.soft));
                    });
                    if ui::primary(ui, t.t(if self.o.playlist { "youtube.downloadPlaylistBtn" } else { "youtube.downloadNow" }), !busy).clicked() {
                        self.error = None;
                        self.done = None;
                        self.cancel = Arc::default();
                        self.progress = Arc::default();
                        let (u, o, c, p) = (url.clone(), self.o.clone(), self.cancel.clone(), self.progress.clone());
                        self.down.start(ui.ctx(), move || {
                            let _busy = dh_core::proc::Busy::new("o download do YouTube", "the YouTube download");
                            ytdlp::download(&tools(), &u, &o, &c, &p)
                        });
                    }
                });
                if info.playlist {
                    dh_core::ui::fold(t.t("youtube.playlistTracksList")).show(ui, |ui| {
                        for (i, (e, s)) in info.entries.iter().enumerate() {
                            let time = if *s > 0.0 { clock(*s) } else { "--".into() };
                            ui.label(RichText::new(format!("{:>3}  {e}  {time}", i + 1)).size(12.0).color(P.soft));
                        }
                    });
                }
            });
        }
        ui.add_space(6.0);
        dh_core::ui::fold(t.t("youtube.configureCookies")).open(std::mem::take(&mut self.login).then_some(true)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let used = self.o.cookies_browser.is_none() && self.o.cookies_file.is_none();
                if self.signed {
                    let (c, s) = if used { (P.ok, t.tx("Conta do Google conectada.", "Google account connected.")) } else { (P.muted, t.tx("Conta do Google conectada, mas a opção abaixo está em uso.", "Google account connected, but the option below is in use.")) };
                    ui.label(RichText::new(s).color(c));
                    if ui::button(ui, t.tx("Sair da conta", "Sign out"), !busy).clicked() {
                        match ytlogin::forget(&tools()) {
                            Ok(()) => self.signed = false,
                            Err(e) => self.error = Some(Fail { code: "unknown", detail: e.to_string() }),
                        }
                    }
                } else if ui::button(ui, t.tx("Entrar com o Google", "Sign in with Google"), !busy).clicked() {
                    self.ask = true;
                }
            });
            ui::help(ui, t.t("youtube.browserCookiesDesc"));
            ui.horizontal(|ui| {
                dh_core::ui::choice(ui, &mut self.o.cookies_browser, None, t.t("youtube.browserDisabled"));
                for b in BROWSERS {
                    dh_core::ui::choice(ui, &mut self.o.cookies_browser, Some(b.into()), b);
                }
            });
            ui.horizontal(|ui| {
                if ui::button(ui, t.t("youtube.importCookieBtn"), !busy).clicked() {
                    if let Some(f) = rfd::FileDialog::new().add_filter("cookies.txt", &["txt"]).pick_file() {
                        self.o.cookies_file = Some(f);
                    }
                }
                if let Some(f) = self.o.cookies_file.clone() {
                    ui.label(RichText::new(f.display().to_string()).font(theme::mono(12.0)));
                    if ui::button(ui, t.t("youtube.clear"), true).clicked() {
                        self.o.cookies_file = None;
                    }
                }
            });
            ui::help(ui, t.t("youtube.clientDelayDesc"));
            ui.horizontal_wrapped(|ui| {
                for c in CLIENTS {
                    let name = match c {
                        "" => t.t("youtube.clientAuto"),
                        "tv" => "TV",
                        "mweb" => t.t("youtube.clientMweb"),
                        "web_safari" => "Safari",
                        _ => t.t("youtube.clientEmbedded"),
                    };
                    dh_core::ui::choice(ui, &mut self.o.client, c.into(), name);
                }
                let l = ui.label(t.t("youtube.delayPlaceholder"));
                ui.add(egui::DragValue::new(&mut self.o.interval).range(0..=60).suffix(" s")).labelled_by(l.id).on_hover_text(t.t("youtube.delayTooltip"));
            });
        });
        ui.horizontal(|ui| {
            ui::help(ui, &format!("{} {}", t.t("youtube.engine"), self.engine.as_deref().unwrap_or("")));
            if ui.add_enabled(!busy && !self.engine_job.running(), egui::Button::new(RichText::new(t.t(if self.engine_job.running() { "youtube.engineChecking" } else { "youtube.engineUpdate" })).size(12.0))).clicked() {
                self.engine_job.start(ui.ctx(), || ytdlp::engine(&tools(), true, &AtomicBool::new(false)).map(|e| ytdlp::version(&e)));
            }
        });
        if self.ask {
            let text = t.tx("A página do Google abre aqui dentro. O DarkHub não lê nem guarda a sua senha: guarda só a sessão do YouTube, criptografada neste PC, e a usa nos downloads.\n\nO YouTube pode limitar ou suspender uma conta usada para baixar vídeos. Prefira uma conta secundária.", "Google's page opens in here. DarkHub does not read or keep your password: it keeps only the YouTube session, encrypted on this PC, and uses it for downloads.\n\nYouTube may limit or suspend an account used to download videos. Prefer a secondary account.");
            if let Some(yes) = ui::confirm(ui.ctx(), t, "yt-login", t.tx("Entrar no YouTube com a sua conta?", "Sign in to YouTube with your account?"), text, t.tx("Entrar", "Sign in")) {
                self.ask = false;
                if yes {
                    match Login::open(ui.ctx()) {
                        Ok(l) => (self.sign, self.error) = (Some(l), None),
                        Err(e) => self.error = Some(Fail { code: "unknown", detail: e }),
                    }
                }
            }
        }
        // written when a change is finished, not at every letter
        if self.saved.as_ref() != Some(&self.o) && !ui.input(|i| i.pointer.any_down()) && ui.memory(|m| m.focused().is_none()) {
            let keep = Options { playlist: false, format: String::new(), from: String::new(), to: String::new(), items: String::new(), ..self.o.clone() };
            if self.saved.as_ref().is_none_or(|s| Options { playlist: false, format: String::new(), from: String::new(), to: String::new(), items: String::new(), ..s.clone() } != keep) {
                let _ = dh_core::settings::save("youtube", &keep);
            }
            self.saved = Some(self.o.clone());
        }
        if ytdlp::ffmpeg().is_none() {
            ui::notice(ui, P.warn, t.tx("O ffmpeg não foi encontrado: converter para MP3 e juntar vídeo com áudio não vai funcionar.", "ffmpeg was not found: converting to MP3 and joining video with audio will not work."));
        }
        if ytdlp::node().is_none() {
            ui::help(ui, t.tx("Sem o Node.js instalado, alguns formatos do YouTube podem não aparecer.", "Without Node.js installed, some YouTube formats may be missing."));
        }
    }
}
