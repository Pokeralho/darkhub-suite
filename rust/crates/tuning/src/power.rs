//! A power plan of its own: a copy of High performance with the settings that Windows hides already in place. Only for when
//! the PC is plugged in; on battery it keeps what the plan of before had.
use crate::cpu::Cpu;
use serde::{Deserialize, Serialize};
use windows::Win32::System::Power::*;
use windows::core::GUID;

const FILE: &str = "tuning-power";
/// Always the same place, so it is found again and never piles up.
pub const OURS: GUID = GUID::from_u128(0xda4b0003_0b0a_4d61_9d1e_0d6172b0e003);
pub const BALANCED: GUID = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);
pub const HIGH: GUID = GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);

const CPU: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
const PCIE: GUID = GUID::from_u128(0x501a4d13_42af_4429_9fd1_a8218c268e20);
const USB: GUID = GUID::from_u128(0x2a737441_1930_4402_8d77_b2bebba308a3);
const DISK: GUID = GUID::from_u128(0x0012ee47_9041_4b5d_9b77_535fba8b1442);
const NONE: GUID = GUID::from_u128(0xfea3413e_7e05_4911_9a71_700331f1c294);
const PERSONALITY: GUID = GUID::from_u128(0x245d8541_3943_4422_b025_13a784f679b7);
const MIN_CORES: GUID = GUID::from_u128(0x0cc5b647_c1df_4637_891a_dec35c318583);
const MAX_CORES: GUID = GUID::from_u128(0xea062031_0e34_4ff1_9b6d_eb1059334028);
/// Sleep, screen, and buttons and lid: a plan for games has no business changing them.
const PERSONAL: [GUID; 3] = [GUID::from_u128(0x238c9fa8_0aad_41ed_83f4_97be242c8f20), GUID::from_u128(0x7516b95f_f776_4464_8c53_06167f40cc99), GUID::from_u128(0x4f971e89_eebd_4455_a8de_9e59040e7347)];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum What {
    Parking,
    MaxCores,
    Preference,
    Boost,
    Floor,
    Latency,
    Threads,
    ShortThreads,
    Pcie,
    Usb,
    Disk,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Goal {
    To(u32),
    /// What Windows puts in Balanced.
    Balanced,
}
pub struct Item {
    pub what: What,
    sub: GUID,
    id: GUID,
    /// The same setting for the fast cores of a hybrid processor.
    twin: Option<GUID>,
    pub goal: Goal,
}
/// Settings of this processor in the order of the page. All of them are documented by Microsoft.
pub fn items(cpu: &Cpu) -> Vec<Item> {
    use Goal::{Balanced, To};
    let g = GUID::from_u128;
    let cpus = |what, id: u128, twin: u128, goal| Item { what, sub: CPU, id: g(id), twin: (twin != 0 && cpu.hybrid()).then(|| g(twin)), goal };
    let mut l = vec![];
    if cpu.parks() {
        // the driver of AMD parks one CCD while a game is in front; only where the plan lets it
        l.push(Item { what: What::Parking, sub: CPU, id: MIN_CORES, twin: None, goal: Balanced });
        l.push(Item { what: What::MaxCores, sub: CPU, id: MAX_CORES, twin: None, goal: Balanced });
    } else {
        l.push(cpus(What::Parking, 0x0cc5b647_c1df_4637_891a_dec35c318583, 0x0cc5b647_c1df_4637_891a_dec35c318584, To(100)));
        l.push(cpus(What::Preference, 0x36687f9e_e3a5_4dbf_b1dc_15eb381c6863, 0x36687f9e_e3a5_4dbf_b1dc_15eb381c6864, To(0)));
        l.push(cpus(What::Boost, 0xbe337238_0d82_4146_a960_4f3749d470c7, 0, To(2)));
        // one that chooses its own speed goes up in a millisecond: held at the top it would only waste and heat
        l.push(cpus(What::Floor, 0x893dee8e_2bef_41e0_89c6_b55d0929964c, 0x893dee8e_2bef_41e0_89c6_b55d0929964d, To(if cpu.own_speed { 5 } else { 100 })));
        l.push(cpus(What::Latency, 0x619b7505_003b_4e82_b7a6_4dd29c300971, 0x619b7505_003b_4e82_b7a6_4dd29c300972, To(100)));
        if cpu.hybrid() {
            // "prefer the fast ones": the others still help when these are full
            l.push(cpus(What::Threads, 0x93b8b6dc_0698_4d1c_9ee4_0644e900c85d, 0, To(2)));
            l.push(cpus(What::ShortThreads, 0xbae08b81_2d5e_4688_ad6a_13243356654b, 0, To(2)));
        }
    }
    l.push(Item { what: What::Pcie, sub: PCIE, id: g(0xee12f906_d277_404b_b6da_e5fa1a576df5), twin: None, goal: To(0) });
    l.push(Item { what: What::Usb, sub: USB, id: g(0x48e6b7a6_50f5_4782_a5d4_53bb8f07e226), twin: None, goal: To(0) });
    l.push(Item { what: What::Disk, sub: DISK, id: g(0x6738e2c4_e8a5_4a42_b16a_e040e769756e), twin: None, goal: To(0) });
    l
}

/// The plans of Windows, or made-up ones.
pub trait Plans: Send + Sync {
    fn active(&self) -> Result<GUID, String>;
    fn exists(&self, plan: &GUID) -> bool;
    fn name(&self, plan: &GUID) -> String;
    /// `ac`: plugged in. `None`: this Windows does not have the setting.
    fn get(&self, plan: &GUID, sub: &GUID, id: &GUID, ac: bool) -> Option<u32>;
    fn standard(&self, sub: &GUID, id: &GUID) -> Option<u32>;
    fn set(&self, plan: &GUID, sub: &GUID, id: &GUID, ac: bool, v: u32) -> Result<(), String>;
    /// Group and setting of everything in a plan.
    fn all(&self, plan: &GUID) -> Vec<(GUID, GUID)>;
    fn copy(&self, from: &GUID, to: &GUID, name: &str) -> Result<(), String>;
    fn activate(&self, plan: &GUID) -> Result<(), String>;
    fn delete(&self, plan: &GUID) -> Result<(), String>;
    /// Any battery, also the one of a UPS: what the plan says for it is copied and never changed.
    fn battery(&self) -> bool;
    /// A laptop has one to save; a desktop on a UPS does not.
    fn laptop(&self) -> bool;
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// The plan of before, as a number. Empty: none.
    before: String,
}
fn before() -> Option<GUID> {
    let k: Kept = dh_core::settings::load(FILE);
    u128::from_str_radix(&k.before, 16).ok().filter(|v| *v != 0).map(GUID::from_u128)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub what: What,
    /// `None`: not known.
    pub now: Option<u32>,
    pub then: u32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub plan: String,
    /// The plan of DarkHub is there; and it is the one in use.
    pub made: bool,
    pub used: bool,
    /// The plan of before, while ours is in use.
    pub before: String,
    pub battery: bool,
    /// The plan in use is of the high performance family.
    pub strong: bool,
    pub rows: Vec<Row>,
}
fn goal(p: &dyn Plans, i: &Item) -> Option<u32> {
    match i.goal {
        Goal::To(v) => Some(v),
        Goal::Balanced => p.standard(&i.sub, &i.id).or_else(|| p.get(&BALANCED, &i.sub, &i.id, true)),
    }
}
pub fn read(p: &dyn Plans, cpu: &Cpu) -> Result<State, String> {
    let (now, made) = (p.active()?, p.exists(&OURS));
    let used = now == OURS;
    // with ours in use the column "now" is the plan of before: that is what the person compares with
    let other = if used { before().filter(|b| p.exists(b)).unwrap_or(BALANCED) } else { now };
    // what this Windows does not have is not in the table
    let rows = items(cpu).iter().filter(|i| p.get(&now, &i.sub, &i.id, true).is_some()).filter_map(|i| Some(Row { what: i.what, now: p.get(&other, &i.sub, &i.id, true), then: goal(p, i)? })).collect();
    Ok(State { plan: p.name(&now), made, used, before: if used { p.name(&other) } else { String::new() }, battery: p.battery(), strong: p.get(&now, &NONE, &PERSONALITY, true) == Some(1), rows })
}

/// Creates the plan, or makes the one in use right again, and uses it. When something fails, the plan of before is back.
pub fn make(p: &dyn Plans, cpu: &Cpu) -> Result<(), String> {
    let was = p.active()?;
    let from = if was == OURS { before().filter(|b| p.exists(b)).unwrap_or(BALANCED) } else { was };
    dh_core::settings::save(FILE, &Kept { before: format!("{:x}", from.to_u128()) }).map_err(|e| e.to_string())?;
    let go = || {
        if was != OURS && p.exists(&OURS) {
            // it may have been made for another processor, from another plan
            p.delete(&OURS)?;
        }
        if !p.exists(&OURS) {
            // some laptops only have Balanced
            let base = if cpu.parks() { BALANCED } else { HIGH };
            p.copy(&base, &OURS, "DarkHub").or_else(|_| p.copy(&BALANCED, &OURS, "DarkHub"))?;
        }
        let set = |sub: &GUID, id: &GUID, ac, v| {
            p.set(&OURS, sub, id, ac, v)?;
            if p.get(&OURS, sub, id, ac) == Some(v) { Ok(()) } else { Err(format!("{id:?}")) }
        };
        let battery = p.battery();
        for (sub, id) in p.all(&from) {
            for ac in [true, false] {
                let keep = if ac { PERSONAL.contains(&sub) } else { battery };
                if keep && let Some(v) = p.get(&from, &sub, &id, ac) && p.get(&OURS, &sub, &id, ac) != Some(v) {
                    // one that a driver made read-only is not worth stopping for
                    let _ = p.set(&OURS, &sub, &id, ac, v);
                }
            }
        }
        for i in items(cpu) {
            let Some(v) = goal(p, &i) else { continue };
            for id in [Some(i.id), i.twin].into_iter().flatten() {
                if p.get(&OURS, &i.sub, &id, true).is_some() {
                    set(&i.sub, &id, true, v)?;
                }
            }
        }
        // also when it is the one in use: that is how Windows reads the new values
        p.activate(&OURS)?;
        if p.active()? == OURS { Ok(()) } else { Err("the plan did not stay active".into()) }
    };
    go().inspect_err(|_| {
        if was != OURS {
            let _ = p.activate(&was).and_then(|()| p.delete(&OURS));
        }
    })
}
/// Back to the plan of before, and ours is gone. A plan that the person chose since then stays.
pub fn back(p: &dyn Plans) -> Result<(), String> {
    if p.active()? == OURS {
        let to = before().filter(|b| p.exists(b)).unwrap_or(BALANCED);
        p.activate(&to)?;
        if p.active()? == OURS {
            return Err("the plan did not change".into());
        }
    }
    if p.exists(&OURS) {
        p.delete(&OURS)?;
    }
    dh_core::settings::save(FILE, &Kept::default()).map_err(|e| e.to_string())
}

/// The real ones, through powrprof.
pub struct Windows;
impl Plans for Windows {
    fn active(&self) -> Result<GUID, String> {
        dh_optimizer::win::active_plan()
    }
    fn exists(&self, plan: &GUID) -> bool {
        dh_optimizer::win::plans().contains(plan)
    }
    fn name(&self, plan: &GUID) -> String {
        dh_optimizer::win::plan_name(plan)
    }
    fn get(&self, plan: &GUID, sub: &GUID, id: &GUID, ac: bool) -> Option<u32> {
        let mut v = 0;
        let r = unsafe { if ac { PowerReadACValueIndex(None, Some(plan), Some(sub), Some(id), &mut v).0 } else { PowerReadDCValueIndex(None, Some(plan), Some(sub), Some(id), &mut v) } };
        (r == 0).then_some(v)
    }
    fn standard(&self, sub: &GUID, id: &GUID) -> Option<u32> {
        let mut v = 0;
        (unsafe { PowerReadACDefaultIndex(None, &BALANCED, Some(sub), id, &mut v) } == 0).then_some(v)
    }
    fn set(&self, plan: &GUID, sub: &GUID, id: &GUID, ac: bool, v: u32) -> Result<(), String> {
        writable(plan)?;
        let r = unsafe { if ac { PowerWriteACValueIndex(None, plan, Some(sub), Some(id), v).0 } else { PowerWriteDCValueIndex(None, plan, Some(sub), Some(id), v) } };
        said(r)
    }
    fn all(&self, plan: &GUID) -> Vec<(GUID, GUID)> {
        let list = |sub: Option<&GUID>, what| {
            let mut l = vec![];
            loop {
                let (mut g, mut n) = (GUID::zeroed(), size_of::<GUID>() as u32);
                if unsafe { PowerEnumerate(None, Some(plan), sub.map(|s| s as *const _), what, l.len() as u32, Some((&raw mut g).cast()), &mut n) }.is_err() {
                    return l;
                }
                l.push(g);
            }
        };
        let mut groups = list(None, ACCESS_SUBGROUP);
        groups.push(NONE);
        groups.iter().flat_map(|s| list(Some(s), ACCESS_INDIVIDUAL_SETTING).into_iter().map(|i| (*s, i))).collect()
    }
    fn copy(&self, from: &GUID, to: &GUID, name: &str) -> Result<(), String> {
        writable(to)?;
        let mut to = *to;
        let mut at = &raw mut to;
        said(unsafe { PowerDuplicateScheme(None, from, &mut at) }.0)?;
        let b: Vec<u8> = name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        said(unsafe { PowerWriteFriendlyName(None, &to, None, None, &b) }.0)
    }
    fn activate(&self, plan: &GUID) -> Result<(), String> {
        dh_optimizer::win::activate_plan(plan)
    }
    fn delete(&self, plan: &GUID) -> Result<(), String> {
        writable(plan)?;
        said(unsafe { PowerDeleteScheme(None, plan) }.0)
    }
    fn battery(&self) -> bool {
        battery()
    }
    fn laptop(&self) -> bool {
        dh_optimizer::win::laptop()
    }
}
/// Only the plan made here is ever changed or deleted.
fn writable(plan: &GUID) -> Result<(), String> {
    if *plan == OURS { Ok(()) } else { Err("not the plan of DarkHub".into()) }
}
fn said(r: u32) -> Result<(), String> {
    windows::Win32::Foundation::WIN32_ERROR(r).ok().map_err(|e| e.message())
}
/// A laptop, or a desktop with a UPS on USB.
pub fn battery() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    // 128: no battery, 255: not known
    unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.BatteryFlag & 128 == 0
}

#[cfg(any(test, debug_assertions))]
pub mod fake {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    pub type Values = BTreeMap<(u128, u128, bool), u32>;
    /// Plans in memory.
    pub struct Fake {
        pub plans: Mutex<BTreeMap<u128, (String, Values)>>,
        pub active: Mutex<u128>,
        pub battery: bool,
        pub laptop: bool,
        /// Refuses to write this setting.
        pub refuse: Mutex<Option<u128>>,
    }
    pub const SLEEP: u128 = 0x29f6c1db_86da_48c5_9fdb_f2b67b1f44da;
    impl Fake {
        pub fn new(battery: bool) -> Self {
            let all = |floor: u32, parked: u32, link: u32, kind: u32, sleep: u32| {
                let mut v = Values::new();
                let hybrid = crate::cpu::made_up("14900K").unwrap();
                for i in items(&hybrid).iter().chain(&items(&crate::cpu::made_up("7950X3D").unwrap())) {
                    let n = match i.what {
                        What::Parking => parked,
                        What::MaxCores => 100,
                        What::Preference => if kind == 1 { 0 } else { 33 },
                        What::Boost => 2,
                        What::Floor => floor,
                        What::Latency => 99,
                        What::Threads | What::ShortThreads => 5,
                        What::Pcie => link,
                        What::Usb => 1,
                        What::Disk => 1200,
                    };
                    for id in [Some(i.id), i.twin].into_iter().flatten() {
                        v.insert((i.sub.to_u128(), id.to_u128(), true), n);
                        v.insert((i.sub.to_u128(), id.to_u128(), false), n + 1);
                    }
                }
                v.insert((NONE.to_u128(), PERSONALITY.to_u128(), true), kind);
                v.insert((PERSONAL[0].to_u128(), SLEEP, true), sleep);
                v.insert((PERSONAL[0].to_u128(), SLEEP, false), sleep / 2);
                v
            };
            let plans = [(BALANCED.to_u128(), ("Balanced".into(), all(0, 10, 1, 2, 1800))), (HIGH.to_u128(), ("High performance".into(), all(100, 100, 0, 1, 0)))].into();
            Self { plans: Mutex::new(plans), active: Mutex::new(BALANCED.to_u128()), battery, laptop: battery, refuse: Mutex::default() }
        }
    }
    impl Plans for Fake {
        fn active(&self) -> Result<GUID, String> {
            Ok(GUID::from_u128(*self.active.lock().unwrap()))
        }
        fn exists(&self, plan: &GUID) -> bool {
            self.plans.lock().unwrap().contains_key(&plan.to_u128())
        }
        fn name(&self, plan: &GUID) -> String {
            self.plans.lock().unwrap().get(&plan.to_u128()).map(|p| p.0.clone()).unwrap_or_default()
        }
        fn get(&self, plan: &GUID, sub: &GUID, id: &GUID, ac: bool) -> Option<u32> {
            self.plans.lock().unwrap().get(&plan.to_u128())?.1.get(&(sub.to_u128(), id.to_u128(), ac)).copied()
        }
        fn standard(&self, sub: &GUID, id: &GUID) -> Option<u32> {
            self.get(&BALANCED, sub, id, true)
        }
        fn set(&self, plan: &GUID, sub: &GUID, id: &GUID, ac: bool, v: u32) -> Result<(), String> {
            writable(plan)?;
            if *self.refuse.lock().unwrap() == Some(id.to_u128()) {
                return Err("refused".into());
            }
            self.plans.lock().unwrap().get_mut(&plan.to_u128()).ok_or("no plan")?.1.insert((sub.to_u128(), id.to_u128(), ac), v);
            Ok(())
        }
        fn all(&self, plan: &GUID) -> Vec<(GUID, GUID)> {
            let mut l: Vec<_> = self.plans.lock().unwrap().get(&plan.to_u128()).map(|p| p.1.keys().map(|k| (GUID::from_u128(k.0), GUID::from_u128(k.1))).collect()).unwrap_or_default();
            l.dedup();
            l
        }
        fn copy(&self, from: &GUID, to: &GUID, name: &str) -> Result<(), String> {
            let mut p = self.plans.lock().unwrap();
            let v = p.get(&from.to_u128()).ok_or("no plan")?.1.clone();
            p.insert(to.to_u128(), (name.into(), v));
            Ok(())
        }
        fn activate(&self, plan: &GUID) -> Result<(), String> {
            if !self.exists(plan) {
                return Err("no plan".into());
            }
            *self.active.lock().unwrap() = plan.to_u128();
            Ok(())
        }
        fn delete(&self, plan: &GUID) -> Result<(), String> {
            writable(plan)?;
            if self.active()? == *plan {
                return Err("in use".into());
            }
            self.plans.lock().unwrap().remove(&plan.to_u128());
            Ok(())
        }
        fn battery(&self) -> bool {
            self.battery
        }
        fn laptop(&self) -> bool {
            self.laptop
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;
    use crate::cpu::made_up;
    fn goals(n: &str) -> Vec<(What, Goal)> {
        items(&made_up(n).unwrap()).iter().map(|i| (i.what, i.goal)).collect()
    }
    #[test]
    fn values_of_each_processor() {
        use Goal::*;
        use What::*;
        for n in ["7950X3D", "9950X3D2", "9950X"] {
            let l = goals(n);
            assert_eq!(l[..2], [(Parking, Balanced), (MaxCores, Balanced)], "{n}: parking stays");
            assert!(!l.iter().any(|x| matches!(x.0, Floor | Preference | Boost | Latency)));
        }
        for n in ["7950X", "7800X3D", "5600X", "laptop"] {
            let l = goals(n);
            assert!(l.contains(&(Parking, To(100))) && l.contains(&(Floor, To(5))) && !l.iter().any(|x| x.0 == Threads), "{n}");
        }
        assert!(goals("old").contains(&(Floor, To(100))));
        assert!(goals("14900K").contains(&(Threads, To(2))) && items(&made_up("14900K").unwrap())[0].twin.is_some());
        assert!(["7950X3D", "14900K", "old"].iter().all(|n| [Pcie, Usb, Disk].iter().all(|w| goals(n).contains(&(*w, To(0))))));
    }
    #[test]
    fn made_used_and_gone() {
        let _one = crate::testkit::alone();
        let (p, cpu) = (Fake::new(true), made_up("7950X").unwrap());
        let start = p.plans.lock().unwrap().clone();
        make(&p, &cpu).unwrap();
        let s = read(&p, &cpu).unwrap();
        assert_eq!((s.plan.as_str(), s.made, s.used, s.before.as_str()), ("DarkHub", true, true, "Balanced"));
        let row = |w| s.rows.iter().find(|r| r.what == w).map(|r| (r.now, r.then));
        assert_eq!((row(What::Parking), row(What::Floor), row(What::Pcie)), (Some((Some(10), 100)), Some((Some(0), 5)), Some((Some(1), 0))));
        let v = |plan, sub: GUID, id: u128, ac| p.get(plan, &sub, &GUID::from_u128(id), ac);
        assert_eq!((v(&OURS, PERSONAL[0], SLEEP, true), v(&OURS, PERSONAL[0], SLEEP, false)), (Some(1800), Some(900)), "sleep stays as it was");
        assert_eq!(p.get(&OURS, &CPU, &MIN_CORES, false), Some(11), "and the battery");
        // again: the plan of before is still the first one
        make(&p, &cpu).unwrap();
        back(&p).unwrap();
        assert!(*p.active.lock().unwrap() == BALANCED.to_u128() && *p.plans.lock().unwrap() == start);
        // the person changed the plan meanwhile: theirs stays
        make(&p, &cpu).unwrap();
        p.activate(&HIGH).unwrap();
        back(&p).unwrap();
        assert!(*p.active.lock().unwrap() == HIGH.to_u128() && !p.exists(&OURS));
    }
    #[test]
    fn a_failure_leaves_the_plan_of_before() {
        let _one = crate::testkit::alone();
        let (p, cpu) = (Fake::new(false), made_up("5600X").unwrap());
        *p.refuse.lock().unwrap() = Some(MIN_CORES.to_u128());
        // already 100 in the copy of High performance; the one with another value fails
        p.plans.lock().unwrap().get_mut(&HIGH.to_u128()).unwrap().1.insert((CPU.to_u128(), MIN_CORES.to_u128(), true), 50);
        assert!(make(&p, &cpu).is_err());
        assert!(*p.active.lock().unwrap() == BALANCED.to_u128() && !p.exists(&OURS));
    }
    #[test]
    fn two_ccds_with_cache_keep_the_parking_of_balanced() {
        let _one = crate::testkit::alone();
        let (p, cpu) = (Fake::new(false), made_up("7950X3D").unwrap());
        p.activate(&HIGH).unwrap();
        assert!(read(&p, &cpu).unwrap().strong);
        make(&p, &cpu).unwrap();
        assert_eq!((p.get(&OURS, &CPU, &MIN_CORES, true), p.get(&OURS, &NONE, &PERSONALITY, true)), (Some(10), Some(2)));
        assert!(!read(&p, &cpu).unwrap().strong);
        back(&p).unwrap();
        // left there by a processor without parking: it starts again from Balanced
        make(&p, &made_up("5600X").unwrap()).unwrap();
        p.activate(&HIGH).unwrap();
        make(&p, &cpu).unwrap();
        assert_eq!((p.get(&OURS, &CPU, &MIN_CORES, true), p.get(&OURS, &NONE, &PERSONALITY, true)), (Some(10), Some(2)));
        back(&p).unwrap();
    }
    /// Reading only.
    #[test]
    fn the_plans_of_this_pc() {
        let p = Windows;
        let s = read(&p, &crate::cpu::read().unwrap()).unwrap();
        eprintln!("{s:?}");
        assert!(!s.plan.is_empty() && p.all(&p.active().unwrap()).len() > 10);
        assert!(writable(&OURS).is_ok() && [BALANCED, HIGH].iter().all(|g| writable(g).is_err()), "only the plan of DarkHub");
    }
}
