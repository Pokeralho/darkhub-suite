#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! DarkHub Files: the file explorer of DarkHub. It runs with the rights of the person, never as administrator: what it opens,
//! copies and deletes is theirs.
mod app;
mod disk;
mod inner;
mod loose;
mod one;
mod pack;
mod shell;
mod swift;
mod task;
mod tell;
mod view;

use dh_core::window::SOFTWARE;
use eframe::egui;
use std::path::PathBuf;

/// `DarkHubFiles --shot <folder or ""> <file.png> [seconds] [words]`: one picture, out of sight, and it ends (layout checks).
/// Words: `grid`, `huge`, `large`, `small`, `tiles`, `parts`, `kinds`, `lock`, `copying`, `leave`, `first` (the first file is chosen), `find:<text>`, `menu`.
pub struct Shot {
    file: PathBuf,
    after: f64,
    words: Vec<String>,
    asked: bool,
}

fn main() -> eframe::Result {
    dh_core::sys::keep_com();
    // a reader without a card is no reason for Windows to open a window about it
    unsafe { windows::Win32::System::Diagnostics::Debug::SetErrorMode(windows::Win32::System::Diagnostics::Debug::SEM_FAILCRITICALERRORS) };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let shot = (args.first().map(String::as_str) == Some("--shot") && args.len() >= 3).then(|| Shot { file: args[2].clone().into(), after: args.get(3).and_then(|s| s.parse().ok()).unwrap_or(2.0), words: args.iter().skip(4).cloned().collect(), asked: false });
    let open: Vec<String> = if shot.is_some() { args.get(1).filter(|s| !s.is_empty()).cloned().into_iter().collect() } else {
        // from where it was started, before that place changes
        args.iter().map(|a| if a.starts_with("/select,") { a.clone() } else { disk::place(a, std::env::current_dir().ok().as_deref()).filter(|_| !a.to_lowercase().starts_with("shell:")).map_or_else(|| a.clone(), |p| p.display().to_string()) }).collect()
    };
    let software = std::env::var_os(SOFTWARE).is_some();
    if shot.is_none() {
        if !one::first(&open) {
            return Ok(());
        }
        // the folder it was started from must be free to be moved or deleted
        if let Some(root) = std::env::var_os("SystemRoot") {
            let _ = std::env::set_current_dir(PathBuf::from(root).join("System32"));
        }
    }
    let mut vp = egui::ViewportBuilder::default().with_title("DarkHub Files").with_app_id("DarkHub.Files").with_inner_size([1180.0, 740.0]).with_min_inner_size([640.0, 420.0]).with_decorations(false).with_resizable(true).with_drag_and_drop(false);
    if let Ok(i) = eframe::icon_data::from_png_bytes(include_bytes!("../icon.png")) {
        vp = vp.with_icon(i);
    }
    if shot.is_some() {
        vp = vp.with_active(false).with_taskbar(false).with_position([-30_000.0, -30_000.0]);
        if let Some(size) = std::env::var("DARKHUB_SIZE").ok().and_then(|s| s.split_once('x').and_then(|(w, h)| Some([w.parse::<f32>().ok()?, h.parse().ok()?]))) {
            vp = vp.with_inner_size(size);
        }
    }
    let opts = eframe::NativeOptions { viewport: vp, centered: shot.is_none(), ..Default::default() };
    // what is relative was resolved: the next one starts somewhere else
    let args = if shot.is_some() { args } else { open.clone() };
    let r = eframe::run_native("DarkHub Files", opts, Box::new(|cc| Ok(Box::new(app::App::new(cc, shot, open)))));
    if r.is_err() && !software && let Ok(exe) = std::env::current_exe() {
        // Windows without OpenGL 2: a new process, that draws through Direct3D
        one::give_way();
        if std::process::Command::new(exe).args(&args).env(SOFTWARE, "1").spawn().is_ok() {
            return Ok(());
        }
    }
    r
}

/// On every frame: what was asked for, and then the picture.
fn take_shot(app: &mut app::App, ctx: &egui::Context) {
    let Some(s) = &mut app.shot else { return };
    ctx.request_repaint();
    let (time, half) = (ctx.input(|i| i.time), s.after / 2.0);
    if time > half && !s.words.is_empty() && !s.asked {
        for w in std::mem::take(&mut s.words) {
            match w.as_str() {
                "grid" => app.tab().order.view = disk::View::Medium,
                "huge" => app.tab().order.view = disk::View::Huge,
                "large" => app.tab().order.view = disk::View::Large,
                "small" => app.tab().order.view = disk::View::List,
                "tiles" => app.tab().order.view = disk::View::Tiles,
                "parts" => app.act(app::Act::Group(Some(disk::By::Time)), ctx),
                "kinds" => app.act(app::Act::Group(Some(disk::By::Kind)), ctx),
                "lock" => app.ask_word(pack::Work::Out("C:\\Notas.zip".into(), pack::To::Folder), false),
                "first" => app.tab().choose(0),
                "file" => {
                    let n = (0..app.here().shown.len()).find(|n| app.here().at(*n).is_some_and(|e| !e.dir));
                    app.tab().choose(n.unwrap_or(0));
                }
                "copying" => for n in 0..2u64 {
                    let t = std::sync::Arc::new(task::Talk::new(|| {}));
                    t.begin([task::What::Copy, task::What::Move][n as usize], Some("D:\\Jogos".into()));
                    t.item(format!("arquivo grande {n}.pak"));
                    std::mem::forget(t.clone());
                    t.hold.store(n == 1, std::sync::atomic::Ordering::Relaxed);
                    let k = t.clone();
                    std::thread::spawn(move || (3..30).for_each(|s| {
                        std::thread::sleep(std::time::Duration::from_millis(300));
                        k.progress(s as f32 / 40.0, (s << 27, 40 << 27), (s, 40));
                    }));
                    app.tasks.push(t);
                },
                "leave" => (app.leave, app.busy) = (true, 1),
                "rename" => app.act(app::Act::Rename, ctx),
                "hide" => app.act(app::Act::Hidden, ctx),
                "tabs" => {
                    let d = app.here().dir.clone();
                    app.act(app::Act::Tab(None), ctx);
                    app.act(app::Act::Tab(d.and_then(|d| d.parent().map(Into::into))), ctx);
                    app.act(app::Act::Pick(0), ctx);
                }
                _ => if let Some(f) = w.strip_prefix("find:") {
                    app.tab().find = f.into();
                    app.sifted();
                    app.act(app::Act::Deep, ctx);
                },
            }
        }
        return;
    }
    if s.asked || time < s.after {
        return;
    }
    s.asked = true;
    let (file, ctx2) = (s.file.clone(), ctx.clone());
    ctx.request_screenshot(move |i| {
        if let Err(e) = image::save_buffer(&file, i.as_raw(), i.width() as u32, i.height() as u32, image::ColorType::Rgba8) {
            eprintln!("{e}");
        }
        ctx2.send_viewport_cmd(egui::ViewportCommand::Close);
    });
}
