//! The disks of this PC, and how the person wants one of them to be. Nothing here writes: `script` gives what diskpart is to do.
use std::fmt::Write as _;

pub const MB: u64 = 1 << 20;
pub const GB: u64 = 1 << 30;
/// The image takes some 20 GB, and Windows needs room for its updates.
pub const LEAST: u64 = 32 * GB;
pub const EFI: u64 = 300 * MB;
const MSR: u64 = 16 * MB;
pub const RECOVERY: u64 = 1024 * MB;
/// An older disk cannot say where something after this begins.
const MBR_END: u64 = 2048 * GB;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Efi,
    Msr,
    Recovery,
    Data,
    Other,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Part {
    pub n: u32,
    pub at: u64,
    pub size: u64,
    pub kind: Kind,
    /// Empty: Windows cannot read it.
    pub fs: String,
    pub label: String,
    pub used: Option<u64>,
    pub windows: bool,
    /// By BitLocker.
    pub locked: bool,
    /// The least Windows says it can be: files that cannot move stay where they are.
    pub floor: u64,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Disk {
    pub n: u32,
    pub name: String,
    pub serial: String,
    pub size: u64,
    /// None: never used.
    pub gpt: Option<bool>,
    pub usb: bool,
    pub parts: Vec<Part>,
}
impl Disk {
    /// Where a partition can begin and has to end.
    pub fn room(&self) -> (u64, u64) {
        (MB, self.size.saturating_sub(MB) / MB * MB)
    }
    pub fn efi(&self) -> Option<&Part> {
        self.parts.iter().find(|p| p.kind == Kind::Efi)
    }
    /// The same disk with the same things in it: asked again right before anything is erased.
    pub fn same(&self, now: &Self) -> bool {
        let places = |d: &Self| d.parts.iter().map(|p| (p.n, p.at, p.size, p.kind)).collect::<Vec<_>>();
        (self.n, &self.serial, &self.name, self.size, self.gpt, places(self)) == (now.n, &now.serial, &now.name, now.size, now.gpt, places(now))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    Efi,
    Msr,
    Windows,
    Recovery,
    Data,
}

#[derive(Clone, PartialEq, Debug)]
pub enum What {
    /// It stays, with what is in it: its place in `Disk::parts`. Smaller than it was: it gave room to another.
    Old(usize),
    New(Role, String),
    Free,
}
#[derive(Clone, PartialEq, Debug)]
pub struct Seg {
    pub at: u64,
    pub size: u64,
    pub what: What,
}
impl Seg {
    pub fn is(&self, r: Role) -> bool {
        matches!(&self.what, What::New(x, _) if *x == r)
    }
}

/// The disk as it is going to be.
#[derive(Clone, PartialEq, Debug)]
pub struct Layout {
    /// All of it is erased, with the table of partitions.
    pub wipe: bool,
    /// Without UEFI: a table of the old kind.
    pub bios: bool,
    pub segs: Vec<Seg>,
}

fn down(n: u64) -> u64 {
    n / MB * MB
}
fn up(n: u64) -> u64 {
    n.div_ceil(MB) * MB
}

impl Layout {
    /// The disk as it is today.
    pub fn of(d: &Disk) -> Self {
        let mut l = Self { wipe: false, bios: false, segs: d.parts.iter().enumerate().map(|(i, p)| Seg { at: p.at, size: p.size, what: What::Old(i) }).collect() };
        l.fill(d);
        l
    }

    /// To divide by hand. A disk with nothing on it, or with the old table, begins empty with a new one.
    pub fn by_hand(d: &Disk) -> Self {
        if d.gpt == Some(true) && !d.parts.is_empty() {
            return Self::of(d);
        }
        let mut l = Self { wipe: true, bios: false, segs: vec![] };
        l.fill(d);
        l
    }

    /// The gaps between partitions become free space again, and what is next to each other is one.
    fn fill(&mut self, d: &Disk) {
        self.segs.retain(|s| s.what != What::Free);
        self.segs.sort_by_key(|s| s.at);
        let (mut at, end) = d.room();
        let mut free = vec![];
        for s in &self.segs {
            if s.at > at && down(s.at) > up(at) && down(s.at) - up(at) >= 8 * MB {
                free.push(Seg { at: up(at), size: down(s.at) - up(at), what: What::Free });
            }
            at = at.max(s.at + s.size);
        }
        if end > up(at) && end - up(at) >= 8 * MB {
            free.push(Seg { at: up(at), size: end - up(at), what: What::Free });
        }
        self.segs.extend(free);
        self.segs.sort_by_key(|s| s.at);
    }

    /// The whole disk for DarkOS. `system`: how much of it, the rest being a partition for files.
    pub fn whole(d: &Disk, bios: bool, system: Option<u64>) -> Self {
        let (at, mut end) = d.room();
        if bios {
            end = end.min(MBR_END);
        }
        let mut l = Self { wipe: true, bios, segs: vec![Seg { at, size: end.saturating_sub(at), what: What::Free }] };
        // too small a disk stays as one free space, which `trouble` refuses
        if end.saturating_sub(at) >= LEAST + RECOVERY + EFI + MSR {
            l.put_system(0, system.unwrap_or(u64::MAX), true);
        }
        if let Some(n) = l.segs.iter().position(|s| s.what == What::Free).filter(|_| l.system().is_some()) {
            l.segs[n].what = What::New(Role::Data, "Arquivos".into());
        }
        l
    }

    /// The least a free space must have for DarkOS.
    pub fn needs(&self, d: &Disk) -> u64 {
        LEAST + RECOVERY + if self.has_efi(d) { 0 } else { EFI + MSR }
    }
    fn has_efi(&self, d: &Disk) -> bool {
        !self.wipe && self.segs.iter().any(|s| matches!(s.what, What::Old(i) if d.parts[i].kind == Kind::Efi)) || self.segs.iter().any(|s| s.is(Role::Efi))
    }

    /// DarkOS in the free space `n`, `size` of it at most, with the small partitions that Windows needs around it.
    pub fn add_system(&mut self, d: &Disk, n: usize, size: u64) -> bool {
        if self.system().is_some() || self.segs.get(n).is_none_or(|s| s.what != What::Free || s.size < self.needs(d)) {
            return false;
        }
        let efi = !self.has_efi(d);
        self.put_system(n, size, efi);
        true
    }
    fn put_system(&mut self, n: usize, size: u64, efi: bool) {
        let Seg { mut at, size: all, .. } = self.segs.remove(n);
        let end = at + all;
        let mut new = vec![];
        let mut put = |size: u64, role, label: &str| {
            new.push(Seg { at, size, what: What::New(role, label.into()) });
            at += size;
        };
        let mut around = RECOVERY;
        if efi {
            put(EFI, Role::Efi, "System");
            around += EFI;
            if !self.bios {
                put(MSR, Role::Msr, "");
                around += MSR;
            }
        }
        let most = all - around;
        let size = down(size.clamp(LEAST.min(most), most));
        // less than this left over is of no use to anybody
        let size = if most - size < GB { most } else { size };
        put(size, Role::Windows, "DarkOS");
        put(RECOVERY, Role::Recovery, "Recovery");
        if end > at {
            new.push(Seg { at, size: end - at, what: What::Free });
        }
        self.segs.splice(n..n, new);
    }

    /// A partition for files in the free space `n`.
    pub fn add_data(&mut self, d: &Disk, n: usize, size: u64, label: &str) {
        if let Some(s) = self.segs.get_mut(n).filter(|s| s.what == What::Free) {
            s.size = down(size.clamp(GB.min(s.size), s.size));
            s.what = What::New(Role::Data, clean(label));
            self.fill(d);
        }
    }

    /// Deletes a partition, or takes back one that was going to be made. DarkOS goes with the small ones that came with it.
    pub fn remove(&mut self, d: &Disk, n: usize) {
        if self.segs[n].is(Role::Data) {
            self.segs[n].what = What::Free;
        } else if matches!(self.segs[n].what, What::New(..)) {
            self.segs.retain(|s| s.is(Role::Data) || !matches!(s.what, What::New(..)));
        } else {
            self.segs[n].what = What::Free;
        }
        self.fill(d);
    }

    /// How small the partition of files of another system can get: what is in it and some room to go on working.
    pub fn smallest(p: &Part) -> Option<u64> {
        (p.kind == Kind::Data && p.fs == "NTFS" && !p.locked).then_some(())?;
        let used = p.used?;
        Some(up(used + (used / 10).max(if p.windows { 15 * GB } else { 2 * GB }))).map(|s| s.max(up(p.floor))).filter(|s| *s < p.size)
    }
    /// Takes room from a partition that stays; it goes to the free space after it.
    pub fn shrink(&mut self, d: &Disk, n: usize, to: u64) {
        if let What::Old(i) = self.segs[n].what
            && let Some(least) = Self::smallest(&d.parts[i])
        {
            let whole = d.parts[i].size;
            let next = self.segs[n + 1..].iter().find(|s| s.what != What::Free).map_or(u64::MAX, |s| s.at);
            if next < d.parts[i].at + whole {
                return; // something is already going to be made there
            }
            // diskpart counts in megabytes
            let less = whole.saturating_sub(to.max(least)) / MB * MB;
            self.segs[n].size = whole - less;
            self.fill(d);
        }
    }

    pub fn system(&self) -> Option<&Seg> {
        self.segs.iter().find(|s| s.is(Role::Windows))
    }

    /// The partitions that are going to be erased.
    pub fn lost(&self, d: &Disk) -> Vec<usize> {
        (0..d.parts.len()).filter(|i| self.wipe || !self.segs.iter().any(|s| s.what == What::Old(*i))).collect()
    }

    /// DarkOS beside what is there: in the largest free space that is enough, or in room taken from the partition `from`.
    pub fn beside(d: &Disk, from: Option<usize>, size: u64) -> Option<Self> {
        let mut l = Self::of(d);
        let around = l.needs(d) - LEAST;
        let n = match from {
            Some(i) => {
                let n = l.segs.iter().position(|s| s.what == What::Old(i))?;
                l.shrink(d, n, d.parts[i].size.checked_sub(size + around)?);
                n + 1
            }
            None => l.segs.iter().enumerate().filter(|s| s.1.what == What::Free).max_by_key(|s| s.1.size)?.0,
        };
        l.add_system(d, n, if from.is_some() { u64::MAX } else { size }).then_some(l)
    }

    /// What is wrong with it, in words for the person. A layout that says something here is never applied.
    pub fn trouble(&self, d: &Disk) -> Option<&'static str> {
        let Some(s) = self.system() else { return Some("Escolha onde o DarkOS vai ficar.") };
        if s.size < LEAST {
            return Some("O DarkOS precisa de pelo menos 32 GB.");
        }
        if !self.bios && !self.has_efi(d) || !self.segs.iter().any(|s| s.is(Role::Recovery)) {
            return Some("Falta uma partição do sistema. Tire o DarkOS e coloque de novo.");
        }
        if !self.wipe && (self.bios || d.gpt != Some(true)) {
            return Some("Este disco usa uma tabela antiga. Só dá para instalar usando o disco inteiro.");
        }
        let (first, last) = d.room();
        let mut end = 0;
        for s in self.segs.iter().filter(|s| s.what != What::Free) {
            let new = matches!(s.what, What::New(..));
            if s.at < end || new && (s.at < first || s.at + s.size > last || s.at % MB != 0 || s.size % MB != 0) {
                return Some("As partições não cabem no disco. Comece de novo.");
            }
            end = s.at + s.size;
        }
        None
    }

    /// For diskpart, which stops at the first thing that goes wrong. What loses data comes last among what can be refused:
    /// Windows may not let a partition shrink, and until then nothing was erased.
    pub fn script(&self, d: &Disk, l: Letters) -> String {
        let mut o = format!("select disk {}\n", d.n);
        if self.wipe {
            o += if self.bios { "clean\nconvert mbr\n" } else { "clean\nconvert gpt\n" };
        } else {
            for s in &self.segs {
                if let What::Old(i) = s.what
                    && s.size < d.parts[i].size
                {
                    let less = (d.parts[i].size - s.size) / MB;
                    let _ = writeln!(o, "select partition {}\nshrink desired={less} minimum={less}", d.parts[i].n);
                }
            }
            for i in self.lost(d) {
                let _ = writeln!(o, "select partition {}\ndelete partition override", d.parts[i].n);
            }
        }
        for s in &self.segs {
            let What::New(role, label) = &s.what else { continue };
            let kind = match role {
                Role::Efi if !self.bios => "efi",
                Role::Msr => "msr",
                _ => "primary",
            };
            let _ = writeln!(o, "create partition {kind} size={} offset={}", s.size / MB, s.at / 1024);
            let label = clean(label);
            match role {
                Role::Msr => {}
                Role::Efi if self.bios => {
                    let _ = writeln!(o, "format quick fs=ntfs label=\"{label}\"\nactive\nassign letter={}", l.boot);
                }
                Role::Efi => {
                    let _ = writeln!(o, "format quick fs=fat32 label=\"{label}\"\nassign letter={}", l.boot);
                }
                Role::Windows => {
                    let _ = writeln!(o, "format quick fs=ntfs label=\"{label}\"\nassign letter={}", l.system);
                }
                Role::Recovery => {
                    let _ = writeln!(o, "format quick fs=ntfs label=\"{label}\"\nassign letter={}", l.recovery);
                }
                Role::Data => {
                    let _ = writeln!(o, "format quick fs=ntfs label=\"{label}\"");
                }
            }
        }
        if !self.segs.iter().any(|s| s.is(Role::Efi))
            && let Some(p) = d.efi()
        {
            let _ = writeln!(o, "select partition {}\nassign letter={}", p.n, l.boot);
        }
        o + "exit\n"
    }
    /// At the very end, when nothing else goes in the recovery partition: Windows hides it.
    pub fn hide_recovery(&self, l: Letters) -> String {
        let id = if self.bios { "set id=27 override" } else { "set id=de94bba4-06d1-4d40-a16a-bfd50179d6ac override\ngpt attributes=0x8000000000000001" };
        format!("select volume {}\n{id}\nremove letter={}\nexit\n", l.recovery, l.recovery)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Letters {
    pub boot: char,
    pub system: char,
    pub recovery: char,
}

/// It goes between quotes in a script of diskpart.
pub fn clean(label: &str) -> String {
    let s: String = label.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).take(24).collect();
    if s.trim().is_empty() { "Arquivos".into() } else { s.trim().into() }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    const L: Letters = Letters { boot: 'S', system: 'W', recovery: 'R' };

    pub fn part(n: u32, at: u64, size: u64, kind: Kind, used: u64) -> Part {
        Part { n, at, size, kind, fs: if kind == Kind::Data { "NTFS".into() } else { String::new() }, label: String::new(), used: (kind == Kind::Data).then_some(used), windows: kind == Kind::Data && n == 3, locked: false, floor: 0 }
    }
    /// A PC with Windows in 500 GB, as its maker left it: the partition of the system does not end at a whole megabyte.
    pub fn pc() -> Disk {
        let win = 100 * MB + 16 * MB + MB;
        let size = 400 * GB + 512 * 7;
        let rec = up(win + size);
        Disk { n: 0, name: "SSD".into(), serial: "A1".into(), size: 500 * GB + 12345, gpt: Some(true), usb: false, parts: vec![part(1, MB, 100 * MB, Kind::Efi, 0), part(2, 101 * MB, 16 * MB, Kind::Msr, 0), part(3, win, size, Kind::Data, 90 * GB), part(4, rec, 700 * MB, Kind::Recovery, 0)] }
    }
    fn sound(l: &Layout, d: &Disk) {
        assert_eq!(l.trouble(d), None, "{l:#?}");
        let mut end = 0;
        for s in &l.segs {
            assert!(s.at >= end && s.at + s.size <= d.size, "{l:#?}");
            end = s.at + s.size;
        }
    }

    #[test]
    fn the_whole_disk() {
        let d = pc();
        let l = Layout::whole(&d, false, None);
        sound(&l, &d);
        assert_eq!(l.lost(&d), [0, 1, 2, 3]);
        let s = l.script(&d, L);
        assert!(s.starts_with("select disk 0\nclean\nconvert gpt\ncreate partition efi size=300 offset=1024\n"), "{s}");
        assert!(!s.contains("select partition") && s.contains("fs=ntfs label=\"DarkOS\"\nassign letter=W"), "{s}");
        // nothing of the disk is left out
        assert!(d.size - l.segs.last().map(|s| s.at + s.size).unwrap() < 2 * MB + MB);
        let l = Layout::whole(&d, false, Some(120 * GB));
        sound(&l, &d);
        assert_eq!(l.system().unwrap().size, 120 * GB);
        assert!(l.segs.last().unwrap().is(Role::Data));
    }

    #[test]
    fn an_old_pc_gets_four_partitions_and_no_more_than_two_terabytes() {
        let d = Disk { size: 4000 * GB, ..pc() };
        let l = Layout::whole(&d, true, Some(100 * GB));
        sound(&l, &d);
        assert_eq!(l.segs.len(), 4);
        assert!(l.segs.iter().all(|s| s.at + s.size <= MBR_END));
        let s = l.script(&d, L);
        assert!(s.contains("convert mbr") && s.contains("active") && !s.contains("partition msr") && !s.contains("partition efi"), "{s}");
        assert!(l.hide_recovery(L).contains("set id=27"));
    }

    #[test]
    fn beside_windows_nothing_is_erased() {
        let d = pc();
        let free = Layout::beside(&d, None, 60 * GB).unwrap();
        sound(&free, &d);
        assert!(free.lost(&d).is_empty() && free.system().unwrap().size == 60 * GB);
        let l = Layout::beside(&d, Some(2), 150 * GB).unwrap();
        sound(&l, &d);
        assert!(l.lost(&d).is_empty());
        assert!(l.system().unwrap().size.abs_diff(150 * GB) < 4 * MB);
        let s = l.script(&d, L);
        assert!(!s.contains("clean") && !s.contains("delete") && !s.contains("partition efi"), "{s}");
        assert!(s.starts_with("select disk 0\nselect partition 3\nshrink desired=") && s.contains("select partition 1\nassign letter=S"), "{s}");
        // more than it has to give
        assert!(Layout::beside(&d, Some(2), 390 * GB).is_none_or(|l| l.trouble(&d).is_none() && l.segs[2].size >= 90 * GB));
        // BitLocker: Windows PE sees nothing of it
        let mut locked = pc();
        locked.parts[2].locked = true;
        assert!(Layout::beside(&locked, Some(2), 60 * GB).is_none());
    }

    #[test]
    fn by_hand() {
        let d = pc();
        let mut l = Layout::of(&d);
        assert!(l.trouble(&d).is_some());
        l.remove(&d, 2); // Windows
        let n = l.segs.iter().position(|s| s.what == What::Free).unwrap();
        assert!(l.add_system(&d, n, 200 * GB) && !l.add_system(&d, n, 200 * GB));
        let n = l.segs.iter().position(|s| s.what == What::Free).unwrap();
        l.add_data(&d, n, 50 * GB, "Jogos\"\nclean");
        sound(&l, &d);
        assert_eq!(l.lost(&d), [2]);
        let s = l.script(&d, L);
        assert!(s.contains("select partition 3\ndelete partition override") && s.contains("label=\"Jogosclean\"") && !s.contains("\nclean\n"), "{s}");
        // taking DarkOS back leaves the data partition and gives the room back
        let at = l.segs.iter().position(|s| s.is(Role::Windows)).unwrap();
        l.remove(&d, at);
        assert!(l.system().is_none() && l.segs.iter().any(|s| s.is(Role::Data)) && !l.segs.iter().any(|s| s.is(Role::Recovery)));
    }

    /// Without the partition that starts the other system, DarkOS brings its own.
    #[test]
    fn by_hand_on_an_empty_disk_or_an_old_table() {
        let new = Disk { parts: vec![], gpt: None, ..pc() };
        let old = Disk { gpt: Some(false), ..pc() };
        for d in [&new, &old] {
            let mut l = Layout::by_hand(d);
            assert!(l.wipe && l.segs.len() == 1 && l.trouble(d).is_some());
            l.add_data(d, 0, 100 * GB, "Jogos");
            assert!(l.add_system(d, 1, 200 * GB));
            sound(&l, d);
            assert_eq!(l.trouble(d), None);
            assert_eq!(l.lost(d).len(), d.parts.len());
            let s = l.script(d, Letters { boot: 'S', system: 'W', recovery: 'R' });
            assert!(s.contains("clean\nconvert gpt\n") && !s.contains("delete partition") && s.contains("create partition efi"));
        }
        assert!(!Layout::by_hand(&pc()).wipe);
    }
    #[test]
    fn a_disk_without_efi_gets_one() {
        let d = pc();
        let mut l = Layout::of(&d);
        l.remove(&d, 0);
        let n = l.segs.len() - 1;
        assert!(l.add_system(&d, n, 60 * GB));
        sound(&l, &d);
        let s = l.script(&d, L);
        assert!(s.contains("create partition efi") && s.matches("assign letter=S").count() == 1, "{s}");
    }

    #[test]
    fn a_disk_of_the_old_kind_or_too_small_is_not_shared() {
        let mut d = pc();
        d.gpt = Some(false);
        assert!(Layout::beside(&d, None, 60 * GB).is_none_or(|l| l.trouble(&d).is_some()));
        let d = Disk { size: 20 * GB, parts: vec![], gpt: None, ..pc() };
        assert!(Layout::whole(&d, false, None).trouble(&d).is_some());
        // every size gives a sound disk or a refusal, never a wrong one
        for size in (1..90).map(|n| n * GB + n * 777) {
            let d = Disk { size, parts: vec![], gpt: None, ..pc() };
            let l = Layout::whole(&d, false, Some(40 * GB));
            assert!(l.trouble(&d).is_some() == (size < 34 * GB) || size < 35 * GB, "{size}");
        }
    }

    #[test]
    fn a_disk_that_changed_is_another_disk() {
        let (a, mut b) = (pc(), pc());
        assert!(a.same(&b));
        b.parts[2].size -= MB;
        assert!(!a.same(&b));
    }
}
