//! Moves items of the disk map to the Recycle Bin. DarkHub may be running as administrator, so Windows itself would not
//! refuse system folders: this does. Nothing here deletes for good.
use dh_core::i18n::I18n;
use std::path::{Component, Path, PathBuf};
use windows::core::{GUID, HSTRING, PCWSTR};

/// Full path in lower case, without the `\\?\` prefix or a slash at the end.
fn plain(p: &Path) -> String {
    let s = p.to_string_lossy().replace('/', "\\").to_lowercase();
    let s = s.strip_prefix("\\\\?\\unc\\").map(|r| format!("\\\\{r}")).or_else(|| s.strip_prefix("\\\\?\\").map(Into::into)).unwrap_or(s);
    s.trim_end_matches('\\').into()
}
fn under(p: &str, root: &str) -> bool {
    p == root || p.strip_prefix(root).is_some_and(|r| r.starts_with('\\'))
}

/// Folders every account has: programs break, or everything personal goes at once, without them.
const PROFILE: [&str; 9] = ["appdata", "documents", "desktop", "downloads", "pictures", "music", "videos", "saved games", "onedrive"];
/// Where Windows keeps one of its folders now: it may have been moved to another drive or into OneDrive.
pub fn known(id: &GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{KF_FLAG_DONT_VERIFY, SHGetKnownFolderPath};
    // SAFETY: Windows gives a text that ends in zero and is ours to free.
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(Into::into)
    }
}
fn known_folders() -> Vec<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_LocalAppDataLow, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_RoamingAppData, FOLDERID_Videos};
    [FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_LocalAppData, FOLDERID_LocalAppDataLow, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_RoamingAppData, FOLDERID_Videos].iter().filter_map(known).collect()
}

/// Windows, programs and profiles: `trees` keep everything inside, `folders` only themselves (and what contains them).
struct Guard {
    trees: Vec<String>,
    folders: Vec<String>,
    users: String,
}
impl Guard {
    fn of(var: impl Fn(&str) -> Option<PathBuf>, exe: Option<PathBuf>) -> Self {
        let drive = var("SystemDrive").unwrap_or("C:".into()).to_string_lossy().into_owned();
        let on = |s: &str| Some(PathBuf::from(format!("{drive}\\{s}")));
        let list = |v: Vec<Option<PathBuf>>| v.into_iter().flatten().map(|p| plain(&p)).filter(|p| !p.is_empty()).collect::<Vec<_>>();
        Self {
            // also at their usual place, so an odd environment cannot open them up
            trees: list(vec![var("SystemRoot"), on("Windows"), var("ProgramFiles"), var("ProgramFiles(x86)"), var("ProgramW6432"), on("Program Files"), var("ProgramData"), on("ProgramData")]),
            folders: list(vec![on("Users"), var("USERPROFILE"), exe.and_then(|e| e.parent().map(Into::into))]),
            users: format!("{drive}\\users").to_lowercase(),
        }
    }
    fn refuses(&self, p: &Path) -> bool {
        let t = plain(p);
        !p.components().any(|c| matches!(c, Component::Normal(_))) // a drive or a network share
            || p.components().any(|c| matches!(c, Component::ParentDir))
            || self.trees.iter().any(|r| under(&t, r) || under(r, &t))
            || self.folders.iter().any(|r| under(r, &t))
            || t.strip_prefix(&self.users).and_then(|r| r.strip_prefix('\\')).is_some_and(|r| match r.split('\\').collect::<Vec<_>>()[..] {
                [_] => true, // a whole profile
                [_, f] => PROFILE.contains(&f),
                [_, "appdata", _] => true, // Local, LocalLow, Roaming
                _ => false,
            })
    }
    /// By the path on screen and by the one it really leads to: the folder scanned may be a link into Windows.
    fn protects(&self, p: &Path) -> bool {
        self.refuses(p) || std::fs::canonicalize(p).is_ok_and(|r| self.refuses(&r))
    }
}

/// Where a path is in a Recycle Bin.
#[derive(Debug, PartialEq, Clone)]
pub enum Bin {
    /// The bin itself, the folder of one account, or something in it that is not a deleted item.
    Folder,
    /// The record with the origin, and the content.
    Item { record: PathBuf, content: PathBuf },
}
pub fn bin_place(p: &Path) -> Option<Bin> {
    let names: Vec<String> = p.components().filter_map(|c| if let Component::Normal(n) = c { Some(n.to_string_lossy().into_owned()) } else { None }).collect();
    if !names.first()?.eq_ignore_ascii_case("$recycle.bin") {
        return None;
    }
    let id = names.get(2).and_then(|e| e.split_at_checked(2)).filter(|(k, _)| k.eq_ignore_ascii_case("$r") || k.eq_ignore_ascii_case("$i"));
    let Some((_, id)) = id else { return Some(Bin::Folder) };
    let dir: PathBuf = p.components().take(p.components().count() - names.len() + 2).collect();
    Some(Bin::Item { record: dir.join(format!("$I{id}")), content: dir.join(format!("$R{id}")) })
}
/// Where an item of the bin was deleted from. None: its record is gone, so Explorer does not show the item either.
pub fn deleted_from(p: &Path) -> Option<PathBuf> {
    let Some(Bin::Item { record, content }) = bin_place(p) else { return None };
    origin(&std::fs::read(record).ok()?, p.strip_prefix(&content).unwrap_or(Path::new("")))
}
fn origin(record: &[u8], rest: &Path) -> Option<PathBuf> {
    let from = match record.first()? { 1 => 24, 2 => 28, _ => return None };
    let name: Vec<u16> = record.get(from..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    let o = (!name.is_empty()).then(|| PathBuf::from(String::from_utf16_lossy(&name)))?;
    Some(if rest.as_os_str().is_empty() { o } else { o.join(rest) })
}

struct Volume {
    fixed: bool,
    total: u64,
    /// Turned off for this drive or by policy.
    off: bool,
    max_mb: Option<u32>,
}
/// End of the key `diskmap.noRecycle.*`. None: the bin takes it.
fn verdict(v: Option<&Volume>, size: u64) -> Option<&'static str> {
    let Some(v) = v else { return Some("unknown") };
    let limit = v.max_mb.map_or(v.total / 20, |m| u64::from(m) << 20); // Windows' own default is about 5%
    if !v.fixed { Some("noBin") } else if v.off { Some("disabled") } else if limit > 0 && size > limit { Some("tooBig") } else { None }
}
fn volume(p: &Path) -> Option<Volume> {
    use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW};
    use winreg::{RegKey, enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE}};
    let (mut root, mut guid, mut total) = ([0u16; 1024], [0u16; 64], 0);
    // SAFETY: every buffer is local and passed with its length.
    let kind = unsafe {
        GetVolumePathNameW(&HSTRING::from(p), &mut root).ok()?;
        let root = PCWSTR(root.as_ptr());
        GetDiskFreeSpaceExW(root, None, Some(&mut total), None).ok()?;
        let _ = GetVolumeNameForVolumeMountPointW(root, &mut guid); // a network drive has none
        GetDriveTypeW(root)
    };
    let guid = String::from_utf16_lossy(&guid);
    let guid = guid.find('{').and_then(|a| Some(guid[a..=guid.find('}')?].to_string()));
    let policy = |h| RegKey::predef(h).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer").and_then(|k| k.get_value::<u32, _>("NoRecycleFiles")).is_ok_and(|v| v == 1);
    let key = guid.and_then(|g| RegKey::predef(HKEY_CURRENT_USER).open_subkey(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{g}")).ok());
    let get = |n| key.as_ref().and_then(|k| k.get_value::<u32, _>(n).ok());
    Some(Volume { fixed: kind == 3, total, off: get("NukeOnDelete") == Some(1) || policy(HKEY_CURRENT_USER) || policy(HKEY_LOCAL_MACHINE), max_mb: get("MaxCapacity") })
}

/// Why an item cannot go to the bin, checked before Windows is asked: where the bin does not take it, Windows would delete it for good.
fn refusal(g: &Guard, p: &Path, size: u64, t: &I18n) -> Option<String> {
    if g.protects(p) {
        return Some(t.tx("Pasta do sistema, raiz de disco, pasta de usuário ou o lugar onde o DarkHub guarda suas senhas: o DarkHub não apaga isso daqui.", "System folder, drive root, user folder or the place where DarkHub keeps your passwords: DarkHub does not delete it from here.").into());
    }
    match bin_place(p) {
        Some(Bin::Folder) => return Some(t.tx("Esta é a pasta da Lixeira do Windows: esvazie a Lixeira pelo Explorador de Arquivos ou pela Limpeza do DarkHub.", "This is the folder of the Windows Recycle Bin: empty it in File Explorer or in DarkHub's Cleaner.").into()),
        Some(Bin::Item { .. }) => return Some(t.tx("Este item já está na Lixeira. Para liberar o espaço, esvazie a Lixeira na Limpeza do DarkHub.", "This item is already in the Recycle Bin. To free the space, empty the bin in DarkHub's Cleaner.").into()),
        None => {}
    }
    verdict(volume(p).as_ref(), size).map(|k| t.t(&format!("diskmap.noRecycle.{k}")).into())
}

/// Nothing is in the bin of the drive of a path. False also when Windows does not say.
pub fn empty(p: &Path) -> bool {
    use windows::Win32::{Storage::FileSystem::GetVolumePathNameW, UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW}};
    let mut root = [0u16; 1024];
    let mut has = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    // SAFETY: every buffer is local and passed with its size.
    unsafe { GetVolumePathNameW(&HSTRING::from(p), &mut root).and_then(|()| SHQueryRecycleBinW(PCWSTR(root.as_ptr()), &mut has)) }.is_ok() && has.i64NumItems == 0
}

/// To the Recycle Bin. `size`: of everything inside, to compare with the room of the bin.
pub fn recycle(p: &Path, size: u64, t: &I18n) -> Result<(), String> {
    let mut g = Guard::of(|k| std::env::var_os(k).map(Into::into), std::env::current_exe().ok());
    g.folders.extend(known_folders().iter().map(|p| plain(p)));
    g.folders.extend(ours(&dh_core::settings::data_dir()));
    if let Some(why) = refusal(&g, p, size, t) {
        return Err(why);
    }
    if renamed(p) {
        return Err(t.tx("Um nome neste caminho termina em ponto ou espaço, e o Windows o confundiria com outro item. Nada foi movido.", "A name in this path ends in a point or a space, and Windows would take it for another item. Nothing was moved.").into());
    }
    if gone(p) {
        return Err(t.tx("O DarkHub não encontrou este item: ele já foi apagado, ou o nome tem caracteres que só o Explorador de Arquivos aceita. Nada foi movido.", "DarkHub did not find this item: it was already deleted, or its name has characters only File Explorer accepts. Nothing was moved.").into());
    }
    let r = to_bin(p);
    // what Windows answers is not enough: the item must really be gone from its place
    if r.is_ok() && gone(p) {
        return Ok(());
    }
    let e = r.err().map(|e| e.message()).unwrap_or_default();
    Err(format!("{} {e}", t.tx("O item continua no disco (em uso ou sem permissão). Parte dele pode ter ido para a Lixeira: analise de novo.", "The item is still on the disk (in use or without permission). Part of it may have gone to the Recycle Bin: scan again.")))
}
/// The folder where DarkHub keeps what the person made, and the vault in it: one click must not take all the passwords away.
fn ours(data: &Path) -> [String; 2] {
    [plain(data), plain(&data.join("vault.dhv"))]
}
/// The map also shows names that end in a point or a space, but the bin is asked in the way of Windows that drops both: "a." would be "a".
fn renamed(p: &Path) -> bool {
    p.components().any(|c| matches!(c, Component::Normal(n) if n.to_string_lossy().ends_with(['.', ' '])))
}
/// Not there. Being unable to look is not the same.
fn gone(p: &Path) -> bool {
    p.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}
fn to_bin(p: &Path) -> windows::core::Result<()> {
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::{FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName};
    // SAFETY: runs on its own thread; every COM object dies before CoUninitialize.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let r = (|| {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            // the warning is the last net: Windows asks instead of deleting for good
            op.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING | FOFX_EARLYFAILURE | FOFX_RECYCLEONDELETE)?;
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(p), None)?;
            op.DeleteItem(&item, None)?;
            op.PerformOperations()
        })();
        CoUninitialize();
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dh_core::i18n::Lang;

    // Only the rules are tested: nothing is sent to the real bin.
    #[test]
    fn system_places_are_refused() {
        let g = Guard::of(|k| Some(PathBuf::from(match k { "SystemDrive" => "C:", "SystemRoot" => "C:\\Windows", "ProgramFiles" => "D:\\Apps", "USERPROFILE" => "E:\\Homes\\me", _ => return None })), Some("F:\\Tools\\DarkHub\\app.exe".into()));
        for p in ["C:\\", "\\\\nas\\share", "\\\\nas\\share\\", "c:\\windows", "C:\\Windows\\Temp\\x", "\\\\?\\C:\\Windows\\x", "C:/Windows/x", "D:\\Apps\\a", "D:\\", "C:\\Users", "C:\\Users\\other", "E:\\Homes", "E:\\Homes\\me", "F:\\Tools", "F:\\Tools\\DarkHub", "C:\\ProgramData\\x", "C:\\Users\\me\\..\\..\\Windows", "C:\\Users\\me\\AppData", "C:\\Users\\other\\AppData\\Local", "C:\\Users\\me\\Documents\\"] {
            assert!(g.refuses(Path::new(p)), "{p}");
        }
        for p in ["C:\\Users\\me\\file", "C:\\Users\\me\\AppData\\Local\\App", "C:\\Users\\me\\Documents\\x", "C:\\WindowsOld", "E:\\Homes\\me\\x", "D:\\Games", "\\\\nas\\share\\x", "F:\\Tools\\other"] {
            assert!(!g.refuses(Path::new(p)), "{p}");
        }
        // what DarkHub keeps: the folder and the vault, not the rest that is in it
        let mut g = g;
        g.folders.extend(ours(Path::new("E:\\Homes\\me\\AppData\\Roaming\\DarkHub Native")));
        for (p, no) in [("", true), ("\\DarkHub Native", true), ("\\darkhub native\\VAULT.dhv", true), ("\\DarkHub Native\\clips", false), ("\\DarkHub Native\\vault.dhv.bak-x", false), ("\\DarkHub", false)] {
            assert_eq!(g.refuses(Path::new(&format!("E:\\Homes\\me\\AppData\\Roaming{p}"))), no, "{p}");
        }
        let t = I18n::new(Lang::En);
        for (p, odd) in [("D:\\x\\a.", true), ("D:\\x \\a", true), ("D:\\x\\a b.c", false), ("D:\\", false)] {
            assert_eq!(renamed(Path::new(p)), odd, "{p}");
        }
        assert!(known_folders().len() > 5);
        let none = std::env::temp_dir().join("dh-no-such-item");
        assert!(recycle(&none, 0, &t).unwrap_err().contains("did not find") || volume(&none).is_none_or(|v| !v.fixed || v.off));
        assert!(refusal(&g, Path::new("C:\\Windows\\System32"), 1, &t).unwrap().contains("System folder"));
        assert!(refusal(&g, Path::new("Z:\\$Recycle.Bin\\S-1-5\\$RAB"), 1, &t).unwrap().contains("already in"));
    }
    #[test]
    fn places_and_records_of_the_bin() {
        let sid = Path::new("D:\\$Recycle.Bin\\S-1-5-21-1");
        assert_eq!((bin_place(Path::new("D:\\x")), bin_place(Path::new("D:\\$RECYCLE.BIN")), bin_place(sid), bin_place(&sid.join("desktop.ini"))), (None, Some(Bin::Folder), Some(Bin::Folder), Some(Bin::Folder)));
        assert_eq!(bin_place(&sid.join("$RAB\\in\\it")), Some(Bin::Item { record: sid.join("$IAB"), content: sid.join("$RAB") }));
        let text: Vec<u8> = "C:\\a\\ção\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let rec = |v: u8, head: usize| [vec![v], vec![0; head - 1], text.clone()].concat();
        assert_eq!((origin(&rec(2, 28), Path::new("")), origin(&rec(1, 24), Path::new("x\\y"))), (Some("C:\\a\\ção".into()), Some("C:\\a\\ção\\x\\y".into())));
        assert_eq!((origin(&rec(3, 28), Path::new("")), origin(&[2, 0], Path::new("")), origin(&[], Path::new(""))), (None, None, None));
    }
    #[test]
    fn only_a_bin_that_takes_it() {
        let v = |fixed, off, max_mb| Some(Volume { fixed, total: 1000 << 20, off, max_mb });
        let k = |v: Option<Volume>, mb: u64| verdict(v.as_ref(), mb << 20);
        assert_eq!([k(None, 1), k(v(false, false, None), 1), k(v(true, true, None), 1), k(v(true, false, Some(10)), 11), k(v(true, false, None), 51), k(v(true, false, None), 49)], [Some("unknown"), Some("noBin"), Some("disabled"), Some("tooBig"), Some("tooBig"), None]);
        assert!(volume(&std::env::temp_dir()).is_some_and(|v| v.total > 0));
    }
}
