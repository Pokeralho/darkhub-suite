//! What the codes and the files of a crash mean, in the words of who only wants the PC to work, and what to do about it.
//! It says how sure it is: a stop code names the symptom, and only sometimes the culprit.
use crate::crashes::{Case, DAYS, Found, Group, Kind, Off};
use dh_core::i18n::I18n;
use dh_core::theme::P;
use eframe::egui::Color32;

type Two = (&'static str, &'static str);
/// Named like the one of `I18n`: the template of the translations finds the texts by it.
const fn tx(pt: &'static str, en: &'static str) -> Two {
    (pt, en)
}
fn of(t: &I18n, s: Two) -> &'static str {
    t.tx(s.0, s.1)
}

/// Who may be behind it: it decides what to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Who {
    Screen,
    Driver,
    Disk,
    Memory,
    Windows,
    Hardware,
    Power,
    Overlay,
    Guard,
    Upscale,
    Program,
    Runtime,
    Unknown,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sure {
    Yes,
    Likely,
    Maybe,
    No,
}
impl Sure {
    pub fn word(self, t: &I18n) -> &'static str {
        match self {
            Self::Yes => t.tx("Certo", "Certain"),
            Self::Likely => t.tx("Provável", "Likely"),
            Self::Maybe => t.tx("Pode ser", "Maybe"),
            Self::No => t.tx("Sem pista", "No clue"),
        }
    }
    pub fn color(self) -> Color32 {
        match self {
            Self::Yes | Self::Likely => P.strong,
            _ => P.soft,
        }
    }
}

pub struct Stop {
    pub code: u32,
    pub name: &'static str,
    text: Two,
    who: Who,
    sure: Sure,
}
const fn s(code: u32, name: &'static str, who: Who, sure: Sure, text: Two) -> Stop {
    Stop { code, name, text, who, sure }
}
use Sure::{Likely, Maybe, No};
use Who::*;
pub static STOPS: &[Stop] = &[
    s(0x0A, "IRQL_NOT_LESS_OR_EQUAL", Driver, Maybe, tx("Um driver mexeu na memória na hora errada.", "A driver touched memory at the wrong moment.")),
    s(0x18, "REFERENCE_BY_POINTER", Driver, Maybe, tx("Um driver perdeu a conta de algo que ainda estava em uso.", "A driver lost count of something still in use.")),
    s(0x19, "BAD_POOL_HEADER", Driver, Maybe, tx("A memória do Windows foi estragada, em geral por um driver.", "The memory of Windows was damaged, usually by a driver.")),
    s(0x1A, "MEMORY_MANAGEMENT", Memory, Maybe, tx("O controle da memória se perdeu. Memória com defeito ou rápida demais é a causa mais comum.", "The bookkeeping of memory was lost. Faulty memory, or memory set too fast, is the most common cause.")),
    s(0x1E, "KMODE_EXCEPTION_NOT_HANDLED", Driver, Maybe, tx("Uma peça do Windows ou um driver errou e ninguém tratou o erro.", "A part of Windows or a driver failed and nothing handled the error.")),
    s(0x24, "NTFS_FILE_SYSTEM", Disk, Likely, tx("O sistema de arquivos do disco falhou.", "The file system of the disk failed.")),
    s(0x34, "CACHE_MANAGER", Memory, Maybe, tx("O cache de arquivos se perdeu. Falta de memória ou disco com erro são os suspeitos.", "The file cache was lost. Lack of memory or a disk with errors are the suspects.")),
    s(0x3B, "SYSTEM_SERVICE_EXCEPTION", Driver, Maybe, tx("Um pedido de um programa ao Windows terminou em erro, quase sempre dentro de um driver.", "A request from a program to Windows ended in an error, almost always inside a driver.")),
    s(0x50, "PAGE_FAULT_IN_NONPAGED_AREA", Memory, Maybe, tx("Faltou um pedaço da memória que devia estar lá. Driver ou memória com defeito.", "A piece of memory that should be there was missing. A driver, or faulty memory.")),
    s(0x51, "REGISTRY_ERROR", Disk, Maybe, tx("O registro do Windows não pôde ser lido.", "The Windows registry could not be read.")),
    s(0x74, "BAD_SYSTEM_CONFIG_INFO", Windows, Maybe, tx("O registro do Windows está estragado.", "The Windows registry is damaged.")),
    s(0x77, "KERNEL_STACK_INPAGE_ERROR", Disk, Likely, tx("O Windows não conseguiu ler do disco algo de que precisava.", "Windows could not read from the disk something it needed.")),
    s(0x7A, "KERNEL_DATA_INPAGE_ERROR", Disk, Likely, tx("O Windows não conseguiu ler do disco algo de que precisava. Disco ou cabo.", "Windows could not read from the disk something it needed. The disk or its cable.")),
    s(0x7B, "INACCESSIBLE_BOOT_DEVICE", Disk, Likely, tx("O Windows não achou o próprio disco ao ligar.", "Windows did not find its own disk when starting.")),
    s(0x7E, "SYSTEM_THREAD_EXCEPTION_NOT_HANDLED", Driver, Maybe, tx("Um driver errou e ninguém tratou o erro.", "A driver failed and nothing handled the error.")),
    s(0x7F, "UNEXPECTED_KERNEL_MODE_TRAP", Hardware, Maybe, tx("O processador parou em um erro que não devia acontecer. Memória, overclock ou driver.", "The processor stopped at an error that should not happen. Memory, overclock or a driver.")),
    s(0x8E, "KERNEL_MODE_EXCEPTION_NOT_HANDLED", Driver, Maybe, tx("Um driver errou e ninguém tratou o erro.", "A driver failed and nothing handled the error.")),
    s(0x9C, "MACHINE_CHECK_EXCEPTION", Hardware, Likely, tx("O processador avisou de um defeito nas peças.", "The processor reported a fault in the hardware.")),
    s(0x9F, "DRIVER_POWER_STATE_FAILURE", Driver, Likely, tx("Um driver não acordou ou não dormiu a tempo.", "A driver did not wake up or go to sleep in time.")),
    s(0xA0, "INTERNAL_POWER_ERROR", Power, Maybe, tx("O controle de energia do Windows falhou, em geral ao suspender ou hibernar.", "The power control of Windows failed, usually when sleeping or hibernating.")),
    s(0xBE, "ATTEMPTED_WRITE_TO_READONLY_MEMORY", Driver, Maybe, tx("Um driver tentou escrever onde só se pode ler.", "A driver tried to write where only reading is allowed.")),
    s(0xC1, "SPECIAL_POOL_DETECTED_MEMORY_CORRUPTION", Driver, Likely, tx("Um driver escreveu fora do espaço dele.", "A driver wrote outside its own space.")),
    s(0xC2, "BAD_POOL_CALLER", Driver, Maybe, tx("Um driver pediu ou devolveu memória do jeito errado.", "A driver asked for or gave back memory in the wrong way.")),
    s(0xC4, "DRIVER_VERIFIER_DETECTED_VIOLATION", Driver, Likely, tx("O Verificador de Drivers do Windows está ligado e pegou um driver errando.", "The Driver Verifier of Windows is on and caught a driver failing.")),
    s(0xC5, "DRIVER_CORRUPTED_EXPOOL", Driver, Maybe, tx("Um driver estragou a memória do Windows.", "A driver damaged the memory of Windows.")),
    s(0xCE, "DRIVER_UNLOADED_WITHOUT_CANCELLING_PENDING_OPERATIONS", Driver, Likely, tx("Um driver saiu da memória com trabalho pela metade.", "A driver left memory with work half done.")),
    s(0xD1, "DRIVER_IRQL_NOT_LESS_OR_EQUAL", Driver, Likely, tx("Um driver mexeu na memória na hora errada. Placa de rede e USB são as mais comuns.", "A driver touched memory at the wrong moment. Network and USB ones are the most common.")),
    s(0xE2, "MANUALLY_INITIATED_CRASH", Unknown, Sure::Yes, tx("Alguém pediu esta tela azul pelo teclado ou por um programa de teste.", "Someone asked for this blue screen, with the keyboard or a test program.")),
    s(0xEA, "THREAD_STUCK_IN_DEVICE_DRIVER", Screen, Likely, tx("O driver da placa de vídeo ficou preso.", "The driver of the graphics card got stuck.")),
    s(0xED, "UNMOUNTABLE_BOOT_VOLUME", Disk, Likely, tx("O Windows não conseguiu abrir o próprio disco.", "Windows could not open its own disk.")),
    s(0xEF, "CRITICAL_PROCESS_DIED", Windows, Maybe, tx("Uma parte essencial do Windows fechou. Arquivos estragados ou disco com erro.", "An essential part of Windows closed. Damaged files, or a disk with errors.")),
    s(0xF4, "CRITICAL_OBJECT_TERMINATION", Disk, Maybe, tx("Uma parte essencial do Windows fechou, muitas vezes porque o disco sumiu.", "An essential part of Windows closed, often because the disk went away.")),
    s(0xF7, "DRIVER_OVERRAN_STACK_BUFFER", Driver, Likely, tx("Um driver escreveu além do espaço dele.", "A driver wrote past its own space.")),
    s(0xFC, "ATTEMPTED_EXECUTE_OF_NOEXECUTE_MEMORY", Driver, Maybe, tx("Um driver tentou executar o que não era programa.", "A driver tried to run what was not a program.")),
    s(0xFE, "BUGCODE_USB_DRIVER", Driver, Likely, tx("O driver do USB falhou.", "The USB driver failed.")),
    s(0x101, "CLOCK_WATCHDOG_TIMEOUT", Hardware, Likely, tx("Um núcleo do processador parou de responder. Overclock ou tensão baixa demais são o mais comum.", "A core of the processor stopped answering. Overclock, or too little voltage, is the most common cause.")),
    s(0x109, "CRITICAL_STRUCTURE_CORRUPTION", Driver, Maybe, tx("Algo mudou o núcleo do Windows: um driver, uma trapaça de jogo ou memória com defeito.", "Something changed the core of Windows: a driver, a game cheat or faulty memory.")),
    s(0x10D, "WDF_VIOLATION", Driver, Likely, tx("O driver de um aparelho quebrou as regras do Windows. USB e Bluetooth são os mais comuns.", "The driver of a device broke the rules of Windows. USB and Bluetooth are the most common.")),
    s(0x10E, "VIDEO_MEMORY_MANAGEMENT_INTERNAL", Screen, Likely, tx("O controle da memória da placa de vídeo se perdeu.", "The bookkeeping of the graphics memory was lost.")),
    s(0x113, "VIDEO_DXGKRNL_FATAL_ERROR", Screen, Likely, tx("A parte do Windows que fala com a placa de vídeo falhou.", "The part of Windows that talks to the graphics card failed.")),
    s(0x116, "VIDEO_TDR_FAILURE", Screen, Likely, tx("A placa de vídeo parou de responder e não voltou.", "The graphics card stopped answering and did not come back.")),
    s(0x117, "VIDEO_TDR_TIMEOUT_DETECTED", Screen, Likely, tx("A placa de vídeo demorou demais para responder.", "The graphics card took too long to answer.")),
    s(0x119, "VIDEO_SCHEDULER_INTERNAL_ERROR", Screen, Likely, tx("A fila de trabalho da placa de vídeo falhou.", "The work queue of the graphics card failed.")),
    s(0x124, "WHEA_UNCORRECTABLE_ERROR", Hardware, Likely, tx("O processador avisou de um erro nas peças que não dava para corrigir. Overclock, tensão, calor ou peça com defeito.", "The processor reported a hardware error that could not be corrected. Overclock, voltage, heat or a faulty part.")),
    s(0x12B, "FAULTY_HARDWARE_CORRUPTED_PAGE", Memory, Likely, tx("Um pedaço da memória mudou sozinho: sinal de memória com defeito.", "A piece of memory changed by itself: a sign of faulty memory.")),
    s(0x133, "DPC_WATCHDOG_VIOLATION", Driver, Likely, tx("Um driver segurou o processador por tempo demais. Disco, rede e vídeo são os mais comuns.", "A driver held the processor for too long. Disk, network and graphics ones are the most common.")),
    s(0x139, "KERNEL_SECURITY_CHECK_FAILURE", Driver, Maybe, tx("O Windows achou a própria memória estragada e parou por segurança.", "Windows found its own memory damaged and stopped to be safe.")),
    s(0x13A, "KERNEL_MODE_HEAP_CORRUPTION", Driver, Likely, tx("Um driver estragou a memória do Windows. O de vídeo é o mais comum.", "A driver damaged the memory of Windows. The graphics one is the most common.")),
    s(0x141, "VIDEO_ENGINE_TIMEOUT_DETECTED", Screen, Likely, tx("Uma parte da placa de vídeo parou de responder.", "A part of the graphics card stopped answering.")),
    s(0x144, "BUGCODE_USB3_DRIVER", Driver, Likely, tx("O driver do USB 3 falhou, em geral por um aparelho ou cabo.", "The USB 3 driver failed, usually because of a device or a cable.")),
    s(0x14F, "PDC_WATCHDOG_TIMEOUT", Power, Maybe, tx("O PC demorou demais para suspender ou acordar.", "The PC took too long to sleep or to wake.")),
    s(0x154, "UNEXPECTED_STORE_EXCEPTION", Disk, Maybe, tx("O Windows não conseguiu trazer de volta um pedaço da memória. Disco é o primeiro suspeito.", "Windows could not bring back a piece of memory. The disk is the first suspect.")),
    s(0x15F, "CONNECTED_STANDBY_WATCHDOG_TIMEOUT_LIVEDUMP", Power, Maybe, tx("O PC demorou demais para descansar.", "The PC took too long to rest.")),
    s(0x1A1, "WIN32K_CALLOUT_WATCHDOG_LIVEDUMP", Screen, Maybe, tx("O Windows esperou demais pela tela.", "Windows waited too long for the screen.")),
    s(0x1CA, "SYNTHETIC_WATCHDOG_TIMEOUT", Hardware, Maybe, tx("O PC inteiro parou de responder por um tempo.", "The whole PC stopped answering for a while.")),
    s(0x1000007E, "SYSTEM_THREAD_EXCEPTION_NOT_HANDLED_M", Driver, Maybe, tx("Um driver errou e ninguém tratou o erro.", "A driver failed and nothing handled the error.")),
    s(0x1000008E, "KERNEL_MODE_EXCEPTION_NOT_HANDLED_M", Driver, Maybe, tx("Um driver errou e ninguém tratou o erro.", "A driver failed and nothing handled the error.")),
    s(0xC000021A, "STATUS_SYSTEM_PROCESS_TERMINATED", Windows, Likely, tx("Uma parte essencial do Windows fechou, em geral por arquivos estragados ou uma atualização pela metade.", "An essential part of Windows closed, usually because of damaged files or an update left halfway.")),
    s(0xC0000221, "STATUS_IMAGE_CHECKSUM_MISMATCH", Windows, Likely, tx("Um arquivo do Windows está estragado.", "A file of Windows is damaged.")),
];
pub fn stop(code: u32) -> Option<&'static Stop> {
    STOPS.iter().find(|x| x.code == code)
}

/// Why a program closed: exception, what it means, who may be behind it.
static ERRORS: &[(u32, Who, Two)] = &[
    (0xC0000005, Program, tx("Ele tentou usar um pedaço da memória que não era dele.", "It tried to use a piece of memory that was not its own.")),
    (0xC0000006, Disk, tx("Ele não conseguiu ler o próprio arquivo do disco.", "It could not read its own file from the disk.")),
    (0xC000001D, Hardware, tx("Ele pediu ao processador algo que este não sabe fazer, ou a memória se estragou.", "It asked the processor for something it cannot do, or memory was damaged.")),
    (0xC0000094, Program, tx("Ele fez uma divisão por zero.", "It divided by zero.")),
    (0xC00000FD, Program, tx("Ele entrou em uma repetição sem fim.", "It fell into an endless repetition.")),
    (0xC0000135, Runtime, tx("Faltou uma biblioteca de que ele precisa.", "A library it needs was missing.")),
    (0xC0000139, Runtime, tx("Uma biblioteca de que ele precisa é de outra versão.", "A library it needs is of another version.")),
    (0xC0000142, Runtime, tx("Uma biblioteca de que ele precisa não abriu.", "A library it needs did not open.")),
    (0xC0000374, Program, tx("Ele estragou a própria memória.", "It damaged its own memory.")),
    (0xC0000409, Program, tx("Ele percebeu um erro grave em si mesmo e se fechou.", "It noticed a serious error in itself and closed.")),
    (0xC000041D, Program, tx("Ele errou ao responder a uma janela.", "It failed while answering a window.")),
    (0xC0000602, Program, tx("Ele percebeu um erro grave em si mesmo e se fechou.", "It noticed a serious error in itself and closed.")),
    (0x40000015, Program, tx("Ele desistiu depois de um erro.", "It gave up after an error.")),
    (0x80000003, Program, tx("Ele parou de propósito em um ponto de verificação.", "It stopped on purpose at a checkpoint.")),
    (0xE0434352, Program, tx("Um erro do próprio programa, feito em .NET, que ninguém tratou.", "An error of the program itself, made in .NET, that nothing handled.")),
    (0xE06D7363, Program, tx("Um erro do próprio programa que ninguém tratou.", "An error of the program itself that nothing handled.")),
    (0x887A0005, Screen, tx("A placa de vídeo foi reiniciada no meio do trabalho.", "The graphics card was restarted in the middle of the work.")),
    (0x887A0006, Screen, tx("A placa de vídeo travou.", "The graphics card hung.")),
    (0x887A0007, Screen, tx("A placa de vídeo foi reiniciada.", "The graphics card was restarted.")),
    (0x887A0020, Screen, tx("O driver da placa de vídeo falhou.", "The driver of the graphics card failed.")),
];

/// Files known by how their names begin: whose they are.
static MODULES: &[(&[&str], Who, Two)] = &[
    (&["nvlddmkm", "nvwgf2um", "nvd3dum", "nvoglv", "nvcuda", "nvgpucomp", "nvldumd", "nvrtum", "nvoptix"], Screen, tx("o driver da NVIDIA", "the NVIDIA driver")),
    (&["amdkmdag", "amdwddmg", "atikmdag", "atikmpag", "amdxx", "amdxn", "amdxc", "atidxx", "atiumd", "aticfx", "atio6axx", "atioglxx", "amdvlk", "amdihk", "amd_comgr"], Screen, tx("o driver da AMD", "the AMD driver")),
    (&["igdkmd", "igd9", "igd10", "igd11", "igd12", "igdumd", "igdext", "igdgmm", "igc64", "igc32", "ig75icd", "ig9icd", "igxelp", "igvk", "intelocl"], Screen, tx("o driver da Intel", "the Intel driver")),
    (&["nvngx", "_nvngx", "sl.", "nvlowlatencyvk", "amd_fidelityfx", "ffx_", "libxess", "libxell", "optiscaler", "fakenvapi", "nvapi64-proxy", "dlssg_to_fsr3", "dlss-enabler"], Upscale, tx("o recurso de upscale ou de gerar quadros (DLSS, FSR, XeSS)", "the upscaling or frame generation feature (DLSS, FSR, XeSS)")),
    (&["dxgi", "d3d9", "d3d10", "d3d11", "d3d12", "d3dcompiler", "dxcore", "dxgkrnl", "dxgmms", "vulkan-1", "opengl32", "watchdog.sys", "cdd.dll"], Screen, tx("a parte do Windows que desenha com a placa de vídeo", "the part of Windows that draws with the graphics card")),
    (&["gameoverlayrenderer"], Overlay, tx("o overlay da Steam", "the Steam overlay")),
    (&["discordhook", "discord_hook", "discordoverlay"], Overlay, tx("o overlay do Discord", "the Discord overlay")),
    (&["rtsshooks", "rtss"], Overlay, tx("o RivaTuner (MSI Afterburner)", "RivaTuner (MSI Afterburner)")),
    (&["graphics-hook", "obs-vulkan"], Overlay, tx("a captura do OBS", "the capture of OBS")),
    (&["nvspcap", "nvcamera"], Overlay, tx("o overlay da NVIDIA", "the NVIDIA overlay")),
    (&["eosovh", "overlay64", "overlay.x64", "igo64", "uplay_overlay", "medal-hook", "reshade", "specialk", "playclaw", "fraps", "bdcam"], Overlay, tx("um programa que desenha por cima do jogo", "a program that draws over the game")),
    (&["easyanticheat", "eaanticheat", "eac", "beservice", "beclient", "bedaisy", "vgk", "vgc", "vgauth", "faceit", "ace-", "xhunter", "npggnt", "gameguard", "ricochet", "mhyprot", "hoyokprotect"], Guard, tx("o anti-cheat do jogo", "the anti-cheat of the game")),
    (&["storport", "stornvme", "storahci", "iastor", "rcraid", "rcbottom", "amdraid", "disk.sys", "classpnp", "partmgr", "volmgr", "volsnap", "ntfs.sys", "refs.sys", "fltmgr", "nvme", "samsung"], Disk, tx("o caminho até o disco", "the way to the disk")),
    (&["ndis", "tcpip", "netio", "netwtw", "netw", "rtwlan", "rt640", "rt68", "rtl8", "rtcx", "e1d", "e1i", "e1r", "e2f", "e3", "mtkwl", "athw", "qcamain", "bcmwl", "killer", "wdiwifi", "nwifi", "vwifi", "afd.sys", "wintun", "wireguard", "tap0901"], Driver, tx("a rede (placa, Wi-Fi ou VPN)", "the network (card, Wi-Fi or VPN)")),
    (&["usbxhci", "usbhub", "usbccgp", "usbport", "ucx01000", "hidclass", "hidusb", "kbdhid", "mouhid", "xusb22", "vigembus", "bthport", "bthusb", "ibtusb"], Driver, tx("um aparelho USB ou Bluetooth", "a USB or Bluetooth device")),
    (&["wdf01000", "wdfldr", "acpi.sys", "pci.sys"], Driver, tx("o driver de um aparelho", "the driver of a device")),
    (&["rtkvhd", "hdaud", "portcls", "ks.sys", "nahimic", "a-volute", "sonicstudio", "voicemeeter", "audioses", "mmdevapi", "steelseriessonar"], Driver, tx("o som (driver ou programa de efeitos)", "the sound (driver or effects program)")),
    (&["asio", "aida64", "iqvw64", "rtcore64", "winring0", "gdrv", "cpuz1", "hwinfo", "glckio2", "msio64", "ene.sys", "lhm", "corsairll"], Driver, tx("um programa que lê sensores ou controla luzes e ventoinhas", "a program that reads sensors or controls lights and fans")),
    (&["aswsnx", "aswsp", "avgsnx", "klif", "klhk", "bdfsfl", "mfehid", "eamonm", "mbam", "symefa", "wdfilter", "crowdstrike", "csagent"], Driver, tx("o antivírus", "the antivirus")),
    (&["vboxdrv", "vboxsup", "vmx86", "hvix64", "hvax64", "vmswitch", "winhvr"], Driver, tx("uma máquina virtual", "a virtual machine")),
    (&["msvcp", "vcruntime", "concrt", "mfc1", "msvcr1", "msvcr7", "msvcr8", "msvcr9"], Runtime, tx("o Visual C++, que muitos programas usam", "Visual C++, which many programs use")),
    (&["clr.dll", "coreclr", "clrjit", "mscorwks", "hostfxr", "system.private.corelib"], Program, tx("o próprio programa, feito em .NET", "the program itself, made in .NET")),
    (&["ntdll", "kernelbase", "kernel32", "ucrtbase", "user32", "win32u", "combase", "rpcrt4", "ole32", "msvcrt", "ntoskrnl", "ntkrnl", "win32k", "hal.dll", "windows.ui.xaml", "microsoft.ui.xaml", "unknown"], Unknown, tx("uma parte do Windows que só mostra onde o erro apareceu", "a part of Windows that only shows where the error came up")),
];
fn module(name: &str) -> Option<&'static (&'static [&'static str], Who, Two)> {
    let n = name.to_lowercase();
    MODULES.iter().find(|m| m.0.iter().any(|p| n.starts_with(p)))
}

/// A page of DarkHub, or a window of Windows, that helps.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Go {
    Page(&'static str, &'static str),
    /// The memory test of Windows. It only opens its window, which asks when to restart.
    Memory,
}
impl Go {
    pub fn face(self, t: &I18n) -> (&'static str, &'static str) {
        match self {
            Self::Memory => ("MemoryStick", t.tx("Testar a memória", "Test the memory")),
            Self::Page("driver", "versions") => ("Gpu", t.tx("Trocar o driver de vídeo", "Change the graphics driver")),
            Self::Page("driver", _) => ("Cpu", t.tx("Drivers do PC", "Drivers of the PC")),
            Self::Page("disk-rescue", _) => ("HardDrive", t.tx("Saúde dos discos", "Health of the drives")),
            Self::Page("monitor", _) => ("Thermometer", t.tx("Temperaturas", "Temperatures")),
            Self::Page("powershell", _) => ("Wrench", t.tx("Reparar o Windows", "Repair Windows")),
            Self::Page("startup", _) => ("Rocket", t.tx("O que abre com o Windows", "What opens with Windows")),
            Self::Page("optiscaler", _) => ("Expand", "Upscale"),
            Self::Page("setuphub", _) => ("Package", t.tx("Instalar as bibliotecas", "Install the libraries")),
            Self::Page(..) => ("ArrowRight", t.tx("Abrir", "Open")),
        }
    }
}

fn todo(t: &I18n, who: Who, c: &Case) -> (&'static str, Vec<Go>) {
    const TEMPS: Go = Go::Page("monitor", "temps");
    const DRIVERS: Go = Go::Page("driver", "updates");
    const REPAIR: Go = Go::Page("powershell", "sfc");
    match who {
        Screen => (t.tx("Atualize o driver da placa de vídeo. Se começou depois de uma atualização, volte para a versão de antes. Tire overclock e veja a temperatura.", "Update the driver of the graphics card. If it began after an update, go back to the version before. Take out any overclock and look at the temperature."), vec![Go::Page("driver", "versions"), TEMPS]),
        Driver => (t.tx("Atualize os drivers do PC. Se você ligou um aparelho ou instalou um programa pouco antes, tire e veja se para.", "Update the drivers of the PC. If you plugged a device or installed a program shortly before, take it out and see if it stops."), vec![DRIVERS]),
        Disk => (t.tx("Faça uma cópia do que é importante antes de tudo. Depois veja a saúde do disco e, em um PC de mesa, encaixe de novo o cabo dele.", "First of all, copy what matters to another place. Then look at the health of the drive and, on a desktop PC, plug its cable again."), vec![Go::Page("disk-rescue", "health")]),
        Memory => (t.tx("Desligue o XMP ou EXPO na BIOS e use o PC um tempo assim. Se parar, era a velocidade da memória; se não, teste a memória.", "Turn XMP or EXPO off in the BIOS and use the PC like that for a while. If it stops, it was the speed of the memory; if not, test the memory."), vec![Go::Memory, REPAIR]),
        Windows => (t.tx("Confira e repare os arquivos do Windows. Se voltar, veja também a saúde do disco.", "Check and repair the files of Windows. If it comes back, also look at the health of the drive."), vec![REPAIR, Go::Page("disk-rescue", "health")]),
        Hardware => (t.tx("Tire overclock e undervolt do processador, da memória e da placa de vídeo, veja as temperaturas e atualize a BIOS da placa-mãe.", "Take out overclock and undervolt from the processor, the memory and the graphics card, look at the temperatures and update the BIOS of the motherboard."), vec![TEMPS, Go::Memory]),
        Power if c.off == Off::Sleep => (t.tx("Atualize os drivers. Se só acontece ao suspender, use Desligar por enquanto.", "Update the drivers. If it only happens when sleeping, use Shut down for now."), vec![DRIVERS]),
        Power => (t.tx("Se você desligou na tomada ou no botão, é só isso. Se não, veja se o cabo está firme, a temperatura e se a fonte aguenta a placa de vídeo.", "If you cut the power or held the button, that is all. If not, check that the cable is firm, the temperature, and whether the power supply is enough for the graphics card."), vec![TEMPS, DRIVERS]),
        Overlay => (t.tx("Desligue esse overlay e jogue sem ele. Se parar, atualize o programa ou deixe desligado neste jogo.", "Turn that overlay off and play without it. If it stops, update the program or leave it off in this game."), vec![Go::Page("startup", "")]),
        Guard => (t.tx("Repare o jogo pela loja: ela instala o anti-cheat de novo. Feche programas que mexem no jogo.", "Repair the game in its store: it installs the anti-cheat again. Close programs that change the game."), vec![DRIVERS]),
        Upscale => (t.tx("Se você trocou a versão no Upscale, volte à original deste jogo. Se não, desligue o recurso nas opções do jogo.", "If you changed the version in Upscale, go back to the original of this game. If not, turn the feature off in the options of the game."), vec![Go::Page("optiscaler", "")]),
        Runtime => (t.tx("Instale de novo as bibliotecas Visual C++ e DirectX, que estão na lista Essenciais.", "Install the Visual C++ and DirectX libraries again; they are in the Essentials list."), vec![Go::Page("setuphub", "")]),
        Program => (t.tx("Atualize o programa. Se for um jogo, use Verificar arquivos na loja e desligue mods.", "Update the program. If it is a game, use Verify files in its store and turn mods off."), vec![]),
        Unknown => (t.tx("Se acontecer mais vezes, repare o Windows e teste a memória. Uma vez só não é motivo para mexer em nada.", "If it happens more times, repair Windows and test the memory. Once is no reason to change anything."), vec![REPAIR, Go::Memory]),
    }
}

/// A card in words.
pub struct Say {
    pub icon: &'static str,
    pub color: Color32,
    pub title: String,
    /// What happened.
    pub what: String,
    pub cause: String,
    pub sure: Sure,
    pub todo: &'static str,
    pub go: Vec<Go>,
    /// Codes and files, for who helps.
    pub detail: Vec<String>,
}

pub fn icon(k: Kind) -> &'static str {
    match k {
        Kind::Blue => "Shatter",
        Kind::Off => "Power",
        Kind::Hardware => "Cpu",
        Kind::Disk => "HardDrive",
        Kind::Gpu => "Gpu",
        Kind::Stall => "Bug",
        Kind::Program => "AppWindow",
    }
}
/// The kind, one and many.
pub fn kind(t: &I18n, k: Kind, n: usize) -> &'static str {
    let one = n == 1;
    match k {
        Kind::Blue if one => t.tx("tela azul", "blue screen"),
        Kind::Blue => t.tx("telas azuis", "blue screens"),
        Kind::Off if one => t.tx("desligamento inesperado", "unexpected shutdown"),
        Kind::Off => t.tx("desligamentos inesperados", "unexpected shutdowns"),
        Kind::Hardware if one => t.tx("erro de peça", "hardware error"),
        Kind::Hardware => t.tx("erros de peça", "hardware errors"),
        Kind::Disk if one => t.tx("aviso de disco", "disk warning"),
        Kind::Disk => t.tx("avisos de disco", "disk warnings"),
        Kind::Gpu if one => t.tx("erro do driver de vídeo", "graphics driver error"),
        Kind::Gpu => t.tx("erros do driver de vídeo", "graphics driver errors"),
        Kind::Stall if one => t.tx("driver que parou", "driver that stopped"),
        Kind::Stall => t.tx("drivers que pararam", "drivers that stopped"),
        Kind::Program if one => t.tx("programa que fechou", "program that closed"),
        Kind::Program => t.tx("vezes que um programa fechou", "times that a program closed"),
    }
}
fn upper(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}
/// "1 dia e 8 h".
fn long(t: &I18n, s: u64) -> String {
    let (d, h, m) = (s / 86_400, s / 3600 % 24, s / 60 % 60);
    match (d, h) {
        (0, 0) => format!("{} min", m.max(1)),
        (0, _) => format!("{h} h {m} min"),
        _ => format!("{d} {} {h} h", if d == 1 { t.tx("dia e", "day and") } else { t.tx("dias e", "days and") }),
    }
}

/// Who, how sure, and why, for a file that is known.
fn blame(t: &I18n, name: &str) -> Option<(Who, Sure, String)> {
    let (_, who, whose) = module(name)?;
    if *who == Unknown {
        return None;
    }
    // the parts of Windows that everything goes through point the way, but not at themselves
    let through = ["dxgi", "d3d", "dxcore", "dxgkrnl", "dxgmms", "watchdog", "vulkan-1", "opengl32", "cdd", "ndis", "tcpip", "netio", "afd", "wdf0", "wdfldr", "acpi", "pci.", "fltmgr", "storport", "classpnp", "ntfs", "usbxhci", "usbhub", "usbccgp", "ucx", "hidclass", "bthport", "portcls", "ks.sys", "msvcp", "vcruntime", "msvcr"];
    let sure = if through.iter().any(|p| name.to_lowercase().starts_with(p)) { Maybe } else { Likely };
    Some((*who, sure, format!("{}: {} ({name}).", t.tx("Onde o erro aconteceu", "Where the error happened"), of(t, *whose))))
}

fn blue(t: &I18n, c: &Case) -> (Who, Sure, String) {
    let known = stop(c.code);
    if let Some((who, sure, _)) = blame(t, &c.module) {
        let whose = of(t, module(&c.module).unwrap().2);
        return (who, sure, format!("{}: {whose} ({}).", t.tx("O suspeito do Windows", "The suspect of Windows"), c.module));
    }
    if !c.module.is_empty() && module(&c.module).is_none() {
        return (Driver, Likely, format!("{}: {}.", t.tx("O driver suspeito, segundo o Windows", "The driver that Windows suspects"), c.module));
    }
    let text = match known.map(|k| k.who) {
        Some(Screen) => t.tx("O driver ou a própria placa de vídeo.", "The driver, or the graphics card itself."),
        Some(Driver) => t.tx("Um driver. O código não diz qual.", "A driver. The code does not say which."),
        Some(Disk) => t.tx("O disco do Windows, o cabo dele ou arquivos estragados.", "The Windows disk, its cable or damaged files."),
        Some(Memory) => t.tx("Memória com defeito ou rápida demais, ou um driver.", "Faulty memory or memory set too fast, or a driver."),
        Some(Windows) => t.tx("Arquivos do Windows estragados.", "Damaged files of Windows."),
        Some(Hardware) => t.tx("Uma peça: processador, memória, fonte ou calor.", "A part: the processor, the memory, the power supply or heat."),
        Some(Power) => t.tx("O momento de suspender ou acordar.", "The moment of going to sleep or waking."),
        Some(_) => t.tx("Foi de propósito.", "It was on purpose."),
        None => t.tx("O código é raro e o Windows não apontou um culpado.", "The code is rare and Windows did not point at a culprit."),
    };
    known.map_or((Unknown, No, text.into()), |k| (k.who, k.sure, text.into()))
}

fn program(t: &I18n, g: &Group) -> (Who, Sure, String) {
    let l: Vec<&Case> = g.0.iter().filter(|c| !c.hang).collect();
    let Some(c) = l.first() else {
        return (Program, No, t.tx("Ele ficou ocupado ou preso, e o Windows não anota o motivo.", "It was busy or stuck, and Windows does not note the reason.").into());
    };
    if let Some(b) = blame(t, &c.module) {
        return b;
    }
    let code = ERRORS.iter().find(|e| e.0 == c.code);
    if let Some((_, who, text)) = code.filter(|e| e.1 != Program) {
        return (*who, Likely, of(t, *text).into());
    }
    let mut places: Vec<String> = l.iter().map(|c| c.module.to_lowercase()).collect();
    places.sort();
    places.dedup();
    // a fault of the memory does not choose the file of the program
    if l.len() >= 4 && places.len() >= 4 && !places.contains(&c.what.to_lowercase()) {
        return (Memory, Maybe, t.tx("Cada vez o erro foi em um lugar diferente. Isso costuma ser memória com defeito ou overclock, e não o programa.", "Each time the error was in a different place. That is usually faulty memory or an overclock, not the program.").into());
    }
    let why = code.map_or("", |e| of(t, e.2));
    let own = c.module.eq_ignore_ascii_case(&c.what);
    if own || matches!(module(&c.module), Some(m) if m.1 == Program) {
        return (Program, Likely, format!("{} {why}", t.tx("Um erro do próprio programa.", "An error of the program itself.")).trim().into());
    }
    if module(&c.module).is_some() || c.module.is_empty() {
        return (Program, Maybe, format!("{why} {}", t.tx("O registro só mostra onde o erro apareceu, não quem causou.", "The record only shows where the error came up, not who caused it.")).trim().into());
    }
    (Program, Maybe, format!("{} {}, {}. {why}", t.tx("O erro foi em", "The error was in"), c.module, t.tx("que o programa carrega", "which the program loads")).trim().into())
}

pub fn say(t: &I18n, g: &Group) -> Say {
    let (c, n) = (g.last(), g.0.len());
    let color = if g.grave() { P.bad } else if c.kind == Kind::Program || c.kind == Kind::Stall { P.muted } else { P.warn };
    let (title, what, (who, sure, cause)) = match c.kind {
        Kind::Blue => {
            let title = format!("{} 0x{:X}", t.tx("Tela azul", "Blue screen"), c.code);
            (title, stop(c.code).map_or(t.tx("O Windows parou para não estragar nada.", "Windows stopped so as not to damage anything."), |s| of(t, s.text)).to_string(), blue(t, c))
        }
        Kind::Off => {
            let up = c.up.map_or(String::new(), |s| format!(" {} {}.", t.tx("Estava ligado há", "It had been on for"), long(t, s)));
            let (title, what, why) = match c.off {
                Off::Button => (t.tx("Desligado no botão", "Turned off with the button"), t.tx("O botão de energia foi segurado até o PC apagar.", "The power button was held until the PC went off."), (Unknown, Sure::Yes, t.tx("Alguém segurou o botão, em geral porque o PC travou.", "Someone held the button, usually because the PC had frozen."))),
                Off::Sleep => (t.tx("Caiu ao suspender", "Went off while sleeping"), t.tx("O PC apagou enquanto entrava ou saía da suspensão.", "The PC went off while going to sleep or waking."), (Power, Likely, t.tx("Um driver que não dorme direito, ou a energia que faltou.", "A driver that does not sleep well, or a power cut."))),
                Off::Hardware => (t.tx("Apagou por erro de peça", "Went off by a hardware error"), t.tx("O PC apagou, e na volta o processador contou de um erro grave.", "The PC went off, and on the way back the processor told of a serious error."), (Hardware, Likely, t.tx("Processador, memória, tensão ou calor.", "The processor, the memory, voltage or heat."))),
                Off::Cut => (t.tx("Apagou sem avisar", "Went off without warning"), t.tx("O PC apagou ou reiniciou de repente, sem tela azul.", "The PC went off or restarted all of a sudden, without a blue screen."), (Power, Maybe, t.tx("Falta de energia, tomada desligada, botão de reiniciar, fonte fraca, calor ou o PC travado por inteiro. O Windows não sabe distinguir.", "A power cut, a socket switched off, the reset button, a weak power supply, heat, or the whole PC frozen. Windows cannot tell them apart."))),
            };
            (title.into(), format!("{what}{up}"), (why.0, why.1, why.2.to_string()))
        }
        Kind::Hardware => {
            let whose = match &*c.what {
                "cpu" => t.tx("do processador", "of the processor"),
                "memory" => t.tx("da memória", "of the memory"),
                "pci" => t.tx("de uma placa (PCI Express)", "of a card (PCI Express)"),
                _ => t.tx("de uma peça", "of a part"),
            };
            let title = if c.fatal { format!("{} {whose}", t.tx("Erro grave", "Serious error")) } else { format!("{} {whose}", t.tx("Erros corrigidos", "Corrected errors")) };
            let what = if c.fatal { t.tx("Uma peça avisou de um erro que não dava para corrigir.", "A part reported an error that could not be corrected.") } else { t.tx("A peça errou e se corrigiu sozinha. Um ou outro é normal; muitos por dia, não.", "The part failed and corrected itself. One now and then is normal; many a day are not.") };
            let why = match &*c.what {
                "pci" => (Hardware, Maybe, t.tx("Encaixe ruim, extensor (riser) ou economia de energia do PCI Express.", "A loose card, a riser cable or the power saving of PCI Express.")),
                "memory" => (Memory, Likely, t.tx("Memória com defeito ou rápida demais.", "Faulty memory, or memory set too fast.")),
                _ => (Hardware, Likely, t.tx("Overclock, undervolt, calor ou peça com defeito.", "Overclock, undervolt, heat or a faulty part.")),
            };
            (title, what.into(), (why.0, if c.fatal { why.1 } else { Maybe }, why.2.into()))
        }
        Kind::Disk => {
            let volume = c.what.strip_prefix("volume");
            let title = match volume {
                Some(v) => format!("{}{v}", t.tx("Arquivos estragados no disco", "Damaged files on drive")),
                None if c.what.starts_with("port ") => t.tx("Um disco {x} parou de responder", "A {x} disk stopped answering").replace("{x}", &c.what[5..]),
                None => format!("{} {}", t.tx("O disco falhou ao responder: disco", "The disk failed to answer: disk"), c.what),
            };
            let has = |id: u32| g.0.iter().any(|c| c.code == id);
            let (what, sure, why) = if has(55) {
                (t.tx("O Windows achou a lista de arquivos do disco estragada.", "Windows found the list of files of the disk damaged."), Maybe, t.tx("Um desligamento de repente, ou um disco com defeito.", "A sudden shutdown, or a faulty disk."))
            } else if has(7) {
                (t.tx("Um pedaço do disco não pôde ser lido.", "A piece of the disk could not be read."), Likely, t.tx("O disco está com defeito, ou perto disso.", "The disk is failing, or close to it."))
            } else if has(11) || has(51) {
                (t.tx("O disco ou o caminho até ele deu erro.", "The disk or the way to it gave an error."), Maybe, t.tx("Cabo, porta, driver ou o próprio disco.", "The cable, the port, the driver or the disk itself."))
            } else if has(129) {
                (t.tx("O disco ficou mudo e o Windows teve que reiniciar a conexão com ele. O PC congela por alguns segundos.", "The disk went silent and Windows had to restart the connection to it. The PC freezes for some seconds."), Maybe, t.tx("Cabo, porta, economia de energia do disco ou um disco com defeito.", "The cable, the port, the power saving of the disk or a faulty disk."))
            } else {
                (t.tx("O disco demorou e o Windows teve que pedir de novo. Nada se perdeu, mas o PC pode engasgar.", "The disk was slow and Windows had to ask again. Nothing was lost, but the PC may stutter."), Maybe, t.tx("Cabo, economia de energia do disco ou um disco cansado.", "The cable, the power saving of the disk or a worn disk."))
            };
            (title, what.into(), (Disk, sure, why.into()))
        }
        Kind::Gpu if !c.fatal => (
            t.tx("O driver de vídeo anotou um erro", "The graphics driver wrote down an error").into(),
            t.tx("Um trabalho falhou na placa de vídeo, sem sinal de que ela reiniciou. Se nada piscou nem fechou, pode ignorar.", "A piece of work failed in the graphics card, with no sign that it restarted. If nothing flickered or closed, you can ignore it.").into(),
            (Screen, Maybe, t.tx("Um programa ou jogo, o driver ou um overclock no limite.", "A program or game, the driver, or an overclock at its limit.").into()),
        ),
        Kind::Gpu => (
            t.tx("O driver de vídeo caiu e voltou", "The graphics driver went down and came back").into(),
            t.tx("A placa de vídeo parou de responder e o Windows a reiniciou. A tela pisca ou o jogo fecha.", "The graphics card stopped answering and Windows restarted it. The screen flickers or the game closes.").into(),
            (Screen, Likely, t.tx("O driver, o overclock ou o calor da placa de vídeo.", "The driver, the overclock or the heat of the graphics card.").into()),
        ),
        Kind::Stall => {
            let known = stop(c.code);
            let name = if c.code == 0 { c.what.clone() } else { format!("0x{:X}", c.code) };
            let what = known.map_or_else(|| t.tx("Um driver demorou demais e o Windows guardou um arquivo sobre isso, sem parar.", "A driver took too long and Windows kept a file about it, without stopping.").into(), |s| format!("{} {}", of(t, s.text), t.tx("O Windows seguiu sem parar.", "Windows went on without stopping.")));
            (format!("{} ({name})", t.tx("Um driver travou por um momento", "A driver hung for a moment")), what, known.map_or((Driver, No, t.tx("O Windows não apontou um culpado.", "Windows did not point at a culprit.").into()), |s| (s.who, Maybe, t.tx("Um driver ou o aparelho dele.", "A driver, or its device.").into())))
        }
        Kind::Program => {
            let hangs = g.0.iter().filter(|c| c.hang).count();
            let what = match (n - hangs, hangs) {
                (0, 1) => t.tx("Parou de responder e foi fechado.", "Stopped answering and was closed.").to_string(),
                (0, h) => t.tx("Parou de responder {n} vezes.", "Stopped answering {n} times.").replace("{n}", &h.to_string()),
                (1, 0) => t.tx("Fechou sozinho por um erro.", "Closed by itself because of an error.").into(),
                (e, 0) => t.tx("Fechou sozinho {n} vezes por um erro.", "Closed by itself {n} times because of an error.").replace("{n}", &e.to_string()),
                (e, h) => t.tx("Fechou por erro: {e}. Parou de responder: {h}.", "Closed by an error: {e}. Stopped answering: {h}.").replace("{e}", &e.to_string()).replace("{h}", &h.to_string()),
            };
            (if c.what.is_empty() { t.tx("Um programa", "A program").into() } else { c.what.clone() }, what, program(t, g))
        }
    };
    let (todo, mut go) = todo(t, who, c);
    if c.kind == Kind::Disk && (c.what.starts_with("port ") || c.what.starts_with(|d: char| d.is_ascii_digit())) {
        go = vec![Go::Page("disk-rescue", "health")];
    }
    Say { icon: icon(c.kind), color, title, what, cause, sure, todo, go, detail: detail(c) }
}

/// Codes and names of files, never a folder: it may have the name of the person.
fn detail(c: &Case) -> Vec<String> {
    let mut l = vec![];
    match c.kind {
        Kind::Blue | Kind::Stall => {
            l.push(format!("0x{:08X}{}", c.code, stop(c.code).map_or(String::new(), |s| format!(" {}", s.name))));
            if c.params.iter().any(|p| *p != 0) {
                l.push(c.params.iter().map(|p| format!("0x{p:X}")).collect::<Vec<_>>().join(", "));
            }
        }
        Kind::Program if !c.hang => l.push(format!("0x{:08X}", c.code)),
        Kind::Hardware => l.push(format!("WHEA-Logger {}", c.code)),
        Kind::Disk => l.push(format!("{} {}", match c.code {
            55 => "Ntfs",
            129 if c.what.ends_with("SATA") => "storahci",
            129 => "stornvme",
            _ => "disk",
        }, c.code)),
        _ => {}
    }
    if !c.module.is_empty() {
        l.push(c.module.clone());
    }
    if let Some(f) = c.file.as_ref().and_then(|f| f.file_name()) {
        l.push(f.to_string_lossy().into_owned());
    }
    l
}

/// All of it in one look: colour, title and a line.
pub fn verdict(t: &I18n, f: &Found) -> (Color32, String, String) {
    if f.days == 0 && f.groups.is_empty() {
        return (P.muted, t.tx("O registro do Windows está vazio", "The record of Windows is empty").into(), t.tx("Ele foi apagado hoje. O que acontecer de agora em diante aparece aqui.", "It was cleared today. What happens from now on shows here.").into());
    }
    let days = f.days.max(1);
    let when = if days == 1 { t.tx("no último dia", "in the last day").to_string() } else { t.tx("em {n} dias", "in {n} days").replace("{n}", &days.to_string()) };
    let short = if f.days < DAYS { t.tx(" O registro do Windows só vai até aí.", " The record of Windows only goes back that far.") } else { "" };
    let count = |k: Kind| f.groups.iter().filter(|g| g.last().kind == k).map(|g| g.0.len()).sum::<usize>();
    let first = |k: Kind| f.groups.iter().find(|g| g.last().kind == k);
    let some = |k: Kind| (count(k), format!("{} {}", count(k), kind(t, k, count(k))));
    let programs = count(Kind::Program);
    // the worst of them gives the title, and the others the line
    let order = [Kind::Blue, Kind::Hardware, Kind::Disk, Kind::Off, Kind::Gpu];
    let grave = |k: &Kind| matches!(k, Kind::Blue) || f.groups.iter().any(|g| g.last().kind == *k && g.grave());
    let there: Vec<Kind> = order.into_iter().filter(|k| count(*k) > 0 && *k != Kind::Hardware || f.groups.iter().any(|g| g.last().kind == *k && (g.grave() || g.0.len() >= 10))).collect();
    let Some(worst) = there.iter().find(|k| grave(k)).or(there.first()).copied() else {
        let line = match programs {
            0 => t.tx("Nenhuma tela azul, nenhum desligamento de repente, nenhum programa que fechou.", "No blue screen, no sudden shutdown, no program that closed.").to_string(),
            1 => t.tx("Só um programa que fechou sozinho uma vez.", "Only one program that closed by itself once.").into(),
            n => t.tx("Só programas que fecharam sozinhos: {n} vezes.", "Only programs that closed by themselves: {n} times.").replace("{n}", &n.to_string()),
        };
        return (P.ok, format!("{} {when}", t.tx("Nada grave", "Nothing serious")), line + short);
    };
    let title = format!("{} {when}", some(worst).1);
    let mut line = match (worst, first(worst)) {
        (Kind::Blue, Some(g)) => {
            let (who, sure, _) = blue(t, g.last());
            let a = match who {
                Screen => t.tx("o driver da placa de vídeo", "the driver of the graphics card"),
                Driver => t.tx("um driver", "a driver"),
                Disk => t.tx("o disco", "the disk"),
                Memory => t.tx("a memória", "the memory"),
                Windows => t.tx("arquivos do Windows", "files of Windows"),
                Hardware => t.tx("uma peça do PC", "a part of the PC"),
                Power => t.tx("a suspensão", "the sleep mode"),
                Guard => t.tx("um anti-cheat", "an anti-cheat"),
                _ => "",
            };
            if a.is_empty() {
                String::new()
            } else {
                let lead = match (sure, count(worst)) {
                    (Likely | Sure::Yes, 1) => t.tx("Causa provável", "Likely cause"),
                    (Likely | Sure::Yes, _) => t.tx("Causa provável da última", "Likely cause of the last one"),
                    (_, 1) => t.tx("A causa pode ser", "The cause may be"),
                    _ => t.tx("A causa da última pode ser", "The cause of the last one may be"),
                };
                format!("{lead}: {a}.")
            }
        }
        (Kind::Off, _) => t.tx("Sem tela azul: energia, fonte, calor ou PC travado.", "Without a blue screen: power, power supply, heat or a frozen PC.").into(),
        (Kind::Disk, _) if grave(&Kind::Disk) => t.tx("Copie o que é importante para outro lugar.", "Copy what matters to another place.").into(),
        _ => String::new(),
    };
    let rest: Vec<String> = there.iter().filter(|k| **k != worst).map(|k| some(*k).1).chain((programs > 0).then(|| some(Kind::Program).1)).collect();
    if !rest.is_empty() {
        line = format!("{line} {}: {}.", t.tx("Também", "Also"), rest.join(", ")).trim().into();
    }
    (if grave(&worst) { P.bad } else { P.warn }, upper(&title), line + short)
}

/// The text for a forum or for who helps: what happened and the codes, without folders, the name of the PC or of the person.
pub fn report(t: &I18n, f: &Found, pc: &[(&str, String)]) -> String {
    let mut l = vec![t.tx("Travamentos do PC, pelo DarkHub", "Crashes of the PC, by DarkHub").to_string()];
    l.extend(pc.iter().filter(|p| !p.1.is_empty()).map(|(k, v)| format!("{k}: {v}")));
    let (_, title, line) = verdict(t, f);
    l.extend([String::new(), title, line]);
    for g in &f.groups {
        let s = say(t, g);
        l.push(String::new());
        l.push(format!("* {}{}", s.title, if g.0.len() > 1 { format!(" ({}x)", g.0.len()) } else { String::new() }));
        l.push(format!("  {}", s.what));
        let when: Vec<String> = g.0.iter().take(8).map(|c| crate::when(t, c.at)).collect();
        l.push(format!("  {}: {}{}", t.tx("Quando", "When"), when.join(", "), if g.0.len() > when.len() { "..." } else { "" }));
        l.push(format!("  {} ({}): {}", t.tx("Causa", "Cause"), s.sure.word(t).to_lowercase(), s.cause));
        if !s.detail.is_empty() {
            l.push(format!("  {}", s.detail.join(" | ")));
        }
    }
    let mut out = l.join("\n");
    for (k, by) in [("USERNAME", t.tx("<usuário>", "<user>")), ("COMPUTERNAME", "<PC>")] {
        if let Ok(name) = std::env::var(k) {
            out = hide(&out, &name, by);
        }
    }
    out
}
/// `name` out of the text, also from "name-tool.exe". Shorter than three letters it is more likely a word of ours.
fn hide(text: &str, name: &str, by: &str) -> String {
    if name.chars().count() < 3 {
        return text.into();
    }
    regex::RegexBuilder::new(&format!(r"\b{}\b", regex::escape(name))).case_insensitive(true).build().map_or_else(|_| text.into(), |r| r.replace_all(text, regex::NoExpand(by)).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crashes::tests::xml;
    use crate::crashes::{Event, sort};
    use dh_core::i18n::Lang;

    fn e(source: &str, id: u32, at: &str, data: &[&str]) -> Event {
        Event::read(&xml(source, id, 2, at, data, "")).unwrap()
    }
    fn app(n: u32, name: &str, module: &str, code: &str) -> Event {
        e("Application Error", 1000, &format!("2026-12-01T10:00:{n:02}Z"), &[name, "1", "0", module, "1", "0", code])
    }
    fn bug(n: u32, code: &str, driver: &str) -> Vec<Event> {
        let at = format!("2026-12-{n:02}T10:00:00Z");
        let mut l = vec![e("Microsoft-Windows-WER-SystemErrorReporting", 1001, &at, &[&format!("param1={code} (0x1, 0x2, 0x3, 0x4)")])];
        if !driver.is_empty() {
            l.push(e("Microsoft-Windows-WER-SystemErrorReporting", 1019, &at, &[&format!("SuspectedDriver={driver}")]));
        }
        l
    }
    fn found(l: Vec<Event>) -> Found {
        Found { groups: sort(l, &[], 0), days: 30, ..Default::default() }
    }

    #[test]
    fn codes_are_there_once_and_have_words() {
        for (n, a) in STOPS.iter().enumerate() {
            assert!(!STOPS[..n].iter().any(|b| b.code == a.code), "{:X} twice", a.code);
            assert!(a.text.0.ends_with('.') && a.text.1.ends_with('.') && !a.name.contains(' '));
        }
        assert!(STOPS.len() >= 40);
        // a name that begins like one of an earlier line would get the words of that one
        for (l, _, _) in MODULES {
            for p in *l {
                assert!(std::ptr::eq(module(p).unwrap().0, *l), "{p} belongs to two");
            }
        }
    }
    #[test]
    fn the_file_where_it_broke_points_at_who() {
        let t = I18n::new(Lang::En);
        for (module, code, who, sure) in [
            ("nvwgf2umx.dll", "c0000005", Screen, Likely),
            ("dxgi.dll", "c0000005", Screen, Maybe),
            ("GameOverlayRenderer64.dll", "c0000005", Overlay, Likely),
            ("game.exe", "c0000005", Program, Likely),
            ("ntdll.dll", "c0000374", Program, Maybe),
            ("KERNELBASE.dll", "887a0005", Screen, Likely),
            ("KERNELBASE.dll", "c0000135", Runtime, Likely),
            ("engine.dll", "c0000005", Program, Maybe),
            ("nvngx_dlssg.dll", "c0000005", Upscale, Likely),
        ] {
            let f = found(vec![app(0, "game.exe", module, code)]);
            let got = program(&t, &f.groups[0]);
            assert_eq!((got.0, got.1), (who, sure), "{module} {code}: {}", got.2);
        }
        // everywhere a different place
        let f = found(vec![app(0, "g.exe", "a.dll", "c0000005"), app(1, "g.exe", "b.dll", "c0000005"), app(2, "g.exe", "ntdll.dll", "c0000005"), app(3, "g.exe", "g.exe", "c0000005")]);
        assert_eq!(program(&t, &f.groups[0]).0, Program, "one of them was in itself");
        let f = found(vec![app(0, "g.exe", "a.dll", "c0000005"), app(1, "g.exe", "b.dll", "c0000005"), app(2, "g.exe", "c.dll", "c0000005"), app(3, "g.exe", "ntdll.dll", "c0000005")]);
        assert_eq!(program(&t, &f.groups[0]).0, Memory);
    }
    #[test]
    fn the_verdict_is_calm_or_names_the_worst() {
        let t = I18n::new(Lang::Pt);
        let (c, title, line) = verdict(&t, &found(vec![]));
        assert_eq!((c, &*title), (P.ok, "Nada grave em 30 dias"));
        assert!(line.starts_with("Nenhuma"));
        assert_eq!(verdict(&t, &found(vec![app(0, "a.exe", "a.exe", "c0000005")])).0, P.ok);
        let l = [bug(1, "0x0000001a", ""), bug(2, "0x0000003b", ""), bug(3, "0x00000116", "nvlddmkm.sys"), vec![app(0, "a.exe", "a.exe", "c0000005")]].concat();
        let (c, title, line) = verdict(&t, &found(l));
        assert_eq!((c, &*title, &*line), (P.bad, "3 telas azuis em 30 dias", "Causa provável da última: o driver da placa de vídeo. Também: 1 programa que fechou."));
        let empty = Found { days: 0, ..Default::default() };
        assert_eq!(verdict(&t, &empty).0, P.muted, "an empty log proves nothing");
        assert!(verdict(&t, &Found { days: 3, ..Default::default() }).1.contains("3 dias"));
    }
    #[test]
    fn every_kind_has_all_its_words() {
        let whea = "Microsoft-Windows-WHEA-Logger";
        let at = "2026-12-01T10:00:00Z";
        let l = [bug(1, "0x00000124", ""), bug(2, "0x0000dead", ""), bug(3, "0x000000d1", "weird.sys"), vec![
            e(whea, 47, at, &["a"]), e(whea, 17, at, &["a"]), e(whea, 19, at, &["a"]), e(whea, 1, at, &["a"]),
            e("disk", 153, at, &[r"\Device\Harddisk0\DR0"]), e("disk", 7, at, &[r"\Device\Harddisk1\DR0"]), e("disk", 11, at, &[r"\Device\Harddisk2\DR0"]), e("Ntfs", 55, at, &["DriveName=C:"]),
            e("Display", 4101, at, &["nvlddmkm"]), e("nvlddmkm", 153, "2026-12-02T10:00:00Z", &["", "Error occurred"]), e("Application Hang", 1002, at, &["a.exe"]), app(1, "", "", ""),
            e("Microsoft-Windows-Kernel-Power", 41, "2026-12-05T10:00:00Z", &["BugcheckCode=0"]),
        ]].concat();
        let f = found(l);
        for lang in [Lang::Pt, Lang::En] {
            let t = I18n::new(lang);
            for g in &f.groups {
                let s = say(&t, g);
                for x in [&s.title, &s.what, &s.cause, &s.todo.to_string()] {
                    assert!(!x.trim().is_empty() && !x.contains("  ") && !x.contains("{n}"), "{:?}: {x:?}", g.last().kind);
                }
                assert!(s.go.iter().all(|g| !matches!(g, Go::Page(p, _) if dh_core::nav::find(p).is_none())), "a button to a page that is not there");
            }
            assert!(report(&t, &f, &[]).lines().count() > f.groups.len() * 4);
        }
    }
    #[test]
    fn the_name_of_the_person_stays_out() {
        assert_eq!(hide("ana.exe fechou; banana", "Ana", "<x>"), "<x>.exe fechou; banana");
        assert_eq!(hide("jo.exe", "jo", "<x>"), "jo.exe");
        assert_eq!(hide("a$1b PC-1", "PC-1", "$1"), "a$1b $1");
    }
}
