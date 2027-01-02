//! The filter DNS servers and the one each network adapter asks.
use crate::net;
use dh_core::{settings, sys};
use dh_optimizer::win;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::Duration;

/// Name, IPv4 and IPv6 servers (from each provider's own page) and what it blocks.
pub const DNS: [(&str, [&str; 2], [&str; 2], &str); 4] = [
    ("Quad9", ["9.9.9.9", "149.112.112.112"], ["2620:fe::fe", "2620:fe::9"], "secx.dns.malware"),
    ("Cloudflare Security", ["1.1.1.2", "1.0.0.2"], ["2606:4700:4700::1112", "2606:4700:4700::1002"], "secx.dns.malware"),
    ("Cloudflare Family", ["1.1.1.3", "1.0.0.3"], ["2606:4700:4700::1113", "2606:4700:4700::1003"], "secx.dns.family"),
    ("AdGuard DNS", ["94.140.14.14", "94.140.15.15"], ["2a10:50c0::ad1:ff", "2a10:50c0::ad2:ff"], "secx.dns.ads"),
];

#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Debug)]
pub struct Card {
    pub index: u32,
    pub guid: String,
    pub name: String,
    #[serde(default)]
    pub servers: Vec<String>,
    /// What the user typed in Windows; empty when it comes from the router.
    #[serde(default)]
    pub fixed: String,
    /// Whether the card uses IPv6.
    #[serde(default)]
    pub v6: bool,
    #[serde(default)]
    pub servers6: Vec<String>,
    /// Like `fixed`. None: kept by a version that did not touch IPv6.
    #[serde(default)]
    pub fixed6: Option<String>,
}
impl Card {
    /// Windows asks both families: with only IPv4 on the filter, IPv6 would still answer for the blocked sites.
    pub fn uses(&self, a: [&str; 2]) -> bool {
        let v6 = DNS.iter().find(|d| d.1 == a).map(|d| d.2);
        self.servers.first().is_some_and(|s| s == a[0]) && (!self.v6 || v6.is_none_or(|v| self.servers6.first().is_some_and(|s| s.parse::<Ipv6Addr>().ok() == v[0].parse().ok())))
    }
    /// The filter it asks, by its position in `DNS`.
    pub fn filter(&self) -> Option<usize> {
        DNS.iter().position(|d| self.uses(d.1))
    }
}

/// What to undo to: a card seen for the first time is added, and what is already kept is not replaced while a filter is on. Without
/// one, the person changed the DNS since then: that is what there is to go back to.
fn keep(old: &mut Vec<Card>, now: &[Card]) {
    for c in now {
        let filter = c.fixed.split([',', ' ']).next().is_some_and(|s| DNS.iter().any(|d| d.1.contains(&s)));
        match old.iter_mut().find(|o| o.guid == c.guid) {
            Some(o) if !filter => *o = c.clone(),
            Some(o) => o.fixed6 = o.fixed6.take().or(c.fixed6.clone()),
            None => old.push(c.clone()),
        }
    }
}

/// The real network cards that are connected.
pub fn cards() -> Result<Vec<Card>, String> {
    let up = win::nics();
    let typed = |family: &str, guid: &str| win::text(&format!(r"HKLM\SYSTEM\CurrentControlSet\Services\{family}\Parameters\Interfaces\{guid}"), "NameServer").unwrap_or_default();
    Ok(net::adapters()?.into_iter().filter(|a| up.iter().any(|g| g.eq_ignore_ascii_case(&a.guid))).map(|a| Card {
        fixed: typed("Tcpip", &a.guid),
        fixed6: Some(typed("Tcpip6", &a.guid)),
        index: a.index,
        guid: a.guid,
        name: a.name,
        servers: a.v4,
        v6: a.uses_v6,
        servers6: a.v6,
    }).collect())
}

/// Is there a DNS from before to go back to?
pub fn kept() -> bool {
    !settings::load::<Vec<Card>>("dns-previous").is_empty()
}

fn addresses<T: std::str::FromStr>(fixed: &str) -> Vec<&str> {
    fixed.split([',', ' ']).filter(|s| s.parse::<T>().is_ok()).collect()
}

/// Changes the DNS of every connected card; the first change keeps what was there.
pub fn dns_use(to: Option<[&str; 2]>) -> Result<(), String> {
    if !sys::elevated() {
        return Err("administrator".into());
    }
    let now = cards()?;
    if now.is_empty() {
        return Err("no-network".into());
    }
    // a network that only lets its own server answer would be left without internet
    if let Some(s) = to && !s.iter().any(|s| s.parse().is_ok_and(|ip| net::dns_answers(ip, Duration::from_secs(4)))) {
        return Err("dns-silent".into());
    }
    let mut old: Vec<Card> = settings::load("dns-previous");
    if to.is_some() {
        keep(&mut old, &now);
        settings::save("dns-previous", &old).map_err(|e| e.to_string())?;
    } else if old.is_empty() {
        return Err("no-snapshot".into());
    }
    for c in &now {
        let (servers, servers6): (Vec<&str>, Option<Vec<&str>>) = match to {
            Some(s) => (s.to_vec(), DNS.iter().find(|d| d.1 == s && c.v6).map(|d| d.2.to_vec())),
            None => match old.iter().find(|o| o.guid == c.guid) {
                Some(o) => (addresses::<Ipv4Addr>(&o.fixed), o.fixed6.as_deref().map(addresses::<Ipv6Addr>)),
                None => continue,
            },
        };
        crate::ps(&["dnsSet"], &json!({ "index": c.index, "guid": c.guid, "servers": servers, "servers6": servers6 }), 150)?;
        if to.is_none() {
            // one by one: a card that is not connected now keeps its way back for later
            old.retain(|o| o.guid != c.guid);
            settings::save("dns-previous", &old).map_err(|e| e.to_string())?;
        }
    }
    if let Some(s) = to {
        if !cards()?.iter().all(|c| c.uses(s)) {
            return Err("not-effective".into());
        }
    } else if let Some(o) = old.first() {
        return Err(format!("dns-offline:{}", o.name));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filter_dns_covers_ipv6_and_old_records_still_undo() {
        assert!(DNS.iter().all(|d| d.1.iter().all(|a| a.parse::<Ipv4Addr>().is_ok()) && d.2.iter().all(|a| a.parse::<Ipv6Addr>().is_ok())));
        assert_eq!(addresses::<Ipv4Addr>("1.1.1.1,8.8.8.8 x ::1"), ["1.1.1.1", "8.8.8.8"]);
        assert_eq!(addresses::<Ipv6Addr>("2620:fe::fe,1.1.1.1"), ["2620:fe::fe"]);
        // written by a version that only knew IPv4
        let mut old: Vec<Card> = serde_json::from_str(r#"[{"index":3,"guid":"{a}","name":"Ethernet","servers":["192.168.0.1"],"fixed":""}]"#).unwrap();
        assert_eq!(old[0].fixed6, None);
        let q = DNS[0];
        let mut now = Card { guid: "{a}".into(), servers: q.1.map(String::from).to_vec(), fixed: q.1.join(","), v6: true, servers6: vec!["fe80::1".into()], fixed6: Some("2001:db8::1".into()), ..Card::default() };
        assert!(!now.uses(q.1) && now.filter().is_none());
        keep(&mut old, std::slice::from_ref(&now));
        assert_eq!((old.len(), old[0].fixed.as_str(), old[0].fixed6.as_deref()), (1, "", Some("2001:db8::1")));
        now.servers6 = vec!["2620:FE:0::fe".into()];
        now.fixed6 = Some(q.2.join(","));
        assert!(now.uses(q.1) && !now.uses(DNS[1].1) && now.filter() == Some(0));
        keep(&mut old, &[now.clone(), Card { guid: "{b}".into(), ..Card::default() }]);
        assert_eq!((old.len(), old[0].fixed6.as_deref()), (2, Some("2001:db8::1")));
        // the person typed another DNS in Windows, and turned a filter on again later
        (now.fixed, now.fixed6) = ("8.8.8.8,8.8.4.4".into(), Some(String::new()));
        keep(&mut old, std::slice::from_ref(&now));
        assert_eq!((old.len(), old[0].fixed.as_str(), old[0].fixed6.as_deref()), (2, "8.8.8.8,8.8.4.4", Some("")));
    }
    /// Read only: the same cards and servers that PowerShell shows.
    #[test]
    fn reads_dns_of_this_pc() {
        let ours = cards().unwrap();
        assert!(ours.iter().all(|c| !c.guid.is_empty() && c.index > 0 && !c.name.is_empty()));
        let v = crate::ps_json(&["dnsCurrent"], &json!({}), 150).unwrap();
        let all = |v: &serde_json::Value| -> Vec<String> { crate::list(v).iter().filter_map(|s| s.as_str().map(String::from)).filter(|s| !s.starts_with("fec0")).collect() };
        let mut theirs: Vec<Card> = crate::list(&v).iter().map(|c| Card {
            index: c["index"].as_u64().unwrap_or(0) as u32,
            guid: crate::text(c, "guid").to_uppercase(),
            name: crate::text(c, "name").into(),
            servers: all(&c["servers"]),
            fixed: crate::text(c, "fixed").into(),
            v6: c["v6"] == true,
            servers6: all(&c["servers6"]),
            fixed6: Some(crate::text(c, "fixed6").into()),
        }).collect();
        let mut ours: Vec<Card> = ours.into_iter().map(|c| Card { guid: c.guid.to_uppercase(), ..c }).collect();
        // the hidden half of a virtual card has no addresses at all: PowerShell lists it, and nothing can be changed there
        theirs.retain(|c| c.v6 || !c.servers.is_empty() || !c.servers6.is_empty() || ours.iter().any(|o| o.guid == c.guid));
        theirs.sort_by(|a, b| a.guid.cmp(&b.guid));
        ours.sort_by(|a, b| a.guid.cmp(&b.guid));
        assert_eq!(ours, theirs);
    }
}
