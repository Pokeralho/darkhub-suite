//! Videos and music from a link: a large field that searches by itself, the quality as tiles, and a queue that goes on alone.
use crate::converter::{option, thumb};
use crate::ytlogin::{self, Login};
use crate::ytdlp::{self, AUDIO, BROWSERS, CLIENTS, CONTAINERS, Done, Fail, Info, Options, Progress, SPONSOR};
use crate::ytqueue::{Line, Queued, unix};
use dh_core::{Cx, i18n::I18n, proc, settings, sys, theme::{self, P}, ui::{self, Ask, Job}, work::Stream};
use dh_network::web::{self, Web};
use eframe::egui::{self, Color32, ColorImage, Context, FontId, Rect, RichText, Sense, TextureHandle, Ui, pos2, vec2};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;

enum How {
    Waiting,
    Running,
    Done(Done),
    Failed(Fail),
}
/// One download of the list, with the choices as they were when it was asked for.
struct Task {
    id: u32,
    url: String,
    title: String,
    /// What it will be: "1080p · MP4".
    what: String,
    picture: Option<TextureHandle>,
    o: Options,
    how: How,
}
/// The analysed address: that is what gets downloaded, even if the field changes afterwards.
struct Found {
    url: String,
    info: Info,
    picture: Option<TextureHandle>,
}
/// What this PC has: the login, the engine and ffmpeg.
struct Tools {
    signed: bool,
    engine: bool,
    ffmpeg: bool,
}

pub struct Page {
    url: String,
    /// Search as soon as the page is drawn: a link was pasted or came from another page.
    now: bool,
    focused: bool,
    o: Options,
    /// The choices as they are on the disk.
    saved: Option<Options>,
    /// An error that a login may solve opens that section once.
    login: bool,
    found: Option<Found>,
    /// Only a part of the video, whose times may still be empty.
    part: bool,
    look: Job<Result<(Info, Option<ColorImage>), Fail>>,
    looking: String,
    cancel_look: Arc<AtomicBool>,
    error: Option<Fail>,
    tasks: Vec<Task>,
    last: u32,
    /// How each one is now.
    down: Stream<(u32, How)>,
    line: Arc<Line>,
    /// What the last time left behind is still being cleaned.
    tidy: Option<std::thread::JoinHandle<()>>,
    /// A video on YouTube's own page.
    watch: Option<Web>,
    /// The risk of signing in is on screen.
    ask: bool,
    ask_dir: Ask<PathBuf>,
    ask_cookies: Ask<PathBuf>,
    sign: Option<Login>,
    /// A new copy of the session, without showing anything, and when the last one began.
    renew: Option<Login>,
    renewed: Option<std::time::Instant>,
    has: Option<Tools>,
    has_job: Job<Tools>,
    engine: Option<String>,
    engine_job: Job<Result<Option<String>, Fail>>,
}
impl Default for Page {
    fn default() -> Self {
        Self { url: String::new(), now: false, focused: false, o: Options::default(), saved: None, login: false, found: None, part: false, look: Job::default(), looking: String::new(), cancel_look: Arc::default(), error: None, tasks: vec![], last: 0, down: Stream::default(), line: Arc::default(), tidy: None, watch: None, ask: false, ask_dir: Ask::default(), ask_cookies: Ask::default(), sign: None, renew: None, renewed: None, has: None, has_job: Job::default(), engine: None, engine_job: Job::default() }
    }
}

fn tools() -> PathBuf {
    settings::data_dir().join("tools")
}
fn clock(s: f64) -> String {
    let s = s as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}
/// A whole address that came in at once, and not letter by letter.
fn pasted(before: usize, now: &str) -> bool {
    now.len() > before + 8 && now.trim().starts_with("http") && ytdlp::clean_url(now).is_some_and(|u| u.split("://").nth(1).is_some_and(|r| r.split_once('/').is_some_and(|x| !x.1.is_empty())))
}
fn says(t: &I18n, f: &Fail) -> String {
    if f.code == "folder" {
        return t.tx("Não foi possível gravar nesta pasta. Escolha outra e tente de novo.", "It was not possible to write in this folder. Choose another and try again.").into();
    }
    if f.code == "bot" {
        return t.tx("O YouTube bloqueou por enquanto esta conexão para quem não entra com uma conta. Espere algumas horas ou reinicie o roteador, que pode trocar o seu endereço. Para baixar agora, entre em Login e conexão. Se você já entrou, saia e entre de novo.", "YouTube has blocked this connection for now for who is not signed in. Wait some hours or restart the router, which may change your address. To download now, sign in in Login and connection. If you are already signed in, sign out and sign in again.").into();
    }
    if f.code == "ended" {
        return t.tx("O YouTube encerrou a sessão da sua conta. Entre de novo em Login e conexão.", "YouTube ended the session of your account. Sign in again in Login and connection.").into();
    }
    if f.code == "refused" {
        return t.tx("O site recusou o download (erro 403). Tente de novo; se continuar, em Login e conexão atualize o motor ou troque como ele se apresenta ao YouTube.", "The site refused the download (error 403). Try again; if it goes on, in Login and connection update the engine or change how it introduces itself to YouTube.").into();
    }
    if f.code == "server" {
        return t.tx("O site está com problemas agora. Tente de novo mais tarde.", "The site has problems right now. Try again later.").into();
    }
    if f.code == "gate" {
        return t.tx("Esta rede pede um login antes de liberar a internet. Abra o navegador, entre nela e tente de novo.", "This network asks for a sign-in before it lets you on the internet. Open the browser, sign in to it and try again.").into();
    }
    if f.code == "certificate" {
        return t.tx("O certificado do site não é válido, e a conexão foi recusada por segurança. Confira a data e a hora do PC. Numa rede de hotel ou loja, faça antes o login dela no navegador.", "The certificate of the site is not valid, and the connection was refused for safety. Check the date and time of the PC. On the network of a hotel or shop, sign in to it in the browser first.").into();
    }
    if f.code == "search" {
        return t.tx("Não foi possível abrir este link.", "This link could not be opened.").into();
    }
    let (k, h) = (format!("youtube.err.{}", f.code), format!("youtube.errHint.{}", f.code));
    let hint = if t.t(&h) == h { "" } else { t.t(&h) };
    format!("{} {hint}", t.t(&k)).trim().into()
}
/// The large cards: icon, name, line, short name, only sound, height or format.
fn ideas(t: &I18n) -> [(&'static str, &str, &str, &'static str, bool, u32); 6] {
    [
        ("Trophy", t.tx("Melhor qualidade", "Best quality"), t.tx("A maior que o vídeo tiver", "The largest the video has"), "MAX", false, 0),
        ("Monitor", "4K", t.tx("Para telas grandes", "For large screens"), "2160p", false, 2160),
        ("PlayCircle", "Full HD", t.tx("Boa em qualquer tela", "Good on any screen"), "1080p", false, 1080),
        ("Zap", t.tx("Leve", "Light"), t.tx("Baixa rápido, ocupa pouco", "Quick, takes little space"), "720p", false, 720),
        ("Music", t.tx("Só o som", "Only the sound"), t.tx("Toca em qualquer aparelho", "Plays on any device"), "MP3", true, 0),
        ("Headphones", t.tx("Som original", "Original sound"), t.tx("Como o site guarda", "As the site keeps it"), "OPUS", true, 0),
    ]
}
/// What a download will be, also which part of the video.
fn what(o: &Options) -> String {
    match ytdlp::piece(o) {
        Ok(Some((a, b))) => format!("{} · {} - {}", names(o), clock(a), b.map_or(if o.seconds > 0.0 { clock(o.seconds) } else { "...".into() }, clock)),
        _ => names(o),
    }
}
fn names(o: &Options) -> String {
    let q = if o.audio { o.sound.to_uppercase() } else if !o.format.is_empty() { o.format.clone() } else if o.height == 0 { "MAX".into() } else { format!("{}p", o.height) };
    if o.audio { q } else { format!("{q} · {}", o.container.to_uppercase()) }
}
fn pills(ui: &mut Ui, now: &mut String, list: &[(&str, &str)]) {
    // the control of a line is laid out from the right
    for (v, name) in list.iter().rev() {
        ui::choice(ui, now, (*v).into(), *name);
    }
}
fn field(ui: &mut Ui, name: &str, value: &mut String, hint: &str, width: f32) {
    let r = ui.add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(width).margin(6));
    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
}

/// Only a part of the video: from where to where, and at once whether that can be.
fn part(ui: &mut Ui, t: &I18n, on: &mut bool, o: &mut Options) {
    ui.horizontal_wrapped(|ui| {
        if ui::check(ui, on, t.tx("Só um trecho", "Only a part")).changed() && !*on {
            o.from.clear();
            o.to.clear();
        }
        if !*on {
            return;
        }
        ui.add_space(8.0);
        ui.label(RichText::new(t.tx("de", "from")).color(P.muted));
        field(ui, t.t("ytx.trimStart"), &mut o.from, "0:00", 64.0);
        ui.label(RichText::new(t.tx("até", "to")).color(P.muted));
        let end = if o.seconds > 0.0 { clock(o.seconds) } else { t.t("ytx.trimEndPh").into() };
        field(ui, t.t("ytx.trimEnd"), &mut o.to, &end, 64.0);
        ui.add_space(4.0);
        let (color, text) = match ytdlp::piece(o) {
            Err(w) => (P.warn, wrong(t, w, o.seconds)),
            Ok(None) => (P.muted, t.tx("Escreva minutos e segundos, como 1:30.", "Type minutes and seconds, such as 1:30.").into()),
            Ok(_) => (P.soft, ytdlp::piece_length(o).map_or(String::new(), |l| format!("{} {}", t.tx("Vão ser baixados", "It will download"), clock(l.max(1.0))))),
        };
        ui.label(RichText::new(text).size(12.5).color(color));
    });
}
fn wrong(t: &I18n, w: ytdlp::Trim, all: f64) -> String {
    match w {
        ytdlp::Trim::Text => t.tx("Use minutos e segundos, como 1:30 ou 1:02:30.", "Use minutes and seconds, such as 1:30 or 1:02:30.").into(),
        ytdlp::Trim::Order => t.tx("O fim precisa vir depois do início.", "The end must come after the start.").into(),
        ytdlp::Trim::Past => t.tx("O vídeo termina em {n}.", "The video ends at {n}.").replace("{n}", &clock(all)),
    }
}

/// Everything that is rarely changed.
fn more(ui: &mut Ui, t: &I18n, o: &mut Options, info: Option<&Info>) {
    let switch = |ui: &mut Ui, icon, name: &str, help: &str, on: &mut bool| drop(ui::setting(ui, icon, name, help, |ui| ui::switch(ui, on, name)));
    if o.audio {
        let note = match o.sound.as_str() { "mp3" => "youtube.mp3Note", "flac" | "wav" => "youtube.losslessNote", _ => "youtube.nativeNote" };
        ui::setting(ui, "Music", t.tx("Formato do som", "Sound format"), t.t(note), |ui| for x in AUDIO.into_iter().rev() { ui::choice(ui, &mut o.sound, x.into(), x.to_uppercase()); });
    } else {
        ui::setting(ui, "Expand", t.tx("Resolução", "Resolution"), t.t("youtube.videoNote"), |ui| {
            let name = |v: u32| if v == 0 { t.tx("Melhor", "Best").to_string() } else { format!("{v}p") };
            ui.add_enabled_ui(o.format.is_empty(), |ui| ui::combo("yt-res").selected_text(name(o.height)).show_ui(ui, |ui| {
                for v in [0, 2160, 1440, 1080, 720, 480] {
                    ui::choice(ui, &mut o.height, v, name(v));
                }
            }));
        });
        ui::setting(ui, "Film", t.tx("Tipo de arquivo", "Kind of file"), "", |ui| for c in CONTAINERS.into_iter().rev() { ui::choice(ui, &mut o.container, c.into(), c.to_uppercase()); });
        ui::setting(ui, "Cpu", t.t("ytx.codec"), "", |ui| for c in ["av1", "h264", "best"] {
            ui.add_enabled_ui(!(c == "h264" && o.container == "webm"), |ui| ui::choice(ui, &mut o.codec, c.into(), t.t(&format!("ytx.codec.{c}"))));
        });
        if let Some(info) = info.filter(|i| !i.formats.is_empty()) {
            ui::setting(ui, "Sliders", t.t("youtube.customFormatOption"), "", |ui| {
                let name = |f: &ytdlp::Format| if f.bytes > 0.0 { format!("{} · {} · {}", f.id, f.text, t.bytes(f.bytes)) } else { format!("{} · {}", f.id, f.text) };
                let now = info.formats.iter().find(|f| f.id == o.format).map_or_else(|| t.t("youtube.browserDisabled").to_string(), name);
                ui::combo("yt-format").selected_text(now).width(300.0).show_ui(ui, |ui| {
                    ui::choice(ui, &mut o.format, String::new(), t.t("youtube.browserDisabled"));
                    for f in &info.formats {
                        ui::choice(ui, &mut o.format, f.id.clone(), name(f));
                    }
                });
            });
        }
        if o.subtitles {
            switch(ui, "Languages", t.t("ytx.autoSubs"), "", &mut o.auto_subtitles);
            ui::setting(ui, "Type", t.tx("Idiomas das legendas", "Languages of the subtitles"), "", |ui| field(ui, t.t("ytx.subLangsHelp"), &mut o.languages, "pt.*,en.*", 150.0));
        }
    }
    ui::setting(ui, "List", t.t("ytx.chapters"), "", |ui| pills(ui, &mut o.chapters, &[("", t.t("ytx.chapters.none")), ("embed", t.t("ytx.chapters.embed")), ("split", t.t("ytx.chapters.split"))]));
    ui::setting(ui, "Eraser", "SponsorBlock", t.tx("Partes que outras pessoas marcaram", "Parts that other people marked"), |ui| if !o.sponsor.is_empty() {
        ui::choice(ui, &mut o.sponsor_mark, true, t.t("ytx.sb.mark"));
        ui::choice(ui, &mut o.sponsor_mark, false, t.t("ytx.sb.remove"));
    });
    ui.horizontal_wrapped(|ui| {
        for c in SPONSOR {
            let mut on = o.sponsor.iter().any(|x| x == c);
            if ui::check(ui, &mut on, t.t(&format!("ytx.sb.{c}"))).changed() {
                o.sponsor.retain(|x| x != c);
                if on {
                    o.sponsor.push(c.into());
                }
            }
        }
    });
    ui::setting(ui, "Gauge", t.t("ytx.rate"), t.t("ytx.rateHelp"), |ui| field(ui, t.t("ytx.rate"), &mut o.rate, t.t("ytx.ratePh"), 90.0));
    switch(ui, "CheckCheck", t.t("ytx.skip"), t.t("ytx.skipHelp"), &mut o.skip_done);
    switch(ui, "FileImage", t.t("ytx.thumbFile"), "", &mut o.cover_file);
    switch(ui, "FileText", t.t("ytx.desc"), "", &mut o.description);
}

/// A site in place of the downloader, with where it is above it. True: back to the downloader.
fn site(ui: &mut Ui, t: &I18n, web: &mut Web, out: bool) -> bool {
    let mut close = false;
    let url = web.view.url().unwrap_or_default();
    ui.horizontal(|ui| {
        close = ui::act(ui, "ArrowLeft", t.tx("Voltar", "Back"), true).clicked();
        if web.loading() {
            ui::spinner(ui);
        }
        ui::icon(ui, "Lock", 14.0, P.muted);
        ui.label(RichText::new(ytlogin::host(&url)).font(theme::mono(12.0)).color(P.soft));
        if out {
            ui::at_right(ui, |ui| if ui::act(ui, "ExternalLink", t.tx("Abrir no navegador", "Open in the browser"), true).clicked() {
                close = sys::open_url(&url);
            });
        }
    });
    if let Some(e) = web.failed() {
        ui::notice(ui, P.bad, &e);
        if ui::go(ui, "RefreshCw", t.t("common.retry"), true).clicked() {
            web.reload();
        }
    }
    let size = vec2(ui.available_width(), (ui.clip_rect().bottom() - ui.cursor().top() - 24.0).max(320.0));
    let (r, _) = ui.allocate_exact_size(size, Sense::hover());
    web.place(ui.ctx(), r);
    close
}
/// The hour of this PC, and the day when it is not today.
fn hour(unix: u64) -> String {
    use chrono::{Local, TimeZone};
    Local.timestamp_opt(unix as i64, 0).single().map_or_else(|| "--".into(), |d| d.format(if d.date_naive() == Local::now().date_naive() { "%H:%M" } else { "%d/%m, %H:%M" }).to_string())
}

impl Page {
    /// Google's page in place of the downloader.
    fn signing(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(l) = &mut self.sign else { return };
        let mut close = site(ui, t, &mut l.web, false);
        match l.done(ui.ctx(), &tools()) {
            Ok(true) => {
                if let Some(h) = &mut self.has {
                    h.signed = true;
                }
                close = true;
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
            if self.has.as_ref().is_some_and(|h| h.signed) {
                self.resume(&ui.ctx().clone());
            } else {
                // what was typed there and not finished
                std::thread::spawn(|| ytlogin::tidy(&tools()));
            }
        }
    }
    /// What an account was missing for goes on by itself.
    fn resume(&mut self, ctx: &Context) {
        self.line.wake();
        let ids: Vec<u32> = self.tasks.iter().filter(|k| matches!(&k.how, How::Failed(f) if wants_login(f))).map(|k| k.id).collect();
        ids.into_iter().for_each(|id| self.again(id));
        if self.error.as_ref().is_some_and(wants_login) && !self.look.running() && ytdlp::clean_url(&self.url).is_some_and(|u| u == self.looking) {
            self.search(ctx);
        }
    }
    /// YouTube ended the copy of the session: another one comes from the browser that stays signed in.
    /// shortcut: only with this page open; a queue that runs out of session behind another page goes on when it is back.
    fn renewal(&mut self, ctx: &Context) {
        let ended = |f: &Fail| f.code == "ended";
        if let Some(l) = &mut self.renew {
            match l.done(ctx, &tools()) {
                Ok(false) => return,
                Ok(true) => {
                    self.renew = None;
                    return self.resume(ctx);
                }
                // YouTube did not answer: the account stays, and the next try renews it
                Err(e) if e != ytlogin::OUT => {
                    (self.renew, self.renewed) = (None, None);
                    let to = || Fail { code: "network", detail: String::new() };
                    if self.error.as_ref().is_some_and(ended) {
                        self.error = Some(to());
                    }
                    for k in &mut self.tasks {
                        if matches!(&k.how, How::Failed(f) if ended(f)) {
                            k.how = How::Failed(to());
                        }
                    }
                    return;
                }
                Err(_) => {}
            }
        } else if !self.has.as_ref().is_some_and(|h| h.signed) || !(self.error.as_ref().is_some_and(ended) || self.tasks.iter().any(|k| matches!(&k.how, How::Failed(f) if ended(f)))) {
            return;
        } else if self.renewed.is_none_or(|t| t.elapsed() > Duration::from_secs(600)) {
            self.renewed = Some(std::time::Instant::now());
            if let Ok(l) = Login::renew(ctx, &tools()) {
                self.renew = Some(l);
                return;
            }
        }
        // nobody is signed in there any more, or it does not last: only the person can go on
        self.renew = None;
        _ = self.sign_out();
        self.login = true;
    }
    fn sign_out(&mut self) -> std::io::Result<()> {
        ytlogin::forget(&tools())?;
        if let Some(h) = &mut self.has {
            h.signed = false;
        }
        // its browser takes a moment to close
        std::thread::spawn(|| ytlogin::tidy(&tools()));
        Ok(())
    }
    /// With the login and the folder as they are now.
    fn again(&mut self, id: u32) {
        if let Some(k) = self.tasks.iter_mut().find(|k| k.id == id) {
            k.o.dir.clone_from(&self.o.dir);
            (k.o.cookies_browser, k.o.cookies_file, k.o.client) = (self.o.cookies_browser.clone(), self.o.cookies_file.clone(), self.o.client.clone());
            k.how = How::Waiting; // and asking YouTube again: `known` is not in `k.o`
            self.line.wake();
            self.line.add(Queued { id: k.id, url: k.url.clone(), title: k.title.clone(), what: k.what.clone(), o: k.o.clone() });
        }
    }

    /// The downloads that the last time did not finish.
    fn back(&mut self, l: Vec<Queued>) {
        self.last = l.last().map_or(self.last, |q| q.id);
        self.tasks.extend(l.into_iter().map(|q| Task { id: q.id, url: q.url, title: q.title, what: q.what, picture: None, o: q.o, how: How::Waiting }));
    }

    fn search(&mut self, ctx: &Context) {
        (self.error, self.found) = (None, None);
        match ytdlp::clean_url(&self.url) {
            None => self.error = Some(Fail { code: "bad-url", detail: String::new() }),
            Some(u) => {
                self.looking = u.clone();
                self.cancel_look = Arc::default();
                let (o, c) = (self.o.clone(), self.cancel_look.clone());
                self.look.start(ctx, move || {
                    let mut i = ytdlp::lookup(&tools(), &u, &o, &c)?;
                    let p = i.picture.take().and_then(|b| image::load_from_memory(&b).ok()).map(|p| p.to_rgba8());
                    Ok((i, p.map(|p| ColorImage::from_rgba_unmultiplied([p.width() as usize, p.height() as usize], &p))))
                });
            }
        }
    }
    fn add(&mut self) {
        let Some(mut f) = self.found.take() else { return };
        self.last += 1;
        let (o, what) = (Options { known: std::mem::take(&mut f.info.raw), ..self.o.clone() }, what(&self.o));
        self.line.add(Queued { id: self.last, url: f.url.clone(), title: f.info.title.clone(), what: what.clone(), o });
        self.tasks.push(Task { id: self.last, url: f.url, title: f.info.title, what, picture: f.picture, o: self.o.clone(), how: How::Waiting });
        self.url.clear();
        self.focused = false;
    }
    /// Starts the thread that downloads the whole list, one after the other, when there is something and it is not at it.
    fn next(&mut self, ctx: &Context) {
        if self.down.running() || self.line.waiting() == 0 {
            return;
        }
        let (line, tidy) = (self.line.clone(), self.tidy.take());
        self.down.start(ctx, move |out| {
            let nap = || std::thread::sleep(Duration::from_millis(500));
            if let Some(t) = tidy {
                _ = t.join(); // it takes the files that a download makes
                // opened with Windows, the network comes a little later
                (0..40).take_while(|_| line.waiting() > 0 && !out.stopped()).for_each(|_| nap());
            }
            let mut busy = None;
            while let Some(one) = line.take(unix()) {
                let Some((q, cancel)) = one else {
                    // what is left waits for YouTube: the PC may go to sleep, and DarkHub may close
                    busy = None;
                    if out.stopped() {
                        return;
                    }
                    nap();
                    continue;
                };
                line.save();
                busy.get_or_insert_with(|| proc::Busy::long("o download de vídeos", "the video download"));
                *line.progress.lock().unwrap_or_else(|e| e.into_inner()) = Progress::default();
                out.send((q.id, How::Running));
                let (id, r) = (q.id, ytdlp::download(&tools(), &q.url, &q.o, &cancel, &line.progress));
                let how = match r {
                    Err(f) if ytdlp::passes(&tools(), &q.url, &q.o, &f) && line.later(q.clone(), unix()) => How::Waiting,
                    Err(f) => How::Failed(f),
                    Ok(d) => {
                        if ytdlp::youtube(&q.url) && !d.files.is_empty() {
                            line.wake();
                        }
                        How::Done(d)
                    }
                };
                out.send((id, how));
            }
            line.save();
        });
    }
    fn answers(&mut self, ctx: &Context) {
        let broke = || Fail { code: "unknown", detail: String::new() };
        if let Some(r) = self.look.poll() {
            match r.unwrap_or_else(|()| Err(broke())) {
                Ok((i, picture)) => {
                    if let Some(h) = &mut self.has {
                        h.engine = true;
                    }
                    self.o.playlist = i.playlist && !ytdlp::one_video(&self.looking);
                    [&mut self.o.items, &mut self.o.from, &mut self.o.to, &mut self.o.format].into_iter().for_each(String::clear);
                    (self.part, self.o.seconds) = (false, i.seconds);
                    if i.blocked {
                        self.line.refused(unix());
                    } else if !i.raw.is_empty() {
                        self.line.wake(); // it answers again
                    }
                    self.found = Some(Found { url: std::mem::take(&mut self.looking), info: i, picture: picture.map(|p| ctx.load_texture("yt-found", p, Default::default())) });
                }
                // nothing was being downloaded yet
                Err(f) => self.error = Some(Fail { code: if f.code == "unknown" { "search" } else { f.code }, ..f }),
            }
        }
        for (id, how) in self.down.poll() {
            if let How::Failed(f) = &how {
                self.login |= wants_login(f);
            }
            if let Some(k) = self.tasks.iter_mut().find(|k| k.id == id) {
                k.how = how;
            }
        }
        if !self.down.running() && self.down.died() {
            self.line.died();
            self.tasks.iter_mut().filter(|k| matches!(k.how, How::Running)).for_each(|k| k.how = How::Failed(broke()));
        }
        if let Some(r) = self.engine_job.poll() {
            match r.unwrap_or_else(|()| Err(broke())) {
                Ok(v) => self.engine = v,
                Err(f) => self.error = Some(f),
            }
        }
        if let Some(Ok(h)) = self.has_job.poll() {
            self.has = Some(h);
        }
        if let Some(d) = self.ask_dir.poll() {
            self.o.dir = d;
        }
        if let Some(f) = self.ask_cookies.poll() {
            self.o.cookies_file = Some(f);
        }
        if let Some(f) = &self.error {
            self.login |= wants_login(f);
        }
    }

    /// The field, which is the page while there is nothing else.
    fn link(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let looking = self.look.running();
        const TALL: f32 = 74.0;
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), TALL), Sense::hover());
        let id = egui::Id::unique("yt-link");
        let lit = ui.memory(|m| m.has_focus(id));
        let tint = ui::here(&ctx).tint;
        ui.painter().add(ui::plate(all, P.card, if lit { P.corona.gamma_multiply(0.7) } else { P.line_strong }));
        ui::glow(ui, all.shrink(1.0), pos2(all.left() + 40.0, all.center().y), 260.0, tint, 0.10);
        ui::glyph_at(ui, "Link", tint, Rect::from_center_size(pos2(all.left() + 38.0, all.center().y), vec2(44.0, 44.0)), 0.0);
        let inside = Rect::from_min_max(pos2(all.left() + 70.0, all.top()), pos2(all.right() - 18.0, all.bottom()));
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("yt-field").max_rect(inside).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let mut hit = false;
        ui::at_right(&mut ui, |ui| {
            if looking {
                let stopping = self.cancel_look.load(Relaxed);
                if ui::act(ui, "X", t.t(if stopping { "conv.cancelling" } else { "common.cancel" }), !stopping).clicked() {
                    self.cancel_look.store(true, Relaxed);
                }
                ui::spinner(ui);
            } else if self.url.trim().is_empty() {
                if ui::go(ui, "Clipboard", t.tx("Colar link", "Paste link"), true).clicked() {
                    ui.memory_mut(|m| m.request_focus(id));
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                }
            } else {
                let text = t.t("youtube.search");
                hit = if self.found.is_none() { ui::go(ui, "Search", text, true) } else { ui::act(ui, "Search", text, true) }.clicked();
                if ui::icon_button(ui, "X", t.t("youtube.clear")).clicked() {
                    self.url.clear();
                    (self.found, self.error) = (None, None);
                    ui.memory_mut(|m| m.request_focus(id));
                }
            }
        });
        let before = self.url.len();
        let e = egui::TextEdit::singleline(&mut self.url).id(id).font(FontId::proportional(17.0)).hint_text(RichText::new(t.t("youtube.placeholder")).size(17.0)).frame(egui::Frame::NONE).desired_width(ui.available_width());
        let r = ui.add_enabled(!looking, e);
        r.ctx.accesskit_node_builder(r.id, |n| n.set_label(t.t("youtube.placeholder")));
        if !std::mem::replace(&mut self.focused, true) {
            r.request_focus();
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let link = r.changed() && pasted(before, &self.url);
        if (hit || enter || link || std::mem::take(&mut self.now)) && !looking && !self.url.trim().is_empty() {
            self.search(&ctx);
        }
    }

    fn found(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(f) = &self.found else { return };
        let info = &f.info;
        if info.blocked {
            let at = self.line.rest().map_or_else(|| t.tx("em seguida", "in a moment").into(), hour);
            ui::notice(ui, P.warn, &t.tx("O YouTube bloqueou esta conexão por enquanto. Dá para assistir agora. Se você mandar baixar, fica na fila e o DarkHub tenta de novo sozinho: {h}.", "YouTube has blocked this connection for now. You can watch it now. If you ask to download it, it stays in the queue and DarkHub tries again by itself: {h}.").replace("{h}", &at));
        }
        let mut watch = None;
        ui::card(ui, |ui| ui.horizontal_top(|ui| {
            thumb(ui, f.picture.as_ref(), "Film", vec2(208.0, 117.0));
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                let wide = ui.available_width();
                let g = ui::text_in(ui, &info.title, theme::display(18.0), P.strong, wide, 2);
                let (r, resp) = ui.allocate_exact_size(g.size(), Sense::hover());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &info.title));
                ui.painter().galley(r.min, g, P.strong);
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
                if let Some(u) = ytdlp::watch_page(&f.url) {
                    ui.add_space(4.0);
                    if ui::act(ui, "PlayCircle", t.tx("Assistir", "Watch"), true).on_hover_text(t.tx("Na página do YouTube, aqui dentro e sem conta", "On the page of YouTube, in here and without an account")).clicked() {
                        watch = Some(u);
                    }
                }
                if info.playlist {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui::choice(ui, &mut self.o.playlist, true, t.t("youtube.downloadEntirePlaylist"));
                        ui::choice(ui, &mut self.o.playlist, false, if ytdlp::one_video(&f.url) { t.tx("Só este vídeo", "This video only") } else { t.t("youtube.downloadFirstOnly") });
                        if self.o.playlist {
                            field(ui, t.t("ytx.items"), &mut self.o.items, "1-10,15,20-", 110.0);
                            ui::tip(ui, t.tx("Vazio baixa todos. 1-10 baixa os dez primeiros; 20- do vigésimo em diante.", "Empty downloads all. 1-10 downloads the first ten; 20- from the twentieth on."));
                        }
                    });
                }
            });
        }));
        if info.playlist {
            ui::fold(t.t("youtube.playlistTracksList")).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("yt-list").max_height(260.0).auto_shrink([false, true]).show_rows(ui, 18.0, info.entries.len(), |ui, rows| {
                    for i in rows {
                        let (e, s) = &info.entries[i];
                        let time = if *s > 0.0 { clock(*s) } else { "--".into() };
                        ui.add(egui::Label::new(RichText::new(format!("{:>3}  {e}  {time}", i + 1)).size(12.0).color(P.soft)).truncate());
                    }
                });
            });
        }
        if let Some(u) = watch {
            self.open(ui.ctx(), &u);
        }
    }
    /// shortcut: it ends with the page, as the sign-in does; keep it behind other pages if people ask to go on listening.
    fn open(&mut self, ctx: &Context, url: &str) {
        match Web::open(ctx, "youtube-watch", web::rule, |b| b.with_url(url)) {
            Ok(w) => self.watch = Some(w),
            Err(e) => self.error = Some(Fail { code: "unknown", detail: e }),
        }
    }

    fn quality(&mut self, ui: &mut Ui, t: &I18n) {
        let o = &mut self.o;
        let info = self.found.as_ref().map(|f| &f.info);
        let max = info.filter(|i| !i.playlist).map_or(0, |i| i.max_height);
        let all = ideas(t);
        ui::grid(ui, 250.0, all.len(), |ui, n| {
            let (icon, title, line, mark, audio, height) = all[n];
            let on = if audio { o.audio && o.sound.eq_ignore_ascii_case(mark) } else { !o.audio && o.format.is_empty() && (if max > 0 && o.height > max { 0 } else { o.height }) == height };
            // the best of a video says how much that is
            let best = format!("{max}p");
            let mark = if n == 0 && max > 0 { &best } else { mark };
            let there = audio || height == 0 || max == 0 || height <= max;
            ui.add_enabled_ui(there, |ui| if option(ui, icon, title, line, mark, on).on_disabled_hover_text(t.t("youtube.overMax")).clicked() {
                o.audio = audio;
                if audio { o.sound = mark.to_lowercase() } else { (o.height, o.format) = (height, String::new()) }
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui::check(ui, &mut o.cover, t.t("youtube.embedThumbnail"));
            ui.add_space(8.0);
            ui::check(ui, &mut o.tags, t.t("youtube.embedMetadata"));
            if !o.audio {
                ui.add_space(8.0);
                ui::check(ui, &mut o.subtitles, t.t("ytx.subs"));
            }
        });
        if info.is_some_and(|i| !i.playlist) {
            part(ui, t, &mut self.part, o);
        }
        let shown = if o.audio { ["mp3", "opus"].contains(&o.sound.as_str()) } else { o.format.is_empty() && [0, 2160, 1080, 720].contains(&o.height) };
        let title = t.tx("Mais opções", "More options");
        ui::fold(if shown { title.to_string() } else { format!("{title}: {}", names(o)) }).id_salt("yt-more").show(ui, |ui| more(ui, t, o, info));
    }

    fn list(&mut self, ui: &mut Ui, t: &I18n) {
        if self.tasks.is_empty() {
            return;
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.tx("Downloads", "Downloads"));
            if self.tasks.iter().any(|k| matches!(k.how, How::Done(_) | How::Failed(_))) {
                ui::at_right(ui, |ui| if ui::small(ui, t.tx("Limpar os terminados", "Clear the finished ones")).clicked() {
                    self.tasks.retain(|k| matches!(k.how, How::Waiting | How::Running));
                });
            }
        });
        let p = self.line.progress.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if self.line.working() {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        let rest = self.line.rest();
        let (mut gone, mut again, mut watch, mut wake) = (None, None, None, false);
        ui::card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for k in &self.tasks {
                let rests = rest.filter(|_| matches!(k.how, How::Waiting) && ytdlp::youtube(&k.url));
                let (line, color, detail) = match &k.how {
                    _ if let Some(at) = rests => (format!("{} · {}", k.what, t.tx("o YouTube bloqueou esta conexão por enquanto. Tenta de novo sozinho: {h}", "YouTube has blocked this connection for now. It tries again by itself: {h}").replace("{h}", &hour(at))), P.warn, String::new()),
                    How::Waiting => (k.what.clone(), P.muted, String::new()),
                    How::Running if self.line.stopping(k.id) => (t.t("conv.cancelling").into(), P.muted, String::new()),
                    How::Running => {
                        let l = [
                            t.t(&format!("youtube.stage.{}", if p.stage.is_empty() { "preparing" } else { p.stage })).to_string(),
                            if p.items > 1 { format!("{} / {}", p.item, p.items) } else { String::new() },
                            p.speed.map_or(String::new(), |s| format!("{}/s", t.bytes(s))),
                            p.eta.map_or(String::new(), |e| format!("{} {}", t.t("youtube.remaining"), clock(e))),
                        ];
                        (l.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "), P.muted, String::new())
                    }
                    How::Failed(f) if f.code == "cancelled" => (t.tx("Cancelado. O que já baixou ficou na pasta em arquivos .part: tente de novo para continuar.", "Cancelled. What was already downloaded stayed in the folder as .part files: try again to go on.").into(), P.muted, String::new()),
                    How::Failed(f) => (says(t, f), P.bad, f.detail.clone()),
                    How::Done(d) => {
                        let n = d.files.len();
                        if d.failed > 0 {
                            (t.t("youtube.partial").replace("{count}", &n.to_string()).replace("{failed}", &d.failed.to_string()), P.warn, d.why.join("\n"))
                        } else if n == 0 && d.there == 0 {
                            (t.tx("Nenhum item corresponde ao que você escolheu.", "No item matches what you chose.").into(), P.warn, String::new())
                        } else if n == 0 {
                            (t.t(if d.there > 1 || k.o.skip_done { "youtube.nothingNew" } else { "youtube.alreadyThere" }).into(), P.muted, String::new())
                        } else {
                            (format!("{} · {}", k.what, if n == 1 { d.files[0].parent().unwrap_or(&k.o.dir).display().to_string() } else { t.t("youtube.savedMany").replace("{count}", &n.to_string()) }), P.muted, String::new())
                        }
                    }
                };
                let r = ui::row(ui, k.id, &format!("{}. {line}", k.title), false, 62.0, |ui| {
                    ui::at_right(ui, |ui| match &k.how {
                        How::Running => {
                            if ui::icon_button(ui, "X", t.t("youtube.cancelDownload")).clicked() {
                                self.line.stop(k.id);
                            }
                            ui::ring(ui, 44.0, Some(p.percent as f32 / 100.0), ui::here(ui.ctx()).tint, &k.title, &format!("{:.0}%", p.percent));
                        }
                        How::Waiting => {
                            if ui::icon_button(ui, "X", t.t("conv.remove")).clicked() {
                                gone = Some(k.id);
                            }
                            if rests.is_none() {
                                ui::badge(ui, t.tx("Na fila", "Waiting"), P.muted);
                                return;
                            }
                            wake |= ui::act(ui, "RotateCcw", t.tx("Tentar agora", "Try now"), true).clicked();
                            if let Some(u) = ytdlp::watch_page(&k.url) && ui::act(ui, "PlayCircle", t.tx("Assistir", "Watch"), true).clicked() {
                                watch = Some(u);
                            }
                        }
                        How::Failed(f) => {
                            if ui::icon_button(ui, "X", t.t("conv.remove")).clicked() {
                                gone = Some(k.id);
                            }
                            if ui::act(ui, "RotateCcw", t.tx("Tentar de novo", "Try again"), true).clicked() {
                                again = Some(k.id);
                            }
                            if f.code == "folder" && ui::act(ui, "Folder", t.tx("Trocar pasta", "Change folder"), true).clicked() {
                                self.ask_dir.open(ui.ctx(), |d| d.pick_folder());
                            } else if f.code != "cancelled" && f.code != "folder" {
                                ui::badge(ui, t.t("conv.error"), P.bad);
                            }
                        }
                        How::Done(d) => {
                            if let Some(f) = d.files.last() && ui::icon_button(ui, "FolderOpen", t.t("youtube.showInFolder")).clicked() {
                                sys::show_in_folder(f);
                            }
                            ui::badge(ui, t.tx("Pronto", "Done"), if d.failed > 0 { P.warn } else { P.ok });
                        }
                    });
                    thumb(ui, k.picture.as_ref(), if k.o.audio { "Music" } else { "Film" }, vec2(80.0, 45.0));
                    ui.add_space(4.0);
                    let wide = ui.available_width();
                    let (a, b) = (ui::text_in(ui, &k.title, theme::medium(13.0), P.text, wide, 1), ui::text_in(ui, &line, FontId::proportional(12.0), color, wide, 2));
                    let (r, _) = ui.allocate_exact_size(vec2(wide, a.size().y + b.size().y + 3.0), Sense::hover());
                    let y = r.top() + a.size().y + 3.0;
                    ui.painter().galley(r.min, a, P.text);
                    ui.painter().galley(pos2(r.left(), y), b, color);
                });
                if r.clicked() && let How::Done(Done { files, .. }) = &k.how && let Some(f) = files.last() {
                    sys::open_path(f);
                }
                if !detail.is_empty() {
                    ui::fold(t.t("youtube.errDetail")).id_salt(("yt-why", k.id)).show(ui, |ui| ui.add(egui::Label::new(RichText::new(&detail).font(theme::mono(12.0)).color(P.soft)).wrap()));
                }
            }
        });
        if let Some(id) = gone {
            self.tasks.retain(|k| k.id != id);
            self.line.off(id);
        }
        if wake {
            self.line.wake();
        }
        if let Some(u) = watch {
            self.open(ui.ctx(), &u);
        }
        if let Some(id) = again {
            self.again(id);
        }
    }

    fn account(&mut self, ui: &mut Ui, t: &I18n) {
        let ctx = ui.ctx().clone();
        let busy = self.look.running() || self.line.working();
        let title = format!("{}: {}", t.t("youtube.configureCookies"), t.tx("alguns vídeos pedem a sua conta", "some videos ask for your account"));
        ui::fold(title).id_salt("yt-login").open(std::mem::take(&mut self.login).then_some(true)).show(ui, |ui| {
            let signed = self.has.as_ref().is_some_and(|h| h.signed);
            let used = self.o.cookies_browser.is_none() && self.o.cookies_file.is_none();
            let line = match (signed, used) {
                (true, true) => t.tx("Conectada", "Connected"),
                (true, false) => t.tx("Conectada, mas a opção abaixo está em uso", "Connected, but the option below is in use"),
                _ => t.tx("A sua senha não é lida nem guardada. Prefira uma conta secundária", "Your password is not read or kept. Prefer a secondary account"),
            };
            ui::setting(ui, "User", t.tx("Conta do Google", "Google account"), line, |ui| if signed {
                if ui::act(ui, "LogOut", t.tx("Sair", "Sign out"), !busy).clicked() {
                    self.renew = None;
                    if let Err(e) = self.sign_out() {
                        self.error = Some(Fail { code: "unknown", detail: e.to_string() });
                    }
                }
            } else if ui::act(ui, "Key", t.tx("Entrar", "Sign in"), !busy).clicked() {
                self.ask = true;
            });
            ui::setting(ui, "Globe", t.t("youtube.browserCookiesTitle"), t.tx("O Firefox funciona melhor: Chrome, Edge e Brave bloqueiam", "Firefox works best: Chrome, Edge and Brave block it"), |ui| {
                let none = t.t("youtube.browserDisabled");
                let name = |b: &str| b[..1].to_uppercase() + &b[1..];
                ui::combo("yt-browser").selected_text(self.o.cookies_browser.as_deref().map_or_else(|| none.to_string(), name)).show_ui(ui, |ui| {
                    ui::choice(ui, &mut self.o.cookies_browser, None, none);
                    for b in BROWSERS {
                        ui::choice(ui, &mut self.o.cookies_browser, Some(b.into()), name(b));
                    }
                });
            });
            let file = self.o.cookies_file.as_ref().map_or_else(|| t.tx("Exportado do navegador", "Exported from the browser").to_string(), |f| f.display().to_string());
            ui::setting(ui, "Cookie", t.t("youtube.cookieFileTitle"), &file, |ui| {
                if self.o.cookies_file.is_some() && ui::icon_button(ui, "X", t.t("youtube.clear")).clicked() {
                    self.o.cookies_file = None;
                }
                if ui::act(ui, "FolderOpen", t.tx("Escolher", "Choose"), true).clicked() {
                    self.ask_cookies.open(&ctx, |d| d.add_filter("cookies.txt", &["txt"]).pick_file());
                }
            });
            ui::setting(ui, "Mask", t.tx("Como se apresenta ao YouTube", "How it introduces itself to YouTube"), "", |ui| {
                let name = |c: &str| match c {
                    "tv" => "TV".to_string(),
                    "mweb" => t.t("youtube.clientMweb").into(),
                    "web_safari" => "Safari".into(),
                    "web_embedded" => t.t("youtube.clientEmbedded").into(),
                    _ => t.t("youtube.clientAuto").into(),
                };
                ui::combo("yt-client").selected_text(name(&self.o.client)).width(200.0).show_ui(ui, |ui| for c in CLIENTS { ui::choice(ui, &mut self.o.client, c.into(), name(c)); });
            });
            ui::setting(ui, "Timer", t.t("youtube.delayPlaceholder"), t.tx("Segundos de espera entre os vídeos. Em 0, as listas do YouTube esperam de 5 a 10 segundos, para ele não bloquear a sua conexão.", "Seconds to wait between videos. At 0, lists of YouTube wait 5 to 10 seconds, so that it does not block your connection."), |ui| ui.add(egui::DragValue::new(&mut self.o.interval).range(0..=60).suffix(" s")));
            let engine = self.engine.clone().unwrap_or_else(|| t.tx("Atualiza sozinho quando é usado", "Updates by itself when it is used").into());
            ui::setting(ui, "Package", t.t("youtube.engine"), &engine, |ui| {
                let run = self.engine_job.running();
                if ui::act(ui, "RefreshCw", t.t(if run { "youtube.engineChecking" } else { "youtube.engineUpdate" }), !busy && !run).clicked() {
                    self.engine_job.start(&ctx, || ytdlp::engine(&tools(), true, &AtomicBool::new(false)).map(|e| ytdlp::version(&e)));
                }
            });
        });
    }
    fn login(&mut self, ctx: &Context, t: &I18n) {
        if !self.ask {
            return;
        }
        let text = t.tx("A página do Google abre aqui dentro. O DarkHub não lê nem guarda a sua senha. A sessão fica neste PC, como em um navegador, até você clicar em Sair, e é usada só nos downloads.\n\nO YouTube pode limitar ou suspender uma conta usada para baixar vídeos. Prefira uma conta secundária.", "Google's page opens in here. DarkHub does not read or keep your password. The session stays on this PC, as in a browser, until you click Sign out, and is used only for the downloads.\n\nYouTube may limit or suspend an account used to download videos. Prefer a secondary account.");
        if let Some(yes) = ui::confirm(ctx, t, "yt-login", t.tx("Entrar no YouTube com a sua conta?", "Sign in to YouTube with your account?"), text, t.tx("Entrar", "Sign in")) {
            self.ask = false;
            if yes {
                match Login::open(ctx) {
                    Ok(l) => (self.sign, self.error) = (Some(l), None),
                    Err(e) => self.error = Some(Fail { code: "unknown", detail: e }),
                }
            }
        }
    }
    /// Written when a change is finished, not at every letter; what is of one video only stays out.
    fn keep(&mut self, ui: &Ui) {
        if self.saved.as_ref() != Some(&self.o) && !ui.input(|i| i.pointer.any_down()) && ui.memory(|m| m.focused().is_none_or(|f| f == egui::Id::unique("yt-link"))) {
            let now = self.o.lasting();
            if self.saved.as_ref().is_none_or(|s| s.lasting() != now) {
                if !cfg!(test) {
                    settings::save_later("youtube", &now);
                }
            }
            self.saved = Some(self.o.clone());
        }
    }
}
fn wants_login(f: &Fail) -> bool {
    ["bot", "age", "private", "ended", "cookies-browser", "cookies-missing"].contains(&f.code)
}

impl dh_core::Page for Page {
    fn start(&mut self, ctx: &Context) {
        self.tidy = Some(std::thread::spawn(|| ytlogin::tidy(&tools())));
        self.back(self.line.load());
        self.next(ctx);
    }
    /// Google's page is a window of its own: it would stay on top of the other pages.
    fn hidden(&mut self, _: &mut Cx) {
        (self.sign, self.renew, self.watch) = (None, None, None);
        self.focused = false;
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        let ctx = ui.ctx().clone();
        if self.saved.is_none() {
            self.o = settings::load("youtube");
            self.saved = Some(self.o.clone());
            self.has_job.start(&ctx, || Tools { signed: ytlogin::signed(&tools()), engine: ytdlp::installed(&tools()), ffmpeg: ytdlp::ffmpeg().is_some() });
        }
        ui::head(ui, t, |_| {});
        if self.sign.is_some() {
            return self.signing(ui, t);
        }
        self.answers(&ctx);
        self.renewal(&ctx);
        self.next(&ctx);
        if let Some(w) = &mut self.watch {
            if site(ui, t, w, true) {
                self.watch = None;
            }
            return;
        }
        self.link(ui, t);
        ui.add_space(4.0);
        if self.look.running() {
            if self.has.as_ref().is_some_and(|h| !h.engine) {
                ui::help(ui, t.tx("Primeiro uso: baixando também o motor de download (yt-dlp).", "First use: also downloading the download engine (yt-dlp)."));
            }
            ui::skeleton(ui, vec2(ui.available_width(), 151.0));
        }
        if self.renew.is_some() {
            ui::help(ui, t.tx("Renovando a sessão do YouTube. O que parou continua sozinho.", "Renewing the YouTube session. What stopped goes on by itself."));
        } else if let Some(f) = &self.error.clone() {
            if f.code == "cancelled" {
                ui::help(ui, t.tx("Busca cancelada.", "Search cancelled."));
            } else {
                ui::notice(ui, P.bad, &says(t, f));
                let watch = ytdlp::watch_page(&self.looking).filter(|_| !["bad-url", "unavailable", "network"].contains(&f.code));
                if let Some(u) = watch && ui::act(ui, "PlayCircle", t.tx("Assistir sem baixar", "Watch without downloading"), true).clicked() {
                    self.open(&ctx, &u);
                } else if wants_login(f) && self.has.as_ref().is_some_and(|h| !h.signed) && ui::go(ui, "Key", t.tx("Entrar com a conta do Google", "Sign in with Google"), true).clicked() {
                    self.ask = true;
                }
                if !f.detail.is_empty() {
                    ui::fold(t.t("youtube.errDetail")).id_salt("yt-error").show(ui, |ui| ui.add(egui::Label::new(RichText::new(&f.detail).font(theme::mono(12.0)).color(P.soft)).wrap()));
                }
            }
        }
        self.found(ui, t);
        ui.add_space(4.0);
        self.quality(ui, t);
        self.list(ui, t);
        self.account(ui, t);
        self.login(&ctx, t);
        if self.has.as_ref().is_some_and(|h| !h.ffmpeg) {
            ui::notice(ui, P.warn, t.tx("O ffmpeg não foi encontrado: converter para MP3 e juntar vídeo com áudio não vai funcionar.", "ffmpeg was not found: converting to MP3 and joining video with audio will not work."));
        }
        if self.found.is_some() {
            ui::dock(ui, "yt", |ui| {
                let mut go = false;
                ui::at_right(ui, |ui| {
                    let bad = ytdlp::piece(&self.o).err();
                    let b = ui::go(ui, "Download", t.t(if self.o.playlist { "youtube.downloadPlaylistBtn" } else { "youtube.downloadNow" }), bad.is_none());
                    go = bad.map_or(b.clone(), |w| b.on_disabled_hover_text(wrong(t, w, self.o.seconds))).clicked();
                });
                if ui::act(ui, "Folder", t.tx("Salvar em", "Save in"), true).clicked() {
                    let at = self.o.dir.clone();
                    self.ask_dir.open(&ctx, move |d| d.set_directory(at).pick_folder());
                }
                ui.add(egui::Label::new(RichText::new(self.o.dir.display().to_string()).size(12.5).color(P.soft)).truncate());
                if go {
                    self.add();
                }
            });
        }
        self.keep(ui);
    }
    /// A link is searched at once.
    fn open_tab(&mut self, tab: &str) {
        if tab.starts_with("https://") || tab.starts_with("http://") {
            self.url = tab.into();
            self.now = true;
        }
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let (now, n) = (self.line.working(), self.line.waiting());
        let n = usize::from(now) + n;
        (n > 0).then(|| if !now && self.line.rest().is_some() { (format!("{n} {}", t.tx("esperando", "waiting")), P.muted) } else { (format!("{n} {}", t.tx("em andamento", "in progress")), P.ok) })
    }
    /// yt-dlp and what it started end; the parts stay for the next time.
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        self.line.close();
        self.cancel_look.store(true, Relaxed);
        let (mut a, mut b) = (std::mem::take(&mut self.down), std::mem::take(&mut self.look));
        (a.running() || b.running()).then(|| Box::new(move || {
            for _ in 0..400 {
                let _ = (a.poll(), b.poll());
                if !a.running() && !b.running() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }) as Box<dyn FnOnce() + Send>)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    #[test]
    fn only_a_pasted_link_searches_by_itself() {
        assert!(pasted(0, "https://youtu.be/dQw4w9WgXcQ") && pasted(3, "https://www.youtube.com/watch?v=a"));
        for (before, now) in [(27, "https://youtu.be/dQw4w9WgXcQ"), (0, "https://youtube.com"), (0, "receita de bolo de cenoura"), (0, "https://a b/c d e f")] {
            assert!(!pasted(before, now), "{now}");
        }
    }
    #[test]
    fn the_cards_say_what_is_downloaded() {
        for l in [Lang::Pt, Lang::En] {
            assert!(ideas(&I18n::new(l)).iter().all(|i| ui::has_icon(i.0) && (!i.4 || AUDIO.contains(&i.3.to_lowercase().as_str()))));
        }
        let mut o = Options::default();
        assert_eq!(names(&o), "1080p · MP4");
        o.format = "137".into();
        assert_eq!(names(&o), "137 · MP4");
        o.audio = true;
        assert_eq!(names(&o), "MP3");
        let t = I18n::new(Lang::Pt);
        assert!(says(&t, &ytdlp::classify("ERROR: unable to create directory [WinError 3] Q:")).contains("pasta"));
        // every failure has its words
        for code in ["cookies-browser", "age", "bot", "rate-limit", "private", "geo", "live", "unavailable", "drm", "unsupported", "format", "folder", "disk", "refused", "network", "server", "gate", "certificate", "unknown", "timeout", "bad-url", "bad-trim", "bad-items", "bad-rate", "cookies-missing", "search", "ended"] {
            assert!(!says(&t, &Fail { code, detail: String::new() }).contains("youtube."), "{code}");
        }
        assert!(says(&t, &Fail { code: "bot", detail: String::new() }).contains("Login e conexão") && !says(&t, &Fail { code: "geo", detail: String::new() }).contains("errHint"));
    }
    /// The part of the video is typed on the page, and a wrong time is told there, before anything is downloaded.
    #[test]
    fn a_part_is_checked_while_it_is_typed() {
        use egui_kittest::kittest::Queryable;
        let info = ytdlp::summarize(&serde_json::json!({ "title": "Um vídeo", "duration": 84.0, "formats": [] }));
        let p = Page { saved: Some(Options::default()), o: Options { seconds: 84.0, ..Default::default() }, url: "https://x.com/a".into(), found: Some(Found { url: "https://x.com/a".into(), info, picture: None }), ..Default::default() };
        let mut h = crate::harness(p, I18n::new(Lang::Pt));
        h.state_mut().down.start(&Context::default(), |_| std::thread::sleep(Duration::from_secs(20)));
        h.run_steps(3);
        h.get_by_label("Só um trecho").click();
        h.run_steps(2);
        h.state_mut().o.from = "2:00".into();
        h.run_steps(2);
        h.get_by_label("O vídeo termina em 1:24.");
        h.get_by_label("Baixar").click();
        h.run_steps(2);
        assert!(h.state().tasks.is_empty(), "a wrong part is not downloaded");
        h.state_mut().o.from = "1:00".into();
        h.run_steps(2);
        h.get_by_label("Vão ser baixados 0:24");
        h.get_by_label("Baixar").click();
        h.run_steps(3);
        assert_eq!(h.state().tasks[0].what, "1080p · MP4 · 1:00 - 1:24");
    }
    /// YouTube refuses this connection: the video is still found, and waits in the queue without asking again at once.
    #[test]
    fn a_refused_video_waits_and_goes_on_by_itself() {
        use egui_kittest::kittest::Queryable;
        let url = "https://youtu.be/dQw4w9WgXcQ";
        let mut info = Info::default();
        (info.title, info.count, info.blocked) = ("Um vídeo".into(), 1, true);
        let p = Page { saved: Some(Options::default()), url: url.into(), found: Some(Found { url: url.into(), info, picture: None }), ..Default::default() };
        p.line.refused(unix());
        let mut h = crate::harness(p, I18n::new(Lang::Pt));
        h.run_steps(3);
        h.get_by_label_contains("fica na fila");
        h.get_by_label("Assistir");
        h.get_by_label("Baixar").click();
        h.run_steps(3);
        std::thread::sleep(Duration::from_millis(700));
        h.run_steps(3);
        let p = h.state();
        assert!(matches!(p.tasks[0].how, How::Waiting) && !p.line.working() && p.line.waiting() == 1, "nothing was asked");
        assert_eq!(dh_core::Page::badge(p, &I18n::new(Lang::Pt)).unwrap().0, "1 esperando");
        h.get_by_label_contains("Tenta de novo sozinho");
        h.get_by_label("Tentar agora");
        h.get_by_label("Remover").click();
        h.run_steps(3);
        assert!(h.state().tasks.is_empty() && h.state().line.waiting() == 0);
        assert!(hour(unix()).len() == 5 && hour(unix() + 48 * 3600).len() > 5);
    }
    /// The screen without the network: a found video goes to the list with the choices it had, and the field is free for another.
    #[test]
    fn what_was_found_goes_to_the_list() {
        use egui_kittest::kittest::Queryable;
        let info = ytdlp::summarize(&serde_json::json!({ "title": "Um vídeo", "uploader": "Alguém", "duration": 84.0, "formats": [{ "format_id": "137", "vcodec": "avc1", "height": 1080, "width": 1920 }] }));
        // the first of the list looks as if it were being downloaded, so nothing starts
        let p = Page { saved: Some(Options::default()), url: "https://x.com/a".into(), found: Some(Found { url: "https://x.com/a".into(), info, picture: None }), ..Default::default() };
        let mut h = crate::harness(p, I18n::new(Lang::Pt));
        h.state_mut().down.start(&Context::default(), |_| std::thread::sleep(Duration::from_secs(20)));
        h.run_steps(3);
        h.get_by_label_contains("4K. Para telas grandes");
        h.get_by_label_contains("Só o som").click();
        h.run_steps(2);
        h.get_by_label("Baixar").click();
        h.run_steps(3);
        let p = h.state();
        assert!(p.found.is_none() && p.url.is_empty() && p.tasks.len() == 1 && p.tasks[0].o.audio && matches!(p.tasks[0].how, How::Waiting));
        assert_eq!(dh_core::Page::badge(p, &I18n::new(Lang::Pt)).unwrap().0, "1 em andamento");
        h.get_by_label("Remover").click();
        h.run_steps(3);
        assert!(h.state().tasks.is_empty() && h.state().line.waiting() == 0);
    }
}
