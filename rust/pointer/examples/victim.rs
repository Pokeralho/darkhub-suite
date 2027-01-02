//! Stands for a game in the test of crates/tools: says where Windows tells it the pointer is. No window.
use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};

/// A call of its own each time, like a game does once per picture: in a loop the compiler may keep the address it found the first
/// time, which no change of the import table reaches.
#[inline(never)]
fn pointer() -> POINT {
    let mut p = POINT::default();
    // SAFETY: a local.
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}
fn main() {
    for _ in 0..600 {
        let p = pointer();
        println!("{} {}", p.x, p.y);
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
}
