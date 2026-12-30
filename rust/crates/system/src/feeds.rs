//! Community lists (domains, addresses, file hashes) and the user's own rules. Whatever comes from the network is only
//! ever read as data.
use crate::hosts;
use dh_core::settings;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub id: String,
    pub kind: String,
    pub format: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub mirrors: Vec<String>,
    pub homepage: String,
    pub license: String,
    pub max_bytes: u64,
    pub default_enabled: bool,
    #[serde(default)]
    pub note: String,
}

pub static SOURCES: LazyLock<Vec<Source>> = LazyLock::new(|| serde_json::from_str(include_str!("../assets/feeds.json")).expect("checked by the tests"));

const HOSTS: [&str; 5] = ["raw.githubusercontent.com", "curbengh.github.io", "malware-filter.gitlab.io", "www.spamhaus.org", "feodotracker.abuse.ch"];
/// Redirecting these breaks Windows Update and makes Defender flag the hosts file; the last ones are the list servers.
const NEVER: [&str; 17] = [
    "microsoft.com", "windows.com", "windowsupdate.com", "microsoftonline.com", "live.com", "msftconnecttest.com", "msftncsi.com", "office.com", "office.net", "windows.net", "github.com", "githubusercontent.com", "github.io",
    "gitlab.com", "gitlab.io", "spamhaus.org", "abuse.ch",
];

pub const FIREWALL_GROUP: &str = "DarkHub Community IP Blocklist";
const FIREWALL_MAX: usize = 30_000;

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct FeedState {
    pub enabled: Option<bool>,
    pub updated: Option<i64>,
    pub count: usize,
    pub published: String,
    pub error: String,
}

#[derive(Serialize, Deserialize, Clone, Default, Debug)]
#[serde(default)]
pub struct State {
    pub feeds: BTreeMap<String, FeedState>,
    /// The hashes of the enabled lists count in real time.
    pub hashes_on: bool,
    pub hosts_at: Option<i64>,
    pub firewall_at: Option<i64>,
}

pub fn state() -> State {
    settings::load("security-feeds")
}

pub fn edit(f: impl FnOnce(&mut State)) -> Result<(), String> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = LOCK.lock();
    let mut s = state();
    f(&mut s);
    settings::save("security-feeds", &s).map_err(|e| e.to_string())
}

impl State {
    pub fn on(&self, s: &Source) -> bool {
        self.feeds.get(&s.id).and_then(|f| f.enabled).unwrap_or(s.default_enabled)
    }
}

pub fn domain(raw: &str) -> Option<String> {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([a-z0-9_]([a-z0-9_-]{0,61}[a-z0-9_])?\.)+[a-z][a-z0-9-]{0,61}[a-z0-9]$").expect("fixed"));
    let d = raw.trim().to_lowercase();
    let d = d.strip_prefix("*.").unwrap_or(&d);
    let d = d.strip_suffix('.').unwrap_or(d);
    (d.len() <= 253 && RE.is_match(d) && d != "localhost.localdomain").then(|| d.to_string())
}

fn never(d: &str) -> bool {
    NEVER.iter().any(|s| d == *s || d.strip_suffix(s).is_some_and(|h| h.ends_with('.')))
}

/// First and last address of `a.b.c.d` or `a.b.c.d/n`. Anything wider than /8, private or reserved is refused:
/// blocking it would cut the local network.
pub fn range(raw: &str) -> Option<(u32, u32)> {
    let (ip, n) = raw.trim().split_once('/').unwrap_or((raw.trim(), "32"));
    let ip = u32::from(ip.parse::<Ipv4Addr>().ok()?);
    let n: u32 = n.parse().ok().filter(|n| (8..=32).contains(n))?;
    let mask = u32::MAX << (32 - n);
    let (a, b) = (ip & mask, ip | !mask);
    const RESERVED: [(u32, u32); 14] = [
        (0x0000_0000, 8), (0x0a00_0000, 8), (0x6440_0000, 10), (0x7f00_0000, 8), (0xa9fe_0000, 16), (0xac10_0000, 12), (0xc000_0000, 24), (0xc000_0200, 24), (0xc0a8_0000, 16), (0xc612_0000, 15), (0xc633_6400, 24),
        (0xcb00_7100, 24), (0xe000_0000, 4), (0xf000_0000, 4),
    ];
    (!RESERVED.iter().any(|(r, n)| a <= (r | (u32::MAX >> n)) && *r <= b)).then_some((a, b))
}

fn range_text((a, b): (u32, u32)) -> String {
    if a == b { Ipv4Addr::from(a).to_string() } else { format!("{}/{}", Ipv4Addr::from(a), (b - a).leading_zeros()) }
}

fn is_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The useful lines of a list, cleaned, sorted and without repeats. A hash keeps its comment after a space.
fn parse(format: &str, text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(['#', '!', ';'])) {
        match format {
            "hosts" => {
                // a list may only point names at nothing, never at a server of its choice
                let mut w = l.split('#').next().unwrap_or("").split_whitespace();
                if w.next().is_some_and(|ip| ["0.0.0.0", "127.0.0.1", "::", "::1"].contains(&ip)) {
                    out.extend(w.filter_map(domain).filter(|d| !never(d)));
                }
            }
            "domains" => out.extend(l.split(['#', ' ', '\t']).next().and_then(domain).filter(|d| !never(d))),
            "ips" => out.extend(l.split([';', '#', ' ', '\t']).next().and_then(range).map(range_text)),
            _ => {
                let (h, name) = l.split_once([';', ',', '\t', ' ']).unwrap_or((l, ""));
                if is_hash(h.trim()) {
                    out.insert(format!("{} {}", h.trim().to_lowercase(), name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect::<String>()).trim_end().into());
                }
            }
        }
    }
    out
}

fn published(text: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)^[#;!]\s*(?:last[- ]modified|last updated|updated|date|source file date)\s*:\s*(.+?)\s*#?\s*$").expect("fixed"));
    let head: String = text.chars().take(4096).collect();
    RE.captures(&head).map(|c| c[1].chars().take(60).collect()).unwrap_or_default()
}

fn file(id: &str) -> PathBuf {
    settings::data_dir().join("feeds").join(format!("{id}.txt"))
}

/// The entries of a downloaded list.
pub fn cached(id: &str) -> Vec<String> {
    std::fs::read_to_string(file(id)).map(|t| t.lines().map(String::from).collect()).unwrap_or_default()
}

fn allowed(uri: &str) -> bool {
    uri.strip_prefix("https://").and_then(|r| r.split(['/', '?', '#']).next()).is_some_and(|h| HOSTS.contains(&h.trim_end_matches(":443")))
}

fn fetch(s: &Source) -> Result<String, String> {
    use ureq::ResponseExt;
    let mut last = String::new();
    for url in std::iter::once(&s.url).chain(&s.mirrors) {
        let r = dh_core::web::agent(Duration::from_secs(90)).get(url).call().map_err(|e| e.to_string()).and_then(|mut r| {
            if !allowed(&r.get_uri().to_string()) {
                return Err("redirected to another server".into());
            }
            r.body_mut().with_config().limit(s.max_bytes).read_to_string().map_err(|e| e.to_string())
        });
        match r {
            Ok(t) if t.trim_start().starts_with('<') => last = "the server answered with a web page".into(),
            Ok(t) => return Ok(t),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Downloads one list again. On failure the copy already here stays.
pub fn update(s: &Source) -> Result<usize, String> {
    let r = fetch(s).and_then(|t| {
        let l = parse(&s.format, &t);
        if l.is_empty() {
            return Err("empty list".into());
        }
        let body = l.iter().map(String::as_str).collect::<Vec<_>>().join("\n");
        settings::write_atomic(&file(&s.id), body.as_bytes()).map_err(|e| e.to_string())?;
        Ok((l.len(), published(&t)))
    });
    edit(|st| {
        let f = st.feeds.entry(s.id.clone()).or_default();
        match &r {
            Ok((n, p)) => {
                f.count = *n;
                f.published = p.clone();
                f.updated = Some(crate::now());
                f.error.clear();
            }
            Err(e) => f.error = e.clone(),
        }
    })?;
    r.map(|x| x.0)
}

/// (updated, failed) of the enabled lists of one kind, or of all of them.
pub fn update_enabled(kind: Option<&str>) -> (usize, usize) {
    let st = state();
    let r: Vec<bool> = SOURCES.iter().filter(|s| st.on(s) && kind.is_none_or(|k| s.kind == k)).map(|s| update(s).is_ok()).collect();
    let ok = r.iter().filter(|x| **x).count();
    (ok, r.len() - ok)
}

fn enabled_entries(kind: &str) -> (Vec<String>, String) {
    let st = state();
    let on: Vec<&Source> = SOURCES.iter().filter(|s| s.kind == kind && st.on(s)).collect();
    let all: BTreeSet<String> = on.iter().flat_map(|s| cached(&s.id)).collect();
    (all.into_iter().collect(), on.iter().map(|s| s.id.as_str()).collect::<Vec<_>>().join(","))
}

pub fn apply_hosts() -> Result<usize, String> {
    // the copy on disk can be edited by any program of the user: checked again before it becomes a system file
    let (l, src) = enabled_entries("hosts");
    let l: Vec<String> = l.iter().filter_map(|d| domain(d)).filter(|d| !never(d)).collect();
    if l.is_empty() {
        return Err("no-entries".into());
    }
    let mut n = 0;
    hosts::change(|h| {
        let (t, c) = hosts::community(&h.text, &l, &src)?;
        n = c;
        Ok(t)
    })?;
    edit(|s| s.hosts_at = Some(crate::now()))?;
    Ok(n)
}

pub fn remove_hosts() -> Result<(), String> {
    hosts::change(|h| hosts::strip(&h.text, (hosts::BEGIN, hosts::END)))
}

/// What our rules in Windows Firewall hold.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Barred {
    pub rules: usize,
    /// Rules that are turned on.
    pub on: usize,
    /// Addresses and networks, each one counted once though there is a rule for each direction.
    pub addresses: usize,
}

/// Read where Windows keeps its rules: asking PowerShell for them takes many seconds.
pub fn barred() -> Result<Barred, String> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ};
    let k = winreg::RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules", KEY_READ).map_err(|e| e.to_string())?;
    let texts: Vec<String> = k.enum_values().flatten().filter(|v| v.1.vtype == winreg::enums::REG_SZ).filter_map(|v| k.get_value::<String, _>(&v.0).ok()).collect();
    Ok(count_rules(texts.iter().map(String::as_str)))
}

/// `v2.33|Action=Block|Active=TRUE|Dir=Out|RA4=1.2.3.0/255.255.255.0|...|EmbedCtxt=<group>|`
fn count_rules<'a>(rules: impl Iterator<Item = &'a str>) -> Barred {
    let mut b = Barred::default();
    for r in rules.filter(|r| r.split('|').any(|p| p.strip_prefix("EmbedCtxt=") == Some(FIREWALL_GROUP))) {
        b.rules += 1;
        b.on += usize::from(r.split('|').any(|p| p == "Active=TRUE"));
        if r.contains("|Dir=Out|") {
            b.addresses += r.split('|').filter(|p| p.starts_with("RA4=")).count();
        }
    }
    b
}

/// Whether Windows Firewall works in the networks in use now: without it no rule bars anything. `None`: it did not answer.
pub fn firewall_works() -> Option<bool> {
    use windows::Win32::NetworkManagement::WindowsFirewall::{INetFwPolicy2, NET_FW_PROFILE_TYPE2, NetFwPolicy2};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
    // SAFETY: COM is undone on the same thread, after the object was dropped
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let r = (|| {
            let p: INetFwPolicy2 = CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER)?;
            let now = p.CurrentProfileTypes()?;
            // one bit for each kind of network
            for bit in [1, 2, 4].into_iter().filter(|b| now & b != 0) {
                if !p.get_FirewallEnabled(NET_FW_PROFILE_TYPE2(bit))?.as_bool() {
                    return Ok(false);
                }
            }
            windows::core::Result::Ok(true)
        })();
        CoUninitialize();
        r.ok()
    }
}

/// (rules, rules turned on) of our group.
pub fn firewall() -> Result<(usize, usize), String> {
    barred().map(|b| (b.rules, b.on))
}

fn parse_firewall(o: &str) -> Option<(usize, usize)> {
    let (a, b) = o.lines().find_map(|l| l.strip_prefix("DHFW|"))?.split_once('|')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

pub fn apply_firewall() -> Result<usize, String> {
    let l: BTreeSet<String> = enabled_entries("ip").0.iter().filter_map(|a| range(a)).map(range_text).collect();
    if l.is_empty() {
        return Err("no-entries".into());
    }
    if l.len() > FIREWALL_MAX {
        return Err(format!("too-many:{}:{FIREWALL_MAX}", l.len()));
    }
    let n = l.len();
    set_firewall(l.into_iter().collect(), n.div_ceil(1000) * 2)?;
    edit(|s| s.firewall_at = Some(crate::now()))?;
    Ok(n)
}

pub fn remove_firewall() -> Result<(), String> {
    set_firewall(vec![], 0)
}

fn set_firewall(l: Vec<String>, rules: usize) -> Result<(), String> {
    if !dh_core::sys::elevated() {
        return Err("administrator".into());
    }
    crate::ps(&["firewallApply"], &serde_json::json!({ "group": FIREWALL_GROUP, "list": l }), 900)?;
    let mut seen = firewall()?;
    if seen != (rules, rules) {
        // Windows itself has the last word
        let o = crate::ps(&["firewallStatus"], &serde_json::json!({ "group": FIREWALL_GROUP }), 120)?;
        seen = parse_firewall(&o).ok_or(o)?;
    }
    if seen == (rules, rules) { Ok(()) } else { Err(if rules == 0 { "rules-left".into() } else { format!("{}/{rules}", seen.1) }) }
}

/// Which list blocks an address.
pub struct IpLists(Vec<(u32, u32, String)>);

impl IpLists {
    pub fn load() -> Self {
        let st = state();
        let mut v: Vec<_> = SOURCES.iter().filter(|s| s.kind == "ip" && st.on(s)).flat_map(|s| cached(&s.id).into_iter().filter_map(|e| range(&e)).map(|(a, b)| (a, b, s.name.clone())).collect::<Vec<_>>()).collect();
        v.sort();
        Self(v)
    }
    pub fn find(&self, ip: Ipv4Addr) -> Option<&str> {
        let ip = u32::from(ip);
        let end = self.0.partition_point(|r| r.0 <= ip);
        // shortcut: only the 64 ranges before it, enough while lists do not nest deeper than that
        self.0[end.saturating_sub(64)..end].iter().rev().find(|r| ip <= r.1).map(|r| r.2.as_str())
    }
}

/// The lists that only have scams and viruses. The others also have ads, bets or adult sites, and being on them says nothing
/// about a link.
pub fn threats() -> impl Iterator<Item = &'static Source> {
    SOURCES.iter().filter(|s| ["urlhaus-filter", "phishing-filter", "hagezi-tif-mini"].contains(&s.id.as_str()))
}

/// Name of the downloaded list of scams that has this site (or the domain above it).
pub fn lookup(host: &str) -> Option<String> {
    let mut names = vec![host];
    while let Some((_, up)) = names[names.len() - 1].split_once('.').filter(|(_, u)| u.contains('.')) {
        names.push(up);
    }
    threats().find(|s| {
        let t = std::fs::read_to_string(file(&s.id)).unwrap_or_default();
        let lines: Vec<&str> = t.lines().collect();
        names.iter().any(|n| lines.binary_search(n).is_ok())
    }).map(|s| s.name.clone())
}

// ---------- the user's own rules

#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Rules {
    pub phishing_domains: Vec<String>,
    pub keywords: Vec<String>,
    pub brands: Vec<Brand>,
    pub file_hashes: Vec<Hash>,
}
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Brand {
    pub name: String,
    pub target: String,
    pub typos: Vec<String>,
}
#[derive(Serialize, Deserialize, Clone, Default, PartialEq, Debug)]
#[serde(default)]
pub struct Hash {
    pub sha256: String,
    pub name: String,
}

pub const TEMPLATE: &str = r#"{
  "phishingDomains": ["novo-golpe-steam.xyz"],
  "keywords": ["claim-free-robux"],
  "brands": [{ "name": "Servico", "target": "servico.com", "typos": ["serivco"] }],
  "fileHashes": [{ "sha256": "275a021bbfb6489e54d471899f7db9d1663fc695ec2fe2a2c4538aabf651fd0f", "name": "EICAR-Test-File" }]
}"#;

/// Reads pasted rules. Unusable entries are left out; the second value counts them.
pub fn parse_rules(json: &str) -> Result<(Rules, usize), String> {
    if json.len() > 8 << 20 {
        return Err("too large".into());
    }
    let r: Rules = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let total = r.phishing_domains.len() + r.keywords.len() + r.brands.len() + r.file_hashes.len();
    let clean = |s: &str, max: usize| s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string();
    let word = |s: &String| Some(clean(&s.to_lowercase(), 60)).filter(|s| s.chars().count() >= 3);
    let o = Rules {
        phishing_domains: r.phishing_domains.iter().filter_map(|d| domain(d)).collect::<BTreeSet<_>>().into_iter().collect(),
        keywords: r.keywords.iter().filter_map(word).collect::<BTreeSet<_>>().into_iter().collect(),
        brands: r.brands.iter().filter_map(|b| Some(Brand { target: domain(&b.target)?, name: Some(clean(&b.name, 60)).filter(|n| !n.is_empty()).unwrap_or(b.target.clone()), typos: b.typos.iter().filter_map(word).collect() })).filter(|b| !b.typos.is_empty()).collect(),
        file_hashes: r.file_hashes.iter().filter(|h| is_hash(h.sha256.trim())).map(|h| Hash { sha256: h.sha256.trim().to_lowercase(), name: clean(&h.name, 120) }).collect(),
    };
    let kept = o.phishing_domains.len() + o.keywords.len() + o.brands.len() + o.file_hashes.len();
    if kept == 0 { Err("nothing usable".into()) } else { Ok((o, total.saturating_sub(kept))) }
}

pub fn rules() -> Rules {
    settings::load("security-rules")
}

/// How many known bad files real time compares with, not counting the test one.
pub fn known() -> usize {
    let st = state();
    let lists = if st.hashes_on { SOURCES.iter().filter(|s| s.kind == "hash" && st.on(s)).map(|s| st.feeds.get(&s.id).map_or(0, |f| f.count)).sum() } else { 0 };
    lists + rules().file_hashes.len()
}

/// The rules with one more, cleaned like the pasted ones. A brand that is there gets the new names that imitate it.
pub fn with_rule(old: &Rules, one: Rules) -> Result<Rules, String> {
    let (new, _) = parse_rules(&serde_json::to_string(&one).map_err(|e| e.to_string())?)?;
    let mut r = old.clone();
    let more = |l: &mut Vec<String>, n: Vec<String>| n.into_iter().for_each(|x| if !l.contains(&x) { l.push(x) });
    more(&mut r.phishing_domains, new.phishing_domains);
    more(&mut r.keywords, new.keywords);
    for b in new.brands {
        match r.brands.iter_mut().find(|x| x.target == b.target) {
            Some(x) => more(&mut x.typos, b.typos),
            None => r.brands.push(b),
        }
    }
    for h in new.file_hashes {
        r.file_hashes.retain(|x| x.sha256 != h.sha256);
        r.file_hashes.push(h);
    }
    Ok(r)
}

/// Turns the hash lists on and downloads the ones that are not here yet.
pub fn use_hashes() -> Result<(), String> {
    edit(|s| s.hashes_on = true)?;
    if known() > 0 {
        return Ok(());
    }
    // every list may have been turned off one by one
    edit(|s| for x in SOURCES.iter().filter(|x| x.kind == "hash" && x.default_enabled) {
        s.feeds.entry(x.id.clone()).or_default().enabled = Some(true);
    })?;
    update_enabled(Some("hash"));
    if known() > 0 { return Ok(()) }
    Err(state().feeds.values().map(|f| f.error.clone()).find(|e| !e.is_empty()).unwrap_or_default())
}

/// Known bad files: hash and what it is.
pub fn hashes() -> HashMap<String, String> {
    let mut m = HashMap::new();
    if state().hashes_on {
        for l in enabled_entries("hash").0 {
            let (h, n) = l.split_once(' ').unwrap_or((&l, ""));
            if is_hash(h) {
                m.insert(h.to_string(), if n.is_empty() { "malware".into() } else { n.into() });
            }
        }
    }
    m.extend(rules().file_hashes.into_iter().map(|h| (h.sha256, if h.name.is_empty() { "JSON".into() } else { h.name })));
    // a file with nothing in it harms nobody, and some lists have it
    m.remove("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    // the harmless file every antivirus detects, to test with
    m.insert("275a021bbfb6489e54d471899f7db9d1663fc695ec2fe2a2c4538aabf651fd0f".into(), "EICAR-Test-File".into());
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Run it with APPDATA pointing to an empty folder: it writes the settings there.
    #[test]
    #[ignore = "needs the internet and its own APPDATA"]
    fn turning_the_lists_on_downloads_them() {
        assert!(settings::data_dir().starts_with(std::env::temp_dir()) && known() == 0);
        use_hashes().unwrap();
        println!("{} known, {} loaded", known(), hashes().len());
        assert!(known() > 100 && hashes().len() > 100);
    }
    /// The commands of the firewall are fake ones, over a list of names.
    #[test]
    fn a_failure_while_barring_leaves_the_rules_of_before() {
        let fake = r"$script:have=@('old-1','old-2');$script:made=0
function Get-NetFirewallRule{$script:have|ForEach-Object{[pscustomobject]@{Name=$_}}}
function New-NetFirewallRule($Name,$DisplayName,$Group,$Direction,$Action,$Profile,$Enabled,$RemoteAddress,$Description){$script:made++;if($script:made -eq $bad){throw 'full'};if($script:have -contains $Name){throw 'exists'};$script:have+=$Name}
function Remove-NetFirewallRule{param([Parameter(ValueFromPipelineByPropertyName=$true)]$Name) process{$script:have=@($script:have|Where-Object{$_ -ne $Name})}}
";
        let run = |bad: u32, times: u32, n: usize| {
            let list: Vec<String> = (0..n).map(|i| format!("1.0.{}.{}", i / 256, i % 256)).collect();
            let one = format!("try{{\n{}\n}}catch{{'failed '+$_}}\n", crate::SCRIPTS["firewallApply"]);
            let s = format!("{fake}$bad={bad}\n{}{}$script:have", crate::script(&[], &serde_json::json!({ "group": "g", "list": list })), one.repeat(times as usize));
            crate::proc::ps(&s, std::time::Duration::from_secs(60)).unwrap().lines().map(|l| l.trim().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(run(3, 1, 1500), ["failed full", "old-1", "old-2"]);
        for times in [1, 2] {
            let l = run(0, times, 1500);
            assert!(l.len() == 4 && l.iter().all(|n| n.starts_with("DarkHub-Blocklist-")), "{l:?}");
        }
        assert!(run(0, 1, 0).is_empty(), "taking them all out");
    }
    fn v(f: &str, t: &str) -> Vec<String> {
        parse(f, t).into_iter().collect()
    }
    #[test]
    fn reads_every_format_and_drops_what_is_dangerous() {
        assert_eq!(v("hosts", "# x\n0.0.0.0 Bad.com www.bad.com # c\n127.0.0.1 localhost\n6.6.6.6 bank.com\n0.0.0.0 update.microsoft.com\n0.0.0.0 1.2.3.4"), ["bad.com", "www.bad.com"]);
        assert_eq!(v("domains", "*.a.net\nb.net.\nhttp://c.net/x\n-x.com\nfoo"), ["a.net", "b.net"]);
        assert_eq!(v("ips", "1.10.16.0/20 ; SBL1\n10.0.0.1\n8.8.8.8\t5\n0.0.0.0/0\n192.168.1.0/24\n1.2.3\n5.5.5.5/33\n127.0.0.0/9"), ["1.10.16.0/20", "8.8.8.8"]);
        let h = "AB".repeat(32);
        assert_eq!(v("sha256", &format!("{h};Trojan  X\nabc;md5\n{}", "c".repeat(64))), [format!("{} Trojan X", h.to_lowercase()), "c".repeat(64)]);
        assert_eq!(published("# Title: x\n# Last updated: 21 Dec 2026\n"), "21 Dec 2026");
    }
    #[test]
    fn addresses() {
        assert_eq!(range("1.2.3.77/24").map(range_text).as_deref(), Some("1.2.3.0/24"));
        assert!(range("172.20.0.0/14").is_none() && range("200.0.0.0/7").is_none() && range("100.0.0.0/8").is_none());
        let l = IpLists(vec![(range("1.0.0.0/8").unwrap().0, range("1.0.0.0/8").unwrap().1, "wide".into()), (range("1.2.3.4").unwrap().0, range("1.2.3.4").unwrap().1, "one".into())]);
        assert_eq!((l.find(Ipv4Addr::new(1, 2, 3, 4)), l.find(Ipv4Addr::new(1, 9, 9, 9)), l.find(Ipv4Addr::new(2, 0, 0, 0))), (Some("one"), Some("wide"), None));
        assert_eq!(parse_firewall("x\nDHFW|4|4"), Some((4, 4)));
    }
    #[test]
    fn counts_only_our_rules() {
        let out = format!("v2.33|Action=Block|Active=TRUE|Dir=Out|RA4=1.2.3.0/255.255.255.0|RA4=5.6.7.8|Name=DarkHub blocklist Outbound 1|EmbedCtxt={FIREWALL_GROUP}|");
        let back = out.replace("Dir=Out", "Dir=In").replace("Active=TRUE", "Active=FALSE");
        let other = "v2.33|Action=Allow|Active=TRUE|Dir=Out|RA4=9.9.9.9|EmbedCtxt=DarkHub Community IP Blocklist 2|";
        assert_eq!(count_rules([out.as_str(), &back, other].into_iter()), Barred { rules: 2, on: 1, addresses: 2 });
        assert_eq!(count_rules(std::iter::empty()), Barred::default());
    }
    /// Read only: the same as Windows itself says.
    #[test]
    fn reads_the_firewall_of_this_pc() {
        let o = crate::ps(&["firewallStatus"], &serde_json::json!({ "group": FIREWALL_GROUP }), 120).unwrap();
        assert_eq!(Some(firewall().unwrap()), parse_firewall(&o));
        assert!(firewall_works().is_some());
    }
    #[test]
    fn a_link_is_only_compared_with_lists_of_scams() {
        assert_eq!(threats().map(|s| s.kind.as_str()).collect::<Vec<_>>(), ["hosts"; 3]);
        assert!(threats().all(|s| !s.id.contains("porn") && !s.id.contains("gambling") && !s.id.contains("unified")));
    }
    #[test]
    fn rules_are_added_one_by_one() {
        let domain = |d: &str| Rules { phishing_domains: vec![d.into()], ..Default::default() };
        let r = with_rule(&Rules::default(), domain("Golpe.xyz ")).unwrap();
        let r = with_rule(&r, domain("golpe.xyz")).unwrap();
        let r = with_rule(&r, Rules { brands: vec![Brand { name: String::new(), target: "banco.com".into(), typos: vec!["bamco".into()] }], ..Default::default() }).unwrap();
        let r = with_rule(&r, Rules { brands: vec![Brand { name: String::new(), target: "banco.com".into(), typos: vec!["bancco".into(), "bamco".into()] }], ..Default::default() }).unwrap();
        assert_eq!((r.phishing_domains.len(), r.brands.len(), r.brands[0].name.as_str(), r.brands[0].typos.len()), (1, 1, "banco.com", 2));
        assert!(with_rule(&r, domain("not a site")).is_err());
    }
    #[test]
    fn only_the_known_servers() {
        assert!(SOURCES.len() == 13 && SOURCES.iter().all(|s| allowed(&s.url) && s.mirrors.iter().all(|m| allowed(m))));
        assert!(!allowed("https://raw.githubusercontent.com.evil.net/x") && !allowed("http://www.spamhaus.org/") && !allowed("https://evil.net/raw.githubusercontent.com"));
    }
    #[test]
    fn own_rules() {
        let (r, bad) = parse_rules(TEMPLATE).unwrap();
        assert_eq!((r.phishing_domains.len(), r.keywords.len(), r.brands.len(), r.file_hashes.len(), bad), (1, 1, 1, 1, 0));
        let (r, bad) = parse_rules(r#"{"keywords":["ab","claim-x"],"fileHashes":[{"sha256":"zz"}],"brands":[{"target":"x","typos":["abc"]}]}"#).unwrap();
        assert_eq!((r.keywords, bad), (vec!["claim-x".to_string()], 3));
        assert!(parse_rules("{}").is_err() && parse_rules("[1").is_err());
    }
}
