//! The lists of what stands on a layer of the editor (toolbar, panels) and the drawing of it all.
use super::*;
use super::super::kit::{Face, Hit, Ink, Kit, Lit, Side, lit};
use desk_model::options::Opt;
use desk_model::sections::ICONS;
use desk_model::shell::{Layout, Surface};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;

/// A piece of what stands on a layer besides the widgets.
pub(super) struct Piece {
    pub(super) at: Box4,
    pub(super) look: Look,
    pub(super) tool: Option<Tool>,
    pub(super) tip: String,
    /// Taken by the hand and dragged: not a button of the mouse.
    pub(super) grab: bool,
    /// Not scrolled away.
    pub(super) seen: bool,
}
pub(super) enum Look {
    /// The ground of the toolbar.
    Strip,
    /// The ground of a panel, and how far it scrolls.
    Panel(f32),
    Words(String, Face, f32, Ink, Side),
    Key { icon: Option<&'static str>, label: String, on: bool, strong: bool },
    Switch(bool),
    Card(&'static str),
    Chip(String),
    /// Where an item may be dropped: surface and group.
    Zone(String, usize),
    Field(String),
    Rule,
}
fn piece(at: Box4, look: Look) -> Piece {
    Piece { at, look, tool: None, tip: String::new(), grab: false, seen: true }
}

/// The names of what stands on a bar, as a person would say them.
fn item_name(what: &str) -> (&'static str, &'static str) {
    match what {
        "launcher" => ("Iniciar", "Start"),
        "mark" => ("DarkHub", "DarkHub"),
        "active-app" => ("Programa ativo", "Active program"),
        "profiles" => ("Conjuntos", "Sets"),
        "tray" => ("Ícones ocultos", "Hidden icons"),
        "media-mini" => ("Música", "Music"),
        "network" => ("Rede", "Network"),
        "volume" => ("Volume", "Volume"),
        "battery" => ("Bateria", "Battery"),
        "clock" => ("Relógio", "Clock"),
        "notifications" => ("Avisos", "Notifications"),
        "pinned" => ("Fixos", "Pinned"),
        "running" => ("Abertos", "Open programs"),
        "separator" => ("Divisória", "Divider"),
        "recycle-bin" => ("Lixeira", "Recycle Bin"),
        _ => ("?", "?"),
    }
}
fn hhmm(m: u16) -> String {
    format!("{:02}:{:02}", (m / 60) % 24, m % 60)
}
/// The inside of a panel, from the top down, in its own width.
struct Body<'a> {
    kit: &'a Kit,
    l: Vec<Piece>,
    w: f32,
    y: f32,
}
impl Body<'_> {
    fn add(&mut self, at: Box4, look: Look) -> &mut Piece {
        self.l.push(piece(at, look));
        let n = self.l.len() - 1;
        &mut self.l[n]
    }
    fn words(&mut self, s: impl Into<String>, f: Face, size: f32, i: Ink) {
        let y = self.y;
        self.add([0.0, y, self.w, y + size + 8.0], Look::Words(s.into(), f, size, i, Side::Start));
        self.y += size + 10.0;
    }
    /// More than one line of it.
    fn note(&mut self, s: &str, i: Ink) {
        let mut line = String::new();
        for word in s.split_whitespace() {
            let next = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if !line.is_empty() && self.kit.wide(&next, Face::Text, 12.0)[0] > self.w {
                self.words(std::mem::replace(&mut line, word.to_string()), Face::Text, 12.0, i);
                self.y -= 4.0;
            } else {
                line = next;
            }
        }
        self.words(line, Face::Text, 12.0, i);
    }
    fn key(&mut self, at: Box4, icon: Option<&'static str>, label: &str, on: bool, tool: Option<Tool>, tip: &str) {
        let p = self.add(at, Look::Key { icon, label: label.into(), on, strong: false });
        (p.tool, p.tip) = (tool, tip.into());
    }
    /// Side by side, going down when the line is full.
    fn flow(&mut self, l: Vec<(Option<&'static str>, String, bool, Option<Tool>, String)>) {
        let mut x = 0.0;
        for (icon, label, on, tool, tip) in l {
            let text = if label.is_empty() { 0.0 } else { self.kit.wide(&label, Face::Medium, 12.5)[0] + if icon.is_some() { 6.0 } else { 0.0 } };
            let w = (text + if icon.is_some() { 16.0 } else { 0.0 } + 18.0).min(self.w).max(30.0);
            if x > 0.0 && x + w > self.w {
                (x, self.y) = (0.0, self.y + 34.0);
            }
            let y = self.y;
            self.key([x, y, x + w, y + 30.0], icon, &label, on, tool, &tip);
            x += w + 4.0;
        }
        self.y += 36.0;
    }
    /// A name at the left, and what changes it at the right.
    fn label(&mut self, s: &str) {
        let y = self.y;
        self.add([0.0, y + 7.0, self.w * 0.5, y + 27.0], Look::Words(s.into(), Face::Text, 12.5, Ink::Text, Side::Start));
    }
    /// `-` value `+` at the right.
    fn turn(&mut self, label: &str, value: &str, back: Tool, on: Tool, icons: [&'static str; 2], tips: [&str; 2]) {
        self.label(label);
        let (y, w) = (self.y, self.w);
        let wide = (w * 0.55 - 60.0).max(40.0);
        self.key([w - wide - 60.0, y + 2.0, w - wide - 32.0, y + 30.0], Some(icons[0]), "", false, Some(back), tips[0]);
        self.add([w - wide - 30.0, y + 8.0, w - 30.0, y + 28.0], Look::Words(value.into(), Face::Medium, 12.0, Ink::Strong, Side::Center));
        self.key([w - 28.0, y + 2.0, w, y + 30.0], Some(icons[1]), "", false, Some(on), tips[1]);
        self.y += ROW;
    }
    fn rule(&mut self) {
        let y = self.y + 2.0;
        self.add([0.0, y, self.w, y + 1.0], Look::Rule);
        self.y += 10.0;
    }
}

impl View {
    // --------------------------------------------------------------- the lists of pieces
    fn toolbar(&self, n: usize) -> Vec<Piece> {
        let (e, room) = (self.e(), self.room_of(n));
        let max = (room[2] - room[0] - 16.0).max(200.0);
        if e.panel == Panel::Leave {
            let w = max.min(440.0);
            let keys = [(Tool::Done, self.tx("Salvar", "Save"), true), (Tool::Discard, self.tx("Sair sem salvar", "Leave without saving"), false), (Tool::Keep, self.tx("Continuar editando", "Keep editing"), false)];
            let wide: Vec<f32> = keys.iter().map(|k| self.kit.wide(k.1, Face::Medium, 12.5)[0] + 24.0).collect();
            let column = wide.iter().sum::<f32>() + 8.0 > w - 24.0;
            let (x, y) = ((room[0] + room[2] - w) / 2.0, room[1] + 8.0);
            let h = if column { 46.0 + 3.0 * 36.0 } else { 88.0 };
            let mut l = vec![piece([x, y, x + w, y + h], Look::Strip), piece([x + 12.0, y + 12.0, x + w - 12.0, y + 34.0], Look::Words(self.tx("Sair sem salvar?", "Leave without saving?").into(), Face::Strong, 14.0, Ink::Strong, Side::Center))];
            let mut at = x + (w - wide.iter().sum::<f32>() - 8.0) / 2.0;
            for (i, (tool, label, strong)) in keys.into_iter().enumerate() {
                let b = if column { [x + 12.0, y + 42.0 + 36.0 * i as f32, x + w - 12.0, y + 74.0 + 36.0 * i as f32] } else { [at, y + 46.0, at + wide[i], y + 78.0] };
                at += wide[i] + 4.0;
                let mut p = piece(b, Look::Key { icon: None, label: label.into(), on: false, strong });
                p.tool = Some(tool);
                l.push(p);
            }
            return l;
        }
        let can = e.history.can();
        let some = self.changed();
        let mut keys: Vec<(Option<Tool>, &'static str, &'static str, bool, bool)> = vec![
            (can[0].then_some(Tool::Undo), "Undo2", self.tx("Desfazer", "Undo"), false, false),
            (can[1].then_some(Tool::Redo), "Redo2", self.tx("Refazer", "Redo"), false, false),
            (Some(Tool::Gallery), "Plus", self.tx("Adicionar", "Add"), true, e.panel == Panel::Gallery),
            (Some(Tool::Sections), "Layers", self.tx("Conjuntos", "Sets"), true, e.panel == Panel::Sections),
            (Some(Tool::Desk(Of::Bar)), "LayoutTemplate", self.tx("Barra e dock", "Bar and dock"), true, matches!(e.panel, Panel::Desk(_))),
        ];
        if let Some(was) = &e.before {
            let would = files::back(&e.history.now, was) != e.history.now;
            keys.push((would.then_some(Tool::Back), "RotateCcw", self.tx("Voltar ao anterior", "Go back to the previous one"), false, false));
        }
        keys.push((Some(Tool::Cancel), "X", self.tx("Cancelar", "Cancel"), true, false));
        keys.push((Some(Tool::Done), "Check", if some { self.tx("Salvar", "Save") } else { self.tx("Concluir", "Done") }, true, false));
        let wide = |named: bool| keys.iter().map(|k| if named && k.3 { self.kit.wide(k.2, Face::Medium, 12.5)[0] + 40.0 } else { 34.0 }).collect::<Vec<f32>>();
        let total = |l: &[f32]| l.iter().sum::<f32>() + 4.0 * l.len().saturating_sub(1) as f32 + 12.0;
        let mut named = true;
        let mut each = wide(true);
        if total(&each) > max {
            (named, each) = (false, wide(false));
        }
        let w = total(&each);
        let (x, y) = ((room[0] + room[2] - w) / 2.0, room[1] + 8.0);
        let mut l = vec![piece([x, y, x + w, y + BAR], Look::Strip)];
        let mut at = x + 6.0;
        for ((tool, icon, name, words, on), w) in keys.into_iter().zip(each) {
            let label = if named && words { name } else { "" };
            let strong = tool == Some(Tool::Done);
            let mut p = piece([at, y + 5.0, at + w, y + BAR - 5.0], Look::Key { icon: Some(icon), label: label.into(), on, strong });
            p.tip = if label.is_empty() { name.into() } else { String::new() };
            // what cannot be done now is there, and grey
            if tool.is_none() {
                p.look = Look::Key { icon: Some(icon), label: label.into(), on: false, strong: false };
            }
            p.tool = tool;
            l.push(p);
            at += w + 4.0;
        }
        l
    }
    /// Puts a body on a ground with a title, beside `by` or at the side of the screen.
    fn frame(&self, n: usize, icon: &'static str, title: String, body: Body, wide: f32, by: Option<Box4>) -> Vec<Piece> {
        let mut room = self.room_of(n);
        if n == self.main_screen() {
            room[1] += BAR + 16.0;
        }
        let size = self.screen_size(n);
        room = [room[0].max(0.0) + 8.0, room[1].max(0.0) + 4.0, room[2].min(size[0]) - 8.0, room[3].min(size[1]) - 8.0];
        let w = wide.min(room[2] - room[0]);
        let h = (body.y + HEAD + 10.0).min(room[3] - room[1]).max(HEAD + ROW);
        let fit = |v: f32, lo: f32, hi: f32| v.min(hi).max(lo);
        let (x, y) = match by {
            // never over it while there is a side with room
            Some(b) => {
                let level = fit(b[1], room[1], room[3] - h);
                let across = fit(b[0], room[0], room[2] - w);
                if b[2] + 16.0 + w <= room[2] {
                    (b[2] + 16.0, level)
                } else if b[0] - 16.0 - w >= room[0] {
                    (b[0] - 16.0 - w, level)
                } else if b[3] + 16.0 + h <= room[3] {
                    (across, b[3] + 16.0)
                } else if b[1] - 16.0 - h >= room[1] {
                    (across, b[1] - 16.0 - h)
                } else {
                    (if (b[0] + b[2]) / 2.0 < (room[0] + room[2]) / 2.0 { room[2] - w } else { room[0] }, level)
                }
            }
            None => (room[2] - w, room[1]),
        };
        let (top, foot) = (y + HEAD, y + h - 6.0);
        let more = (body.y - (foot - top)).max(0.0);
        let scroll = self.e().scroll.clamp(0.0, more);
        let mut l = vec![piece([x, y, x + w, y + h], Look::Panel(more))];
        l.push(piece([x + 12.0, y + 11.0, x + 30.0, y + 31.0], Look::Key { icon: Some(icon), label: String::new(), on: false, strong: false }));
        l.push(piece([x + 36.0, y + 11.0, x + w - 44.0, y + 33.0], Look::Words(title, Face::Strong, 14.0, Ink::Strong, Side::Start)));
        let mut shut = piece([x + w - 38.0, y + 7.0, x + w - 8.0, y + 37.0], Look::Key { icon: Some("X"), label: String::new(), on: false, strong: false });
        (shut.tool, shut.tip) = (Some(Tool::Close), self.tx("Fechar", "Close").into());
        l.push(shut);
        for mut p in body.l {
            p.at = shift(p.at, x + 12.0, top - scroll);
            p.seen = p.at[1] >= top - 0.5 && p.at[3] <= foot + 0.5;
            l.push(p);
        }
        l
    }
    fn body(&self, n: usize, wide: f32) -> Body<'_> {
        let room = self.room_of(n);
        Body { kit: &self.kit, l: vec![], w: wide.min(room[2] - room[0] - 16.0) - 24.0, y: 0.0 }
    }
    fn option(&self, b: &mut Body, target: Option<Of>, o: &'static Opt, v: &Value) {
        let pt = self.lang == Lang::Pt;
        let name = self.tx(o.pt, o.en);
        let said = options::said(o, v, pt);
        match o.ask {
            Ask::Flag { .. } => {
                b.label(name);
                let (y, w) = (b.y, b.w);
                let p = b.add([w - 44.0, y + 6.0, w, y + 28.0], Look::Switch(*v == Value::Bool(true)));
                (p.tool, p.tip) = (Some(Tool::Opt(target, o.key, true)), name.into());
                b.y += ROW;
            }
            Ask::Pick(all) if all.len() > 6 => {
                b.label(name);
                let (y, w) = (b.y, b.w);
                b.key([w * 0.5 - 8.0, y + 2.0, w, y + 30.0], None, &said, self.e().list == Some(o.key), Some(Tool::List(o.key)), "");
                b.y += ROW;
                if self.e().list == Some(o.key) {
                    for x in all {
                        let (y, w) = (b.y, b.w);
                        b.key([12.0, y, w, y + 28.0], None, if pt { x.1 } else { x.2 }, *v == x.0, Some(Tool::Set(target, o.key, x.0)), "");
                        b.y += 30.0;
                    }
                }
            }
            Ask::Pick(_) => b.turn(name, &said, Tool::Opt(target, o.key, false), Tool::Opt(target, o.key, true), ["ChevronLeft", "ChevronRight"], [self.tx("Anterior", "Previous"), self.tx("Próximo", "Next")]),
            Ask::Count { .. } => b.turn(name, &said, Tool::Opt(target, o.key, false), Tool::Opt(target, o.key, true), ["Minus", "Plus"], [self.tx("Menos", "Less"), self.tx("Mais", "More")]),
        }
    }
    /// The value of an option of a widget, with what all widgets of games share where it has none of its own.
    pub(super) fn value_of(&self, w: &Widget, key: &str) -> Value {
        match key {
            "count" if w.name() == "library" => self.config.custom.games_of(w).count.unwrap_or(4).into(),
            "only" if w.name() == "library" => self.config.custom.games_of(w).only.into(),
            _ => w.value(key),
        }
    }
    fn details(&self, n: usize, w: &Widget, by: Option<Box4>) -> Vec<Piece> {
        let (icon, pt, en) = options::title(w.name());
        let mut b = self.body(n, PANEL);
        let size = format!("{:.0}%", w.zoom() * 100.0);
        b.turn(self.tx("Tamanho", "Size"), &size, Tool::Size(false), Tool::Size(true), ["Minus", "Plus"], [self.tx("Menor", "Smaller"), self.tx("Maior", "Larger")]);
        b.rule();
        for o in options::of(w.name()) {
            let v = self.value_of(w, o.key);
            self.option(&mut b, None, o, &v);
        }
        if w.name() == "library" {
            b.note(self.tx("Os jogos fixados e escondidos são escolhidos na página do DarkHub.", "Pinned and hidden games are chosen in the page of DarkHub."), Ink::Muted);
        }
        b.rule();
        let mut l = vec![
            (Some("Copy"), self.tx("Duplicar", "Duplicate").to_string(), false, Some(Tool::Twin), String::new()),
            (Some("Trash2"), self.tx("Apagar", "Delete").to_string(), false, Some(Tool::Delete), String::new()),
        ];
        if self.screens.len() > 1 {
            l.push((Some("Monitor"), self.tx("Em outro monitor", "To another monitor").to_string(), false, Some(Tool::Away), String::new()));
        }
        b.flow(l);
        self.frame(n, icon, self.tx(pt, en).into(), b, PANEL, by)
    }
    fn gallery(&self, n: usize) -> Vec<Piece> {
        let mut b = self.body(n, GALLERY);
        b.note(self.tx("Clique para adicionar, ou arraste até o lugar.", "Click to add, or drag it to its place."), Ink::Muted);
        let across = if b.w >= 280.0 { 2 } else { 1 };
        let w = (b.w - 8.0 * (across - 1) as f32) / across as f32;
        for row in WIDGETS.chunks(across) {
            for (i, &kind) in row.iter().enumerate() {
                let (x, y) = (i as f32 * (w + 8.0), b.y);
                let (_, pt, en) = options::title(kind);
                let p = b.add([x, y, x + w, y + CARD], Look::Card(kind));
                (p.tool, p.grab, p.tip) = (Some(Tool::Add(kind)), true, self.tx(pt, en).into());
            }
            b.y += CARD + 8.0;
        }
        self.frame(n, "Plus", self.tx("Adicionar widget", "Add a widget").into(), b, GALLERY, None)
    }
    fn sections_panel(&self, n: usize) -> Vec<Piece> {
        let e = self.e();
        let mut b = self.body(n, PANEL);
        let id = self.section_id();
        let icon_of = |s: &str| ICONS.iter().find(|i| **i == s).copied().unwrap_or("Star");
        for s in &self.config.custom.sections {
            let (y, w) = (b.y, b.w);
            b.key([0.0, y, w, y + 30.0], Some(icon_of(&s.icon)), &self.section_name(&s.id), s.id == id, Some(Tool::Section(s.id.clone())), "");
            b.y += 32.0;
        }
        b.y += 4.0;
        let key = |icon, label: &str, tool| (Some(icon), label.to_string(), false, Some(tool), String::new());
        let mut l = vec![key("Plus", self.tx("Novo", "New"), Tool::New), key("Copy", self.tx("Duplicar", "Duplicate"), Tool::Copy), key("Edit3", self.tx("Renomear", "Rename"), Tool::Rename)];
        if self.config.custom.sections.len() > 1 {
            l.push(key("Trash2", self.tx("Apagar", "Delete"), Tool::Remove));
        }
        l.push(key("ArrowDownUp", self.tx("Voltar às colunas", "Back to columns"), Tool::Tidy));
        b.flow(l);
        if let Some(name) = &e.name {
            let (y, w) = (b.y, b.w);
            b.add([0.0, y, w, y + 32.0], Look::Field(name.clone()));
            b.y += 34.0;
            b.words(self.tx("Enter guarda, Esc desiste", "Enter keeps it, Esc gives up"), Face::Text, 11.5, Ink::Muted);
        }
        let Some(s) = self.config.custom.sections.iter().find(|s| s.id == id) else { return self.frame(n, "Layers", self.tx("Conjuntos", "Sets").into(), b, PANEL, None) };
        b.flow(ICONS.iter().map(|&i| (Some(i), String::new(), s.icon == i, Some(Tool::Icon(i)), self.tx("Ícone do conjunto", "Icon of the set").to_string())).collect());
        b.rule();
        b.words(self.tx("Quando entra sozinho", "When it comes by itself"), Face::Strong, 13.0, Ink::Strong);
        if s.when.is_empty() {
            b.words(self.tx("Só quando você escolher.", "Only when you choose it."), Face::Text, 12.0, Ink::Muted);
        }
        let monitor_name = |id: &str| match self.screens.iter().position(|s| s.0.name() == id) {
            _ if id.is_empty() => self.tx("Outro monitor ligado", "Another monitor on").to_string(),
            Some(i) => self.tx("Monitor {n} ligado", "Monitor {n} on").replace("{n}", &(i + 1).to_string()),
            None => self.tx("Um monitor que não está ligado agora", "A monitor that is not on now").to_string(),
        };
        for (i, w) in s.when.iter().enumerate() {
            let y = b.y;
            let what = match w {
                When::Program { exe } => self.tx("Com {p} aberto", "While {p} is open").replace("{p}", exe),
                When::Monitor { id } => monitor_name(id),
                When::Hours { from, to } => format!("{} - {}", hhmm(*from), hhmm(*to)),
            };
            let width = b.w;
            b.add([0.0, y + 6.0, width - 34.0, y + 26.0], Look::Words(what, Face::Medium, 12.5, Ink::Text, Side::Start));
            b.key([width - 30.0, y, width, y + 30.0], Some("X"), "", false, Some(Tool::Unrule(i)), self.tx("Tirar esta regra", "Take this rule out"));
            b.y += 32.0;
            if let When::Hours { from, to } = w {
                for (end, value, name) in [(false, *from, self.tx("Das", "From")), (true, *to, self.tx("Às", "To"))] {
                    b.turn(name, &hhmm(value), Tool::Hour(i, end, false), Tool::Hour(i, end, true), ["Minus", "Plus"], [self.tx("Mais cedo", "Earlier"), self.tx("Mais tarde", "Later")]);
                }
            }
        }
        if s.when.len() < RULES {
            b.flow(vec![
                (Some("AppWindow"), self.tx("Programa", "Program").into(), e.adding == Some(Tool::Programs), Some(Tool::Programs), String::new()),
                (Some("Clock"), self.tx("Horário", "Hours").into(), false, Some(Tool::Hours), String::new()),
                (Some("Monitor"), self.tx("Monitor", "Monitor").into(), e.adding == Some(Tool::Screens), Some(Tool::Screens), String::new()),
            ]);
        } else {
            b.words(self.tx("No máximo 6 regras por conjunto.", "At most 6 rules for each set."), Face::Text, 12.0, Ink::Muted);
        }
        let rows: Vec<(String, Tool)> = match &e.adding {
            Some(Tool::Programs) => e.exes.iter().map(|x| (x.clone(), Tool::Program(x.clone()))).collect(),
            Some(Tool::Screens) => std::iter::once(String::new()).chain(self.screens.iter().filter(|s| !s.0.main && s.0.id != 0).map(|s| s.0.name())).map(|id| (monitor_name(&id), Tool::Screen(id))).collect(),
            _ => vec![],
        };
        if rows.is_empty() && e.adding == Some(Tool::Programs) {
            b.words(self.tx("Nenhum programa aberto agora.", "No program open now."), Face::Text, 12.0, Ink::Muted);
        }
        for (name, tool) in rows {
            let (y, w) = (b.y, b.w);
            b.key([12.0, y, w, y + 28.0], None, &name, false, Some(tool), "");
            b.y += 30.0;
        }
        b.note(self.tx("Escolher à mão sempre vale, até a regra mudar.", "Choosing by hand always wins, until the rule changes."), Ink::Muted);
        self.frame(n, "Layers", self.tx("Conjuntos", "Sets").into(), b, PANEL, None)
    }
    fn desk_panel(&self, n: usize, of: Of) -> Vec<Piece> {
        let mut b = self.body(n, PANEL);
        let tabs = [(Of::Bar, self.tx("Barra", "Bar")), (Of::Dock, "Dock"), (Of::Start, self.tx("Iniciar", "Start")), (Of::Widgets, "Widgets"), (Of::Ring, self.tx("Anel", "Ring"))];
        b.flow(tabs.iter().map(|(x, name)| (None, (*name).to_string(), *x == of, Some(Tool::Tab(*x)), String::new())).collect());
        b.rule();
        let title = match of {
            Of::Bar => self.tx("Barra", "Bar"),
            Of::Dock => "Dock",
            Of::Start => self.tx("Menu Iniciar", "Start menu"),
            Of::Widgets => self.tx("Todos os widgets", "All widgets"),
            Of::Ring => self.tx("Anel e hora", "Ring and hour"),
        };
        let bars = matches!(of, Of::Bar | Of::Dock);
        let kind = if of == Of::Dock { Kind::Dock } else { Kind::Bar };
        let mine: Vec<Surface> = self.surfaces().into_iter().filter(|s| s.kind == kind).collect();
        if bars && self.config.bars == Layout::Windows {
            b.note(self.tx("A barra do Windows está em uso. Outra barra é escolhida na página do DarkHub.", "The bar of Windows is in use. Another bar is chosen in the page of DarkHub."), Ink::Muted);
        } else if bars && mine.is_empty() {
            b.note(if of == Of::Dock { self.tx("Este formato não tem dock.", "This layout has no dock.") } else { self.tx("Este formato não tem barra.", "This layout has no bar.") }, Ink::Muted);
        } else {
            for o in options::of_desk(of, &self.config) {
                let v = options::read(of, o.key, &self.config, &self.theme.surfaces);
                self.option(&mut b, Some(of), o, &v);
            }
        }
        if of == Of::Widgets && !self.config.widgets {
            b.flow(vec![(Some("Eye"), self.tx("Mostrar os widgets", "Show the widgets").into(), false, Some(Tool::ShowWidgets), String::new())]);
        }
        if bars && !mine.is_empty() {
            b.rule();
            b.note(self.tx("Arraste para mudar a ordem. Tirar um item vale para a barra e a dock.", "Drag to change the order. Taking an item out counts for bar and dock."), Ink::Muted);
            for s in &mine {
                self.chips(&mut b, s);
            }
            let hidden: Vec<&String> = self.config.custom.hide.iter().filter(|h| HIDES.contains(&h.as_str())).collect();
            if !hidden.is_empty() {
                b.words(self.tx("Fora", "Taken out"), Face::Strong, 12.5, Ink::Muted);
                b.flow(hidden.into_iter().map(|h| {
                    let (pt, en) = item_name(h);
                    (Some("Plus"), self.tx(pt, en).to_string(), false, Some(Tool::Put(h.clone())), String::new())
                }).collect());
            }
            b.flow(vec![(Some("RotateCcw"), self.tx("Ordem original", "Original order").into(), false, Some(Tool::Unorder), String::new())]);
        }
        self.frame(n, "LayoutTemplate", title.into(), b, PANEL, None)
    }
    fn chips(&self, b: &mut Body, s: &Surface) {
        let groups: &[(&str, &str)] = if s.kind == Kind::Dock { &[("Na dock", "On the dock")] } else { &[("Começo", "Start"), ("Meio", "Middle"), ("Fim", "End")] };
        for (g, (items, name)) in s.groups().into_iter().zip(groups).enumerate() {
            b.words(self.tx(name.0, name.1), Face::Strong, 12.5, Ink::Muted);
            let from = b.y;
            let mut x = 4.0;
            b.y += 4.0;
            let first = b.l.len();
            for (i, item) in items.iter().enumerate() {
                let (pt, en) = item_name(&item.what);
                let label = self.tx(pt, en);
                let removes = !NEEDED.contains(&item.what.as_str()) && (HIDES.contains(&item.what.as_str()) || item.what == "separator");
                let wide = (self.kit.wide(label, Face::Medium, 12.0)[0] + 16.0).min(b.w - 40.0);
                let all = wide + if removes { 24.0 } else { 0.0 };
                if x > 4.0 && x + all > b.w - 4.0 {
                    (x, b.y) = (4.0, b.y + 32.0);
                }
                let y = b.y;
                let p = b.add([x, y, x + wide, y + 28.0], Look::Chip(label.into()));
                (p.tool, p.grab) = (Some(Tool::Chip(s.id.clone(), g, i)), true);
                if removes {
                    b.key([x + wide + 1.0, y + 2.0, x + wide + 23.0, y + 26.0], Some("X"), "", false, Some(Tool::Out(s.id.clone(), g, i)), self.tx("Tirar", "Take out"));
                }
                x += all + 6.0;
            }
            if items.is_empty() {
                let y = b.y;
                b.add([8.0, y + 5.0, b.w, y + 24.0], Look::Words(self.tx("vazio", "empty").into(), Face::Text, 12.0, Ink::Muted, Side::Start));
            }
            b.y += 32.0;
            // under the chips: the place to drop one
            let zone = piece([0.0, from, b.w, b.y], Look::Zone(s.id.clone(), g));
            b.l.insert(first, zone);
            b.y += 4.0;
        }
        b.flow(vec![(Some("Plus"), self.tx("Divisória", "Divider").into(), false, Some(Tool::Line(s.id.clone())), String::new())]);
    }
    /// Everything on the layer `n` besides the widgets.
    pub(super) fn scene(&self, n: usize, news: &News) -> Vec<Piece> {
        let e = self.e();
        let mut l = if n == self.main_screen() { self.toolbar(n) } else { vec![] };
        let pulling = e.drag.as_ref().is_some_and(|d| d.moved && match &d.hand {
            Hand::Move { kind, .. } => kind.is_none(),
            Hand::Size { .. } => true,
            Hand::Chip { .. } => false,
        });
        match e.panel {
            Panel::Gallery if e.on == n => l.extend(self.gallery(n)),
            Panel::Sections if e.on == n => l.extend(self.sections_panel(n)),
            Panel::Desk(of) if e.on == n => l.extend(self.desk_panel(n, of)),
            Panel::None if !pulling => {
                if let Some(w) = self.chosen_widget() {
                    let all = self.widgets_at(news);
                    let at = all.iter().find(|a| a.id == w.id);
                    // one that has no place on any screen is told about on the main one
                    if at.map_or(self.main_screen(), |a| a.n) == n {
                        l.extend(self.details(n, w, at.map(|a| self.in_layer(n, a.px))));
                    }
                }
            }
            _ => {}
        }
        l
    }

    // --------------------------------------------------------------- the drawing
    fn faded(&self, i: Ink, a: f32) -> D2D1_COLOR_F {
        let c = self.kit.ink(i);
        D2D1_COLOR_F { a: c.a * a, ..c }
    }
    fn line_of(&self, s: &str, f: Face, size: f32, i: Ink, b: Box4, side: Side, a: f32) {
        let h = self.kit.wide(s, f, size)[1];
        let y = (b[1] + b[3] - h) / 2.0;
        self.kit.text(s, f, size, self.faded(i, a), [b[0], y, b[2], y + h], side);
    }
    /// A widget, or its picture in the gallery, in `b` of the layer and `r` times its own size.
    fn widget_in(&self, w: &Widget, b: Box4, r: f32, k: f32, news: &News) {
        if r <= 0.0 {
            return;
        }
        self.kit.scaled(k * r, [b[0] / r, b[1] / r]);
        self.draw_widget(w, [(b[2] - b[0]) / r, (b[3] - b[1]) / r], news, &mut vec![]);
        self.kit.scaled(k, [0.0, 0.0]);
    }
    fn draw_piece(&self, p: &Piece, k: f32, a: f32, lift: f32, hot: Lit, hits: &mut Vec<Hit<Act>>) {
        if !p.seen {
            return;
        }
        let (kit, e) = (&self.kit, self.e());
        let b = shift(p.at, 0.0, lift);
        let mut over = 0.0;
        if let Some(t) = p.tool.as_ref().filter(|_| !p.grab) {
            over = lit(hot, hits.len());
            hits.push(Hit { at: p.at, act: Act::Tool(t.clone()), tip: p.tip.clone() });
        }
        let round = 8.0;
        match &p.look {
            Look::Strip | Look::Panel(_) => {
                kit.fill(b, 14.0, kit.ink(Ink::Panel), a);
                kit.edge(b, 14.0, kit.ink(Ink::Line), a);
                if let Look::Panel(more) = p.look
                    && more > 0.0
                {
                    let (top, room) = (b[1] + HEAD, b[3] - b[1] - HEAD - 8.0);
                    let part = (room * room / (room + more)).max(24.0);
                    let at = top + (room - part) * (e.scroll.clamp(0.0, more) / more);
                    kit.fill([b[2] - 6.0, at, b[2] - 3.0, at + part], 1.5, kit.ink(Ink::Line), a);
                }
            }
            Look::Words(s, f, size, i, side) => self.line_of(s, *f, *size, *i, b, *side, a),
            Look::Key { icon, label, on, strong } => {
                let usable = p.tool.is_some();
                let ink = if *strong { Ink::Ground } else if usable { if *on { Ink::Strong } else { Ink::Text } } else { Ink::Muted };
                if *strong {
                    kit.fill(b, round, kit.ink(Ink::Corona), (0.88 + 0.12 * over) * a);
                } else if usable {
                    kit.fill(b, round, kit.ink(Ink::Raised), if *on { a } else { (0.35 + 0.5 * over) * a });
                    if *on {
                        kit.edge(b, round, kit.ink(Ink::Corona), 0.5 * a);
                    }
                }
                let cy = (b[1] + b[3]) / 2.0;
                let text = if label.is_empty() { 0.0 } else { kit.wide(label, Face::Medium, 12.5)[0] };
                let mark = if icon.is_some() { 16.0 } else { 0.0 };
                let all = mark + text + if mark > 0.0 && text > 0.0 { 6.0 } else { 0.0 };
                let x = (b[0] + b[2] - all.min(b[2] - b[0] - 8.0)) / 2.0;
                if let Some(i) = *icon {
                    kit.icon(i, [x + 8.0, cy], 16.0, self.faded(ink, a));
                }
                if !label.is_empty() {
                    let from = x + if mark > 0.0 { mark + 6.0 } else { 0.0 };
                    self.line_of(label, Face::Medium, 12.5, ink, [from, b[1], b[2] - 4.0, b[3]], Side::Start, a);
                }
            }
            Look::Switch(on) => {
                let r = (b[3] - b[1]) / 2.0;
                kit.fill(b, r, kit.ink(if *on { Ink::Corona } else { Ink::Raised }), a);
                kit.edge(b, r, kit.ink(Ink::Line), a);
                let x = if *on { b[2] - r } else { b[0] + r };
                kit.dot([x, b[1] + r], r - 4.0 + over, kit.ink(if *on { Ink::Ground } else { Ink::Muted }), a);
            }
            Look::Card(kind) => {
                let kind: &'static str = kind;
                let on = e.hover == Some(Over::Card(kind));
                kit.fill(b, 12.0, kit.ink(Ink::Raised), if on { 0.9 } else { 0.4 } * a);
                kit.edge(b, 12.0, kit.ink(if on { Ink::Corona } else { Ink::Line }), a);
                let news = sample_news();
                let w = Widget::plain(kind);
                let [wide, tall] = self.one(&w, &news);
                let (room_w, room_h) = (b[2] - b[0] - 12.0, b[3] - b[1] - 32.0);
                let r = (room_w / wide.max(1.0)).min(room_h / tall.max(1.0)).min(0.75);
                let (pw, ph) = (wide * r, tall * r);
                let (x, y) = ((b[0] + b[2] - pw) / 2.0, b[1] + 6.0 + (room_h - ph) / 2.0);
                self.widget_in(&w, [x, y, x + pw, y + ph], r, k, &news);
                let (_, pt, en) = options::title(kind);
                self.line_of(self.tx(pt, en), Face::Medium, 12.0, Ink::Text, [b[0] + 4.0, b[3] - 24.0, b[2] - 4.0, b[3] - 6.0], Side::Center, a);
            }
            Look::Chip(s) => {
                kit.fill(b, round, kit.ink(Ink::Raised), a);
                kit.edge(b, round, kit.ink(Ink::Line), a);
                self.line_of(s, Face::Medium, 12.0, Ink::Text, [b[0] + 4.0, b[1], b[2] - 4.0, b[3]], Side::Center, a);
            }
            Look::Zone(..) => kit.edge(b, round, kit.ink(Ink::Line), 0.6 * a),
            Look::Field(s) => {
                kit.fill(b, round, kit.ink(Ink::Ground), a);
                kit.edge(b, round, kit.ink(Ink::Corona), a);
                self.line_of(s, Face::Medium, 13.0, Ink::Strong, [b[0] + 10.0, b[1], b[2] - 10.0, b[3]], Side::Start, a);
                let x = (b[0] + 11.0 + kit.wide(s, Face::Medium, 13.0)[0]).min(b[2] - 8.0);
                kit.fill([x, b[1] + 8.0, x + 1.5, b[3] - 8.0], 0.0, kit.ink(Ink::Corona), a);
            }
            Look::Rule => kit.fill(b, 0.0, kit.ink(Ink::Line), 0.7 * a),
        }
        if p.tool.is_some() && p.tool == e.focus {
            let g = [b[0] - 2.0, b[1] - 2.0, b[2] + 2.0, b[3] + 2.0];
            kit.edge(g, 10.0, kit.ink(Ink::Corona), 1.0);
            kit.edge([g[0] - 1.0, g[1] - 1.0, g[2] + 1.0, g[3] + 1.0], 11.0, kit.ink(Ink::Corona), 1.0);
        }
    }
    fn outline(&self, b: Box4, strong: bool) {
        let g = [b[0] - 1.0, b[1] - 1.0, b[2] + 1.0, b[3] + 1.0];
        self.kit.edge(g, 15.0, self.kit.ink(Ink::Corona), if strong { 1.0 } else { 0.55 });
        if strong {
            self.kit.edge([g[0] - 1.0, g[1] - 1.0, g[2] + 1.0, g[3] + 1.0], 16.0, self.kit.ink(Ink::Corona), 0.8);
        }
    }
    fn tag(&self, text: &str, [x, y]: [f32; 2], size: [f32; 2]) {
        let w = self.kit.wide(text, Face::Medium, 12.0)[0] + 18.0;
        let x = (x - w / 2.0).min(size[0] - w - 2.0).max(2.0);
        let y = y.min(size[1] - 26.0).max(2.0);
        self.panel([x, y, x + w, y + 24.0], 8.0, 0.97);
        self.line_of(text, Face::Medium, 12.0, Ink::Strong, [x, y, x + w, y + 24.0], Side::Center, 1.0);
    }

    /// The layer of `screens[n]`, in its own units: 0, 0 is the corner of that monitor.
    pub(in crate::shell) fn edit_paint(&self, n: usize, size: [f32; 2], news: &News, hot: Lit, hits: &mut Vec<Hit<Act>>) {
        let (Some(e), Some((m, k))) = (&self.editor, self.screens.get(n)) else { return };
        let (kit, k) = (&self.kit, *k);
        kit.fill([0.0, 0.0, size[0], size[1]], 0.0, kit.ink(Ink::Ground), 0.35);
        let fixed = self.fixed(n, news);
        if let Some((_, b, _)) = fixed.iter().find(|f| f.0 == Of::Ring) {
            kit.scaled(k, [b[0], b[1]]);
            self.paint(&Part::Clock, [b[2] - b[0], b[3] - b[1]], news, &[]);
            kit.scaled(k, [0.0, 0.0]);
        }
        let all = self.widgets_at(news);
        let profile = self.profile();
        let dragged = e.drag.as_ref().filter(|d| d.moved).and_then(|d| match &d.hand {
            Hand::Move { id, .. } | Hand::Size { id, .. } => Some(id.as_str()),
            Hand::Chip { .. } => None,
        });
        for a in all.iter().filter(|a| a.n == n && dragged != Some(a.id.as_str())) {
            let Some(w) = profile.and_then(|p| p.widgets.get(a.index)) else { continue };
            let px = e.glide.iter().find(|g| g.id == a.id).map_or(a.px, |g| g.now.map(|s| s.x));
            let b = self.in_layer(n, px);
            self.widget_in(w, b, a.scale / k, k, news);
            let chosen = e.sel.as_deref() == Some(a.id.as_str());
            if chosen || e.hover == Some(Over::Widget(n, a.index)) {
                self.outline(b, chosen);
            }
            if chosen && e.panel == Panel::None && e.drag.as_ref().is_none_or(|d| !d.moved) {
                for (_, [x, y]) in grips(b) {
                    let q = [x - 4.5, y - 4.5, x + 4.5, y + 4.5];
                    kit.fill(q, 2.5, kit.ink(Ink::Corona), 1.0);
                    kit.edge(q, 2.5, kit.ink(Ink::Ground), 1.0);
                }
            }
        }
        for (of, b, _) in fixed.iter().filter(|f| f.0 != Of::Ring) {
            let chosen = e.panel == Panel::Desk(*of) && e.on == n;
            if chosen || e.hover == Some(Over::Desk(n, *of)) {
                self.outline(*b, chosen);
                // (the panel that is open says its name)
                if !chosen {
                    let name = if *of == Of::Dock { "Dock" } else { self.tx("Barra", "Bar") };
                    let y = if b[1] > size[1] / 2.0 { b[1] - 30.0 } else { b[3] + 6.0 };
                    self.tag(name, [(b[0] + b[2]) / 2.0, y], size);
                }
            }
        }
        if e.hover == Some(Over::Desk(n, Of::Ring))
            && let Some((_, b, _)) = fixed.iter().find(|f| f.0 == Of::Ring)
        {
            self.outline(*b, false);
        }
        // what is in the hand
        let [ox, oy] = self.origin(n);
        let moving = e.drag.as_ref().filter(|d| d.moved);
        match moving.map(|d| &d.hand) {
            Some(Hand::Move { id, kind, screen, at, lines, .. }) if *screen == n => {
                for l in lines {
                    let l = shift(*l, -ox, -oy);
                    kit.fill([l[0] - 0.5, l[1] - 0.5, l[2] + 0.5, l[3] + 0.5], 0.0, kit.ink(Ink::Corona), 0.9);
                }
                let b = shift(*at, -ox, -oy);
                let w = match kind {
                    Some(kind) => Some(Widget::plain(kind)),
                    None => profile.and_then(|p| p.widgets.iter().find(|w| w.id == *id)).cloned(),
                };
                if let Some(w) = w {
                    let example;
                    let news = if kind.is_some() {
                        example = sample_news();
                        &example
                    } else {
                        news
                    };
                    self.widget_in(&w, b, (b[2] - b[0]) / w.wide().max(1.0), k, news);
                }
                self.outline(b, true);
            }
            Some(Hand::Size { id, screen, at, unit, new_zoom, new_wide, .. }) if *screen == n => {
                let b = shift(*at, -ox, -oy);
                if let Some(w) = profile.and_then(|p| p.widgets.iter().find(|w| w.id == *id)) {
                    let mut w = w.clone();
                    (w.scale, w.size[0]) = (*new_zoom, *new_wide);
                    self.widget_in(&w, b, unit * new_zoom, k, news);
                }
                self.outline(b, true);
                let said = format!("{:.0}%  {:.0}", new_zoom * 100.0, new_wide);
                self.tag(&said, [(b[0] + b[2]) / 2.0, b[3] + 8.0], size);
            }
            _ => {}
        }
        // the toolbar gives way to what is dragged under it
        let under = |strip: Box4| moving.is_some_and(|d| matches!(&d.hand, Hand::Move { screen, at, .. } if *screen == n && over(shift(*at, -ox, -oy), strip)));
        let lift = (1.0 - e.come.x.clamp(0.0, 1.0)) * 10.0;
        let scene = self.scene(n, news);
        let (mut a, mut up) = (1.0, 0.0);
        for p in &scene {
            match p.look {
                Look::Strip => (a, up) = (if under(p.at) { 0.25 } else { 1.0 }, 0.0),
                Look::Panel(_) => (a, up) = (1.0, lift),
                _ => {}
            }
            self.draw_piece(p, k, a, up, hot, hits);
        }
        if let Some(d) = moving
            && let Hand::Chip { name, .. } = &d.hand
            && d.layer == n
        {
            let p = [(d.px[0] - m.at[0] as f32) / k, (d.px[1] - m.at[1] as f32) / k];
            self.tag(name, [p[0], p[1] - 12.0], size);
        }
        if n == self.main_screen() {
            let said = e.say.map(|s| self.tx(s.0, s.1)).or_else(|| (!self.config.widgets).then(|| self.tx("Os widgets estão desligados. Adicione um ou ligue em Barra e dock, aba Widgets.", "Widgets are off. Add one, or turn them on in Bar and dock, Widgets tab.")));
            if let Some(s) = said {
                let room = self.room_of(n);
                self.tag(s, [size[0] / 2.0, room[3] - 34.0], size);
            }
        }
    }
}
