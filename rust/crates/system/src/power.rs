//! Power plans, by their fixed ids (the names are translated, and some are hidden).
use windows::Win32::Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree};
use windows::Win32::System::Power::{PowerDeleteScheme, PowerDuplicateScheme, PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName, PowerSetActiveScheme, ACCESS_SCHEME};
use windows::core::GUID;

pub const ULTIMATE: GUID = GUID::from_u128(0xe9a42b02_d5df_448d_aa00_03f14749eb61);
pub const HIGH: GUID = GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);
pub const BALANCED: GUID = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);

fn id(g: &GUID) -> String {
    format!("{:032x}", g.to_u128())
}

pub fn active() -> Option<GUID> {
    unsafe {
        let mut p = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut p) != ERROR_SUCCESS || p.is_null() {
            return None;
        }
        let g = *p;
        LocalFree(Some(HLOCAL(p.cast())));
        Some(g)
    }
}

pub fn plans() -> Vec<GUID> {
    let mut l = vec![];
    for i in 0.. {
        let mut b = [0u8; 16];
        let mut n = 16;
        if unsafe { PowerEnumerate(None, None, None, ACCESS_SCHEME, i, Some(b.as_mut_ptr()), &mut n) } != ERROR_SUCCESS {
            break;
        }
        l.push(unsafe { std::ptr::read_unaligned(b.as_ptr().cast::<GUID>()) });
    }
    l
}

pub fn name(g: &GUID) -> Option<String> {
    let mut b = [0u8; 1024];
    let mut n = b.len() as u32;
    let r = unsafe { PowerReadFriendlyName(None, Some(g), None, None, Some(b.as_mut_ptr()), &mut n) };
    if r != ERROR_SUCCESS {
        return None;
    }
    let u: Vec<u16> = b[..n as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    Some(String::from_utf16_lossy(&u))
}

fn saved(name: &str) -> Option<GUID> {
    u128::from_str_radix(&dh_core::settings::load::<String>(name), 16).ok().map(GUID::from_u128)
}

/// The plan that was active before DarkHub changed it.
pub fn previous() -> Option<GUID> {
    saved("power-previous")
}

fn activate(g: &GUID) -> Result<(), String> {
    let r = unsafe { PowerSetActiveScheme(None, Some(g)) };
    if r != ERROR_SUCCESS {
        return Err(windows::core::Error::from(r.to_hresult()).message());
    }
    if active() == Some(*g) { Ok(()) } else { Err("the active plan did not change".into()) }
}

fn copy(g: &GUID, wanted: Option<GUID>) -> Option<GUID> {
    unsafe {
        let mut out = wanted.unwrap_or_default();
        let mut p = if wanted.is_some() { &raw mut out } else { std::ptr::null_mut() };
        let r = PowerDuplicateScheme(None, g, &mut p);
        if r != ERROR_SUCCESS || p.is_null() {
            return None;
        }
        let g = *p;
        if wanted.is_none() {
            LocalFree(Some(HLOCAL(p.cast())));
        }
        Some(g)
    }
}

/// Switches the plan, keeping the current one for `restore`.
pub fn set(g: GUID) -> Result<(), String> {
    let now = active().ok_or("no active plan")?;
    let made = saved("power-ultimate");
    if now == g || g == ULTIMATE && Some(now) == made {
        return Ok(());
    }
    // the plan to go back to is the user's, not one of ours chosen a moment ago
    if previous().is_none() || Some(now) != made && ![ULTIMATE, HIGH, BALANCED].contains(&now) {
        dh_core::settings::save("power-previous", &id(&now)).map_err(|e| e.to_string())?;
    }
    if !plans().contains(&g) {
        copy(&g, Some(g));
    }
    let r = activate(&g);
    if r.is_ok() || g != ULTIMATE {
        return r;
    }
    // some PCs only hold a hidden template under this id: a copy is the documented way in
    let c = made.filter(|m| plans().contains(m)).or_else(|| copy(&g, None)).ok_or_else(|| r.unwrap_err())?;
    dh_core::settings::save("power-ultimate", &id(&c)).map_err(|e| e.to_string())?;
    activate(&c)
}

/// The plan of before may have been deleted since: then the usual one of Windows, as in the Optimizer.
fn way_back(was: GUID, there: &[GUID]) -> GUID {
    if there.contains(&was) || !there.contains(&BALANCED) { was } else { BALANCED }
}

pub fn restore() -> Result<(), String> {
    let g = way_back(previous().ok_or("nothing to restore")?, &plans());
    activate(&g)?;
    // the copy made for Ultimate is of no use anymore
    if let Some(m) = saved("power-ultimate").filter(|m| *m != g) {
        let _ = unsafe { PowerDeleteScheme(None, &m) };
        let _ = dh_core::settings::save("power-ultimate", &String::new());
    }
    dh_core::settings::save("power-previous", &String::new()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_plan_that_was_deleted_does_not_hold_the_way_back() {
        let mine = GUID::from_u128(7);
        assert_eq!(way_back(mine, &[BALANCED, HIGH, mine]), mine);
        assert_eq!(way_back(mine, &[HIGH, BALANCED]), BALANCED);
        assert_eq!(way_back(mine, &[HIGH]), mine, "without either one Windows says it");
        assert!(plans().contains(&active().unwrap()), "the list of this PC has the one in use");
    }
    #[test]
    fn reads_the_same_plan_as_powercfg() {
        let mut c = dh_core::proc::hidden("powercfg.exe");
        c.arg("/getactivescheme");
        let out = dh_core::proc::output(c, std::time::Duration::from_secs(20)).unwrap().to_lowercase().replace('-', "");
        let g = active().unwrap();
        assert!(out.contains(&id(&g)), "{out}");
        assert!(name(&g).is_some_and(|n| !n.is_empty()));
    }
}
