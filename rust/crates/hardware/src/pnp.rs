//! Devices as Windows' own device manager API sees them (cfgmgr32).
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::{DEVPKEY_Device_ConfigFlags, DEVPROPTYPE};
use windows::Win32::Foundation::DEVPROPKEY;
use windows::core::HSTRING;

pub struct Node {
    pub id: String,
    inst: u32,
}

fn strings(b: &[u16]) -> Vec<String> {
    b.split(|c| *c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}

/// Every device Windows remembers, or only one bus ("USB", "HID"...). Includes what is unplugged.
pub fn ids(bus: Option<&str>) -> Vec<String> {
    known(bus.unwrap_or(""), if bus.is_some() { CM_GETIDLIST_FILTER_ENUMERATOR } else { CM_GETIDLIST_FILTER_NONE })
}
/// Only what is plugged in now.
pub fn present() -> Vec<String> {
    known("", CM_GETIDLIST_FILTER_PRESENT)
}
/// The same for one bus.
pub fn present_on(bus: &str) -> Vec<String> {
    known(bus, CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT)
}
fn known(filter: &str, flag: u32) -> Vec<String> {
    let (filter, mut n) = (HSTRING::from(filter), 0);
    unsafe {
        if CM_Get_Device_ID_List_SizeW(&mut n, &filter, flag) != CR_SUCCESS {
            return vec![];
        }
        let mut b = vec![0u16; n as usize + 1024]; // room for something plugged in just now
        if CM_Get_Device_ID_ListW(&filter, &mut b, flag) != CR_SUCCESS {
            return vec![];
        }
        strings(&b)
    }
}

/// `gone`: also find it when it is not plugged in.
pub fn node(id: &str, gone: bool) -> Option<Node> {
    let mut inst = 0;
    let r = unsafe { CM_Locate_DevNodeW(&mut inst, &HSTRING::from(id), if gone { CM_LOCATE_DEVNODE_PHANTOM } else { CM_LOCATE_DEVNODE_NORMAL }) };
    (r == CR_SUCCESS).then(|| Node { id: id.into(), inst })
}

impl Node {
    fn raw(&self, key: &DEVPROPKEY) -> Option<Vec<u8>> {
        let mut b = vec![0u8; 1024];
        loop {
            let (mut kind, mut n) = (DEVPROPTYPE::default(), b.len() as u32);
            match unsafe { CM_Get_DevNode_PropertyW(self.inst, key, &mut kind, Some(b.as_mut_ptr()), &mut n, 0) } {
                CR_SUCCESS if n > 0 => {
                    b.truncate(n as usize);
                    return Some(b);
                }
                CR_BUFFER_SMALL if n as usize > b.len() => b.resize(n as usize, 0),
                _ => return None,
            }
        }
    }
    /// Text or list of texts.
    pub fn list(&self, key: &DEVPROPKEY) -> Vec<String> {
        strings(&self.raw(key).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    }
    pub fn text(&self, key: &DEVPROPKEY) -> String {
        self.list(key).into_iter().next().unwrap_or_default()
    }
    pub fn num(&self, key: &DEVPROPKEY) -> Option<u32> {
        Some(u32::from_le_bytes(self.raw(key)?.get(..4)?.try_into().ok()?))
    }
    /// A GUID, only to compare it with others.
    pub fn guid(&self, key: &DEVPROPKEY) -> Option<u128> {
        Some(u128::from_le_bytes(self.raw(key)?.get(..16)?.try_into().ok()?))
    }
    /// Unix ms.
    pub fn time(&self, key: &DEVPROPKEY) -> Option<i64> {
        let ft = u64::from_le_bytes(self.raw(key)?.get(..8)?.try_into().ok()?);
        (ft > 0).then(|| (ft / 10_000) as i64 - 11_644_473_600_000)
    }
    /// Problem code of the device manager; 0 = working.
    pub fn problem(&self) -> Option<u32> {
        let (mut status, mut code) = (CM_DEVNODE_STATUS_FLAGS::default(), CM_PROB::default());
        let r = unsafe { CM_Get_DevNode_Status(&mut status, &mut code, self.inst, 0) };
        (r == CR_SUCCESS).then_some(if status.0 & DN_HAS_PROBLEM.0 != 0 { code.0 } else { 0 })
    }
    pub fn parent(&self) -> Option<Node> {
        let (mut inst, mut b) = (0, [0u16; 201]);
        unsafe {
            if CM_Get_Parent(&mut inst, self.inst, 0) != CR_SUCCESS || CM_Get_Device_IDW(inst, &mut b, 0) != CR_SUCCESS {
                return None;
            }
        }
        Some(Node { id: strings(&b).into_iter().next()?, inst })
    }
    /// The largest piece of memory that Windows gave this device (bytes): how much of a graphics card the processor sees at once.
    pub fn memory(&self) -> Option<u64> {
        let mut most = None;
        unsafe {
            let mut conf = 0;
            if CM_Get_First_Log_Conf(Some(&mut conf), self.inst, ALLOC_LOG_CONF) != CR_SUCCESS {
                return None;
            }
            for kind in [ResType_Mem, ResType_MemLarge] {
                let mut last = conf;
                loop {
                    let mut next = 0;
                    let more = CM_Get_Next_Res_Des(&mut next, last, kind, None, 0) == CR_SUCCESS;
                    if last != conf {
                        let _ = CM_Free_Res_Des_Handle(last);
                    }
                    if !more {
                        break;
                    }
                    let mut size = 0;
                    if CM_Get_Res_Des_Data_Size(&mut size, next, 0) == CR_SUCCESS {
                        let mut b = vec![0u8; size as usize];
                        // both kinds begin with a count and a type (32 bits each), then the first and the last address
                        let at = |b: &[u8], n: usize| Some(u64::from_le_bytes(b.get(n..n + 8)?.try_into().ok()?));
                        if CM_Get_Res_Des_Data(next, b.as_mut_ptr().cast(), size, 0) == CR_SUCCESS && let (Some(from), Some(to)) = (at(&b, 8), at(&b, 16)) {
                            most = most.max(to.checked_sub(from).map(|n| n + 1));
                        }
                    }
                    last = next;
                }
            }
            let _ = CM_Free_Log_Conf_Handle(conf);
        }
        most
    }
    pub fn enable(&self) -> Result<(), String> {
        let r = unsafe { CM_Enable_DevNode(self.inst, 0) };
        if r == CR_SUCCESS { Ok(()) } else { Err(format!("cfgmgr32 0x{:02X}", r.0)) }
    }
    /// `keep`: stays off after a restart, like in the device manager. Without it the next start of Windows brings it back.
    pub fn disable(&self, keep: bool) -> Result<(), String> {
        let off = || unsafe { CM_Disable_DevNode(self.inst, CM_DISABLE_UI_NOT_OK | if keep { CM_DISABLE_PERSIST } else { 0 }) };
        let mut r = off();
        if keep && r == CR_SUCCESS && !self.stays_off() {
            // it was already off for a while and Windows may only write it down when it really switches
            unsafe { CM_Enable_DevNode(self.inst, 0) };
            r = off();
        }
        if r == CR_SUCCESS {
            return Ok(());
        }
        // a refused "off" stays noted in Windows: the device would come up off after the next restart
        unsafe { CM_Enable_DevNode(self.inst, 0) };
        Err(if r == CR_REMOVE_VETOED { "busy".into() } else { format!("cfgmgr32 0x{:02X}", r.0) })
    }
    /// Windows leaves it off at the next start too (CONFIGFLAG_DISABLED).
    pub fn stays_off(&self) -> bool {
        self.num(&DEVPKEY_Device_ConfigFlags).is_some_and(|f| f & 1 != 0)
    }
    /// `Err` carries who is holding it, when Windows says.
    pub fn eject(&self) -> Result<(), String> {
        let (mut why, mut who) = (PNP_VETO_TYPE::default(), [0u16; 260]);
        let r = unsafe { CM_Request_Device_EjectW(self.inst, Some(&mut why), Some(&mut who), 0) };
        match why {
            PNP_VETO_TYPE(0) if r == CR_SUCCESS => Ok(()),
            // OutstandingOpen and Device: Windows only names the volume or the disk, by its internal path
            PNP_VETO_TYPE(5 | 6) => Err(String::new()),
            _ => Err(strings(&who).into_iter().next().unwrap_or_default()),
        }
    }
}
