//! The guide of the firmware: what to change in it, and where each maker of motherboards keeps it. The names of the menus
//! are the ones in English, as the manuals of the makers print them. `sure`: read in the manual or on a page of the maker.
use crate::facts::Firmware;
use crate::fps::{Id, Is, Scan};
use crate::know::Say;
use regex::Regex;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Platform {
    Am5,
    Am4,
    L1851,
    L1700,
    L1200,
    /// Laptops, ready-made PCs with an odd socket, and what came before.
    Other,
}
use Platform::*;

pub fn platform(f: &Firmware, cpu: &str) -> Platform {
    let of = |s: &str, l: &[(&str, Platform)]| l.iter().find(|(r, _)| Regex::new(r).is_ok_and(|r| r.is_match(s))).map(|x| x.1);
    of(&f.socket.to_uppercase(), &[(r"^(SOCKET )?AM5|LGA ?1718", Am5), (r"^(SOCKET )?AM4", Am4), (r"LGA ?1851", L1851), (r"LGA ?1700", L1700), (r"LGA ?1200", L1200), (r"^F[PLT]\d|BGA", Other)])
        // many boards put only "CPU 1" there. The letters of a laptop (U, H, HS, HX) do not fit
        .or_else(|| of(cpu, &[
            (r"Ryzen \d (PRO )?[789]\d{3}(X3D2?|XT|X|F|G|GE|GT|E)?\b", Am5),
            (r"Ryzen \d (PRO )?[1-5]\d{3}(X3D|XT|X|F|G|GE|GT|E|T|AF)?\b", Am4),
            (r"Core\(TM\) Ultra \d (processor )?2\d[05](K|KF|F|T)?\b", L1851),
            (r"i\d-1[234]\d{3}(K|KF|KS|F|T)?\b", L1700),
            (r"i\d-1[01]\d{3}(K|KF|F|T)?\b", L1200),
        ]))
        .unwrap_or(Other)
}

/// "B460" of "PRIME B460M-A". Boards with a name of their own ("CROSSHAIR VIII") do not say it.
pub fn chipset(board: &str) -> Option<String> {
    Regex::new(r"(?:^|[^A-Z0-9])([ABHQWXZ]\d{2,3})(?:[^0-9]|$)").ok()?.captures(&board.to_uppercase()).map(|c| c[1].into())
}
/// The speed where this board stops the memory: the one that Intel gives to the processor. Up to the 400 series only the Z
/// chipsets go past it, and after them the H510, H610 and H810 still do not.
pub fn held(board: &str, cpu: &str, kind: &str) -> Option<u32> {
    let c = chipset(board).filter(|_| cpu.contains("Intel"))?;
    if !Regex::new(r"^(?:[HBQ](?:1[157]0|2[57]0|3[167]0|365|4[167]0)|H[568]10)$").ok()?.is_match(&c) {
        return None;
    }
    if cpu.contains("Ultra") {
        return Some(if cpu.contains("Plus") { 7200 } else { 6400 });
    }
    let n = Regex::new(r"i(\d)-(\d{1,2})\d{3}(K?)").ok()?.captures(cpu)?;
    let (tier, made): (u32, u32) = (n[1].parse().ok()?, n[2].parse().ok()?);
    Some(match (made, tier) {
        (6, _) => 2133,
        (7, _) | (8 | 9, 3) => 2400,
        (8 | 9, _) | (10, 3 | 5) => 2666,
        (10, _) => 2933,
        (12.., _) if kind.starts_with("DDR5") => if made > 12 && (tier > 5 || &n[3] == "K") { 5600 } else { 4800 },
        (11.., _) => 3200,
        _ => return None,
    })
}
/// The maker of the chipset leaves the clock of the processor out of it. Some boards of AMD show the settings all the same.
pub fn locked(board: &str, cpu: &str) -> Option<String> {
    chipset(board).filter(|c| if cpu.contains("Intel") { !c.starts_with(['Z', 'X', 'W']) && Regex::new(r"\dK").is_ok_and(|r| r.is_match(cpu)) } else { cpu.contains("Ryzen") && ["A320", "A520", "A620"].contains(&c.as_str()) })
}

pub struct Maker {
    pub name: &'static str,
    /// Over the maker of the board, in small letters.
    fits: &'static str,
    pub key: &'static str,
    pub notes: &'static [Say],
}
const LOCKED: Say = ["Em notebooks e PCs prontos, o fabricante esconde quase tudo. Se a opção não aparece, ela não existe neste modelo: não use programas que destravam menus, eles podem inutilizar o PC.", "In laptops and ready-made PCs the maker hides almost everything. If the option is not there, this model does not have it: do not use programs that unlock menus, they can kill the PC."];
static MAKERS: &[Maker] = &[
    Maker { name: "ASUS", fits: "asus", key: "Del, F2", notes: &[["F7 abre o modo avançado, F9 busca uma opção pelo nome e F10 salva e sai. Nas placas ROG Crosshair e Maximus, Ai Tweaker se chama Extreme Tweaker.", "F7 opens the advanced mode, F9 searches for an option by name and F10 saves and leaves. On ROG Crosshair and Maximus boards, Ai Tweaker is called Extreme Tweaker."]] },
    Maker { name: "MSI", fits: "micro-star|^msi", key: "Del", notes: &[["F7 abre o modo avançado, Ctrl+F busca uma opção pelo nome e F10 salva e sai. Na Click BIOS 5, mais antiga, Overclocking se chama OC, e Advanced, Security e Boot ficam dentro de SETTINGS.", "F7 opens the advanced mode, Ctrl+F searches for an option by name and F10 saves and leaves. On the older Click BIOS 5, Overclocking is called OC, and Advanced, Security and Boot are inside SETTINGS."]] },
    Maker { name: "Gigabyte", fits: "gigabyte", key: "Del", notes: &[["F2 abre o modo avançado e F10 salva e sai. Em placas antigas, a aba Tweaker se chama M.I.T.", "F2 opens the advanced mode and F10 saves and leaves. On old boards the Tweaker tab is called M.I.T."]] },
    Maker { name: "ASRock", fits: "asrock|nzxt", key: "F2, Del", notes: &[["F6 abre o modo avançado e F10 salva e sai. Nas placas da NZXT, feitas pela ASRock, OC Tweaker se chama Overclocking.", "F6 opens the advanced mode and F10 saves and leaves. On NZXT boards, made by ASRock, OC Tweaker is called Overclocking."]] },
    Maker { name: "Biostar", fits: "biostar", key: "Del", notes: &[["Os ajustes de desempenho ficam na aba Tweaker. F12 ao ligar abre o BIO-FLASHER, que atualiza a BIOS.", "The performance settings are in the Tweaker tab. F12 when it starts opens BIO-FLASHER, which updates the BIOS."]] },
    Maker { name: "Dell", fits: "dell|alienware", key: "F2", notes: &[LOCKED, ["O Alienware Command Center pode trocar de volta o que você muda na BIOS.", "Alienware Command Center can change back what you change in the BIOS."]] },
    Maker { name: "HP", fits: "^hp|hewlett", key: "Esc, F10", notes: &[LOCKED, ["Nos OMEN, o perfil da memória fica no Windows: OMEN Gaming Hub, Overclocking, Memory Turbo Mode.", "On OMEN, the memory profile is in Windows: OMEN Gaming Hub, Overclocking, Memory Turbo Mode."]] },
    Maker { name: "Lenovo", fits: "lenovo", key: "F2, F1", notes: &[LOCKED, ["Muitos modelos têm o botão Novo, um furo ou tecla que abre o menu com o PC desligado.", "Many models have the Novo button, a hole or a key that opens the menu with the PC off."]] },
    Maker { name: "Acer", fits: "acer|predator", key: "F2, Del", notes: &[LOCKED, ["O Secure Boot só pode ser mudado depois de criar uma senha em Security, Set Supervisor Password. Apague a senha no fim.", "Secure Boot can only be changed after creating a password in Security, Set Supervisor Password. Clear the password at the end."]] },
    Maker { name: "Samsung", fits: "samsung", key: "F2", notes: &[LOCKED] },
    Maker { name: "Positivo", fits: "positivo|vaio", key: "F2, Del", notes: &[LOCKED] },
    Maker { name: "X99", fits: "huananzhi|machinist", key: "Del", notes: &[["Estas placas mostram menus de servidor que não ajudam em jogos. Mude só data, ordem de início e ventoinhas.", "These boards show server menus that do not help games. Change only the date, the start order and the fans."]] },
];
pub fn maker(f: &Firmware) -> Option<&'static Maker> {
    let name = f.board_maker.trim().to_lowercase();
    MAKERS.iter().find(|m| Regex::new(m.fits).is_ok_and(|r| r.is_match(&name)))
}

pub struct Setting {
    pub id: &'static str,
    pub icon: &'static str,
    pub name: Say,
    pub what: Say,
    pub why: Say,
    /// What can go wrong.
    pub mind: Say,
    pub undo: Say,
    /// 0 none, 1 low, 2 medium, 3 high.
    pub risk: u8,
    /// `Choice` when Windows cannot tell; `Absent` leaves it out.
    pub state: fn(&Scan) -> Is,
    on: &'static [Platform],
    /// What boards call it.
    pub names: &'static str,
}
const ALL: &[Platform] = &[Am5, Am4, L1851, L1700, L1200, Other];
const AMD: &[Platform] = &[Am5, Am4];
const INTEL: &[Platform] = &[L1851, L1700, L1200];
const AUTO: Say = ["Volte a opção para Auto.", "Put the option back to Auto."];

/// What gives the most comes first.
pub static SETTINGS: &[Setting] = &[
    Setting { id: "xmp_expo", icon: "MemoryStick", name: ["Perfil da memória (XMP, DOCP, EXPO)", "Memory profile (XMP, DOCP, EXPO)"], what: ["Põe a memória na velocidade que você comprou.", "Puts the memory at the speed you bought."],
        why: ["Sem o perfil, a memória roda no padrão básico, bem abaixo do que diz a caixa. Jogos que dependem do processador ganham FPS e, principalmente, engasgam menos.", "Without the profile the memory runs at the basic standard, well below what the box says. Games that depend on the processor gain FPS and, above all, stutter less."],
        mind: ["É um overclock já testado pelo fabricante do kit, fora da garantia do processador. O primeiro início pode demorar minutos com a tela preta. Quatro módulos ou kits misturados podem não aceitar o perfil inteiro.", "It is an overclock already tested by the maker of the kit, outside the warranty of the processor. The first start can take minutes with a black screen. Four modules or mixed kits may not take the whole profile."],
        undo: ["Escolha Auto ou Disabled no mesmo lugar.", "Choose Auto or Disabled in the same place."], risk: 1, state: |s| match s.is(Id::Memory) { Is::Absent => Is::Choice, i => i }, on: ALL, names: "XMP, DOCP, EXPO, A-XMP, Memory Profile" },
    Setting { id: "resizable_bar", icon: "Expand", name: ["Resizable BAR", "Resizable BAR"], what: ["Deixa o processador enxergar toda a memória da placa de vídeo.", "Lets the processor see all the memory of the graphics card."],
        why: ["Ajuda RTX 30 ou mais nova, RX 5000 ou mais nova e, muito, as Intel Arc. O ganho muda de jogo para jogo.", "It helps RTX 30 or newer, RX 5000 or newer and, a lot, Intel Arc. The gain changes from game to game."],
        mind: ["Precisa do CSM desligado. Se o Windows foi instalado no modo antigo (MBR), ele não inicia mais sem o CSM.", "It needs CSM off. If Windows was installed in the old mode (MBR), it no longer starts without CSM."],
        undo: ["Volte Re-Size BAR para Disabled.", "Put Re-Size BAR back to Disabled."], risk: 1, state: |s| s.is(Id::Rebar), on: ALL, names: "Re-Size BAR Support, Above 4G Decoding, Smart Access Memory, C.A.M" },
    Setting { id: "fan_curve", icon: "Fan", name: ["Curva das ventoinhas", "Fan curve"], what: ["Resfria antes de esquentar demais, sem barulho no dia a dia.", "Cools before it gets too hot, with no noise in daily use."],
        why: ["Processador e placa atuais sobem o clock sozinhos enquanto estão frios. Melhor refrigeração é FPS sem risco.", "Current processors and cards raise their clock by themselves while cool. Better cooling is FPS with no risk."],
        mind: ["Não deixe nenhuma ventoinha do processador parar acima de 60 °C.", "Do not let any fan of the processor stop above 60 °C."],
        undo: ["Escolha o perfil Standard.", "Choose the Standard profile."], risk: 0, state: |s| if s.laptop { Is::Absent } else { Is::Choice }, on: ALL, names: "Q-Fan, Smart Fan, Fan-Tastic Tuning, Hardware Monitor" },
    Setting { id: "curve_optimizer", icon: "TrendingDown", name: ["Curve Optimizer", "Curve Optimizer"], what: ["Menos tensão no Ryzen: mais frio e com clock maior ao mesmo tempo.", "Less voltage on the Ryzen: cooler and with a higher clock at once."],
        why: ["Com menos tensão sobra temperatura e energia, e o próprio processador usa essa folga para subir o clock.", "With less voltage there is temperature and power to spare, and the processor uses that room to raise its clock."],
        mind: ["O valor certo muda em cada processador. Se for demais, o PC reinicia mesmo sem fazer nada.", "The right value changes with each processor. If it is too much, the PC restarts even when doing nothing."],
        undo: ["Volte Curve Optimizer para Disable ou magnitude 0.", "Put Curve Optimizer back to Disable or magnitude 0."], risk: 2, state: |s| if crate::know::curve(&s.cpu) { Is::Choice } else { Is::Absent }, on: AMD, names: "Curve Optimizer (Precision Boost Overdrive)" },
    Setting { id: "pbo", icon: "Rocket", name: ["Precision Boost Overdrive (PBO)", "Precision Boost Overdrive (PBO)"], what: ["Deixa o Ryzen usar mais energia para segurar o clock.", "Lets the Ryzen use more power to hold its clock."],
        why: ["Rende em tarefas pesadas. Em jogos o ganho costuma ser pequeno: o Curve Optimizer ajuda mais.", "It pays off in heavy work. In games the gain is usually small: Curve Optimizer helps more."],
        mind: ["Mais calor e consumo. A AMD diz que o PBO tira a garantia de danos causados por ele.", "More heat and power. AMD says that PBO voids the warranty for damage caused by it."],
        undo: AUTO, risk: 2, state: |s| if crate::know::fixed(&s.cpu) { Is::Absent } else { Is::Choice }, on: AMD, names: "Precision Boost Overdrive, PBO, AMD Overclocking" },
    Setting { id: "fclk_uclk", icon: "Link", name: ["Infinity Fabric no ritmo da memória", "Infinity Fabric in step with the memory"], what: ["Mantém o Ryzen e a memória no mesmo passo.", "Keeps the Ryzen and the memory in step."],
        why: ["Fora de passo, a memória mais rápida pode deixar o jogo mais lento. Normalmente Auto já acerta: confira só depois de subir a memória.", "Out of step, faster memory can make the game slower. Auto usually gets it right: check it only after raising the memory."],
        mind: ["Alto demais dá erros silenciosos, som picotado e quedas.", "Too high gives silent errors, choppy sound and crashes."],
        undo: AUTO, risk: 2, state: |_| Is::Choice, on: AMD, names: "FCLK Frequency, Infinity Fabric Frequency, UCLK DIV1 MODE" },
    Setting { id: "intel_power_limits", icon: "Zap", name: ["Limites de energia da Intel", "Intel power limits"], what: ["Usa os limites oficiais, que protegem o processador.", "Uses the official limits, which protect the processor."],
        why: ["Muitas placas vinham sem limite. Nos Core de 13ª e 14ª geração isso ajudou a degradar o processador; em jogos, o limite oficial quase não tira FPS.", "Many boards came with no limit. On 13th and 14th generation Core that helped to wear the processor out; in games the official limit takes almost no FPS."],
        mind: ["Nos Core de 13ª e 14ª geração, atualize a BIOS antes: a correção (microcódigo 0x12F ou mais novo) vem nela.", "On 13th and 14th generation Core, update the BIOS first: the fix (microcode 0x12F or newer) comes in it."],
        undo: AUTO, risk: 0, state: |_| Is::Choice, on: INTEL, names: "Intel Default Settings, PL1, PL2, Long Duration Power Limit" },
    Setting { id: "intel_undervolt", icon: "TrendingDown", name: ["Undervolt da Intel", "Intel undervolt"], what: ["Menos tensão: mais frio e com o clock mais firme.", "Less voltage: cooler and with a steadier clock."],
        why: ["Um processador no limite de calor baixa o clock. Com menos tensão, ele demora mais para chegar lá.", "A processor at its heat limit lowers its clock. With less voltage it takes longer to get there."],
        mind: ["Demais, o PC trava ou reinicia. Alguns modelos sem K não deixam mudar.", "Too much, and the PC freezes or restarts. Some models without K do not allow it."],
        undo: AUTO, risk: 2, state: |_| Is::Choice, on: INTEL, names: "SVID Behavior, CPU Lite Load, AC Loadline, Core Voltage Offset" },
    Setting { id: "gear_mode", icon: "Link", name: ["Gear da memória", "Memory gear"], what: ["O ritmo entre o processador e a memória.", "The pace between the processor and the memory."],
        why: ["Em DDR4, Gear 1 responde mais rápido que Gear 2. Em DDR5, Gear 2 é o normal.", "On DDR4, Gear 1 answers faster than Gear 2. On DDR5, Gear 2 is the normal one."],
        mind: ["DDR4 acima de 3600 pode não ligar em Gear 1.", "DDR4 above 3600 may not start in Gear 1."],
        undo: AUTO, risk: 1, state: |_| Is::Choice, on: INTEL, names: "Gear Mode, CPU IMC : DRAM Clock, DRAM Frequency Ratio" },
    Setting { id: "eco_mode", icon: "Snowflake", name: ["Modo ECO", "ECO mode"], what: ["O Ryzen gasta bem menos e quase não perde em jogos.", "The Ryzen uses much less power and loses almost nothing in games."],
        why: ["Bom para gabinete pequeno ou processador quente: jogos raramente usam a energia toda.", "Good for a small case or a hot processor: games rarely use all the power."],
        mind: ["Programas que usam todos os núcleos ficam mais lentos.", "Programs that use every core get slower."],
        undo: AUTO, risk: 0, state: |_| Is::Choice, on: &[Am5], names: "ECO Mode, cTDP, PPT Control" },
    Setting { id: "memory_context_restore", icon: "Timer", name: ["Início rápido da memória", "Fast memory start"], what: ["Guarda o treino da memória e liga o PC mais rápido.", "Keeps the training of the memory and starts the PC faster."],
        why: ["Não muda o FPS. Ligado, encurta o início; desligado, a memória é treinada toda vez, o que ajuda se ela estiver instável.", "It does not change the FPS. On, it shortens the start; off, the memory is trained every time, which helps if it is unstable."],
        mind: ["Se aparecerem telas azuis depois do EXPO, desligue.", "If blue screens show up after EXPO, turn it off."],
        undo: AUTO, risk: 1, state: |_| Is::Choice, on: &[Am5, L1851, L1700, L1200], names: "Memory Context Restore, MRC Fast Boot, Memory Fast Boot" },
    Setting { id: "secure_boot", icon: "ShieldCheck", name: ["Secure Boot", "Secure Boot"], what: ["Não dá FPS, mas vários jogos com anti-cheat não abrem sem ele.", "It gives no FPS, but several games with anti-cheat do not open without it."],
        why: ["Valorant no Windows 11 e os Battlefield e Call of Duty recentes pedem Secure Boot e TPM 2.0.", "Valorant on Windows 11 and the recent Battlefield and Call of Duty ask for Secure Boot and TPM 2.0."],
        mind: ["Precisa do CSM desligado e do Windows em UEFI. Com o disco criptografado, tenha a chave de recuperação em mãos.", "It needs CSM off and Windows in UEFI. With the drive encrypted, have the recovery key at hand."],
        undo: ["Volte para Disabled.", "Put it back to Disabled."], risk: 1, state: |s| match s.secure_boot { Some(true) => Is::Good, Some(false) => Is::Choice, None => Is::Absent }, on: ALL, names: "Secure Boot, OS Type, Windows OS Configuration" },
    Setting { id: "tpm", icon: "Fingerprint", name: ["TPM 2.0", "TPM 2.0"], what: ["Pedido pelo Windows 11 e por alguns anti-cheats.", "Asked for by Windows 11 and by some anti-cheats."],
        why: ["Não muda o FPS.", "It does not change the FPS."],
        mind: ["Nunca limpe (Clear) o TPM com o disco criptografado: sem a chave de recuperação, os arquivos se perdem.", "Never clear the TPM with the drive encrypted: without the recovery key the files are lost."],
        undo: ["Com o disco criptografado, não desligue.", "With the drive encrypted, do not turn it off."], risk: 1, state: |s| match s.tpm { Some(true) => Is::Good, Some(false) => Is::Choice, None => Is::Absent }, on: ALL, names: "AMD fTPM, Intel PTT, Trusted Computing, Security Device Support" },
    Setting { id: "bios_update", icon: "DownloadCloud", name: ["Atualizar a BIOS", "Update the BIOS"], what: ["Memória mais estável, correções de segurança e suporte a peças novas.", "Steadier memory, security fixes and support for new parts."],
        why: ["Vale se o PC tem problema, se a memória não aceita o perfil ou se a versão é antiga. Baixe só do site do fabricante, para o modelo e a revisão exatos.", "It is worth it if the PC has a problem, if the memory does not take the profile or if the version is old. Download only from the site of the maker, for the exact model and revision."],
        mind: ["Faltar energia no meio pode inutilizar a placa. Suspenda o BitLocker antes. Todos os ajustes voltam ao padrão.", "A power cut half-way can kill the board. Suspend BitLocker first. All settings go back to the default."],
        undo: ["Nem toda placa aceita voltar a uma versão antiga.", "Not every board can go back to an older version."], risk: 2, state: |s| s.is(Id::Bios), on: ALL, names: "EZ Flash, M-FLASH, Q-Flash, Instant Flash" },
];
pub fn settings(p: Platform, s: &Scan) -> impl Iterator<Item = (&'static Setting, Is)> {
    let mut l: Vec<_> = SETTINGS.iter().filter(|x| x.on.contains(&p)).map(|x| (x, (x.state)(s))).filter(|x| x.1 != Is::Absent).collect();
    // what there is to gain first, what is already right last
    l.sort_by_key(|x| match x.1 { Is::Could => 0, Is::Good => 2, _ => 1 });
    l.into_iter()
}

pub struct Path {
    /// "Menu > Menu > Option"
    pub path: &'static str,
    pub value: &'static str,
    pub sure: bool,
}
type Row = (&'static str, &'static [Platform], &'static str, &'static str, &'static str, bool);
const DESKTOP: &[Platform] = &[Am5, Am4, L1851, L1700, L1200];
#[rustfmt::skip]
static ROWS: &[Row] = &[
    ("ASUS", &[Am5], "xmp_expo", "Ai Tweaker > Ai Overclock Tuner", "EXPO I / DOCP I", true),
    ("ASUS", &[Am4], "xmp_expo", "Ai Tweaker > Ai Overclock Tuner", "D.O.C.P.", true),
    ("ASUS", INTEL, "xmp_expo", "Ai Tweaker > Ai Overclock Tuner", "XMP I", true),
    ("MSI", &[Am5], "xmp_expo", "Overclocking > A-XMP / EXPO", "Profile 1", true),
    ("MSI", &[Am4], "xmp_expo", "OC > A-XMP", "Profile 1", true),
    ("MSI", &[L1851], "xmp_expo", "Overclocking > Extreme Memory Profile (XMP)", "Profile 1", true),
    ("MSI", &[L1700, L1200], "xmp_expo", "OC > Extreme Memory Profile (XMP)", "Profile 1", true),
    ("Gigabyte", &[Am5], "xmp_expo", "Tweaker > XMP/EXPO Profile", "EXPO 1 / XMP 1", true),
    ("Gigabyte", &[Am4, L1700], "xmp_expo", "Tweaker > Extreme Memory Profile (X.M.P.)", "Profile1", true),
    ("Gigabyte", &[L1200, L1851], "xmp_expo", "Tweaker > Extreme Memory Profile (X.M.P.)", "Profile1", false),
    ("ASRock", &[Am5], "xmp_expo", "OC Tweaker > DRAM Profile Configuration > DRAM Profile Setting", "EXPO/XMP Profile 1", true),
    ("ASRock", &[L1851, L1700], "xmp_expo", "OC Tweaker > DRAM Configuration > Load XMP Setting", "XMP Profile 1", true),
    ("ASRock", &[Am4, L1200], "xmp_expo", "OC Tweaker > Load XMP Setting", "XMP 2.0 Profile 1", false),
    ("Biostar", &[Am5], "xmp_expo", "Tweaker > Memory Clock Mode", "XMP/EXPO, Profile 1", true),

    ("ASUS", &[Am5, L1700], "resizable_bar", "Advanced > PCI Subsystem Settings > Re-Size BAR Support", "Enabled + Above 4G Decoding: Enabled + CSM: Disabled", true),
    ("ASUS", &[Am4], "resizable_bar", "Advanced > PCI Subsystem Settings > Above 4G Decoding", "Enabled + Re-Size BAR Support: Enabled + CSM: Disabled", true),
    ("ASUS", &[L1200], "resizable_bar", "Advanced > System Agent (SA) Configuration > Above 4G Decoding", "Enabled + Re-Size BAR: On + CSM: Disabled", false),
    ("MSI", &[Am5, L1851], "resizable_bar", "Advanced > PCIe Sub-system Settings > Re-Size BAR Support", "Enabled", true),
    ("MSI", &[Am4, L1700, L1200], "resizable_bar", "SETTINGS > Advanced > PCIe/PCI Sub-system Settings > Re-Size BAR Support", "Enabled + Above 4G memory: Enabled + UEFI", true),
    ("Gigabyte", &[Am5, L1700], "resizable_bar", "Settings > IO Ports > Re-Size BAR Support", "Auto + Above 4G Decoding: Enabled + CSM Support: Disabled", true),
    ("Gigabyte", &[Am4], "resizable_bar", "Settings > IO Ports > Re-Size BAR Support", "Auto + Above 4G Decoding: Enabled + CSM Support: Disabled", false),
    ("ASRock", &[Am5, Am4], "resizable_bar", "Advanced > PCI Configuration > Re-Size BAR Support", "Enabled + Above 4G Decoding: Enabled + CSM: Disabled", true),
    ("ASRock", &[L1851], "resizable_bar", "Advanced > Chipset Configuration > Re-Size BAR Support", "Enabled", true),
    ("ASRock", &[L1700], "resizable_bar", "Advanced > Chipset Configuration > C.A.M (Clever Access Memory)", "Enabled + Above 4G Decoding: Enabled + CSM: Disabled", true),
    ("Biostar", &[Am5], "resizable_bar", "Advanced > PCI Subsystem Settings > Re-Size BAR Support", "Enabled + Above 4G Decoding: Enabled + CSM Support: Disabled", true),
    ("Lenovo", ALL, "resizable_bar", "Advanced > Re-size bar support", "Enabled", false),

    ("ASUS", &[Am5, Am4], "pbo", "Ai Tweaker > Precision Boost Overdrive", "Enabled", true),
    ("MSI", &[Am5], "pbo", "Overclocking > Advanced CPU Configuration > AMD Overclocking > Precision Boost Overdrive", "Enabled", true),
    ("MSI", &[Am4], "pbo", "OC > Advanced CPU Configuration > AMD Overclocking > Precision Boost Overdrive", "Enabled", true),
    ("Gigabyte", &[Am5], "pbo", "Tweaker > Advanced CPU Settings > Precision Boost Overdrive", "Enabled", true),
    ("ASRock", &[Am5], "pbo", "Advanced > AMD Overclocking > Precision Boost Overdrive", "Enabled", true),
    ("ASRock", &[Am4], "pbo", "Advanced > AMD Overclocking > Precision Boost Overdrive", "Enabled", false),
    ("Biostar", &[Am5], "pbo", "Advanced > AMD Overclocking > Precision Boost Overdrive", "Enabled", false),

    ("ASUS", &[Am5], "curve_optimizer", "Ai Tweaker > Precision Boost Overdrive > Curve Optimizer", "All Cores, Negative, 10", true),
    ("ASUS", &[Am4], "curve_optimizer", "Advanced > AMD Overclocking > Precision Boost Overdrive > Curve Optimizer", "All Cores, Negative, 10", false),
    ("MSI", &[Am5], "curve_optimizer", "Overclocking > Advanced CPU Configuration > AMD Overclocking > Precision Boost Overdrive > Curve Optimizer", "All Cores, Negative, 10", true),
    ("MSI", &[Am4], "curve_optimizer", "OC > Advanced CPU Configuration > AMD Overclocking > Precision Boost Overdrive > Curve Optimizer", "All Cores, Negative, 10", true),
    ("Gigabyte", &[Am5], "curve_optimizer", "Tweaker > Advanced CPU Settings > Precision Boost Overdrive > Curve Optimizer", "All Cores, Negative, 10", false),
    ("ASRock", &[Am5], "curve_optimizer", "Advanced > AMD Overclocking > Precision Boost Overdrive > Curve Optimizer", "All Cores, Negative, 10", true),
    ("ASRock", &[Am4], "curve_optimizer", "Advanced > AMD Overclocking > Precision Boost Overdrive > Curve Optimizer", "All Cores, Negative, 10", false),

    ("ASUS", &[Am5], "fclk_uclk", "Ai Tweaker > FCLK Frequency", "2000 MHz (DDR5-6000) + UCLK=MEMCLK", true),
    ("ASUS", &[Am4], "fclk_uclk", "Ai Tweaker > FCLK Frequency", "DDR4-3600: 1800 MHz, DDR4-3200: 1600 MHz", true),
    ("MSI", &[Am5], "fclk_uclk", "Overclocking > FCLK Frequency", "2000 MHz (DDR5-6000) + UCLK=MEMCLK", true),
    ("MSI", &[Am4], "fclk_uclk", "OC > FCLK Frequency", "DDR4-3600: 1800 MHz, DDR4-3200: 1600 MHz", true),
    ("Gigabyte", &[Am5], "fclk_uclk", "Tweaker > Infinity Fabric Frequency and Dividers", "2000 MHz (DDR5-6000) + UCLK=MEMCLK", true),
    ("ASRock", &[Am5], "fclk_uclk", "OC Tweaker > Infinity Fabric Frequency", "2000 MHz (DDR5-6000) + UCLK=MEMCLK", true),
    ("ASRock", &[Am4], "fclk_uclk", "OC Tweaker > Infinity Fabric Frequency and Dividers", "DDR4-3600: 1800 MHz, DDR4-3200: 1600 MHz", true),
    ("Biostar", &[Am5], "fclk_uclk", "Tweaker > FCLK Frequency", "2000 MHz (DDR5-6000) + UCLK=MEMCLK", true),

    ("ASUS", &[L1700], "gear_mode", "Ai Tweaker > Memory Controller : DRAM Frequency Ratio", "DDR4: 1:1, DDR5: 1:2", true),
    ("MSI", &[L1851], "gear_mode", "Overclocking > CPU IMC : DRAM Clock", "Gear 2", true),
    ("MSI", &[L1700], "gear_mode", "OC > CPU IMC : DRAM Clock", "DDR4: Gear 1, DDR5: Gear 2", true),
    ("MSI", &[L1200], "gear_mode", "OC > CPU IMC : DRAM Clock", "Gear 1", true),
    ("Gigabyte", &[L1700], "gear_mode", "Tweaker > Advanced Memory Settings > Gear Mode", "DDR4: Gear 1, DDR5: Gear 2", true),
    ("ASRock", &[L1851], "gear_mode", "OC Tweaker > DRAM Configuration > DRAM Gear Mode", "Gear 2", true),
    ("ASRock", &[L1700], "gear_mode", "OC Tweaker > DRAM Configuration > DRAM Gear Mode", "DDR4: Gear 1, DDR5: Gear 2", true),

    ("ASUS", &[L1700], "intel_power_limits", "Ai Tweaker > Performance Preferences", "Intel Default Settings", true),
    ("ASUS", &[L1851], "intel_power_limits", "Ai Tweaker > Performance Preferences", "Intel Default Settings", false),
    ("ASUS", &[L1200], "intel_power_limits", "Ai Tweaker > ASUS MultiCore Enhancement", "Disabled", true),
    ("MSI", &[L1851], "intel_power_limits", "Overclocking > MSI Performance Preset", "Intel Default Settings", true),
    ("MSI", &[L1700], "intel_power_limits", "OC > CPU Cooler Tuning", "Intel Default Settings", true),
    ("MSI", &[L1200], "intel_power_limits", "OC > CPU Cooler Tuning", "Boxed Cooler", true),
    ("Gigabyte", &[L1700], "intel_power_limits", "Tweaker > Intel Default Settings", "Enabled", true),
    ("ASRock", &[L1851], "intel_power_limits", "OC Tweaker > CPU Configuration > Long Duration Power Limit", "PL1 / PL2", true),
    ("ASRock", &[L1700], "intel_power_limits", "OC Tweaker > CPU Configuration > Load Intel Base Power Limit Settings", "Enabled", true),

    ("ASUS", &[L1700, L1200], "intel_undervolt", "Ai Tweaker > SVID Behavior", "Typical Scenario", true),
    ("MSI", &[L1851], "intel_undervolt", "Overclocking > Advanced CPU Configuration > CPU Lite Load", "Mode -1", true),
    ("MSI", &[L1700, L1200], "intel_undervolt", "OC > Advanced CPU Configuration > CPU Lite Load", "Mode -1", true),
    ("ASRock", &[L1851], "intel_undervolt", "OC Tweaker > Voltage Configuration > VR Configuration > IA AC Loadline", "-1", true),
    ("ASRock", &[L1700], "intel_undervolt", "OC Tweaker > FIVR Configuration > Core Voltage Offset", "-30 mV", true),

    ("ASUS", &[Am5], "eco_mode", "Ai Tweaker > Precision Boost Overdrive", "AMD ECO Mode, cTDP 65W / 105W", true),
    ("MSI", &[Am5], "eco_mode", "Overclocking > Advanced CPU Configuration > AMD CBS > SMU Common Options > PPT Control", "Manual, PPT 88 (65 W) / 142 (105 W)", true),
    ("ASRock", &[Am5], "eco_mode", "Advanced > AMD CBS > SMU Common Options > ECO Mode", "Enabled", true),

    ("ASUS", DESKTOP, "fan_curve", "Monitor > Q-Fan Configuration", "F6", true),
    ("MSI", &[Am5, L1851], "fan_curve", "Hardware Monitor > Smart Fan Mode", "F5", true),
    ("MSI", &[Am4, L1700, L1200], "fan_curve", "HARDWARE MONITOR > Smart Fan", "", true),
    ("Gigabyte", DESKTOP, "fan_curve", "Smart Fan", "F6", true),
    ("ASRock", DESKTOP, "fan_curve", "H/W Monitor > Fan-Tastic Tuning", "", true),
    ("Biostar", &[Am5], "fan_curve", "A.I FAN Control", "F5", true),

    ("ASUS", DESKTOP, "secure_boot", "Boot > Secure Boot > OS Type", "Windows UEFI mode + CSM: Disabled", true),
    ("MSI", &[Am5, L1851], "secure_boot", "Security > Secure Boot", "Enabled, Mode: Standard", true),
    ("MSI", &[Am4], "secure_boot", "SETTINGS > Advanced > Windows OS Configuration > Secure Boot", "Enabled, Mode: Standard + UEFI", true),
    ("MSI", &[L1700], "secure_boot", "SETTINGS > Security > Secure Boot", "Enabled, Mode: Standard + UEFI", true),
    ("MSI", &[L1200], "secure_boot", "SETTINGS > Advanced > Windows OS Configuration > Secure Boot", "Enabled, Mode: Standard + UEFI", false),
    ("Gigabyte", DESKTOP, "secure_boot", "Boot > Secure Boot", "Enabled + CSM Support: Disabled", true),
    ("ASRock", DESKTOP, "secure_boot", "Security > Secure Boot", "Enabled + CSM: Disabled", true),
    ("Biostar", &[Am5], "secure_boot", "Security > Secure Boot", "Enabled + CSM Support: Disabled", true),
    ("Samsung", ALL, "secure_boot", "Boot > Secure Boot Control", "On", false),
    ("Acer", ALL, "secure_boot", "Boot > Secure Boot", "Enabled", false),

    ("ASUS", &[Am5, Am4], "tpm", "Advanced > AMD fTPM configuration", "Enable Firmware TPM", true),
    ("ASUS", &[L1700], "tpm", "Advanced > PCH-FW Configuration > TPM Device Selection", "Enable Firmware TPM", true),
    ("ASUS", &[L1200], "tpm", "Advanced > PCH-FW Configuration > PTT", "Enable", true),
    ("MSI", &[Am5], "tpm", "Security > Trusted Computing > AMD fTPM switch", "AMD CPU fTPM", true),
    ("MSI", &[Am4], "tpm", "SETTINGS > Security > Trusted Computing > AMD fTPM switch", "AMD CPU fTPM", true),
    ("MSI", &[L1851], "tpm", "Security > Trusted Computing > TPM Device Selection", "fTPM 2.0 / PTT", true),
    ("MSI", &[L1700, L1200], "tpm", "SETTINGS > Security > Trusted Computing > TPM Device Selection", "fTPM 2.0 / PTT", true),
    ("Gigabyte", &[Am5], "tpm", "Settings > Miscellaneous > Trusted Computing 2.0", "Enabled", true),
    ("Gigabyte", &[L1700], "tpm", "Settings > Miscellaneous > Intel Platform Trust Technology (PTT)", "Enabled", true),
    ("Gigabyte", &[Am4], "tpm", "Settings > Miscellaneous > AMD CPU fTPM", "Enabled", false),
    ("ASRock", &[Am5, Am4], "tpm", "Advanced > CPU Configuration > AMD fTPM Switch", "AMD CPU fTPM", true),
    ("ASRock", &[L1851, L1700], "tpm", "Security > Intel(R) Platform Trust Technology", "Enabled", true),
    ("Biostar", &[Am5], "tpm", "Advanced > Trusted Computing > Security Device Support", "Enable", true),

    ("ASUS", &[Am5], "memory_context_restore", "Ai Tweaker > DRAM Timing Control > Memory Context Restore", "Enabled", true),
    ("ASUS", &[L1700, L1200], "memory_context_restore", "Ai Tweaker > DRAM Timing Control > MRC Fast Boot", "Enabled", true),
    ("MSI", &[Am5], "memory_context_restore", "Overclocking > Memory Context Restore", "Enabled", true),
    ("MSI", &[L1851], "memory_context_restore", "Overclocking > Memory Fast Boot", "Enabled", true),
    ("MSI", &[L1700, L1200], "memory_context_restore", "OC > Memory Fast Boot", "Enabled", true),
    ("Gigabyte", &[Am5], "memory_context_restore", "Tweaker > Advanced Memory Settings > Memory Context Restore", "Enabled", true),
    ("Gigabyte", &[L1700], "memory_context_restore", "Tweaker > Advanced Memory Settings > Memory Boot Mode", "Enable Fast Boot", true),
    ("ASRock", &[Am5], "memory_context_restore", "Advanced > AMD CBS > UMC Common Options > DDR Options > DDR Memory Features > Memory Context Restore", "Enabled", true),
    ("ASRock", &[L1851, L1700], "memory_context_restore", "OC Tweaker > DRAM Configuration > MRC Fast Boot", "Enabled", true),

    ("ASUS", DESKTOP, "bios_update", "Tool > ASUS EZ Flash 3 Utility", "USB FAT32", true),
    ("MSI", DESKTOP, "bios_update", "M-FLASH", "USB FAT32", true),
    ("Gigabyte", DESKTOP, "bios_update", "Q-Flash", "F8, USB FAT32", true),
    ("ASRock", DESKTOP, "bios_update", "Tool > Instant Flash", "USB FAT32", true),
    ("Biostar", DESKTOP, "bios_update", "POST > F12 > BIO-FLASHER", "USB FAT32", true),
];
/// Where it is on this board. The menus of another platform of the same maker are not a guess worth giving.
pub fn path(m: Option<&Maker>, p: Platform, id: &str) -> Option<Path> {
    let m = m?;
    ROWS.iter().find(|r| r.0 == m.name && r.1.contains(&p) && r.2 == id).map(|r| Path { path: r.3, value: r.4, sure: r.5 })
}

pub const RESCUE: &[Say] = &[
    ["Espere: depois de mexer na memória, a tela pode ficar preta por até 10 minutos enquanto a placa-mãe a treina.", "Wait: after a change to the memory, the screen can stay black for up to 10 minutes while the board trains it."],
    ["Desligue no botão da fonte e ligue de novo três vezes. Muitas placas voltam sozinhas aos valores seguros.", "Turn it off at the switch of the power supply and on again three times. Many boards go back to safe values by themselves."],
    ["Limpe a BIOS (Clear CMOS): tire da tomada e use o botão atrás do PC ou encoste os dois pinos CLR_CMOS por alguns segundos; o manual mostra onde ficam.", "Clear the BIOS (Clear CMOS): unplug the PC and use the button at the back, or bridge the two CLR_CMOS pins for some seconds; the manual shows where they are."],
    ["Sem botão nem pinos: com o PC fora da tomada, tire a bateria redonda da placa-mãe por 5 minutos.", "No button and no pins: with the PC unplugged, take the round battery off the board for 5 minutes."],
    ["Ligou? Entre na BIOS, confira a data e refaça os ajustes um por um, sem o último que você mudou.", "It started? Enter the BIOS, check the date and redo the settings one by one, without the last one you changed."],
];

#[cfg(test)]
mod tests {
    use super::*;
    fn board(maker: &str, socket: &str) -> Firmware {
        Firmware { board_maker: maker.into(), socket: socket.into(), ..Default::default() }
    }
    #[test]
    fn every_board_finds_its_own_menus() {
        for (maker_, socket, cpu, name, p) in [
            ("BIOSTAR Group", "AM4", "AMD Ryzen 7 5700 8-Core Processor", "Biostar", Am4),
            ("ASUSTeK COMPUTER INC.", "CPU 1", "AMD Ryzen 7 7800X3D 8-Core Processor", "ASUS", Am5),
            ("Micro-Star International Co., Ltd.", "U3E1", "13th Gen Intel(R) Core(TM) i7-13700K", "MSI", L1700),
            ("Gigabyte Technology Co., Ltd.", "LGA1851", "Intel(R) Core(TM) Ultra 7 265K", "Gigabyte", L1851),
            ("ASRock", "CPU 1", "AMD Ryzen 5 5600T 6-Core Processor", "ASRock", Am4),
            ("ASRock", "CPU 1", "AMD Ryzen 9 9950X3D2 16-Core Processor", "ASRock", Am5),
            ("ASRock", "U3E1", "Intel(R) Core(TM) Ultra 7 270K Plus", "ASRock", L1851),
            ("LENOVO", "FP7", "AMD Ryzen 7 7745HX with Radeon Graphics", "Lenovo", Other),
            ("ASUSTeK COMPUTER INC.", "U3E1", "13th Gen Intel(R) Core(TM) i7-13700H", "ASUS", Other),
        ] {
            let f = board(maker_, socket);
            assert_eq!((maker(&f).map(|m| m.name), platform(&f, cpu)), (Some(name), p), "{maker_} {cpu}");
        }
        assert!(maker(&board("To be filled by O.E.M.", "")).is_none());
        assert!(path(maker(&board("ASRock", "")), Am5, "xmp_expo").is_some_and(|p| p.sure));
        // a laptop does not get the menus of a desktop board
        assert!(path(maker(&board("ASUSTeK", "")), Other, "xmp_expo").is_none());
    }
    #[test]
    fn the_chipset_says_what_the_board_does_not_do() {
        for (board, want) in [("PRIME B460M-A", Some("B460")), ("Z390 AORUS PRO-CF", Some("Z390")), ("ROG STRIX B650E-F GAMING WIFI", Some("B650")), ("H610M S2H DDR4", Some("H610")), ("A320M-S2H-CF", Some("A320")), ("B85M-G", Some("B85")), ("ROG CROSSHAIR VIII HERO", None), ("0XJ8C4", None), ("", None)] {
            assert_eq!(chipset(board).as_deref(), want, "{board}");
        }
        let (i5, i7, k) = ("Intel(R) Core(TM) i5-10400F CPU @ 2.90GHz", "Intel(R) Core(TM) i7-10700 CPU @ 2.90GHz", "13th Gen Intel(R) Core(TM) i5-13600K");
        for (board, cpu, kind, want) in [
            ("PRIME B460M-A", i5, "DDR4", Some(2666)), ("PRIME B460M-A", i7, "DDR4", Some(2933)), ("PRIME Z490-A", i5, "DDR4", None), ("PRIME B560M-A", i5, "DDR4", None),
            ("H310M S2H", "Intel(R) Core(TM) i3-9100F CPU @ 3.60GHz", "DDR4", Some(2400)), ("B250M-A", "Intel(R) Core(TM) i7-7700K CPU @ 4.20GHz", "DDR4", Some(2400)), ("H110M-K", "Intel(R) Core(TM) i5-6500 CPU @ 3.20GHz", "DDR4", Some(2133)),
            ("H610M-K D4", "12th Gen Intel(R) Core(TM) i5-12400F", "DDR4", Some(3200)), ("PRIME H610M-K", "12th Gen Intel(R) Core(TM) i5-12400F", "DDR5", Some(4800)), ("PRIME H610M-K", k, "DDR5", Some(5600)), ("PRIME B760M-K", k, "DDR5", None),
            ("PRIME H810M-A", "Intel(R) Core(TM) Ultra 5 225F", "DDR5", Some(6400)), ("PRIME H810M-A", "Intel(R) Core(TM) Ultra 7 270K Plus", "DDR5", Some(7200)), ("B350M-A", "AMD Ryzen 5 3600 6-Core Processor", "DDR4", None),
        ] {
            assert_eq!(held(board, cpu, kind), want, "{board} {cpu}");
        }
        let is = |board, cpu| locked(board, cpu).is_some();
        assert!(is("PRIME B760M-K", k) && !is("PRIME Z790-P", k) && !is("PRIME B760M-K", "13th Gen Intel(R) Core(TM) i5-13400F") && is("A620M-HDV", "AMD Ryzen 5 7600 6-Core Processor") && !is("B650M-HDV", "AMD Ryzen 5 7600 6-Core Processor"));
    }
    #[test]
    fn the_table_has_no_line_that_nobody_reaches() {
        for (n, r) in ROWS.iter().enumerate() {
            let s = SETTINGS.iter().find(|s| s.id == r.2).unwrap_or_else(|| panic!("{} is no setting", r.2));
            assert!(MAKERS.iter().any(|m| m.name == r.0), "{}", r.0);
            assert!(r.1.iter().any(|p| s.on.contains(p)), "{} {}", r.0, r.2);
            assert!(!ROWS[..n].iter().any(|b| b.0 == r.0 && b.2 == r.2 && b.1.iter().any(|p| r.1.contains(p))), "twice: {} {}", r.0, r.2);
        }
    }
}
