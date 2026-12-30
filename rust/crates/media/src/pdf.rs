//! Text and pictures of PDF pages, with the PDFium that comes inside LibreOffice.
use crate::tool;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{HSTRING, PCSTR};

type R<T> = Result<T, String>;
type P = *mut c_void;

macro_rules! pdfium {
    ($($name:ident: fn($($t:ty),*) $(-> $r:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Lib { $($name: unsafe extern "system" fn($($t),*) $(-> $r)?,)* }
        impl Lib {
            fn load(dll: &Path) -> R<Self> {
                // its companions come from its own folder or from Windows, never from the current folder
                let h = unsafe { LoadLibraryExW(&HSTRING::from(dll), None, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_err(|e| e.message())?;
                // SAFETY: the signatures are the ones of PDFium's public headers.
                Ok(Self { $($name: unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "system" fn($($t),*) $(-> $r)?>(GetProcAddress(h, PCSTR(concat!(stringify!($name), "\0").as_ptr())).ok_or(stringify!($name))?) },)* })
            }
        }
    };
}
pdfium! {
    FPDF_InitLibrary: fn();
    FPDF_LoadMemDocument64: fn(*const u8, usize, *const c_char) -> P;
    FPDF_GetLastError: fn() -> u32;
    FPDF_GetPageCount: fn(P) -> c_int;
    FPDF_LoadPage: fn(P, c_int) -> P;
    FPDF_GetPageWidthF: fn(P) -> f32;
    FPDF_GetPageHeightF: fn(P) -> f32;
    FPDF_ClosePage: fn(P);
    FPDF_CloseDocument: fn(P);
    FPDFBitmap_CreateEx: fn(c_int, c_int, c_int, P, c_int) -> P;
    FPDFBitmap_FillRect: fn(P, c_int, c_int, c_int, c_int, c_uint) -> c_int;
    FPDFBitmap_Destroy: fn(P);
    FPDF_RenderPageBitmap: fn(P, P, c_int, c_int, c_int, c_int, c_int, c_int);
    FPDFDOC_InitFormFillEnvironment: fn(P, *mut Forms) -> P;
    FPDFDOC_ExitFormFillEnvironment: fn(P);
    FORM_OnAfterLoadPage: fn(P, P);
    FORM_OnBeforeClosePage: fn(P, P);
    FPDF_FFLDraw: fn(P, P, P, c_int, c_int, c_int, c_int, c_int, c_int);
    FPDFText_LoadPage: fn(P) -> P;
    FPDFText_CountChars: fn(P) -> c_int;
    FPDFText_GetText: fn(P, c_int, c_int, *mut u16) -> c_int;
    FPDFText_ClosePage: fn(P);
}

/// FPDF_FORMFILLINFO, version 1: what a program would answer about its window, and here there is none.
#[repr(C)]
struct Forms {
    version: c_int,
    calls: [unsafe extern "system" fn() -> usize; 15],
    js: P,
    /// Room for the fields of version 2, which this version says are not there.
    more: [usize; 32],
}
unsafe extern "system" fn nothing() -> usize {
    0
}

/// PDFium works for one caller at a time.
static LIB: Mutex<Option<Lib>> = Mutex::new(None);

/// Calls `each` with the library, the page and its number, in order.
fn pages(file: &Path, cancel: &AtomicBool, mut each: impl FnMut(&Lib, P, P, usize, usize) -> R<()>) -> R<()> {
    let b = std::fs::read(file).map_err(|e| e.to_string())?;
    let mut lib = LIB.lock().unwrap_or_else(|e| e.into_inner());
    if lib.is_none() {
        let dll = tool::soffice().ok_or("LibreOffice?")?.with_file_name("pdfiumlo.dll");
        let l = Lib::load(&dll)?;
        unsafe { (l.FPDF_InitLibrary)() };
        *lib = Some(l);
    }
    let l = lib.as_ref().expect("just loaded");
    // SAFETY: every handle is checked and closed here, and `b` outlives the document.
    unsafe {
        let d = (l.FPDF_LoadMemDocument64)(b.as_ptr(), b.len(), std::ptr::null());
        if d.is_null() {
            return Err(match (l.FPDF_GetLastError)() { 3 => "PDF?", 4 => "password", _ => "PDF" }.into());
        }
        // what was typed in a form is only drawn by its own part of the library
        let mut info = Forms { version: 1, calls: [nothing; 15], js: std::ptr::null_mut(), more: [0; 32] };
        let form = (l.FPDFDOC_InitFormFillEnvironment)(d, &mut info);
        let n = (l.FPDF_GetPageCount)(d).max(0);
        let mut r = Ok(());
        for i in 0..n {
            if cancel.load(Relaxed) {
                r = Err("cancelled".into());
                break;
            }
            let p = (l.FPDF_LoadPage)(d, i);
            if p.is_null() {
                // a document without one of its pages would pass for the whole
                r = Err(format!("PDF: {}", i + 1));
                break;
            }
            if !form.is_null() {
                (l.FORM_OnAfterLoadPage)(p, form);
            }
            r = each(l, p, form, i as usize, n as usize);
            if !form.is_null() {
                (l.FORM_OnBeforeClosePage)(p, form);
            }
            (l.FPDF_ClosePage)(p);
            if r.is_err() {
                break;
            }
        }
        if !form.is_null() {
            (l.FPDFDOC_ExitFormFillEnvironment)(form);
        }
        (l.FPDF_CloseDocument)(d);
        r
    }
}

pub fn text(file: &Path, cancel: &AtomicBool) -> R<String> {
    let mut out = String::new();
    pages(file, cancel, |l, p, _, i, _| {
        let mut u = vec![];
        unsafe {
            let t = (l.FPDFText_LoadPage)(p);
            if !t.is_null() {
                let n = (l.FPDFText_CountChars)(t).max(0);
                u = vec![0u16; n as usize + 1];
                let k = (l.FPDFText_GetText)(t, 0, n, u.as_mut_ptr()).max(1);
                u.truncate(k as usize - 1);
                (l.FPDFText_ClosePage)(t);
            }
        }
        if i > 0 {
            out.push_str("\n\n");
        }
        out.push_str(&String::from_utf16_lossy(&u).replace("\r\n", "\n"));
        Ok(())
    })?;
    Ok(joined(out.trim()))
}

/// A hyphen at the end of a line comes as a mark, and the two halves of the word side by side. Whether the hyphen is part
/// of the word is asked to the rest of the text: "docu-mento" is written whole somewhere, "guarda-chuva" is not.
fn joined(s: &str) -> String {
    const MARK: [char; 2] = ['\u{2}', '\u{fffe}'];
    // what Portuguese ties to a verb
    const TIED: [&str; 16] = ["me", "te", "se", "lhe", "lhes", "nos", "vos", "lo", "la", "los", "las", "no", "na", "nas", "o", "a"];
    if !s.contains(MARK) {
        return s.into();
    }
    let low = s.to_lowercase();
    let known: std::collections::HashSet<&str> = low.split(|c: char| !c.is_alphanumeric() && c != '-').collect();
    let mut parts = s.split(MARK);
    let mut out = parts.next().unwrap_or("").to_string();
    for p in parts {
        let left = out.rsplit(|c: char| !c.is_alphanumeric()).next().unwrap_or("").to_lowercase();
        let right = p.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("");
        let word = |x: &str| !x.is_empty() && x.chars().all(char::is_alphabetic);
        let low = right.to_lowercase();
        let whole = word(&left) && word(right) && right.starts_with(char::is_lowercase) && (known.contains(format!("{left}{low}").as_str()) || !known.contains(format!("{left}-{low}").as_str()) && !TIED.contains(&low.as_str()));
        if !whole {
            out.push('-');
        }
        out.push_str(p);
    }
    out
}

/// Every page at 144 dpi, handed over one at a time: a whole book would not fit in memory.
pub fn pictures(file: &Path, cancel: &AtomicBool, mut each: impl FnMut(image::RgbImage, usize, usize) -> R<()>) -> R<()> {
    pages(file, cancel, |l, p, form, i, n| {
        let (w, h) = unsafe { ((l.FPDF_GetPageWidthF)(p), (l.FPDF_GetPageHeightF)(p)) };
        // posters: at most 16 thousand pixels on a side
        let k = 2f32.min(16000.0 / w.max(h).max(1.0));
        let (w, h) = (((w * k).round() as i32).max(1), ((h * k).round() as i32).max(1));
        let mut b = vec![0u8; w as usize * h as usize * 4];
        unsafe {
            let m = (l.FPDFBitmap_CreateEx)(w, h, 3, b.as_mut_ptr().cast(), w * 4); // BGRx
            if m.is_null() {
                return Err("bitmap".into());
            }
            (l.FPDFBitmap_FillRect)(m, 0, 0, w, h, 0xffff_ffff);
            (l.FPDF_RenderPageBitmap)(m, p, 0, 0, w, h, 0, 1); // with annotations
            if !form.is_null() {
                (l.FPDF_FFLDraw)(form, m, p, 0, 0, w, h, 0, 1);
            }
            (l.FPDFBitmap_Destroy)(m);
        }
        let rgb = b.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0]]).collect();
        each(image::RgbImage::from_raw(w as u32, h as u32, rgb).ok_or("bitmap")?, i, n)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn words_cut_at_the_end_of_a_line() {
        assert_eq!(joined("O docu\u{2}mento. Um guarda\u{fffe}chuva, o guarda-chuva. Ele foi\u{2}se. De 10\u{2}20. A Ana\u{2}Rita. Fim\u{2}"), "O documento. Um guarda-chuva, o guarda-chuva. Ele foi-se. De 10-20. A Ana-Rita. Fim-");
        assert_eq!(joined("a pes\u{2}te, a peste"), "a peste, a peste");
    }
    /// A page with text and a filled form field, and an empty second page.
    #[test]
    fn text_and_pictures() {
        let t = tool::Temp::new().unwrap();
        let f = t.0.join("a.pdf");
        let stream = |s: &str| format!("<</Length {}>>stream\n{s}\nendstream", s.len());
        let objs = [
            "<</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[6 0 R]>>>>".to_string(),
            "<</Type/Pages/Kids[3 0 R 8 0 R]/Count 2>>".into(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 100]/Contents 4 0 R/Resources<</Font<</F 5 0 R>>>>/Annots[6 0 R]>>".into(),
            stream("BT /F 18 Tf 10 60 Td (Hello PDF) Tj ET"),
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".into(),
            "<</Type/Annot/Subtype/Widget/FT/Tx/T(x)/F 4/Rect[150 10 190 30]/AP<</N 7 0 R>>>>".into(),
            "<</Type/XObject/Subtype/Form/BBox[0 0 40 20]/Length 28>>stream\n1 0 0 rg 0 0 40 20 re f     \nendstream".into(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 50 50]>>".into(),
        ];
        let mut b = String::from("%PDF-1.7\n");
        let mut at = vec![];
        for (i, o) in objs.iter().enumerate() {
            at.push(b.len());
            b += &format!("{} 0 obj{o}endobj\n", i + 1);
        }
        let x = b.len();
        b += "xref\n0 9\n0000000000 65535 f \n";
        at.iter().for_each(|a| b += &format!("{a:010} 00000 n \n"));
        std::fs::write(&f, b + &format!("trailer<</Root 1 0 R/Size 9>>\nstartxref\n{x}\n%%EOF")).unwrap();
        let no = AtomicBool::new(false);
        assert_eq!(text(&f, &no).unwrap(), "Hello PDF");
        let mut v = vec![];
        pictures(&f, &no, |i, n, all| {
            v.push((i, n, all));
            Ok(())
        })
        .unwrap();
        assert_eq!(v.iter().map(|x| (x.0.dimensions(), x.1, x.2)).collect::<Vec<_>>(), [((400, 200), 0, 2), ((100, 100), 1, 2)]);
        assert_eq!((v[0].0.get_pixel(340, 160).0, v[0].0.get_pixel(5, 5).0), ([255, 0, 0], [255; 3]), "the form field shows");
        assert!(v[0].0.pixels().any(|p| p.0 == [0; 3]), "the text shows");
        std::fs::write(&f, b"nothing").unwrap();
        assert!(text(&f, &no).is_err());
        assert_eq!(text(&t.0.join("a.pdf"), &AtomicBool::new(true)).unwrap_err(), "PDF?");
    }
}
