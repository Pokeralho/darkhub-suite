//! `desk-proof <proof> [arguments]`: see `main`. With `out=<file>` at the end it writes there. Each one says what it saw, line by line, and ends by itself.
#![windows_subsystem = "windows"] // no black window over what is being looked at
mod bar;
mod dock;
mod pipe;
mod wall;
mod win;

use std::io::Write;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// A line now, even when a file is listening: the program may be killed in the middle on purpose.
#[macro_export]
macro_rules! say { ($($t:tt)*) => {{ println!($($t)*); let _ = std::io::Write::flush(&mut std::io::stdout()); }} }

pub fn class_of(h: HWND) -> String {
    let mut b = [0; 128];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}
pub fn find(parent: Option<HWND>, after: Option<HWND>, class: PCWSTR) -> Option<HWND> {
    unsafe { FindWindowExW(parent, after, class, None) }.ok().filter(|h| !h.is_invalid())
}
/// Registers the class and creates a window of it.
pub fn window(class: PCWSTR, ex: WINDOW_EX_STYLE, style: WINDOW_STYLE, [x, y, w, h]: [i32; 4], heard: WNDPROC) -> Result<HWND> {
    unsafe {
        let me = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW { lpfnWndProc: heard, hInstance: me.into(), lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
        CreateWindowExW(ex, class, w!("DarkHub Desk proof"), style, x, y, w, h, None, None, Some(me.into()), None)
    }
}
/// Hears the messages that are waiting. False: the program was asked to end.
pub fn pump() -> bool {
    let mut m = MSG::default();
    while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
        if m.message == WM_QUIT {
            return false;
        }
        unsafe {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    true
}
/// Processor time of this program so far, in seconds.
pub fn cpu() -> f64 {
    let (mut a, mut b, mut k, mut u) = Default::default();
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut k, &mut u) }.expect("times");
    let s = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
    s(k) + s(u)
}
/// Memory only of this program, in MB.
pub fn memory() -> f64 {
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of_val(&m) as u32;
    let _ = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut m).cast::<PROCESS_MEMORY_COUNTERS>(), size) };
    m.PrivateUsage as f64 / 1048576.0
}
pub fn build() -> String {
    let [a, b, c] = version();
    format!("{a}.{b}.{c}{}", if c < win::OLDEST { " (older than the module takes)" } else { "" })
}
pub fn version() -> [u32; 3] {
    // the version Windows tells everybody is the one of the manifest; this one is of the system itself
    let mut v = windows::Win32::System::SystemInformation::OSVERSIONINFOW { dwOSVersionInfoSize: 276, ..Default::default() };
    windows::core::link!("ntdll.dll" "system" fn RtlGetVersion(v: *mut windows::Win32::System::SystemInformation::OSVERSIONINFOW) -> i32);
    unsafe { RtlGetVersion(&mut v) };
    [v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber]
}

fn main() {
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    if let Some(to) = a.last().and_then(|l| l.strip_prefix("out=")) {
        use std::os::windows::io::IntoRawHandle;
        let f = std::fs::File::create(to).expect("out");
        let _ = unsafe { windows::Win32::System::Console::SetStdHandle(windows::Win32::System::Console::STD_OUTPUT_HANDLE, HANDLE(f.into_raw_handle())) };
        a.pop();
    }
    let arg = |n: usize| a.get(n).map(String::as_str).unwrap_or_default();
    let secs = |n: usize| arg(n).parse().unwrap_or(15.0);
    let r: Result<()> = match arg(0) {
        "wall" => wall::live(secs(1), arg(2)),      // the shader behind the icons; flip | comp
        "cost" => wall::cost(secs(1)),              // what the shader costs, on no screen
        "dock" => dock::run(secs(1)),               // composition: what an animation costs us
        "bar" => bar::run(secs(1), arg(2) == "tray"), // our bar in the place of the one of Windows
        "guard" => bar::guard(arg(1).parse().unwrap_or(0)),
        "restore" => bar::restore(),
        "check" => bar::check(),
        "icon" => bar::icon(secs(1)),               // a program with an icon near the clock
        "clear" => bar::clear(secs(1)),             // the taskbar of Windows transparent, from outside
        "dress" => bar::dress(arg(1)),              // the window of another program, by its title
        "serve" => pipe::serve(secs(1)),
        "ask" => pipe::ask(),
        "ask-low" => pipe::ask_low(),
        _ => {
            say!("wall|cost|dock|bar|guard|restore|check|icon|clear|dress|serve|ask|ask-low");
            Ok(())
        }
    };
    if let Err(e) = r {
        say!("FAILED {} : {e}", arg(0));
        let _ = std::io::stdout().flush();
        std::process::exit(1);
    }
}
