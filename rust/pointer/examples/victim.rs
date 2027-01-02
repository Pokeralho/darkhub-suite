//! Stands for a game in the tests of crates/tools: says where Windows tells it the pointer is. No window to be seen.
//! `slow`: a game that draws 5 pictures a second, and reads the pointer once in each, after the messages.
use windows::{
    Win32::{Foundation::POINT, UI::WindowsAndMessaging::*},
    core::w,
};

/// A call of its own each time, like a game does once per picture: in a loop the compiler may keep the address it found the first
/// time, which no change of the import table reaches.
#[inline(never)]
fn pointer() -> POINT {
    let mut p = POINT::default();
    // SAFETY: a local.
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}
/// A hidden window of the class of Unity: its number, then "down x y" and "up x y" as the game would see each.
fn slow() {
    // SAFETY: a class that Windows already has, a hidden window of it, and a local message.
    unsafe {
        let class = WNDCLASSW { lpszClassName: w!("UnityWndClass"), lpfnWndProc: Some(proc), ..Default::default() };
        RegisterClassW(&class);
        let h = CreateWindowExW(WS_EX_TOOLWINDOW, class.lpszClassName, w!("victim"), WS_POPUP, -30_000, -30_000, 100, 100, None, None, None, None).unwrap();
        println!("{}", h.0 as isize);
        for _ in 0..150 {
            let (mut m, mut seen, mut on) = (MSG::default(), vec![], false);
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                match m.message {
                    WM_ACTIVATE => on |= m.wParam.0 == 1,
                    WM_LBUTTONDOWN => seen.push("down"),
                    WM_LBUTTONUP => seen.push("up"),
                    _ => {}
                }
            }
            let p = pointer();
            // Unity takes itself for the window in use only from the next picture on: a press in the same one presses nothing
            if on && seen.contains(&"down") {
                println!("pressed before the game was ready");
            }
            seen.iter().for_each(|s| println!("{s} {} {}", p.x, p.y));
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
}
unsafe extern "system" fn proc(h: windows::Win32::Foundation::HWND, m: u32, w: windows::Win32::Foundation::WPARAM, l: windows::Win32::Foundation::LPARAM) -> windows::Win32::Foundation::LRESULT {
    // SAFETY: what came in.
    unsafe { DefWindowProcW(h, m, w, l) }
}
fn main() {
    if std::env::args().any(|a| a == "slow") {
        return slow();
    }
    for _ in 0..600 {
        let p = pointer();
        println!("{} {}", p.x, p.y);
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
}
