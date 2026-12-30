//! What each Windows has, on paper: pure rules, so that Windows 10 can be checked without one.
//! The numbers are the ones of the documentation of Microsoft (section 11 of docs/plans/desk-rust.md).

/// The oldest one the module takes: 20H1. Everything it imports exists since 1809.
pub const OLDEST: u32 = 19041;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dress {
    /// Documented since 22000; Windows 10 has taken the same number since 20H1, without saying so.
    DarkTitle,
    Corners,
    Border,
    TitleColour,
    Backdrop,
}
impl Dress {
    pub fn since(self) -> u32 {
        match self {
            Self::DarkTitle => OLDEST,
            Self::Corners | Self::Border | Self::TitleColour => 22000,
            Self::Backdrop => 22621,
        }
    }
}

/// How the windows of the desktop are, after asking for the place behind the icons.
#[derive(Clone, Copy, Debug, Default)]
pub struct Shape {
    pub raised: bool,
    pub icons_in_desk: bool,
    pub worker_after_icons: bool,
}
#[derive(Debug, PartialEq)]
pub enum Behind {
    /// Windows 11 24H2 and later: a layered window among the ones of the desktop, right under the icons.
    UnderIcons,
    /// Windows 10 and the first ones of 11: a plain window inside the WorkerW after the icons.
    InWorker,
    /// Not known: only the still picture, with the official function.
    Still,
}
/// By the shape and never by the number of the version: an update changes the first without a new second.
pub fn behind(s: Shape) -> Behind {
    match s {
        Shape { raised: true, icons_in_desk: true, .. } => Behind::UnderIcons,
        Shape { raised: false, worker_after_icons: true, .. } => Behind::InWorker,
        _ => Behind::Still,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_10_gets_only_the_dark_title() {
        let all = [Dress::DarkTitle, Dress::Corners, Dress::Border, Dress::TitleColour, Dress::Backdrop];
        let has = |build| all.iter().filter(|d| build >= d.since()).count();
        assert_eq!([19041, 19044, 19045, 22000, 22621, 26300].map(has), [1, 1, 1, 4, 5, 5]);
    }
    #[test]
    fn the_place_comes_from_the_shape() {
        let s = |raised, icons_in_desk, worker_after_icons| behind(Shape { raised, icons_in_desk, worker_after_icons });
        assert_eq!(s(false, false, true), Behind::InWorker); // 10 and 11 until 23H2
        assert_eq!(s(true, true, false), Behind::UnderIcons); // 11 since 24H2
        assert_eq!(s(false, true, false), Behind::Still); // the desktop did not open the place
        assert_eq!(s(true, false, false), Behind::Still);
        assert_eq!(s(false, false, false), Behind::Still); // another shell
    }
}
