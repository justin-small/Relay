//! The ranges to search. Private and link-local IPv4 only: Relay is never pointed at someone else's network.

use std::net::Ipv4Addr;

/// The most addresses one timed SNMP search asks, and the widest single range.
pub const MOST: usize = 1024;
/// The most addresses one press of Find devices looks at.
pub const MOST_FIND: usize = 2048;

fn private(address: Ipv4Addr) -> bool {
    address.is_private() || address.is_link_local() || address.is_loopback()
}

/// `a.b.c.d`, `a.b.c.d/n` (n from 22 to 32), `a.b.c.d-e` or `a.b.c.d-e.f.g.h`, as the first and last address to ask.
pub fn range(text: &str) -> Option<(u32, u32)> {
    let text = text.trim();
    if let Some((from, to)) = text.split_once('-') {
        let from: Ipv4Addr = from.trim().parse().ok()?;
        let to = to.trim();
        let to: Ipv4Addr = to.parse().ok().or_else(|| {
            let [a, b, c, _] = from.octets();
            to.parse::<u8>().ok().map(|d| Ipv4Addr::new(a, b, c, d))
        })?;
        let (first, last) = (u32::from(from), u32::from(to));
        let size = last.checked_sub(first)?;
        // Both ends private and under 1024 apart: nothing between them is public.
        return (private(from) && private(to) && usize::try_from(size).is_ok_and(|s| s < MOST)).then_some((first, last));
    }
    let (address, prefix) = match text.split_once('/') {
        Some((a, p)) => (a, p.parse::<u32>().ok().filter(|p| (22..=32).contains(p))?),
        None => (text, 32),
    };
    let address: Ipv4Addr = address.parse().ok()?;
    if !private(address) {
        return None;
    }
    let mask = u32::MAX.checked_shl(32 - prefix).unwrap_or(0);
    let first = u32::from(address) & mask;
    let last = first | !mask;
    // A /31 and a /32 have no network or broadcast address to leave out.
    Some(if prefix < 31 { (first + 1, last - 1) } else { (first, last) })
}

/// Every address in the ranges, once each, at most `most`, and how many are past that. The earlier ranges are kept first.
pub fn pick(ranges: &[String], most: usize) -> (Vec<Ipv4Addr>, usize) {
    let mut all: Vec<u32> = Vec::new();
    for (first, last) in ranges.iter().filter_map(|r| range(r)) {
        all.extend(first..=last);
    }
    let mut seen = std::collections::HashSet::new();
    all.retain(|a| seen.insert(*a));
    let over = all.len().saturating_sub(most);
    all.truncate(most);
    all.sort_unstable();
    (all.into_iter().map(Ipv4Addr::from).collect(), over)
}

/// How many addresses in the ranges are past [`MOST`], so would not be searched.
pub fn left_out(ranges: &[String]) -> usize {
    pick(ranges, MOST).1
}

/// Every address in the ranges, once each, at most [`MOST`].
pub fn addresses(ranges: &[String]) -> Vec<Ipv4Addr> {
    pick(ranges, MOST).0
}

/// What to look at on a network this computer is on: all of it, or the 256 addresses around this computer's own when it is wide.
pub fn around(address: Ipv4Addr, prefix: u8) -> String {
    format!("{}/{}", Ipv4Addr::from(u32::from(address) & u32::MAX.checked_shl(32 - around_prefix(prefix)).unwrap_or(0)), around_prefix(prefix))
}

fn around_prefix(prefix: u8) -> u32 {
    if (22..=32).contains(&prefix) { u32::from(prefix) } else { 24 }
}
