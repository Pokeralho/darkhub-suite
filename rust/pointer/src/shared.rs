// The page of memory between DarkHub and the component it loads into a game. Compiled into both (crates/tools/src/background.rs).
use std::sync::atomic::{AtomicU32, AtomicU64};

#[repr(C)]
pub struct Shared {
    /// 1: the component is in place. 2: it found nothing to answer for in this program.
    pub ready: AtomicU32,
    /// Where the game is told the pointer is, on the screen: x in the low half, y in the high one.
    pub at: AtomicU64,
    /// Until when (`GetTickCount64`). Past it the game sees the real pointer again, also if DarkHub ended in the middle.
    pub until: AtomicU64,
}
/// The 1 changes with the layout.
pub fn name(pid: u32) -> Vec<u16> {
    format!("Local\\DarkHubPointer1-{pid}\0").encode_utf16().collect()
}
