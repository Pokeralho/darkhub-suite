//! Loaded by DarkHub into a game, for the auto clicker: while it clicks, the game is told that the pointer is at the place of the
//! click. The real pointer, the window of the game and everything else on the PC stay as they are.
//! Nothing is hidden: the DLL shows up in the module list of the game like any other. Only the import tables of the game's own
//! modules change, in memory; no file of the game is touched and no code is rewritten.
#![allow(non_snake_case)] // the name of the DLL

mod shared;

use shared::Shared;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering::*};
use windows::Win32::Foundation::{CloseHandle, HINSTANCE, HMODULE, POINT, RECT};
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::*;
use windows::Win32::System::ProcessStatus::K32EnumProcessModules;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows::Win32::System::Threading::{CreateThread, GetCurrentProcess, GetCurrentProcessId, THREAD_CREATION_FLAGS};
use windows::core::{PCWSTR, s, w};

static PAGE: AtomicPtr<Shared> = AtomicPtr::new(null_mut());
/// What Windows has: GetCursorPos, SetCursorPos, ClipCursor.
static REAL: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

/// Where the pointer is said to be, while DarkHub asks for it.
fn told() -> Option<POINT> {
    // SAFETY: mapped once and never unmapped.
    let p = unsafe { PAGE.load(Acquire).as_ref() }?;
    // SAFETY: no arguments.
    (unsafe { GetTickCount64() } < p.until.load(Acquire)).then(|| {
        let v = p.at.load(Acquire);
        POINT { x: v as u32 as i32, y: (v >> 32) as u32 as i32 }
    })
}
/// SAFETY: `F` is the type of the function kept at that place.
unsafe fn real<F: Copy>(n: usize) -> F {
    unsafe { std::mem::transmute_copy(&REAL[n].load(Relaxed)) }
}
unsafe extern "system" fn get_cursor(p: *mut POINT) -> i32 {
    match told() {
        Some(at) if !p.is_null() => {
            unsafe { *p = at };
            1
        }
        _ => unsafe { real::<unsafe extern "system" fn(*mut POINT) -> i32>(0)(p) },
    }
}
// told that it is in use, a game may want the pointer for itself: not while it is the person's
unsafe extern "system" fn set_cursor(x: i32, y: i32) -> i32 {
    if told().is_some() { 1 } else { unsafe { real::<unsafe extern "system" fn(i32, i32) -> i32>(1)(x, y) } }
}
unsafe extern "system" fn clip_cursor(r: *const RECT) -> i32 {
    if told().is_some() && !r.is_null() { 1 } else { unsafe { real::<unsafe extern "system" fn(*const RECT) -> i32>(2)(r) } }
}

fn find() -> bool {
    // SAFETY: names that end in zero.
    unsafe {
        let Ok(user) = GetModuleHandleW(w!("user32.dll")) else { return false };
        for (n, name) in [s!("GetCursorPos"), s!("SetCursorPos"), s!("ClipCursor")].into_iter().enumerate() {
            let Some(f) = GetProcAddress(user, name) else { return false };
            REAL[n].store(f as usize, Relaxed);
        }
    }
    true
}

/// Points every import of the three, in this module, here. True: it had GetCursorPos.
/// SAFETY: `base` is a module loaded in this process.
unsafe fn patch(base: *const u8) -> bool {
    let ours = [get_cursor as *const () as usize, set_cursor as *const () as usize, clip_cursor as *const () as usize];
    let mut found = false;
    unsafe {
        let nt = base.add(base.add(0x3c).cast::<u32>().read_unaligned() as usize);
        // the import address table is directory 12; 24: signature and file header; 112 and 96: where the directories begin
        let entry = nt.add(24 + if cfg!(target_pointer_width = "64") { 112 } else { 96 } + 12 * 8).cast::<[u32; 2]>();
        let [rva, size] = entry.read_unaligned();
        let slots = base.add(rva as usize) as *mut usize;
        for i in 0..size as usize / size_of::<usize>() {
            let slot = slots.add(i);
            let Some(n) = REAL.iter().position(|r| r.load(Relaxed) == *slot) else { continue };
            let mut old = PAGE_PROTECTION_FLAGS(0);
            if VirtualProtect(slot.cast(), size_of::<usize>(), PAGE_READWRITE, &mut old).is_ok() {
                slot.write_volatile(ours[n]);
                let _ = VirtualProtect(slot.cast(), size_of::<usize>(), old, &mut old);
                found |= n == 0;
            }
        }
    }
    found
}

/// The modules of the game: what came from the folder of its program, or from under it.
fn own() -> Vec<HMODULE> {
    let file = |m: Option<HMODULE>| {
        let mut b = [0u16; 1024];
        // SAFETY: a local buffer.
        let n = unsafe { GetModuleFileNameW(m, &mut b) };
        String::from_utf16_lossy(&b[..n as usize]).to_lowercase()
    };
    let exe = file(None);
    let Some(folder) = exe.rfind('\\').map(|i| &exe[..=i]) else { return vec![] };
    let (mut all, mut bytes) = ([HMODULE::default(); 1024], 0);
    // SAFETY: a local array with its size.
    if !unsafe { K32EnumProcessModules(GetCurrentProcess(), all.as_mut_ptr(), size_of_val(&all) as u32, &mut bytes) }.as_bool() {
        return vec![];
    }
    all.into_iter().take((bytes as usize / size_of::<HMODULE>()).min(1024)).filter(|m| file(Some(*m)).starts_with(folder)).collect()
}

unsafe extern "system" fn start(_: *mut c_void) -> u32 {
    // SAFETY: the page is the one DarkHub made before loading this; it stays mapped while the game runs.
    unsafe {
        let name = shared::name(GetCurrentProcessId());
        let Ok(map) = OpenFileMappingW(FILE_MAP_WRITE.0, false, PCWSTR(name.as_ptr())) else { return 0 };
        let view = MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, size_of::<Shared>());
        if view.Value.is_null() || !find() {
            return 0;
        }
        let page = view.Value.cast::<Shared>();
        PAGE.store(page, Release);
        let found = own().into_iter().fold(false, |f, m| patch(m.0 as *const u8) || f);
        (*page).ready.store(if found { 1 } else { 2 }, Release);
    }
    0
}

#[unsafe(no_mangle)]
pub extern "system" fn DllMain(_: HINSTANCE, reason: u32, _: *mut c_void) -> i32 {
    if reason == DLL_PROCESS_ATTACH {
        // the work waits for the loader to be free
        // SAFETY: a function of this module, which is not unloaded.
        if let Ok(h) = unsafe { CreateThread(None, 0, Some(start), None, THREAD_CREATION_FLAGS(0), None) } {
            let _ = unsafe { CloseHandle(h) };
        }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

    #[test]
    fn the_pointer_is_told_only_while_asked() {
        let page: &'static Shared = Box::leak(Box::new(unsafe { std::mem::zeroed() }));
        assert!(find());
        PAGE.store(std::ptr::from_ref(page).cast_mut(), Release);
        // this test program reads the pointer like a game does
        assert!(unsafe { patch(GetModuleHandleW(None).unwrap().0 as *const u8) });
        let read = || {
            let mut p = POINT::default();
            unsafe { GetCursorPos(&mut p) }.unwrap();
            (p.x, p.y)
        };
        page.at.store(u64::from(-30_000i32 as u32) | (u64::from(-20_000i32 as u32) << 32), Release);
        page.until.store(unsafe { GetTickCount64() } + 60_000, Release);
        assert_eq!(read(), (-30_000, -20_000));
        let _ = unsafe { SetCursorPos(0, 0) }; // swallowed: the real pointer is not touched
        page.until.store(0, Release);
        assert_ne!(read(), (-30_000, -20_000));
    }
}
