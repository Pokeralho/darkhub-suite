//! A hotkey with what is written on the keys here. What is kept has the names of the American keyboard, where the Ç is a `;`.
use windows::Win32::UI::Input::KeyboardAndMouse::{MAPVK_VK_TO_CHAR, MapVirtualKeyW};

/// The keys whose sign changes with the keyboard. `Abnt/` is only on the Brazilian one.
const SIGNS: [(u32, &str); 12] = [(0xBD, "-"), (0xBB, "="), (0xBC, ","), (0xBE, "."), (0xBF, "/"), (0xBA, ";"), (0xDE, "'"), (0xDB, "["), (0xDD, "]"), (0xDC, "\\"), (0xC0, "`"), (0xC1, "Abnt/")];

pub fn shown(name: &str) -> String {
    label(name, &|k| {
        // SAFETY: only asks the keyboard layout; the highest bit marks an accent that waits for its letter
        let c = unsafe { MapVirtualKeyW(k, MAPVK_VK_TO_CHAR) } & 0x7FFF_FFFF;
        char::from_u32(c).filter(|c| *c > ' ' && *c != '+') // the keys of a hotkey are separated by +
    })
}
fn label(name: &str, written: &dyn Fn(u32) -> Option<char>) -> String {
    let one = |p: &str| SIGNS.iter().find(|k| k.1 == p).and_then(|k| written(k.0)).map_or_else(|| p.to_string(), String::from);
    name.split('+').map(one).collect::<Vec<_>>().join("+")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shows_what_is_written_on_the_key() {
        let br = |k| match k { 0xBA => Some('Ç'), 0xBF => Some(';'), 0xC1 => Some('/'), _ => None };
        assert_eq!(["Ctrl+;", "Alt+/", "Ctrl+Abnt/", "Num.", "Ctrl+Shift+F12", "Ctrl+[", ""].map(|n| label(n, &br)), ["Ctrl+Ç", "Alt+;", "Ctrl+/", "Num.", "Ctrl+Shift+F12", "Ctrl+[", ""]);
    }
}
