//! The official picture of the desktop: one frame of what moves, so that the logon, a game or a fall show the same thing.
use crate::bake::{self, cache};
use crate::draw::{Gpu, Program};
use crate::look::Debt;
use crate::scene::What;
use crate::video::Video;
use crate::win::{self, Monitor};
use crate::{Home, R, Theme};
use desk_model::files::Config;
use desk_model::rules::MARK;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::COLORREF;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{SPI_SETDESKWALLPAPER, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SystemParametersInfoW};
use windows::core::*;

/// The desktop as the person had it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Before {
    /// Monitor of Windows, its picture, and a copy of it for when the file is gone. Empty: only a colour.
    pub all: Vec<(String, String, Option<PathBuf>)>,
    pub position: i32,
    pub colour: u32,
    /// The pictures or the folder of a slide show, its options and its pace.
    pub slides: Option<(Vec<String>, i32, u32)>,
    /// The daily pictures of Windows 11: there is no official way to turn them on for the person.
    pub spotlight: bool,
}

pub fn file(home: &Home, theme: &Theme, c: &Config, [w, h]: [u32; 2]) -> PathBuf {
    let key = c.video.as_deref().and_then(|v| bake::own_key(v).ok()).unwrap_or_else(|| theme.key.clone());
    cache(home).join(format!("still-{key}-{w}x{h}.png"))
}
/// `make stills`: one for each size of monitor.
pub fn make(home: &Home) -> R<()> {
    let c = home.config();
    let theme = home.themed(&c)?;
    let g = Gpu::new(c.video.is_some())?;
    let mut what = match &c.video {
        Some(_) => What::Videos(vec![(PathBuf::new(), Video::open(&g, &bake::files(home, &theme, &c, &win::monitors()).ok().and_then(|f| f.into_iter().next()).ok_or("the video is not ready")?, false)?)]),
        None => What::Shader(Program::kept(&g, &theme.shader, &home.dir().join(format!("cache/shader-{}.bin", theme.key)))?, Box::new(theme.t.clone())),
    };
    std::fs::create_dir_all(cache(home))?;
    for m in win::monitors() {
        let (size, to) = (m.size(), file(home, &theme, &c, m.size()));
        if to.exists() {
            continue;
        }
        let t = g.canvas(size)?;
        what.draw_to(&g, &g.view(&t)?, size, 0, MARK, None);
        let rgb: Vec<u8> = g.read(&t, size)?.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
        let part = to.with_extension("part");
        image::save_buffer_with_format(&part, &rgb, size[0], size[1], image::ColorType::Rgb8, image::ImageFormat::Png)?;
        std::fs::rename(&part, &to)?;
    }
    Ok(())
}

fn desktop() -> R<IDesktopWallpaper> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        Ok(CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?)
    }
}
/// Text that Windows gave and that has to be given back to it.
fn owned(p: PWSTR) -> String {
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0.cast())) };
    s
}
/// Monitor of Windows, its place and its picture.
type Now = Vec<(String, [i32; 4], String)>;
fn now(d: &IDesktopWallpaper) -> R<Now> {
    let mut all = vec![];
    unsafe {
        for n in 0..d.GetMonitorDevicePathCount()? {
            let id = owned(d.GetMonitorDevicePathAt(n)?);
            // it also tells the ones that are not connected any more
            let Ok(r) = d.GetMonitorRECT(&HSTRING::from(&id)) else { continue };
            if r.right > r.left {
                let p = d.GetWallpaper(&HSTRING::from(&id)).map(owned).unwrap_or_default();
                all.push((id, [r.left, r.top, r.right, r.bottom], p));
            }
        }
    }
    Ok(all)
}
/// How many monitors Windows says there are: for the self-test.
pub fn check() -> R<usize> {
    let n = now(&desktop()?)?.len();
    if n == 0 { Err("Windows told no monitor".into()) } else { Ok(n) }
}

/// One of ours is there. After a start of Windows it may tell the name of its own copy instead of the file that was given to
/// it: while something is owed, that copy is of ours.
fn ours(home: &Home, all: &Now) -> bool {
    all.iter().any(|(_, _, p)| Path::new(p).starts_with(cache(home)) || copied(p))
}
fn copied(p: &str) -> bool {
    let (p, themes) = (Path::new(p), Path::new(r"Microsoft\Windows\Themes"));
    p.parent().is_some_and(|d| d.ends_with(themes)) && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("Transcoded"))
}
fn mine(home: &Home, p: &str) -> bool {
    Path::new(p).starts_with(cache(home))
}
/// The picture of the theme that the person has in Windows, for when everything else says one of ours.
fn of_windows(home: &Home) -> Option<String> {
    let k = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER);
    let file: String = k.open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes").ok()?.get_value("CurrentTheme").ok()?;
    let b = std::fs::read(file).ok()?;
    let text = if b.starts_with(&[0xFF, 0xFE]) { String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()) } else { String::from_utf8_lossy(&b).into_owned() };
    let p = text.lines().find_map(|l| l.trim().strip_prefix("Wallpaper=").map(str::to_string))?;
    let root = std::env::var("SystemRoot").unwrap_or_default();
    let p = p.replace("%SystemRoot%", &root).replace("%systemroot%", &root).replace("%windir%", &root);
    (Path::new(&p).is_file() && !mine(home, &p) && !copied(&p)).then_some(p)
}
/// Never one of ours: turned off and on again at once, Windows may still tell those.
fn heal(home: &Home, b: Before, last: Option<&Before>) -> Before {
    if !b.all.iter().any(|x| mine(home, &x.1)) {
        return b;
    }
    if let Some(l) = last.filter(|l| !l.all.iter().any(|x| mine(home, &x.1))) {
        return l.clone();
    }
    let p = of_windows(home).unwrap_or_default();
    Before { all: b.all.into_iter().map(|(id, old, copy)| if mine(home, &old) { (id, p.clone(), None) } else { (id, old, copy) }).collect(), ..b }
}
/// Do the monitors have these pictures? Something else may have put its own there since, and Windows is slow to obey.
pub fn holds(home: &Home, monitors: &[Monitor], pictures: &[PathBuf]) -> bool {
    let Ok(all) = desktop().and_then(|d| now(&d)) else { return true };
    all.iter().all(|(_, at, p)| monitors.iter().position(|m| m.at == *at).is_none_or(|n| Path::new(p) == pictures[n] || copied(p) && ours(home, &all)))
}
/// Puts `pictures`, one for each of `monitors`. The first time, or when the person has put another one since, what is there is kept.
pub fn apply(home: &Home, monitors: &[Monitor], pictures: &[PathBuf]) -> R<()> {
    let d = desktop()?;
    let all = now(&d)?;
    let mut debt = Debt::load(home);
    let had = debt.picture.clone();
    let new = if had.is_none() || !ours(home, &all) { before(home, &d, &all) } else { had.clone().unwrap_or_default() };
    let new = Some(heal(home, new, debt.last.as_ref()));
    if new != had {
        debt.picture = new;
        debt.save(home)?;
    }
    unsafe {
        d.SetPosition(DWPOS_FILL)?;
        for (id, at, old) in &all {
            let Some(n) = monitors.iter().position(|m| m.at == *at) else { continue };
            if Path::new(old) != pictures[n] {
                d.SetWallpaper(&HSTRING::from(id), &HSTRING::from(&*pictures[n]))?;
            }
        }
    }
    Ok(())
}
fn spotlight() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\DesktopSpotlight\Settings").and_then(|k| k.get_value::<u32, _>("EnabledState")).is_ok_and(|n| n == 1)
}
fn before(home: &Home, d: &IDesktopWallpaper, all: &Now) -> Before {
    let keep = home.dir().join("before");
    let _ = std::fs::remove_dir_all(&keep);
    let _ = std::fs::create_dir_all(&keep);
    // the copy that Windows shows, for a picture that was already deleted
    let shown = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Themes\TranscodedWallpaper"));
    let copy = |n: usize, p: &str| {
        let from = Some(PathBuf::from(p)).filter(|p| p.is_file()).or(shown.clone())?;
        let to = keep.join(n.to_string()).with_extension(Path::new(p).extension().unwrap_or("jpg".as_ref()));
        std::fs::copy(from, &to).ok().map(|_| to)
    };
    let slides = || unsafe {
        if d.GetStatus().ok()?.0 & DSS_SLIDESHOW.0 == 0 {
            return None;
        }
        let list = d.GetSlideshow().ok()?;
        let names = (0..list.GetCount().ok()?).filter_map(|n| list.GetItemAt(n).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok().map(owned)).collect();
        let (mut o, mut pace) = (DESKTOP_SLIDESHOW_OPTIONS::default(), 0);
        d.GetSlideshowOptions(&mut o, &mut pace).ok()?;
        Some((names, o.0, pace))
    };
    unsafe {
        Before {
            all: all.iter().enumerate().map(|(n, (id, _, p))| (id.clone(), p.clone(), if p.is_empty() { None } else { copy(n, p) })).collect(),
            position: d.GetPosition().map_or(DWPOS_FILL.0, |p| p.0),
            colour: d.GetBackgroundColor().map_or(0, |c| c.0),
            slides: slides(),
            spotlight: spotlight(),
        }
    }
}
/// The desktop as it was, unless the person already put something else there. `true`: only the picture came back, and not the daily change of it.
pub fn back(home: &Home) -> R<bool> {
    let mut debt = Debt::load(home);
    let Some(b) = debt.picture.take() else { return Ok(false) };
    let b = heal(home, b, debt.last.as_ref());
    debt.last = Some(b.clone());
    let d = desktop()?;
    let all = now(&d)?;
    let ours = ours(home, &all);
    if ours {
        unsafe {
            let _ = d.SetPosition(DESKTOP_WALLPAPER_POSITION(b.position));
            let _ = d.SetBackgroundColor(COLORREF(b.colour));
            let list = b.slides.as_ref().and_then(|(names, o, pace)| {
                let ids: Vec<*const ITEMIDLIST> = names.iter().filter_map(|n| {
                    let mut id = std::ptr::null_mut();
                    SHParseDisplayName(&HSTRING::from(n), None, &mut id, 0, None).ok().map(|()| id.cast_const())
                }).collect();
                let list = SHCreateShellItemArrayFromIDLists(&ids).ok();
                ids.iter().for_each(|i| CoTaskMemFree(Some(i.cast())));
                Some((list?, DESKTOP_SLIDESHOW_OPTIONS(*o), *pace))
            });
            if let Some((list, o, pace)) = list {
                d.SetSlideshow(&list)?;
                d.SetSlideshowOptions(o, pace)?;
            } else if b.all.iter().all(|x| x.1.is_empty()) {
                // only a colour
                let mut none = [0u16];
                SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(none.as_mut_ptr().cast()), SPIF_UPDATEINIFILE | SPIF_SENDCHANGE)?;
            } else {
                let there = |old: &str, copy: &Option<PathBuf>| Some(PathBuf::from(old)).filter(|p| p.is_file()).or(copy.clone());
                // the same one everywhere is one order for all: Windows then keeps the name of the file, as it was
                if b.all.iter().all(|x| x.1 == b.all[0].1) && let Some(p) = there(&b.all[0].1, &b.all[0].2) {
                    d.SetWallpaper(PCWSTR::null(), &HSTRING::from(&*p))?;
                    settled(home, &d);
                    debt.save(home)?;
                    return Ok(b.spotlight);
                }
                for (id, _, _) in &all {
                    // a monitor that came later gets the picture of the first one
                    let Some((_, old, copy)) = b.all.iter().find(|x| x.0 == *id).or(b.all.iter().find(|x| !x.1.is_empty())) else { continue };
                    if let Some(p) = there(old, copy) {
                        d.SetWallpaper(&HSTRING::from(id), &HSTRING::from(&*p))?;
                    }
                }
            }
        }
    }
    settled(home, &d);
    debt.save(home)?;
    Ok(ours && b.spotlight)
}
/// Windows puts a picture a moment after it says it did. Who starts next would take ours for the one of the person.
fn settled(home: &Home, d: &IDesktopWallpaper) {
    for _ in 0..30 {
        if now(d).is_ok_and(|a| !a.iter().any(|x| mine(home, &x.2))) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_of_ours_is_never_kept_as_the_one_of_the_person() {
        let home = Home { data: std::env::temp_dir().join("desk-heal") };
        let still = cache(&home).join("still-1-2x1.png").to_string_lossy().into_owned();
        let b = |p: &str| Before { all: vec![("m".into(), p.into(), None), ("n".into(), p.into(), None)], position: 4, ..Default::default() };
        let (good, bad) = (b(r"C:\me\dog.jpg"), b(&still));
        assert_eq!(heal(&home, good.clone(), None), good);
        assert_eq!(heal(&home, bad.clone(), Some(&good)), good);
        // the one before was ours too: the one of Windows, or only the colour
        let h = heal(&home, bad.clone(), Some(&bad));
        assert!(h.position == 4 && h.all.iter().all(|x| !mine(&home, &x.1)));
    }
    #[test]
    fn the_copy_of_windows_is_known() {
        let home = Home { data: PathBuf::from(r"C:\Users\me\AppData\Roaming\DarkHub Native") };
        let one = |p: &str| ours(&home, &vec![("m".into(), [0; 4], p.into())]);
        assert!(one(r"C:\Users\me\AppData\Roaming\Microsoft\Windows\Themes\TranscodedWallpaper"));
        assert!(one(r"C:\Users\me\AppData\Roaming\Microsoft\Windows\Themes\Transcoded_001"));
        assert!(one(&cache(&home).join("still-1-2560x1440.png").to_string_lossy()));
        assert!(!one(r"C:\Users\me\Pictures\TranscodedWallpaper") && !one(r"C:\Windows\Web\Wallpaper\img0.jpg") && !one(""));
    }
}
