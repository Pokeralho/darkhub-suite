//! Tools pages: passwords, decryption, auto clicker, developer tools, cleaner and disk map.
mod autoclicker;
mod background;
mod bridge;
mod ciphers;
mod cleaner;
mod clicker;
mod convert;
mod csv;
mod decryption;
mod devtools;
mod diskbin;
mod diskdrives;
mod diskfilter;
mod diskmap;
mod diskplan;
mod diskscan;
mod overlay;
mod passwords;
mod vault;

pub fn pages() -> Vec<(&'static str, Box<dyn dh_core::Page>)> {
    vec![
        ("passwords", Box::<passwords::Page>::default()),
        ("decryption", Box::<decryption::Page>::default()),
        ("autoclicker", Box::<autoclicker::Page>::default()),
        ("cleaner", Box::<cleaner::Page>::default()),
        ("spacesniffer", Box::<diskmap::Page>::default()),
        ("devtools", Box::<devtools::Page>::default()),
    ]
}

/// DarkHub is being uninstalled: the browsers stop calling a program that will not answer.
pub fn leave_browsers() {
    let r = bridge::Registry { root: winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER), dir: dh_core::settings::data_dir().join("vault-bridge") };
    for (b, _) in bridge::BROWSERS {
        let _ = r.unregister(b); // one that fails only leaves the extension without an answer
    }
}

/// Name for screen readers of a control whose text on screen is only its value.
fn named(r: &eframe::egui::Response, name: &str) {
    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
}
