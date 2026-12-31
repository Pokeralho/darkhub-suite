//! Microsoft Update Catalog: Microsoft's public site with the same drivers as Windows Update. It gives the package and
//! its SHA-256, and works when the update service of this PC cannot download.
use super::plan::{Device, Found, cap, encode, https_host, is_guid, path_ends};
use super::{CANCELLED, aside};
use crate::re;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

const SITE: &str = "https://www.catalog.update.microsoft.com";
const DEVICES: usize = 120;
const OPENED: usize = 10;

fn text(html: &str) -> String {
    let s = re!("<[^>]*>").replace_all(html, " ");
    let s = re!(r"&#(\d+);").replace_all(&s, |c: &regex::Captures| c[1].parse().ok().and_then(char::from_u32).map_or(String::new(), String::from));
    let s = s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&nbsp;", " ").replace("&amp;", "&");
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// "2/21/2024" to "2024-02-21".
pub fn date(s: &str) -> String {
    re!(r"^(\d{1,2})/(\d{1,2})/(\d{4})$").captures(s.trim()).map_or(String::new(), |c| format!("{}-{:0>2}-{:0>2}", &c[3], &c[1], &c[2]))
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    id: String,
    title: String,
    products: String,
    class: String,
    date: String,
    version: String,
    size: u64,
}
fn rows(html: &str) -> Vec<Row> {
    let mut out: Vec<Row> = vec![];
    for m in re!(r#"(?is)<tr id="([0-9a-f-]{36})_R\d+"[^>]*>(.*?)</tr>"#).captures_iter(html) {
        let id = m[1].to_lowercase();
        let c: Vec<String> = re!(r"(?is)<td[^>]*>(.*?)</td>").captures_iter(&m[2]).map(|c| c[1].to_string()).collect();
        if c.len() < 7 || !is_guid(&id) || out.iter().any(|r| r.id == id) {
            continue;
        }
        let version = text(&c[5]);
        out.push(Row {
            id, title: text(&c[1]), products: text(&c[2]), class: text(&c[3]), date: date(&text(&c[4])),
            version: if version.eq_ignore_ascii_case("n/a") { String::new() } else { version },
            size: cap(re!(r#"(?i)_originalSize"[^>]*>\s*(\d+)"#), &c[6]).parse().unwrap_or(0),
        });
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Details {
    archs: Vec<String>,
    ids: Vec<String>,
    version: String,
    date: String,
}
fn details(html: &str) -> Details {
    let span = |id: &str| regex::Regex::new(&format!(r#"(?is)<span id="ScopedViewHandler_{id}"[^>]*>(.*?)</span>"#)).map_or(String::new(), |r| text(cap(&r, html)));
    let arch = text(cap(re!(r#"(?is)<div id="archDiv">.*?</span>(.*?)</div>"#), html)).to_uppercase();
    // the box that follows has other ids in it
    let ids = html.split_once("id=\"driverhwIDs\"").map_or("", |(_, r)| r.split("class=\"tabBodyContentBox").next().unwrap_or(""));
    let mut ids: Vec<String> = re!(r"(?i)<div[^>]*>\s*([^<]+?)\s*</div>").captures_iter(ids).map(|c| text(&c[1]).to_lowercase()).filter(|s| !s.is_empty()).collect();
    ids.dedup();
    Details { archs: arch.split([',', ' ']).filter(|a| !a.is_empty() && *a != "N/A").map(String::from).collect(), ids, version: span("version"), date: date(&span("versionDate")) }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cab {
    pub url: String,
    pub sha256: String,
}
/// Without a SHA-256, or from anywhere but Microsoft's servers, a file is left out.
fn cabs(dialog: &str) -> Vec<Cab> {
    use base64::Engine;
    let mut files: HashMap<String, (String, String)> = HashMap::new();
    for m in re!(r"downloadInformation\[(\d+)\]\.files\[(\d+)\]\.(url|sha256)\s*=\s*'([^']*)'").captures_iter(dialog) {
        let f = files.entry(format!("{}.{}", &m[1], &m[2])).or_default();
        if &m[3] == "url" { f.0 = m[4].into() } else { f.1 = m[4].into() }
    }
    let mut out: Vec<Cab> = files.into_values().filter_map(|(url, sha)| {
        let host = https_host(&url)?;
        let ours = host == "download.windowsupdate.com" || host.ends_with(".download.windowsupdate.com") || host.ends_with(".dl.delivery.mp.microsoft.com");
        let sha = base64::engine::general_purpose::STANDARD.decode(sha).ok().filter(|s| s.len() == 32)?;
        (ours && path_ends(&url, ".cab")).then(|| Cab { url, sha256: sha.iter().map(|b| format!("{b:02x}")).collect() })
    }).collect();
    out.sort_by(|a, b| a.url.cmp(&b.url));
    out
}

/// Newest Windows this package is for that is not newer than `build`; 0 = not for this Windows. A driver for "Windows 10
/// and later" also counts for 11. Server, S mode, 8.1 and names not in the table are never guessed.
fn floor(products: &str, build: u32) -> u32 {
    let mut f = vec![];
    for c in re!(r"(?i)Windows 11 Client, version (\d\dH\d) and later").captures_iter(products) {
        f.extend(match c[1].to_uppercase().as_str() { "21H2" => Some(22000), "22H2" => Some(22621), "23H2" => Some(22631), "24H2" => Some(26100), "25H2" => Some(26200), "26H2" => Some(26300), "26H1" => Some(28000), _ => None });
    }
    for c in re!(r"(?i)Windows 10,? version (\d{4}) and later").captures_iter(products) {
        f.extend(match &c[1] { "1507" => Some(10240), "1511" => Some(10586), "1607" => Some(14393), "1703" => Some(15063), "1709" => Some(16299), "1803" => Some(17134), "1809" => Some(17763), "1903" => Some(18362), "1909" => Some(18363), "2004" => Some(19041), _ => None });
    }
    let p = products.to_lowercase();
    let fall = "fall creators update and later";
    for (name, b) in [("windows - client, version 21h2 and later", 22000), ("windows 10, vibranium and later", 19041), ("windows 10 fall creators update and later", 16299), ("windows 10 anniversary update and later", 14393), ("windows 10 and later drivers", 10240), ("windows 10 and later upgrade", 10240)] {
        if p.contains(name) {
            f.push(b);
        }
    }
    if p.replace(fall, "").contains("creators update and later") {
        f.push(15063);
    }
    f.into_iter().filter(|b| *b <= build).max().unwrap_or(0)
}

/// Never firmware (a failed one can ruin the device), nor extensions, which do not make a device work by themselves.
fn wanted(r: &Row) -> bool {
    r.class.to_lowercase().starts_with("drivers") && !format!("{} {}", r.class, r.title).to_lowercase().contains("firmware") && !re!(r"(?i)\s-\s(Extension|SoftwareComponent)\s-\s|\b(Extension|SoftwareComponent) Driver Update\b").is_match(&r.title)
}
fn ranked(rows: &[Row], build: u32, title: &str) -> Vec<Row> {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let mut v: Vec<(bool, u32, &Row)> = rows.iter().filter(|r| wanted(r)).map(|r| (!title.is_empty() && r.title.to_lowercase() == title, floor(&r.products, build), r)).filter(|r| r.1 > 0).collect();
    v.sort_by(|a, b| (b.0, &b.2.date, b.1).cmp(&(a.0, &a.2.date, a.1)));
    v.into_iter().map(|r| r.2.clone()).collect()
}

/// Ids worth a search, at most two. Class ids match drivers Windows already has; the search goes word by word, so an id
/// without its revision finds those too.
fn queries(ids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for id in ids.iter().map(|i| i.trim()) {
        let skip = id.len() > 120 || id.contains(char::is_whitespace) || re!(r"(?i)^UEFI\\|[\\&](CC_|CLASS_|SUBCLASS_|PROT_)|&REV_|SUBSYS_0{8}|^PCI\\VEN_[0-9A-F]{4}$|^(USB\\(ROOT|COMPOSITE|UNKNOWN)|ROOT\\|HTREE\\|SWD\\|STORAGE\\|SCSI\\|MONITOR\\Default)").is_match(id);
        let specific = re!(r"(?i)(VEN_|VID_|DEV_|PID_)[0-9A-Z]{3,}|^(ACPI\\|\*)[A-Z0-9]{7,8}$").is_match(id);
        if !skip && specific && !out.iter().any(|o| o.eq_ignore_ascii_case(id)) {
            out.push(id.into());
        }
    }
    out.truncate(2);
    out
}

/// Connections drop on freshly installed PCs, where this matters most: up to three tries. A refusal is final.
fn retry<T: Send + 'static>(stop: &AtomicBool, f: impl Fn() -> Result<T, String> + Send + Clone + 'static) -> Result<T, String> {
    let mut n = 0;
    loop {
        n += 1;
        let f = f.clone();
        match aside(stop, || {}, move |_| f()) {
            Err(e) if n < 3 && e != CANCELLED && !e.contains("status: 4") => aside(stop, || {}, move |_| {
                std::thread::sleep(Duration::from_millis(1500 * n));
                Ok(())
            })?,
            r => return r,
        }
    }
}

type Get<'a> = &'a (dyn Fn(&str) -> Result<String, String> + Sync);
pub fn get(url: &str, stop: &AtomicBool) -> Result<String, String> {
    let url = url.to_string();
    retry(stop, move || dh_core::web::get_text(&url))
}

/// Pages already read, for one search.
pub struct Catalog<'a> {
    pub build: u32,
    /// As the catalogue writes it: AMD64 or ARM64.
    pub arch: String,
    pub get: Get<'a>,
    pages: Mutex<HashMap<String, String>>,
}
impl<'a> Catalog<'a> {
    pub fn new(build: u32, arch: &str, get: Get<'a>) -> Self {
        Self { build, arch: arch.into(), get, pages: Default::default() }
    }
    fn page(&self, url: &str) -> Result<String, String> {
        if let Some(p) = self.pages.lock().unwrap_or_else(|e| e.into_inner()).get(url) {
            return Ok(p.clone());
        }
        let p = (self.get)(url)?;
        self.pages.lock().unwrap_or_else(|e| e.into_inner()).insert(url.into(), p.clone());
        Ok(p)
    }

    /// The best package that lists one of `ids`, for this processor and this Windows. The search is loose (it also
    /// brings sibling models), so only the details page decides. With `title`, that same driver comes first;
    /// `not_before`: another driver must be at least this new.
    fn find(&self, ids: &[String], search: &[String], title: &str, not_before: &str) -> Result<Option<Found>, String> {
        for same in if title.is_empty() { vec![false] } else { vec![true, false] } {
            for q in search {
                let list = rows(&self.page(&format!("{SITE}/Search.aspx?q={}", encode(q)))?);
                let (mut not_ours, mut opened) = (HashSet::new(), 0);
                for r in ranked(&list, self.build, title) {
                    let is_same = r.title.eq_ignore_ascii_case(title.trim());
                    // the same driver is published once per Windows and processor: one look at its ids is enough
                    let family = (r.title.to_lowercase(), r.version.clone());
                    if (same && !is_same) || not_ours.contains(&family) {
                        continue;
                    }
                    if opened >= OPENED {
                        break;
                    }
                    opened += 1;
                    let d = details(&self.page(&format!("{SITE}/ScopedViewInline.aspx?updateid={}", r.id))?);
                    let hardware: Vec<String> = ids.iter().map(|i| i.to_lowercase()).filter(|i| d.ids.contains(i)).collect();
                    if hardware.is_empty() {
                        if !d.ids.is_empty() {
                            not_ours.insert(family);
                        }
                        continue;
                    }
                    let when = if d.date.is_empty() { r.date } else { d.date };
                    if !d.archs.contains(&self.arch) || (!is_same && *when < *not_before) {
                        continue;
                    }
                    return Ok(Some(Found { id: r.id, title: r.title, version: if d.version.is_empty() { r.version } else { d.version }, date: when, size: r.size, hardware, fixes: vec![] }));
                }
            }
        }
        Ok(None)
    }

    /// One entry per package: a chipset package often serves dozens of devices. For a device that works, only packages from
    /// the day of its driver on. The text says why some were not looked up. `at`: how many are done, of how many.
    pub fn for_devices(&self, devices: &[Device], at: &(dyn Fn(usize, usize) + Sync)) -> (Vec<Found>, Option<String>) {
        let end = Instant::now() + Duration::from_secs(120);
        let (next, done, out) = (AtomicUsize::new(0), AtomicUsize::new(0), Mutex::new((Vec::<Found>::new(), None)));
        let list: Vec<(&Device, Vec<String>)> = devices.iter().map(|d| (d, queries(&d.ids))).filter(|d| !d.1.is_empty()).take(DEVICES).collect();
        at(0, list.len());
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    while let Some((d, q)) = list.get(next.fetch_add(1, Relaxed)) {
                        let r = if Instant::now() > end { Err("timeout".into()) } else { self.find(&d.ids, q, "", if d.needs() { "" } else { &d.date }) };
                        at(done.fetch_add(1, Relaxed) + 1, list.len());
                        let mut o = out.lock().unwrap_or_else(|e| e.into_inner());
                        match r {
                            Ok(Some(f)) => {
                                let e = match o.0.iter().position(|x| x.id == f.id) {
                                    Some(i) => &mut o.0[i],
                                    None => {
                                        o.0.push(Found { hardware: vec![], ..f.clone() });
                                        o.0.last_mut().unwrap()
                                    }
                                };
                                e.fixes.push(d.id.clone());
                                e.hardware.extend(f.hardware);
                                e.hardware.sort();
                                e.hardware.dedup();
                            }
                            Ok(None) => {}
                            Err(e) => o.1 = Some(e),
                        }
                    }
                });
            }
        });
        out.into_inner().unwrap_or_else(|e| e.into_inner())
    }

    /// The driver Windows Update offered but could not deliver. `any`: the device has no driver, so an older one also helps.
    pub fn for_update(&self, u: &super::plan::Update, any: bool) -> Result<Option<Found>, String> {
        if u.hardware.is_empty() {
            return Ok(None);
        }
        let short = re!(r"(?i)&rev_[0-9a-f]+$").replace(&u.hardware, "").into_owned();
        let mut q = vec![u.hardware.clone(), short.clone(), re!(r"(?i)&subsys_[0-9a-f]+$").replace(&short, "").into_owned(), u.title.trim().into()];
        q.retain(|q| !q.is_empty());
        q.dedup();
        self.find(std::slice::from_ref(&u.hardware), &q, &u.title, if any { "" } else { &u.date })
    }
}

pub fn files(id: &str, stop: &AtomicBool) -> Result<Vec<Cab>, String> {
    if !is_guid(id) {
        return Err("id".into());
    }
    let body = format!(r#"[{{"size":0,"languages":"","uidInfo":"{id}","updateID":"{id}"}}]"#);
    let page = retry(stop, move || dh_core::web::agent(Duration::from_secs(30)).post(format!("{SITE}/DownloadDialog.aspx")).send_form([("updateIDs", body.as_str())]).and_then(|mut r| r.body_mut().read_to_string()).map_err(|e| e.to_string()))?;
    let c = cabs(&page);
    if c.is_empty() { Err("Microsoft Update Catalog: no package".into()) } else { Ok(c) }
}

#[cfg(test)]
mod tests {
    use super::*;
    const XEON: &str = "Intel - Other hardware - Intel(R) Xeon(R) E7 v3/Xeon(R) E5 v3/Core i7 Hot Plug - 2F29";
    const NEW: &str = "356a49a2-d1c7-42a2-882b-4c2acb4f60d4";
    const OLD: &str = "f1e51801-2328-4c3a-a896-2e53da3135f7";
    const ARM: &str = "aaaaaaaa-0000-4000-8000-000000000004";
    fn row(id: &str, title: &str, products: &str, class: &str, date: &str, version: &str) -> String {
        format!("<tr id=\"{id}_R0\" style=\"x\">\n<td class=\"a\">\n</td><td id=\"b\">\n<a id='{id}_link' onclick='go(\"{id}\");'>\n {title}\n</a></td><td>\n{products}</td><td>{class}</td><td>{date}</td><td>{version}</td><td><span id=\"{id}_size\">66 KB</span> <span class=\"noDisplay\" id=\"{id}_originalSize\">68083</span></td><td></td></tr>")
    }
    fn search() -> String {
        [
            row(OLD, "INTEL - System - 10.1.1.9", "Windows 10 and later drivers, Windows Server Drivers", "Drivers (Other Hardware)", "1/25/2016", "n/a"),
            row(NEW, XEON, "Windows 10 Anniversary Update and Later Servicing Drivers, Windows Server 2016 and Later Servicing Drivers", "Drivers (Other Hardware)", "8/18/2016", "n/a"),
            row("aaaaaaaa-0000-4000-8000-000000000001", XEON, "Windows Server 2016 and Later Servicing Drivers", "Drivers (Other Hardware)", "9/1/2020", "n/a"),
            row("aaaaaaaa-0000-4000-8000-000000000002", "Intel - Firmware - 1.2.3", "Windows 10 and later drivers", "Drivers (Firmware)", "9/2/2020", "1.2.3"),
            row("aaaaaaaa-0000-4000-8000-000000000003", "Intel Corporation - Extension - 30.0.1", "Windows 10, Vibranium and later, Servicing Drivers", "Drivers (Other Hardware)", "9/3/2020", "30.0.1"),
            row(ARM, XEON, "Windows 11 Client, version 24H2 and later, Servicing Drivers", "Drivers (Other Hardware)", "8/18/2016", "n/a"),
        ].concat()
    }
    fn page(arch: &str, id: &str) -> String {
        format!("<div id=\"archDiv\">\n<span id=\"x\">Architecture:</span>\n {arch}\n</div><span id=\"ScopedViewHandler_version\">10.1.2.80</span><span id=\"ScopedViewHandler_versionDate\">8/19/2016</span>\n<div class=\"tabBodyContentBox a\"><div id=\"driverhwIDs\" TABINDEX=\"1\">\n<div style=\"p\">\n {}\n</div></div></div><div class=\"tabBodyContentBox b\"><div>other</div></div>", id.replace('&', "&amp;"))
    }
    fn ids(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn reads_pages() {
        let r = rows(&search());
        assert_eq!((r.len(), r[1].title.as_str(), r[1].date.as_str(), r[1].version.as_str(), r[1].size, r[3].version.as_str()), (6, XEON, "2016-08-18", "", 68083, "1.2.3"));
        assert!(rows("<html>").is_empty() && date("13/40/x").is_empty());
        let d = details(&page("AMD64", r"PCI\VEN_8086&DEV_2F29"));
        assert_eq!(d, Details { archs: ids(&["AMD64"]), ids: ids(&[r"pci\ven_8086&dev_2f29"]), version: "10.1.2.80".into(), date: "2016-08-19".into() });
        assert_eq!(details(""), Details::default());
    }
    #[test]
    fn only_microsoft_files_with_a_hash() {
        let url = "https://catalog.s.download.windowsupdate.com/d/a.cab";
        let f = |url: &str, sha: &str| cabs(&format!("downloadInformation[0].files[0].url = '{url}';\ndownloadInformation[0].files[0].sha256 = '{sha}';"));
        const SHA: &str = "BLhZJlzYbijPS7hbD6Ml9z/YrE9VmpD/bwhO0SnWmeo=";
        assert_eq!(f(url, SHA), [Cab { url: url.into(), sha256: "04b859265cd86e28cf4bb85b0fa325f73fd8ac4f559a90ff6f084ed129d699ea".into() }]);
        for (u, s) in [("http://catalog.s.download.windowsupdate.com/a.cab", SHA), ("https://catalog.s.download.windowsupdate.com.evil.tld/a.cab", SHA), ("https://u@catalog.s.download.windowsupdate.com/a.cab", SHA), ("https://catalog.s.download.windowsupdate.com/a.exe", SHA), (url, ""), (url, "AAAA")] {
            assert!(f(u, s).is_empty(), "{u} {s}");
        }
    }
    #[test]
    fn windows_versions() {
        for (p, build, want) in [
            ("Windows 10 and later drivers, Windows Server Drivers", 19045, 10240),
            ("Windows 10, Vibranium and later, Servicing Drivers", 26100, 19041),
            ("Windows 11 Client, version 24H2 and later, Servicing Drivers", 26100, 26100),
            ("Windows 11 Client, version 24H2 and later, Servicing Drivers", 22631, 0),
            ("Windows - Client, version 21H2 and later, Servicing Drivers", 19045, 0),
            ("Windows 10 Fall Creators Update and Later Servicing Drivers", 15063, 0),
            ("Windows 10 Creators Update and Later Servicing Drivers", 15063, 15063),
            ("Windows 10 version 1803 and Later Servicing Drivers", 19045, 17134),
            ("Windows 11 Client, version 26H2 and later, Servicing Drivers, Windows 11 Client S, version 26H2 and later, Servicing Drivers", 26300, 26300),
            ("Windows 11 Client, version 26H2 and later, Servicing Drivers", 26200, 0),
            ("Windows 11 Client, version 26H1 and later, Servicing Drivers", 26300, 0),
            ("Windows Server 2019 and later, Servicing Drivers", 26100, 0),
            ("Windows 11 Client S, version 24H2 and later, Upgrade & Servicing Drivers", 26100, 0),
            ("Windows 8.1 and later drivers", 26100, 0),
            ("Windows 11 Client, version 29H2 and later, Servicing Drivers", 99999, 0),
        ] {
            assert_eq!(floor(p, build), want, "{p} {build}");
        }
    }
    #[test]
    fn order_and_queries() {
        let r = rows(&search());
        let o = |b, t| ranked(&r, b, t).into_iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(o(19045, ""), [NEW, OLD]);
        assert_eq!(o(26100, ""), [ARM, NEW, OLD]);
        assert_eq!(o(26100, "intel - system - 10.1.1.9")[0], OLD);
        assert!(o(9600, "").is_empty());
        // the titles since 2026
        let new = |title: &str| wanted(&Row { title: title.into(), class: "Drivers (Other Hardware)".into(), ..r[0].clone() });
        assert!(new("Intel net Driver Update (24.40.0.4)"));
        assert!(!new("Intel SoftwareComponent Driver Update (3.4.1009.0)") && !new("Intel Corporation Extension Driver Update (30.0.1)") && !new("Dell Inc. Firmware Driver Update (1.2.3)"));
        let q = |l: &[&str]| queries(&ids(l));
        assert_eq!(q(&[r"PCI\VEN_8086&DEV_2F29&SUBSYS_00000000&REV_02", r"PCI\VEN_8086&DEV_2F29&SUBSYS_00000000", r"PCI\VEN_8086&DEV_2F29&CC_0880", r"PCI\VEN_8086&DEV_2F29", r"PCI\VEN_8086"]), [r"PCI\VEN_8086&DEV_2F29"]);
        assert_eq!(q(&[r"ACPI\VEN_INT&DEV_33A0", r"ACPI\INT33A0", "*INT33A0"]), [r"ACPI\VEN_INT&DEV_33A0", r"ACPI\INT33A0"]);
        assert_eq!(q(&[r"USB\VID_8087&PID_0A2A&REV_0001", r"USB\VID_8087&PID_0A2A", r"USB\Class_E0&SubClass_01&Prot_01"]), [r"USB\VID_8087&PID_0A2A"]);
        assert!(q(&[r"UEFI\RES_{5ffdbc0d-f34e-441d-a4b1-0a3d51b1d0b6}", r"USB\UNKNOWN", r"USB\DEVICE_DESCRIPTOR_FAILURE"]).is_empty());
    }
    #[test]
    fn finds_what_fits() {
        let site = |url: &str| -> Result<String, String> {
            Ok(if url.contains("Search.aspx") { search() } else if url.contains(ARM) { page("ARM64", r"pci\ven_8086&dev_2f29") } else if url.contains(NEW) { page("AMD64", r"pci\ven_8086&dev_2f29") } else { page("AMD64", r"pci\ven_8086&dev_0000") })
        };
        let c = Catalog::new(26100, "AMD64", &site);
        let dev = |id: &str| Device { id: id.into(), ids: ids(&[r"PCI\VEN_8086&DEV_2F29"]), ..Default::default() };
        let seen = Mutex::new(vec![]);
        let (f, e) = c.for_devices(&[dev("a"), dev("b"), Device::default()], &|n, all| seen.lock().unwrap().push((n, all)));
        assert_eq!((f.len(), f[0].id.as_str(), f[0].fixes.len(), f[0].hardware.len(), e), (1, NEW, 2, 1, None));
        let mut seen = seen.into_inner().unwrap();
        seen.sort();
        assert_eq!(seen, [(0, 2), (1, 2), (2, 2)], "one without ids is not asked");
        assert!(c.for_devices(&[Device { date: "2026-01-01".into(), ..dev("a") }], &|_, _| {}).0.is_empty(), "it works and has a newer one");
        let u = |title: &str, date: &str| super::super::plan::Update { hardware: r"pci\ven_8086&dev_2f29".into(), title: title.into(), date: date.into(), ..Default::default() };
        assert_eq!(c.for_update(&u(XEON, "2026-01-01"), false).unwrap().unwrap().id, NEW, "same title: the date does not matter");
        assert!(c.for_update(&u("Other", "2026-01-01"), false).unwrap().is_none(), "older than the one offered");
        assert!(c.for_update(&u("Other", "2026-01-01"), true).unwrap().is_some());
        let broken = |_: &str| Err("x".to_string());
        assert_eq!(Catalog::new(26100, "AMD64", &broken).for_devices(&[dev("a")], &|_, _| {}), (vec![], Some("x".into())));
    }
    #[test]
    fn a_request_is_left_behind_when_the_person_stops() {
        let (stop, t) = (AtomicBool::new(false), Instant::now());
        let r = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                stop.store(true, Relaxed);
            });
            retry(&stop, || {
                std::thread::sleep(Duration::from_secs(20));
                Ok(())
            })
        });
        assert_eq!(r, Err(CANCELLED.into()));
        assert!(t.elapsed() < Duration::from_secs(5));
        assert_eq!(retry(&AtomicBool::new(false), || Err::<(), _>("http status: 404".into())), Err("http status: 404".into()), "a refusal is final");
    }
    /// The real site.
    #[test]
    #[ignore = "network"]
    fn live() {
        let go = AtomicBool::new(false);
        let get = |u: &str| get(u, &go);
        let c = Catalog::new(26100, "AMD64", &get);
        let (f, e) = c.for_devices(&[Device { id: "nic".into(), reason: Some(crate::driver::plan::Reason::NoDriver), ids: ids(&[r"PCI\VEN_10EC&DEV_8168&SUBSYS_85AA1458&REV_15", r"PCI\VEN_10EC&DEV_8168&SUBSYS_85AA1458", r"PCI\VEN_10EC&DEV_8168"]), ..Default::default() }], &|_, _| {});
        println!("{f:?} {e:?} {:?}", files(&f[0].id, &go));
        assert!(!files(&f[0].id, &go).unwrap().is_empty());
    }
}
