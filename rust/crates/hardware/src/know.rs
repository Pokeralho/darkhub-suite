//! What is known about overclocking each family of parts: where to start, where to stop, and what never to do. From the
//! makers' own documents, or from several tests that agree; `chips.rs` holds the numbers. A part that is not here has no
//! numbers at all: those of another one can do harm.
use crate::chips::{CARDS, MEMORIES, PROCESSORS};
use regex::Regex;

pub type Say = [&'static str; 2];
pub struct Line {
    pub what: Say,
    pub start: Say,
    pub most: Say,
    pub why: Say,
}
/// Of the sliders, in MHz: the memory as Afterburner counts it.
#[derive(Clone, Copy)]
pub struct Limits {
    pub core_start: i32,
    pub core_most: i32,
    pub memory_start: i32,
    pub memory_most: i32,
}
pub struct Family {
    pub name: Say,
    /// Over the name that the part gives itself.
    pub fits: &'static str,
    /// What can and cannot be changed on it.
    pub can: &'static [Say],
    pub lines: &'static [Line],
    pub never: &'static [Say],
    pub tune: Option<Limits>,
}

/// The first that fits: the exceptions come before the rule.
fn find(l: &'static [Family], name: &str) -> Option<&'static Family> {
    l.iter().find(|f| Regex::new(f.fits).is_ok_and(|r| r.is_match(name)))
}
/// Of a laptop: the maker of it already chose the power, and the numbers of a desktop card do not hold.
pub fn card(name: &str, laptop: bool) -> Option<&'static Family> {
    // "GTX 980M", "RX 6800S": the older ones only say it with a letter
    let mobile = Regex::new(r"Laptop|Max-Q|X \d{3,4}[MS]\b").is_ok_and(|r| r.is_match(name));
    (!laptop && !mobile).then(|| find(CARDS, name)).flatten()
}
pub fn processor(name: &str) -> Option<&'static Family> {
    find(PROCESSORS, name)
}
/// The highest temperature (°C) that its maker lets it work at. Of the ones with two, by model, the higher.
pub fn hottest(name: &str) -> Option<f32> {
    let l = processor(name)?.lines.iter().find(|l| l.what[1] == "Top temperature")?;
    Regex::new(r"(\d+) °C").ok()?.captures_iter(l.most[1]).filter_map(|c| c[1].parse().ok()).reduce(f32::max)
}
/// Curve Optimizer came with Zen 3.
pub fn curve(name: &str) -> bool {
    Regex::new(r"Ryzen \d (PRO )?[5789]\d{3}").is_ok_and(|r| r.is_match(name))
}
/// No PBO: before Zen 2, and the first ones with 3D cache.
pub fn fixed(name: &str) -> bool {
    Regex::new(r"Ryzen \d (PRO )?([12]\d{3}|5\d{3}X3D)").is_ok_and(|r| r.is_match(name))
}
/// By the kind of memory and by who drives it: the limits of the controller are of the processor.
pub fn memory(kind: &str, cpu: &str) -> Option<&'static Family> {
    find(MEMORIES, &format!("{} {cpu}", kind.split_whitespace().next().unwrap_or_default()))
}

/// What the person wants from the part.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Setup {
    /// A first step, with hardly anything to lose.
    Light,
    /// The suggestion: what is worth it with little to lose.
    #[default]
    Ideal,
    /// More of it, with a test after each change.
    More,
    /// The ceiling of every setting: for who goes there one step at a time.
    Most,
    /// Less voltage: cooler and quieter, with about the same FPS.
    Less,
}
/// What to change in each one, and to how much. Empty: this family has no such thing. The speed of the memory is not here:
/// `goal` works it out from the modules of this PC.
pub fn setup(f: &'static Family, s: Setup) -> Vec<(Say, Say)> {
    const NOTHING: [&str; 10] = ["no checked number", "the one of the maker", "the ones of Intel", "performance mode", "Intel Default Settings", "leave it alone", "the normal one", "0%", "0", "no checked limit"];
    // what goes to its limit, and what stays at its start
    let (most, start): (&[&str], &[&str]) = match s {
        Setup::Light => (&[], &["Voltage", "Curve Optimizer", "Undervolt", "Intel 200S Boost", "Power limit"]),
        Setup::Most => (&["Memory", "Core", "Power limit", "Power limit (PL1 / PL2)", "Boost Clock Override", "PBO limits (PPT, TDC, EDC)", "Intel 200S Boost", "Integrated graphics clock", "Power of the 65 W models", "Voltage", "Curve Optimizer", "Undervolt", "All-core clock", "Core performance", "SoC voltage", "VCCSA voltage"], &[]),
        Setup::Ideal => (&[], &["Voltage", "Memory", "Core", "Core performance", "Curve Optimizer", "Undervolt", "Intel 200S Boost", "Integrated graphics clock", "Power limit"]),
        Setup::More => (&["Memory", "Core", "Power limit", "Boost Clock Override", "PBO limits (PPT, TDC, EDC)", "Intel 200S Boost", "Integrated graphics clock", "Power of the 65 W models"], &["Voltage", "Curve Optimizer", "Undervolt", "All-core clock", "Core performance"]),
        Setup::Less => (&["Voltage", "Curve Optimizer"], &["Undervolt"]),
    };
    let memory = |v: Say| ["DDR", "XMP", "Gbps"].iter().any(|w| v[1].contains(w)) && !v[1].contains("Gbps");
    let l: Vec<_> = f.lines.iter().filter_map(|l| {
        let v = if most.contains(&l.what[1]) { l.most } else if start.contains(&l.what[1]) { l.start } else { return None };
        // the lightest step is half of the usual start
        let v = match (s, v[1]) {
            (Setup::Light, "-10") => ["-5", "-5"],
            (Setup::Light, "-25 mV") => ["-10 mV", "-10 mV"],
            _ => v,
        };
        (!NOTHING.contains(&v[1]) && !memory(v)).then_some((l.what, v))
    }).collect();
    // only what the first one already has is not another choice
    let new = s != Setup::More || f.lines.iter().any(|l| most.contains(&l.what[1]) && l.most[1] != l.start[1] && !memory(l.most) && !["the one of the maker", "the ones of AMD"].contains(&l.most[1]));
    let same = s == Setup::Light && l == setup(f, Setup::Ideal);
    // the voltage of the controller only serves the memory: alone it is no overclock
    let only_volts = l.iter().all(|x| x.0[1].ends_with("SoC voltage") || x.0[1].starts_with("VCCSA"));
    if new && !same && !only_volts { l } else { vec![] }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Goal {
    /// The ready profile of the kit (XMP, DOCP, EXPO), at this speed.
    Profile(u32),
    /// Over what the kit was sold for: it may not take it.
    Beyond(u32),
    Done,
}
/// The speed where this processor and this kind of memory work best.
pub fn aim(f: &Family) -> Option<u32> {
    let l = f.lines.iter().find(|l| l.what[1] == "Speed")?;
    let four = Regex::new(r"\b\d{4}\b").unwrap();
    [l.start[1], l.most[1]].iter().find_map(|s| four.find(s)?.as_str().parse().ok())
}
/// The speed to aim at with the modules that are in this PC. `now` and `sold` in MT/s.
pub fn goal(f: &Family, now: u32, sold: u32, modules: usize, mixed: bool) -> Goal {
    let four = Regex::new(r"\b\d{4}\b").unwrap();
    let speed = f.lines.iter().find(|l| l.what[1] == "Speed");
    let of = |s: &str| four.find_iter(s).map(|m| m.as_str().parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    let most = speed.map(|l| of(l.most[1])).unwrap_or_default();
    if now + 50 < sold {
        let to = most.last().map_or(sold, |m| sold.min(*m));
        return if now + 50 < to { Goal::Profile(to) } else { Goal::Done };
    }
    let (Some(aim), five) = (aim(f), f.name[1].starts_with("DDR5")) else { return Goal::Done };
    let hard = modules > 2 || mixed;
    if now + 50 >= aim || (five && hard) {
        return Goal::Done;
    }
    let steps: &[u32] = if five { &[4800, 5200, 5600, 6000, 6400] } else { &[2133, 2400, 2667, 2933, 3200, 3466, 3600] };
    let above: Vec<u32> = steps.iter().copied().filter(|s| *s > now + 50 && *s <= aim).collect();
    above.get(usize::from(!hard)).or(above.last()).map_or(Goal::Done, |s| Goal::Beyond(*s))
}

pub const CARD_STEPS: &[Say] = &[
    ["Atualize o driver e anote a pontuação do Benchmark de GPU como está agora.", "Update the driver and write down the score of the GPU benchmark as it is now."],
    ["Suba só o núcleo, 15 MHz por vez, e rode 5 minutos do teste de estresse a cada passo.", "Raise only the core, 15 MHz at a time, and run 5 minutes of the stress test at each step."],
    ["Travou, piscou ou apareceram pontos coloridos? Volte dois passos: esse é o seu limite.", "It crashed, flickered or showed coloured dots? Go back two steps: that is your limit."],
    ["Agora a memória, 100 MHz por vez. Quando a pontuação parar de subir, volte 100, mesmo sem travar.", "Now the memory, 100 MHz at a time. When the score stops rising, go back 100, even with no crash."],
    ["Jogue uma ou duas horas com os dois valores juntos antes de ligar \"Aplicar ao abrir\".", "Play one or two hours with both values together before turning on \"Apply when it opens\"."],
];
pub const CPU_STEPS: &[Say] = &[
    ["Veja a temperatura no teste do processador primeiro. Passou de 85 °C? O ganho está em resfriar melhor.", "See the temperature in the processor test first. Over 85 °C? The gain is in better cooling."],
    ["Anote os valores atuais da BIOS, ou salve um perfil nela, antes de mudar qualquer coisa.", "Write down the current values of the BIOS, or save a profile in it, before changing anything."],
    ["Mude um ajuste só, comece pelo valor da coluna \"Comece com\", salve e entre no Windows.", "Change one setting only, start with the value of the \"Start with\" column, save and enter Windows."],
    ["Rode 10 minutos do teste do processador e jogue. Curva negativa costuma falhar parada, não em carga: deixe o PC ocioso um tempo.", "Run 10 minutes of the processor test and play. A negative curve usually fails when idle, not under load: leave the PC idle for a while."],
    ["Reiniciou sozinho ou deu tela azul? Volte um passo. A página Travamentos mostra o que caiu.", "It restarted by itself or gave a blue screen? Go back one step. The Crashes page shows what went down."],
];
pub const RAM_STEPS: &[Say] = &[
    ["Ligue o perfil XMP, DOCP ou EXPO e confirme aqui se a velocidade subiu.", "Turn on the XMP, DOCP or EXPO profile and confirm here that the speed went up."],
    ["O primeiro início pode levar alguns minutos com a tela preta: a placa-mãe está treinando a memória. Não desligue.", "The first start can take some minutes with a black screen: the board is training the memory. Do not turn it off."],
    ["Não ligou? Tente uma velocidade abaixo no mesmo perfil antes de subir tensão.", "It did not start? Try one speed lower in the same profile before raising the voltage."],
    ["Teste com o teste de memória do Windows e, depois, com o PC em uso. Memória instável corrompe arquivos: qualquer erro reprova.", "Test with the Windows memory test and then with the PC in use. Unstable memory corrupts files: any error fails it."],
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_part_gets_the_numbers_of_its_own_family() {
        let is = |f: Option<&Family>, part: &str, name: &str| assert_eq!(f.map_or("none", |f| f.name[1]), name, "{part}");
        for (part, name) in [
            ("AMD Ryzen 7 5700 8-Core Processor", "Ryzen 5000"),
            ("AMD Ryzen 7 5800X3D 8-Core Processor", "Ryzen 5000X3D"),
            ("AMD Ryzen 5 5600G with Radeon Graphics", "Ryzen 5000G"),
            ("AMD Ryzen 7 9800X3D 8-Core Processor", "Ryzen 9000X3D"),
            ("AMD Ryzen 5 5600GT with Radeon Graphics", "Ryzen 5000G"),
            ("AMD Ryzen 5 5600T 6-Core Processor", "Ryzen 5000"),
            ("AMD Ryzen 5 7600 6-Core Processor", "Ryzen 7000 / 8000F"),
            ("AMD Ryzen 5 8400F 6-Core Processor", "Ryzen 7000 / 8000F"),
            ("AMD Ryzen 7 8700G w/ Radeon 780M Graphics", "Ryzen 8000G"),
            ("Intel(R) Core(TM) i7-6700K CPU @ 4.00GHz", "Intel Core 6000K / 7000K"),
            ("Intel(R) Core(TM) i5-7600K CPU @ 3.80GHz", "Intel Core 6000K / 7000K"),
            ("Intel(R) Core(TM) i5-6500 CPU @ 3.20GHz", "Intel Core without K"),
            ("Intel(R) Core(TM) i7-6700HQ CPU @ 2.60GHz", "Laptop Intel Core"),
            ("Intel(R) Core(TM) i7-6850K CPU @ 3.60GHz", "none"),
            ("Intel(R) Core(TM) i7-7820X CPU @ 3.60GHz", "none"),
            ("Intel(R) Core(TM) i7-4790K CPU @ 4.00GHz", "none"),
            ("Intel(R) Core(TM) Ultra 7 270K Plus", "Intel Core Ultra 200S"),
            ("AMD Ryzen 7 7745HX with Radeon Graphics", "Laptop Ryzen"),
            ("AMD Ryzen 5 5600U with Radeon Graphics", "Laptop Ryzen"),
            ("AMD Ryzen 5 5500U with Radeon Graphics", "Laptop Ryzen, up to Zen 2"),
            ("AMD Ryzen 5 3500U with Radeon Vega Mobile Gfx", "Laptop Ryzen, up to Zen 2"),
            ("AMD Ryzen 5 3400G with Radeon Vega Graphics", "Ryzen 1000 / 2000"),
            ("AMD Ryzen 5 3600 6-Core Processor", "Ryzen 3000 / 4000G"),
            ("13th Gen Intel(R) Core(TM) i7-13700K", "Intel Core 13000K / 14000K"),
            ("13th Gen Intel(R) Core(TM) i7-13700H", "Laptop Intel Core"),
            ("12th Gen Intel(R) Core(TM) i5-12400F", "Intel Core without K"),
            ("Intel(R) Core(TM) i5-10400F CPU @ 2.90GHz", "Intel Core without K"),
            ("Intel(R) Core(TM) Ultra 7 265K", "Intel Core Ultra 200S"),
            ("Intel(R) Xeon(R) CPU E5-2670 v3 @ 2.30GHz", "none"),
            ("AMD FX(tm)-8350 Eight-Core Processor", "none"),
        ] {
            is(processor(part), part, name);
        }
        for (part, name) in [
            ("NVIDIA GeForce RTX 5060", "GeForce RTX 5060 / 5070 / 5080"),
            ("NVIDIA GeForce RTX 5090", "GeForce RTX 5090"),
            ("NVIDIA GeForce RTX 3070 Ti", "GeForce RTX 3070 Ti / 3080 / 3090"),
            ("NVIDIA GeForce RTX 3070", "GeForce RTX 3050 / 3060 / 3070"),
            ("NVIDIA GeForce GTX 1660 SUPER", "GeForce GTX 1650 / 1660"),
            ("NVIDIA GeForce RTX 4070 Laptop GPU", "none"),
            ("NVIDIA GeForce GTX 980M", "none"),
            ("AMD Radeon RX 6800S", "none"),
            ("AMD Radeon RX 6600M", "none"),
            ("NVIDIA GeForce GTX 980", "GeForce GTX 750 / 900"),
            ("AMD Radeon RX 9070 XT", "Radeon RX 9000"),
            ("AMD Radeon RX 580 2048SP", "Radeon RX 470 / 480 / 570 / 580 / 590"),
            ("Radeon RX 570 Series", "Radeon RX 470 / 480 / 570 / 580 / 590"),
            ("Radeon (TM) RX 480 Graphics", "Radeon RX 470 / 480 / 570 / 580 / 590"),
            ("Radeon RX 560 Series", "Radeon RX 460 / 550 / 560"),
            ("Radeon RX Vega", "Radeon RX Vega"),
            ("AMD Radeon RX Vega 56", "Radeon RX Vega"),
            ("AMD Radeon(TM) RX Vega 11 Graphics", "none"),
            ("AMD Radeon VII", "Radeon VII"),
            ("AMD Radeon RX 5700 XT", "Radeon RX 5000"),
            ("AMD Radeon RX 5600 XT", "Radeon RX 5000"),
            ("AMD Radeon RX 6500 XT", "Radeon RX 6000"),
            ("AMD Radeon RX 7900 GRE", "Radeon RX 7000"),
            ("AMD Radeon RX 9060 XT", "Radeon RX 9000"),
            ("Intel(R) Arc(TM) B580 Graphics", "Intel Arc B"),
        ] {
            is(card(part, false), part, name);
        }
        is(card("NVIDIA GeForce RTX 5060", true), "laptop", "none");
        for (kind, cpu, name) in [
            ("DDR4 SDRAM", "AMD Ryzen 7 5700 8-Core Processor", "DDR4 / Ryzen"),
            ("DDR4", "AMD Ryzen 5 2600 Six-Core Processor", "DDR4 / Ryzen 1000 and 2000"),
            ("DDR5", "Intel(R) Core(TM) Ultra 7 265K", "DDR5 / Intel Core Ultra"),
            ("DDR5", "13th Gen Intel(R) Core(TM) i7-13700K", "DDR5 / Intel"),
            ("LPDDR5", "AMD Ryzen 7 7840U", "none"),
        ] {
            is(memory(kind, cpu), kind, name);
        }
    }
    #[test]
    fn everyone_gets_a_recommendation_of_their_own() {
        for f in CARDS.iter().filter(|f| f.tune.is_none()).chain(PROCESSORS) {
            // the clock of these is locked, or gives little: what they gain comes from the memory
            assert!(!setup(f, Setup::Ideal).is_empty() || f.name[1].starts_with("Laptop") || f.lines.iter().any(|l| l.what[1].starts_with("Memory")), "{}", f.name[1]);
            for x in [Setup::Light, Setup::Ideal, Setup::More, Setup::Most, Setup::Less] {
                println!("{} {x:?} {:?}", f.name[1], setup(f, x).iter().map(|l| format!("{} {}", l.0[1], l.1[1])).collect::<Vec<_>>());
            }
        }
        let has = |cpu, s, what: &str| setup(processor(cpu).unwrap(), s).iter().find(|l| l.0[1] == what).map(|l| l.1[1]);
        assert_eq!((has("AMD Ryzen 7 5700", Setup::More, "Boost Clock Override"), has("AMD Ryzen 7 5700", Setup::Less, "Curve Optimizer")), (Some("+200 MHz"), Some("-20")));
        assert!(setup(processor("AMD Ryzen 7 5800X3D").unwrap(), Setup::More).is_empty(), "no more than the start for the first 3D cache");
        assert!(CARDS.iter().chain(PROCESSORS).all(|f| [Setup::Light, Setup::Ideal, Setup::More, Setup::Most, Setup::Less].iter().all(|s| setup(f, *s).iter().all(|l| l.0[1] != "Fixed core voltage"))), "never a fixed voltage");
        let to = |kind, cpu, now, sold, n, mixed| goal(memory(kind, cpu).unwrap(), now, sold, n, mixed);
        let (zen3, zen4, k) = ("AMD Ryzen 7 5700", "AMD Ryzen 7 7800X3D", "13th Gen Intel(R) Core(TM) i7-13700K");
        assert_eq!(to("DDR4", zen3, 2667, 2667, 4, true), Goal::Beyond(2933), "four mixed modules: one step");
        assert_eq!(to("DDR4", zen3, 2667, 2667, 2, false), Goal::Beyond(3200));
        assert_eq!(to("DDR4", zen3, 2133, 3200, 2, false), Goal::Profile(3200), "the profile comes first");
        assert_eq!(to("DDR4", zen3, 2133, 4400, 2, false), Goal::Profile(3800), "not over what the processor keeps up with");
        assert_eq!(to("DDR4", zen3, 3600, 3600, 2, false), Goal::Done);
        assert_eq!(to("DDR5", zen4, 4800, 7200, 2, false), Goal::Profile(6400));
        assert_eq!(to("DDR5", zen4, 5600, 5600, 2, false), Goal::Beyond(6000));
        assert_eq!(to("DDR5", zen4, 3600, 3600, 4, false), Goal::Done, "four of DDR5 have no room");
        assert_eq!(to("DDR5", k, 4800, 6000, 2, false), Goal::Profile(6000));
        assert_eq!(to("DDR3", "Intel(R) Core(TM) i7-4790K", 1333, 1600, 2, false), Goal::Profile(1600));
        assert_eq!(to("DDR3", "Intel(R) Core(TM) i7-4790K", 1600, 1600, 2, false), Goal::Done);
    }
    /// Every number of a level is at or past the one of the level before it, whatever the unit.
    #[test]
    fn the_levels_only_go_up() {
        let first = Regex::new(r"-?\d+(?:[.]\d+)?").unwrap();
        let n = |s: &str| first.find(s).and_then(|m| m.as_str().parse::<f32>().ok());
        for f in CARDS.iter().chain(PROCESSORS) {
            let l = [Setup::Light, Setup::Ideal, Setup::More, Setup::Most].map(|x| setup(f, x));
            for w in l.windows(2) {
                for a in &w[0] {
                    let Some(b) = w[1].iter().find(|b| b.0[1] == a.0[1]) else { continue };
                    let (Some(x), Some(y)) = (n(a.1[1]), n(b.1[1])) else { continue };
                    assert!(if x < 0.0 || y < 0.0 { y <= x } else { y >= x }, "{} {}: {} then {}", f.name[1], a.0[1], a.1[1], b.1[1]);
                }
            }
        }
    }
    #[test]
    fn no_table_asks_for_more_than_the_daily_limit() {
        let volts = Regex::new(r"(\d)[.](\d\d) V").unwrap();
        for f in CARDS.iter().chain(PROCESSORS).chain(MEMORIES) {
            Regex::new(f.fits).unwrap_or_else(|e| panic!("{}: {e}", f.name[1]));
            for l in f.lines {
                assert!([l.what, l.start, l.most, l.why].iter().flatten().all(|s| !s.is_empty()), "{} {}", f.name[1], l.what[1]);
                for v in volts.captures_iter(l.most[1]).chain(volts.captures_iter(l.start[1])) {
                    let v: f32 = format!("{}.{}", &v[1], &v[2]).parse().unwrap();
                    let top = match l.what[1] {
                        "SoC voltage" | "VCCSA voltage" => 1.25,
                        "Fixed core voltage" => 1.35,
                        "Memory voltage" => if f.name[1] == "DDR3" { 1.65 } else { 1.40 },
                        other => panic!("{other} has volts and no limit here"),
                    };
                    assert!(v <= top, "{} {}: {v} V", f.name[1], l.what[1]);
                }
            }
            if let Some(t) = f.tune {
                assert!((1..t.core_most).contains(&t.core_start) && t.core_most <= 250 && (1..t.memory_most).contains(&t.memory_start) && t.memory_most <= 2000, "{}", f.name[1]);
            }
        }
    }
}
