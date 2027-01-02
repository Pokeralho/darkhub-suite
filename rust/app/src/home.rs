//! The home page and the page of each section.
use crate::{app::Pages, shell};
use dh_core::i18n::I18n;
use dh_core::nav::Note;
use dh_core::sensors::{Snapshot, State};
use dh_core::theme::{self, P};
use dh_core::{Cx, eclipse, motion, nav, parts, ui};
use eframe::egui::{self, Align, Color32, FontId, Id, Pos2, Rect, Role, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2};
use std::path::PathBuf;

/// The big eye of the home page: the pupil says the value, the bead goes round it from the top, and what is around is the engraving
/// of an iris. Past `alarm` it wakes up red. `card` is where it may paint; it fades before the edges.
fn eye(ui: &Ui, id: Id, card: Rect, c: Pos2, value: Option<f32>, alarm: f32, label: &str, detail: &str) -> egui::Response {
    const PUPIL: f32 = 66.0;
    let resp = ui.interact(Rect::from_center_size(c, Vec2::splat(PUPIL * 2.4)), id, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{label}: {}", value.map_or("--".into(), |v| format!("{v:.0}%")))));
    let ctx = ui.ctx();
    let hot = motion::on(ctx, id.with("hot"), resp.hovered() || resp.has_focus(), motion::BASE);
    let goal = value.unwrap_or(0.0).clamp(0.0, 100.0);
    // the first time it opens from nothing to the value; memory wobbles all the time and must not keep the graphics card drawing
    let open = motion::grow(ctx, id.with("arrive"), motion::SLOW);
    let turn = ui::calm(ui, id.with("turn"), goal / 100.0) * open;
    let woke = motion::on(ctx, id.with("woke"), value.is_some_and(|v| v >= alarm), motion::SLOW);
    let edge = |v: f32| (v / 34.0).clamp(0.0, 1.0);
    let light = |q: Pos2| ((q.x - card.left() - card.width() * 0.30) / (card.width() * 0.42)).clamp(0.0, 1.0).powi(2) * edge(card.right() - q.x) * edge(q.y - card.top()) * edge(card.bottom() - q.y);
    let p = eclipse::eye(ui, card, c, &eclipse::Eye { pupil: PUPIL, turn, open, woke, alive: 0.0 }, light);
    for (y, text, font, color) in [(-27.0, label.to_string(), FontId::proportional(11.0), P.soft.lerp_to_gamma(P.corona, hot)), (-1.0, value.map_or("--".into(), |v| format!("{v:.0}%")), theme::display(34.0), P.strong), (25.0, detail.to_string(), theme::mono(10.0), P.soft)] {
        p.text(c + vec2(0.0, y), egui::Align2::CENTER_CENTER, text, font, color);
    }
    resp
}

/// What asks for the user: posted by the areas, on the tile of a tool, or a drive that is nearly full.
pub fn notes(s: &Snapshot, t: &I18n, pages: &Pages) -> Vec<Note> {
    let mut l = nav::notes();
    for v in s.volumes.iter().filter(|v| v.room() >= State::Attention) {
        let (name, free) = (v.letter(), t.bytes(v.free as f64));
        l.push(Note { id: "disk-full", icon: "HardDrive", text: [format!("O disco {name} está quase cheio: restam {free}"), format!("Drive {name} is nearly full: {free} left")], page: "spacesniffer", tab: name.into(), bad: v.room() == State::Failing });
    }
    for i in nav::SECTIONS.iter().flat_map(|s| s.items) {
        if let Some((text, c)) = pages.get(i.id).and_then(|p| p.badge(t)).filter(|b| b.1 == P.warn || b.1 == P.bad)
            && !l.iter().any(|n| n.page == i.id)
        {
            let text = format!("{}: {text}", nav::name(t, i.id));
            l.push(Note { id: i.id, icon: i.icon, text: [text.clone(), text], page: i.id, tab: String::new(), bad: c == P.bad });
        }
    }
    l.sort_by_key(|n| !n.bad);
    l
}

/// A card for each one; a click goes where it is solved. Of many, the first ones, and the others behind a click.
fn asks(ui: &mut Ui, cx: &mut Cx, notes: &[Note]) {
    let key = Id::unique("dh-asks-all").with(notes.len());
    let all = notes.len() <= 4 || ui.data(|d| d.get_temp(key)) == Some(true);
    for n in &notes[..if all { notes.len() } else { 3 }] {
        let c = if n.bad { P.bad } else { P.warn };
        let text = n.text(cx.t);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
        let hot = ui::surface(ui, r, &resp, c, false);
        let g = Rect::from_center_size(pos2(r.left() + 30.0, r.center().y), Vec2::splat(30.0));
        ui::glyph_at(ui, n.icon, c, g, hot);
        let words = ui::text_in(ui, text, theme::medium(13.0), P.text, r.right() - g.right() - 44.0, 1);
        let cut = words.elided;
        ui.painter().galley(pos2(g.right() + 12.0, r.center().y - words.size().y / 2.0), words, P.text);
        ui::chevron(ui, pos2(r.right() - 18.0 + 2.0 * hot, r.center().y), 0.0, P.soft);
        if cut { resp.on_hover_text(text) } else { resp }.clicked().then(|| nav::go_to(cx, n.page, &n.tab));
    }
    if !all && ui::more(ui, &cx.t.tx("Ver os outros {n}", "See the other {n}").replace("{n}", &(notes.len() - 3).to_string())).clicked() {
        ui.data_mut(|d| d.insert_temp(key, true));
    }
}

/// A tool at hand: its icon over its name.
fn quick(ui: &mut Ui, t: &I18n, i: &'static nav::Item, state: Option<Color32>) -> egui::Response {
    let tint = nav::section(i.id).map_or(P.corona, nav::Section::tint);
    let name = nav::name(t, i.id);
    let (r, resp) = ui.allocate_exact_size(vec2(82.0, 82.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
    let hot = motion::on(ui.ctx(), resp.id.with("hot"), resp.hovered() || resp.has_focus(), motion::BASE);
    let down = motion::on(ui.ctx(), resp.id.with("down"), resp.is_pointer_button_down_on(), motion::FAST);
    let g = Rect::from_center_size(pos2(r.center().x, r.top() + 26.0 - 2.0 * hot + down), Vec2::splat(48.0 - 2.0 * down));
    ui::glyph_at(ui, i.icon, tint, g, hot);
    if let Some(c) = state {
        ui.painter().circle_filled(g.right_top() + vec2(-3.0, 3.0), 5.0, P.card);
        ui.painter().circle_filled(g.right_top() + vec2(-3.0, 3.0), 3.5, c);
    }
    let text = ui::text_in(ui, name, theme::medium(11.0), P.soft.lerp_to_gamma(P.strong, hot), r.width() - 2.0, 2);
    for (n, row) in text.rows.iter().enumerate() {
        let x = r.center().x - row.size.x / 2.0;
        let mut one = egui::text::LayoutJob::simple_singleline(row.text(), theme::medium(11.0), P.soft.lerp_to_gamma(P.strong, hot));
        one.wrap.max_width = f32::INFINITY;
        let one = ui.painter().layout_job(one);
        ui.painter().galley(pos2(x, r.top() + 55.0 + n as f32 * 13.0), one, P.soft);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(r, 10.0, Stroke::new(1.0, P.corona), StrokeKind::Inside);
    }
    resp.on_hover_text(nav::about(t, i.id))
}

/// How the PC is, and the tools of this person.
fn hero(ui: &mut Ui, cx: &mut Cx, s: &Snapshot, notes: &[Note], pages: &Pages, tools: &[&'static str]) {
    let t = cx.t;
    let hour = chrono::Timelike::hour(&chrono::Local::now());
    let hello = match hour {
        5..12 => t.tx("Bom dia", "Good morning"),
        12..18 => t.tx("Boa tarde", "Good afternoon"),
        _ => t.tx("Boa noite", "Good evening"),
    };
    let busy = nav::busy();
    // only what was read counts: "all good" would be a promise about things nobody looked at
    let title = match notes {
        _ if !s.ready => t.tx("Seu PC agora", "Your PC now").to_string(),
        [] if !busy.is_empty() => t.tx("Seu PC está ocupado", "Your PC is busy").into(),
        [] => t.tx("Nenhum aviso por enquanto", "No warnings for now").into(),
        [_] => t.tx("Uma coisa pede a sua atenção", "One thing asks for your attention").into(),
        l => t.tx("{n} coisas pedem a sua atenção", "{n} things ask for your attention").replace("{n}", &l.len().to_string()),
    };
    let mut facts: Vec<String> = busy.iter().map(|n| n.text(t).to_string()).collect();
    if s.uptime > 0 {
        let (d, h, m) = (s.uptime / 86400, s.uptime / 3600 % 24, s.uptime / 60 % 60);
        let on = match (d, h) {
            (0, 0) => format!("{m} min"),
            (0, _) => format!("{h} h {m:02} min"),
            _ => format!("{d} d {h} h"),
        };
        facts.push(t.tx("Ligado há {n}", "On for {n}").replace("{n}", &on));
    }
    if let Some(v) = parts::system_drive(s) {
        facts.push(t.tx("{n} livres em {c}", "{n} free on {c}").replace("{n}", &t.bytes(v.free as f64)).replace("{c}", v.letter()));
    }
    if let Some(c) = s.main_gpu().and_then(|g| g.temp) {
        facts.push(t.tx("GPU a {n} °C", "GPU at {n} °C").replace("{n}", &format!("{c:.0}")));
    }
    motion::staged(ui, |ui| {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 224.0), Sense::hover());
        ui.painter().add(ui::plate(r, P.card, P.line));
        let gauge = Rect::from_center_size(pos2(r.right() - 150.0, r.center().y), Vec2::splat(180.0));
        let memory = if s.ram_total == 0 { "--".into() } else { format!("{} / {}", t.bytes(s.ram_used as f64), t.bytes(s.ram_total as f64)) };
        let seen = eye(ui, Id::unique("home-eye"), r.shrink(1.0), gauge.center(), s.ram_pct(), 85.0, t.tx("Memória em uso", "Memory in use"), &memory);
        if seen.on_hover_text(t.tx("Ver o que usa a memória", "See what uses the memory")).clicked() {
            nav::go_to(cx, "monitor", "ram");
        }
        let (x, wide) = (r.left() + 28.0, gauge.left() - 24.0 - r.left() - 28.0);
        for (y, text, font, c) in [(24.0, hello, theme::medium(12.5), P.corona), (42.0, &title, theme::display(28.0), P.strong), (81.0, &facts.join("  ·  "), FontId::proportional(13.0), P.soft)] {
            let g = ui::text_in(ui, text, font, c, wide, 1);
            ui.painter().galley(pos2(x, r.top() + y), g, c);
        }
        let row = Rect::from_min_size(pos2(r.left() + 16.0, r.top() + 122.0), vec2(gauge.left() - r.left() - 30.0, 84.0));
        let mut ui2 = ui.new_child(UiBuilder::new().id_salt("tools").max_rect(row).layout(egui::Layout::left_to_right(Align::Min)));
        ui2.spacing_mut().item_spacing.x = 4.0;
        for i in tools.iter().take((row.width() / 86.0) as usize).filter_map(|id| nav::find(id)) {
            let state = pages.get(i.id).and_then(|p| p.badge(t)).map(|b| b.1).filter(|c| *c != P.muted);
            if quick(&mut ui2, t, i, state).clicked() {
                *cx.go = Some(i.id);
            }
        }
    });
}

/// The parts of the PC, now.
fn live(ui: &mut Ui, cx: &mut Cx, s: &Snapshot) {
    let l = [parts::cpu(cx.t, s), parts::gpu(cx.t, s), parts::drives(cx.t, s), parts::network(cx.t, s)];
    ui::spans(ui, 224.0, 4, &[(1, 92.0); 4], |ui, n| {
        if ui::dial(ui, &l[n].dial()).clicked() {
            nav::go_to(cx, l[n].page, &l[n].tab);
        }
    });
}

#[derive(PartialEq, Debug)]
pub enum Invite {
    Wait,
    Show,
    /// Nothing to ask: it is on already.
    Done,
}
/// `open`: the person is still to be asked about the desktop. `desk`: whether it is on, once its page knows.
pub fn invite(open: bool, desk: Option<bool>) -> Invite {
    match desk.filter(|_| open) {
        Some(false) => Invite::Show,
        Some(true) => Invite::Done,
        None => Invite::Wait,
    }
}

/// The card that asks. True: see the desktop. False: not now.
pub fn invitation(ui: &mut Ui, t: &I18n) -> Option<bool> {
    let mut answer = None;
    ui::card(ui, |ui| {
        ui.horizontal(|ui| {
            ui::glyph(ui, "Palette", nav::section("desk").map_or(P.corona, nav::Section::tint), 38.0);
            ui.add_space(4.0);
            ui::lines(ui, t.tx("A área de trabalho do DarkHub", "The desktop of DarkHub"), t.tx("Barra, dock, widgets e papel de parede no lugar dos do Windows. Nada muda se você não ligar.", "Bar, dock, widgets and wallpaper instead of the ones of Windows. Nothing changes unless you turn it on."));
        });
        ui.horizontal(|ui| {
            if ui::primary(ui, t.tx("Conhecer", "See it"), true).clicked() {
                answer = Some(true);
            }
            if ui::button(ui, t.tx("Agora não", "Not now"), true).clicked() {
                answer = Some(false);
            }
        });
    });
    ui.add_space(8.0);
    answer
}

pub fn show(ui: &mut Ui, cx: &mut Cx, pages: &mut Pages, tools: &[&'static str]) {
    let s = cx.sensors.snapshot();
    let notes = notes(&s, cx.t, pages);
    hero(ui, cx, &s, &notes, pages, tools);
    ui.add_space(4.0);
    if !notes.is_empty() {
        asks(ui, cx, &notes);
        ui.add_space(4.0);
    }
    // on DarkOS, how it is; elsewhere what it is, after what this person came for
    let mut order = ["darkos", nav::host("home"), "library"];
    if !nav::on_darkos() {
        order.rotate_left(1);
    }
    for id in order {
        if let Some(p) = pages.get_mut(id) {
            p.widget(ui, cx);
        }
    }
    ui.add_space(6.0);
    if let Some(p) = pages.get_mut(nav::host("home")) {
        p.show(ui, cx);
    }
}

/// What the tools on the page of "Ferramentas" can do with a file, by its extension.
fn takes(id: &str, ext: &str) -> bool {
    let any = |l: &[&str]| l.contains(&ext);
    let photo = any(&["jpg", "jpeg", "png", "webp", "bmp", "gif", "tif", "tiff", "heic", "avif", "cr2", "nef", "arw", "dng"]);
    let media = any(&["mp3", "wav", "flac", "m4a", "ogg", "opus", "aac", "mp4", "mkv", "mov", "avi", "webm", "wmv"]);
    let paper = any(&["pdf", "docx", "xlsx", "pptx", "odt", "ods", "odp", "doc", "xls", "ppt", "rtf"]);
    let text = any(&["txt", "md", "json", "xml", "csv", "log", "ini", "yml", "yaml", "js", "ts", "py", "rs", "c", "cpp", "h", "cs", "html", "css", "ps1", "bat", "sh"]);
    match id {
        "converter" => photo || media || paper,
        "ocr" => photo || ext == "pdf",
        "metadata" => photo || media || paper,
        "texteditor" => text,
        "summarizer" => any(&["txt", "md", "pdf", "docx"]),
        _ => false,
    }
}

/// A file first, the tool after: the tiles below are the ones that know what to do with it.
fn files(ui: &mut Ui, t: &I18n) -> Vec<PathBuf> {
    let (id, ask) = (Id::unique("dh-carried"), Id::unique("dh-carried-ask"));
    let new: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
    let picked = ui.data_mut(|d| d.get_temp_mut_or_default::<std::sync::Arc<std::sync::Mutex<Vec<PathBuf>>>>(id).clone());
    let mut l = picked.lock().unwrap_or_else(|e| e.into_inner());
    let ask = ui.data_mut(|d| d.get_temp_mut_or_default::<std::sync::Arc<std::sync::Mutex<ui::Ask<Vec<PathBuf>>>>>(ask).clone());
    let mut ask = ask.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(new) = Some(new).filter(|n| !n.is_empty()).or_else(|| ask.poll()) {
        *l = new;
    }
    if l.is_empty() {
        let r = ui::drop_zone(ui, "Wand", t.tx("Solte um arquivo e veja o que dá para fazer com ele", "Drop a file and see what can be done with it"), t.tx("Ou clique para escolher. Nada sai do seu PC.", "Or click to choose one. Nothing leaves your PC."));
        if r.clicked() {
            ask.open(ui.ctx(), |d| d.pick_files());
        }
    } else {
        let name = l[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let more = if l.len() > 1 { t.tx("e mais {n}", "and {n} more").replace("{n}", &(l.len() - 1).to_string()) } else { String::new() };
        let mut close = false;
        ui::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui::at_right(ui, |ui| close = ui::act(ui, "X", t.tx("Trocar", "Change"), true).clicked());
                ui::glyph(ui, "FileText", ui::here(ui.ctx()).tint, 38.0);
                ui.add_space(4.0);
                ui::lines(ui, &format!("{name} {more}"), t.tx("Escolha abaixo o que fazer.", "Choose below what to do."));
            });
        });
        if close {
            l.clear();
        }
    }
    l.clone()
}

/// The tools of a section, each on its tile, with what is happening in them on top.
pub fn section(ui: &mut Ui, cx: &mut Cx, pages: &mut Pages, s: &'static nav::Section) {
    ui::title(ui, s.name(cx.t), s.about(cx.t));
    let mut carried = vec![];
    match s.id {
        "boost" => {
            ui::grid(ui, 300.0, 2, |ui, n| if let Some(p) = pages.get_mut(["optimizer", "maxfps"][n]) {
                p.widget(ui, cx);
            });
            ui.add_space(4.0);
        }
        "gaming" => {
            if let Some(p) = pages.get_mut("library") {
                p.widget(ui, cx);
            }
        }
        "hardware" => {
            let s = cx.sensors.snapshot();
            live(ui, cx, &s);
        }
        "utilities" => carried = files(ui, cx.t),
        _ => {}
    }
    let mine: Vec<Note> = notes(&cx.sensors.snapshot(), cx.t, pages).into_iter().filter(|n| nav::section(n.page).is_some_and(|x| x.id == s.id)).collect();
    asks(ui, cx, &mine);
    ui.add_space(6.0);
    let ext: Vec<String> = carried.iter().map(|f| f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()).collect();
    let fits = |id: &str| ext.is_empty() || ext.iter().any(|e| takes(id, e));
    let mut items: Vec<&nav::Item> = s.items.iter().filter(|i| fits(i.id)).collect();
    if items.is_empty() {
        ui::help(ui, cx.t.tx("Nenhuma ferramenta daqui abre esse tipo de arquivo.", "No tool here opens this kind of file."));
        items = s.items.iter().collect();
    }
    ui::grid(ui, 270.0, items.len(), |ui, n| {
        let i = items[n];
        let state = pages.get(i.id).and_then(|p| p.badge(cx.t));
        if ui::tile(ui, i.icon, s.tint(), nav::name(cx.t, i.id), nav::about(cx.t, i.id), state.as_ref().map(|(s, c)| (s.as_str(), *c))).clicked() {
            *cx.go = Some(i.id);
            if fits(i.id) && !carried.is_empty() {
                shell::drop_again(std::mem::take(&mut carried));
                ui.data_mut(|d| d.remove::<std::sync::Arc<std::sync::Mutex<Vec<PathBuf>>>>(Id::unique("dh-carried")));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;
    use dh_core::sensors::Volume;

    #[test]
    fn a_file_goes_only_to_tools_that_exist_and_take_it() {
        let tools = &nav::SECTIONS.iter().find(|s| s.id == "utilities").unwrap().items;
        let for_ext = |e| tools.iter().filter(|i| takes(i.id, e)).map(|i| i.id).collect::<Vec<_>>();
        assert_eq!((for_ext("jpg"), for_ext("rs"), for_ext("exe")), (vec!["converter", "ocr", "metadata"], vec!["texteditor"], vec![]));
    }

    #[test]
    fn the_desktop_is_only_offered_when_it_is_known_to_be_off() {
        use Invite::{Done, Show, Wait};
        assert_eq!((invite(true, None), invite(true, Some(false)), invite(true, Some(true))), (Wait, Show, Done));
        assert_eq!((invite(false, Some(false)), invite(false, Some(true))), (Wait, Wait));
    }

    #[test]
    fn a_full_drive_asks_for_the_user() {
        let v = |free| Volume { mount: "C:\\".into(), total: 1000, free, ..Default::default() };
        let ask = |free| notes(&Snapshot { volumes: vec![v(free)], ..Default::default() }, &I18n::new(Lang::Pt), &Pages::new()).into_iter().filter(|n| n.id == "disk-full").map(|n| n.bad).collect::<Vec<_>>();
        assert_eq!((ask(500), ask(60), ask(10)), (vec![], vec![false], vec![true]));
    }
}
