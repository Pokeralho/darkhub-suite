#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! DarkHub Suite, native Rust edition. PARITY.md lists what is ported from the Electron edition.
mod app;
mod carry;
#[cfg(debug_assertions)]
mod film;
mod guide_page;
mod home;
mod shell;
mod update;
mod welcome;

use dh_core::window::{SIZE, SOFTWARE};
use eframe::egui;

/// The window library asks Windows for the keyboard as a device too. Nothing here uses that, and with it Windows does not call our own
/// listeners (PrintScreen, the Windows key) while DarkHub is in front.
fn deaf() {
    use windows::Win32::UI::Input::{RAWINPUTDEVICE, RIDEV_REMOVE, RegisterRawInputDevices};
    let keyboard = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_REMOVE, ..Default::default() };
    let _ = unsafe { RegisterRawInputDevices(&[keyboard], size_of::<RAWINPUTDEVICE>() as u32) };
}
fn main() -> eframe::Result {
    #[cfg(debug_assertions)]
    let birth = std::time::Instant::now();
    dh_core::sys::only_our_code();
    dh_core::sys::keep_com();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `DarkHub --shot <page> <file.png> [seconds] [tab]`: opens on a page, saves one picture and quits (layout checks)
    let shot = (args.first().map(String::as_str) == Some("--shot") && args.len() >= 3).then(|| app::Shot {
        page: args[1].clone(),
        file: args[2].clone().into(),
        after: args.get(3).and_then(|s| s.parse().ok()).unwrap_or(4.0),
        tab: args.get(4).cloned(),
        asked: false,
    });
    // started by DarkHub itself while it turns the fans of a graphics card
    #[cfg(feature = "dh_hardware")]
    if args.first().map(String::as_str) == Some(dh_hardware::HEIR) {
        if let Some(process) = args.get(1).and_then(|p| p.parse().ok()) {
            dh_hardware::heir(process);
        }
        return Ok(());
    }
    // the uninstaller, after closing the app: temporary low latency settings go back to what they were,
    // and the browsers stop calling the vault
    #[cfg(feature = "dh_optimizer")]
    if args.first().map(String::as_str) == Some("--give-back") {
        #[cfg(feature = "dh_desk")]
        let desk = std::thread::spawn(dh_desk::give_back);
        dh_optimizer::latency::give_back(std::time::Duration::from_secs(120));
        #[cfg(feature = "dh_desk")]
        let _ = desk.join();
        #[cfg(feature = "dh_tools")]
        dh_tools::leave_browsers();
        return Ok(());
    }
    // from the installer, which asked it: `--lang pt-BR`. It also wins over what was there
    let lang = args.iter().position(|a| a == "--lang").and_then(|n| dh_core::choices::language(args.get(n + 1)?));
    // `darkhub://hub/install?id=<package>`: the "Install in DarkHub" button of the site. It only opens the preview
    let link = args.first().and_then(|a| shell::package(a)).or_else(|| shell::order(&args));
    // the installer hands over: DarkHub opens where its window is
    let at = args.iter().position(|a| a == dh_core::window::AT).and_then(|n| dh_core::window::parse(args.get(n + 1)?));
    let tray = args.iter().any(|a| a == "--tray");
    // the first logon of DarkOS: installs what has no driver, the graphics card first of all
    let drivers = args.iter().any(|a| a == shell::DRIVERS);
    // no OpenGL 2 (Windows without a graphics driver, virtual machine): draws through libEGL.dll (ANGLE), which uses Direct3D
    let software = std::env::var_os(SOFTWARE).is_some();
    if shot.is_none() {
        // a development build opens as it is, to be tried without questions
        if !cfg!(debug_assertions) && !dh_core::sys::elevated() {
            if args.iter().any(|a| a == shell::ASKED) {
                shell::no_admin(); // Windows said yes and this copy still is not administrator: asking again would never end
            } else if !shell::call_open(link.as_deref()) {
                let again = link.map_or_else(|| if tray { "--tray".into() } else if drivers { shell::DRIVERS.into() } else { String::new() }, |l| if shell::is_order(&l) { format!("--desk {l}{}", if tray { " --tray" } else { "" }) } else { format!("darkhub://hub/install?id={l}") });
                shell::elevate(&lang.map_or_else(|| again.clone(), |l| format!("{again} --lang {l}")));
            }
            return Ok(());
        }
        if !shell::first_copy(software || args.iter().any(|a| a == shell::AGAIN), link.as_deref()) {
            return Ok(());
        }
        // only now: a copy that was closing wrote its preferences until it ended
        carry::apply(&dh_core::settings::data_dir());
        // where no program of the person can leave a file, and a folder that the installer never has to rename
        if let Some(root) = std::env::var_os("SystemRoot") {
            let _ = std::env::set_current_dir(std::path::Path::new(&root).join("System32"));
        }
        shell::log_crashes();
        if tray {
            shell::wait_for_taskbar();
        }
    }
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../../build/icon.png")).ok();
    let mut vp = egui::ViewportBuilder::default().with_title("DarkHub").with_inner_size(SIZE).with_min_inner_size([960.0, 540.0]).with_decorations(false).with_resizable(true).with_drag_and_drop(false).with_visible(!tray);
    if let Some(i) = icon {
        vp = vp.with_icon(i);
    }
    if shot.is_some() {
        // out of sight and without taking the keyboard: somebody may be using the PC
        vp = vp.with_active(false).with_taskbar(false).with_position([-30_000.0, -30_000.0]);
        // `DARKHUB_SIZE=960x600`
        if let Some(size) = std::env::var("DARKHUB_SIZE").ok().and_then(|s| s.split_once('x').and_then(|(w, h)| Some([w.parse::<f32>().ok()?, h.parse().ok()?]))) {
            vp = vp.with_inner_size(size);
        }
    }
    let opts = eframe::NativeOptions { viewport: vp, centered: shot.is_none(), ..Default::default() };
    let r = eframe::run_native("DarkHub Native", opts, Box::new(|cc| {
        deaf();
        Ok(Box::new(app::App::new(cc, shot, link, tray, drivers, lang, at, #[cfg(debug_assertions)] birth)))
    }));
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
