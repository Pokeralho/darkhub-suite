//! Where a disk map can start: the drives of this PC, with what the sensors know about them, the ones of the network and the folders
//! that everybody has.
use crate::{diskbin::known, diskplan::hatch, diskscan::control};
use dh_core::theme::{self, P, part};
use dh_core::{i18n::I18n, motion, sensors::Snapshot, ui};
use eframe::egui::{Align2, Color32, FontId, Mesh, Rect, Response, Role, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_Pictures, FOLDERID_ProgramFiles, FOLDERID_Videos};
use windows::core::HSTRING;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Local,
    Removable,
    Network,
}
impl Kind {
    pub fn icon(self) -> &'static str {
        match self { Self::Local => "HardDrive", Self::Removable => "Usb", Self::Network => "Network" }
    }
    pub fn name(self, t: &I18n) -> &str {
        t.t(match self { Self::Local => "diskmap.type.local", Self::Removable => "diskmap.type.removable", Self::Network => "diskmap.type.network" })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Drive {
    /// Where the reading starts: "C:\" or an address in the network.
    pub root: PathBuf,
    /// "C:", or what comes instead of it.
    pub letter: String,
    pub label: String,
    /// Model, bus and file system, or the address.
    pub about: String,
    pub kind: Kind,
    /// Windows is on it.
    pub system: bool,
    pub used: u64,
    /// 0 is unknown.
    pub total: u64,
}
impl Drive {
    pub fn free(&self) -> u64 {
        self.total.saturating_sub(self.used)
    }
    pub fn level(&self) -> f32 {
        if self.total == 0 { 0.0 } else { (self.used as f64 / self.total as f64) as f32 }
    }
    /// What is used of it; the rest is hatched, like in the map.
    fn bar(&self, ui: &Ui, r: Rect) {
        let round = (r.height() / 2.0).min(4.0);
        ui.painter().rect(r, round, P.bg, Stroke::new(1.0, P.line), StrokeKind::Inside);
        if self.total == 0 {
            return;
        }
        let used = r.with_max_x(r.left() + (r.width() * self.level()).max(2.0 * round));
        if r.height() > 6.0 {
            let mut m = Mesh::default();
            hatch(&mut m, r.with_min_x(used.right()).shrink(1.5), P.line_strong.gamma_multiply(0.8), 7.0, 1.0 / ui.ctx().pixels_per_point());
            ui.painter().add(Shape::mesh(m));
        }
        let tint = match self.level() { l if l >= 0.95 => P.bad, l if l >= 0.85 => P.warn, _ => part::disk() };
        ui.painter().rect_filled(used, round, tint.lerp_to_gamma(P.bg, 0.12));
    }
    fn room(&self, t: &I18n) -> String {
        if self.total == 0 { t.tx("sem resposta", "no answer").into() } else { format!("{} {}", t.bytes(self.free() as f64), t.t("diskmap.freeShort")) }
    }

    /// Where the page starts: all of it is the button. `state`: of a map of it that is there.
    pub fn tile(&self, ui: &mut Ui, t: &I18n, state: &str) -> Response {
        motion::staged(ui, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 150.0), Sense::click());
            let room = if self.total == 0 { self.room(t) } else { format!("{} {} {}", self.room(t), t.tx("de", "of"), t.bytes(self.total as f64)) };
            resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, format!("{} {}. {}. {room}. {state}", self.letter, self.label, self.about)));
            if !ui.is_rect_visible(r) {
                return resp;
            }
            let tint = part::disk();
            let hot = ui::surface(ui, r, &resp, tint, false);
            let p = ui.painter();
            // the letter again, much larger and barely there, like the icons of the other tiles
            p.with_clip_rect(r.shrink(1.0).intersect(ui.clip_rect())).text(pos2(r.right() - 14.0, r.top() + 44.0), Align2::RIGHT_CENTER, &self.letter, theme::display(104.0), tint.gamma_multiply(0.055 + 0.05 * hot));
            ui::glyph_at(ui, self.kind.icon(), tint, Rect::from_center_size(r.min + vec2(46.0, 47.0), Vec2::splat(58.0)), hot);
            let (left, right) = (r.left() + 88.0, r.right() - 16.0);
            let words: Vec<_> = [if self.system { "Windows" } else { "" }, state].into_iter().filter(|w| !w.is_empty()).map(|w| ui::text_in(ui, w, theme::medium(10.5), P.soft, 120.0, 1)).collect();
            let big = ui::text_in(ui, &self.letter, theme::display(25.0), P.strong, right - left, 1);
            let mut x = left + big.size().x + 9.0;
            let name = ui::text_in(ui, &self.label, theme::medium(14.0), P.text, right - x - words.iter().map(|w| w.size().x + 20.0).sum::<f32>(), 1);
            p.galley(pos2(left, r.top() + 18.0), big, P.strong);
            p.galley(pos2(x, r.top() + 28.0), name.clone(), P.text);
            x += name.size().x + 10.0;
            for w in words {
                let at = Rect::from_min_size(pos2(x, r.top() + 27.0), w.size() + vec2(12.0, 5.0));
                p.rect_filled(at, 6.0, P.raised);
                p.galley(at.min + vec2(6.0, 2.5), w, P.soft);
                x = at.right() + 6.0;
            }
            let about = ui::text_in(ui, &self.about, FontId::proportional(12.0), P.muted, right - left, 1);
            p.galley(pos2(left, r.top() + 54.0), about, P.muted);
            self.bar(ui, Rect::from_min_max(pos2(r.left() + 18.0, r.bottom() - 52.0), pos2(r.right() - 18.0, r.bottom() - 40.0)));
            let y = r.bottom() - 22.0;
            if self.total > 0 {
                p.text(pos2(r.left() + 18.0, y), Align2::LEFT_CENTER, format!("{} {}", t.bytes(self.used as f64), t.tx("usados", "used")), theme::medium(12.5), P.text);
            }
            p.text(pos2(r.right() - 18.0, y), Align2::RIGHT_CENTER, room, FontId::proportional(12.0), P.soft);
            resp
        })
    }
    /// The same drive over an open map. `on`: it is the one on screen.
    pub fn chip(&self, ui: &mut Ui, t: &I18n, on: bool, wide: f32) -> Response {
        let (r, resp) = ui.allocate_exact_size(vec2(wide, 46.0), Sense::click());
        let resp = resp.on_hover_text(format!("{} {}\n{}", self.letter, self.label, self.about));
        resp.widget_info(|| WidgetInfo::selected(Role::Button, true, on, format!("{} {}. {}", self.letter, self.label, self.room(t))));
        ui::surface(ui, r, &resp, part::disk(), on);
        let p = ui.painter();
        let (strong, soft) = if on { (P.strong, P.text) } else { (P.text, P.muted) };
        let big = ui::text_in(ui, &self.letter, theme::display(16.0), strong, wide, 1);
        let x = r.left() + 12.0 + big.size().x + 9.0;
        let line = |s: &str, f: FontId, c: Color32| ui::text_in(ui, s, f, c, r.right() - 10.0 - x, 1);
        let (name, room) = (line(&self.label, theme::medium(11.5), strong), line(&self.room(t), FontId::proportional(11.0), soft));
        p.galley(pos2(r.left() + 12.0, r.top() + 20.0 - big.size().y / 2.0), big, strong);
        p.galley(pos2(x, r.top() + 5.0), name, strong);
        p.galley(pos2(x, r.top() + 20.0), room, soft);
        self.bar(ui, Rect::from_min_max(pos2(r.left() + 12.0, r.bottom() - 9.0), pos2(r.right() - 12.0, r.bottom() - 6.0)));
        resp
    }
}

/// What the sensors do not say about the drives, and the folders. It takes a moment, so it is asked on another thread.
#[derive(Clone, Default)]
pub struct More {
    /// Of each letter: the number of its disk, and whether it can be taken out.
    letters: HashMap<char, (Option<u32>, bool)>,
    system: Option<char>,
    /// Which of `FOLDERS`, and where it is.
    pub folders: Vec<(usize, PathBuf)>,
}
/// The folders that are offered: icon, name, and what is in them.
pub const FOLDERS: [(&str, [&str; 2], [&str; 2]); 7] = [
    ("Download", ["Downloads", "Downloads"], ["O que você baixou", "What you downloaded"]),
    ("FileText", ["Documentos", "Documents"], ["Seus documentos e saves", "Your documents and saves"]),
    ("Monitor", ["Área de Trabalho", "Desktop"], ["O que está na sua tela", "What is on your screen"]),
    ("Image", ["Imagens", "Pictures"], ["Fotos e capturas de tela", "Photos and screenshots"]),
    ("Video", ["Vídeos", "Videos"], ["Filmes e gravações", "Movies and recordings"]),
    ("Settings", ["AppData", "AppData"], ["O que os programas guardam", "What programs keep"]),
    ("Package", ["Programas", "Program Files"], ["Arquivos de Programas", "Installed programs"]),
];

fn letter(mount: &str) -> Option<char> {
    let b = mount.as_bytes();
    (b.get(1) == Some(&b':') && b.len() <= 3).then(|| b[0].to_ascii_uppercase() as char).filter(char::is_ascii_uppercase)
}
impl More {
    pub fn ask(mounts: &[String]) -> Self {
        let of = |l: char| {
            let mut a = [0; 3];
            // IOCTL_STORAGE_GET_DEVICE_NUMBER: kind of device (7 is a disk), number, partition
            let number = control(l, 0x2D_1080, &[], &mut a).filter(|n| *n == 3 && a[0] == 7).map(|_| a[1]);
            // SAFETY: only reads the text.
            (l, (number, unsafe { GetDriveTypeW(&HSTRING::from(format!("{l}:\\"))) } == 2))
        };
        let ids = [FOLDERID_Downloads, FOLDERID_Documents, FOLDERID_Desktop, FOLDERID_Pictures, FOLDERID_Videos, FOLDERID_LocalAppData, FOLDERID_ProgramFiles];
        // Local, LocalLow and Roaming are all in AppData
        let place = |n: usize| known(&ids[n]).and_then(|p| if n == 5 { p.parent().map(Into::into) } else { Some(p) }).filter(|p| p.is_dir());
        Self {
            letters: mounts.iter().filter_map(|m| letter(m)).map(of).collect(),
            system: std::env::var("SystemDrive").ok().and_then(|d| letter(&d)),
            folders: (0..ids.len()).filter_map(|n| Some((n, place(n)?))).collect(),
        }
    }
}

/// The drives in the order of their letters.
pub fn drives(s: &Snapshot, more: &More, network: &[Drive], t: &I18n) -> Vec<Drive> {
    let mut l: Vec<Drive> = s.volumes.iter().map(|v| {
        let letter = letter(&v.mount);
        let (number, removable) = letter.and_then(|l| more.letters.get(&l)).copied().unwrap_or_default();
        let kind = if removable { Kind::Removable } else { Kind::Local };
        let disk = number.and_then(|n| s.drives.iter().find(|d| d.number == n));
        // the disk it is in when that is known, else what kind of drive it is; and how it is formatted
        let named = if v.label.is_empty() { "" } else { kind.name(t) };
        let about = [disk.map_or(named, |d| d.model.as_str()), disk.map_or("", |d| d.bus), &v.fs].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
        Drive {
            root: v.mount.clone().into(),
            letter: letter.map_or_else(|| v.mount.trim_end_matches('\\').to_string(), |l| format!("{l}:")),
            label: if v.label.is_empty() { kind.name(t).into() } else { v.label.clone() },
            about,
            kind,
            system: letter.is_some() && letter == more.system,
            used: v.total.saturating_sub(v.free),
            total: v.total,
        }
    }).collect();
    l.extend(network.iter().filter(|n| !s.volumes.iter().any(|v| letter(&v.mount).is_some() && letter(&v.mount) == letter(&n.letter))).cloned());
    l.sort_by(|a, b| a.letter.cmp(&b.letter));
    l
}

/// The network drives of the person. DarkHub is administrator and Windows gives it no letters for them, so they are read by their
/// address. One that does not answer takes many seconds, and has no total.
pub fn network() -> Vec<Drive> {
    // of who is at the desktop, not of the account that lent DarkHub its password
    let (root, key) = dh_core::user::at_desktop().map_or((winreg::enums::HKEY_CURRENT_USER, "Network".into()), |p| (winreg::enums::HKEY_USERS, format!(r"{p}\Network")));
    let Ok(all) = winreg::RegKey::predef(root).open_subkey(key) else { return vec![] };
    all.enum_keys().flatten().filter_map(|l| {
        let to: String = all.open_subkey(&l).ok()?.get_value("RemotePath").ok()?;
        let (total, free) = room(Path::new(&to)).unwrap_or_default();
        Some(Drive {
            letter: format!("{}:", l.to_uppercase()),
            label: to.rsplit('\\').next().unwrap_or(&to).into(),
            about: to.clone(),
            root: to.into(),
            kind: Kind::Network,
            system: false,
            used: total.saturating_sub(free),
            total,
        })
    }).collect()
}
/// Total and free bytes of a whole drive.
pub fn room(p: &Path) -> Option<(u64, u64)> {
    let (mut total, mut free) = (0, 0);
    // SAFETY: both numbers are ours. A network address needs the slash at the end.
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(format!("{}\\", p.display())), None, Some(&mut total), Some(&mut free)) }.ok()?;
    Some((total, free))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::{i18n::Lang, sensors};

    #[test]
    fn drives_know_their_disk() {
        let v = |mount: &str, label: &str, total, free| sensors::Volume { mount: mount.into(), label: label.into(), fs: "NTFS".into(), total, free };
        let d = |number, model: &str, bus| sensors::Drive { number, model: model.into(), bus, ..Default::default() };
        let s = Snapshot { volumes: vec![v("E:\\", "", 0, 0), v("D:\\", "Dados", 100, 25), v("C:\\", "", 10, 20), v("C:\\mnt\\x\\", "Far", 5, 5)], drives: vec![d(0, "Slow disk", ""), d(4, "Fast disk", "NVMe")], ..Default::default() };
        let more = More { letters: [('C', (Some(4), false)), ('D', (Some(0), false)), ('E', (Some(9), true))].into(), system: Some('C'), folders: vec![] };
        let net = |l: &str| Drive { root: r"\\nas\a".into(), letter: l.into(), label: "a".into(), about: r"\\nas\a".into(), kind: Kind::Network, system: false, used: 0, total: 0 };
        let l = drives(&s, &more, &[net("Z:"), net("D:")], &I18n::new(Lang::En));
        assert_eq!(l.iter().map(|d| (d.letter.as_str(), d.label.as_str(), d.about.as_str(), d.system)).collect::<Vec<_>>(), [
            ("C:", "Local disk", "Fast disk · NVMe · NTFS", true),
            ("C:\\mnt\\x", "Far", "Local disk · NTFS", false),
            ("D:", "Dados", "Slow disk · NTFS", false),
            ("E:", "Removable drive", "NTFS", false),
            ("Z:", "a", r"\\nas\a", false),
        ]);
        assert_eq!((l[2].used, l[2].free(), l[2].level(), l[0].used, l[4].level()), (75, 25, 0.75, 0, 0.0));
        assert_eq!(l[0].root, PathBuf::from("C:\\"));
    }
    #[test]
    fn this_pc_answers() {
        let c = std::env::var("SystemDrive").unwrap() + "\\";
        let m = More::ask(&[c.clone(), "C:\\mnt\\x\\".into()]);
        assert_eq!((m.letters.len(), m.system), (1, letter(&c)));
        assert!(m.letters.values().all(|l| !l.1) && m.folders.iter().any(|f| f.0 == 6) && m.folders.iter().all(|f| f.1.is_dir()));
        assert!(room(Path::new(&c)).is_some_and(|r| r.0 > r.1 && r.1 > 0));
        assert!(FOLDERS.iter().all(|f| dh_core::ui::has_icon(f.0)));
        network();
    }
}
