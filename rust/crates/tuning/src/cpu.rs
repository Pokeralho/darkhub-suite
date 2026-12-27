//! The processor as Windows sees it: which threads share a core, which cores share an L3 cache, which are fast and which
//! are efficient, and what that allows to choose for a game.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use windows::Win32::System::SystemInformation::*;

/// One thread of the processor: the id that `SetProcessDefaultCpuSets` takes, and its place.
#[derive(Clone, Copy, Debug)]
pub struct Set {
    pub id: u32,
    pub group: u16,
    pub thread: u8,
    pub core: u8,
    pub class: u8,
}
/// Bytes of an L3 cache, and the threads that share it (group, mask).
type Cache = (u64, Vec<(u16, u64)>);

#[derive(Clone, Debug, PartialEq)]
pub struct Core {
    /// Id, group and number of each thread. The first one is the core itself, the others are SMT.
    pub threads: Vec<(u32, u16, u8)>,
    /// Higher is faster.
    pub class: u8,
    pub block: usize,
}
/// Cores that share an L3 cache: a CCD, on most Ryzen.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// 0: these cores have none (the low power ones of some laptops).
    pub mb: u64,
    /// 3D V-Cache on top.
    pub stacked: bool,
    pub cores: usize,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cpu {
    pub name: String,
    pub cores: Vec<Core>,
    pub blocks: Vec<Block>,
    /// It chooses its own speed by the preference of the plan (CPPC on AMD, HWP on Intel).
    pub own_speed: bool,
}

/// Which cores a game may use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Choice {
    #[default]
    All,
    Fast,
    Stacked,
    OneBlock,
    OnePerCore,
}
/// Why a choice is the one to start with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// One kind of core and one cache: nothing to separate.
    Even,
    /// Windows and the processor already put the game on the fast ones.
    Hybrid,
    Stacked,
    TwoBlocks,
    /// Small blocks (Zen 2 and older): half of them would be too few cores.
    SmallBlocks,
}

/// Fewer cores than this in a block would hold a game of today back.
const ENOUGH: usize = 6;

impl Cpu {
    fn build(name: &str, own_speed: bool, sets: &[Set], caches: &[Cache]) -> Self {
        let mut cores: BTreeMap<(u16, u8), Vec<Set>> = BTreeMap::new();
        for s in sets {
            cores.entry((s.group, s.core)).or_default().push(*s);
        }
        let has = |c: &Cache, s: &Set| c.1.iter().any(|(g, m)| *g == s.group && m >> s.thread & 1 == 1);
        let mut cpu = Cpu { name: name.into(), own_speed, ..Default::default() };
        // in the order of their first core; the ones without a cache go together
        let mut order: Vec<Option<usize>> = vec![];
        for mut l in cores.into_values() {
            l.sort_by_key(|s| s.thread);
            let cache = caches.iter().position(|c| has(c, &l[0]));
            let block = order.iter().position(|o| *o == cache).unwrap_or_else(|| {
                order.push(cache);
                cpu.blocks.push(Block { mb: cache.map_or(0, |c| caches[c].0 >> 20), stacked: false, cores: 0 });
                order.len() - 1
            });
            cpu.blocks[block].cores += 1;
            cpu.cores.push(Core { threads: l.iter().map(|s| (s.id, s.group, s.thread)).collect(), class: l[0].class, block });
        }
        // no CCD has 64 MB of L3 for up to eight cores without the second layer; it is AMD's alone
        if name.to_uppercase().contains("AMD") {
            for b in &mut cpu.blocks {
                b.stacked = b.mb >= 64 && b.cores <= 8;
            }
        }
        cpu
    }
    pub fn threads(&self) -> usize {
        self.cores.iter().map(|c| c.threads.len()).sum()
    }
    pub fn top(&self) -> u8 {
        self.cores.iter().map(|c| c.class).max().unwrap_or(0)
    }
    /// Fast and efficient cores.
    pub fn hybrid(&self) -> bool {
        self.cores.iter().any(|c| c.class != self.top())
    }
    pub fn smt(&self) -> bool {
        self.cores.iter().any(|c| c.threads.len() > 1)
    }
    /// Several CCDs, with V-Cache or of the Ryzen 9000 series: during a game Windows and the driver of AMD put the other CCD to sleep.
    pub fn parks(&self) -> bool {
        let nine = self.name.split_once("Ryzen 9 ").is_some_and(|(_, m)| m.trim_start_matches("PRO ").starts_with('9'));
        self.blocks.len() > 1 && (nine || self.stacked())
    }
    pub fn stacked(&self) -> bool {
        self.blocks.iter().any(|b| b.stacked)
    }
    /// The block with much more cache than the others.
    fn best(&self) -> Option<usize> {
        let b = (0..self.blocks.len()).find(|n| self.blocks[*n].stacked)?;
        self.blocks.iter().any(|o| !o.stacked).then_some(b)
    }
    /// The block that "one CCD" means: the one without V-Cache where there is one with it (its cores are faster), else the first.
    fn one(&self) -> Option<usize> {
        let fit: Vec<usize> = (0..self.blocks.len()).filter(|n| self.blocks[*n].cores >= ENOUGH && self.blocks[*n].mb > 0).collect();
        (fit.len() > 1 && !self.hybrid()).then(|| fit.iter().copied().find(|n| Some(*n) != self.best() && self.best().is_some()).unwrap_or(fit[0]))
    }
    /// Only what this processor has. A single entry: there is nothing to choose.
    pub fn choices(&self) -> Vec<Choice> {
        let mut l = vec![Choice::All];
        if self.hybrid() {
            l.push(Choice::Fast);
        }
        if self.best().is_some() {
            l.push(Choice::Stacked);
        }
        if self.one().is_some() {
            l.push(Choice::OneBlock);
        }
        if self.smt() && self.cores.len() >= 4 {
            l.push(Choice::OnePerCore);
        }
        l
    }
    pub fn uses(&self, core: &Core, c: Choice) -> bool {
        match c {
            Choice::All | Choice::OnePerCore => true,
            Choice::Fast => core.class == self.top(),
            Choice::Stacked => Some(core.block) == self.best(),
            Choice::OneBlock => Some(core.block) == self.one(),
        }
    }
    /// The ids for Windows, in order. Empty: no preference, which is what `All` means and what a choice of another processor becomes.
    pub fn ids(&self, c: Choice) -> Vec<u32> {
        if c == Choice::All || !self.choices().contains(&c) {
            return vec![];
        }
        let mut l: Vec<u32> = self.cores.iter().filter(|x| self.uses(x, c)).flat_map(|x| x.threads.iter().take(if c == Choice::OnePerCore { 1 } else { usize::MAX }).map(|t| t.0)).collect();
        l.sort_unstable();
        l
    }
    pub fn advice(&self) -> (Choice, Why) {
        if self.best().is_some() {
            (Choice::Stacked, Why::Stacked)
        } else if self.one().is_some() {
            (Choice::OneBlock, Why::TwoBlocks)
        } else if self.hybrid() {
            (Choice::All, Why::Hybrid)
        } else if self.blocks.len() > 1 {
            (Choice::All, Why::SmallBlocks)
        } else {
            (Choice::All, Why::Even)
        }
    }
    /// A core each for the interrupts of the graphics card and of the network: fast, not the first one, which has the clock
    /// of Windows, and in the block that is awake during a game. `None`: too few cores to give one away.
    pub fn spare(&self) -> Option<[&Core; 2]> {
        let home = self.best().or_else(|| self.cores.first().map(|c| c.block))?;
        // the mask that a device takes only reaches the first 64 threads
        let l: Vec<&Core> = self.cores.iter().skip(1).filter(|c| c.class == self.top() && c.block == home && c.threads[0].1 == 0).collect();
        (self.cores.len() >= ENOUGH && l.len() >= 4).then(|| [l[l.len() - 1], l[l.len() - 2]])
    }
}
impl Core {
    /// For the interrupts of a device: the core itself, without its SMT thread.
    pub fn mask(&self) -> u64 {
        1 << self.threads[0].2
    }
}

/// `None`: Windows did not answer.
pub fn read() -> Option<Cpu> {
    let mut need = 0;
    let mut sets = vec![];
    unsafe {
        let _ = GetSystemCpuSetInformation(None, 0, &mut need, None, None);
        let mut b = vec![0u64; need as usize / 8 + 1];
        if need == 0 || !GetSystemCpuSetInformation(Some(b.as_mut_ptr().cast()), (b.len() * 8) as u32, &mut need, None, None).as_bool() {
            return None;
        }
        let (p, mut at) = (b.as_ptr().cast::<u8>(), 0);
        while at + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= need as usize {
            let i = p.add(at).cast::<SYSTEM_CPU_SET_INFORMATION>().read_unaligned();
            if i.Type == CpuSetInformation {
                let c = i.Anonymous.CpuSet;
                sets.push(Set { id: c.Id, group: c.Group, thread: c.LogicalProcessorIndex, core: c.CoreIndex, class: c.EfficiencyClass });
            }
            at += (i.Size as usize).max(8);
        }
    }
    (!sets.is_empty()).then(|| Cpu::build(&name(), own_speed(), &sets, &caches()))
}
fn caches() -> Vec<Cache> {
    let (mut need, mut out) = (0, vec![]);
    unsafe {
        let _ = GetLogicalProcessorInformationEx(RelationCache, None, &mut need);
        let mut b = vec![0u64; need as usize / 8 + 1];
        if GetLogicalProcessorInformationEx(RelationCache, Some(b.as_mut_ptr().cast()), &mut need).is_err() {
            return out;
        }
        let (p, mut at) = (b.as_ptr().cast::<u8>(), 0);
        while at + 8 <= need as usize {
            let i = p.add(at).cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>();
            let size = (*i).Size as usize;
            let c = &raw const (*i).Anonymous.Cache;
            if (*c).Level == 3 {
                // Windows 10 left the count at zero: then there is one
                let n = usize::from((*c).GroupCount.max(1));
                let first = (&raw const (*c).Anonymous).cast::<GROUP_AFFINITY>();
                out.push((u64::from((*c).CacheSize), (0..n).map(|k| first.add(k).read_unaligned()).map(|g| (g.Group, g.Mask as u64)).collect()));
            }
            at += size.max(8);
        }
    }
    out
}
fn name() -> String {
    winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0").and_then(|k| k.get_value::<String, _>("ProcessorNameString")).unwrap_or_default().trim().into()
}
/// What the processor says of itself (CPUID).
fn own_speed() -> bool {
    use std::arch::x86_64::__cpuid;
    let amd = __cpuid(0).ecx == u32::from_le_bytes(*b"cAMD");
    if amd { __cpuid(0x8000_0000).eax >= 0x8000_0008 && __cpuid(0x8000_0008).ebx >> 27 & 1 == 1 } else { __cpuid(0).eax >= 6 && __cpuid(6).eax >> 7 & 1 == 1 }
}

/// Processors that are not here, for the tests and, in a development build, to look at the page (`--shot tuning ... cores:7950X3D`).
#[cfg(any(test, debug_assertions))]
pub fn made_up(name: &str) -> Option<Cpu> {
    /// Blocks of (cores, threads per core, class, L3 in MB); 0 MB: no L3. A second kind of core may share the cache before it.
    type Part = (usize, usize, u8, Option<u64>);
    let (full, own, parts): (&str, bool, &[Part]) = match name {
        "7950X3D" => ("AMD Ryzen 9 7950X3D", true, &[(8, 2, 0, Some(96)), (8, 2, 0, Some(32))]),
        "9950X3D2" => ("AMD Ryzen 9 9950X3D2", true, &[(8, 2, 0, Some(96)), (8, 2, 0, Some(96))]),
        "9950X" => ("AMD Ryzen 9 9950X", true, &[(8, 2, 0, Some(32)), (8, 2, 0, Some(32))]),
        "7950X" => ("AMD Ryzen 9 7950X", true, &[(8, 2, 0, Some(32)), (8, 2, 0, Some(32))]),
        "7800X3D" => ("AMD Ryzen 7 7800X3D", true, &[(8, 2, 0, Some(96))]),
        "3700X" => ("AMD Ryzen 7 3700X", true, &[(4, 2, 0, Some(16)), (4, 2, 0, Some(16))]),
        "14900K" => ("Intel Core i9-14900K", true, &[(8, 2, 1, Some(36)), (16, 1, 0, None)]),
        "5600X" => ("AMD Ryzen 5 5600X", true, &[(6, 2, 0, Some(32))]),
        "laptop" => ("Intel Core i5-8250U", true, &[(4, 2, 0, Some(6))]),
        "old" => ("Intel Core i5-4460", false, &[(4, 1, 0, Some(6))]),
        "ultra" => ("Intel Core Ultra 7 155H", true, &[(6, 2, 2, Some(24)), (8, 1, 1, None), (2, 1, 0, Some(0))]),
        "7970X" => ("AMD Ryzen Threadripper 7970X", true, &[(8, 2, 0, Some(32)), (8, 2, 0, Some(32)), (8, 2, 0, Some(32)), (8, 2, 0, Some(32)), (8, 2, 0, Some(32)), (8, 2, 0, Some(32))]),
        _ => return None,
    };
    let (mut sets, mut caches): (Vec<Set>, Vec<Cache>) = (vec![], vec![]);
    let mut n = 0usize;
    for (cores, smt, class, mb) in parts {
        if let Some(mb) = mb {
            caches.push((mb << 20, vec![]));
        }
        for _ in 0..*cores {
            let core = (n % 64) as u8;
            for _ in 0..*smt {
                let (group, thread) = ((n / 64) as u16, (n % 64) as u8);
                sets.push(Set { id: 256 + n as u32, group, thread, core, class: *class });
                let shares = &mut caches.last_mut()?.1;
                match shares.iter_mut().find(|x| x.0 == group) {
                    Some(x) => x.1 |= 1 << thread,
                    None => shares.push((group, 1 << thread)),
                }
                n += 1;
            }
        }
    }
    caches.retain(|c| c.0 > 0);
    Some(Cpu::build(full, own, &sets, &caches))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cpu(n: &str) -> Cpu {
        made_up(n).unwrap()
    }
    #[test]
    fn each_processor_gets_only_what_it_has() {
        use Choice::*;
        for (n, cores, threads, blocks, choices, advice) in [
            ("7950X3D", 16, 32, 2, vec![All, Stacked, OneBlock, OnePerCore], (Stacked, Why::Stacked)),
            ("9950X3D2", 16, 32, 2, vec![All, OneBlock, OnePerCore], (OneBlock, Why::TwoBlocks)),
            ("9950X", 16, 32, 2, vec![All, OneBlock, OnePerCore], (OneBlock, Why::TwoBlocks)),
            ("7800X3D", 8, 16, 1, vec![All, OnePerCore], (All, Why::Even)),
            ("3700X", 8, 16, 2, vec![All, OnePerCore], (All, Why::SmallBlocks)),
            ("14900K", 24, 32, 1, vec![All, Fast, OnePerCore], (All, Why::Hybrid)),
            ("5600X", 6, 12, 1, vec![All, OnePerCore], (All, Why::Even)),
            ("laptop", 4, 8, 1, vec![All, OnePerCore], (All, Why::Even)),
            ("old", 4, 4, 1, vec![All], (All, Why::Even)),
            ("ultra", 16, 22, 2, vec![All, Fast, OnePerCore], (All, Why::Hybrid)),
            ("7970X", 48, 96, 6, vec![All, OneBlock, OnePerCore], (OneBlock, Why::TwoBlocks)),
        ] {
            let c = cpu(n);
            assert_eq!((c.cores.len(), c.threads(), c.blocks.len(), c.choices(), c.advice()), (cores, threads, blocks, choices, advice), "{n}");
        }
        assert_eq!(["7950X3D", "9950X3D2", "9950X", "7950X", "7970X", "7800X3D", "14900K"].map(|n| cpu(n).parks()), [true, true, true, false, false, false, false]);
        assert!(cpu("7800X3D").blocks[0].stacked && !cpu("14900K").blocks[0].stacked && !cpu("9950X").blocks[0].stacked);
    }
    #[test]
    fn the_ids_of_a_choice() {
        let x3d = cpu("7950X3D");
        assert_eq!(x3d.ids(Choice::Stacked), (256..272).collect::<Vec<_>>());
        assert_eq!(x3d.ids(Choice::OneBlock), (272..288).collect::<Vec<_>>(), "the faster cores, for games that do not care for cache");
        assert_eq!(x3d.ids(Choice::OnePerCore), (256..288).step_by(2).collect::<Vec<_>>());
        assert!(x3d.ids(Choice::All).is_empty() && x3d.ids(Choice::Fast).is_empty(), "a rule made on another processor asks for nothing");
        assert_eq!(cpu("9950X").ids(Choice::OneBlock), (256..272).collect::<Vec<_>>());
        assert_eq!(cpu("14900K").ids(Choice::Fast), (256..272).collect::<Vec<_>>());
        assert_eq!(cpu("ultra").ids(Choice::Fast).len(), 12);
        // the fifth CCD of this one is in the second group of Windows
        let big = cpu("7970X");
        assert_eq!((big.ids(Choice::OnePerCore).len(), big.cores[32].threads[0]), (48, (320, 1, 0)));
    }
    #[test]
    fn cores_for_interrupts() {
        let masks = |n: &str| cpu(n).spare().map(|s| s.map(Core::mask));
        assert_eq!(masks("5600X"), Some([1 << 10, 1 << 8]));
        assert_eq!(masks("7950X3D"), Some([1 << 14, 1 << 12]), "in the block that is awake during a game");
        assert_eq!(masks("14900K"), Some([1 << 14, 1 << 12]), "fast ones");
        assert_eq!((masks("laptop"), masks("old")), (None, None));
        assert!(masks("7970X").is_some_and(|m| m.iter().all(|m| *m > 1 && m.count_ones() == 1)));
    }
    #[test]
    fn this_processor() {
        let c = read().unwrap();
        assert_eq!(c.threads(), std::thread::available_parallelism().unwrap().get());
        assert!(c.blocks.iter().map(|b| b.cores).sum::<usize>() == c.cores.len() && c.blocks[0].mb > 0 && !c.name.is_empty(), "{c:?}");
        eprintln!("{} {} cores {:?} own speed {}", c.name, c.cores.len(), c.blocks, c.own_speed);
    }
}
