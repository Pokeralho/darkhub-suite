//! The ports of each hub, as the USB driver of Windows tells them: which are there, how fast what is plugged in talks and how much
//! power it asks for. Only reads.
use crate::pnp;
use windows::Win32::Devices::DeviceAndDriverInstallation::{CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_ListW, CR_SUCCESS};
use windows::Win32::Foundation::HANDLE;
use windows::core::{GUID, HSTRING};

const HUB: GUID = GUID::from_u128(0xf18a0e88_c30c_11d0_8815_00a0c906bed8);
// CTL_CODE(FILE_DEVICE_USB, n, METHOD_BUFFERED, FILE_ANY_ACCESS)
const NODE: u32 = 0x220408;
const DESCRIPTOR: u32 = 0x220410;
const CONNECTION: u32 = 0x220448;
const CONNECTOR: u32 = 0x220458;
const CONNECTION_V2: u32 = 0x22045C;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Speed { Low, Full, High, Super, Plus }
/// What a port and the device in it agreed on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Link {
    pub speed: Speed,
    /// It would be faster in a USB 3 port.
    pub faster: bool,
    /// The most power that the device asks for.
    pub milliamps: Option<u32>,
}

/// One port as a hub numbers it.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Raw {
    pub number: u32,
    /// A person can reach it; the others are soldered to something inside the PC.
    reach: bool,
    round: bool,
    /// The hub and the number of the other half: a USB 3 connector is one port for USB 2 and another for USB 3.
    other: Option<(String, u32)>,
    used: bool,
    link: Option<Link>,
}
impl Raw {
    /// Of a hub that does not answer: something is in this port, and that is all.
    pub fn seen(number: u32) -> Self {
        Self { number, reach: true, used: true, ..Default::default() }
    }
}
/// One connector, which may be two ports.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Socket {
    /// Id of the hub and number.
    pub at: Vec<(String, u32)>,
    pub reach: bool,
    /// USB-C.
    pub round: bool,
    pub used: bool,
    pub link: Option<Link>,
}
impl Socket {
    pub fn is(&self, hub: &str, port: u32) -> bool {
        self.at.iter().any(|a| a.0.eq_ignore_ascii_case(hub) && a.1 == port)
    }
}

fn le(b: &[u8], at: usize, n: usize) -> u32 {
    b.get(at..at + n).map_or(0, |b| b.iter().rev().fold(0, |v, x| v << 8 | u32::from(*x)))
}
/// USB_NODE_CONNECTION_INFORMATION_EX, then its V2 with what only USB 3 knows, then the first bytes of the configuration.
fn link(ex: &[u8], v2: &[u8], config: &[u8]) -> Option<Link> {
    if le(ex, 31, 4) != 1 {
        return None; // DeviceConnected
    }
    let flags = le(v2, 12, 4);
    let speed = match ex.get(23)? {
        _ if flags & 4 != 0 => Speed::Plus,
        _ if flags & 1 != 0 => Speed::Super,
        0 => Speed::Low,
        1 => Speed::Full,
        2 => Speed::High,
        _ => Speed::Super,
    };
    // bMaxPower counts in 2 mA, and in 8 mA for USB 3
    let power = (config.len() >= 9 && config[1] == 2).then(|| u32::from(config[8]) * if speed >= Speed::Super { 8 } else { 2 });
    Some(Link { speed, faster: speed < Speed::Super && flags & 2 != 0, milliamps: power.filter(|p| *p > 0) })
}
/// USB_PORT_CONNECTOR_PROPERTIES: a person can reach it, it is USB-C, and the hub and number of its other half.
fn connector(b: &[u8], own: &str) -> (bool, bool, Option<(String, u32)>) {
    let (bits, port) = (le(b, 8, 4), le(b, 14, 2));
    let name: Vec<u16> = b.get(16..).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    // "USB#ROOT_HUB30#5&1&0&0#{f18a0e88-...}" is the hub USB\ROOT_HUB30\5&1&0&0; without a name it is the same hub
    let name = String::from_utf16_lossy(&name);
    let hub = name.trim_start_matches(['\\', '?', '.']).split("#{").next().unwrap_or("").replace('#', r"\");
    (bits & 1 != 0, bits & 8 != 0, (port > 0).then(|| (if hub.is_empty() { own.to_string() } else { hub }, port)))
}

/// The ports of the hub `id`. `None`: the driver did not answer.
pub fn read(id: &str) -> Option<Vec<Raw>> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    let mut b = vec![0u16; 1024];
    if unsafe { CM_Get_Device_Interface_ListW(&HUB, &HSTRING::from(id), &mut b, CM_GET_DEVICE_INTERFACE_LIST_PRESENT) } != CR_SUCCESS {
        return None;
    }
    let path = String::from_utf16_lossy(b.split(|c| *c == 0).next()?);
    let f = std::fs::OpenOptions::new().write(true).share_mode(3).open(path).ok()?;
    // question and answer share one buffer, as long as the longest of them
    let ask = |code: u32, question: &[u8], room: usize| -> Option<Vec<u8>> {
        let mut b = vec![0u8; room];
        b[..question.len()].copy_from_slice(question);
        let mut n = 0;
        // SAFETY: the buffer lives through the call and has the length that is given
        unsafe { windows::Win32::System::IO::DeviceIoControl(HANDLE(f.as_raw_handle()), code, Some(b.as_ptr().cast()), room as u32, Some(b.as_mut_ptr().cast()), room as u32, Some(&mut n), None) }.ok()?;
        b.truncate(n as usize);
        Some(b)
    };
    let count = u32::from(*ask(NODE, &[], 76)?.get(6)?);
    Some((1..=count).map(|n| {
        let port = n.to_le_bytes();
        let ex = ask(CONNECTION, &port, 35 + 30 * 16).unwrap_or_default();
        let v2 = ask(CONNECTION_V2, &[port, 16u32.to_le_bytes(), 4u32.to_le_bytes()].concat(), 16).unwrap_or_default();
        let used = le(&ex, 31, 4) != 0;
        // the first 9 bytes of its first configuration
        let config = if used { ask(DESCRIPTOR, &[&port[..], &[0x80, 6, 0, 2, 0, 0, 9, 0]].concat(), 12 + 9) } else { None }.unwrap_or_default();
        let (reach, round, other) = ask(CONNECTOR, &port, 1024).map_or((true, false, None), |b| connector(&b, id));
        Raw { number: n, reach, round, other, used, link: link(&ex, &v2, config.get(12..).unwrap_or_default()) }
    }).collect())
}

/// The connectors of each hub: the two halves of one are together, in the hub that comes first.
pub fn sockets(hubs: &[(String, Vec<Raw>)]) -> Vec<Vec<Socket>> {
    let mut all: Vec<(usize, Socket, Option<(String, u32)>)> = vec![];
    for (n, (id, ports)) in hubs.iter().enumerate() {
        for p in ports {
            let half = all.iter().position(|(_, s, wants)| p.other.as_ref().is_some_and(|o| s.is(&o.0, o.1)) || wants.as_ref().is_some_and(|w| w.0.eq_ignore_ascii_case(id) && w.1 == p.number));
            let s = match half {
                Some(i) => &mut all[i].1,
                None => {
                    all.push((n, Socket::default(), p.other.clone()));
                    &mut all.last_mut().expect("just added").1
                }
            };
            s.at.push((id.clone(), p.number));
            (s.reach, s.round, s.used) = (s.reach || p.reach, s.round || p.round, s.used || p.used);
            if p.link.is_some_and(|l| s.link.is_none_or(|o| l.speed > o.speed)) {
                s.link = p.link;
            }
        }
    }
    let mut out = vec![vec![]; hubs.len()];
    for (n, s, _) in all {
        out[n].push(s);
    }
    out
}

/// What is plugged in now, to notice when it changes.
pub fn plugged() -> Vec<String> {
    pnp::present_on("USB")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ex(speed: u8, status: u32) -> Vec<u8> {
        let mut b = vec![0u8; 35];
        (b[0], b[23]) = (3, speed);
        b[31..35].copy_from_slice(&status.to_le_bytes());
        b
    }
    fn v2(flags: u32) -> Vec<u8> {
        [3u32, 16, 7, flags].iter().flat_map(|v| v.to_le_bytes()).collect()
    }
    #[test]
    fn speed_and_power() {
        let config = [9, 2, 0, 0, 1, 1, 0, 0xA0, 49];
        assert_eq!(link(&ex(2, 1), &v2(0), &config), Some(Link { speed: Speed::High, faster: false, milliamps: Some(98) }));
        assert_eq!(link(&ex(2, 1), &v2(2), &[]), Some(Link { speed: Speed::High, faster: true, milliamps: None }), "a USB 3 device in a USB 2 port");
        assert_eq!(link(&ex(3, 1), &v2(3), &config), Some(Link { speed: Speed::Super, faster: false, milliamps: Some(392) }));
        assert_eq!(link(&ex(3, 1), &v2(15), &[]).map(|l| l.speed), Some(Speed::Plus));
        assert_eq!(link(&ex(0, 1), &[], &[]).map(|l| l.speed), Some(Speed::Low), "a hub that does not know USB 3");
        assert_eq!((link(&ex(2, 0), &v2(0), &config), link(&[], &[], &[])), (None, None));
    }
    #[test]
    fn a_connector_names_its_other_half() {
        let b = |bits: u32, port: u16, hub: &str| [[1u32.to_le_bytes(), 60u32.to_le_bytes(), bits.to_le_bytes()].concat(), 0u16.to_le_bytes().to_vec(), port.to_le_bytes().to_vec(), hub.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()].concat();
        assert_eq!(connector(&b(1, 17, ""), "H"), (true, false, Some(("H".into(), 17))));
        assert_eq!(connector(&b(9, 2, r"USB#ROOT_HUB30#5&1&0#{f18a0e88-c30c-11d0-8815-00a0c906bed8}"), "H"), (true, true, Some((r"USB\ROOT_HUB30\5&1&0".into(), 2))));
        assert_eq!((connector(&b(0, 0, ""), "H"), connector(&[], "H")), ((false, false, None), (false, false, None)));
    }
    #[test]
    fn two_ports_are_one_connector() {
        let p = |number, other: Option<(&str, u32)>, speed: Option<Speed>| Raw { number, reach: true, other: other.map(|o| (o.0.into(), o.1)), used: speed.is_some(), link: speed.map(|speed| Link { speed, faster: false, milliamps: None }), ..Default::default() };
        // the root hub has both halves; an external hub of USB 3 comes as two hubs
        let hubs = [
            ("ROOT".to_string(), vec![p(1, Some(("ROOT", 3)), None), p(2, None, Some(Speed::High)), p(3, Some(("ROOT", 1)), Some(Speed::Super))]),
            ("A".into(), vec![p(1, Some(("b", 1)), Some(Speed::High))]),
            ("B".into(), vec![p(1, None, None)]),
        ];
        let s = sockets(&hubs);
        assert_eq!(s.iter().map(Vec::len).collect::<Vec<_>>(), [2, 1, 0]);
        assert!(s[0][0].used && s[0][0].is("root", 3) && s[0][0].link.unwrap().speed == Speed::Super && !s[0][1].is("ROOT", 1));
        assert!(s[1][0].is("B", 1) && s[1][0].used);
    }
}
