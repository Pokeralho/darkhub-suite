//! The parts of the PC on their cards. The home page and the dashboard show the same ones, so the words and the numbers are here once.
use crate::drive::State;
use crate::i18n::I18n;
use crate::kit::Dial;
use crate::sensors::{Snapshot, Volume, short_name};
use crate::theme::part;
use eframe::egui::Color32;

#[derive(Default)]
pub struct Part {
    icon: &'static str,
    pub tint: Color32,
    name: &'static str,
    /// In percent.
    value: Option<f32>,
    /// A high value asks for the user.
    alarm: bool,
    line: String,
    detail: String,
    text: String,
    /// What a click on the card opens, and there on which tab.
    pub page: &'static str,
    pub tab: String,
}
impl Part {
    pub fn dial(&self) -> Dial<'_> {
        Dial { icon: self.icon, tint: self.tint, name: self.name, value: self.value.map(|v| v / 100.0), alarm: self.alarm, text: &self.text, line: &self.line, detail: &self.detail }
    }
    /// What did not answer yet has no number to show.
    fn once(mut self, read: bool, t: &I18n) -> Self {
        self.text = self.value.map_or("--".into(), |v| format!("{v:.0}%"));
        if !read {
            (self.line, self.detail) = (t.tx("Lendo", "Reading").into(), String::new());
        }
        self
    }
}

fn both(l: [Option<String>; 2]) -> String {
    l.into_iter().flatten().collect::<Vec<_>>().join("  ·  ")
}

pub fn cpu(t: &I18n, s: &Snapshot) -> Part {
    let detail = both([s.cpu_temp.map(|v| format!("{v:.0} °C")), s.cpu_clock.map(|v| format!("{} GHz", t.num(f64::from(v) / 1000.0, 1)))]);
    Part { icon: "Cpu", tint: part::cpu(), name: "CPU", value: s.cpu_load, line: short_name(&s.cpu_name), detail, page: "monitor", tab: "cpu".into(), ..Default::default() }.once(!s.cpu_name.is_empty(), t)
}

pub fn gpu(t: &I18n, s: &Snapshot) -> Part {
    let g = s.main_gpu();
    let detail = g.map(|g| both([g.temp.map(|v| format!("{v:.0} °C")), g.power.map(|v| format!("{v:.0} W"))])).unwrap_or_default();
    Part { icon: "Gpu", tint: part::gpu(), name: "GPU", value: g.and_then(|g| g.load), line: g.map_or("--".into(), |g| short_name(&g.name)), detail, page: "monitor", tab: "gpu".into(), ..Default::default() }.once(s.ready || g.is_some(), t)
}

pub fn memory(t: &I18n, s: &Snapshot) -> Part {
    let size = |b: u64| t.bytes(b as f64);
    let line = format!("{} {} {}", size(s.ram_used), t.tx("de", "of"), size(s.ram_total));
    let detail = format!("{} {}", size(s.ram_total.saturating_sub(s.ram_used)), t.tx("livres", "free"));
    Part { icon: "MemoryStick", tint: part::ram(), name: t.tx("Memória", "Memory"), value: s.ram_pct(), alarm: true, line, detail, page: "monitor", tab: "ram".into(), ..Default::default() }.once(s.ram_total > 0, t)
}

/// All the drives together. It opens the map of the one with Windows.
pub fn drives(t: &I18n, s: &Snapshot) -> Part {
    let (total, free) = s.volumes.iter().fold((0u64, 0u64), |a, v| (a.0 + v.total, a.1 + v.free));
    let used = (total > 0).then(|| 100.0 - free as f32 * 100.0 / total as f32);
    let alarm = s.volumes.iter().any(|v| v.room() >= State::Attention);
    let (line, detail) = (format!("{} {}", t.bytes(free as f64), t.tx("livres", "free")), format!("{} {}", t.tx("de", "of"), t.bytes(total as f64)));
    Part { icon: "HardDrive", tint: part::disk(), name: t.tx("Discos", "Drives"), value: used, alarm, line, detail, page: "spacesniffer", tab: system_drive(s).map_or("", Volume::letter).into(), ..Default::default() }.once(total > 0, t)
}

pub fn network(t: &I18n, s: &Snapshot) -> Part {
    let rate = |v: Option<f64>| v.map_or("--".into(), |v| format!("{}/s", t.bytes(v)));
    let (line, detail) = (format!("{} {}", t.tx("Baixando", "Down"), rate(s.net_down)), format!("{} {}", t.tx("Enviando", "Up"), rate(s.net_up)));
    Part { icon: "ArrowDownUp", tint: part::net(), name: t.tx("Rede", "Network"), line, detail, page: "networktools", ..Default::default() }.once(s.ready, t)
}

/// The volume with Windows.
pub fn system_drive(s: &Snapshot) -> Option<&Volume> {
    let letter = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    s.volumes.iter().find(|v| v.total > 0 && v.letter().eq_ignore_ascii_case(&letter))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Lang;
    use crate::sensors::Gpu;

    #[test]
    fn a_card_says_only_what_was_read() {
        let t = I18n::new(Lang::Pt);
        let of = |p: &Part| [p.text.clone(), p.line.clone(), p.detail.clone()];
        let none = Snapshot::default();
        for p in [cpu(&t, &none), gpu(&t, &none), memory(&t, &none), drives(&t, &none), network(&t, &none)] {
            assert_eq!(of(&p), ["--", "Lendo", ""]);
        }
        let v = |mount: &str, free: u64| Volume { mount: mount.into(), total: 1000 << 30, free: free << 30, ..Default::default() };
        let mut s = Snapshot {
            ready: true,
            cpu_name: "AMD Ryzen 7 5700 8-Core Processor".into(),
            cpu_load: Some(12.4),
            cpu_clock: Some(4210.0),
            ram_used: 12 << 30,
            ram_total: 32 << 30,
            gpus: vec![Gpu { name: "NVIDIA GeForce RTX 5060".into(), load: Some(3.0), temp: Some(54.0), power: Some(26.0), ..Default::default() }],
            volumes: vec![v(r"C:\", 150), v(r"D:\", 300)],
            net_down: Some(2048.0),
            ..Default::default()
        };
        assert_eq!(of(&cpu(&t, &s)), ["12%", "Ryzen 7 5700", "4,2 GHz"]);
        assert_eq!(of(&gpu(&t, &s)), ["3%", "RTX 5060", "54 °C  ·  26 W"]);
        assert_eq!(of(&memory(&t, &s)), ["38%", "12,0 GB de 32,0 GB", "20,0 GB livres"]);
        assert_eq!(of(&drives(&t, &s)), ["78%", "450 GB livres", "de 2,0 TB"]);
        assert_eq!(of(&network(&t, &s)), ["--", "Baixando 2 KB/s", "Enviando --"]);
        // two drives with room are no alarm, however full they are together; one without it is
        assert!(!drives(&t, &s).alarm);
        s.volumes[1].free = 60 << 30;
        assert!(drives(&t, &s).alarm);
    }
}
