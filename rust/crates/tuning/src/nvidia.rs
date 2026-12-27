//! The profiles of the NVIDIA driver, the same ones that its control panel edits (NvAPI DRS). Numbers of functions and
//! settings: the public NVAPI SDK (github.com/NVIDIA/nvapi) and, for the ones it leaves out, NVIDIA Profile Inspector.
use serde::{Deserialize, Serialize};

const FILE: &str = "tuning-nvidia";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Knob {
    Power,
    Latency,
    Rebar,
    Threads,
    Texture,
    Cache,
}
pub const KNOBS: [Knob; 6] = [Knob::Power, Knob::Latency, Knob::Rebar, Knob::Threads, Knob::Texture, Knob::Cache];
/// A choice is a value for each number of the setting. The first one is what the driver does by itself.
type Values = &'static [u32];
impl Knob {
    /// Numbers of the driver, and what each choice puts in them, in the order of the page.
    pub fn table(self) -> (&'static [u32], &'static [Values]) {
        match self {
            // PREFERRED_PSTATE: optimal power, prefer maximum, adaptive
            Self::Power => (&[0x1057_EB71], &[&[5], &[1], &[0]]),
            // ultra low latency on, its state in the control panel, frames that the processor may prepare
            Self::Latency => (&[0x1083_5000, 0x0005_F543, 0x007B_A09E], &[&[0, 0, 0], &[0, 1, 1], &[1, 2, 1]]),
            // for each game, from driver 616.56: automatic, on, off
            Self::Rebar => (&[0x000B_FA21], &[&[1], &[2], &[0]]),
            // OGL_THREAD_CONTROL: automatic, on, off
            Self::Threads => (&[0x20C1_221E], &[&[0], &[1], &[2]]),
            // QUALITY_ENHANCEMENTS: quality, high quality, performance, high performance
            Self::Texture => (&[0x00CE_2691], &[&[0], &[0xFFFF_FFF6], &[0xA], &[0x14]]),
            // PS_SHADERDISKCACHE_MAX_SIZE, in MB
            Self::Cache => (&[0x00AC_8497], &[&[0x4000], &[0x2800], &[0x19000], &[0xFFFF_FFFF]]),
        }
    }
    /// Which choice these values are; `None`: another program made its own mix.
    fn choice(self, v: &[u32]) -> Option<usize> {
        self.table().1.iter().position(|c| *c == v)
    }
    pub fn fits(self, game: bool, driver: u32) -> bool {
        match self {
            Self::Rebar => game && driver >= 616_56,
            Self::Cache => !game,
            _ => true,
        }
    }
}

/// A setting as the driver answers it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Got {
    pub value: u32,
    /// The person, or a program for them, put it in this very profile.
    pub own: bool,
}
pub type Profile = usize;
/// One session with the driver. What is changed counts only after `save`.
pub trait Session {
    fn global(&self) -> Result<Profile, String>;
    /// The profile that the driver uses for this program.
    fn of(&self, exe: &str) -> Result<Option<Profile>, String>;
    fn create(&self, name: &str, exe: &str) -> Result<Profile, String>;
    fn remove(&self, p: Profile) -> Result<(), String>;
    /// `None`: nobody set it, the driver uses its default.
    fn get(&self, p: Profile, id: u32) -> Result<Option<Got>, String>;
    fn set(&self, p: Profile, id: u32, v: u32) -> Result<(), String>;
    /// Back to what the driver brings.
    fn unset(&self, p: Profile, id: u32) -> Result<(), String>;
    /// How many settings it has of its own.
    fn count(&self, p: Profile) -> Result<u32, String>;
    fn save(&self) -> Result<(), String>;
}
pub trait Driver: Send + Sync {
    fn open(&self) -> Result<Box<dyn Session>, String>;
    /// 621.47 is 62147.
    fn version(&self) -> u32;
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// Empty: all games.
    exe: String,
    id: u32,
    /// What the person had there. `None`: nothing.
    was: Option<u32>,
    wrote: u32,
    /// The driver had no profile for this game and DarkHub made one.
    made: bool,
}
impl Kept {
    fn at(&self, exe: &str, ids: &[u32]) -> bool {
        self.exe.eq_ignore_ascii_case(exe) && ids.contains(&self.id)
    }
}

/// How a setting is.
#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub knob: Knob,
    /// Position in the table; `None`: a mix that is none of them.
    pub choice: Option<usize>,
    /// Chosen in this very place, and not the one of all games or of the driver.
    pub own: bool,
    /// DarkHub put it there.
    pub mine: bool,
}

fn place(s: &dyn Session, exe: &str) -> Result<Option<Profile>, String> {
    if exe.is_empty() { s.global().map(Some) } else { s.of(exe) }
}
fn values(s: &dyn Session, exe: &str, k: Knob) -> Result<(Vec<u32>, bool), String> {
    let p = match place(s, exe)? {
        Some(p) => p,
        None => s.global()?,
    };
    let (ids, table) = k.table();
    let (mut l, mut own) = (vec![], false);
    for (id, normal) in ids.iter().zip(table[0]) {
        let g = s.get(p, *id)?;
        own |= g.is_some_and(|g| g.own);
        l.push(g.map_or(*normal, |g| g.value));
    }
    Ok((l, own && (exe.is_empty() || place(s, exe)?.is_some())))
}
/// `exe` empty: all games.
pub fn read(d: &dyn Driver, exe: &str) -> Result<Vec<Now>, String> {
    let (s, kept, version): (_, Vec<Kept>, _) = (d.open()?, dh_core::settings::load(FILE), d.version());
    KNOBS.iter().filter(|k| k.fits(!exe.is_empty(), version)).map(|k| {
        let (v, own) = values(&*s, exe, *k)?;
        Ok(Now { knob: *k, choice: k.choice(&v), own, mine: kept.iter().any(|x| x.at(exe, k.table().0)) })
    }).collect()
}
/// Puts the choice in the driver and reads it back in another session. What was there goes to a file first.
pub fn apply(d: &dyn Driver, exe: &str, name: &str, k: Knob, choice: usize) -> Result<(), String> {
    let (ids, table) = k.table();
    let want = *table.get(choice).ok_or("no such choice")?;
    let s = d.open()?;
    if values(&*s, exe, k)?.0 == want {
        return Ok(());
    }
    let old: Vec<Kept> = dh_core::settings::load(FILE);
    let mut kept = old.clone();
    let (p, new) = match place(&*s, exe)? {
        Some(p) => (p, false),
        // -164, NVAPI_PROFILE_NAME_IN_USE: another game with this name, or this one from the folder where it was before
        None => (s.create(&format!("DarkHub: {name}"), exe).or_else(|e| if e == "NVAPI -164" { s.create(&format!("DarkHub: {name} ({exe})"), exe) } else { Err(e) })?, true),
    };
    let made = new || kept.iter().any(|x| x.made && x.exe.eq_ignore_ascii_case(exe));
    for (id, v) in ids.iter().zip(want) {
        let now = s.get(p, *id)?.filter(|g| g.own).map(|g| g.value);
        match kept.iter_mut().find(|x| x.at(exe, &[*id])) {
            Some(x) if now == Some(x.wrote) => x.wrote = *v,
            // changed by another program since: that is what there is to go back to
            Some(x) => (x.was, x.wrote) = (now, *v),
            None => kept.push(Kept { exe: exe.into(), id: *id, was: now, wrote: *v, made }),
        }
        s.set(p, *id, *v)?;
    }
    dh_core::settings::save(FILE, &kept).map_err(|e| e.to_string())?;
    if let Err(e) = s.save() {
        // the driver has what it had: the old list is the true one
        let _ = dh_core::settings::save(FILE, &old);
        return Err(e);
    }
    drop(s);
    if values(&*d.open()?, exe, k)?.0 == want { Ok(()) } else { Err("the driver did not keep it".into()) }
}
/// Back to what was there before DarkHub: one setting, or (`None`) all of them in this place.
pub fn back(d: &dyn Driver, exe: &str, k: Option<Knob>) -> Result<(), String> {
    let kept: Vec<Kept> = dh_core::settings::load(FILE);
    let (undo, rest): (Vec<Kept>, Vec<Kept>) = kept.into_iter().partition(|x| x.exe.eq_ignore_ascii_case(exe) && k.is_none_or(|k| k.table().0.contains(&x.id)));
    // any program of the person can write that file: only the numbers of this page
    let known = |id: u32| KNOBS.iter().any(|k| k.table().0.contains(&id));
    let s = d.open()?;
    if let Some(p) = place(&*s, exe)? {
        for x in undo.iter().filter(|x| known(x.id)) {
            // changed since by the person or another program: it is theirs
            if s.get(p, x.id)? == Some(Got { value: x.wrote, own: true }) {
                match x.was {
                    Some(v) => s.set(p, x.id, v)?,
                    None => s.unset(p, x.id)?,
                }
            }
        }
        if undo.iter().any(|x| x.made) && !rest.iter().any(|x| x.exe.eq_ignore_ascii_case(exe)) && s.count(p)? == 0 {
            s.remove(p)?;
        }
        s.save()?;
    }
    dh_core::settings::save(FILE, &rest).map_err(|e| e.to_string())
}
/// Places where DarkHub changed something: the programs, "" for all games.
pub fn changed() -> Vec<String> {
    let mut l: Vec<String> = dh_core::settings::load::<Vec<Kept>>(FILE).into_iter().map(|x| x.exe).collect();
    l.sort();
    l.dedup();
    l
}

mod real {
    use super::{Driver, Got, Profile, Session};
    use std::ffi::c_void;
    use windows::Win32::System::LibraryLoader::*;
    use windows::core::{s, w};

    type Text = [u16; 2048];
    #[repr(C)]
    struct Setting {
        version: u32,
        name: Text,
        id: u32,
        /// 0: a number of 32 bits.
        kind: u32,
        /// 0: this profile, 1: the one of all games, 2: the base one, 3: the default.
        place: u32,
        predefined: u32,
        has_predefined: u32,
        first: [u32; 1025],
        value: [u32; 1025],
    }
    #[repr(C)]
    struct App {
        version: u32,
        predefined: u32,
        name: Text,
        friendly: Text,
        launcher: Text,
        beside: Text,
        flags: u32,
    }
    #[repr(C)]
    struct About {
        version: u32,
        name: Text,
        cards: u32,
        predefined: u32,
        apps: u32,
        settings: u32,
    }
    const _: () = assert!(size_of::<Setting>() == 12320 && size_of::<App>() == 16396 && size_of::<About>() == 4116);
    const fn version<T>(n: u32) -> u32 {
        size_of::<T>() as u32 | n << 16
    }
    /// Zeros are valid in all three: numbers and text.
    fn blank<T>() -> Box<T> {
        unsafe { Box::<T>::new_zeroed().assume_init() }
    }
    fn wide(s: &str) -> Text {
        let mut t = [0; 2048];
        for (a, b) in t.iter_mut().take(2047).zip(s.encode_utf16()) {
            *a = b;
        }
        t
    }
    /// The driver writes paths this way.
    fn path(exe: &str) -> Text {
        wide(&exe.to_lowercase().replace('\\', "/"))
    }

    type Fun = unsafe extern "C" fn(usize, usize, usize, usize, usize) -> i32;
    #[derive(Clone, Copy)]
    pub struct Nvapi {
        query: unsafe extern "C" fn(u32) -> *const c_void,
        pub version: u32,
    }
    const INITIALIZE: u32 = 0x0150_e828;
    const DRIVER_VERSION: u32 = 0x2926_aaad;
    const CREATE_SESSION: u32 = 0x0694_d52e;
    const DESTROY_SESSION: u32 = 0xdad9_cff8;
    const LOAD: u32 = 0x375d_bd6b;
    #[cfg(not(test))]
    const SAVE: u32 = 0xfcbc_7e14;
    const GLOBAL: u32 = 0x617b_ff9f;
    const FIND_APP: u32 = 0xeee5_66b2;
    const CREATE_PROFILE: u32 = 0xcc17_6068;
    const DELETE_PROFILE: u32 = 0x1709_3206;
    const PROFILE_INFO: u32 = 0x61cd_6fd6;
    const CREATE_APP: u32 = 0x4347_a9de;
    // the ones that the control panel uses; the public ones, tried after them, say that some settings here do not exist
    const GET: [u32; 2] = [0xea99_498d, 0x73bf_8338];
    const SET: [u32; 2] = [0x8a2c_f5f5, 0x577d_d202];
    const UNSET: [u32; 2] = [0xd20d_29df, 0xe4a2_6362];

    impl Nvapi {
        /// `None`: no NVIDIA card or driver here. The library stays loaded.
        pub fn load() -> Option<Self> {
            static ONE: std::sync::OnceLock<Option<Nvapi>> = std::sync::OnceLock::new();
            *ONE.get_or_init(|| unsafe {
                let lib = LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
                let query = GetProcAddress(lib, s!("nvapi_QueryInterface"))?;
                // the one function that the library exports: it gives the address of the others
                let mut me = Nvapi { query: std::mem::transmute::<unsafe extern "system" fn() -> isize, unsafe extern "C" fn(u32) -> *const c_void>(query), version: 0 };
                me.call(INITIALIZE, [0; 5]).ok()?;
                let (mut n, mut branch) = (0u32, [0u8; 64]);
                me.call(DRIVER_VERSION, [&raw mut n as usize, branch.as_mut_ptr() as usize, 0, 0, 0]).ok()?;
                me.version = n;
                Some(me)
            })
        }
        /// Every function takes up to five handles, numbers or addresses; the ones it does not know it does not read.
        ///
        /// # Safety
        /// The addresses must be of what the function `id` expects.
        unsafe fn call(&self, id: u32, a: [usize; 5]) -> Result<(), i32> {
            unsafe {
                let f = (self.query)(id);
                if f.is_null() {
                    return Err(-3); // NVAPI_NO_IMPLEMENTATION
                }
                match std::mem::transmute::<*const c_void, Fun>(f)(a[0], a[1], a[2], a[3], a[4]) {
                    0 => Ok(()),
                    e => Err(e),
                }
            }
        }
    }
    fn said(e: i32) -> String {
        format!("NVAPI {e}")
    }
    impl Driver for Nvapi {
        fn open(&self) -> Result<Box<dyn Session>, String> {
            let mut h = 0usize;
            unsafe { self.call(CREATE_SESSION, [&raw mut h as usize, 0, 0, 0, 0]) }.map_err(said)?;
            let s = Open { api: *self, h };
            unsafe { self.call(LOAD, [h, 0, 0, 0, 0]) }.map_err(said)?;
            Ok(Box::new(s))
        }
        fn version(&self) -> u32 {
            self.version
        }
    }
    struct Open {
        api: Nvapi,
        h: usize,
    }
    impl Drop for Open {
        fn drop(&mut self) {
            let _ = unsafe { self.api.call(DESTROY_SESSION, [self.h, 0, 0, 0, 0]) };
        }
    }
    impl Open {
        unsafe fn call(&self, id: u32, a: [usize; 4]) -> Result<(), i32> {
            unsafe { self.api.call(id, [self.h, a[0], a[1], a[2], a[3]]) }
        }
        unsafe fn either(&self, ids: [u32; 2], a: [usize; 4]) -> Result<(), i32> {
            unsafe {
                match self.call(ids[0], a) {
                    Err(-3) => self.call(ids[1], a),
                    r => r,
                }
            }
        }
    }
    impl Session for Open {
        fn global(&self) -> Result<Profile, String> {
            let mut p = 0usize;
            unsafe { self.call(GLOBAL, [&raw mut p as usize, 0, 0, 0]) }.map(|()| p).map_err(said)
        }
        fn of(&self, exe: &str) -> Result<Option<Profile>, String> {
            let (mut p, name, mut app) = (0usize, path(exe), blank::<App>());
            app.version = version::<App>(3);
            match unsafe { self.call(FIND_APP, [name.as_ptr() as usize, &raw mut p as usize, &raw mut *app as usize, 0]) } {
                Ok(()) => Ok(Some(p)),
                Err(-166) => Ok(None), // NVAPI_EXECUTABLE_NOT_FOUND
                Err(e) => Err(said(e)),
            }
        }
        fn create(&self, name: &str, exe: &str) -> Result<Profile, String> {
            let (mut p, mut about, mut app) = (0usize, blank::<About>(), blank::<App>());
            (about.version, about.name) = (version::<About>(1), wide(name));
            (app.version, app.name, app.friendly) = (version::<App>(3), path(exe), wide(name));
            unsafe {
                self.call(CREATE_PROFILE, [&raw mut *about as usize, &raw mut p as usize, 0, 0]).map_err(said)?;
                self.call(CREATE_APP, [p, &raw mut *app as usize, 0, 0]).map_err(said)?;
            }
            Ok(p)
        }
        fn remove(&self, p: Profile) -> Result<(), String> {
            unsafe { self.call(DELETE_PROFILE, [p, 0, 0, 0]) }.map_err(said)
        }
        fn get(&self, p: Profile, id: u32) -> Result<Option<Got>, String> {
            let (mut s, mut more) = (blank::<Setting>(), 0u32);
            s.version = version::<Setting>(1);
            match unsafe { self.either(GET, [p, id as usize, &raw mut *s as usize, &raw mut more as usize]) } {
                Ok(()) if s.kind != 0 => Err(said(-1)),
                Ok(()) => Ok(Some(Got { value: s.value[0], own: s.place == 0 && s.predefined == 0 })),
                Err(-160) => Ok(None), // NVAPI_SETTING_NOT_FOUND
                Err(e) => Err(said(e)),
            }
        }
        fn set(&self, p: Profile, id: u32, v: u32) -> Result<(), String> {
            let mut s = blank::<Setting>();
            (s.version, s.id, s.value[0]) = (version::<Setting>(1), id, v);
            unsafe { self.either(SET, [p, &raw mut *s as usize, 0, 0]) }.map_err(said)
        }
        fn unset(&self, p: Profile, id: u32) -> Result<(), String> {
            unsafe { self.either(UNSET, [p, id as usize, 0, 0]) }.map_err(said)
        }
        fn count(&self, p: Profile) -> Result<u32, String> {
            let mut a = blank::<About>();
            a.version = version::<About>(1);
            unsafe { self.call(PROFILE_INFO, [p, &raw mut *a as usize, 0, 0]) }.map(|()| a.settings).map_err(said)
        }
        /// Not even the number of the function is in a test: the profiles of the PC that runs them are not theirs to change.
        #[cfg(test)]
        fn save(&self) -> Result<(), String> {
            Err("tests never save".into())
        }
        #[cfg(not(test))]
        fn save(&self) -> Result<(), String> {
            unsafe { self.call(SAVE, [0; 4]) }.map_err(said)
        }
    }
}
pub use real::Nvapi;

#[cfg(test)]
pub mod fake {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};
    /// Profiles in memory: programs, what the driver brings and what somebody set. Number 1 is the one of all games.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct One {
        pub name: String,
        pub exe: String,
        pub first: BTreeMap<u32, u32>,
        pub own: BTreeMap<u32, u32>,
    }
    type All = BTreeMap<usize, One>;
    #[derive(Clone)]
    pub struct Fake(pub Arc<Mutex<All>>, pub u32);
    impl Default for Fake {
        fn default() -> Self {
            Self(Arc::new(Mutex::new([(1, One::default())].into())), 621_47)
        }
    }
    struct Open(Arc<Mutex<All>>, Mutex<All>, u32);
    impl Driver for Fake {
        fn open(&self) -> Result<Box<dyn Session>, String> {
            Ok(Box::new(Open(self.0.clone(), Mutex::new(self.0.lock().unwrap().clone()), self.1)))
        }
        fn version(&self) -> u32 {
            self.1
        }
    }
    impl Session for Open {
        fn global(&self) -> Result<Profile, String> {
            Ok(1)
        }
        fn of(&self, exe: &str) -> Result<Option<Profile>, String> {
            Ok(self.1.lock().unwrap().iter().find(|p| *p.0 != 1 && p.1.exe.eq_ignore_ascii_case(exe)).map(|p| *p.0))
        }
        fn create(&self, name: &str, exe: &str) -> Result<Profile, String> {
            let mut l = self.1.lock().unwrap();
            if l.values().any(|p| p.name == name) {
                return Err("NVAPI -164".into());
            }
            let n = l.keys().max().unwrap() + 1;
            l.insert(n, One { name: name.into(), exe: exe.into(), ..Default::default() });
            Ok(n)
        }
        fn remove(&self, p: Profile) -> Result<(), String> {
            self.1.lock().unwrap().remove(&p);
            Ok(())
        }
        fn get(&self, p: Profile, id: u32) -> Result<Option<Got>, String> {
            let l = self.1.lock().unwrap();
            let one = |p: usize| l[&p].own.get(&id).map(|v| (*v, true)).or_else(|| l[&p].first.get(&id).map(|v| (*v, false)));
            Ok(one(p).map(|(value, own)| Got { value, own }).or_else(|| one(1).map(|(value, _)| Got { value, own: false })))
        }
        fn set(&self, p: Profile, id: u32, v: u32) -> Result<(), String> {
            self.1.lock().unwrap().get_mut(&p).unwrap().own.insert(id, v);
            Ok(())
        }
        fn unset(&self, p: Profile, id: u32) -> Result<(), String> {
            self.1.lock().unwrap().get_mut(&p).unwrap().own.remove(&id);
            Ok(())
        }
        fn count(&self, p: Profile) -> Result<u32, String> {
            Ok(self.1.lock().unwrap()[&p].own.len() as u32)
        }
        fn save(&self) -> Result<(), String> {
            // a made-up driver of version 1 refuses to save
            if self.2 == 1 {
                return Err("NVAPI -137".into());
            }
            *self.0.lock().unwrap() = self.1.lock().unwrap().clone();
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;

    fn now(d: &Fake, exe: &str, k: Knob) -> Now {
        read(d, exe).unwrap().into_iter().find(|n| n.knob == k).unwrap()
    }
    #[test]
    fn the_tables() {
        for k in KNOBS {
            let (ids, l) = k.table();
            assert!(l.len() > 1 && l.iter().all(|v| v.len() == ids.len()));
            assert!((0..l.len()).all(|n| k.choice(l[n]) == Some(n)), "{k:?}: every choice is told from the others");
        }
        assert_eq!(Knob::Latency.choice(&[0, 0, 1]), None, "frames limited to 1 by another program");
        assert_eq!([(true, 621_47), (true, 610_00), (false, 621_47)].map(|(g, v)| Knob::Rebar.fits(g, v)), [true, false, false]);
        assert!(Knob::Cache.fits(false, 0) && !Knob::Cache.fits(true, 621_47));
    }
    #[test]
    fn for_all_games_and_back() {
        let _one = crate::testkit::alone();
        let d = Fake::default();
        let id = Knob::Power.table().0[0];
        d.0.lock().unwrap().get_mut(&1).unwrap().own.insert(id, 0); // the person had chosen "adaptive"
        let start = d.0.lock().unwrap().clone();
        assert_eq!(now(&d, "", Knob::Power), Now { knob: Knob::Power, choice: Some(2), own: true, mine: false });
        apply(&d, "", "", Knob::Power, 1).unwrap();
        apply(&d, "", "", Knob::Latency, 2).unwrap();
        apply(&d, "", "", Knob::Latency, 1).unwrap();
        assert_eq!(now(&d, "", Knob::Latency), Now { knob: Knob::Latency, choice: Some(1), own: true, mine: true });
        back(&d, "", Some(Knob::Power)).unwrap();
        assert_eq!((now(&d, "", Knob::Power).choice, now(&d, "", Knob::Latency).choice), (Some(2), Some(1)), "one alone");
        back(&d, "", None).unwrap();
        assert!(*d.0.lock().unwrap() == start && changed().is_empty());
    }
    #[test]
    fn for_one_game() {
        let _one = crate::testkit::alone();
        let d = Fake::default();
        let (known, new) = (r"D:\G\known.exe", r"D:\G\new.exe");
        let id = Knob::Rebar.table().0[0];
        d.0.lock().unwrap().insert(2, One { exe: known.into(), first: [(id, 2)].into(), ..Default::default() });
        let start = d.0.lock().unwrap().clone();
        assert_eq!(now(&d, known, Knob::Rebar), Now { knob: Knob::Rebar, choice: Some(1), own: false, mine: false }, "NVIDIA already turned it on");
        apply(&d, known, "Known", Knob::Rebar, 2).unwrap();
        // a game the driver does not know gets a profile, and it goes away with the last setting
        apply(&d, new, "New", Knob::Threads, 1).unwrap();
        apply(&d, new, "New", Knob::Power, 1).unwrap();
        assert_eq!((d.0.lock().unwrap().len(), changed().len()), (3, 2));
        back(&d, new, Some(Knob::Threads)).unwrap();
        assert_eq!(d.0.lock().unwrap().len(), 3);
        back(&d, new, Some(Knob::Power)).unwrap();
        back(&d, known, None).unwrap();
        assert!(*d.0.lock().unwrap() == start && changed().is_empty());
        // already so: nothing is made
        apply(&d, new, "New", Knob::Power, 0).unwrap();
        assert!(*d.0.lock().unwrap() == start && changed().is_empty());
    }
    #[test]
    fn two_games_with_one_name() {
        let _one = crate::testkit::alone();
        let d = Fake::default();
        let start = d.0.lock().unwrap().clone();
        for exe in [r"D:\G\a.exe", r"E:\G\a.exe"] {
            apply(&d, exe, "Same", Knob::Power, 1).unwrap();
        }
        assert_eq!(d.0.lock().unwrap().len(), 3);
        for exe in changed() {
            back(&d, &exe, None).unwrap();
        }
        assert!(*d.0.lock().unwrap() == start);
    }
    #[test]
    fn a_driver_that_does_not_save_keeps_the_way_back() {
        let _one = crate::testkit::alone();
        let d = Fake::default();
        let start = d.0.lock().unwrap().clone();
        apply(&d, "", "", Knob::Power, 1).unwrap();
        assert!(apply(&Fake(d.0.clone(), 1), "", "", Knob::Power, 2).is_err());
        back(&d, "", None).unwrap();
        assert!(*d.0.lock().unwrap() == start && changed().is_empty());
    }
    #[test]
    fn what_the_person_changed_since_stays() {
        let _one = crate::testkit::alone();
        let d = Fake::default();
        apply(&d, "", "", Knob::Texture, 3).unwrap();
        let id = Knob::Texture.table().0[0];
        d.0.lock().unwrap().get_mut(&1).unwrap().own.insert(id, 0xA);
        back(&d, "", None).unwrap();
        assert_eq!(now(&d, "", Knob::Texture).choice, Some(2));
        assert!(changed().is_empty());
    }
    /// Reading only; a PC without the card has nothing to say.
    #[test]
    fn the_driver_of_this_pc() {
        let Some(d) = Nvapi::load() else { return };
        eprintln!("driver {} {:?}", d.version(), read(&d, "").unwrap());
        assert!(d.version() > 100_00);
        assert!(d.open().unwrap().save().is_err(), "a test cannot save");
    }
    /// By hand on a PC with the card: every choice goes in and comes back in a session that is thrown away.
    #[test]
    #[ignore = "asks the real driver"]
    fn the_real_driver_takes_every_choice() {
        let d = Nvapi::load().unwrap();
        let before = read(&d, "").unwrap();
        {
            let s = d.open().unwrap();
            let exe = r"D:\DarkHub-test\Não existe.exe";
            assert_eq!(s.of(exe).unwrap(), None);
            let game = s.create("DarkHub: test", exe).unwrap();
            assert_eq!(s.of(exe).unwrap().map(|p| s.count(p).unwrap()), Some(0), "found by its path");
            for p in [s.global().unwrap(), game] {
                for k in KNOBS {
                    let (ids, l) = k.table();
                    let was: Vec<_> = ids.iter().map(|id| s.get(p, *id).unwrap()).collect();
                    for v in l {
                        for (id, v) in ids.iter().zip(*v) {
                            s.set(p, *id, *v).unwrap_or_else(|e| panic!("{k:?} {id:X} {v:X}: {e}"));
                            assert_eq!(s.get(p, *id).unwrap(), Some(Got { value: *v, own: true }), "{k:?}");
                        }
                    }
                    for (id, was) in ids.iter().zip(was) {
                        s.unset(p, *id).unwrap();
                        eprintln!("{k:?} {id:X}: was {was:?}, without it {:?}", s.get(p, *id).unwrap());
                    }
                }
            }
            s.remove(game).unwrap();
            assert_eq!(s.of(exe).unwrap(), None);
        }
        assert_eq!(read(&d, "").unwrap(), before, "nothing stayed");
    }
}
