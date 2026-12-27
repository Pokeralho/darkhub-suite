//! The timings of the memory, for who wants to go beyond the ready profile. A timing is a time: here each one is kept in
//! nanoseconds and turned into clocks of the chosen speed. Starting points from kits sold at 1.35 V and from the DDR4 OC
//! Guide of MemTestHelper; the goals depend on the chip that is on the module.
use crate::know::Say;

pub struct Chip {
    pub name: Say,
    five: bool,
    /// tCL, tRCD and tRAS to aim at (ns); tRP is the same as tRCD.
    goal: [f32; 3],
    /// tRFC to aim at (ns). 0: not known, and the board decides.
    rfc: f32,
    /// For daily use, with air over the modules.
    pub volts: f32,
}
const DDR4: [f32; 3] = [16.0 / 1.8, 19.0 / 1.8, 39.0 / 1.8];
/// What about any kit sold as 3600 CL18 does.
const SAFE: [f32; 3] = [18.0 / 1.8, 22.0 / 1.8, 42.0 / 1.8];
const HYNIX5: [f32; 3] = [30.0 / 3.0, 38.0 / 3.0, 96.0 / 3.0];
const DDR5: [f32; 3] = [36.0 / 3.0, 36.0 / 3.0, 96.0 / 3.0];
static CHIPS: [Chip; 9] = [
    Chip { name: ["Não sei", "I do not know"], five: false, goal: SAFE, rfc: 0.0, volts: 1.35 },
    Chip { name: ["Samsung B-die (8 Gb)", "Samsung B-die (8 Gb)"], five: false, goal: [8.75, 8.75, 21.25], rfc: 180.0, volts: 1.45 },
    Chip { name: ["Hynix DJR (8 Gb)", "Hynix DJR (8 Gb)"], five: false, goal: DDR4, rfc: 260.0, volts: 1.45 },
    Chip { name: ["Hynix CJR ou AFR (8 Gb)", "Hynix CJR or AFR (8 Gb)"], five: false, goal: DDR4, rfc: 280.0, volts: 1.40 },
    Chip { name: ["Micron Rev. E (8 Gb) ou B (16 Gb)", "Micron Rev. E (8 Gb) or B (16 Gb)"], five: false, goal: DDR4, rfc: 310.0, volts: 1.45 },
    Chip { name: ["Samsung, exceto B-die (8 Gb)", "Samsung, other than B-die (8 Gb)"], five: false, goal: SAFE, rfc: 340.0, volts: 1.35 },
    Chip { name: ["Não sei", "I do not know"], five: true, goal: DDR5, rfc: 0.0, volts: 1.35 },
    Chip { name: ["Hynix A-die ou M-die (16 Gb)", "Hynix A-die or M-die (16 Gb)"], five: true, goal: HYNIX5, rfc: 520.0 / 3.0, volts: 1.40 },
    Chip { name: ["Hynix M-die (24 Gb)", "Hynix M-die (24 Gb)"], five: true, goal: HYNIX5, rfc: 0.0, volts: 1.40 },
];
/// The first one is "I do not know".
pub fn chips(five: bool) -> Vec<&'static Chip> {
    CHIPS.iter().filter(|c| c.five == five).collect()
}
pub fn speeds(five: bool) -> &'static [u32] {
    if five { &[4800, 5200, 5600, 6000, 6400, 7200, 8000] } else { &[2133, 2400, 2667, 2933, 3200, 3466, 3600, 3800, 4000] }
}

/// Time of so many clocks at this speed (MT/s), in ns: what a CL is really worth.
pub fn ns(clocks: u32, speed: u32) -> f32 {
    clocks as f32 * 2000.0 / speed.max(1) as f32
}
fn clocks(ns: f32, speed: u32) -> u32 {
    (ns * speed as f32 / 2000.0 - 0.02).ceil() as u32
}
/// Boards round an odd CL up by themselves (Gear Down on DDR4; DDR5 has no odd ones).
fn even(n: u32) -> u32 {
    n.next_multiple_of(2)
}

pub struct Row {
    pub name: &'static str,
    pub start: String,
    pub goal: String,
    pub why: Say,
}
/// In the order to change them. `kit`: speed and CL that the modules were sold for; `am4`: it does not let tREFI be changed.
pub fn rows(chip: &Chip, speed: u32, kit: Option<(u32, u32)>, am4: bool) -> Vec<Row> {
    let safe = if chip.five { DDR5 } else { SAFE };
    let of = |t: [f32; 3]| [even(clocks(t[0], speed)), clocks(t[1], speed), clocks(t[2], speed)];
    let (mut a, z) = (of(safe), of(chip.goal));
    // what the kit promises, be it slow or fast, is the place to start
    if let Some((s, cl)) = kit {
        a[0] = even(clocks(ns(cl, s), speed));
        // a slow kit has the other two at least as slow as its CL
        a[1] = a[1].max(a[0]);
    }
    let z = [z[0].min(a[0]), z[1].min(a[1]), z[2].min(a[2])];
    let row = |name, start: String, goal: String, why| Row { name, start, goal, why };
    let n = |v: u32| v.to_string();
    let auto = || "Auto".to_string();
    let mut l = vec![];
    if !chip.five {
        l.push(row("tRRDS / tRRDL / tFAW", "6 / 6 / 24".into(), "4 / 6 / 16".into(), ["Quantas linhas abrem de uma vez. Ganho bom e quase sem risco: comece por elas.", "How many rows open at once. A good gain with hardly any risk: start with them."]));
        l.push(row("tWR / tRTP", "20 / 10".into(), "16 / 8".into(), ["Espera depois de gravar e de ler. O tWR é o dobro do tRTP.", "The wait after a write and a read. tWR is twice tRTP."]));
    }
    // 350 ns is the standard of a chip of 8 Gb; one of 16 Gb is sold for 550, and only the good ones here do less
    l.push(row("tRFC", if chip.five || chip.rfc == 0.0 { auto() } else { n(clocks(350.0, speed)) }, if chip.rfc > 0.0 { n(clocks(chip.rfc, speed)) } else { auto() }, ["Tempo parado para a memória se renovar. O que mais rende, e depende do chip.", "Time stopped while the memory refreshes. The one that gives the most, and it depends on the chip."]));
    l.push(row("tCL (CL)", n(a[0]), n(z[0]), ["Ciclos até o dado chegar. Só baixa bem com mais tensão.", "Clocks until the data arrives. It only goes down well with more voltage."]));
    l.push(row("tRCD / tRP", format!("{0} / {0}", a[1]), format!("{0} / {0}", z[1]), ["Abrir e fechar uma linha. Mais tensão quase não ajuda aqui.", "Opening and closing a row. More voltage hardly helps here."]));
    l.push(row("tRAS", n(a[2]), n(z[2]), ["Quanto uma linha fica aberta. Pouco ganho: deixe para o fim.", "How long a row stays open. Little gain: leave it for the end."]));
    l.push(row("tRC", n(a[1] + a[2]), n(z[1] + z[2]), ["Sempre tRAS + tRP.", "Always tRAS + tRP."]));
    if !am4 {
        l.push(row("tREFI", auto(), "32768".into(), ["Tempo entre renovações: aqui, maior é melhor. Só com a memória abaixo de 50 °C.", "Time between refreshes: here higher is better. Only with the memory below 50 °C."]));
    }
    l
}
/// How far a CL is at this speed: 0 as sold or safe, 1 up to the goal, 2 beyond it.
pub fn reach(chip: &Chip, speed: u32, kit: Option<(u32, u32)>, cl: u32) -> usize {
    let r = rows(chip, speed, kit, true);
    let of = |goal: bool| r.iter().find(|r| r.name == "tCL (CL)").and_then(|r| if goal { &r.goal } else { &r.start }.parse::<u32>().ok()).unwrap_or(0);
    if cl >= of(false) { 0 } else if cl >= of(true) { 1 } else { 2 }
}

pub const STEPS: &[Say] = &[
    ["Ligue o perfil do kit e teste. Se só quer FPS sem trabalho, pare aqui: daqui em diante o ganho é pequeno.", "Turn on the profile of the kit and test. If you only want FPS with no work, stop here: from here on the gain is small."],
    ["Deixe a tensão fixa e ache a velocidade mais alta que fica estável, sem passar do limite da tabela.", "Keep the voltage fixed and find the highest speed that is stable, without going over the limit of the table."],
    ["Siga a ordem da tabela, de cima para baixo, com um timing por vez. Anote o último conjunto que passou no teste.", "Follow the order of the table, from top to bottom, one timing at a time. Write down the last set that passed the test."],
    ["Teste a cada mudança, por uma hora ou mais. Um erro só já reprova: ele vira arquivo corrompido depois.", "Test at each change, for an hour or more. A single error fails it: it becomes a corrupted file later."],
    ["Não ligou? Espere: a placa costuma voltar sozinha. Se não voltar, limpe a CMOS, como mostra a aba BIOS.", "It did not start? Wait: the board usually goes back by itself. If it does not, clear the CMOS, as the BIOS tab shows."],
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_same_time_at_any_speed() {
        let get = |l: &[Row], n: &str| l.iter().find(|r| r.name.starts_with(n)).map(|r| (r.start.clone(), r.goal.clone())).unwrap();
        let p = |a: &str, b: &str| (a.to_string(), b.to_string());
        let four = chips(false);
        let l = rows(four[0], 3600, None, true);
        assert_eq!([get(&l, "tCL"), get(&l, "tRCD"), get(&l, "tRAS"), get(&l, "tRFC")], [p("18", "18"), p("22 / 22", "22 / 22"), p("42", "42"), p("Auto", "Auto")]);
        assert!(l.last().is_some_and(|r| r.name == "tRC" && r.start == "64" && r.goal == "64"));
        assert!(l.iter().all(|r| r.name != "tREFI"), "AM4 does not have it");
        let djr = rows(four[2], 3600, None, true);
        assert_eq!([get(&djr, "tCL"), get(&djr, "tRCD"), get(&djr, "tRAS"), get(&djr, "tRFC")], [p("18", "16"), p("22 / 22", "19 / 19"), p("42", "39"), p("630", "468")]);
        // a simple kit starts from its own time, and is not asked for what only good chips do
        assert_eq!(get(&rows(four[0], 2667, Some((2400, 15)), true), "tCL"), p("18", "14"));
        let slow = rows(four[0], 2667, Some((2666, 19)), true);
        assert_eq!([get(&slow, "tCL").0, get(&slow, "tRCD").0, slow.last().unwrap().start.clone()], ["20", "20 / 20", "52"]);
        let b = rows(four[1], 3200, None, false);
        assert_eq!([get(&b, "tCL"), get(&b, "tRFC"), get(&b, "tREFI")], [p("16", "14"), p("560", "288"), p("Auto", "32768")]);
        // a kit sold at 3600 CL16 starts from there
        assert_eq!(get(&rows(four[0], 3600, Some((3600, 16)), true), "tCL"), p("16", "16"));
        let five = chips(true);
        assert_eq!(get(&rows(five[1], 6000, None, false), "tCL"), p("36", "30"));
        assert_eq!(get(&rows(five[1], 6000, None, false), "tRFC"), p("Auto", "520"));
        assert_eq!((ns(16, 3200), ns(30, 6000)), (10.0, 10.0));
        assert_eq!([18, 16, 14].map(|cl| reach(four[2], 3600, None, cl)), [0, 1, 2]);
        for five in [false, true] {
            for c in chips(five) {
                assert!(c.volts <= 1.45);
                for s in speeds(five) {
                    for r in rows(c, *s, None, false) {
                        let v = |x: &str| x.split(" / ").next().unwrap().parse::<u32>().ok();
                        assert!(r.name == "tREFI" || v(&r.start).zip(v(&r.goal)).is_none_or(|(a, z)| z <= a), "{} {s} {}", c.name[1], r.name);
                    }
                }
            }
        }
    }
}
