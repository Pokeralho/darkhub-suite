//! The icon that a program brings, read away from the window when it first shows and kept while DarkHub is open.
use crate::maint::Process;
use dh_core::ui::Job;
use eframe::egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf, Prefix};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO, PrivateExtractIconsW};

const SIDE: i32 = 48;

#[derive(Default)]
pub struct Icons {
    known: HashMap<String, Option<TextureHandle>>,
    /// Asked for by what was on the screen; the number is a process, 0 for a file.
    wanted: HashMap<String, u32>,
    read: Job<Vec<(String, Option<ColorImage>)>>,
}

impl Icons {
    /// Of a file as the registry names it (`"C:\a\b.exe",0`), or of the process `pid` called `name`. None: not read yet;
    /// Some(None): it has none.
    pub fn get(&mut self, name: &str, pid: u32) -> Option<Option<TextureId>> {
        if name.is_empty() {
            return Some(None);
        }
        let k = self.known.get(name).map(|t| t.as_ref().map(TextureHandle::id));
        if k.is_none() {
            self.wanted.entry(name.into()).or_insert(pid);
        }
        k
    }

    /// On every frame that shows icons, after them.
    pub fn keep(&mut self, ctx: &Context) {
        for (name, pic) in self.read.poll().and_then(Result::ok).unwrap_or_default() {
            self.wanted.remove(&name);
            let t = pic.map(|p| ctx.load_texture(&name, p, TextureOptions::LINEAR));
            self.known.insert(name, t);
        }
        if !self.wanted.is_empty() && !self.read.running() {
            let l = std::mem::take(&mut self.wanted);
            self.read.start(ctx, move || l.into_iter().map(|(name, pid)| {
                let at = if pid == 0 { place(&name) } else { Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok().and_then(|p| p.path()).and_then(|p| place(&p)) };
                let pic = at.and_then(|(file, n)| picture(&file, n));
                (name, pic)
            }).collect());
        }
    }
}

/// File and number of an icon. Only on the disks of this PC: another computer would be asked with the rights of DarkHub.
fn place(s: &str) -> Option<(PathBuf, i32)> {
    let (file, n) = s.rsplit_once(',').and_then(|(f, n)| Some((f, n.trim().parse().ok()?))).unwrap_or((s, 0));
    let file = PathBuf::from(file.trim().trim_matches('"'));
    let disk = matches!(file.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)));
    (disk && file.has_root()).then_some((file, n))
}

fn picture(file: &Path, n: i32) -> Option<ColorImage> {
    use std::os::windows::ffi::OsStrExt;
    let mut name = [0u16; 260];
    let w: Vec<u16> = file.as_os_str().encode_wide().collect();
    name[..259].get_mut(..w.len())?.copy_from_slice(&w);
    let mut i = [HICON::default()];
    unsafe {
        if PrivateExtractIconsW(&name, n, SIDE, SIDE, Some(&mut i), None, 0) != 1 || i[0].is_invalid() {
            return None;
        }
        let mut info = ICONINFO::default();
        let ok = GetIconInfo(i[0], &mut info).is_ok();
        let _ = DestroyIcon(i[0]);
        if !ok {
            return None;
        }
        let screen = GetDC(None);
        let bits = |b: HBITMAP| {
            let mut v = vec![0u8; (SIDE * SIDE * 4) as usize];
            let mut head = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: SIDE, biHeight: -SIDE, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            (!b.is_invalid() && GetDIBits(screen, b, 0, SIDE as u32, Some(v.as_mut_ptr().cast()), &mut head, DIB_RGB_COLORS) == SIDE).then_some(v)
        };
        let (color, mask) = (bits(info.hbmColor), bits(info.hbmMask));
        ReleaseDC(None, screen);
        let _ = (DeleteObject(info.hbmColor.into()), DeleteObject(info.hbmMask.into()));
        let mut v = color?;
        // icons of long ago have no transparency of their own: the mask says what is empty
        let plain = v.chunks_exact(4).all(|p| p[3] == 0);
        for (k, p) in v.chunks_exact_mut(4).enumerate() {
            p.swap(0, 2);
            if plain {
                p[3] = if mask.as_ref().is_some_and(|m| m[k * 4] != 0) { 0 } else { 255 };
            }
        }
        Some(ColorImage::from_rgba_unmultiplied([SIDE as usize; 2], &v))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_an_icon_is() {
        let p = |s: &str| place(s).map(|(f, n)| (f.display().to_string(), n));
        for (s, n) in [(r"C:\a b\c.exe", 0), (r#""C:\a b\c.exe""#, 0), (r"C:\a b\c.exe,3", 3), (r#""C:\a b\c.exe",-101"#, -101)] {
            assert_eq!(p(s), Some((r"C:\a b\c.exe".into(), n)), "{s}");
        }
        assert_eq!(p(r"C:\a, b\c.exe"), Some((r"C:\a, b\c.exe".into(), 0)), "a comma in the name of a folder");
        for s in [r"\\server\share\c.exe", r"\\?\UNC\server\share\c.ico", "c.exe", r"C:c.exe", ""] {
            assert_eq!(p(s), None, "{s}");
        }
    }

    /// The icon of a program of Windows and of this process, which has none; reading only.
    #[test]
    fn reads_the_icon_of_a_program() {
        let pic = picture(&crate::win::system32("taskmgr.exe"), 0).unwrap();
        assert_eq!(pic.resolution(), [SIDE as usize; 2]);
        let empty = pic.pixels().iter().filter(|p| p.a() == 0).count();
        assert!(empty > 20 && empty < pic.pixels().len() * 9 / 10, "{empty}");
        assert!(picture(Path::new(r"C:\there is no such file.exe"), 0).is_none());
        let ctx = Context::default();
        let mut icons = Icons::default();
        assert_eq!((icons.get("", 0), icons.get("this one", std::process::id())), (Some(None), None));
        for _ in 0..400 {
            icons.keep(&ctx);
            if icons.get("this one", 0) == Some(None) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("never read");
    }
}
