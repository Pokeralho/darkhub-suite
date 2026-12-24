//! A web page to PDF with the WebView2 of Windows: no window, no script, no network, and only the files the page may use.
use base64::Engine;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, CoTaskMemPWSTR, CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler, NavigationCompletedEventHandler, WebResourceRequestedEventHandler};
use windows::Win32::Foundation::RECT;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, HWND_MESSAGE, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

type R<T> = Result<T, String>;

pub fn available() -> bool {
    let mut v = PWSTR::null();
    let ok = unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut v) }.is_ok() && !v.is_null();
    drop(CoTaskMemPWSTR::from(v));
    ok
}

pub fn url(p: &Path) -> String {
    let s = p.display().to_string();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s).replace('\\', "/");
    let mut u = String::from(if s.starts_with("//") { "file:" } else { "file:///" });
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"/:-_.~".contains(&b) { u.push(b as char) } else { u += &format!("%{b:02X}") }
    }
    u
}
/// The path of a `file:` address, `None` for anything else.
fn local(u: &str) -> Option<PathBuf> {
    let s = u.split(['?', '#']).next()?.strip_prefix("file:")?;
    let s = s.strip_prefix("///").unwrap_or(s);
    let b = s.as_bytes();
    let mut v = vec![];
    let mut i = 0;
    while i < b.len() {
        match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(c)) => {
                v.push(c);
                i += 3;
            }
            (c, _) => {
                v.push(c);
                i += 1;
            }
        }
    }
    let s = String::from_utf8(v).ok()?.replace('/', "\\");
    // "..", which the browser already resolved, and a second disk or stream name have no place here
    (!s.split('\\').any(|x| x == "..") && s[2.min(s.len())..].find(':').is_none()).then(|| s.into())
}
fn allowed(u: &str, main: bool, page: &Path, roots: &[PathBuf]) -> bool {
    if u.starts_with("data:") || u.starts_with("about:") || u.starts_with("blob:") {
        return true;
    }
    let low = |p: &Path| p.display().to_string().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    local(u).is_some_and(|f| low(&f) == low(page) || (!main && roots.iter().any(|r| low(&f).starts_with(&(low(r) + "\\")))))
}

/// Blocks. `roots`: folders whose files the page may show. `profile`: where the browser keeps its things.
pub fn to_pdf(page: &Path, roots: &[PathBuf], out: &Path, profile: &Path, cancel: &AtomicBool) -> R<()> {
    // the browser needs a thread of its own with a message loop
    let b = std::thread::scope(|s| {
        s.spawn(|| unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(|e| e.message())?;
            let r = print(page, roots, profile, cancel);
            CoUninitialize();
            r
        })
        .join()
    })
    .map_err(|_| "WebView2")??;
    std::fs::write(out, b).map_err(|e| e.to_string())
}

type Slot<T> = Rc<RefCell<Option<Result<T, windows::core::Error>>>>;

unsafe fn print(page: &Path, roots: &[PathBuf], profile: &Path, cancel: &AtomicBool) -> R<Vec<u8>> {
    let e = |e: windows::core::Error| e.message();
    let end = Instant::now() + Duration::from_secs(180);
    fn wait<T>(s: &Slot<T>, end: Instant, cancel: &AtomicBool) -> R<T> {
        loop {
            if let Some(r) = s.borrow_mut().take() {
                return r.map_err(|e| e.message());
            }
            if cancel.load(Relaxed) {
                return Err("cancelled".into());
            }
            if Instant::now() > end {
                return Err("timeout".into());
            }
            unsafe {
                MsgWaitForMultipleObjectsEx(None, 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        }
    }
    unsafe {
        let o = CoreWebView2EnvironmentOptions::default();
        o.set_additional_browser_arguments("--host-resolver-rules=\"MAP * ~NOTFOUND\" --disable-background-networking".into());
        let env: Slot<Option<ICoreWebView2Environment>> = Slot::default();
        let s = env.clone();
        CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(profile), &ICoreWebView2EnvironmentOptions::from(o), &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |r, v| {
            *s.borrow_mut() = Some(r.map(|()| v));
            Ok(())
        })))
        .map_err(e)?;
        let env = wait(&env, end, cancel)?.ok_or("WebView2")?;
        let c: Slot<Option<ICoreWebView2Controller>> = Slot::default();
        let s = c.clone();
        env.CreateCoreWebView2Controller(HWND_MESSAGE, &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |r, v| {
            *s.borrow_mut() = Some(r.map(|()| v));
            Ok(())
        })))
        .map_err(e)?;
        let c = wait(&c, end, cancel)?.ok_or("WebView2")?;
        let r = (|| {
            c.SetBounds(RECT { left: 0, top: 0, right: 1000, bottom: 1400 }).map_err(e)?;
            let v = c.CoreWebView2().map_err(e)?;
            v.Settings().and_then(|s| s.SetIsScriptEnabled(false)).map_err(e)?;
            v.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL).map_err(e)?;
            let (p, roots) = (page.to_path_buf(), roots.to_vec());
            let mut token = 0;
            v.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a else { return Ok(()) };
                let mut u = PWSTR::null();
                a.Request()?.Uri(&mut u)?;
                let u = CoTaskMemPWSTR::from(u).to_string();
                let mut kind = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
                a.ResourceContext(&mut kind)?;
                // a page inside the page is refused too
                if !allowed(&u, kind == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT, &p, &roots) {
                    a.SetResponse(&env.CreateWebResourceResponse(None, 403, w!("Blocked"), w!(""))?)?;
                }
                Ok(())
            })), &mut token)
            .map_err(e)?;
            let went: Slot<bool> = Slot::default();
            let s = went.clone();
            v.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(move |_, a| {
                let mut ok = windows::core::BOOL(0);
                if let Some(a) = a {
                    a.IsSuccess(&mut ok)?;
                }
                *s.borrow_mut() = Some(Ok(ok.as_bool()));
                Ok(())
            })), &mut token)
            .map_err(e)?;
            v.Navigate(&HSTRING::from(url(page))).map_err(e)?;
            if !wait(&went, end, cancel)? {
                return Err("page".to_string());
            }
            let pdf: Slot<String> = Slot::default();
            let s = pdf.clone();
            // the protocol, unlike PrintToPdf, also writes the index of headings
            v.CallDevToolsProtocolMethod(w!("Page.printToPDF"), w!(r#"{"printBackground":true,"paperWidth":8.27,"paperHeight":11.69,"generateDocumentOutline":true,"generateTaggedPDF":true}"#), &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |r, v| {
                *s.borrow_mut() = Some(r.map(|()| v));
                Ok(())
            })))
            .map_err(e)?;
            let j: serde_json::Value = serde_json::from_str(&wait(&pdf, end, cancel)?).map_err(|e| e.to_string())?;
            base64::engine::general_purpose::STANDARD.decode(j["data"].as_str().unwrap_or("")).ok().filter(|b| b.starts_with(b"%PDF")).ok_or("PDF".to_string())
        })();
        let _ = c.Close();
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pdf, tool};
    #[test]
    fn addresses() {
        let p = Path::new(r"C:\Olá mundo\a#b.html");
        assert_eq!(url(p), "file:///C:/Ol%C3%A1%20mundo/a%23b.html");
        assert_eq!(local(&url(p)).unwrap(), p);
        assert_eq!(url(Path::new(r"\\pc\x\a.html")), "file://pc/x/a.html");
        let roots = [PathBuf::from(r"C:\Olá mundo")];
        let ok = |u: &str, main| allowed(u, main, p, &roots);
        assert!(ok(&url(p), true) && ok("file:///C:/Ol%C3%A1%20mundo/img/x.png", false) && ok("data:image/png;base64,AA", false));
        for u in ["https://e.com/x.png", "file://evil/share/x.png", "file:///C:/Windows/win.ini", "file:///C:/Ol%C3%A1%20mundo/../x", "file:///C:/Ol%C3%A1%20mundo2/x"] {
            assert!(!ok(u, false), "{u}");
        }
        assert!(!ok("file:///C:/Ol%C3%A1%20mundo/other.html", true));
        // a page opened from a network folder has that folder and no other
        let (p, roots) = (Path::new(r"\\pc\x\a.html"), [PathBuf::from(r"\\pc/x")]);
        assert!(allowed(&url(p), true, p, &roots) && allowed("file://pc/x/i.png", false, p, &roots) && !allowed("file://evil/x/i.png", false, p, &roots));
    }
    #[test]
    fn prints_only_what_the_page_may_use() {
        if !available() {
            println!("no WebView2 on this Windows: skipped");
            return;
        }
        let t = tool::Temp::new().unwrap();
        let (site, secret) = (t.0.join("um site"), t.0.join("secret"));
        std::fs::create_dir_all(&site).unwrap();
        std::fs::create_dir_all(&secret).unwrap();
        image::RgbImage::from_pixel(50, 50, image::Rgb([0, 200, 0])).save(site.join("ok.png")).unwrap();
        image::RgbImage::from_pixel(50, 50, image::Rgb([250, 0, 0])).save(secret.join("no.png")).unwrap();
        std::fs::write(site.join("in.html"), "<body style='background:#00f'>INSIDE").unwrap();
        let p = site.join("página.html");
        std::fs::write(&p, "<!DOCTYPE html><meta charset=utf-8><h1>Olá página</h1><img src=ok.png><img src='../secret/no.png'><iframe src=in.html></iframe><script>document.body.innerHTML='SCRIPT RAN'</script>").unwrap();
        let out = t.0.join("a.pdf");
        let no = AtomicBool::new(false);
        to_pdf(&p, &[site.clone()], &out, &t.0.join("profile"), &no).unwrap();
        let s = pdf::text(&out, &no).unwrap();
        assert!(s.contains("Olá página") && !s.contains("SCRIPT RAN") && !s.contains("INSIDE"), "{s}");
        let has = |i: &image::RgbImage, c: [u8; 3]| i.pixels().any(|p| p.0.iter().zip(c).all(|(a, b)| a.abs_diff(b) < 12));
        pdf::pictures(&out, &no, |i, _, _| {
            assert!(has(&i, [0, 200, 0]), "the picture beside the page shows");
            assert!(!has(&i, [250, 0, 0]) && !has(&i, [0, 0, 255]), "nothing from elsewhere shows");
            Ok(())
        })
        .unwrap();
    }
}
