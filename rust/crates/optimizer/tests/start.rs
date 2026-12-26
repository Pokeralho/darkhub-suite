//! Opening and closing the app with Ultra Low Latency off: a process of its own, with a data folder of its own.
use dh_optimizer::latency::{Order, guard, lock};
use std::time::{Duration, Instant};

#[test]
fn opens_and_closes_without_changing_anything() {
    let dir = std::env::temp_dir().join(format!("dh-start-{}", std::process::id()));
    let data = dir.join("DarkHub Native");
    std::fs::create_dir_all(&data).unwrap();
    // a shortcut nobody uses; the panel stays off
    std::fs::write(data.join("latency.json"), r#"{"imported": true, "hotkey": "Ctrl+Alt+Shift+F23"}"#).unwrap();
    // SAFETY: the only test of this process, before any thread starts
    unsafe { std::env::set_var("APPDATA", &dir) };
    let ctx = eframe::egui::Context::default();
    let mut pages = dh_optimizer::pages();
    assert_eq!(pages.iter().map(|p| p.0).collect::<Vec<_>>(), ["optimizer", "ultra-latency"]);
    pages.iter_mut().for_each(|p| p.1.start(&ctx));
    let t = Instant::now();
    while lock(&guard().state).busy || lock(&guard().state).timer.is_none() {
        assert!(t.elapsed() < Duration::from_secs(20), "never finished");
        std::thread::sleep(Duration::from_millis(50));
    }
    let s = lock(&guard().state).clone();
    assert!(!s.on && !s.hotkey_taken && s.pending.is_empty());
    guard().order(Order::Off(true)); // off while off changes nothing
    let t = Instant::now();
    // as the app does it: only the page that changes something for a while has work to do
    let close: Vec<_> = pages.iter_mut().filter_map(|p| Some((p.0, p.1.close()?))).collect();
    assert_eq!(close.iter().map(|c| c.0).collect::<Vec<_>>(), ["ultra-latency"]);
    close.into_iter().for_each(|c| c.1());
    assert!(t.elapsed() < Duration::from_millis(2900), "closing waits for the answer, not for the limit");
    assert!(!data.join("optimizer-journal.json").exists() && data.join("optimizer-journal.lock").exists());
    let _ = std::fs::remove_dir_all(&dir); // the lock stays open until the process ends
}
