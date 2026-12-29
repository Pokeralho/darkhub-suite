//! The two shortcuts: recorded by pressing them (Esc gives up, Tab moves on, leaving the window stops) and watched while there is
//! something for them to do. The game in front still gets the key.
use dh_core::i18n::I18n;
use dh_core::keyname::shown;
use dh_core::theme::P;
use dh_core::ui;
use eframe::egui::{self, Align, Event, Layout, RichText, Role, Sense, Ui, UiBuilder, WidgetInfo, vec2};
use std::time::Duration;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;

const MODS: [(&str, &[u16]); 4] = [("Ctrl", &[0x11]), ("Alt", &[0x12]), ("Shift", &[0x10]), ("Win", &[0x5B, 0x5C])];
/// The same names as in the other pages.
/// The last two are the keys that only the Brazilian keyboard has, `/` and the point of its number pad.
const KEYS: [(u16, &str); 39] = [
    (0x05, "Mouse4"), (0x06, "Mouse5"), (0x04, "MouseMiddle"), (0x20, "Space"), (0x09, "Tab"), (0x0D, "Enter"), (0x08, "Backspace"), (0x2D, "Insert"), (0x2E, "Delete"), (0x24, "Home"), (0x23, "End"), (0x21, "PageUp"), (0x22, "PageDown"), (0x26, "Up"), (0x28, "Down"), (0x25, "Left"), (0x27, "Right"), (0x14, "CapsLock"), (0x91, "ScrollLock"), (0x13, "Pause"), (0x2C, "PrintScreen"),
    (0x6B, "NumAdd"), (0x6D, "NumSub"), (0x6A, "NumMult"), (0x6F, "NumDiv"), (0x6E, "NumDec"), (0xBD, "-"), (0xBB, "="), (0xBC, ","), (0xBE, "."), (0xBF, "/"), (0xBA, ";"), (0xDE, "'"), (0xDB, "["), (0xDD, "]"), (0xDC, "\\"), (0xC0, "`"), (0xC1, "Abnt/"), (0xC2, "Num."),
];
const ESC: u16 = 0x1B;
const TAB: u16 = 0x09;

fn key(down: &dyn Fn(u16) -> bool) -> Option<(u16, String)> {
    let named = KEYS.iter().find(|k| down(k.0)).map(|k| (k.0, k.1.to_string()));
    named
        .or_else(|| (0x30..=0x39).chain(0x41..=0x5A).find(|k| down(*k)).map(|k| (k, char::from(k as u8).to_string())))
        .or_else(|| (0x70..=0x87).find(|k| down(*k)).map(|k| (k, format!("F{}", k - 0x6F))))
        .or_else(|| (0x60..=0x69).find(|k| down(*k)).map(|k| (k, format!("Num{}", k - 0x60))))
}
fn held(down: &dyn Fn(u16) -> bool) -> Vec<&'static str> {
    MODS.iter().filter(|m| m.1.iter().any(|k| down(*k))).map(|m| m.0).collect()
}

/// A key that writes or moves the cursor, alone or with Shift: it would go off while the person types.
pub fn typing(k: &str) -> bool {
    let k = k.strip_prefix("Shift+").unwrap_or(k);
    k.chars().count() == 1 || k.strip_prefix("Num").is_some_and(|n| n.len() == 1) || ["Space", "Enter", "Backspace", "Tab", "Delete", "Up", "Down", "Left", "Right", "Abnt/"].contains(&k)
}

/// Games and browsers change to full screen with these, whatever is held beside them. The game in front also gets the shortcut.
pub fn full_screen(k: &str) -> bool {
    k.rsplit('+').next() == Some("F11") || k == "Alt+Enter"
}

/// A shortcut to watch for. Going from up to down counts once, and only with exactly these keys beside it.
pub struct Watch {
    key: u16,
    mods: [bool; 4],
    was: bool,
}
impl Watch {
    pub fn new(name: &str) -> Option<Self> {
        let (mods, name) = name.rsplit_once('+').filter(|m| !m.0.is_empty()).map_or((vec![], name), |(m, k)| (m.split('+').collect(), k));
        if mods.iter().any(|m| !MODS.iter().any(|x| x.0 == *m)) {
            return None;
        }
        let key = (1..=0xFE).find(|k| key(&|x| x == *k).is_some_and(|x| x.1 == name))?;
        Some(Self { key, mods: MODS.map(|m| mods.contains(&m.0)), was: true }) // held since before does not count
    }
    pub fn hit(&mut self, down: &dyn Fn(u16) -> bool) -> bool {
        let now = down(self.key);
        let was = std::mem::replace(&mut self.was, now);
        now && !was && MODS.iter().zip(self.mods).all(|(m, want)| m.1.iter().any(|k| down(*k)) == want)
    }
}
pub fn down(k: u16) -> bool {
    // SAFETY: only asks for the state of a key; the lowest bit, pressed since the last question, is not looked at
    unsafe { GetAsyncKeyState(i32::from(k)) < 0 }
}

#[derive(Default, PartialEq, Clone, Copy, Debug)]
enum Phase {
    #[default]
    Off,
    /// What was already held, like the Enter that pressed the button, is not the answer.
    Before,
    Listen,
    /// Until the key goes up it must not press the button again.
    After,
}
#[derive(Default)]
pub struct Recorder {
    phase: Phase,
    which: usize,
}
impl Recorder {
    pub fn on(&self) -> bool {
        self.phase != Phase::Off
    }
    fn step(&mut self, down: &dyn Fn(u16) -> bool) -> Option<String> {
        let k = key(down);
        let any = k.is_some() || down(ESC);
        match self.phase {
            Phase::Before if !any => self.phase = Phase::Listen,
            Phase::After if !any => self.phase = Phase::Off,
            Phase::Listen if any => {
                self.phase = Phase::After;
                let mods = held(down);
                return k.filter(|k| !down(ESC) && (k.0 != TAB || mods.iter().any(|m| *m != "Shift"))).map(|k| mods.into_iter().map(String::from).chain([k.1]).collect::<Vec<_>>().join("+"));
            }
            _ => {}
        }
        None
    }

    /// The hotkey as keycaps: a click records another. Returns the new one; empty when it was removed.
    pub fn field(&mut self, ui: &mut Ui, t: &I18n, which: usize, label: &str, value: &str) -> Option<String> {
        let mine = self.on() && self.which == which;
        let mut got = None;
        let mut preview = String::new();
        if mine {
            if ui.input(|i| i.focused) {
                got = self.step(&down);
                preview = held(&down).join("+");
            } else {
                self.phase = Phase::Off;
            }
            // the keys are for the recorder, not for the button
            ui.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Key { .. } | Event::Text(_))));
            ui.ctx().request_repaint_after(Duration::from_millis(15)); // a quick tap must be seen
        }
        let listening = mine && matches!(self.phase, Phase::Before | Phase::Listen);
        let press = t.tx("Pressione as teclas (Esc cancela)", "Press the keys (Esc cancels)");
        let value = &shown(value);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::click());
        let enabled = ui.is_enabled();
        let none = t.tx("sem atalho", "no hotkey");
        resp.widget_info(|| WidgetInfo::selected(Role::Button, enabled, listening, format!("{label}: {}", if listening { press } else if value.is_empty() { none } else { value })));
        let hot = ui::surface(ui, r, &resp, ui::here(ui.ctx()).tint, listening);
        let mut clear = false;
        ui.scope_builder(UiBuilder::new().max_rect(r.shrink2(vec2(9.0, 4.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
            ui::at_right(ui, |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if !listening && !value.is_empty() {
                    clear = ui::icon_button(ui, "X", &format!("{}: {label}", t.tx("Tirar o atalho", "Remove the hotkey"))).clicked();
                }
                if !listening && r.width() > 215.0 {
                    ui::icon(ui, "Edit3", 14.0, ui::quiet(hot));
                }
            });
            if !listening && !value.is_empty() || !preview.is_empty() {
                // a long one is cut before the button, never under it
                ui.shrink_clip_rect(ui.available_rect_before_wrap().expand2(vec2(8.0, 4.0)));
                ui::keys(ui, if listening { &preview } else { value });
            } else {
                ui.add(egui::Label::new(RichText::new(if listening { press } else { none }).size(12.5).color(if listening { P.corona } else { P.muted })).truncate());
            }
        });
        if listening {
            // arrows and Esc belong to the recorder; Tab still moves on
            ui.memory_mut(|m| m.set_focus_lock_filter(resp.id, egui::EventFilter { tab: false, horizontal_arrows: true, vertical_arrows: true, escape: true }));
        }
        let resp = if listening { resp } else { resp.on_hover_text(format!("{}\n{}", if value.is_empty() { none } else { value }, t.tx("Clique e pressione as teclas novas", "Click and press the new keys"))) };
        if resp.clicked() && !clear {
            resp.request_focus();
            (self.phase, self.which) = if listening { (Phase::Off, which) } else { (Phase::Before, which) };
            ui.ctx().request_repaint();
        }
        if clear { Some(String::new()) } else { got }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_what_is_pressed() {
        let mut r = Recorder { phase: Phase::Before, which: 0 };
        let mut press = |k: &[u16]| (r.step(&|x| k.contains(&x)), r.phase);
        assert_eq!(press(&[0x0D]), (None, Phase::Before), "the Enter that opened it");
        assert_eq!(press(&[]).1, Phase::Listen);
        assert_eq!(press(&[0x11, 0x10]), (None, Phase::Listen), "only modifiers: waits");
        assert_eq!(press(&[0x11, 0x10, 0x7B]), (Some("Ctrl+Shift+F12".into()), Phase::After));
        assert_eq!(press(&[0x7B]), (None, Phase::After));
        assert_eq!(press(&[]).1, Phase::Off);
        for (k, want) in [(&[ESC][..], None), (&[TAB], None), (&[0x10, TAB], None), (&[0x12, TAB], Some("Alt+Tab")), (&[0x2C], Some("PrintScreen")), (&[0x05], Some("Mouse4")), (&[0x5C, 0x65], Some("Win+Num5")), (&[0x51], Some("Q")), (&[0x11, 0xC1], Some("Ctrl+Abnt/")), (&[0xC2], Some("Num."))] {
            let mut r = Recorder { phase: Phase::Listen, which: 0 };
            assert_eq!(r.step(&|x| k.contains(&x)).as_deref(), want);
        }
    }
    #[test]
    fn watches_exactly_what_was_recorded() {
        for (code, n) in KEYS {
            assert_eq!(Watch::new(n).unwrap().key, code, "{n}");
        }
        let mut w = Watch::new("Ctrl+Shift+F8").unwrap();
        assert!((w.key, w.mods) == (0x77, [true, false, true, false]));
        let mut at = |k: &[u16]| w.hit(&|x| k.contains(&x));
        assert!(!at(&[0x11, 0x10, 0x77]), "held since before");
        assert!(!at(&[0x11, 0x10]) && at(&[0x11, 0x10, 0x77]) && !at(&[0x11, 0x10, 0x77]), "once");
        assert!(!at(&[]) && !at(&[0x11, 0x77]) && !at(&[]) && !at(&[0x11, 0x10, 0x12, 0x77]), "with other keys beside it");
        assert!(Watch::new("").is_none() && Watch::new("Ctrl+").is_none() && Watch::new("Foo+F8").is_none());
        assert!(full_screen("F11") && full_screen("Ctrl+F11") && full_screen("Alt+Enter") && !full_screen("F1") && !full_screen("Ctrl+Shift+F8") && !full_screen(""));
        assert!(typing("A") && typing("Shift+1") && typing("Num5") && typing("Abnt/") && typing("Num.") && !typing("Ctrl+A") && !typing("F8") && !typing("NumAdd"));
    }
}
