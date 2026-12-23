//! The ranges to search. Private and link-local IPv4 only: Relay is never pointed at someone else's network.

use std::net::Ipv4Addr;

/// The most addresses one search asks.
pub const MOST: usize = 1024;

/// `a.b.c.d` or `a.b.c.d/n` (n from 22 to 32), as the first and last address to ask.
pub fn range(text: &str) -> Option<(u32, u32)> {
    let (address, prefix) = match text.trim().split_once('/') {
        Some((a, p)) => (a, p.parse::<u32>().ok().filter(|p| (22..=32).contains(p))?),
        None => (text.trim(), 32),
    };
    let address: Ipv4Addr = address.parse().ok()?;
    if !(address.is_private() || address.is_link_local() || address.is_loopback()) {
        return None;
    }
    let mask = u32::MAX.checked_shl(32 - prefix).unwrap_or(0);
    let first = u32::from(address) & mask;
    let last = first | !mask;
    // A /31 and a /32 have no network or broadcast address to leave out.
    Some(if prefix < 31 { (first + 1, last - 1) } else { (first, last) })
}

/// How many addresses in the ranges are past [`MOST`], so would not be searched.
pub fn left_out(ranges: &[String]) -> usize {
    let mut all: Vec<u32> = Vec::new();
    for (first, last) in ranges.iter().filter_map(|r| range(r)) {
        all.extend(first..=last);
        all.sort_unstable();
        all.dedup();
    }
    all.len().saturating_sub(MOST)
}

/// Every address in the ranges, once each, at most [`MOST`].
pub fn addresses(ranges: &[String]) -> Vec<Ipv4Addr> {
    let mut all: Vec<u32> = Vec::new();
    for (first, last) in ranges.iter().filter_map(|r| range(r)) {
        all.extend((first..=last).take(MOST));
    }
    all.sort_unstable();
    all.dedup();
    all.truncate(MOST);
    all.into_iter().map(Ipv4Addr::from).collect()
}
