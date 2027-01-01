//! Files that are on no disk yet: an attachment of a mail program, a picture of a browser, what was copied in a remote desktop.
//! Whoever has them gives their names and then what is in each. They are written in a folder of ours, and go from there to
//! where the person wants them as any other copy does: with the question about equal names, and with Undo.
use crate::task::Talk;
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::StructuredStorage::StgCreateDocfile;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::{DROPEFFECT_COPY, OleGetClipboard, OleInitialize, OleUninitialize, ReleaseStgMedium};
use windows::Win32::UI::Shell::IDataObjectAsyncCapability;
use windows::core::*;

/// Of a `FILEDESCRIPTORW`.
const ONE: usize = 592;
const MARK: &str = "DarkHubFiles-loose-";

/// Their names, and what is in each.
fn formats() -> [u16; 2] {
    unsafe { [RegisterClipboardFormatW(w!("FileGroupDescriptorW")) as u16, RegisterClipboardFormatW(w!("FileContents")) as u16] }
}
fn format(kind: u16, n: i32, how: TYMED) -> FORMATETC {
    FORMATETC { cfFormat: kind, dwAspect: DVASPECT_CONTENT.0, lindex: n, tymed: how.0 as u32, ..Default::default() }
}
pub fn on_clipboard() -> bool {
    unsafe { IsClipboardFormatAvailable(u32::from(formats()[0])) }.is_ok()
}
pub fn has(d: &IDataObject) -> bool {
    unsafe { d.QueryGetData(&format(formats()[0], -1, TYMED_HGLOBAL)) }.is_ok()
}
/// What is in memory, where it is: it may be large.
fn with<R>(m: &STGMEDIUM, f: impl FnOnce(&[u8]) -> R) -> R {
    unsafe {
        let g = if m.tymed == TYMED_HGLOBAL.0 as u32 { m.u.hGlobal } else { HGLOBAL::default() };
        let p = if g.is_invalid() { std::ptr::null_mut() } else { GlobalLock(g).cast::<u8>() };
        if p.is_null() {
            return f(&[]);
        }
        let r = f(std::slice::from_raw_parts(p, GlobalSize(g)));
        let _ = GlobalUnlock(g);
        r
    }
}
/// The zone that the other program says they came from (3 is the internet): Windows warns about what has it before opening.
fn zone(d: &IDataObject) -> Option<u32> {
    unsafe {
        let mut m = d.GetData(&format(RegisterClipboardFormatW(w!("ZoneIdentifier")) as u16, -1, TYMED_HGLOBAL)).ok()?;
        let z = with(&m, |b| b.first_chunk().map(|b| u32::from_le_bytes(*b)));
        ReleaseStgMedium(&mut m);
        z.filter(|z| (3..=4).contains(z))
    }
}

#[derive(Debug, PartialEq)]
struct Loose {
    /// Below the folder where they go.
    name: PathBuf,
    dir: bool,
    size: Option<u64>,
}
/// Another program wrote the name, and maybe whoever sent the mail: it never leaves the folder where it was put.
pub fn safe(name: &str) -> Option<PathBuf> {
    let mut p = PathBuf::new();
    for part in name.split(['\\', '/']) {
        let s: String = part.chars().map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
        let s = s.trim().trim_end_matches(['.', ' ']);
        if s.is_empty() {
            continue; // also the ones that only have points
        }
        // Windows takes 255 in all, and one more with the same name gets a number
        let (a, end) = crate::disk::split(s);
        let end = if end.encode_utf16().count() < 40 { end } else { "" };
        let mut room = 230 - end.encode_utf16().count();
        let short: String = if end.is_empty() { s } else { a }.chars().take_while(|c| room.checked_sub(c.len_utf16()).inspect(|r| room = *r).is_some()).collect();
        let s = format!("{}{end}", short.trim_end());
        let first = s.split('.').next().unwrap_or_default().trim().to_uppercase();
        let device = ["CON", "PRN", "AUX", "NUL"].contains(&&*first) || first.len() == 4 && ["COM", "LPT"].iter().any(|d| first.starts_with(d)) && first.as_bytes()[3].is_ascii_digit();
        p.push(if device { format!("_{s}") } else { s });
    }
    (!p.as_os_str().is_empty()).then_some(p)
}
/// By their places in the list: `None` is one that cannot be written.
fn read(b: &[u8]) -> Vec<Option<Loose>> {
    let n = |b: &[u8], at: usize| u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]]);
    if b.len() < 4 {
        return vec![];
    }
    b[4..].chunks_exact(ONE).take(n(b, 0) as usize).map(|d| {
        let name: Vec<u16> = d[72..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
        let has = n(d, 0);
        Some(Loose { name: safe(&String::from_utf16_lossy(&name))?, dir: has & 4 != 0 && n(d, 36) & 16 != 0, size: (has & 0x40 != 0).then(|| u64::from(n(d, 64)) << 32 | u64::from(n(d, 68))) })
    }).collect()
}

/// The folders that this program made, and only them: a person may copy from one with the same kind of name.
fn ours() -> MutexGuard<'static, HashSet<PathBuf>> {
    static OURS: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Default::default);
    OURS.lock().unwrap_or_else(|e| e.into_inner())
}
/// The folder of ours where these are, which goes away once they arrived.
pub fn home(l: &[PathBuf]) -> Option<PathBuf> {
    let d = l.first()?.parent()?;
    ours().contains(d).then(|| d.into())
}
/// It goes away, with what is still in it.
pub fn leave(d: &Path) {
    let _ = std::fs::remove_dir_all(d);
    ours().remove(d);
}
/// What another program holds out, for another thread to take: the window goes on meanwhile.
#[derive(Clone, Debug)]
pub struct Held(Arc<Hold>);
#[derive(Debug)]
struct Hold {
    data: AgileReference<IDataObject>,
    wait: AgileReference<IDataObjectAsyncCapability>,
    told: AtomicBool,
}
impl PartialEq for Held {
    fn eq(&self, o: &Self) -> bool {
        Arc::ptr_eq(&self.0, &o.0)
    }
}
impl Hold {
    /// The other program may let go of it.
    fn end(&self, how: HRESULT) {
        if !self.told.swap(true, Relaxed) && let Ok(w) = self.wait.resolve() {
            let _ = unsafe { w.EndOperation(how, None, if how.is_ok() { DROPEFFECT_COPY.0 } else { 0 }) };
        }
    }
}
impl Drop for Hold {
    fn drop(&mut self) {
        self.end(E_ABORT);
    }
}
impl Held {
    /// None: the other program only waits for as long as the drop itself takes, and it has to be now.
    pub fn new(d: &IDataObject) -> Option<Self> {
        unsafe {
            let w: IDataObjectAsyncCapability = d.cast().ok()?;
            if !w.GetAsyncMode().ok()?.as_bool() {
                return None;
            }
            let (data, wait) = (AgileReference::new(d).ok()?, AgileReference::new(&w).ok()?);
            w.StartOperation(None).ok()?;
            Some(Self(Arc::new(Hold { data, wait, told: AtomicBool::new(false) })))
        }
    }
    pub fn take(&self, talk: &Talk) -> Result<Vec<PathBuf>> {
        let r = self.0.data.resolve().and_then(|d| pour(&d, talk));
        self.0.end(r.as_ref().map_or_else(|e| e.code(), |_| S_OK));
        r
    }
}
/// What the clipboard has.
pub fn paste(talk: &Talk) -> Result<Vec<PathBuf>> {
    unsafe {
        OleInitialize(None)?;
        let r = OleGetClipboard().and_then(|d| pour(&d, talk));
        OleUninitialize();
        r
    }
}
/// What is in one. Most give any of these at once; the archives of the explorer of Windows are asked for one at a time.
fn inside(d: &IDataObject, n: i32) -> Result<STGMEDIUM> {
    let ask = |how| unsafe { d.GetData(&format(formats()[1], n, how)) };
    // the first refusal is the one that says why
    ask(TYMED(TYMED_ISTREAM.0 | TYMED_HGLOBAL.0 | TYMED_ISTORAGE.0)).or_else(|e| [TYMED_ISTREAM, TYMED_HGLOBAL, TYMED_ISTORAGE].into_iter().find_map(|how| ask(how).ok()).ok_or(e))
}
/// Writes them all, or none: the ones of the first level, whole.
pub fn pour(d: &IDataObject, talk: &Talk) -> Result<Vec<PathBuf>> {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("{MARK}{}-{}", std::process::id(), N.fetch_add(1, Relaxed)));
    std::fs::create_dir_all(&dir)?;
    ours().insert(dir.clone());
    // of an archive that Windows shows as a folder and does not give: our own 7-Zip takes it out
    let r = fill(d, &dir, talk).or_else(|e| {
        let l = archived(d).filter(|_| !talk.stopped()).ok_or_else(|| e.clone())?;
        for left in crate::disk::inside(&dir) {
            let _ = std::fs::remove_file(left.path()).or_else(|_| std::fs::remove_dir_all(left.path()));
        }
        crate::pack::taken(&l, &dir).map_err(|why| if why == crate::pack::Fail::Locked { e } else { Error::new(E_FAIL, why.to_string()) })
    });
    if r.is_err() {
        leave(&dir);
    }
    r
}
/// The places of these in an archive of the disk. None: one of them is something else.
fn archived(d: &IDataObject) -> Option<Vec<PathBuf>> {
    use windows::Win32::UI::Shell::{IShellItemArray, SHCreateShellItemArrayFromDataObject, SIGDN_DESKTOPABSOLUTEPARSING};
    unsafe {
        let a: IShellItemArray = SHCreateShellItemArrayFromDataObject(d).ok()?;
        let l = (0..a.GetCount().ok()?).map(|n| {
            let s = a.GetItemAt(n).ok()?.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING).ok()?;
            let p = PathBuf::from(s.to_string().unwrap_or_default());
            CoTaskMemFree(Some(s.0.cast()));
            crate::inner::at(&p).is_some_and(|x| !x.1.as_os_str().is_empty()).then_some(p)
        }).collect::<Option<Vec<_>>>()?;
        (!l.is_empty()).then_some(l)
    }
}
/// As browsers do; a disk that cannot keep it goes without.
fn mark(p: &Path, zone: Option<u32>) {
    if let Some(z) = zone {
        let mut p = p.as_os_str().to_owned();
        p.push(":Zone.Identifier");
        let _ = std::fs::write(p, format!("[ZoneTransfer]\r\nZoneId={z}\r\n"));
    }
}
fn fill(d: &IDataObject, dir: &Path, talk: &Talk) -> Result<Vec<PathBuf>> {
    let mut l = unsafe {
        let mut m = d.GetData(&format(formats()[0], -1, TYMED_HGLOBAL))?;
        let l = with(&m, read);
        ReleaseStgMedium(&mut m);
        l
    };
    // not all say which ones are folders: the ones that have others inside
    let said: HashSet<String> = l.iter().flatten().filter(|x| x.dir).map(|x| crate::task::key(&x.name)).collect();
    let up: HashSet<String> = l.iter().flatten().flat_map(|x| x.name.ancestors().skip(1).map(crate::task::key)).filter(|k| !said.contains(k)).collect();
    l.iter_mut().flatten().for_each(|x| x.dir |= up.contains(&crate::task::key(&x.name)));
    let (size, zone) = (l.iter().flatten().filter_map(|x| x.size).fold(0u64, u64::saturating_add), zone(d));
    let (mut top, mut tops, mut taken, mut done, many) = (vec![], HashSet::new(), HashSet::new(), 0u64, l.len() as u64);
    for (n, x) in l.into_iter().enumerate().filter_map(|(n, x)| Some((n, x?))) {
        if talk.stopped() {
            return Err(HRESULT::from_win32(ERROR_CANCELLED.0).into());
        }
        let mut to = dir.join(&x.name);
        // two mails may bring the same name
        for k in 2.. {
            if x.dir || !to.is_dir() && taken.insert(crate::task::key(&to)) {
                break;
            }
            let name = x.name.file_name().unwrap_or_default().to_string_lossy();
            let (a, end) = crate::disk::split(&name);
            to = dir.join(x.name.with_file_name(format!("{a} ({k}){end}")));
        }
        let first = dir.join(to.strip_prefix(dir).ok().and_then(|p| p.components().next()).ok_or(E_FAIL)?);
        if tops.insert(crate::task::key(&first)) {
            top.push(first);
        }
        if x.dir {
            std::fs::create_dir_all(&to)?;
            continue;
        }
        std::fs::create_dir_all(to.parent().unwrap_or(dir))?;
        talk.item(x.name.display().to_string());
        talk.progress(if size > 0 { done as f32 / size as f32 } else { 0.0 }, (done, size.max(done)), (n as u64, many));
        let mut f = std::fs::File::create(&to)?;
        unsafe {
            // a mail of Outlook comes as a storage, and not as bytes
            let mut m = inside(d, n as i32)?;
            if m.tymed == TYMED_ISTORAGE.0 as u32 {
                drop(f);
                let r = (*m.u.pstg).as_ref().ok_or(Error::from(DV_E_TYMED)).and_then(|s| {
                    let new = StgCreateDocfile(&HSTRING::from(to.as_os_str()), STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE, None)?;
                    s.CopyTo(None, None, &new)?;
                    new.Commit(STGC_DEFAULT.0 as u32)
                });
                ReleaseStgMedium(&mut m);
                r?;
                mark(&to, zone);
                continue;
            }
            let mut put = || -> Result<()> {
                if m.tymed == TYMED_HGLOBAL.0 as u32 {
                    return with(&m, |b| {
                        // its room is rounded up: only the size says where it ends
                        let end = x.size.map_or(b.len(), |s| b.len().min(s as usize));
                        done += end as u64;
                        Ok(f.write_all(&b[..end])?)
                    });
                }
                let s = (m.tymed == TYMED_ISTREAM.0 as u32).then(|| (*m.u.pstm).clone()).flatten().ok_or(DV_E_TYMED)?;
                let _ = s.Seek(0, STREAM_SEEK_SET, None); // some come at their end
                let mut b = vec![0u8; 256 << 10];
                loop {
                    let mut got = 0;
                    s.Read(b.as_mut_ptr().cast(), b.len() as u32, Some(&mut got)).ok()?;
                    if got == 0 {
                        return Ok(());
                    }
                    f.write_all(&b[..got as usize])?;
                    done += u64::from(got);
                    talk.progress(if size > 0 { done as f32 / size as f32 } else { 0.0 }, (done, size.max(done)), (n as u64, many));
                    if talk.stopped() {
                        return Err(HRESULT::from_win32(ERROR_CANCELLED.0).into());
                    }
                }
            };
            let r = put();
            ReleaseStgMedium(&mut m);
            r?;
        }
        drop(f);
        mark(&to, zone);
    }
    if top.is_empty() { Err(ERROR_FILE_NOT_FOUND.into()) } else { Ok(top) }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::disk::tests::Temp;
    use crate::shell::{self, Back, Do};
    use crate::task::Answer;
    use std::mem::ManuallyDrop;
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc};
    use windows::Win32::UI::Shell::{IDataObjectAsyncCapability_Impl, SHCreateMemStream};

    type One = (&'static str, bool, &'static [u8], bool);
    /// A mail program: names, whether it is a folder, what is in it, and whether it comes as a stream. A `.msg` comes as a storage.
    /// With a list, it waits for them to be taken later, and writes there how that began and ended.
    #[implement(IDataObject, IDataObjectAsyncCapability)]
    struct Mail(Vec<One>, Option<Arc<Mutex<Vec<i32>>>>);
    fn mail(l: Vec<One>) -> IDataObject {
        Mail(l, None).into()
    }
    #[allow(non_snake_case)]
    impl IDataObjectAsyncCapability_Impl for Mail_Impl {
        fn SetAsyncMode(&self, _: BOOL) -> Result<()> { Ok(()) }
        fn GetAsyncMode(&self) -> Result<BOOL> { Ok(self.1.is_some().into()) }
        fn StartOperation(&self, _: Ref<IBindCtx>) -> Result<()> { self.1.as_ref().map(|l| l.lock().unwrap().push(1)).ok_or(E_FAIL.into()) }
        fn InOperation(&self) -> Result<BOOL> { Ok(false.into()) }
        fn EndOperation(&self, how: HRESULT, _: Ref<IBindCtx>, _: u32) -> Result<()> { self.1.as_ref().map(|l| l.lock().unwrap().push(how.0)).ok_or(E_FAIL.into()) }
    }
    fn global(b: &[u8]) -> STGMEDIUM {
        unsafe {
            let g = GlobalAlloc(GMEM_MOVEABLE, b.len().max(1)).unwrap();
            std::ptr::copy_nonoverlapping(b.as_ptr(), GlobalLock(g).cast(), b.len());
            let _ = GlobalUnlock(g);
            STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: g }, pUnkForRelease: ManuallyDrop::new(None) }
        }
    }
    fn list(l: &[(&str, bool, &[u8], bool)]) -> Vec<u8> {
        let mut b = (l.len() as u32).to_le_bytes().to_vec();
        for (name, dir, inside, _) in l {
            let mut d = vec![0u8; ONE];
            d[0] = 0x44;
            d[36] = if *dir { 16 } else { 128 };
            d[68..72].copy_from_slice(&(inside.len() as u32).to_le_bytes());
            for (n, c) in name.encode_utf16().enumerate() {
                d[72 + n * 2..74 + n * 2].copy_from_slice(&c.to_le_bytes());
            }
            b.extend(d);
        }
        b
    }
    #[allow(non_snake_case)]
    impl IDataObject_Impl for Mail_Impl {
        fn GetData(&self, f: *const FORMATETC) -> Result<STGMEDIUM> {
            let (f, [names, inside]) = (unsafe { &*f }, formats());
            if f.cfFormat == names {
                return Ok(global(&list(&self.0)));
            }
            if f.cfFormat == unsafe { RegisterClipboardFormatW(w!("ZoneIdentifier")) } as u16 {
                return Ok(global(&3u32.to_le_bytes()));
            }
            let x = self.0.get(f.lindex as usize).filter(|_| f.cfFormat == inside).ok_or(DV_E_FORMATETC)?;
            if x.0.ends_with(".msg") {
                if f.tymed & TYMED_ISTORAGE.0 as u32 == 0 {
                    return Err(DV_E_TYMED.into());
                }
                let s = unsafe { StgCreateDocfile(None, STGM_CREATE | STGM_READWRITE | STGM_SHARE_EXCLUSIVE | STGM_DELETEONRELEASE, None)? };
                unsafe { s.CreateStream(w!("inside"), STGM_CREATE | STGM_WRITE | STGM_SHARE_EXCLUSIVE, 0, 0)?.Write(x.2.as_ptr().cast(), x.2.len() as u32, None).ok()? };
                return Ok(STGMEDIUM { tymed: TYMED_ISTORAGE.0 as u32, u: STGMEDIUM_0 { pstg: ManuallyDrop::new(Some(s)) }, pUnkForRelease: ManuallyDrop::new(None) });
            }
            if !x.3 {
                return Ok(global(x.2));
            }
            let s = unsafe { SHCreateMemStream(Some(x.2)) };
            // left at its end, as some do
            let _ = unsafe { s.as_ref().unwrap().Seek(0, STREAM_SEEK_END, None) };
            Ok(STGMEDIUM { tymed: TYMED_ISTREAM.0 as u32, u: STGMEDIUM_0 { pstm: ManuallyDrop::new(s) }, pUnkForRelease: ManuallyDrop::new(None) })
        }
        fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn QueryGetData(&self, f: *const FORMATETC) -> HRESULT { if unsafe { (*f).cfFormat } == formats()[0] { S_OK } else { DV_E_FORMATETC } }
        fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, _: *mut FORMATETC) -> HRESULT { E_NOTIMPL }
        fn SetData(&self, _: *const FORMATETC, _: *const STGMEDIUM, _: BOOL) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn EnumFormatEtc(&self, _: u32) -> Result<IEnumFORMATETC> { Err(E_NOTIMPL.into()) }
        fn DAdvise(&self, _: *const FORMATETC, _: u32, _: Ref<IAdviseSink>) -> Result<u32> { Err(E_NOTIMPL.into()) }
        fn DUnadvise(&self, _: u32) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn EnumDAdvise(&self) -> Result<IEnumSTATDATA> { Err(E_NOTIMPL.into()) }
    }

    #[test]
    fn a_name_never_leaves_its_folder() {
        let s = |n: &str| safe(n).map(|p| p.display().to_string());
        for (from, to) in [("nota.pdf", "nota.pdf"), (r"..\..\a.exe", "a.exe"), (r"C:\Windows\x.dll", r"C_\Windows\x.dll"), ("/etc/x", r"etc\x"), ("a:b.txt", "a_b.txt"), ("fim. ", "fim"), ("NUL.txt", "_NUL.txt"), ("com1", "_com1"), ("comum", "comum")] {
            assert_eq!(s(from).as_deref(), Some(to), "{from}");
        }
        // room for a number, and the end stays
        let long = s(&format!("{}.pdf", "\u{1F4C4}".repeat(125))).unwrap();
        assert!(long.ends_with(".pdf") && (200..=230).contains(&long.encode_utf16().count()));
        assert_eq!(s(&"a.".repeat(130)).unwrap().len(), 230);
        assert!(s("..").is_none() && s("").is_none() && s(r"\\").is_none());
        assert!(read(&[9, 0, 0, 0, 1, 2]).is_empty() && read(&[]).is_empty());
    }
    /// Only in the temporary folder.
    #[test]
    fn a_mail_a_folder_in_two_ways_and_who_waits() {
        let com = unsafe { OleInitialize(None) };
        let all = || vec![("carta.msg", false, &b"oi"[..], false), ("Fotos", true, b"", false), (r"fotos\a.txt", false, b"a", true), ("FOTOS", false, b"b", false)];
        let talk = Talk::new(|| {});
        let l = pour(&mail(all()), &talk).unwrap();
        let ours = home(&l).unwrap();
        // the folder counts once, and the file with its name got a number
        assert_eq!(l, ["carta.msg", "Fotos", "FOTOS (2)"].map(|n| ours.join(n)));
        assert!(std::fs::read(&l[0]).unwrap().starts_with(&[0xD0, 0xCF, 0x11, 0xE0]), "a whole document, not only what is in it");
        assert_eq!((std::fs::read(ours.join(r"Fotos\a.txt")).unwrap(), std::fs::read(&l[2]).unwrap()), (b"a".to_vec(), b"b".to_vec()));
        for f in ["carta.msg", r"Fotos\a.txt", "FOTOS (2)"] {
            assert!(std::fs::read_to_string(ours.join(format!("{f}:Zone.Identifier"))).unwrap().contains("ZoneId=3"), "{f}: Windows warns about it");
        }
        // a folder with the same kind of name that is not of this program is the person's
        let other = std::env::temp_dir().join(format!("{MARK}of-a-person"));
        assert!(home(&[other.join("a")]).is_none());
        leave(&ours);
        assert!(!ours.exists() && home(&l).is_none());
        // who does not wait is asked at once; who waits is told how it ended, also when nobody took them
        assert!(Held::new(&mail(all())).is_none());
        let told = Arc::new(Mutex::new(vec![]));
        let d: IDataObject = Mail(all(), Some(told.clone())).into();
        let l = Held::new(&d).unwrap().take(&talk).unwrap();
        leave(&home(&l).unwrap());
        drop(Held::new(&d).unwrap());
        talk.stop.store(true, Relaxed);
        assert!(Held::new(&d).unwrap().take(&talk).is_err());
        assert_eq!(*told.lock().unwrap(), [1, 0, 1, E_ABORT.0, 1, HRESULT::from_win32(ERROR_CANCELLED.0).0]);
        drop(d);
        if com.is_ok() {
            unsafe { OleUninitialize() };
        }
    }
    /// What a window of Windows holds out when it is dragged from: all that is in this archive.
    fn of_windows(file: &Path) -> Result<IDataObject> {
        use windows::Win32::UI::Shell::*;
        unsafe {
            let i: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(file.as_os_str()), None)?;
            let e: IEnumShellItems = i.BindToHandler(None, &BHID_EnumItems)?;
            let mut ids = vec![];
            loop {
                let (mut one, mut n) = ([None], 0);
                let _ = e.Next(&mut one, Some(&mut n));
                let Some(x) = one[0].take() else { break };
                ids.push(SHGetIDListFromObject(&x)?);
            }
            let l: Vec<*const Common::ITEMIDLIST> = ids.iter().map(|p| p.cast_const()).collect();
            let d = SHCreateShellItemArrayFromIDLists(&l)?.BindToHandler(None, &BHID_DataObject);
            ids.into_iter().for_each(|p| CoTaskMemFree(Some(p.cast())));
            d
        }
    }
    #[test]
    #[ignore = "asks the archives of Windows: only in the VM"]
    fn vm_what_comes_from_an_archive_open_in_windows() {
        let _ = unsafe { OleInitialize(None) };
        let t = Temp::new("of-windows").with(&["bin/", "bin/D3D12/", "bin/D3D12/core.dll", "bin/vazia/", "bin/é.txt", "leia.txt"]);
        let mut bad = vec![];
        for end in ["zip", "7z"] {
            let f = t.0.join(format!("x.{end}"));
            crate::pack::work(&crate::pack::Work::In(vec![t.0.join("bin"), t.0.join("leia.txt")], f.clone()), None, &Default::default(), 0, &shell::tests::quiet(), &|_| {}).unwrap();
            let d = match of_windows(&f) { Ok(d) => d, Err(e) => { bad.push(format!("{end}: {e}")); continue } };
            println!("{end}: places {:?}", archived(&d));
            unsafe {
                let e = d.EnumFormatEtc(DATADIR_GET.0 as u32).unwrap();
                let mut f = [FORMATETC::default()];
                while e.Next(&mut f, None) == S_OK {
                    let mut b = [0u16; 80];
                    let n = windows::Win32::System::DataExchange::GetClipboardFormatNameW(u32::from(f[0].cfFormat), &mut b);
                    println!("  has {} {} {}", f[0].cfFormat, String::from_utf16_lossy(&b[..n as usize]), f[0].tymed);
                }
            }
            println!("{end}: as files {}, as loose {}", unsafe { d.QueryGetData(&format(15, -1, TYMED_HGLOBAL)) }.is_ok(), has(&d));
            if let Ok(mut m) = unsafe { d.GetData(&format(formats()[0], -1, TYMED_HGLOBAL)) } {
                let (l, raw) = with(&m, |b| (read(b), b[4..].chunks_exact(ONE).map(|d| (d[0], d[1], d[36])).collect::<Vec<_>>()));
                unsafe { ReleaseStgMedium(&mut m) };
                for (n, x) in l.iter().enumerate() {
                    let r: Vec<String> = [13, 4, 1, 8].iter().map(|k| match unsafe { d.GetData(&format(formats()[1], n as i32, TYMED(*k))) } { Ok(mut m) => { let t = m.tymed; unsafe { ReleaseStgMedium(&mut m) }; format!("{k}:ok {t}") } Err(e) => format!("{k}:{:X}", e.code().0) }).collect();
                    println!("  {n} {x:?} {:?} {r:?}", raw.get(n));
                }
            }
            match pour(&d, &Talk::new(|| {})) {
                Ok(l) => {
                    let h = home(&l).unwrap();
                    let text = |n: &str| std::fs::read_to_string(h.join(n)).unwrap_or_else(|e| format!("{n}: {e}"));
                    for n in ["bin/D3D12/core.dll", "bin/é.txt", "leia.txt"] {
                        if text(n) != n { bad.push(format!("{end}: {}", text(n))) }
                    }
                    if !h.join("bin/vazia").is_dir() { bad.push(format!("{end}: the empty folder")) }
                    leave(&h);
                }
                Err(e) => bad.push(format!("{end}: {e}")),
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
    #[test]
    #[ignore = "uses the Recycle Bin of Windows: only in the VM"]
    fn vm_what_a_mail_program_gives_is_written_and_goes_back() {
        let _one = shell::tests::sweep();
        let t = Temp::new("work-loose").with(&["nota.txt"]);
        let d = mail(vec![("fotos", true, b"", false), (r"fotos\a.jpg", false, b"uma foto", true), ("nota.txt", false, b"nova", false), ("nota.txt", false, b"outra", true), (r"..\..\fora.txt", false, b"", false)]);
        assert!(has(&d));
        let talk = Arc::new(Talk::answers(Answer::Both));
        let l = pour(&d, &talk).unwrap();
        let from = home(&l).unwrap();
        let r = shell::work(Do::Copy(l, t.0.clone()), 0, &talk);
        assert!(r.error.is_none() && r.failed.is_empty() && r.back.iter().all(|b| matches!(b, Back::Bin(_))), "{r:?}");
        let read = |n: &str| std::fs::read(t.0.join(n)).ok();
        assert_eq!((read(r"fotos\a.jpg").as_deref(), read("fora.txt").as_deref()), (Some(&b"uma foto"[..]), Some(&b""[..])));
        // the one that was there, and the two that came
        let mut all: Vec<_> = std::fs::read_dir(&t.0).unwrap().flatten().filter(|e| e.path().is_file()).map(|e| std::fs::read(e.path()).unwrap()).collect();
        all.sort();
        assert_eq!(all, [&b""[..], b"nota.txt", b"nova", b"outra"]);
        assert!(!from.exists(), "nothing stays in the folder of ours");
        shell::work(Do::Undo(r.back), 0, &talk);
        assert_eq!(std::fs::read_dir(&t.0).unwrap().count(), 1);
        // stopped in the middle: nothing is left anywhere
        talk.stop.store(true, Relaxed);
        assert!(pour(&d, &talk).is_err());
    }
}
