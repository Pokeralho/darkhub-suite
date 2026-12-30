//! The icons near the clock. Programs send them to the first window called `Shell_TrayWnd`: ours stands in front of the one
//! of Windows, listens, and passes everything on, so that Windows has them all when we are not there any more.
use super::apps;
use crate::{taskbar, win};
use std::cell::RefCell;
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

#[derive(Clone, Debug, Default)]
pub struct Icon {
    pub owner: isize,
    pub id: u32,
    guid: [u8; 16],
    message: u32,
    version: u32,
    pub hidden: bool,
    pub tip: String,
    pub px: Option<(Vec<u8>, [u32; 2])>,
    /// Another picture is another number.
    pub stamp: u32,
}
pub type Icons = Arc<Mutex<Vec<Icon>>>;
struct Host {
    icons: Icons,
    told: Box<dyn Fn()>,
    stamp: u32,
}
thread_local!(static HOST: RefCell<Option<Host>> = const { RefCell::new(None) });

/// What `Shell_NotifyIcon` sends, the same for programs of 32 and of 64 bits.
#[derive(Debug, Default, PartialEq)]
struct Sent {
    what: u32,
    owner: u32,
    id: u32,
    flags: u32,
    message: u32,
    icon: u32,
    tip: String,
    state: u32,
    mask: u32,
    version: u32,
    guid: [u8; 16],
}
fn read(b: &[u8]) -> Option<Sent> {
    let at = |n: usize| Some(u32::from_le_bytes(b.get(n..n + 4)?.try_into().ok()?));
    if at(0)? != 0x3475_3423 {
        return None;
    }
    let tip: Vec<u16> = b.get(32..288)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    Some(Sent {
        what: at(4)?, owner: at(12)?, id: at(16)?, flags: at(20)?, message: at(24)?, icon: at(28)?, tip: String::from_utf16_lossy(&tip),
        // programs made for older Windows send less
        state: at(288).unwrap_or(0), mask: at(292).unwrap_or(0), version: at(808).unwrap_or(0), guid: b.get(944..960).and_then(|g| g.try_into().ok()).unwrap_or_default(),
    })
}
fn change(l: &mut Vec<Icon>, s: Sent, stamp: &mut u32, picture: impl Fn(u32) -> Option<(Vec<u8>, [u32; 2])>) {
    let named = s.flags & NIF_GUID.0 != 0;
    let n = l.iter().position(|i| if named { i.guid == s.guid } else { (i.owner, i.id) == (s.owner as i32 as isize, s.id) });
    let n = match (NOTIFY_ICON_MESSAGE(s.what), n) {
        (NIM_DELETE, Some(n)) => {
            l.remove(n);
            return;
        }
        (NIM_SETVERSION, Some(n)) => {
            l[n].version = s.version;
            return;
        }
        (NIM_ADD | NIM_MODIFY, Some(n)) => n,
        (NIM_ADD, None) => {
            l.push(Icon { owner: s.owner as i32 as isize, id: s.id, guid: if named { s.guid } else { [0; 16] }, ..Default::default() });
            l.len() - 1
        }
        _ => return,
    };
    let i = &mut l[n];
    if s.flags & NIF_MESSAGE.0 != 0 {
        i.message = s.message;
    }
    if s.flags & NIF_TIP.0 != 0 {
        i.tip = s.tip;
    }
    if s.flags & NIF_STATE.0 != 0 && s.mask & NIS_HIDDEN.0 != 0 {
        i.hidden = s.state & NIS_HIDDEN.0 != 0;
    }
    if s.flags & NIF_ICON.0 != 0 {
        i.px = picture(s.icon);
        *stamp += 1;
        i.stamp = *stamp;
    }
}
unsafe extern "system" fn heard(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let pass = || {
        let mut r = 0;
        if let Some(t) = taskbar::theirs().first() {
            unsafe { SendMessageTimeoutW(*t, m, w, l, SMTO_ABORTIFHUNG, 3000, Some(&mut r)) };
        }
        LRESULT(r as isize)
    };
    match m {
        WM_COPYDATA => {
            let sent = unsafe {
                let c = &*(l.0 as *const COPYDATASTRUCT);
                (c.dwData == 1 && !c.lpData.is_null()).then(|| read(std::slice::from_raw_parts(c.lpData.cast::<u8>(), c.cbData as usize))).flatten()
            };
            // Windows hears it first: its answer is the one that the program gets
            let r = pass();
            if let Some(s) = sent && (r.0 != 0 || s.what == NIM_DELETE.0) {
                HOST.with(|x| {
                    if let Ok(mut x) = x.try_borrow_mut() && let Some(x) = x.as_mut() {
                        if let Ok(mut l) = x.icons.lock() {
                            change(&mut l, s, &mut x.stamp, |i| apps::icon(HICON(i as i32 as isize as *mut _)));
                        }
                        (x.told)();
                    }
                });
            }
            r
        }
        WM_TIMER => {
            // who looks for the taskbar gets the first one from the top: nothing to do while that is this one
            if win::find(None, None, w!("Shell_TrayWnd")) == Some(h) {
                return LRESULT(0);
            }
            let Ok(_free) = taskbar::ASKING.try_lock() else { return LRESULT(0) };
            let _ = unsafe { SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING) };
            LRESULT(0)
        }
        _ if m >= WM_USER => pass(),
        _ => unsafe { DefWindowProcW(h, m, w, l) },
    }
}
/// Listens on a thread of its own: the ones who send wait for the answer.
pub fn listen(told: impl Fn() + Send + 'static) -> Icons {
    let icons = Icons::default();
    let mine = icons.clone();
    std::thread::spawn(move || unsafe {
        let Ok(h) = win::window(w!("Shell_TrayWnd"), WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP, [0; 4], Some(heard)) else { return };
        taskbar::EAR.store(h.0 as isize, std::sync::atomic::Ordering::Relaxed);
        HOST.set(Some(Host { icons: mine, told: Box::new(told), stamp: 0 }));
        let _ = ChangeWindowMessageFilterEx(h, WM_COPYDATA, MSGFLT_ALLOW, None);
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        SetTimer(Some(h), 1, 700, None);
        // once for each start: every program puts its icon again
        let _ = SendNotifyMessageW(HWND_BROADCAST, RegisterWindowMessageW(w!("TaskbarCreated")), WPARAM(0), LPARAM(0));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
    icons
}
#[derive(Clone, Copy, PartialEq)]
pub enum Click {
    Left,
    /// The second of two.
    Twice,
    Right,
}
/// A click on it, told to its program as Windows would. `[x, y]`: where on the screen.
pub fn click(i: &Icon, how: Click, [x, y]: [i32; 2]) {
    let h = HWND(i.owner as _);
    let word = |a: i32, b: i32| ((b as u32 & 0xFFFF) << 16 | a as u32 & 0xFFFF) as usize;
    let tell = |m: u32| {
        let (w, l) = if i.version >= 4 { (word(x, y), word(m as i32, i.id as i32) as isize) } else { (i.id as usize, m as isize) };
        let _ = unsafe { PostMessageW(Some(h), i.message, WPARAM(w), LPARAM(l)) };
    };
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid); // or its menu would not close by itself
    }
    if how == Click::Right {
        tell(WM_RBUTTONDOWN);
        tell(WM_RBUTTONUP);
        if i.version >= 3 {
            tell(WM_CONTEXTMENU);
        }
    } else {
        tell(if how == Click::Twice { WM_LBUTTONDBLCLK } else { WM_LBUTTONDOWN });
        tell(WM_LBUTTONUP);
        if i.version >= 3 {
            tell(NIN_SELECT);
        }
    }
}
/// The ones of programs that ended without taking them away.
pub fn tidy(l: &Icons) -> bool {
    let Ok(mut l) = l.lock() else { return false };
    let n = l.len();
    l.retain(|i| unsafe { IsWindow(Some(HWND(i.owner as _))) }.as_bool());
    n != l.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn icons_come_change_and_go() {
        let make = |what: u32, flags: u32, tip: &str| {
            let mut b = vec![0u8; 968];
            for (n, v) in [(0, 0x3475_3423), (4, what), (12, 77), (16, 3), (20, flags), (24, 1500), (28, 9), (808, 4)] {
                b[n..n + 4].copy_from_slice(&u32::to_le_bytes(v));
            }
            for (n, c) in tip.encode_utf16().enumerate() {
                b[32 + n * 2..34 + n * 2].copy_from_slice(&c.to_le_bytes());
            }
            b
        };
        let (mut l, mut stamp) = (vec![], 0);
        let mut go = |b: Vec<u8>| {
            change(&mut l, read(&b).unwrap(), &mut stamp, |_| Some((vec![0; 4], [1, 1])));
            l.iter().map(|i: &Icon| (i.tip.clone(), i.version, i.stamp)).collect::<Vec<_>>()
        };
        let all = NIF_ICON.0 | NIF_TIP.0 | NIF_MESSAGE.0;
        assert_eq!(go(make(NIM_ADD.0, all, "Ação")), [("Ação".into(), 0, 1)]);
        go(make(NIM_SETVERSION.0, 0, ""));
        assert_eq!(go(make(NIM_MODIFY.0, NIF_TIP.0, "b")), [("b".into(), 4, 1)]);
        assert!(go(make(NIM_DELETE.0, 0, "")).is_empty() && go(make(NIM_MODIFY.0, all, "x")).is_empty());
        assert!(read(&[0; 968]).is_none() && read(&[1; 5]).is_none());
    }
}
