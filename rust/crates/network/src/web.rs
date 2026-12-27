//! A web page inside the DarkHub window, in the WebView2 of Windows. Every page has a profile of its own under the app's
//! data, no camera, microphone, location or notifications, and opens no window: links go to the browser of the user.
use dh_core::sys;
use eframe::egui::{self, Rect, ViewportCommand};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{ContainsFullScreenElementChangedEventHandler, DOMContentLoadedEventHandler, LaunchingExternalUriSchemeEventHandler, NavigationCompletedEventHandler, NavigationStartingEventHandler};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, IsWindowVisible, KillTimer, SetTimer, WS_EX_TOOLWINDOW};
use windows::core::{HSTRING, Interface, PWSTR};
use wry::raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
use wry::{NewWindowResponse, PermissionResponse, WebContext, WebView, WebViewBuilder, WebViewExtWindows};

#[derive(Debug, PartialEq)]
pub enum Go {
    Stay,
    Outside,
    Drop,
}
/// An embedded site stays on the web. Magnet links and Windows settings open outside; any other scheme is dropped.
pub fn rule(url: &str) -> Go {
    match url.split_once(':').map(|x| x.0.to_ascii_lowercase()).as_deref() {
        Some("https" | "http" | "about" | "blob" | "data") => Go::Stay,
        Some("magnet" | "ms-settings") => Go::Outside,
        _ => Go::Drop,
    }
}

/// Does any program open this kind of link? Classic programs have a command, store apps only an id.
fn has_program(scheme: &str) -> bool {
    use windows::Win32::UI::Shell::{ASSOCF_IS_PROTOCOL, ASSOCSTR, ASSOCSTR_APPID, ASSOCSTR_COMMAND, AssocQueryStringW};
    let ask = |what: ASSOCSTR| {
        let mut n = 0;
        _ = unsafe { AssocQueryStringW(ASSOCF_IS_PROTOCOL, what, &HSTRING::from(scheme), None, None, &mut n) };
        n > 1 // characters, with the zero at the end
    };
    ask(ASSOCSTR_COMMAND) || ask(ASSOCSTR_APPID)
}

/// Hands a link to Windows. One per second: a page cannot flood the screen with browser tabs.
fn outside(url: &str) {
    thread_local!(static LAST: Cell<Option<Instant>> = const { Cell::new(None) });
    if LAST.get().is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
        return;
    }
    LAST.set(Some(Instant::now()));
    if rule(url) == Go::Outside {
        if url.to_ascii_lowercase().starts_with("magnet:") && !has_program("magnet") {
            let pt = crate::lang() == dh_core::i18n::Lang::Pt;
            let (a, b) = if pt { ("Falta um programa de torrent", "Este link abre num programa de torrent, e nenhum está instalado. O qBittorrent está em Pós-Formatação.") } else { ("No torrent program", "This link opens in a torrent program, and none is installed. qBittorrent is in Post-Install Hub.") };
            sys::notify(a, b, true);
        }
        sys::open_address(url);
    } else {
        sys::open_url(url); // only http and https
    }
}

/// The window of the app, from its own thread.
pub fn window() -> Option<isize> {
    Main::find().map(|m| m.0)
}
struct Main(isize);
impl Main {
    fn find() -> Option<Self> {
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL {
            // winit has a helper window that also counts as visible, and the real one only shows after the first frame
            let tool = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOOLWINDOW.0 != 0;
            let main = !tool && unsafe { IsWindowVisible(h).as_bool() && GetWindow(h, GW_OWNER).map_or(true, |o| o.is_invalid()) };
            if main {
                unsafe { *(l.0 as *mut isize) = h.0 as isize };
            }
            (!main).into()
        }
        let mut h = 0isize;
        unsafe { _ = EnumThreadWindows(GetCurrentThreadId(), Some(each), LPARAM(&raw mut h as isize)) };
        (h != 0).then_some(Self(h))
    }
}
impl HasWindowHandle for Main {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let h = Win32WindowHandle::new(self.0.try_into().map_err(|_| HandleError::Unavailable)?);
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(h)) })
    }
}

/// How long a page that was left keeps its browser: who comes back soon finds it as it was, and after that it uses no memory.
pub const REST: Duration = Duration::from_secs(300);
type End = Box<dyn FnMut() -> bool>;
thread_local! {
    static RESTING: RefCell<Vec<(Instant, End)>> = const { RefCell::new(Vec::new()) };
    static TIMER: Cell<usize> = const { Cell::new(0) };
}
/// Calls `f` on this thread when the time is over, and again later while it answers no. A timer of Windows and not a frame:
/// with DarkHub near the clock nothing is drawn, and that is when the memory matters.
pub fn after_rest(f: impl FnMut() -> bool + 'static) {
    extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
        sweep(Instant::now());
    }
    RESTING.with_borrow_mut(|r| r.push((Instant::now() + REST, Box::new(f))));
    if TIMER.get() == 0 {
        TIMER.set(unsafe { SetTimer(None, 0, 30_000, Some(tick)) });
    }
}
/// `f` runs with nothing borrowed: closing a browser lets Windows deliver other messages.
pub fn sweep(now: Instant) {
    let all = RESTING.take();
    let mut left: Vec<_> = all.into_iter().filter_map(|(due, mut f)| (now < due || !f()).then_some((due, f))).collect();
    RESTING.with_borrow_mut(|r| {
        r.append(&mut left);
        if r.is_empty() && TIMER.get() != 0 {
            _ = unsafe { KillTimer(None, TIMER.replace(0)) };
        }
    });
}

/// It has its place on the screen, and whether it stopped drawing there because nobody sees it (`covered`). Apart from
/// `State`, which the browser itself keeps alive.
#[derive(Default)]
struct Drawing {
    shown: Cell<bool>,
    off: Cell<bool>,
}
#[derive(Default)]
struct State {
    loading: Cell<bool>,
    /// When the text of the page was all there: its pictures may still be coming.
    drawn: Cell<Option<Instant>>,
    failed: RefCell<Option<String>>,
    full: Cell<bool>,
}
pub struct Web {
    pub view: WebView,
    drawing: Rc<Drawing>,
    _ctx: WebContext,
    s: Rc<State>,
    placed: Option<(Rect, Rect, bool)>,
    was_full: bool,
}

impl Web {
    /// `judge` decides about the main page and every frame in it. Blocks for a moment while Windows starts the browser.
    pub fn open(ctx: &egui::Context, profile: &str, judge: impl Fn(&str) -> Go + Clone + 'static, build: impl FnOnce(WebViewBuilder) -> WebViewBuilder) -> Result<Self, String> {
        let main = Main::find().ok_or("no window")?;
        let mut web = WebContext::new(Some(dh_core::settings::data_dir().join("web").join(profile)));
        let (s, frames) = (Rc::new(State::default()), judge.clone());
        s.loading.set(true);
        let windows = judge.clone();
        let b = WebViewBuilder::new_with_web_context(&mut web)
            .with_navigation_handler(move |u| {
                let g = judge(&u);
                if g == Go::Outside {
                    outside(&u);
                }
                g == Go::Stay
            })
            .with_new_window_req_handler(move |u, _| {
                if windows(&u) != Go::Drop {
                    outside(&u);
                }
                NewWindowResponse::Deny
            })
            .with_permission_handler(|_| PermissionResponse::Deny)
            .with_visible(false)
            .with_focused(false)
            .with_background_color((10, 11, 9, 255));
        let view = build(b).build_as_child(&main).map_err(|e| e.to_string())?;
        let hook = || -> windows::core::Result<()> {
            let (core, mut t) = (view.webview(), 0i64);
            let (c, st) = (ctx.clone(), s.clone());
            let done = NavigationCompletedEventHandler::create(Box::new(move |_, a| {
                if let Some(a) = a {
                    let (mut ok, mut why) = (Default::default(), COREWEBVIEW2_WEB_ERROR_STATUS::default());
                    unsafe { (a.IsSuccess(&mut ok)?, a.WebErrorStatus(&mut why)?) };
                    // an answer with an error page is a page; a new address in the middle of the old one is not a failure,
                    // nor is an address that turned out to be a download (aborted: the old page stays)
                    if !ok.as_bool() && ![COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN, COREWEBVIEW2_WEB_ERROR_STATUS_CONNECTION_ABORTED, COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED].contains(&why) {
                        *st.failed.borrow_mut() = Some(reason(why));
                    } else if ok.as_bool() {
                        st.failed.take();
                    }
                    st.loading.set(false);
                    c.request_repaint();
                }
                Ok(())
            }));
            let (c, st) = (ctx.clone(), s.clone());
            let drawn = DOMContentLoadedEventHandler::create(Box::new(move |_, _| {
                st.drawn.set(Some(Instant::now()));
                c.request_repaint();
                Ok(())
            }));
            let (c, st) = (ctx.clone(), s.clone());
            let full = ContainsFullScreenElementChangedEventHandler::create(Box::new(move |v, _| {
                let mut on = Default::default();
                if let Some(v) = v {
                    unsafe { v.ContainsFullScreenElement(&mut on)? };
                }
                st.full.set(on.as_bool());
                c.request_repaint();
                Ok(())
            }));
            let frame = NavigationStartingEventHandler::create(Box::new(move |_, a| {
                if let Some(a) = a {
                    let mut u = PWSTR::null();
                    unsafe { a.Uri(&mut u)? };
                    let u = webview2_com::take_pwstr(u);
                    let g = frames(&u);
                    if g == Go::Outside {
                        outside(&u);
                    }
                    if g != Go::Stay {
                        unsafe { a.SetCancel(true)? };
                    }
                }
                Ok(())
            }));
            unsafe {
                core.add_NavigationCompleted(&done, &mut t)?;
                core.cast::<ICoreWebView2_2>()?.add_DOMContentLoaded(&drawn, &mut t)?;
                core.add_ContainsFullScreenElementChanged(&full, &mut t)?;
                core.add_FrameNavigationStarting(&frame, &mut t)?;
                // without this, WebView2 asks by itself whether to open the program of an unknown scheme
                core.cast::<ICoreWebView2_18>()?.add_LaunchingExternalUriScheme(
                    &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, a| if let Some(a) = a { a.SetCancel(true) } else { Ok(()) })),
                    &mut t,
                )
            }
        };
        hook().map_err(|e| e.message())?;
        let drawing = Rc::default();
        OPEN.with_borrow_mut(|o| o.push((Rc::downgrade(&drawing), view.controller())));
        Ok(Self { view, drawing, _ctx: web, s, placed: None, was_full: false })
    }

    pub fn loading(&self) -> bool {
        self.s.loading.get()
    }
    /// It has something to look at, also when it is not all there. A page that a script draws needs a moment after its text.
    pub fn drawn(&self) -> bool {
        self.s.drawn.get().is_some_and(|t| t.elapsed() > Duration::from_millis(900))
    }
    pub fn failed(&self) -> Option<String> {
        self.s.failed.borrow().clone()
    }
    pub fn load(&self, url: &str) {
        self.s.failed.take();
        self.s.drawn.set(None);
        self.s.loading.set(true);
        _ = self.view.load_url(url);
    }
    /// Off the screen and quiet, but alive: a download goes on.
    pub fn hide(&mut self) {
        self.placed = None;
        _ = self.view.evaluate_script("document.querySelectorAll('video,audio').forEach(m=>m.pause())");
        self.mute(true);
        self.drawing.shown.set(false);
        _ = self.view.set_visible(false);
        if std::mem::take(&mut self.was_full) {
            self.s.full.set(false);
        }
    }
    fn mute(&self, on: bool) {
        if let Ok(w) = self.view.webview().cast::<ICoreWebView2_8>() {
            _ = unsafe { w.SetIsMuted(on) };
        }
    }
    pub fn reload(&self) {
        self.s.failed.take();
        self.s.drawn.set(None);
        self.s.loading.set(true);
        _ = self.view.reload(); // a browser that died shows as a failed page
    }

    /// Follows the place the screen gives it. A native window is always on top of what egui draws, so it leaves while a
    /// question or menu is open.
    pub fn place(&mut self, ctx: &egui::Context, at: Rect) {
        self.place_in(ctx, at, at);
    }
    /// Shows only the part inside `view`: a card that scrolls must not cover what is around the list.
    pub fn place_in(&mut self, ctx: &egui::Context, at: Rect, view: Rect) {
        // the page keeps the keyboard until told otherwise, and typing in the search box would go to it
        if ctx.input(|i| i.pointer.any_pressed()) {
            _ = self.view.focus_parent();
        }
        let full = self.s.full.get();
        if full != self.was_full {
            self.was_full = full;
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(full));
        }
        let (at, view) = if full { (ctx.viewport_rect(), ctx.viewport_rect()) } else { (at, at.intersect(view)) };
        if self.placed.is_none() {
            self.mute(false);
        }
        let covered = ctx.any_popup_open() || ctx.memory(|m| m.top_modal_layer().is_some());
        let show = !covered && self.s.failed.borrow().is_none() && view.width() > 8.0 && view.height() > 8.0;
        let px = at * ctx.pixels_per_point();
        let part = (view * ctx.pixels_per_point()).translate(-px.min.to_vec2());
        if self.placed == Some((px, part, show)) {
            return;
        }
        self.placed = Some((px, part, show));
        if show {
            use wry::dpi::{PhysicalPosition, PhysicalSize};
            _ = self.view.set_bounds(wry::Rect { position: PhysicalPosition::new(px.left() as i32, px.top() as i32).into(), size: PhysicalSize::new(px.width() as u32, px.height() as u32).into() });
        }
        if show {
            let mut h = HWND::default();
            unsafe {
                if self.view.controller().ParentWindow(&mut h).is_ok() {
                    // Windows owns the region from here on
                    let r = CreateRectRgn(part.left() as i32, part.top() as i32, part.right().ceil() as i32, part.bottom().ceil() as i32);
                    SetWindowRgn(h, Some(r), true);
                }
            }
        }
        self.drawing.shown.set(show);
        _ = self.view.set_visible(show);
    }
}

thread_local!(static OPEN: RefCell<Vec<(Weak<Drawing>, ICoreWebView2Controller)>> = const { RefCell::new(Vec::new()) });
/// Said by the app again and again: DarkHub is minimised or another window covers it, or it is back. A browser does not know
/// and would go on drawing. One that plays goes on as it is: somebody may be listening.
pub fn covered(on: bool) {
    // nothing stays borrowed while a browser answers
    let all: Vec<_> = OPEN.with_borrow_mut(|o| {
        o.retain(|w| w.0.strong_count() > 0);
        o.iter().filter_map(|w| Some((w.0.upgrade()?, w.1.clone()))).collect()
    });
    for (s, c) in all {
        let playing = || {
            let mut p = windows::core::BOOL(1);
            unsafe { c.CoreWebView2().and_then(|w| w.cast::<ICoreWebView2_8>()).and_then(|w| w.IsDocumentPlayingAudio(&mut p)) }.is_err() || p.as_bool()
        };
        if let Some(draw) = draws(on, s.shown.get(), s.off.get(), playing) {
            s.off.set(on);
            _ = unsafe { c.SetIsVisible(draw) };
        }
    }
}
/// What to tell a browser, if there is something new to tell.
fn draws(covered: bool, shown: bool, off: bool, playing: impl FnOnce() -> bool) -> Option<bool> {
    match (covered, off) {
        (true, false) => (shown && !playing()).then_some(false),
        (false, true) => Some(shown),
        _ => None,
    }
}

fn reason(e: COREWEBVIEW2_WEB_ERROR_STATUS) -> String {
    match e {
        COREWEBVIEW2_WEB_ERROR_STATUS_HOST_NAME_NOT_RESOLVED => "DNS".into(),
        COREWEBVIEW2_WEB_ERROR_STATUS_TIMEOUT => "timeout".into(),
        COREWEBVIEW2_WEB_ERROR_STATUS_CANNOT_CONNECT | COREWEBVIEW2_WEB_ERROR_STATUS_SERVER_UNREACHABLE | COREWEBVIEW2_WEB_ERROR_STATUS_DISCONNECTED => "offline".into(),
        COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_COMMON_NAME_IS_INCORRECT | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_EXPIRED | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_REVOKED | COREWEBVIEW2_WEB_ERROR_STATUS_CERTIFICATE_IS_INVALID => "TLS".into(),
        e => format!("WebView2 {}", e.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Not before its time, again while it says no, and never twice after a yes.
    #[test]
    fn resting() {
        let (calls, ready) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
        let (c, r) = (calls.clone(), ready.clone());
        after_rest(move || {
            c.set(c.get() + 1);
            r.get()
        });
        let (now, late) = (Instant::now(), Instant::now() + REST + Duration::from_secs(1));
        sweep(now);
        assert_eq!(calls.get(), 0);
        sweep(late);
        assert_eq!((calls.get(), TIMER.get() != 0), (1, true), "a download still needs it");
        ready.set(true);
        sweep(late);
        sweep(late);
        assert_eq!((calls.get(), TIMER.get()), (2, 0));
    }
    #[test]
    fn covered_sites_stop_drawing_and_come_back() {
        assert_eq!(draws(true, true, false, || false), Some(false));
        assert_eq!(draws(true, true, false, || true), None, "what plays goes on");
        assert_eq!(draws(true, false, false, || unreachable!()), None, "not on the screen");
        assert_eq!(draws(true, true, true, || unreachable!()), None, "said once");
        assert_eq!((draws(false, true, true, || false), draws(false, false, true, || false)), (Some(true), Some(false)));
        assert_eq!(draws(false, true, false, || false), None);
    }
    #[test]
    fn programs_of_links() {
        assert!(has_program("https") && !has_program("darkhub-no-such-link"));
    }
    #[test]
    fn schemes() {
        for u in ["https://a.b/", "HTTP://x", "about:blank", "blob:https://a/1", "data:text/html,x"] {
            assert_eq!(rule(u), Go::Stay, "{u}");
        }
        assert_eq!((rule("magnet:?xt=urn:btih:0"), rule("MS-Settings:display")), (Go::Outside, Go::Outside));
        for u in ["file:///c:/windows", "ms-msdt:/id", "javascript:alert(1)", "steam://run/1", r"\\server\share", ""] {
            assert_eq!(rule(u), Go::Drop, "{u}");
        }
    }
}
