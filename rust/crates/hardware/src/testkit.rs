//! One page on a virtual screen, for the tests of this crate.
use dh_core::drive::{Drive, Part, Role, Smart};
use dh_core::history::History;
use dh_core::sensors::{Gpu, Proc, Sensors, Snapshot, Volume, lhm::{Advanced, Driver}};
use dh_core::{Cx, i18n::{I18n, Lang}, theme};
use egui_kittest::{Harness, kittest::Queryable};
use std::sync::Arc;

pub fn screen<P: dh_core::Page + 'static>(page: P, lang: Lang) -> Harness<'static, P> {
    screen_with(page, lang, Sensors::start(|| {}))
}
/// With the readings of `sensors` and not those of this PC.
pub fn screen_with<P: dh_core::Page + 'static>(page: P, lang: Lang, sensors: Sensors) -> Harness<'static, P> {
    let (t, mut first) = (I18n::new(lang), true);
    Harness::builder().with_size([1100.0, 1400.0]).build_ui_state(
        move |ui, page: &mut P| {
            if std::mem::take(&mut first) {
                egui_extras::install_image_loaders(ui.ctx());
                theme::install(ui.ctx());
            }
            page.show(ui, &mut Cx { t: &t, sensors: &sensors, go: &mut None });
        },
        page,
    )
}

#[track_caller]
pub fn wait<P>(h: &mut Harness<'static, P>, what: &str) {
    for _ in 0..600 {
        h.step();
        if h.query_all_by_label_contains(what).next().is_some() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("{what} never showed");
}

/// There is one slot for long jobs on disks, and the pages show what is in it: the tests that use it take turns.
pub fn alone() -> std::sync::MutexGuard<'static, ()> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}
/// Readings that stand still.
pub fn still(s: Snapshot) -> Sensors {
    let mut h = History::default();
    for i in 0..60 {
        h.push(f64::from(i), s.row());
        h.push_drives(f64::from(i), &s.drives);
    }
    Sensors::still(s, h)
}
/// A PC where everything answers: Windows on an NVMe, games on an SSD, a hard disk that is failing and a stick.
pub fn pc() -> Snapshot {
    const G: u64 = 1 << 30;
    let part = |offset: u64, size: u64, role, letter: Option<char>| Part { number: 1 + (offset / G) as u32, offset: offset + (1 << 20), size, role, letter, windows: letter == Some('C'), fs: "NTFS".into(), free: letter.map(|_| size / 4), ..Default::default() };
    let drive = |number, model: &str, bus, ssd, temp, smart, parts| Drive { number, model: model.into(), bus, ssd, temp, smart, parts, table: "GPT", asked: true, size: Some(1000 * G), read: Some(2e6), write: Some(1e6), busy: Some(number as f32), ..Default::default() };
    let told = |s: Smart| Some(Smart { told: true, ..s });
    let mut drives = vec![
        drive(0, "KINGSTON SNV3S1000G", "NVMe", Some(true), Some(46.0), told(Smart { hours: Some(5887), written: Some(71_500_000_000_000), spare: Some((100, 10)), ..Default::default() }), vec![part(0, G, Role::Esp, None), part(2 * G, 900 * G, Role::Basic, Some('C'))]),
        drive(1, "XrayDisk 1TB SSD", "SATA", Some(true), Some(41.0), told(Smart { hours: Some(12_918), ..Default::default() }), vec![part(0, G, Role::Esp, None), part(2 * G, 900 * G, Role::Basic, Some('D'))]),
        drive(2, "WDC WD20EZRZ", "SATA", Some(false), Some(52.0), told(Smart { hours: Some(38_211), lost: Some(3), waiting: Some(12), moved: Some(184), ..Default::default() }), vec![part(0, 600 * G, Role::Basic, Some('E'))]),
        drive(3, "SanDisk Ultra", "USB", None, None, None, vec![part(0, 100 * G, Role::Basic, Some('G'))]),
    ];
    (drives[0].used, drives[0].warm, drives[0].hot) = (Some(18), Some(75.0), Some(80.0));
    let advanced = Advanced { driver: Driver::Ok, ring0: true, cpu_temp: Some(94.0), fans: vec![("CPU Fan".into(), 1420.0)], ..Default::default() };
    Snapshot {
        ready: true, cpu_name: "AMD Ryzen 7 5700".into(), cores_physical: Some(8), cpu_load: Some(41.0), cores: vec![41.0; 16], cpu_clock: Some(4390.0), cpu_clock_max: Some(4640.0), cpu_temp: Some(94.0), cpu_power: Some(74.0),
        ram_used: 18 * G, ram_total: 32 * G, page_used: Some(3 * G), page_total: 31 * G, drives, disk_activity: Some(3.0), disk_read: Some(8e6), disk_write: Some(4e6),
        gpus: vec![Gpu { name: "NVIDIA GeForce RTX 5060".into(), load: Some(97.0), temp: Some(71.0), clock: Some(2745.0), power: Some(129.0), power_limit: Some(145.0), vram_total: Some(8 * G), warm: Some(89.0), hot: Some(91.0), held: Some(vec!["swPowerCap"]), ..Default::default() }],
        volumes: vec![Volume { mount: "C:\\".into(), label: String::new(), fs: "NTFS".into(), total: 900 * G, free: 119 * G }],
        dpc: Some(0.41), isr: Some(0.32), kernel_peak: Some(("0".into(), 3.2)), dpcs: Some(4211.0), interrupts: Some(38_120.0), net_down: Some(1e7), net_up: Some(6e5),
        procs: [("game.exe", 38.2, 4800u64), ("browser.exe", 3.1, 1900), ("chat.exe", 1.4, 5600)].into_iter().enumerate().map(|(i, (n, cpu, mb))| Proc { pid: 1000 + i as u32, name: n.into(), cpu, mem: mb << 20 }).collect(),
        procs_cpu: true, os: "Windows 11 Pro".into(), host: "PC".into(), uptime: 90_000, own_cpu: Some(0.8), own_mem: 208 << 20, advanced: Some(Arc::new(advanced)), ..Default::default()
    }
}
