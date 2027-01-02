use crate::capture::{self, Target};
use crate::cut::{Cut, time};
use crate::engine::{Config, Doing, Engine, FPS, How, LINES, Phase, Rec, SECONDS};
use crate::files::{self, Clip};
use crate::keys::Recorder;
use crate::{Say, ff, lock, say, sound};
use dh_core::i18n::{I18n, Lang};
use dh_core::theme::{self, P};
use dh_core::ui::{self, Job};
use dh_core::{Background, Cx, motion, settings, sys};
use eframe::egui::{self, Align, Color32, ColorImage, FontId, Layout, Rect, RichText, Role, Sense, Stroke, StrokeKind, TextureHandle, Ui, UiBuilder, WidgetInfo, pos2, vec2};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How long good news stays.
const NEWS: Duration = Duration::from_secs(8);
/// Clips shown before "more".
const MANY: usize = 24;

/// Seconds and picture of a video; `None` when it could not be read.
type Seen = Option<(f64, Option<TextureHandle>)>;
#[derive(Default)]
pub struct Page {
    e: Option<Arc<Engine>>,
    load: Job<Arc<Engine>>,
    screens: Option<Vec<Target>>,
    find: Job<Vec<Target>>,
    read: Job<()>,
    looked: bool,
    keys: Recorder,
    folder: ui::Ask<PathBuf>,
    options: bool,
    seen: HashMap<(PathBuf, u64), Seen>,
    see: Job<Option<(f64, Option<ColorImage>)>>,
    seeing: Option<(PathBuf, u64)>,
    many: usize,
    cut: Option<Cut>,
    name: Option<(PathBuf, String, Option<Say>)>,
    remove: Option<Clip>,
    /// For the page that sends files.
    send: Option<std::path::PathBuf>,
    #[cfg(debug_assertions)]
    demo: Option<String>,
}
enum Do {
    Play,
    Cut,
    Folder,
    Rename,
    Copy,
    Send,
    Remove,
}

fn item(ui: &mut Ui, icon: &'static str, text: &str) -> bool {
    let yes = ui.add(egui::Button::new((ui::icon_image(icon, 15.0, P.soft), text)).frame_when_inactive(false).min_size(vec2(230.0, 32.0)).right_text("")).clicked();
    if yes {
        ui.close();
    }
    yes
}
fn list<T: PartialEq + Clone>(ui: &mut Ui, id: &str, value: &mut T, items: &[(T, String)]) {
    let now = items.iter().find(|x| x.0 == *value).map_or("--", |x| &x.1).to_string();
    ui::combo(id).selected_text(now).width(220.0).show_ui(ui, |ui| {
        for (k, n) in items {
            ui::choice(ui, value, k.clone(), n);
        }
    });
}
fn options<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, items: &[(T, &str)]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        // what comes first at the right is the last one
        let back = ui.layout().prefer_right_to_left();
        for n in 0..items.len() {
            let (v, s) = items[if back { items.len() - 1 - n } else { n }];
            ui::choice(ui, value, v, s);
        }
    });
}
fn long(t: &I18n, s: u32) -> String {
    if s < 60 { format!("{s} s") } else { format!("{} min", t.num(f64::from(s) / 60.0, 0)) }
}
/// Today only the hour is needed.
fn moment(t: &I18n, at: i64) -> String {
    let Some(d) = chrono::DateTime::from_timestamp(at, 0).map(|d| d.with_timezone(&chrono::Local)) else { return "--".into() };
    let hour = d.format("%H:%M");
    if d.date_naive() == chrono::Local::now().date_naive() { format!("{} {hour}", t.tx("hoje", "today")) } else { format!("{} {hour}", d.format(t.tx("%d/%m/%y", "%b %d, %Y"))) }
}
/// The name without the date that the recorder put after it: the line below says it.
fn game(name: &str) -> &str {
    let date = |s: &str| s.len() == 20 && s.bytes().zip(*b" 0000-00-00 00-00-00").all(|(a, b)| if b == b'0' { a.is_ascii_digit() } else { a == b });
    name.len().checked_sub(20).filter(|n| *n > 0).and_then(|n| name.split_at_checked(n)).filter(|x| date(x.1)).map_or(name, |x| x.0)
}
/// What was seen of the state in this frame.
struct Now {
    rec: Option<Rec>,
    recording: bool,
    phase: Phase,
    kept: f64,
    how: Option<How>,
    ears: [u8; 2],
}

impl Page {
    fn open(&mut self, ctx: &egui::Context, begin: bool) {
        let c = ctx.clone();
        self.load.start(ctx, move || {
            let e = Engine::open(settings::lang() == Lang::Pt, move || c.request_repaint_of(egui::ViewportId::ROOT));
            if begin {
                e.begin();
            }
            e
        });
    }

    fn record(&mut self, ui: &mut Ui, t: &I18n, e: &Arc<Engine>, c: &mut Config, now: &Now) {
        ui::card(ui, |ui| {
            ui.set_min_height(176.0);
            ui.horizontal(|ui| {
                let secs = now.rec.as_ref().map(|r| r.since.elapsed().as_secs());
                if let Some(s) = secs {
                    ui::ring(ui, 104.0, Some((s % 60) as f32 / 60.0), P.bad, t.tx("Tempo gravado", "Time recorded"), &time(s));
                } else {
                    ui::glyph(ui, "Record", ui::here(ui.ctx()).tint, 104.0);
                }
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 5.0;
                    ui.add_space(4.0);
                    let title = match (&now.rec, now.recording) {
                        (Some(r), _) if r.ending => t.tx("Terminando o arquivo", "Finishing the file"),
                        (Some(_), _) => t.tx("Gravando a tela", "Recording the screen"),
                        (None, true) => t.tx("Começando", "Starting"),
                        _ => t.tx("Gravar", "Record"),
                    };
                    ui.label(RichText::new(title).font(theme::display(17.0)).color(P.strong));
                    let line = match &now.rec {
                        Some(r) => format!("{}  {}", t.bytes(r.bytes as f64), self.what(t, c, now)),
                        None => self.what(t, c, now),
                    };
                    ui.add(egui::Label::new(RichText::new(line).size(12.5).color(P.muted)).wrap());
                    ui.add_space(4.0);
                    // once stopped, the next one may begin while this file ends
                    if now.recording && !now.rec.as_ref().is_some_and(|r| r.ending) {
                        if ui::stop(ui, t.tx("Parar e salvar", "Stop and save")).clicked() {
                            e.stop();
                        }
                    } else if ui::play(ui, t.tx("Gravar agora", "Record now"), true).clicked() {
                        e.record();
                    }
                });
            });
            ui.add_space(8.0);
            self.key(ui, t, e, c, 0);
            if !c.record_key.is_empty() {
                let ready = t.tx("Atalho sempre pronto", "Shortcut always ready");
                ui.horizontal(|ui| {
                    ui::at_right(ui, |ui| ui::switch(ui, &mut c.watch, ready).on_hover_text(t.tx("Começa a gravar pelo atalho também com o DarkHub só perto do relógio.", "Starts recording by the shortcut also with DarkHub only near the clock.")));
                    ui::lines(ui, ready, if c.watch || c.replay || now.recording { "" } else { t.tx("Desligado: o atalho não começa uma gravação.", "Off: the shortcut does not start a recording.") });
                });
            }
        });
    }
    /// What is recorded, in a line.
    fn what(&self, t: &I18n, c: &Config, now: &Now) -> String {
        let screen = self.screens.as_ref().and_then(|s| capture::choose(s, &c.monitor));
        let size = now.how.as_ref().map(|h| h.size).filter(|_| c.lines == 0).or_else(|| screen.map(Target::size));
        let mut l = vec![];
        l.extend(screen.map(|s| s.name.clone()));
        let less = now.how.as_ref().filter(|h| h.less);
        l.push(if let Some(h) = less { format!("{}x{}", h.size.0, h.size.1) } else if c.lines > 0 { format!("{}p", c.lines) } else { size.map_or("--".into(), |s| format!("{}x{}", s.0, s.1)) });
        l.push(format!("{} fps", less.map_or(c.fps, |h| h.fps)));
        l.push(match (c.sound, c.mic > 0) {
            (true, true) => t.tx("com som e microfone", "with sound and microphone"),
            (true, false) => t.tx("com som", "with sound"),
            (false, true) => t.tx("só o microfone", "only the microphone"),
            _ => t.tx("sem som", "without sound"),
        }.into());
        l.join(", ")
    }
    fn key(&mut self, ui: &mut Ui, t: &I18n, e: &Arc<Engine>, c: &mut Config, n: usize) {
        let label = if n == 0 { t.tx("Atalho para gravar e parar", "Shortcut to record and stop") } else { t.tx("Atalho para salvar", "Shortcut to save") };
        let (mine, other) = if n == 0 { (&mut c.record_key, &c.replay_key) } else { (&mut c.replay_key, &c.record_key) };
        if let Some(k) = self.keys.field(ui, t, n, label, mine) {
            if !k.is_empty() && k == *other {
                e.tell(Err(say!("Esse atalho já é o do outro botão.", "The other button already uses that shortcut.")));
            } else if crate::keys::typing(&k) {
                e.tell(Err(say!("{} sozinho dispararia enquanto você digita. Junte Ctrl, Alt ou Win, ou use uma tecla F.", "{} alone would go off while you type. Add Ctrl, Alt or Win, or use an F key.", k)));
            } else if crate::keys::full_screen(&k) {
                e.tell(Err(say!("{} também muda a tela cheia dos jogos, e o clipe travaria junto. Escolha outro atalho.", "{} also changes the full screen of games, and the clip would freeze with it. Choose another shortcut.", k)));
            } else {
                *mine = k;
            }
        }
    }

    fn replay(&mut self, ui: &mut Ui, t: &I18n, e: &Arc<Engine>, c: &mut Config, now: &Now) {
        ui::card(ui, |ui| {
            ui.set_min_height(176.0);
            ui::setting(ui, "History", t.tx("Últimos segundos", "Last seconds"), t.tx("A tela fica sendo gravada e só o final é guardado. Aconteceu algo bom, salve.", "The screen is always being recorded and only the end is kept. Something good happened, save it."), |ui| ui::switch(ui, &mut c.replay, t.tx("Guardar os últimos segundos", "Keep the last seconds")));
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                for s in SECONDS {
                    ui::choice(ui, &mut c.seconds, s, long(t, s));
                }
            });
            ui.add_space(2.0);
            let kept = if c.replay { now.kept.min(f64::from(c.seconds)) } else { 0.0 };
            film(ui, t, kept, c.seconds, c.replay && now.phase == Phase::On);
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.set_min_height(38.0);
                let text = format!("{} {}", t.tx("Salvar os últimos", "Save the last"), long(t, c.seconds));
                if ui::act(ui, "Save", &text, c.replay && kept > 0.0).on_disabled_hover_text(if c.replay { t.tx("Espere alguns segundos.", "Wait a few seconds.") } else { t.tx("Ligue antes, na chave acima.", "Turn it on first, with the switch above.") }).clicked() {
                    e.save();
                }
                self.key(ui, t, e, c, 1);
            });
        });
    }

    /// What the person must know now, in plain words.
    fn notes(&self, ui: &mut Ui, t: &I18n, c: &mut Config, now: &Now) {
        if let Phase::Waiting(s) = &now.phase {
            ui::notice(ui, P.warn, s.of(t));
        }
        if let Some(k) = [&c.record_key, &c.replay_key].into_iter().find(|k| crate::keys::full_screen(k)) {
            ui::notice(ui, P.warn, &t.tx("O atalho {} também muda a tela cheia dos jogos: a tela pisca e o clipe pode travar. Troque o atalho.", "The shortcut {} also changes the full screen of games: the screen flashes and the clip may freeze. Change the shortcut.").replace("{}", k));
        }
        if now.phase == Phase::Off {
            return;
        }
        if let Some(h) = &now.how {
            if h.gdi {
                ui::notice(ui, P.warn, t.tx("Este monitor só pode ser gravado do jeito antigo do Windows: pesa mais no processador, e jogos em tela cheia exclusiva podem sair pretos. Use o jogo em janela sem bordas.", "This monitor can only be recorded in the old way of Windows: it is heavier on the processor, and games in exclusive full screen may come out black. Use the game in a borderless window."));
            } else {
                if h.less {
                    ui::notice(ui, P.warn, &t.tx("O PC não deu conta do que foi pedido: o vídeo está saindo em {} até você mudar os ajustes ou ligar de novo.", "The PC could not keep up with what was asked: the video is being made in {} until you change the settings or turn it on again.").replace("{}", &format!("{}x{}, {} fps", h.size.0, h.size.1, h.fps)));
                } else if h.slow {
                    ui::notice(ui, P.warn, t.tx("O PC não deu conta de gravar assim, e o vídeo parou por alguns segundos. Um vídeo menor resolve.", "The PC could not keep up with this, and the video stopped for some seconds. A smaller video solves it."));
                }
                if h.on_card && !h.whole {
                    ui::help(ui, t.tx("A placa de vídeo faz o vídeo, mas aqui as imagens passam pela memória do PC: pesa um pouco mais nos jogos.", "The graphics card makes the video, but here the pictures go through the memory of the PC: it is a little heavier on games."));
                }
                if !h.on_card {
                    ui::notice(ui, P.warn, t.tx("A placa de vídeo não ajuda a gravar neste PC: o processador faz tudo e os jogos podem ficar mais lentos. Em 720p e 30 fps pesa muito menos.", "The graphics card does not help to record on this PC: the processor does it all and games may get slower. 720p and 30 fps are much lighter."));
                }
                // in the middle of a recording it would begin another file
                if (h.slow || !h.on_card) && (c.lines, c.fps) != (720, 30) && !now.recording && ui::act(ui, "Gauge", t.tx("Gravar em 720p e 30 fps", "Record in 720p and 30 fps"), true).clicked() {
                    (c.lines, c.fps) = (720, 30);
                }
            }
            if h.hdr {
                ui::notice(ui, P.warn, t.tx("O HDR está ligado nesta tela: as cores do vídeo podem sair lavadas. Para cores certas, desligue o HDR nas configurações de tela do Windows.", "HDR is on for this screen: the colours of the video may look washed out. For the right colours, turn HDR off in the display settings of Windows."));
            }
        }
        if c.sound && now.ears[0] == sound::NO_DEVICE {
            ui::notice(ui, P.warn, t.tx("Nenhuma saída de som ligada: o vídeo fica em silêncio até uma aparecer.", "No sound output is connected: the video is silent until one appears."));
        }
        if c.mic > 0 && now.ears[1] >= sound::NO_DEVICE {
            let refused = now.ears[1] == sound::REFUSED;
            ui::notice(ui, P.warn, if refused { t.tx("O Windows não deixa os programas usarem o microfone.", "Windows does not let programs use the microphone.") } else { t.tx("Nenhum microfone ligado: o vídeo segue sem ele até um aparecer.", "No microphone is connected: the video goes on without it until one appears.") });
            if refused && ui::small(ui, t.tx("Abrir a permissão do microfone", "Open the microphone permission")).clicked() {
                sys::open_settings("ms-settings:privacy-microphone");
            }
        }
    }

    fn settings(&mut self, ui: &mut Ui, t: &I18n, c: &mut Config, now: &Now) {
        if let Some(d) = self.folder.poll() {
            c.folder = d;
        }
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| if ui::icon_button(ui, "X", t.tx("Fechar os ajustes", "Close the settings")).clicked() {
                    self.options = false;
                });
                ui::section(ui, t.tx("Ajustes da gravação", "Recording settings"));
            });
            if now.recording {
                ui::help(ui, t.tx("Vídeo e som não mudam no meio de uma gravação.", "Video and sound do not change in the middle of a recording."));
            }
            ui.spacing_mut().item_spacing.y = 12.0;
            ui.add_enabled_ui(!now.recording, |ui| {
                let all = self.screens.clone().unwrap_or_default();
                let mut l = vec![(String::new(), t.tx("O principal", "The main one").to_string())];
                l.extend(all.iter().enumerate().map(|(n, s)| (s.key.clone(), format!("{}. {}  {}x{}", n + 1, s.name, s.size().0, s.size().1))));
                if !l.iter().any(|x| x.0 == c.monitor) {
                    l.push((c.monitor.clone(), t.tx("Desligado agora", "Not connected now").into()));
                }
                ui::setting(ui, "Monitor", "Monitor", t.tx("Tudo que aparece nele é gravado, também mensagens e avisos.", "Everything that shows on it is recorded, messages and notices too."), |ui| list(ui, "clips-monitor", &mut c.monitor, &l));
                let size = capture::choose(&all, &c.monitor).map(Target::size);
                ui::setting(ui, "Film", t.tx("Quadros por segundo", "Frames per second"), t.tx("120 só vale a pena com um monitor de 120 Hz ou mais.", "120 is only worth it with a monitor of 120 Hz or more."), |ui| options(ui, &mut c.fps, &FPS.map(|f| (f, match f { 30 => "30", 60 => "60", _ => "120" }))));
                ui::setting(ui, "Expand", t.tx("Tamanho do vídeo", "Size of the video"), t.tx("O da tela é o mais nítido. Um vídeo menor ocupa menos espaço.", "The size of the screen is the sharpest. A smaller video takes less space."), |ui| options(ui, &mut c.lines, &LINES.map(|l| (l, match l { 0 => t.tx("Da tela", "Screen"), 1080 => "1080p", _ => "720p" }))));
                let most = size.map(|(w, h)| {
                    let l = capture::height(w, h, c.lines).unwrap_or(h);
                    ff::rate(w * l / h, l, c.fps, c.quality) as f64 / 8.0 * 60.0
                });
                let help = most.map_or(String::new(), |b| format!("{} {} {}", t.tx("No máximo", "At most"), t.bytes(b), t.tx("por minuto. Cenas paradas ocupam bem menos.", "a minute. Still scenes take much less.")));
                ui::setting(ui, "Gauge", t.tx("Qualidade", "Quality"), &help, |ui| options(ui, &mut c.quality, &[(0, t.tx("Leve", "Light")), (1, t.tx("Boa", "Good")), (2, t.tx("Máxima", "Best"))]));
                ui::setting(ui, "Volume", t.tx("Som do PC", "Sound of the PC"), t.tx("Tudo que sai no fone ou na caixa: jogo, música e chamada.", "Everything on the headphones or speakers: game, music and calls."), |ui| ui::switch(ui, &mut c.sound, t.tx("Som do PC", "Sound of the PC")));
                ui::setting(ui, "Mic", t.tx("Microfone", "Microphone"), match c.mic {
                    2 => t.tx("Numa segunda faixa: bom para editar, mas quase todo player toca só a primeira.", "On a second track: good for editing, but most players only play the first one."),
                    1 => t.tx("Sua voz junto com o som do PC. Fica aberto enquanto algo é gravado.", "Your voice with the sound of the PC. It is open while something is recorded."),
                    _ => t.tx("Fechado: sua voz não é gravada.", "Closed: your voice is not recorded."),
                }, |ui| options(ui, &mut c.mic, &[(0, t.tx("Não", "No")), (1, t.tx("Junto", "Together")), (2, t.tx("Faixa separada", "Separate track"))]));
            });
            ui::setting(ui, "Headphones", t.tx("Som de aviso", "Sound cue"), t.tx("Um toque curto ao começar, parar e salvar. Ele também pode entrar no vídeo.", "A short sound when it starts, stops and saves. It may get in the video too."), |ui| ui::switch(ui, &mut c.cue, t.tx("Som de aviso", "Sound cue")));
            ui::setting(ui, "FolderOpen", t.tx("Pasta dos clipes", "Folder of the clips"), &c.folder.display().to_string(), |ui| if ui::act(ui, "FolderOpen", t.tx("Escolher", "Choose"), !self.folder.running()).clicked() {
                self.folder.open(ui.ctx(), |d| d.pick_folder());
            });
        });
    }

    fn doing(&self, ui: &mut Ui, t: &I18n, all: &[Doing]) {
        for d in all {
            ui::card(ui, |ui| ui.horizontal(|ui| {
                ui::at_right(ui, |ui| {
                    if d.asked && ui::small(ui, t.tx("Cancelar", "Cancel")).clicked() {
                        d.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                    if d.done > 0.0 {
                        ui.label(RichText::new(format!("{:.0}%", d.done * 100.0)).font(theme::mono(12.0)).color(P.soft));
                        ui::bar(ui, d.done, P.corona, 140.0);
                    } else {
                        ui::spinner(ui);
                    }
                });
                ui::lines(ui, t.tx("Preparando o vídeo", "Getting the video ready"), &d.name);
            }));
        }
    }

    fn clips(&mut self, ui: &mut Ui, t: &I18n, e: &Arc<Engine>, c: &Config, all: Option<&[Clip]>) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui::section(ui, t.tx("Seus clipes", "Your clips"));
            if let Some(l) = all.filter(|l| !l.is_empty()) {
                ui.label(RichText::new(format!("{} {}, {}", l.len(), if l.len() == 1 { t.tx("vídeo", "video") } else { t.tx("vídeos", "videos") }, t.bytes(l.iter().map(|c| c.size as f64).sum()))).size(12.5).color(P.muted));
            }
        });
        let Some(all) = all else {
            ui::grid(ui, 210.0, 4, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), 170.0)));
            return;
        };
        if all.is_empty() {
            return ui::card(ui, |ui| ui::empty(ui, "Film", t.tx("Nenhum clipe ainda", "No clips yet"), t.tx("O que você gravar aparece aqui, com o nome do jogo que estava na frente. Nada sai do seu PC.", "What you record shows up here, with the name of the game that was in front. Nothing leaves your PC."), |ui| if c.watch && !c.record_key.is_empty() {
                ui::keys(ui, &c.record_key);
            }));
        }
        if let Some(r) = self.see.poll()
            && let Some(k) = self.seeing.take()
        {
            let v = r.ok().flatten().map(|(s, i)| (s, i.map(|i| ui.ctx().load_texture("clip", i, Default::default()))));
            self.seen.insert(k, v);
        }
        let shown = all.len().min(self.many.max(MANY));
        let mut what = None;
        ui::grid(ui, 210.0, shown, |ui, n| {
            let c = &all[n];
            let wide = ui.available_width();
            let (r, resp) = ui.allocate_exact_size(vec2(wide, (wide * 9.0 / 16.0).round() + 54.0), Sense::click());
            let name = c.name();
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {name}", t.tx("Assistir", "Watch"))));
            if !ui.is_rect_visible(r) {
                return;
            }
            let hot = ui::surface(ui, r, &resp, ui::here(ui.ctx()).tint, false);
            let (at, foot) = r.shrink(5.0).split_top_bottom_at_y(r.bottom() - 49.0);
            let key = (c.file.clone(), c.size);
            let seen = self.seen.get(&key);
            match seen {
                Some(Some((_, Some(i)))) => _ = egui::Image::new(i).corner_radius(6).paint_at(ui, at),
                _ => {
                    ui.painter().rect_filled(at, 6.0, P.raised);
                    ui::icon_at(ui, "Film", at.center(), 34.0, P.muted);
                }
            }
            if let Some(Some((s, _))) = seen {
                let g = ui::text_in(ui, &time(s.round() as u64), theme::mono(11.5), P.strong, 90.0, 1);
                let b = Rect::from_min_size(at.max - g.size() - vec2(14.0, 9.0), g.size() + vec2(10.0, 5.0));
                ui.painter().rect_filled(b, 5.0, Color32::from_black_alpha(190));
                ui.painter().galley(b.min + vec2(5.0, 2.5), g, P.strong);
            }
            if hot > 0.01 {
                ui.painter().circle_filled(at.center(), 21.0, Color32::from_black_alpha((170.0 * hot) as u8));
                ui::icon_at(ui, "PlayFill", at.center() + vec2(1.0, 0.0), 19.0, P.strong.gamma_multiply(hot));
            }
            if seen.is_none() && !self.see.running() {
                if self.seen.len() >= 300 {
                    self.seen.clear();
                }
                let f = c.file.clone();
                self.seeing = Some(key);
                self.see.start(ui.ctx(), move || {
                    // a little after the beginning, which is often black
                    let (i, p) = [1.0, 0.0].into_iter().filter_map(|at| ff::look(&f, at, 480).ok()).find(|r| r.1.is_some())?;
                    Some((i.seconds, p.map(|p| ColorImage::from_rgba_unmultiplied([p.width() as usize, p.height() as usize], &p))))
                });
            }
            ui.scope_builder(UiBuilder::new().max_rect(foot.shrink2(vec2(5.0, 3.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
                ui::at_right(ui, |ui| {
                    let b = ui::icon_button(ui, "MoreVertical", &format!("{}: {name}", t.tx("Mais ações", "More actions")));
                    egui::Popup::menu(&b).show(|ui| if let Some(d) = menu(ui, t) {
                        what = Some((n, d));
                    });
                });
                ui.vertical(|ui| {
                    ui.add_space(3.0);
                    ui::lines(ui, game(&name), &format!("{}, {}", moment(t, c.at), t.bytes(c.size as f64)));
                });
            });
            let resp = resp.on_hover_text(&name);
            if resp.clicked() {
                what = Some((n, Do::Play));
            }
            resp.context_menu(|ui| if let Some(d) = menu(ui, t) {
                what = Some((n, d));
            });
        });
        if shown < all.len() {
            ui::middle(ui, |ui| if ui::more(ui, &format!("{} ({})", t.tx("Mostrar mais", "Show more"), all.len() - shown)).clicked() {
                self.many = shown + MANY;
            });
        }
        let Some((n, what)) = what else { return };
        let c = all[n].clone();
        match what {
            Do::Play => _ = sys::open_path(&c.file),
            Do::Folder => sys::show_in_folder(&c.file),
            Do::Cut => self.cut = Some(Cut::new(ui.ctx(), c)),
            Do::Rename => self.name = Some((c.file.clone(), c.name(), None)),
            Do::Remove => self.remove = Some(c),
            // it waits there for a click on send
            Do::Send => self.send = Some(c.file),
            Do::Copy => {
                let e = e.clone();
                std::thread::spawn(move || e.tell(files::copy(&c.file).map(|()| say!("Copiado. Cole no Discord ou numa pasta com Ctrl+V.", "Copied. Paste it in Discord or in a folder with Ctrl+V."))));
            }
        }
    }

    fn questions(&mut self, ui: &Ui, t: &I18n, e: &Arc<Engine>) {
        if let Some(c) = &mut self.cut && c.show(ui.ctx(), t, e) {
            self.cut = None;
        }
        if let Some((file, name, bad)) = &mut self.name {
            let mut new = None;
            let m = ui::modal(ui.ctx(), egui::Id::unique("clips-name")).show(ui.ctx(), |ui| {
                ui.set_width(420.0);
                ui::section(ui, t.tx("Renomear o clipe", "Rename the clip"));
                let r = ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY).margin(vec2(10.0, 8.0)));
                r.widget_info(|| WidgetInfo::labeled(Role::TextInput, true, t.tx("Nome do clipe", "Name of the clip")));
                if ui.memory(|m| m.focused().is_none()) {
                    r.request_focus();
                }
                if let Some(b) = bad {
                    ui::notice(ui, P.bad, b.of(t));
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui::primary(ui, t.tx("Renomear", "Rename"), !name.trim().is_empty()).clicked() || enter {
                        new = Some(files::rename(file, name));
                    }
                    ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked()
                }).inner
            });
            match new {
                Some(Ok(_)) => {
                    self.name = None;
                    self.again(ui.ctx(), e);
                }
                Some(Err(x)) => *bad = Some(x),
                None if m.inner || m.should_close() => self.name = None,
                None => {}
            }
        }
        if let Some(c) = &self.remove
            && let Some(yes) = ui::confirm(ui.ctx(), t, "clips-remove", t.tx("Mandar para a Lixeira?", "Send to the Recycle Bin?"), &format!("{}\n{}", c.name(), t.tx("Dá para trazer de volta pela Lixeira do Windows.", "It can be brought back from the Recycle Bin of Windows.")), t.tx("Mandar para a Lixeira", "Send to the Recycle Bin"))
        {
            let (e, f) = (e.clone(), c.file.clone());
            self.remove = None;
            if yes {
                std::thread::spawn(move || {
                    let r = files::recycle(&f);
                    e.look();
                    if let Err(m) = r {
                        e.tell(Err(m));
                    }
                });
            }
        }
    }
    fn again(&mut self, ctx: &egui::Context, e: &Arc<Engine>) {
        let e = e.clone();
        self.read.start(ctx, move || e.look());
        self.find.start(ctx, capture::targets);
    }
}
fn menu(ui: &mut Ui, t: &I18n) -> Option<Do> {
    ui.spacing_mut().item_spacing.y = 2.0;
    let mut d = None;
    for (icon, text, what) in [("PlayFill", t.tx("Assistir", "Watch"), Do::Play), ("Scissors", t.tx("Cortar ou diminuir", "Cut or make smaller"), Do::Cut), ("Copy", t.tx("Copiar o arquivo", "Copy the file"), Do::Copy), ("UploadCloud", t.tx("Enviar por link", "Send as a link"), Do::Send), ("FolderOpen", t.tx("Mostrar na pasta", "Show in folder"), Do::Folder), ("Edit3", t.tx("Renomear", "Rename"), Do::Rename), ("Trash2", t.tx("Mandar para a Lixeira", "Send to the Recycle Bin"), Do::Remove)] {
        if item(ui, icon, text) {
            d = Some(what);
        }
    }
    d
}

/// The seconds that are kept as a piece of film: it fills from the right, where now is.
fn film(ui: &mut Ui, t: &I18n, kept: f64, seconds: u32, live: bool) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let text = if kept > 0.0 { format!("{} / {}", time(kept as u64), time(u64::from(seconds))) } else { time(u64::from(seconds)) };
    resp.widget_info(|| WidgetInfo::labeled(Role::ProgressIndicator, true, format!("{}: {text}", t.tx("Guardado", "Kept"))));
    if !ui.is_rect_visible(r) {
        return;
    }
    let tint = ui::here(ui.ctx()).tint;
    let p = ui.painter();
    p.rect(r, 6.0, P.bg, Stroke::new(1.0, P.line), StrokeKind::Inside);
    let n = 15;
    let inner = r.shrink2(vec2(5.0, 8.0));
    let step = inner.width() / n as f32;
    let full = motion::to(ui.ctx(), resp.id.with("kept"), (kept / f64::from(seconds)) as f32, motion::SLOW) * n as f32;
    for k in 0..n {
        // the last one is the newest
        let v = (full - (n - 1 - k) as f32).clamp(0.0, 1.0);
        let c = Rect::from_min_size(pos2(inner.left() + step * k as f32 + 1.5, inner.top()), vec2(step - 3.0, inner.height()));
        p.rect_filled(c, 2.0, P.raised);
        if v > 0.0 {
            p.rect_filled(c.with_min_x(c.right() - c.width() * v), 2.0, if live { tint.gamma_multiply(0.75) } else { P.faint });
        }
        for y in [r.top() + 4.0, r.bottom() - 4.0] {
            p.rect_filled(Rect::from_center_size(pos2(c.center().x, y), vec2(4.0, 2.0)), 1.0, P.line_strong);
        }
    }
    let g = ui::text_in(ui, &text, FontId::new(11.5, theme::mono(11.5).family), P.strong, 140.0, 1);
    let b = Rect::from_center_size(r.center(), g.size() + vec2(14.0, 5.0));
    p.rect_filled(b, 5.0, P.bg);
    p.galley(b.center() - g.size() / 2.0, g, P.strong);
}

impl dh_core::Page for Page {
    /// What was on goes on with any page open.
    fn start(&mut self, ctx: &egui::Context) {
        self.open(ctx, true);
    }
    fn open_tab(&mut self, _tab: &str) {
        if let Some(Ok(e)) = self.load.poll() {
            self.e = Some(e);
        }
        #[cfg(debug_assertions)]
        {
            self.demo = (!_tab.is_empty()).then(|| _tab.into());
        }
    }
    fn show(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let t = cx.t;
        match self.load.poll() {
            Some(Ok(e)) => self.e = Some(e),
            _ if self.e.is_none() && !self.load.running() => self.open(ui.ctx(), false),
            _ => {}
        }
        let Some(e) = self.e.clone() else {
            ui::head(ui, t, |_| {});
            ui::grid(ui, 380.0, 2, |ui, _| _ = ui::skeleton(ui, vec2(ui.available_width(), 220.0)));
            return;
        };
        #[cfg(debug_assertions)]
        if let Some(d) = self.demo.take() {
            self.pretend(ui.ctx(), &e, &d);
        }
        if !std::mem::replace(&mut self.looked, true) {
            self.again(ui.ctx(), &e);
        }
        if let Some(Ok(s)) = self.find.poll() {
            self.screens = Some(s);
        }
        let _ = self.read.poll();
        let (mut c, now, doing, msg, clips) = {
            let mut s = lock(&e.s);
            // good news goes away by itself; what went wrong stays until the next thing
            if let Some((at, Ok(_))) = &s.msg {
                let age = at.elapsed();
                if age > NEWS { s.msg = None } else { ui.ctx().request_repaint_after(NEWS - age + Duration::from_millis(20)) }
            }
            (s.c.clone(), Now { rec: s.rec.clone(), recording: s.recording(), phase: s.phase.clone(), kept: s.kept, how: s.how.clone(), ears: s.ears }, s.doing.clone(), s.msg.clone(), s.clips.clone())
        };
        if now.phase != Phase::Off {
            // the clock of a recording, and the seconds kept until they are all there
            let full = !now.recording && now.kept >= f64::from(c.seconds);
            ui.ctx().request_repaint_after(Duration::from_millis(if full { 5000 } else { 500 }));
        }
        let before = c.clone();
        ui::head(ui, t, |ui| {
            if ui::again(ui, t, self.read.running() || self.find.running()) {
                self.again(ui.ctx(), &e);
            }
            if ui::act(ui, "SlidersHorizontal", t.tx("Ajustes", "Settings"), true).clicked() {
                self.options = !self.options;
            }
            if ui::act(ui, "FolderOpen", t.tx("Abrir a pasta", "Open the folder"), true).clicked() {
                sys::open_folder(&c.folder);
            }
        });
        match &msg {
            Some((_, Ok(m))) => ui::notice(ui, P.ok, m.of(t)),
            Some((_, Err(m))) => ui::notice(ui, P.bad, m.of(t)),
            None => {}
        }
        self.notes(ui, t, &mut c, &now);
        if self.options {
            self.settings(ui, t, &mut c, &now);
        }
        ui::grid(ui, 400.0, 2, |ui, n| if n == 0 { self.record(ui, t, &e, &mut c, &now) } else { self.replay(ui, t, &e, &mut c, &now) });
        if self.keys.on() {
            lock(&e.s).quiet = Some(Instant::now() + Duration::from_millis(500));
        }
        self.doing(ui, t, &doing);
        self.clips(ui, t, &e, &c, clips.as_deref());
        if let Some(f) = self.send.take() {
            dh_core::nav::go_to(cx, "share", &format!("file:{}", f.display()));
        }
        self.questions(ui, t, &e);
        if c != before {
            e.set(c);
        }
    }
    fn hidden(&mut self, _cx: &mut Cx) {
        (self.looked, self.keys) = (false, Recorder::default());
    }
    fn badge(&self, t: &I18n) -> Option<(String, Color32)> {
        let s = self.e.as_ref()?.s.try_lock().ok()?;
        if s.recording() {
            let at = s.rec.as_ref().map_or(String::new(), |r| format!(" {}", time(r.since.elapsed().as_secs())));
            return Some((format!("{}{at}", t.tx("Gravando", "Recording")), P.bad));
        }
        s.c.replay.then(|| (format!("{} {}", t.tx("Últimos", "Last"), long(t, s.c.seconds)), P.ok))
    }
    fn background(&self, t: &I18n) -> Option<Background> {
        let s = lock(&self.e.as_ref()?.s);
        let key = if s.c.replay_key.is_empty() { t.tx("salvos pela página", "saved from the page").into() } else { format!("{} {}", t.tx("salvos com", "saved with"), s.c.replay_key) };
        Some(Background { on: s.c.replay, line: format!("{} {}, {key}", t.tx("Grava a tela e guarda os últimos", "Records the screen and keeps the last"), long(t, s.c.seconds)) })
    }
    fn set_background(&mut self, on: bool, _: &egui::Context) {
        let Some(e) = &self.e else { return };
        let c = Config { replay: on, ..lock(&e.s).c.clone() };
        e.set(c);
    }
    fn choose(&mut self, on: bool, _: &I18n, ctx: &egui::Context) -> bool {
        // nobody else polls it while the page was never shown
        if let Some(Ok(e)) = self.load.poll() {
            self.e = Some(e);
        }
        let Some(e) = &self.e else { return false };
        if lock(&e.s).c.replay != on {
            self.set_background(on, ctx);
        }
        true
    }
    /// Ends the file that is being written as it should.
    fn close(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        let e = self.e.clone()?;
        Some(Box::new(move || e.close()))
    }
}

/// The states of the page for its pictures: nothing is recorded. `rec|D:\folder`
#[cfg(debug_assertions)]
impl Page {
    fn pretend(&mut self, ctx: &egui::Context, e: &Arc<Engine>, what: &str) {
        let (what, folder) = what.split_once('|').unwrap_or((what, ""));
        let mut s = lock(&e.s);
        if !folder.is_empty() {
            s.c.folder = folder.into();
        }
        let how = How { label: "NVENC", on_card: true, whole: true, slow: false, less: false, gdi: false, hdr: false, size: (2560, 1440), fps: 60 };
        match what {
            "rec" => (s.rec, s.phase, s.how) = (Some(Rec { since: Instant::now() - Duration::from_secs(83), bytes: 187 << 20, ending: false }), Phase::On, Some(how)),
            "replay" => (s.c.replay, s.kept, s.phase, s.how, s.msg) = (true, 21.0, Phase::On, Some(how), Some((Instant::now(), Ok(say!("Salvo: {}", "Saved: {}", "Hollow Knight 2026-12-26 18-49-03"))))),
            "wait" => {
                (s.c.replay, s.kept, s.c.mic, s.ears) = (true, 12.0, 1, [sound::NO_DEVICE, sound::REFUSED]);
                (s.phase, s.how) = (Phase::Waiting(say!("O Windows está pedindo permissão ou o PC está bloqueado. A gravação continua sozinha depois.", "Windows is asking for permission or the PC is locked. The recording goes on by itself afterwards.")), Some(How { gdi: true, hdr: true, ..how }));
            }
            "slow" => (s.c.replay, s.kept, s.phase, s.how) = (true, 9.0, Phase::On, Some(How { whole: false, slow: true, ..how })),
            "less" => (s.c.replay, s.kept, s.phase, s.how) = (true, 9.0, Phase::On, Some(How { slow: true, less: true, fps: 30, ..how })),
            "end" => (s.rec, s.phase, s.how) = (Some(Rec { since: Instant::now() - Duration::from_secs(83), bytes: 187 << 20, ending: true }), Phase::On, Some(how)),
            "settings" => self.options = true,
            "cut" => {
                let l = files::list(&s.c.folder);
                self.cut = l.into_iter().next().map(|c| Cut::new(ctx, c));
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::Page as _;

    #[test]
    fn the_name_of_the_game() {
        for (a, b) in [("Hollow Knight 2026-12-26 18-49-03", "Hollow Knight"), ("Ação 2026-12-26 18-49-03 corte", "Ação 2026-12-26 18-49-03 corte"), ("é2026-12-26 18-49-03", "é2026-12-26 18-49-03"), ("ação", "ação"), (" 2026-12-26 18-49-03", " 2026-12-26 18-49-03")] {
            assert_eq!(game(a), b);
        }
    }
    /// Every state of the page is drawn in both languages, every control has a name, and nothing is recorded.
    #[test]
    fn it_draws_and_controls_have_names() {
        use egui_kittest::{Harness, kittest::NodeT};
        let sensors = dh_core::sensors::Sensors::start(|| {});
        let mut bad = vec![];
        for lang in [Lang::Pt, Lang::En] {
            for state in ["", "rec", "end", "replay", "wait", "slow", "less", "settings"] {
                let e = Engine::with(Config { folder: std::env::temp_dir().join("dh-clips-none"), ..Default::default() }, true, std::env::temp_dir(), None, || {});
                let mut p = Page { e: Some(e.clone()), ..Default::default() };
                p.open_tab(state);
                let (t, sensors) = (I18n::new(lang), sensors.clone());
                let mut h = Harness::builder().with_size(egui::vec2(1000.0, 1200.0)).build_ui_state(
                    move |ui, (p, ready): &mut (Page, bool)| {
                        if !std::mem::replace(ready, true) {
                            egui_extras::install_image_loaders(ui.ctx());
                            theme::install(ui.ctx());
                            return;
                        }
                        p.show(ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None });
                    },
                    (p, false),
                );
                for _ in 0..12 {
                    h.step();
                    std::thread::sleep(Duration::from_millis(10));
                }
                let mut names = String::new();
                for n in h.root().children_recursive() {
                    let n = n.accesskit_node();
                    use egui::accesskit::Role::*;
                    names += &format!("{} ", n.label().unwrap_or_default());
                    if matches!(n.role(), Button | CheckBox | ComboBox | Switch | TextInput | Slider | RadioButton) && n.label().is_none_or(|l| l.is_empty()) {
                        bad.push(format!("{state}: {:?} {:?}", n.role(), n.value()));
                    }
                }
                let t = I18n::new(lang);
                let want = if state == "rec" { t.tx("Parar e salvar", "Stop and save") } else { t.tx("Gravar agora", "Record now") };
                assert!(names.contains(want), "{state}: {names}");
                let badge = h.state().0.badge(&t).map(|b| b.0);
                assert_eq!(badge.as_deref(), match state { "rec" | "end" => Some(t.tx("Gravando 01:23", "Recording 01:23")), "replay" | "wait" | "slow" | "less" => Some(t.tx("Últimos 30 s", "Last 30 s")), _ => None });
                let b = h.state().0.background(&t).unwrap();
                assert!(b.on == matches!(state, "replay" | "wait" | "slow" | "less") && b.line.ends_with("Ctrl+Shift+F8"), "{}", b.line);
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }

    #[test]
    fn a_choice_made_before_the_file_was_read_is_kept() {
        assert!(settings::testing());
        let (ctx, t) = (egui::Context::default(), I18n::new(Lang::En));
        let mut p = Page::default();
        assert!(!p.choose(true, &t, &ctx) && p.background(&t).is_none());
        let e = Engine::with(Config::default(), false, std::env::temp_dir(), None, || {});
        e.close(); // closing: nothing is recorded, and what is chosen is still written
        let read = e.clone();
        p.load.start(&ctx, move || read);
        assert!((0..2000).any(|_| p.choose(true, &t, &ctx) || { std::thread::sleep(Duration::from_millis(5)); false }));
        assert!(p.background(&t).unwrap().on);
        settings::flush();
        let file = settings::data_dir().join("clips.json");
        assert!(std::fs::read_to_string(&file).unwrap().contains(r#""replay": true"#));
        std::fs::remove_file(file).unwrap();
    }
}
