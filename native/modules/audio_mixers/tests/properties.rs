#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Properties that hold for any input: the codecs invert each other, the fader law is monotone, parsers never panic, and what the settings are cleaned into.

use quickcheck::{quickcheck, TestResult};
use relay_module_audio_mixers::ah::{self, MidiParser, Sq};
use relay_module_audio_mixers::board::strip_list;
use relay_module_audio_mixers::models::{clamp_db, clean_name, db_to_pos, has_strip, model, parse_strip, pos_to_db, round_to, MODELS, OFF_DB};
use relay_module_audio_mixers::osc::{self, Arg};
use relay_module_audio_mixers::settings::clean_settings;
use relay_module_audio_mixers::wing_meters::Meters;
use relay_module_audio_mixers::{behringer as bh, channel, showfile, yamaha};
use serde_json::json;

/// What the text of the double says, which is what `round_to` must answer however it gets there.
fn by_text(x: f64, places: usize) -> f64 {
    format!("{x:.places$}").parse().unwrap()
}

#[test]
fn rounding_at_and_beside_half_way_matches_the_text() {
    for places in 0..=4 {
        let scale = 10f64.powi(i32::try_from(places).unwrap());
        for n in -2000i32..2000 {
            let half = (f64::from(n) + 0.5) / scale;
            for x in [half, half.next_up(), half.next_down(), f64::from(n) / scale] {
                assert_eq!(round_to(x, places).to_bits(), by_text(x, places).to_bits(), "{x:?} to {places}");
            }
        }
    }
}

quickcheck! {
    /// Rounding by arithmetic answers what rounding by way of the text did.
    fn rounding_matches_the_text(x: f64, places: u8) -> TestResult {
        if !x.is_finite() {
            return TestResult::discard();
        }
        let places = usize::from(places % 7);
        // Both as drawn and brought into the range the desks' levels live in.
        let near = x % 1000.0;
        TestResult::from_bool([x, near].into_iter().all(|x| round_to(x, places).to_bits() == by_text(x, places).to_bits()))
    }

    /// The Allen & Heath fader law, up and back, never moves a level by more than one step (at or below -54 dB the fader is off).
    fn ah_levels_round_trip(db: f64) -> TestResult {
        if !db.is_finite() || !(-53.0..=10.0).contains(&db) {
            return TestResult::discard();
        }
        let back = ah::ah_db(i64::from(ah::ah_level(db)));
        TestResult::from_bool((back - db).abs() <= 1.0)
    }

    /// A louder fader never sounds quieter: the law is monotone.
    fn the_fader_law_is_monotone(a: f64, b: f64) -> TestResult {
        if a.is_nan() || b.is_nan() {
            return TestResult::discard();
        }
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        TestResult::from_bool(pos_to_db(lo) <= pos_to_db(hi))
    }

    /// A position is always a level the desks take: -90 (off) to +10.
    fn a_position_is_a_level_the_desks_take(pos: f64) -> bool {
        (OFF_DB..=10.0).contains(&pos_to_db(pos))
    }

    /// Position, level and back is the same position to the rounding the law keeps.
    fn positions_round_trip(p: u16) -> bool {
        let pos = f64::from(p % 10_001) / 10_000.0;
        let back = db_to_pos(Some(pos_to_db(pos)));
        (back - pos).abs() < 0.01 || pos_to_db(pos) <= OFF_DB
    }

    /// A level clamped for a desk is the same when clamped again, and inside the faders' range.
    fn clamping_is_idempotent(db: f64) -> TestResult {
        let Some(once) = clamp_db(db) else { return TestResult::discard() };
        TestResult::from_bool(clamp_db(once) == Some(once) && (OFF_DB..=10.0).contains(&once))
    }

    /// The X32's and the Yamaha's numbers round-trip to the precision they carry.
    fn x32_and_yamaha_levels_round_trip(db: f64) -> TestResult {
        if !(-60.0..=10.0).contains(&db) {
            return TestResult::discard();
        }
        let x = bh::x32_db(f64::from(bh::x32_level(db)));
        let y = yamaha::db(yamaha::level(db));
        TestResult::from_bool((x - db).abs() < 0.5 && (y - db).abs() < 0.01)
    }

    /// A name sent to a desk is plain ASCII, no longer than the desk takes, and cleaning it again changes nothing.
    fn a_name_is_something_a_desk_can_show(text: String, limit: u8) -> bool {
        let limit = usize::from(limit % 40);
        let once = clean_name(&text, limit);
        once.chars().count() <= limit && once.chars().all(|c| (' '..='~').contains(&c)) && clean_name(&once, limit) == once
    }

    /// The MIDI parser takes any bytes, in any pieces, without panicking, and finds the same events however they are cut.
    fn the_midi_parser_does_not_care_where_reads_end(data: Vec<u8>, cut: usize) -> bool {
        let at = if data.is_empty() { 0 } else { cut % (data.len() + 1) };
        let mut whole = MidiParser::new();
        let mut parts = MidiParser::new();
        let all = whole.feed(&data);
        let mut split = parts.feed(&data[..at]);
        split.extend(parts.feed(&data[at..]));
        all == split
    }

    /// An OSC message made from an address and values parses back to them.
    fn osc_round_trips(address: String, i: i32, f: f32, s: String, blob: Vec<u8>) -> TestResult {
        if !address.starts_with('/') || address.contains('\0') || s.contains('\0') || !f.is_finite() {
            return TestResult::discard();
        }
        let args = vec![Arg::Int(i), Arg::Float(f), Arg::Str(s), Arg::Blob(blob)];
        TestResult::from_bool(osc::parse(&osc::message(&address, &args)) == vec![(address, args)])
    }

    /// Whatever arrives from the network, the OSC, RCP, AH-Net and show-file readers answer without panicking.
    fn readers_do_not_panic(data: Vec<u8>, line: String) -> bool {
        let _ = osc::parse(&data);
        let _ = yamaha::parse(&line);
        let _ = yamaha::tokens(&line);
        let _ = bh::x32_strip(&line);
        let _ = bh::x32_send(&line);
        let _ = bh::wing_strip(&line);
        let _ = bh::wing_send(&line);
        let _ = bh::x32_meters(&data);
        let mut buf = data.clone();
        let _ = ah::ahnet_frames(&mut buf);
        let _ = ah::ahnet_fader(&data);
        let _ = ah::ahnet_scene_name(&data);
        let _ = showfile::read(&data);
        true
    }

    /// Any answers to any of a channel's asks are described without panicking, and frames from any bytes always use some up or wait for more.
    fn a_channel_of_any_bytes_is_described(n: u16, data: Vec<u8>) -> bool {
        let mut buf = data.clone();
        while channel::next(&mut buf).is_some() {}
        let found: channel::Answers = channel::look_ups(n).iter().map(|a| (a.key, data.clone())).collect();
        let mut got = found.clone();
        got.extend(channel::values(n, &found).iter().map(|a| (a.key, data.clone())));
        let _ = channel::preamp_look_up(n, &got);
        channel::describe(n, &got, &channel::Buses::default())["channel"] == json!(n)
    }

    /// A WING's meter packet of any content is read whole or not at all, and every level is one the words can say.
    fn wing_meters_are_read_whole_or_not_at_all(body: Vec<u8>, repeat: u8) -> bool {
        let meters = Meters::new(model("wing").unwrap());
        let packet = [b"RLAY".as_slice(), &body.repeat(usize::from(repeat))].concat();
        let got: Option<Vec<(&str, f64)>> = meters.read(&packet).map(Iterator::collect);
        let whole = packet.len() >= 4 + 56 * 16;
        meters.read(&body).is_none()
            && got.is_some() == whole
            && got.is_none_or(|g| g.len() == 56 && g.iter().all(|(k, db)| has_strip(model("wing").unwrap(), k) && (-128.0..128.0).contains(db)))
    }

    /// Settings of any shape clean to something that cleans to itself, and never to more than the module allows.
    fn cleaning_settings_twice_is_cleaning_once(host: String, name: String, port: i64, channel: i64, model_pick: u8, user: i64) -> bool {
        let m = MODELS[usize::from(model_pick) % MODELS.len()].id;
        let raw = json!({"desks": [{"model": m, "host": host, "name": name, "port": port, "midi_channel": channel}, {"model": m}], "watchdog": {"user_id": user, "mutes": ["desk1:in1"]}});
        let once = clean_settings(&raw);
        let twice = clean_settings(&once);
        let d = &once["desks"][0];
        // The one thing a second cleaning changes: a space the first cut at 40 characters left at the end of a name (Python's `strip()[:40]` does the same).
        let mut again = once.clone();
        again["desks"][0]["name"] = json!(relay_module_audio_mixers::settings::strip(d["name"].as_str().unwrap()));
        once["desks"].as_array().unwrap().len() <= 8
            && (once == twice || again == twice)
            && (0..=65535).contains(&d["port"].as_i64().unwrap())
            && (1..=16).contains(&d["midi_channel"].as_i64().unwrap())
            && d["name"].as_str().unwrap().chars().count() <= 40
    }

    /// A strip list only names strips the desk has, never twice, and never more than fit on a fader bank.
    fn strip_lists_stay_on_the_desk(spec: String, pick: u8) -> bool {
        let m = &MODELS[usize::from(pick) % MODELS.len()];
        let got = strip_list(&spec, m);
        let unique: std::collections::BTreeSet<&String> = got.iter().collect();
        got.len() <= 16 && unique.len() == got.len() && got.iter().all(|k| has_strip(m, k) && parse_strip(k).is_some())
    }

    /// An SQ address answers to exactly the strip it was made for.
    fn sq_params_name_their_strip(n: u8) -> TestResult {
        let sq = Sq::new(model("sq5").unwrap(), 1);
        let n = u32::from(n % 48) + 1;
        let (msb, lsb) = ah::param(ah::sq_level_base("in"), n - 1);
        let (vc, vf) = ah::sq_level(-10.0);
        TestResult::from_bool(matches!(sq.value(msb, lsb, vc, vf), Some(ah::SqValue::Level(k, db)) if k == format!("in{n}") && (db + 10.0).abs() < 0.2))
    }
}
