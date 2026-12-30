//! Files on their way from one window to another: resting on a program of the dock, or on one of its windows, brings it to
//! the front, and there they are let go. The dock itself takes nothing.
use super::{Act, Shell, apps, with};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{CLSID_DragDropHelper, IDropTargetHelper};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::*;

/// Long enough for one that only passes by.
const REST: Duration = Duration::from_millis(500);
/// What is under the files, since when, and whether it already came.
#[derive(Default)]
pub struct Carry(Option<(isize, Instant, bool)>);

#[implement(IDropTarget)]
struct Target(HWND, Option<IDropTargetHelper>);
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            *e = DROPEFFECT_NONE;
            if let Some(h) = &self.1 {
                let _ = h.DragEnter(self.0, d.as_ref(), &POINT { x: p.x, y: p.y }, DROPEFFECT_NONE);
            }
        }
        with(|s| _ = s.carry(self.0, p));
        Ok(())
    }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, p: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            *e = DROPEFFECT_NONE;
            if let Some(h) = &self.1 {
                let _ = h.DragOver(&POINT { x: p.x, y: p.y }, DROPEFFECT_NONE);
            }
        }
        // showing a window calls it: ours are free by then
        let mut come = None;
        with(|s| come = s.carry(self.0, p));
        if let Some(w) = come {
            apps::show(w);
            if unsafe { GetForegroundWindow() }.0 as isize != w {
                apps::nudge();
                apps::show(w);
            }
            with(Shell::close_pop);
        }
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        if let Some(h) = &self.1 {
            let _ = unsafe { h.DragLeave() };
        }
        with(|s| {
            s.carry = Carry::default();
            s.gone(self.0);
        });
        Ok(())
    }
    fn Drop(&self, _: Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, e: *mut DROPEFFECT) -> Result<()> {
        unsafe { *e = DROPEFFECT_NONE };
        self.DragLeave()
    }
}
/// From now on it hears about the files that go over it. Its thread began with `OleInitialize`.
pub fn hear(h: HWND) {
    unsafe {
        let help = CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_ALL).ok();
        let _ = RegisterDragDrop(h, &IDropTarget::from(Target(h, help)));
    }
}
impl Shell {
    /// The mouse does not tell where it is while it carries something. The window to bring to the front.
    fn carry(&mut self, h: HWND, p: &POINTL) -> Option<isize> {
        let mut at = POINT { x: p.x, y: p.y };
        let _ = unsafe { ScreenToClient(h, &mut at) };
        let n = self.at(h)?;
        self.panes[n].over = true;
        self.point(h, [at.x, at.y]);
        let n = self.at(h)?;
        let one = self.panes[n].hot.and_then(|i| self.panes[n].hits.get(i)).and_then(|hit| match &hit.act {
            Act::Window(w) => Some(*w),
            // with more than one the small pictures open, and one of them is chosen
            Act::App(a) => self.view.tile(a).filter(|t| t.open.len() == 1).map(|t| t.open[0].0),
            _ => None,
        });
        if one.is_some() {
            self.rest = None; // no small picture of what is about to come
        }
        self.carry.rest(one, Instant::now())
    }
}
impl Carry {
    fn rest(&mut self, one: Option<isize>, now: Instant) -> Option<isize> {
        match (&mut self.0, one) {
            (Some((w, since, came)), Some(one)) if *w == one => (!*came && now - *since >= REST).then(|| {
                *came = true;
                one
            }),
            (was, one) => {
                *was = one.map(|w| (w, now, false));
                None
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_window_comes_once_and_only_after_a_rest() {
        let (mut c, t) = (Carry::default(), Instant::now());
        let at = |ms| t + Duration::from_millis(ms);
        assert_eq!([(Some(1), 0), (Some(1), 400), (Some(2), 450), (Some(2), 900), (Some(2), 960), (Some(2), 2000), (None, 2100), (Some(2), 2200), (Some(2), 2800)].map(|(w, ms)| c.rest(w, at(ms))), [None, None, None, None, Some(2), None, None, None, Some(2)]);
    }
}
