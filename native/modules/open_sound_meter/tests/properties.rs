//! Properties that hold for any input: what a packet is read as, and what the settings are cleaned into.

use quickcheck::quickcheck;
use relay_module_open_sound_meter::packet::{parse_packet, read_packet, slot, Packet};
use relay_module_open_sound_meter::settings::{clean_settings, is_group};
use serde_json::json;

quickcheck! {
    /// Whatever arrives, reading it does not fail, and every level it finds is in range and under a known name.
    fn any_bytes_read_and_levels_are_in_range(data: Vec<u8>) -> bool {
        match parse_packet(&data, "A", "slow") {
            None => true,
            Some(r) => r.iter().all(|(k, v)| matches!(k.as_str(), "a_fast" | "a_slow" | "c_fast" | "c_slow" | "leq_a") && v.as_f64().is_some_and(|n| (-20.0..=200.0).contains(&n))),
        }
    }

    /// Whatever level Open Sound Meter's own message holds, it is a reading, and never below what core's meters show.
    fn its_own_levels_are_never_missing(full_scale: i16) -> bool {
        let sent = f64::from(full_scale) / 10.0;
        let packet = json!({"api": "Open Sound Meter", "message": "levels", "data": {"A": {"Slow": sent}}}).to_string();
        match read_packet(packet.as_bytes(), "C", "fast") {
            Packet::Reading(r) => r["a_slow"].as_f64().is_some_and(|got| (got - (sent + 140.0).max(-20.0)).abs() < 1e-9),
            Packet::NoLevel => sent + 140.0 > 200.0,
            Packet::Unknown => false,
        }
    }

    /// A number written after a name Relay knows is the level that name stands for.
    fn a_named_pair_is_read(n: u8) -> bool {
        let level = f64::from(n % 120);
        parse_packet(format!("LAF={level}").as_bytes(), "A", "slow").is_some_and(|r| r["a_fast"].as_f64() == Some(level))
    }

    /// Whatever a key is, it stands for a level or for none.
    fn any_key_is_a_level_or_none(key: String) -> bool {
        slot(&key, "A", "fast").is_none_or(|s| matches!(s.as_str(), "a_fast" | "a_slow" | "c_fast" | "c_slow" | "leq_a"))
    }

    /// Cleaning what was already cleaned changes nothing.
    fn cleaning_twice_is_cleaning_once(group: String, port: i64, warn: f64, limit: f64) -> bool {
        let once = clean_settings(&json!({"group": group, "port": port, "warn_db": warn, "limit_db": limit}));
        clean_settings(&once) == once
    }

    /// A cleaned setting is a port in range, a group Relay may join or none, and a limit that never sits below the warning.
    fn a_cleaned_setting_is_in_range(group: String, port: i64, warn: f64, limit: f64) -> bool {
        let s = clean_settings(&json!({"group": group, "port": port, "warn_db": warn, "limit_db": limit}));
        let g = s["group"].as_str().unwrap();
        (g.is_empty() || is_group(g)) && (1..=65535).contains(&s["port"].as_i64().unwrap()) && s["warn_db"].as_f64() <= s["limit_db"].as_f64()
    }
}
