//! Saved Wi-Fi networks, from Windows' own list. The password is only read for the network the user asks about.
use serde_json::{Map, Value};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::NetworkManagement::WiFi::*;
use windows::core::{GUID, HSTRING, PWSTR};

struct Client(HANDLE);
impl Drop for Client {
    fn drop(&mut self) {
        unsafe { WlanCloseHandle(self.0, None) };
    }
}

fn open() -> Result<Client, String> {
    let (mut v, mut h) = (0, HANDLE::default());
    match unsafe { WlanOpenHandle(2, None, &mut v, &mut h) } {
        0 => Ok(Client(h)),
        1062 => Err("no-wifi".into()), // the Wi-Fi service is not running
        e => Err(windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(e)).message()),
    }
}

fn text(xml: &str, tag: &str) -> Option<String> {
    let a = xml.find(&format!("<{tag}>"))? + tag.len() + 2;
    let b = a + xml[a..].find(&format!("</{tag}>"))?;
    Some(xml[a..b].replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"))
}

fn xml(c: &Client, card: &GUID, name: &str, key: bool) -> Result<String, String> {
    let mut flags = if key { WLAN_PROFILE_GET_PLAINTEXT_KEY } else { 0 };
    let mut p = PWSTR::null();
    let r = unsafe { WlanGetProfile(c.0, card, &HSTRING::from(name), None, &mut p, Some(&mut flags), None) };
    if r != 0 {
        return Err(windows::core::Error::from_hresult(windows::core::HRESULT::from_win32(r)).message());
    }
    let s = unsafe { p.to_string() }.map_err(|e| e.to_string());
    unsafe { WlanFreeMemory(p.0.cast()) };
    s
}

fn each(c: &Client, mut f: impl FnMut(&GUID, String)) -> Result<(), String> {
    unsafe {
        let mut l = std::ptr::null_mut();
        if WlanEnumInterfaces(c.0, None, &mut l) != 0 {
            return Err("Wi-Fi".into());
        }
        for i in 0..(*l).dwNumberOfItems as usize {
            let card = (*(&raw const (*l).InterfaceInfo).cast::<WLAN_INTERFACE_INFO>().add(i)).InterfaceGuid;
            let mut p = std::ptr::null_mut();
            if WlanGetProfileList(c.0, &card, None, &mut p) == 0 {
                for k in 0..(*p).dwNumberOfItems as usize {
                    let n = (*(&raw const (*p).ProfileInfo).cast::<WLAN_PROFILE_INFO>().add(k)).strProfileName;
                    f(&card, String::from_utf16_lossy(&n).split('\0').next().unwrap_or("").into());
                }
                WlanFreeMemory(p.cast());
            }
        }
        WlanFreeMemory(l.cast());
    }
    Ok(())
}

pub fn profiles() -> Result<Vec<Map<String, Value>>, String> {
    let c = open()?;
    let mut out: Vec<Map<String, Value>> = vec![];
    each(&c, |card, n| {
        let x = xml(&c, card, &n, false).unwrap_or_default();
        let get = |t| Value::String(text(&x, t).unwrap_or_default());
        out.push([("Name", Value::String(n)), ("Authentication", get("authentication")), ("Encryption", get("encryption")), ("ConnectionMode", get("connectionMode"))].into_iter().map(|(k, v)| (k.to_string(), v)).collect());
    })?;
    Ok(out)
}

/// The password of one network. Err("protected") when Windows only gives it to an administrator.
pub fn key(name: &str) -> Result<String, String> {
    let c = open()?;
    let mut r = Err("not found".to_string());
    each(&c, |card, n| {
        if n == name && r.is_err() {
            r = xml(&c, card, &n, true).and_then(|x| match (text(&x, "protected").as_deref(), text(&x, "keyMaterial")) {
                (Some("true"), _) => Err("protected".into()),
                (_, k) => Ok(k.unwrap_or_default()),
            });
        }
    })?;
    r
}

#[cfg(test)]
mod tests {
    #[test]
    fn profile_text() {
        let x = "<a><name>x &amp; y</name><keyMaterial>a&lt;b</keyMaterial></a>";
        assert_eq!((super::text(x, "name").as_deref(), super::text(x, "keyMaterial").as_deref(), super::text(x, "z")), (Some("x & y"), Some("a<b"), None));
        // a PC without Wi-Fi says so instead of failing
        assert!(super::profiles().is_ok() || super::profiles().unwrap_err() == "no-wifi");
    }
}
