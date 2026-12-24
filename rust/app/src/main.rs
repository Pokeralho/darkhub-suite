#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! DarkHub Suite, native Rust edition. PARITY.md lists what is ported from the Electron edition.
mod app;
#[cfg(debug_assertions)]
mod film;
mod home;
mod shell;
mod update;

use eframe::egui;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `DarkHub --shot <page> <file.png> [seconds] [tab]`: opens on a page, saves one picture and quits (layout checks)
    let shot = (args.first().map(String::as_str) == Some("--shot") && args.len() >= 3).then(|| app::Shot {
        page: args[1].clone(),
        file: args[2].clone().into(),
        after: args.get(3).and_then(|s| s.parse().ok()).unwrap_or(4.0),
        tab: args.get(4).cloned(),
        asked: false,
    });
    // the uninstaller, after closing the app: temporary low latency settings go back to what they were,
    // and the browsers stop calling the vault
    #[cfg(feature = "dh_optimizer")]
    if args.first().map(String::as_str) == Some("--give-back") {
        dh_optimizer::latency::give_back(std::time::Duration::from_secs(120));
        #[cfg(feature = "dh_tools")]
        dh_tools::leave_browsers();
        return Ok(());
    }
    // `--page <id>`: where to start (used when reopening as administrator)
    let page = (args.first().map(String::as_str) == Some("--page")).then(|| args.get(1).cloned()).flatten();
    // `darkhub://hub/install?id=<package>`: the "Install in DarkHub" button of the site. It only opens the preview
    let link = args.first().and_then(|a| shell::package(a));
    let page = if link.is_some() { Some("presets".into()) } else { page };
    let tray = args.iter().any(|a| a == "--tray");
    // no OpenGL 2 (Windows without a graphics driver, virtual machine): draws through libEGL.dll (ANGLE), which uses Direct3D
    let software = std::env::var_os(SOFTWARE).is_some();
    if shot.is_none() {
        if !shell::first_copy((page.is_some() && link.is_none()) || software, link.as_deref()) {
            return Ok(());
        }
        shell::log_crashes();
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../build/icon.png")).ok();
    let mut vp = egui::ViewportBuilder::default().with_title("DarkHub").with_inner_size(SIZE).with_min_inner_size([960.0, 600.0]).with_decorations(false).with_resizable(true).with_visible(!tray);
    if let Some(i) = icon {
        vp = vp.with_icon(i);
    }
    let opts = eframe::NativeOptions { viewport: vp, centered: true, ..Default::default() };
    let r = eframe::run_native("DarkHub Native", opts, Box::new(|cc| Ok(Box::new(app::App::new(cc, shot, page, link, tray)))));
    if r.is_err() && !software {
        // a new process: a program can have only one window loop in its life
        if let Ok(exe) = std::env::current_exe() {
            if std::process::Command::new(exe).args(&args).env(SOFTWARE, "1").spawn().is_ok() {
                return Ok(());
            }
        }
    }
    r
}

pub const SIZE: [f32; 2] = [1366.0, 820.0];
/// Read by the patched eframe (patches/eframe).
const SOFTWARE: &str = "DARKHUB_EGL";
