//! The parts of Windows that a custom image took out: which ones are gone, and each one back with a click.
use crate::pieces::{self, Card, card, many};
use crate::restore::{self, Part, State};
use crate::{Live, explain};
use dh_core::i18n::I18n;
use dh_core::theme::P;
use dh_core::ui::{self, Job};
use dh_core::work::Stream;
use dh_core::{activity, sys};
use eframe::egui::{self, Color32, Label, RichText, Ui};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// Ready after a restart, or why it failed.
type Done = Result<bool, String>;
enum News {
    Starts(&'static str),
    Ends(&'static str, Done),
}

#[derive(Default)]
pub struct Components {
    /// None: not read yet. What was read stays while it is read again.
    states: Option<Result<HashMap<&'static str, State>, String>>,
    read: Job<Result<HashMap<&'static str, State>, String>>,
    /// Something changed since it was read.
    stale: bool,
    ask: Vec<&'static str>,
    /// What is asked, and then done, is to take it out.
    out: bool,
    work: Stream<News>,
    /// What the round is made of.
    round: Vec<&'static str>,
    now: Option<&'static str>,
    done: HashMap<&'static str, Done>,
    /// What the installer said last.
    live: Option<Live>,
    after: Arc<AtomicBool>,
    pick: ui::Ask<PathBuf>,
    iso: Option<PathBuf>,
    not_iso: bool,
}

/// A restoration that was cut left Windows Update on. What fails here stays recorded for the next start.
pub fn give_back() {
    std::thread::spawn(|| if restore::wu_left() && sys::elevated() { restore::wu_back() } else { Ok(()) });
}

const GROUPS: [(&str, &str, &str); 4] = [("media", "Mídia", "Media"), ("apps", "Dia a dia", "Everyday"), ("gaming", "Jogos", "Games"), ("system", "Sistema", "System")];
fn icon(id: &str) -> &'static str {
    match id {
        "wmp-legacy" | "media-player" => "PlayCircle",
        "mediaplayback" | "codec-av1" | "codec-vp9" => "Film",
        "photos" | "codec-heif" | "codec-raw" => "Image",
        "camera" => "Camera",
        "codec-webmedia" => "Music",
        "calculator" => "Calculator",
        "notepad" | "notepad-legacy" => "FileText",
        "paint" => "Palette",
        "snipping" => "ScreenRegion",
        "terminal" | "wmic" => "Terminal",
        "clock" => "Clock",
        "sticky" => "Edit3",
        "xbox" => "Gamepad2",
        "gamebar" => "Overlay",
        "xbox-identity" => "User",
        "directplay" => "Joystick",
        "store" => "Bag",
        "winget" => "Package",
        "netfx3" => "Layers",
        "print-pdf" | "fax-scan" => "Printer",
        "ps-ise" => "Code",
        "openssh-client" => "Key",
        "sandbox" => "AppWindow",
        "steps-recorder" => "Camera",
        "ie-mode" => "Globe",
        "handwriting" => "Edit3",
        "speech" => "Mic",
        "math" => "Calculator",
        "work-folders" => "FolderOpen",
        "print-internet" => "Printer",
        "rdc" => "RefreshCw",
        "openssh-server" => "Key",
        _ => "Puzzle",
    }
}
fn name(t: &I18n, p: &'static Part) -> String {
    let k = format!("rstx.item.{}", p.id);
    let n = t.t(&k);
    if n == k { p.label.clone() } else { n.into() }
}
fn why(t: &I18n, e: &str) -> String {
    match restore::reason(e) {
        "source" => t.tx("O Windows Update não entregou os arquivos. Use uma ISO do Windows da mesma versão.", "Windows Update did not deliver the files. Use a Windows ISO of the same version.").into(),
        "wsus" => t.tx("Uma política deste PC manda buscar atualizações num servidor da empresa, que não tem o arquivo.", "A policy on this PC sends updates to a company server that does not have the file.").into(),
        "offered" => t.t("rstx.state.unavailable").into(),
        "winget" => t.t("rstx.err.needsWinget").into(),
        _ => explain(t, e),
    }
}
/// What the history says of a round.
fn history<'a>(t: &'a I18n, out: bool, good: &[&str]) -> (&'a str, String) {
    let names: Vec<String> = restore::parts().iter().filter(|p| good.contains(&p.id.as_str())).map(|p| name(t, p)).collect();
    (if out { t.tx("Partes tiradas do Windows", "Parts taken out of Windows") } else { t.tx("Partes do Windows trazidas de volta", "Parts of Windows brought back") }, names.join(", "))
}
fn lost(s: Option<&State>) -> bool {
    matches!(s, Some(State::Missing | State::Gone))
}
/// The store programs need winget: it goes first.
fn order(ids: &mut [&'static str]) {
    ids.sort_by_key(|i| (*i != "winget", *i != "store"));
}

impl Components {
    /// Asks before it brings one back.
    pub fn restore(&mut self, id: &'static str) {
        if !self.work.running() {
            (self.ask, self.out) = (vec![id], false);
        }
    }

    /// True: winget came back.
    pub fn listen(&mut self, t: &I18n) -> bool {
        if let Some(r) = self.read.poll() {
            self.states = Some(r.unwrap_or_else(|()| Err(String::new())));
            if !self.work.running() && !self.stale {
                self.done.retain(|_, r| *r != Ok(false)); // from here on what Windows says counts
            }
        }
        if let Some(d) = self.pick.poll() {
            self.not_iso = restore::iso_source(&d).is_none();
            self.iso = (!self.not_iso).then_some(d);
        }
        let was = self.work.running();
        for n in self.work.poll() {
            match n {
                News::Starts(id) => self.now = Some(id),
                News::Ends(id, r) => _ = self.done.insert(id, r),
            }
        }
        if was && !self.work.running() {
            if let Some(id) = self.now.take().filter(|_| self.work.died()) {
                self.done.insert(id, Err(String::new()));
            }
            let good: Vec<&str> = self.round.iter().filter(|i| matches!(self.done.get(*i), Some(Ok(_)))).copied().collect();
            if !good.is_empty() {
                let (title, names) = history(t, self.out, &good);
                activity::add("setuphub", title, &names);
            }
            self.stale = true;
            return good.contains(&"winget");
        }
        false
    }

    pub fn actions(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.work.running();
        let reading = self.read.running();
        if (reading || !busy) && ui::again(ui, t, reading) {
            self.read.start(ui.ctx(), restore::detect);
        }
        let said = self.iso.as_ref().map(|p| format!("ISO {}", p.display()));
        if ui::act(ui, "Disc", said.as_deref().unwrap_or(t.tx("Usar uma ISO", "Use an ISO")), !busy).on_hover_text(t.tx("Para PCs sem internet: abra a ISO do Windows com dois cliques e escolha a unidade dela. Sem ISO, os arquivos vêm do Windows Update.", "For PCs without internet: open the Windows ISO with a double click and choose its drive. Without an ISO the files come from Windows Update.")).clicked() {
            let title = t.t("rstx.iso.pick").to_string();
            self.pick.open(ui.ctx(), move |d| d.set_title(title).pick_folder());
        }
    }

    pub fn show(&mut self, ui: &mut Ui, t: &I18n) {
        let busy = self.work.running();
        if (self.states.is_none() || self.stale) && !self.read.running() && !busy {
            self.stale = false;
            self.read.start(ui.ctx(), restore::detect);
        }
        if self.not_iso {
            ui::notice(ui, P.warn, t.tx("Esta pasta não é uma ISO do Windows aberta (falta sources\\sxs).", "This folder is not an open Windows ISO (sources\\sxs is missing)."));
        }
        let none = HashMap::new();
        let error = self.states.as_ref().and_then(|s| s.as_ref().err()).map(|e| format!("{} {}", t.t("rstx.err.read"), explain(t, e)));
        let states = self.states.as_ref().and_then(|s| s.as_ref().ok()).unwrap_or(&none);
        let missing: Vec<&'static str> = restore::parts().iter().map(|p| p.id.as_str()).filter(|id| lost(states.get(id)) && !matches!(self.done.get(id), Some(Ok(_)))).collect();
        let offered = states.values().filter(|s| !matches!(s, State::Unavailable | State::Unknown)).count();
        let here = states.values().filter(|s| **s == State::Installed).count();
        let (mut ask, mut out) = (std::mem::take(&mut self.ask), self.out);
        if busy {
            self.round(ui, t);
        } else if let Some(e) = &error {
            if ui::waiting(ui, t, Some(e), 0, 0.0) {
                self.states = None;
            }
            return;
        } else if states.is_empty() {
            pieces::hero(ui, ui::here(ui.ctx()).tint, "Puzzle", None, t.tx("Vendo o que falta neste Windows", "Looking for what this Windows is missing"), t.tx("Pode levar até um minuto.", "It can take up to a minute."), |ui| _ = ui::spinner(ui));
        } else {
            let share = (here as f32 / offered.max(1) as f32, format!("{here}/{offered}"));
            let (title, line) = match missing.len() {
                0 => (t.tx("Este Windows está completo", "This Windows is complete").to_string(), t.tx("Nada para trazer de volta.", "Nothing to bring back.")),
                n => (many(n, t.tx("Falta 1 parte neste Windows", "This Windows is missing 1 part"), t.tx("Faltam {n} partes neste Windows", "This Windows is missing {n} parts")), t.tx("Cada uma volta com um clique, direto da Microsoft.", "Each one comes back with a click, straight from Microsoft.")),
            };
            pieces::hero(ui, if missing.is_empty() { P.ok } else { ui::here(ui.ctx()).tint }, "Puzzle", Some((share.0, &share.1)), &title, line, |ui| {
                if !missing.is_empty() && ui::go(ui, "Restore", &many(missing.len(), t.tx("Trazer de volta", "Bring it back"), t.tx("Trazer as {n} de volta", "Bring all {n} back")), true).clicked() {
                    ask.clone_from(&missing);
                    out = false;
                }
            });
        }
        if states.values().any(|s| *s == State::Unknown) {
            ui.add_space(4.0);
            ui::notice(ui, P.warn, t.tx("O Windows não disse como estão algumas partes. O serviço Instalador de Módulos do Windows pode estar desligado: sem ele não dá para ler nem trazer de volta.", "Windows did not say how some parts are. The Windows Modules Installer service may be off: without it they cannot be read or brought back."));
        }
        for p in restore::parts() {
            if let Some(Err(e)) = self.done.get(p.id.as_str()) {
                ui.horizontal(|ui| {
                    ui::icon(ui, "AlertTriangle", 14.0, P.bad);
                    ui.add(Label::new(RichText::new(format!("{}: {}", name(t, p), why(t, e))).size(12.5).color(P.soft)).wrap());
                });
            }
        }
        for (g, pt, en) in GROUPS {
            ui.add_space(8.0);
            ui::section(ui, t.tx(pt, en));
            // what is missing first: that is what the page is for
            let mut l: Vec<&'static Part> = restore::parts().iter().filter(|p| p.group == g).collect();
            l.sort_by_key(|p| (!lost(states.get(p.id.as_str())), states.get(p.id.as_str()) == Some(&State::Unavailable)));
            ui::grid(ui, 280.0, l.len(), |ui, n| {
                let id = l[n].id.as_str();
                let (title, (line, tone)) = (name(t, l[n]), self.line(t, id, states.get(id)));
                let can = lost(states.get(id)) && !busy && !matches!(self.done.get(id), Some(Ok(_)));
                // what is here can go too: whoever turned it on can turn it off
                let goes = l[n].switches() && states.get(id) == Some(&State::Installed) && !busy && !matches!(self.done.get(id), Some(Ok(_)));
                let c = Card { tone: Some(tone), still: !can && !goes, busy: self.now == Some(id), mark: if can { Some((t.tx("Trazer", "Bring back"), P.corona)) } else { goes.then_some((t.tx("Tirar", "Take out"), P.muted)) }, ..Card::new(icon(id), if can || self.now == Some(id) { ui::here(ui.ctx()).tint } else { P.muted }, &title, &line) };
                if card(ui, c).clicked() && (can || goes) {
                    (ask, out) = (vec![id], goes);
                }
            });
        }
        (self.ask, self.out) = (ask, out);
        self.question(ui, t);
    }

    fn line(&self, t: &I18n, id: &'static str, s: Option<&State>) -> (String, Color32) {
        let busy = self.work.running();
        let (s, c) = match (self.done.get(id), s) {
            _ if self.now == Some(id) => (if self.out { t.tx("Tirando", "Taking it out") } else { t.tx("Trazendo de volta", "Bringing it back") }, P.corona),
            (Some(Ok(true)), _) => (t.tx("Reinicie o PC para concluir", "Restart the PC to finish"), P.warn),
            (Some(Err(_)), Some(State::Installed)) => (t.tx("Não saiu", "Was not taken out"), P.bad),
            (Some(Err(_)), _) => (t.tx("Não voltou", "Did not come back"), P.bad),
            (Some(Ok(false)), _) if self.out => (t.tx("Tirado", "Taken out"), P.muted),
            (Some(Ok(false)), _) => (t.t("rstx.done"), P.ok),
            _ if busy && self.round.contains(&id) => (t.t("rstx.queued"), P.soft),
            (_, Some(State::Installed)) => (t.t("rstx.state.installed"), P.ok),
            (_, Some(State::Missing)) => (t.tx("Falta neste Windows", "Missing here"), P.warn),
            (_, Some(State::Gone)) => (t.tx("Tirado da imagem", "Taken out of the image"), P.warn),
            (_, Some(State::Pending)) => (t.tx("Reinicie o PC para concluir", "Restart the PC to finish"), P.warn),
            (_, Some(State::Unavailable)) => (t.t("rstx.state.unavailable"), P.muted),
            (_, Some(State::Unknown)) => (t.t("rstx.state.unknown"), P.muted),
            (_, None) => (t.tx("Lendo", "Reading"), P.muted),
        };
        (s.into(), c)
    }

    fn round(&self, ui: &mut Ui, t: &I18n) {
        let (done, all) = (self.round.iter().filter(|i| self.done.contains_key(*i)).count(), self.round.len());
        let what = self.now.and_then(|id| restore::parts().iter().find(|p| p.id == id)).map_or(String::new(), |p| name(t, p));
        let said = self.live.as_ref().map(Live::last_line).unwrap_or_default();
        let line = if said.is_empty() { t.tx("Partes do Windows podem levar de 10 a 30 minutos. Você pode continuar usando o PC.", "Parts of Windows can take 10 to 30 minutes. You can go on using the PC.") } else { &said };
        pieces::hero(ui, ui::here(ui.ctx()).tint, "Puzzle", Some((done as f32 / all.max(1) as f32, &format!("{done}/{all}"))), &format!("{} {what}", if self.out { t.tx("Tirando:", "Taking out:") } else { t.tx("Trazendo de volta:", "Bringing back:") }), line, |ui| {
            let ending = self.after.load(Relaxed);
            if done + 1 < all && ui::act(ui, "StopFill", if ending { t.tx("Para depois desta", "Stops after this one") } else { t.tx("Parar depois desta", "Stop after this one") }, !ending).clicked() {
                self.after.store(true, Relaxed);
            }
        });
    }

    fn question(&mut self, ui: &Ui, t: &I18n) {
        if self.ask.is_empty() {
            return;
        }
        let names: Vec<String> = self.ask.iter().filter_map(|id| restore::parts().iter().find(|p| p.id == *id)).map(|p| name(t, p)).collect();
        let m = ui::modal(ui.ctx(), egui::Id::unique("rst-ask")).show(ui.ctx(), |ui| {
            ui.set_width(460.0);
            if self.out {
                ui::section(ui, &t.tx("Tirar {x} deste Windows?", "Take {x} out of this Windows?").replace("{x}", &names[0]));
                ui::help(ui, t.tx("Programas que usam esta parte param de funcionar. Ela volta por aqui quando você quiser.", "Programs that use this part stop working. It comes back from here whenever you want."));
                ui.add_space(8.0);
                return ui.horizontal(|ui| (ui::risk(ui, "Trash2", t.tx("Tirar", "Take out"), true).clicked(), ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked())).inner;
            }
            ui::section(ui, &many(names.len(), &t.tx("Trazer {x} de volta?", "Bring {x} back?").replace("{x}", &names[0]), t.tx("Trazer {n} partes de volta?", "Bring {n} parts back?")));
            if names.len() > 1 {
                ui.add(Label::new(names.join(", ")).wrap());
            }
            ui::help(ui, t.tx("Os arquivos vêm da Microsoft. Se o Windows Update estiver desligado, ele fica ligado só enquanto isso.", "The files come from Microsoft. If Windows Update is off, it is on only meanwhile."));
            ui.add_space(8.0);
            ui.horizontal(|ui| (ui::go(ui, "Restore", t.tx("Trazer de volta", "Bring back"), true).clicked(), ui::button(ui, t.tx("Cancelar", "Cancel"), true).clicked())).inner
        });
        let (yes, no) = m.inner;
        if yes {
            self.start(ui.ctx());
        } else if no || m.should_close() {
            self.ask.clear();
        }
    }

    fn start(&mut self, ctx: &egui::Context) {
        let mut ids = std::mem::take(&mut self.ask);
        order(&mut ids);
        let live = Live { ctx: ctx.clone(), text: Arc::default(), stop: Arc::default() };
        self.after = Arc::default();
        self.done.retain(|i, _| !ids.contains(i));
        (self.round, self.live) = (ids.clone(), Some(live.clone()));
        let out_now = self.out;
        let (after, sxs) = (self.after.clone(), self.iso.as_deref().and_then(restore::iso_source));
        self.work.start(ctx, move |out| {
            for p in ids.iter().filter_map(|id| restore::parts().iter().find(|p| p.id == *id)) {
                if after.load(Relaxed) {
                    break;
                }
                out.send(News::Starts(&p.id));
                let r = if out_now { restore::remove(p) } else { restore::install(p, sxs.as_deref().filter(|_| p.iso_source), &live) };
                out.send(News::Ends(&p.id, r));
            }
        });
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;
    #[test]
    fn every_part_has_its_group_its_icon_and_an_order() {
        for p in restore::parts() {
            assert!(GROUPS.iter().any(|g| g.0 == p.group) && ui::has_icon(icon(&p.id)) && icon(&p.id) != "Puzzle", "{}", p.id);
        }
        let mut l = ["photos", "store", "netfx3", "winget"];
        order(&mut l);
        assert_eq!(l, ["winget", "store", "photos", "netfx3"]);
    }
    #[test]
    fn the_history_tells_taking_out_from_bringing_back() {
        let t = I18n::new(Lang::En);
        let calculator = restore::parts().iter().find(|p| p.id == "calculator").unwrap();
        assert_eq!(history(&t, true, &["calculator"]), ("Parts taken out of Windows", name(&t, calculator)));
        assert_eq!(history(&t, false, &["calculator"]).0, "Parts of Windows brought back");
    }
    #[test]
    fn a_card_says_the_last_thing_that_happened() {
        let t = I18n::new(Lang::Pt);
        let mut c = Components::default();
        assert_eq!(c.line(&t, "photos", None).0, "Lendo");
        assert_eq!(c.line(&t, "photos", Some(&State::Gone)).1, P.warn);
        c.done.insert("photos", Err("0x800f0950".into()));
        assert_eq!(c.line(&t, "photos", Some(&State::Missing)).0, "Não voltou");
        c.now = Some("photos");
        assert_eq!(c.line(&t, "photos", Some(&State::Missing)).0, "Trazendo de volta");
        (c.now, c.out) = (Some("netfx3"), true);
        assert_eq!(c.line(&t, "netfx3", Some(&State::Installed)).0, "Tirando");
        c.now = None;
        c.done.insert("netfx3", Ok(false));
        assert_eq!(c.line(&t, "netfx3", Some(&State::Installed)).0, "Tirado");
        c.done.insert("netfx3", Err(String::new()));
        assert_eq!(c.line(&t, "netfx3", Some(&State::Installed)).0, "Não saiu");
        c.restore("winget");
        assert_eq!((c.ask.as_slice(), c.out), (["winget"].as_slice(), false));
        // it came back: what was read before stays on the screen until Windows is asked again
        c.states = Some(Ok(HashMap::from([("photos", State::Missing)])));
        for (id, back) in [("winget", true), ("photos", false)] {
            (c.now, c.round, c.stale) = (None, vec![id], false);
            c.work.start(&egui::Context::default(), move |out| _ = out.send(News::Ends(id, Ok(false))));
            let mut winget = false;
            while !c.stale {
                winget |= c.listen(&t);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert_eq!(winget, back);
        }
        assert!(c.states.is_some() && c.done.get("photos") == Some(&Ok(false)));
    }
}
