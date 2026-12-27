//! See rust/PORTING.md.
mod disk;
mod disk_map;
mod disk_page;
mod driver;
mod engine_text;
mod facts;
mod installer;
mod monitor;
mod partition;
mod partition_page;
mod pnp;
mod session;
mod startup;
mod startup_page;
mod stress;
#[cfg(test)]
mod testkit;
mod undo;
mod usb;
mod usb_hub;
mod usb_page;
mod watch;

use dh_core::Page;

/// Menu id and page. Ids come from `dh_core::nav`.
pub fn pages() -> Vec<(&'static str, Box<dyn Page>)> {
    vec![
        ("monitor", Box::<monitor::Page>::default()),
        ("disk-rescue", Box::<disk_page::Page>::default()),
        ("driver", Box::<driver::Page>::default()),
        ("startup", Box::<startup_page::Page>::default()),
        ("usb", Box::<usb_page::Page>::default()),
    ]
}

/// Screen readers get no name from a list or from a search box with only a hint.
fn name(r: &eframe::egui::Response, role: eframe::egui::Role, text: &str) {
    r.widget_info(|| eframe::egui::WidgetInfo::labeled(role, r.enabled(), text));
}
