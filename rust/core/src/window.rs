//! Where the window of DarkHub is. The installer opens in the same place, so that the program takes over from it unnoticed.
use eframe::egui;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, IsZoomed, SW_HIDE, SW_SHOWMINIMIZED, SetWindowPlacement, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED};

pub const SIZE: [f32; 2] = [1366.0, 820.0];
/// Read by the patched eframe (patches/eframe): draws through libEGL.dll (ANGLE), which uses Direct3D, where Windows has no
/// OpenGL 2 (no graphics driver, virtual machine).
pub const SOFTWARE: &str = "DARKHUB_EGL";

/// `DarkHub.exe --at left,top,right,bottom`: from the installer.
pub const AT: &str = "--at";
pub fn parse(at: &str) -> Option<[i32; 4]> {
    at.split(',').map(|n| n.parse().ok()).collect::<Option<Vec<i32>>>()?.try_into().ok()
}

/// Where it is when not maximised, and whether it is.
pub fn place(window: isize) -> Option<([i32; 4], bool)> {
    let h = HWND(window as *mut _);
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe { GetWindowPlacement(h, &mut p) }.ok()?;
    let r = p.rcNormalPosition;
    // a minimised window remembers if it comes back maximised
    let max = unsafe { IsZoomed(h) }.as_bool() || p.showCmd == SW_SHOWMINIMIZED.0 as u32 && p.flags.contains(WPF_RESTORETOMAXIMIZED);
    Some(([r.left, r.top, r.right, r.bottom], max))
}
/// Before it shows. All of it is on a screen: the one it was on may be gone, or be smaller now.
pub fn put(window: isize, [left, top, right, bottom]: [i32; 4]) -> bool {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect};
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
    // eframe makes the window again smaller than this; a file edited by hand must not give one that cannot be found
    if right.saturating_sub(left) < 400 || bottom.saturating_sub(top) < 300 {
        return false;
    }
    let h = HWND(window as *mut _);
    let mut r = RECT { left, top, right, bottom };
    unsafe {
        let m = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(m, &mut i).as_bool() {
            // a placement counts from the corner of what is free on the screen
            let (all, free) = (i.rcMonitor, i.rcWork);
            r = inside(r, RECT { left: all.left, top: all.top, right: all.left + free.right - free.left, bottom: all.top + free.bottom - free.top });
        }
        // when the window goes to a screen of another scale, winit multiplies its size by the difference
        let (mut x, mut y) = (0, 0);
        if GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y).is_ok() && x > 0 {
            let here = GetDpiForWindow(h) as i32;
            r.right = r.left + (r.right - r.left) * here / x as i32;
            r.bottom = r.top + (r.bottom - r.top) * here / x as i32;
        }
    }
    let p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, showCmd: SW_HIDE.0 as u32, rcNormalPosition: r, ..Default::default() };
    unsafe { SetWindowPlacement(h, &p) }.is_ok() && clear(h)
}

/// Not under a bar at the top or at the left, as the one of the desktop of DarkHub: Windows does not always count from there.
fn clear(h: HWND) -> bool {
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos};
    let (mut r, mut i) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
    unsafe {
        if GetWindowRect(h, &mut r).is_ok() && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut i).as_bool() {
            let to = inside(r, i.rcWork);
            if to != r {
                let _ = SetWindowPos(h, None, to.left, to.top, to.right - to.left, to.bottom - to.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
    }
    true
}

/// The same rectangle, moved and cut to be all on `room`.
fn inside(r: RECT, room: RECT) -> RECT {
    let (w, h) = ((r.right - r.left).min(room.right - room.left), (r.bottom - r.top).min(room.bottom - room.top));
    let (left, top) = (r.left.clamp(room.left, room.right - w), r.top.clamp(room.top, room.bottom - h));
    RECT { left, top, right: left + w, bottom: top + h }
}

/// A window that just opened is white until its first picture arrives: Windows keeps it out of sight until some are ready.
pub fn first_picture(ctx: &egui::Context, window: isize) {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DwmSetWindowAttribute};
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    let away = move |on: i32| unsafe { DwmSetWindowAttribute(HWND(window as *mut _), DWMWA_CLOAK, (&raw const on).cast(), 4) }.is_ok();
    if !away(1) {
        return;
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let mut shown = None;
        // whatever happens to the pictures, the window does not stay lost
        for _ in 0..200 {
            std::thread::sleep(std::time::Duration::from_millis(15));
            let n = ctx.cumulative_frame_nr();
            if shown.is_none() && unsafe { IsWindowVisible(HWND(window as *mut _)) }.as_bool() {
                shown = Some(n);
            }
            if shown.is_some_and(|s| n >= s + 3) {
                break;
            }
            ctx.request_repaint();
        }
        away(0);
    });
}
/// Somebody can see it.
pub fn seen(h: HWND) -> bool {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    let mut away = 0u32;
    unsafe { IsWindowVisible(h).as_bool() && !(DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut away).cast(), 4).is_ok() && away != 0) }
}

/// On a small screen the window starts between the top and the taskbar, which would cover the end of the menu.
pub fn fit(ctx: &egui::Context) {
    use windows::Win32::UI::WindowsAndMessaging::{SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
    let (mut r, want) = (RECT::default(), egui::Vec2::from(SIZE));
    let Some(px) = ctx.native_pixels_per_point().filter(|_| unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut r).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok()) else { return };
    let room = egui::vec2((r.right - r.left) as f32, (r.bottom - r.top) as f32) / px;
    if want.x > room.x || want.y > room.y {
        let size = want.min(room);
        let at = egui::pos2(r.left as f32, r.top as f32) / px + (room - size) / 2.0;
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(at));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_window_comes_back_all_on_a_screen() {
        let r = |left, top, right, bottom| super::RECT { left, top, right, bottom };
        let room = r(0, 0, 1920, 1032);
        for (was, is) in [(r(100, 50, 1100, 750), r(100, 50, 1100, 750)), (r(200, 100, 2249, 1330), room), (r(1500, 900, 2500, 1600), r(920, 332, 1920, 1032)), (r(-500, -90, 500, 610), r(0, 0, 1000, 700))] {
            assert_eq!(super::inside(was, room), is);
        }
    }
}
