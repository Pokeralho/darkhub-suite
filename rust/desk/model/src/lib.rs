//! What a theme is, what the person chose and what the desktop does with both. Used by the engine (`DarkHubDesk.exe`) and
//! by the page of DarkHub, so nothing here touches Windows. The plan is in docs/plans/desk-rust.md.
pub mod colour;
pub mod custom;
pub mod edit;
pub mod files;
pub mod games;
pub mod motion;
pub mod options;
pub mod place;
pub mod rules;
pub mod sections;
pub mod shell;
pub mod theme;

/// The oldest Windows the module takes: 20H1. Everything it imports exists since 1809.
pub const OLDEST: u32 = 19041;
/// The first build of Windows 11.
pub const ELEVEN: u32 = 22000;
