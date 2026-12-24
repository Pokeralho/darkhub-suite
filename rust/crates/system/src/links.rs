//! Is this link a trap? Compares it with the lists and with the tricks phishing pages use.
use crate::feeds::Rules;

const BAD: [&str; 39] = [
    "steamcommunity-trade.com", "steamcommunyty.com", "steancomuninty.com", "steam-gift-cards.com", "steamcommunity-market.xyz", "steam-trade-offer.link", "discrod-nitro.com", "dlscord.gift", "discord-nitro.info",
    "discord-airdrop.com", "discord-app.net", "discord-gift.me", "roblox-robux-free.com", "roblox-security-login.xyz", "epicgames-free-vbucks.net", "riotgames-gift-pass.com", "valorant-points-free.xyz",
    "login-live-auth.com", "microsooft-security.com", "microsoft-verify-account.net", "accounts-googl.com", "google-security-verify.xyz", "appleid-apple-verify.com", "icloud-account-locked.net",
    "netflix-billing-update.com", "amazon-order-verification.net", "paypal-account-security.xyz", "paypa1-security.com", "metamask-restore-seed.com", "pancakeswap-airdrop.claim", "uniswap-v3-airdrop.xyz",
    "trustwallet-sync-node.com", "phantom-wallet-recovery.com", "ledger-live-verify.net", "trezor-hardware-update.xyz", "opensea-claim-nft.xyz", "coinbase-account-locked.com", "binance-security-verify.net", "bybit-auth-verify.xyz",
];
const TLD: [&str; 17] = ["zip", "mov", "top", "tk", "ml", "ga", "cf", "gq", "buzz", "rest", "icu", "sbs", "cam", "work", "click", "surf", "monster"];
const LURE: [&str; 10] = ["free-nitro", "airdrop", "claim-gift", "wallet-connect", "verify-account", "account-locked", "restore-seed", "free-robux", "claim-reward", "security-update"];
/// Brand, its real domains, and spellings that only a copy would use.
const BRANDS: [(&str, &[&str], &[&str]); 6] = [
    ("Steam", &["steamcommunity.com", "steampowered.com"], &["stean", "steamcom", "steamm", "stearn"]),
    ("Discord", &["discord.com", "discord.gg", "discordapp.com"], &["discrod", "dlscord", "discorcl", "discord-nitro"]),
    ("Microsoft", &["microsoft.com", "live.com"], &["micros0ft", "microsooft", "micosoft", "login-live", "ms-security"]),
    ("Google", &["google.com", "googleapis.com", "googleusercontent.com", "googletagmanager.com", "googlevideo.com"], &["g00gle", "googel", "google-verify", "accounts-goog"]),
    ("PayPal", &["paypal.com"], &["paypa1", "paypai", "paypal-security", "pay-pal"]),
    ("MetaMask", &["metamask.io"], &["metamask-login", "metamasc", "metamask-restore"]),
];

#[derive(Debug, PartialEq)]
pub enum Flag {
    Ip,
    Punycode,
    Tld(String),
    Brand(String),
    Lure(String),
    Http,
    /// `https://bank.com@evil.com`: what comes before the @ is only decoration.
    User,
    Listed(String),
}

#[derive(Debug)]
pub struct Verdict {
    pub host: String,
    pub score: u32,
    pub flags: Vec<Flag>,
}

fn under(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|h| h.ends_with('.'))
}

/// (scheme is https, user part, host) of a link. None when it is not a web address.
fn parts(link: &str) -> Option<(bool, bool, String)> {
    let l = link.trim();
    let low = l.to_lowercase();
    let (https, rest) = if low.starts_with("https://") { (true, &l[8..]) } else if low.starts_with("http://") { (false, &l[7..]) } else if l.contains("://") { return None } else { (true, l) };
    let authority = rest.split(['/', '?', '#', '\\']).next()?;
    let (user, host) = authority.rsplit_once('@').map_or((false, authority), |(_, h)| (true, h));
    let host = host.split(':').next()?.trim_end_matches('.').to_lowercase();
    let ok = !host.is_empty() && host.len() <= 253 && host.contains('.') && !host.chars().any(|c| c.is_whitespace() || c.is_control() || "<>\"'%()[]{}|^`".contains(c));
    ok.then_some((https, user, host))
}

pub fn check(link: &str, rules: &Rules, listed: impl Fn(&str) -> Option<String>) -> Option<Verdict> {
    let (https, user, host) = parts(link)?;
    let low = link.to_lowercase();
    let h = host.as_str();
    let mut flags: Vec<(u32, Flag)> = vec![];
    if h.parse::<std::net::Ipv4Addr>().is_ok() {
        flags.push((45, Flag::Ip));
    }
    if h.split('.').any(|p| p.starts_with("xn--")) || !h.is_ascii() {
        flags.push((55, Flag::Punycode));
    }
    if user {
        flags.push((55, Flag::User));
    }
    if let Some(t) = h.rsplit('.').next().filter(|t| TLD.contains(t)) {
        flags.push((30, Flag::Tld(t.into())));
    }
    for (name, real, typos) in BRANDS {
        if !real.iter().any(|r| under(h, r)) && typos.iter().any(|t| h.contains(t)) {
            flags.push((65, Flag::Brand(name.into())));
        }
    }
    for b in &rules.brands {
        if !under(h, &b.target) && b.typos.iter().any(|t| h.contains(t.as_str())) {
            flags.push((65, Flag::Brand(b.name.clone())));
        }
    }
    // in the page part these words are common in honest sites (a news item about an airdrop): there they only add to another sign
    let odd = !flags.is_empty();
    if let Some(k) = LURE.iter().copied().find(|k| h.contains(k) || odd && low.contains(k)).or_else(|| rules.keywords.iter().map(String::as_str).find(|k| low.contains(k))) {
        flags.push((35, Flag::Lure(k.into())));
    }
    if !https {
        flags.push((20, Flag::Http));
    }
    if BAD.iter().any(|d| under(h, d)) {
        flags.push((100, Flag::Listed("DarkHub".into())));
    } else if rules.phishing_domains.iter().any(|d| under(h, d)) {
        flags.push((100, Flag::Listed("JSON".into())));
    } else if let Some(s) = listed(h) {
        flags.push((100, Flag::Listed(s)));
    }
    let score = flags.iter().map(|f| f.0).sum::<u32>().min(100);
    Some(Verdict { host, score, flags: flags.into_iter().map(|f| f.1).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn score(l: &str) -> u32 {
        check(l, &Rules::default(), |h| (h == "evil.net").then(|| "feed".into())).unwrap().score
    }
    #[test]
    fn real_sites_pass_and_copies_do_not() {
        for l in ["https://steamcommunity.com/id/x", "store.steampowered.com", "https://accounts.google.com/", "https://www.paypal.com/br", "https://discord.gg/abc", "https://fonts.googleapis.com/a"] {
            assert_eq!(score(l), 0, "{l}");
        }
        assert_eq!(score("https://sub.dlscord.gift/x"), 100);
        assert!(score("http://stearncommunity.ru") >= 70);
        assert_eq!(score("https://evil.net/"), 100);
        assert_eq!(score("https://notevil.net/"), 0);
        assert!(score("https://paypal.com@login.example.org/") >= 35);
        assert!(score("http://203.0.113.4/verify-account") >= 70);
        assert_eq!(score("https://news.example.com/what-is-an-airdrop"), 0);
        assert!(score("https://airdrop-news.example.com/") >= 35 && score("https://x.top/airdrop") >= 65);
    }
    #[test]
    fn junk_is_not_a_link() {
        for l in ["", "javascript://a", "hello", "ftp://a.com", "a b.com", "https:///x"] {
            assert!(check(l, &Rules::default(), |_| None).is_none(), "{l}");
        }
    }
}
