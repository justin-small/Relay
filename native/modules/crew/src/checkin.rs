//! Crew check-in (`checkin.py`, #231): who is on the church network, and whether a position is inside the geofence. The position is only compared
//! with the church's and then dropped.

use std::net::IpAddr;

use serde_json::Value;

/// A phone that cannot place itself this closely does not count.
pub const MAX_ACCURACY_M: f64 = 150.0;

/// Metres between two points (haversine, earth radius 6371000).
pub fn distance_m(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let a = ((p2 - p1) / 2.0).sin().powi(2) + p1.cos() * p2.cos() * ((lon2 - lon1).to_radians() / 2.0).sin().powi(2);
    6_371_000.0 * 2.0 * a.sqrt().asin()
}

fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local(),
        IpAddr::V6(v) => (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
    }
}

/// True for a private LAN address. Loopback is not: it is a proxy or this machine, not a phone on the Wi-Fi.
pub fn is_lan(host: &str) -> bool {
    let Ok(ip) = host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>() else { return false };
    let ip = match ip {
        IpAddr::V6(v) => v.to_ipv4_mapped().map_or(IpAddr::V6(v), IpAddr::V4),
        v4 => v4,
    };
    private(ip) && !ip.is_loopback() && !ip.is_unspecified()
}

fn finite(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite() && v.is_number())
}

/// Whether the position (`lat`, `lon`, `accuracy` as sent) is inside the fence (`{"lat", "lon", "radius_m"}`).
pub fn inside(fence: &Value, lat: &Value, lon: &Value, accuracy: &Value) -> bool {
    if fence.is_null() || fence.as_object().is_some_and(|o| o.is_empty()) {
        return false;
    }
    let (Some(lat), Some(lon), Some(acc)) = (finite(lat), finite(lon), finite(accuracy)) else { return false };
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) || !(0.0..=MAX_ACCURACY_M).contains(&acc) {
        return false;
    }
    let (flat, flon, r) = (fence["lat"].as_f64().unwrap_or(0.0), fence["lon"].as_f64().unwrap_or(0.0), fence["radius_m"].as_f64().unwrap_or(0.0));
    distance_m(flat, flon, lat, lon) <= r
}

/// Which plan an arrival is for (`plan_key`): the followed plans' ids joined, or with none the day, in the plan's zone (else this computer's).
pub fn plan_key(tracks: &[relay_core::caps::LinkTrack], now: f64) -> String {
    let mut ids: Vec<String> = tracks
        .iter()
        .filter_map(|t| t.plan.as_ref())
        .map(|p| match &p["id"] {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .collect();
    if ids.is_empty() {
        let zone = tracks
            .first()
            .map(|t| t.zone.as_str())
            .filter(|z| !z.is_empty())
            .and_then(|z| jiff::tz::TimeZone::get(z).ok())
            .unwrap_or_else(jiff::tz::TimeZone::system);
        let at = jiff::Timestamp::from_nanosecond((now * 1e9) as i128).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
        return format!("day:{}", at.to_zoned(zone).date());
    }
    ids.sort();
    ids.join("|")
}
