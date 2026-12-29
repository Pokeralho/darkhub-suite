//! Where DarkOS goes: the disk, what happens to it, and the last question before anything is erased.
use crate::bar;
use crate::disk::{self, Disk, GB, Kind, LEAST, Layout, Role, What};
use dh_core::i18n::I18n;
use dh_core::theme::{self, P};
use dh_core::ui;
use eframe::egui::{self, Align, DragValue, Id, Layout as Flow, Rect, RichText, Ui, UiBuilder, pos2, vec2};

#[derive(Clone, Copy, PartialEq, Default)]
enum Mode {
    #[default]
    Whole,
    Beside,
    Hand,
}

pub enum Wish {
    Back,
    /// Look for the disks once more.
    Again,
    Driver,
    Install,
}

pub struct Pick {
    disks: Vec<Disk>,
    bios: bool,
    at: usize,
    mode: Mode,
    /// Apart from DarkOS, a partition for files.
    split: bool,
    system: u64,
    /// Beside what is there: from this partition, or from the free space.
    from: Option<usize>,
    hand: Option<Layout>,
    picked: Option<usize>,
    amount: u64,
    label: String,
    asking: bool,
    understood: bool,
    /// The partition that Windows was asked about, and what it can give.
    giving: ui::Job<(u32, u32, Option<u64>)>,
}
impl Default for Pick {
    fn default() -> Self {
        Self { disks: vec![], bios: false, at: 0, mode: Mode::Whole, split: false, system: 120 * GB, from: None, hand: None, picked: None, amount: 0, label: "Arquivos".into(), asking: false, understood: false, giving: Default::default() }
    }
}

/// Room for one row of the screen to breathe.
const WIDE: f32 = 980.0;

impl Pick {
    pub fn set(&mut self, disks: Vec<Disk>, bios: bool) {
        // the largest fixed disk is the likely one, but nothing is erased without a question
        let at = disks.iter().enumerate().filter(|d| usable(d.1).is_none()).max_by_key(|d| d.1.size).map_or(0, |d| d.0);
        *self = Self { disks, bios, at, ..Default::default() };
        self.choose(at);
    }
    #[cfg(debug_assertions)]
    pub fn demo(&mut self, scene: &str) {
        self.choose(0);
        match scene {
            "pick-split" => self.split = true,
            "pick-beside" => self.mode = Mode::Beside,
            "pick-hand" => {
                self.mode = Mode::Hand;
                let d = self.disks[self.at].clone();
                let mut l = Layout::of(&d);
                l.remove(&d, 4);
                let n = l.segs.iter().position(|s| s.what == What::Free).unwrap_or(0);
                l.add_system(&d, n, 200 * GB);
                self.picked = Some(l.segs.len() - 1);
                self.amount = l.segs[l.segs.len() - 1].size;
                self.hand = Some(l);
            }
            "pick-ask" => self.asking = true,
            _ => {}
        }
    }

    fn choose(&mut self, n: usize) {
        self.at = n;
        (self.hand, self.picked, self.split) = (None, None, false);
        let Some(d) = self.disks.get(n) else { return };
        self.system = (d.size / 4).clamp(100 * GB, 250 * GB).min(d.size.max(LEAST));
        let ways = ways(d);
        self.from = ways.first().copied().flatten();
        // where somebody already has a Windows, the first offer keeps it
        self.mode = if !self.bios && d.parts.iter().any(|p| p.windows) && !ways.is_empty() { Mode::Beside } else { Mode::Whole };
    }

    fn layout(&self) -> Option<Layout> {
        let d = self.disks.get(self.at)?;
        match self.mode {
            Mode::Whole => Some(Layout::whole(d, self.bios, self.split.then_some(self.system))),
            Mode::Beside => ways(d).contains(&self.from).then(|| Layout::beside(d, self.from, self.system)).flatten(),
            Mode::Hand => Some(self.hand.clone().unwrap_or_else(|| Layout::by_hand(d))),
        }
    }
    /// Only what can be applied.
    pub fn chosen(&self) -> Option<(Disk, Layout)> {
        let (d, l) = (self.disks.get(self.at)?, self.layout()?);
        (usable(d).is_none() && l.trouble(d).is_none()).then(|| (d.clone(), l))
    }

    pub fn show(&mut self, ui: &mut Ui, t: &I18n, r: Rect, looking: bool) -> Option<Wish> {
        if let Some(Ok((disk, part, Some(give)))) = self.giving.poll()
            && let Some(p) = self.disks.iter_mut().find(|d| d.n == disk).and_then(|d| d.parts.iter_mut().find(|p| p.n == part))
        {
            p.floor = p.size.saturating_sub(give);
        }
        let mut wish = None;
        let wide = (r.width() - 64.0).min(WIDE);
        let top = (r.top() + (r.height() - 760.0) / 2.0).max(r.top() + 28.0);
        let all = Rect::from_min_max(pos2(r.center().x - wide / 2.0, top), pos2(r.center().x + wide / 2.0, r.bottom() - 28.0));
        ui::glow(ui, r, pos2(r.center().x, r.top()), 520.0, P.corona, 0.05);
        let mut ui = ui.new_child(UiBuilder::new().id_salt("pick").max_rect(all).layout(Flow::top_down(Align::Min)));
        let ui = &mut ui;
        ui.label(RichText::new("Onde instalar o DarkOS").font(theme::display(30.0)).color(P.strong));
        ui.label(RichText::new("Nada muda no disco até você confirmar no fim desta tela.").size(14.0).color(P.soft));
        ui.add_space(14.0);

        if looking || self.disks.is_empty() {
            ui::card(ui, |ui| {
                ui.set_width(ui.available_width());
                if looking {
                    ui.horizontal(|ui| {
                        ui::spinner(ui);
                        ui.label("Procurando os discos");
                    });
                } else {
                    ui.label(RichText::new("Nenhum disco apareceu").font(theme::semibold(15.0)).color(P.strong));
                    ui::help(ui, "Em muitos notebooks com processador Intel, o disco só aparece com o driver Intel RST ou VMD. Baixe no site do fabricante, extraia num pendrive e carregue aqui.");
                }
            });
        } else {
            self.cards(ui, t);
            ui.add_space(12.0);
            self.modes(ui, t);
        }

        let foot = Rect::from_min_max(pos2(all.left(), all.bottom() - 36.0), all.max);
        let mut foot = ui.new_child(UiBuilder::new().id_salt("foot").max_rect(foot).layout(Flow::left_to_right(Align::Center)));
        if ui::act(&mut foot, "ArrowLeft", "Voltar", true).clicked() {
            wish = Some(Wish::Back);
        }
        if ui::act(&mut foot, "RefreshCw", "Procurar de novo", !looking).clicked() {
            wish = Some(Wish::Again);
        }
        if ui::act(&mut foot, "Download", "Carregar driver", !looking).clicked() {
            wish = Some(Wish::Driver);
        }
        let ready = !looking && self.chosen().is_some();
        ui::at_right(&mut foot, |ui| if ui::go(ui, "ArrowRight", "Instalar", ready).clicked() {
            (self.asking, self.understood) = (true, false);
        });
        if self.asking && self.ask(ui, t) {
            wish = Some(Wish::Install);
        }
        wish
    }

    fn cards(&mut self, ui: &mut Ui, t: &I18n) {
        let mut go = None;
        egui::ScrollArea::vertical().id_salt("disks").max_height(196.0).show(ui, |ui| {
            for (n, d) in self.disks.iter().enumerate() {
                let what = usable(d).map_or_else(|| about(d), String::from);
                let r = ui::row(ui, ("disk", d.n), &format!("{}, {}", d.name, t.bytes(d.size as f64)), n == self.at, 56.0, |ui| {
                    ui::icon(ui, if d.usb { "Usb" } else { "HardDrive" }, 20.0, if n == self.at { P.corona } else { P.muted });
                    ui.add_space(6.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add_space(8.0);
                        ui.label(RichText::new(&d.name).font(theme::semibold(13.5)).color(P.strong));
                        ui.label(RichText::new(what).size(12.0).color(P.muted));
                    });
                    ui::at_right(ui, |ui| {
                        ui.label(RichText::new(t.bytes(d.size as f64)).font(theme::mono(14.0)).color(P.text));
                        ui.label(RichText::new(format!("Disco {}", d.n)).size(12.0).color(P.muted));
                    });
                });
                if r.clicked() {
                    go = Some(n);
                }
            }
        });
        if let Some(n) = go.filter(|n| *n != self.at) {
            self.choose(n);
        }
    }

    fn modes(&mut self, ui: &mut Ui, t: &I18n) {
        let Some(d) = self.disks.get(self.at).cloned() else { return };
        if usable(&d).is_some() {
            return;
        }
        ui::tabs(ui, &mut self.mode, &[(Mode::Whole, "Disco inteiro"), (Mode::Beside, "Ao lado do que já existe"), (Mode::Hand, "Personalizado")]);
        ui.add_space(10.0);
        let shared = !self.bios && (d.gpt == Some(true) || self.mode == Mode::Hand);
        match self.mode {
            Mode::Whole => self.whole(ui, t, &d),
            _ if !shared => ui::notice(ui, P.warn, if self.bios { "Este PC iniciou no modo antigo (BIOS). Nele o DarkOS usa o disco inteiro. Para dividir o disco, inicie o pendrive em UEFI." } else { "Este disco está vazio ou usa uma tabela de partições antiga (MBR). Para o DarkOS iniciar em UEFI, ele precisa do disco inteiro. Use Disco inteiro ou Personalizado." }),
            Mode::Beside => self.beside(ui, t, &d),
            Mode::Hand => self.by_hand(ui, t, &d),
        }
        if (self.mode == Mode::Whole || shared)
            && let Some(why) = self.layout().and_then(|l| l.trouble(&d))
        {
            ui.add_space(8.0);
            ui::notice(ui, P.warn, why);
        }
    }

    fn whole(&mut self, ui: &mut Ui, t: &I18n, d: &Disk) {
        let l = Layout::whole(d, self.bios, self.split.then_some(self.system));
        let edge = l.segs.iter().position(|s| s.is(Role::Data)).map(|n| (n, true));
        let a = bar::show(ui, t, d, &l, None, edge);
        ui.add_space(10.0);
        let most = Layout::whole(d, self.bios, None).system().map_or(LEAST, |s| s.size);
        if let Some(by) = a.pulled {
            self.system = self.system.saturating_add_signed(by).clamp(LEAST.min(most), most.max(LEAST));
        }
        ui.horizontal(|ui| {
            ui.add_enabled_ui(most > LEAST + 2 * GB, |ui| ui::switch(ui, &mut self.split, "Separar uma partição para arquivos"));
            ui.label(RichText::new("Separar uma partição para arquivos").color(P.text));
            if self.split {
                ui.add_space(16.0);
                ui.label(RichText::new("DarkOS").color(P.muted));
                size(ui, &mut self.system, LEAST, most.saturating_sub(2 * GB).max(LEAST));
            }
        });
        ui::help(ui, if self.split { "Os arquivos da outra partição ficam quando você reinstala o sistema. Arraste a divisa na barra para mudar o tamanho." } else { "Tudo o que está neste disco é apagado e o DarkOS usa todo o espaço." });
    }

    fn beside(&mut self, ui: &mut Ui, t: &I18n, d: &Disk) {
        let ways = ways(d);
        if ways.is_empty() {
            return ui::notice(ui, P.warn, "Não há espaço livre nem partição que possa ceder 35 GB. Partições com BitLocker precisam ser desbloqueadas no Windows antes.");
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("O espaço vem de").color(P.muted));
            for w in &ways {
                let text = w.map_or("Espaço livre".into(), |i| bar::name(d, &What::Old(i)));
                ui::choice(ui, &mut self.from, *w, text);
            }
        });
        ui.add_space(4.0);
        if let Some(i) = self.from
            && d.parts[i].floor == 0
            && !self.giving.running()
            && std::path::Path::new("X:\\Windows").exists()
        {
            let (disk, part) = (d.n, d.parts[i].n);
            // 1: asked, and it did not say
            if let Some(p) = self.disks[self.at].parts.get_mut(i) {
                p.floor = 1;
            }
            self.giving.start(ui.ctx(), move || (disk, part, crate::install::can_give(disk, part)));
        }
        let most = most_beside(d, self.from);
        self.system = self.system.clamp(LEAST, most.max(LEAST));
        let Some(l) = Layout::beside(d, self.from, self.system) else { return ui::notice(ui, P.warn, "Esta partição não pode ceder espaço suficiente. Escolha outra origem ou outro disco.") };
        let edge = self.from.and_then(|_| l.segs.iter().position(|s| s.is(Role::Windows))).map(|n| (n, true));
        let a = bar::show(ui, t, d, &l, None, edge);
        if let Some(by) = a.pulled {
            self.system = self.system.saturating_add_signed(-by).clamp(LEAST, most.max(LEAST));
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Tamanho do DarkOS").color(P.muted));
            size(ui, &mut self.system, LEAST, most.max(LEAST));
            if self.giving.running() {
                ui::spinner(ui);
                ui.label(RichText::new("Vendo quanto a partição pode ceder").size(12.0).color(P.muted));
            }
        });
        ui::help(ui, "Os sistemas e arquivos que já estão no disco ficam. Ao ligar o PC, você escolhe qual iniciar. Mesmo assim, tenha uma cópia do que é importante.");
    }

    fn by_hand(&mut self, ui: &mut Ui, t: &I18n, d: &Disk) {
        let mut l = self.hand.clone().unwrap_or_else(|| Layout::by_hand(d));
        if l.wipe && !d.parts.is_empty() {
            ui::notice(ui, P.warn, "Este disco usa uma tabela de partições antiga (MBR), que o DarkOS não inicia em UEFI. Dividir por aqui apaga tudo o que está nele.");
            ui.add_space(8.0);
        }
        let a = bar::show(ui, t, d, &l, self.picked, None);
        if let Some(n) = a.clicked {
            self.picked = Some(n);
            self.amount = l.segs[n].size;
        }
        ui.add_space(10.0);
        let (before, fresh) = (l.clone(), l.wipe);
        match self.picked.filter(|n| *n < l.segs.len()) {
            None => {
                ui::help(ui, "Clique em uma parte da barra para apagar, diminuir ou usar. Para começar, escolha um espaço livre e coloque o DarkOS nele.");
            }
            Some(n) => {
                let s = l.segs[n].clone();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(bar::name(d, &s.what)).font(theme::semibold(14.0)).color(P.strong));
                    ui.label(RichText::new(t.bytes(s.size as f64)).font(theme::mono(12.0)).color(P.soft));
                    if let What::Old(i) = s.what
                        && let Some(used) = d.parts[i].used
                    {
                        ui.label(RichText::new(format!("{} em uso", t.bytes(used as f64))).size(12.0).color(P.muted));
                    }
                });
                ui.horizontal_wrapped(|ui| match &s.what {
                    What::Free => {
                        let needs = l.needs(d);
                        size(ui, &mut self.amount, GB.min(s.size), s.size);
                        if ui::go(ui, "DarkHubMark", "Colocar o DarkOS aqui", l.system().is_none() && s.size >= needs).clicked() {
                            // the size on screen counts the small partitions that go with it
                            l.add_system(d, n, self.amount.saturating_sub(needs - LEAST).max(LEAST));
                        }
                        ui.add_space(12.0);
                        ui.add(egui::TextEdit::singleline(&mut self.label).desired_width(130.0).char_limit(24).hint_text("Nome"));
                        if ui::act(ui, "Plus", "Criar partição de arquivos", s.size >= GB).clicked() {
                            l.add_data(d, n, self.amount, &self.label);
                        }
                    }
                    What::New(..) => {
                        if ui::act(ui, "Undo2", if s.is(Role::Data) { "Tirar esta partição" } else { "Tirar o DarkOS daqui" }, true).clicked() {
                            l.remove(d, n);
                        }
                    }
                    What::Old(i) => {
                        let p = &d.parts[*i];
                        if ui::risk(ui, "Trash2", "Apagar", true).clicked() {
                            l.remove(d, n);
                        }
                        if let Some(least) = Layout::smallest(p) {
                            ui.add_space(12.0);
                            size(ui, &mut self.amount, least, p.size);
                            if ui::act(ui, "Scissors", "Diminuir para este tamanho", self.amount < s.size).clicked() {
                                l.shrink(d, n, self.amount);
                            }
                        }
                        if p.kind == Kind::Efi {
                            ui.label(RichText::new("O sistema que já está no disco inicia por ela.").size(12.0).color(P.muted));
                        }
                    }
                });
            }
        }
        if l != before {
            self.picked = None;
            self.hand = Some(l);
        }
        ui.add_space(4.0);
        if self.hand.is_some() && ui::more(ui, if fresh { "Começar de novo" } else { "Voltar ao disco como está hoje" }).clicked() {
            (self.hand, self.picked) = (None, None);
        }
    }

    /// The last question. True: yes.
    fn ask(&mut self, ui: &mut Ui, t: &I18n) -> bool {
        let Some((d, l)) = self.chosen() else {
            self.asking = false;
            return false;
        };
        let lost = l.lost(&d);
        let (mut yes, mut no) = (false, false);
        let m = ui::modal(ui.ctx(), Id::unique("sure")).show(ui.ctx(), |ui| {
            ui.set_width(520.0);
            ui::title(ui, if lost.is_empty() { "Instalar o DarkOS?" } else { "Apagar e instalar o DarkOS?" }, "Confira o disco e o que muda nele. Depois de confirmar, não dá para desfazer.");
            ui.label(RichText::new(format!("{}  ·  {}  ·  disco {}", d.name, t.bytes(d.size as f64), d.n)).font(theme::mono(12.0)).color(P.soft));
            ui.add_space(6.0);
            for i in lost.iter().filter(|i| !matches!(d.parts[**i].kind, Kind::Msr)) {
                let p = &d.parts[*i];
                let used = p.used.map_or(String::new(), |u| format!(", com {} em uso", t.bytes(u as f64)));
                line(ui, "Trash2", P.bad, &format!("Apaga {} ({}{used})", bar::name(&d, &What::Old(*i)), t.bytes(p.size as f64)));
            }
            for s in &l.segs {
                if let What::Old(i) = s.what
                    && s.size < d.parts[i].size
                {
                    line(ui, "Scissors", P.warn, &format!("Diminui {} de {} para {}", bar::name(&d, &s.what), t.bytes(d.parts[i].size as f64), t.bytes(s.size as f64)));
                }
            }
            for s in l.segs.iter().filter(|s| s.is(Role::Windows) || s.is(Role::Data)) {
                line(ui, "Plus", P.ok, &format!("Cria {} ({})", bar::name(&d, &s.what), t.bytes(s.size as f64)));
            }
            ui.add_space(8.0);
            if !lost.is_empty() {
                ui::check(ui, &mut self.understood, "Entendi: o que está nas partições apagadas não volta.");
                ui.add_space(8.0);
            }
            ui.horizontal(|ui| {
                no = ui::button(ui, "Voltar", true).clicked();
                yes = if lost.is_empty() { ui::go(ui, "Download", "Instalar", true) } else { ui::risk(ui, "Trash2", "Apagar e instalar", self.understood) }.clicked();
            });
        });
        if yes || no || m.should_close() {
            self.asking = false;
        }
        yes
    }
}

fn line(ui: &mut Ui, icon: &'static str, tint: egui::Color32, text: &str) {
    ui.horizontal(|ui| {
        ui::icon(ui, icon, 14.0, tint);
        ui.label(RichText::new(text).color(P.text));
    });
}
/// In whole gigabytes.
fn size(ui: &mut Ui, bytes: &mut u64, least: u64, most: u64) {
    let (low, high) = (least.div_ceil(GB), ((most + GB / 2) / GB).max(least.div_ceil(GB)));
    let was = ((*bytes + GB / 2) / GB).clamp(low, high);
    let mut gb = was;
    ui.add_sized(vec2(96.0, 30.0), DragValue::new(&mut gb).range(low..=high).suffix(" GB").speed(1.0));
    // a size that is not a whole number stays until it is touched: all of a space is all of it
    if gb != was {
        *bytes = if gb == high { most } else { (gb * GB).clamp(least, most) };
    }
}

/// Why this disk cannot have DarkOS.
fn usable(d: &Disk) -> Option<&'static str> {
    if d.usb {
        Some("Ligado por USB: o Windows não inicia dele")
    } else if d.size < LEAST + disk::RECOVERY + disk::EFI + 64 * disk::MB {
        Some("Pequeno demais: o DarkOS precisa de 34 GB")
    } else {
        None
    }
}
fn about(d: &Disk) -> String {
    let windows = d.parts.iter().filter(|p| p.windows).count();
    let files = d.parts.iter().filter(|p| p.kind == Kind::Data && !p.windows).count();
    let mut say = vec![];
    match windows {
        0 => {}
        1 => say.push("Tem um Windows instalado".to_string()),
        n => say.push(format!("Tem {n} Windows instalados")),
    }
    match files {
        0 => {}
        1 => say.push("1 partição de arquivos".into()),
        n => say.push(format!("{n} partições de arquivos")),
    }
    if d.parts.iter().any(|p| p.locked) {
        say.push("BitLocker".into());
    }
    if say.is_empty() { if d.parts.is_empty() { "Vazio".into() } else { "Sem arquivos que o Windows leia".into() } } else { say.join("  ·  ") }
}

/// Where the room beside what exists can come from.
fn ways(d: &Disk) -> Vec<Option<usize>> {
    if d.gpt != Some(true) {
        return vec![];
    }
    std::iter::once(None).chain((0..d.parts.len()).map(Some)).filter(|w| Layout::beside(d, *w, LEAST).is_some_and(|l| l.trouble(d).is_none())).collect()
}
fn most_beside(d: &Disk, from: Option<usize>) -> u64 {
    match from {
        None => Layout::beside(d, None, u64::MAX).and_then(|l| l.system().map(|s| s.size)).unwrap_or(LEAST),
        Some(i) => Layout::smallest(&d.parts[i]).map_or(LEAST, |least| d.parts[i].size - least).saturating_sub(disk::RECOVERY + if d.efi().is_some() { 0 } else { disk::EFI + 16 * disk::MB }) / disk::MB * disk::MB,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::tests::pc;

    #[test]
    fn every_size_that_can_be_chosen_can_be_done() {
        let d = pc();
        assert_eq!(ways(&d), [None, Some(2)]);
        for from in ways(&d) {
            let most = most_beside(&d, from);
            for size in [LEAST, 60 * GB, most / 2, most] {
                let l = Layout::beside(&d, from, size).unwrap();
                assert_eq!(l.trouble(&d), None);
                assert!(l.lost(&d).is_empty());
            }
        }
    }

    #[test]
    fn a_pc_with_windows_is_not_offered_to_be_erased_first() {
        let mut p = Pick::default();
        p.set(vec![pc()], false);
        assert!(p.mode == Mode::Beside && p.chosen().is_some_and(|(d, l)| l.lost(&d).is_empty()));
        p.set(vec![Disk { usb: true, ..pc() }], false);
        assert!(p.chosen().is_none());
        p.set(vec![Disk { parts: vec![], gpt: None, ..pc() }], false);
        assert!(p.mode == Mode::Whole && p.chosen().is_some_and(|(_, l)| l.wipe));
        p.set(vec![], false);
        assert!(p.chosen().is_none());
    }

    /// With the mouse, as a person would.
    #[test]
    fn the_edge_can_be_pulled() {
        use crate::host::{self, App};
        use eframe::egui::{Event, Modifiers, PointerButton};
        struct Screen(Pick);
        impl App for Screen {
            fn ui(&mut self, ui: &mut Ui) {
                let r = ui.ctx().content_rect();
                self.0.show(ui, &I18n::new(dh_core::i18n::Lang::Pt), r, false);
            }
            fn done(&self) -> bool {
                false
            }
        }
        let (ctx, mut c, mut n) = (host::context(), crate::raster::Canvas::new(1280, 800), 0.0);
        let mut s = Screen(Pick::default());
        s.0.set(vec![Disk { parts: vec![], gpt: None, ..pc() }], false);
        s.0.split = true;
        let mut pass = |s: &mut Screen, events| {
            n += 0.02;
            host::pass(&ctx, &mut c, s, events, n, 1.0);
        };
        for _ in 0..5 {
            pass(&mut s, vec![]);
        }
        let grip = ctx.read_response(Id::unique("edge")).expect("the edge is there").rect.center();
        let was = s.0.system;
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        pass(&mut s, vec![Event::PointerMoved(grip)]);
        pass(&mut s, vec![button(grip, true)]);
        for x in 1..=20 {
            pass(&mut s, vec![Event::PointerMoved(grip + vec2(5.0 * x as f32, 0.0))]);
        }
        pass(&mut s, vec![button(grip + vec2(100.0, 0.0), false)]);
        assert!(s.0.system > was + 5 * GB, "{was} {}", s.0.system);
        // back, on a slow PC: everything between two pictures
        let (grip, was) = (ctx.read_response(Id::unique("edge")).expect("the edge is there").rect.center(), s.0.system);
        pass(&mut s, vec![Event::PointerMoved(grip)]);
        let mut all = vec![button(grip, true), Event::PointerMoved(grip - vec2(100.0, 0.0))];
        while !all.is_empty() {
            pass(&mut s, host::next_events(&mut all));
        }
        pass(&mut s, vec![Event::PointerMoved(grip - vec2(200.0, 0.0))]);
        pass(&mut s, vec![button(grip - vec2(200.0, 0.0), false)]);
        assert!(s.0.system < was - 10 * GB, "{was} {}", s.0.system);
    }
}
