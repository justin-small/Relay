#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! Properties that hold for any input: what the settings are cleaned into, and what the text ring keeps.

use quickcheck::quickcheck;
use relay_core::caps::Turn;
use relay_core::schedules::Window;
use relay_module_talkback::follow::{decide, spans, Action, Memory};
use relay_module_talkback::ring::Ring;
use relay_module_talkback::speakers::{clean_name, Speakers, MAX_NAME, MAX_SPEAKERS};
use relay_module_talkback::talk::{Presses, IDLE, TALK_MAX_S};
use relay_module_talkback::settings::{clean_settings, is_current, lanes, shared_bus_lanes, unconfirmed_shares, MAX_TALK_LANES};
use serde_json::{json, Value};

fn ids(lines: &[serde_json::Value]) -> Vec<u64> {
    lines.iter().map(|l| l["id"].as_u64().expect("every line has an id")).collect()
}

/// Any JSON value a hand-edited or damaged `config.json` could hold in a field, chosen by `kind`.
fn junk(kind: u8, n: i64, s: &str) -> Value {
    match kind % 8 {
        0 => Value::Null,
        1 => json!(n),
        2 => json!(s),
        3 => json!(n % 2 == 0),
        4 => json!([n, s]),
        5 => json!({"x": s}),
        6 => json!(n as f64 / 7.0),
        _ => json!(s.to_uppercase()),
    }
}

/// A stored `talkback` setting built from random parts: some keys present, each of any type, plus a `lanes` of anything.
fn stored(parts: &[(u8, i64, String)], with_list: bool) -> Value {
    let entry = |p: &(u8, i64, String)| {
        let mut o = serde_json::Map::new();
        for (i, key) in ["id", "name", "lane", "backend", "source_language", "shared_ok", "follow", "lead_min", "stop_min", "also_stop"].iter().enumerate() {
            if (p.0 >> (i % 8)) & 1 == 1 {
                o.insert((*key).to_owned(), junk(p.0.wrapping_add(i as u8), p.1, &p.2));
            }
        }
        Value::Object(o)
    };
    if with_list {
        json!({"lanes": parts.iter().map(entry).collect::<Vec<_>>(), "lane": 5})
    } else {
        parts.first().map_or(Value::Null, entry)
    }
}

#[test]
fn the_defaults_are_what_nothing_cleans_to_and_a_stored_config_loads_unchanged() {
    assert_eq!(relay_module_talkback::settings::defaults(), clean_settings(&Value::Null));
    let old = json!({"lane": 7, "backend": "scribe", "source_language": "ENGLISH"});
    let want = json!({"lanes": [{"id": "talkback", "name": "Talkback", "lane": 7, "backend": "scribe", "source_language": "ENGLISH", "shared_ok": false, "follow": false, "lead_min": 15, "stop_min": 0, "also_stop": false}]});
    assert_eq!(clean_settings(&old), want, "a config saved before lanes loads as one lane named Talkback with the same values");
    assert!(!is_current(&old), "and is saved again in the new shape");
    assert!(is_current(&want), "which then is left alone");
    assert_eq!(clean_settings(&want), want);
}

#[test]
fn a_lane_keeps_a_good_id_and_is_given_one_when_it_has_none() {
    let id_of = |raw: Value| lanes(&json!({"lanes": [raw]}))[0].id.clone();
    let kept = ["a", "talk-back_2", "0", "-", "_", &"x".repeat(32)];
    for good in kept {
        assert_eq!(id_of(json!({"id": good})), good, "{good} is a good id");
    }
    for bad in ["", "A", "a b", "a.b", "é", "a/b", &"x".repeat(33)] {
        assert_eq!(id_of(json!({"id": bad})), "talkback", "{bad:?} is not an id, so the first lane is given the first lane's");
    }
    let ids = |v: Value| lanes(&v).iter().map(|l| l.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(json!({"lanes": [{"id": "x"}, {}, {}]})), ["x", "lane-2", "lane-3"], "a lane after the first gets lane-<its place>, never the first lane's id");
    assert_eq!(ids(json!({"lanes": [{}, {"id": "talkback"}, {"id": "lane-3"}, {}]})), ["talkback", "lane-2", "lane-3", "lane-4"], "a taken id is skipped, so no two lanes share one");
    assert_eq!(ids(json!({"lanes": [{"id": "lane-2"}, {}, {}]})), ["lane-2", "lane-3", "lane-4"], "an id a later lane would get is skipped too");
}

#[test]
fn shared_bus_lanes_need_every_lane_on_them_to_agree() {
    let mk = |id: &str, lane: i64, ok: bool| json!({"id": id, "lane": lane, "shared_ok": ok});
    let l = lanes(&json!({"lanes": [mk("a", 3, true), mk("b", 3, false), mk("c", 4, false), mk("d", 0, false), mk("e", 0, false)]}));
    assert_eq!(shared_bus_lanes(&l), vec![(3, vec!["a".to_owned(), "b".to_owned()])], "no lane is shared twice, and no bus lane means none");
    assert_eq!(unconfirmed_shares(&l).len(), 1, "b has not agreed");
    let l = lanes(&json!({"lanes": [mk("a", 3, true), mk("b", 3, true)]}));
    assert!(unconfirmed_shares(&l).is_empty(), "both agreed");
}

quickcheck! {
    /// However many lines are said into a ring of any size, the ids it keeps go strictly up, and the newest is the count said.
    fn ids_strictly_increase(cap: u8, said: u8) -> bool {
        let mut ring = Ring::new(usize::from(cap));
        for i in 0..said {
            ring.push(f64::from(i), "x");
        }
        let kept = ids(&ring.recent(usize::MAX));
        kept.windows(2).all(|w| w[0] < w[1]) && ring.last() == u64::from(said)
    }

    /// A reconnect with `since` gets each line after it exactly once, in order, and what it did not get is counted as lost: held plus lost plus given is every line said.
    fn since_never_repeats_or_skips_silently(cap: u8, said: u8, since: u8) -> bool {
        let mut ring = Ring::new(usize::from(cap));
        for i in 0..said {
            ring.push(f64::from(i), "x");
        }
        let c = ring.since(u64::from(since), false);
        let got = ids(&c.lines);
        if u64::from(since) > ring.last() {
            return c.reset && c.lost == 0;
        }
        let in_order_once = got.windows(2).all(|w| w[0] < w[1]);
        let none_old = got.iter().all(|&id| id > u64::from(since));
        let whole = got.len() as u64 + c.lost == ring.last() - u64::from(since);
        !c.reset && in_order_once && none_old && whole
    }

    /// A client that comes back after the server restarted (a different epoch) is told to start over and given the whole ring.
    fn a_changed_epoch_resets(cap: u8, said: u8, since: u8) -> bool {
        let mut ring = Ring::new(usize::from(cap));
        for i in 0..said {
            ring.push(f64::from(i), "x");
        }
        let c = ring.since(u64::from(since), true);
        c.reset && c.lines == ring.recent(usize::MAX)
    }

    /// Fields that tag a line with its lane go on it, but never replace the id, time or text the ring keeps.
    fn a_tag_never_overwrites_what_the_ring_keeps(text: String, tag: String) -> bool {
        let mut ring = Ring::new(4);
        let line = ring.push_with(1.0, &text, &json!({"id": tag, "seq": tag, "ts": tag, "text": tag, "lane_id": tag}));
        line["id"] == json!(1) && line["seq"] == json!(1) && line["ts"] == json!(1.0) && line["text"] == json!(text) && line["lane_id"] == json!(tag)
    }

    /// Cleaning what was already cleaned changes nothing, for any one-lane config: a cut that lands after a space is trimmed again.
    fn cleaning_twice_is_cleaning_once(lane: i64, backend: String, language: String) -> bool {
        let once = clean_settings(&json!({"lane": lane, "backend": backend, "source_language": language}));
        clean_settings(&once) == once && is_current(&once)
    }

    /// The same for a backend that is long and padded with spaces, which random strings seldom are: the cut at 40 can leave a space at the end.
    fn cleaning_a_padded_backend_is_idempotent(word: String, spaces: u8, tail: String) -> bool {
        let backend = format!("{word}{}{tail}", " ".repeat(usize::from(spaces) % 45));
        let once = clean_settings(&json!({"backend": backend}));
        let b = once["lanes"][0]["backend"].as_str().unwrap_or("x");
        clean_settings(&once) == once && b == b.trim()
    }

    /// Any stored value at all, old or damaged (every key of any type, lanes of anything, lanes beside the old keys) loads to a valid list of lanes, and
    /// cleaning that list again, or saving it and loading it, changes nothing: the migration can run any number of times.
    fn any_stored_config_loads_to_valid_lanes_and_cleaning_is_idempotent(parts: Vec<(u8, i64, String)>, with_list: bool) -> bool {
        let raw = stored(&parts, with_list);
        let once = clean_settings(&raw);
        let list = once["lanes"].as_array().expect("a list of lanes");
        let ids: Vec<&str> = list.iter().map(|l| l["id"].as_str().expect("an id")).collect();
        let unique = ids.iter().enumerate().all(|(i, id)| !ids[..i].contains(id));
        let good_ids = ids.iter().all(|id| !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_'));
        let ranges = list.iter().all(|l| {
            let (name, backend) = (l["name"].as_str().unwrap_or(""), l["backend"].as_str().unwrap_or("x"));
            (0..=32).contains(&l["lane"].as_i64().unwrap_or(-1))
                && !name.is_empty() && name.chars().count() <= 40 && name == name.trim()
                && backend.chars().count() <= 40 && backend == backend.to_lowercase() && backend == backend.trim()
                && matches!(l["source_language"].as_str(), Some("" | "ENGLISH"))
                && l["shared_ok"].is_boolean()
                && l["follow"].is_boolean() && l["also_stop"].is_boolean()
                && (0..=240).contains(&l["lead_min"].as_i64().unwrap_or(-1)) && (0..=240).contains(&l["stop_min"].as_i64().unwrap_or(-1))
                && l.as_object().is_some_and(|o| o.len() == 10)
        });
        (1..=MAX_TALK_LANES).contains(&list.len()) && unique && good_ids && ranges && clean_settings(&once) == once && is_current(&once) && lanes(&once).len() == list.len()
    }

    /// Whatever is saved, nothing but the list of lanes comes out: the old keys are gone from what is written back.
    fn only_its_own_keys_survive(key: String, value: String) -> bool {
        let s = clean_settings(&json!({key: value, "lane": 3}));
        s.as_object().unwrap().len() == 1 && s.get("lanes").is_some()
    }

    /// A bus lane shared by lanes that all agreed is never reported as unconfirmed, and one that is not shared never is either.
    fn unconfirmed_shares_are_shared_and_not_agreed(parts: Vec<(u8, u8, bool)>) -> bool {
        let list: Vec<Value> = parts.iter().take(MAX_TALK_LANES).enumerate().map(|(i, (lane, _, ok))| json!({"id": format!("l{i}"), "lane": i64::from(*lane % 5), "shared_ok": ok})).collect();
        let l = lanes(&json!({"lanes": list}));
        let shared = shared_bus_lanes(&l);
        unconfirmed_shares(&l).iter().all(|(bus, ids)| *bus != 0 && ids.len() > 1 && shared.iter().any(|(b, i)| b == bus && i == ids))
            && shared.iter().all(|(bus, ids)| {
                let agreed = ids.iter().all(|id| l.iter().any(|x| x.id == *id && x.shared_ok));
                agreed != unconfirmed_shares(&l).iter().any(|(b, _)| b == bus)
            })
    }

    /// For any services, any time, any lead and delay and anything the schedule remembers: it never starts a lane outside `[start - lead, end + delay)` of
    /// some service, and never stops one while `now` is inside an overlapping or back-to-back pair's widened span (judged on the services themselves, not on
    /// the merged stretches the decision is made on).
    fn the_schedule_never_starts_outside_or_stops_inside_a_service(services: Vec<(u16, u16)>, now: u16, lead: u8, delay: u8, running: bool, also_stop: bool, memory: (Option<u16>, bool, Option<u16>, bool)) -> bool {
        // Small numbers, so services often touch and overlap; times in seconds, the lead and delay in minutes up to the cap.
        let windows: Vec<Window> = services.iter().map(|(s, len)| window(i64::from(*s), i64::from(*s) + i64::from(*len))).collect();
        let (lead, delay) = (i64::from(lead) % 5, i64::from(delay) % 5);
        let now = i64::from(now);
        let inside = windows.iter().any(|w| w.start - lead * 60 <= now && now < w.stop + delay * 60);
        let mut mem = Memory { owned_until: memory.0.map(i64::from), names: Vec::new(), held: memory.2.map(i64::from), was_active: memory.1, manual: memory.3, retried: None };
        let before = mem.clone();
        match decide(&spans(&windows, lead, delay), now, running, also_stop, &mut mem) {
            Action::Start { until } => inside && !running && until > now,
            Action::Stop => !inside && running && before.owned_until.is_some_and(|u| now >= u),
            Action::Release => !inside && running && before.owned_until.is_some_and(|u| now < u),
            Action::Nothing => true,
        }
    }

    /// The stretches are in order, never overlap or touch, and every service sits inside one of them widened by exactly the lead and the delay.
    fn stretches_are_ordered_apart_and_cover_every_service(services: Vec<(u16, u16)>, lead: u8, delay: u8) -> bool {
        let windows: Vec<Window> = services.iter().map(|(s, len)| window(i64::from(*s), i64::from(*s) + i64::from(*len))).collect();
        let (lead, delay) = (i64::from(lead) % 5, i64::from(delay) % 5);
        let all = spans(&windows, lead, delay);
        all.windows(2).all(|p| p[0].stop < p[1].start)
            && all.iter().all(|s| s.start < s.stop)
            && windows.iter().filter(|w| w.stop > w.start).all(|w| all.iter().any(|s| s.start <= w.start - lead * 60 && w.stop + delay * 60 <= s.stop))
    }

    /// A lane the schedule does not own is never stopped or released, whatever the time: only a lane the schedule started (or adopted) is.
    fn a_lane_the_schedule_does_not_own_is_never_stopped(services: Vec<(u16, u16)>, now: u16, running: bool) -> bool {
        let windows: Vec<Window> = services.iter().map(|(s, len)| window(i64::from(*s), i64::from(*s) + i64::from(*len))).collect();
        // A lane that is already listening when it first sees a service is the operator's (`also_stop` is off), however long it listens.
        let mut mem = Memory::default();
        let all = spans(&windows, 0, 0);
        (0..3).all(|k| !matches!(decide(&all, i64::from(now) + k * 7, running, false, &mut mem), Action::Stop | Action::Release))
    }
}

/// A turn of speaker `who % 6`, `len` seconds long starting `at` seconds in (small numbers, so turns often touch and overlap).
fn turn(who: u8, at: u8, len: u8) -> Turn {
    Turn { speaker: format!("speaker_{}", who % 6), confidence: f64::from(who) / 255.0, start: f64::from(at), end: f64::from(at) + f64::from(len % 20) }
}

/// A ring of `lines` lines, each labelled from `turns`, as the lane labels them, and the roster that did it.
fn labelled(lines: u8, turns: &[(u8, u8, u8)]) -> (Ring, Speakers) {
    let mut speakers = Speakers::default();
    for (w, a, l) in turns {
        speakers.note(&turn(*w, *a, *l));
    }
    let mut ring = Ring::new(usize::from(lines).max(1));
    for i in 0..lines {
        let (from, to) = (f64::from(i), f64::from(i) + 1.5);
        let who = speakers.who(from, to);
        ring.push_with(to, "x", &json!({"from": from, "speaker": who.as_ref().map(|w| w.0.clone()), "name": null}));
    }
    (ring, speakers)
}

fn ids_and_texts(ring: &Ring) -> Vec<(u64, String)> {
    ring.recent(usize::MAX).iter().map(|l| (l["id"].as_u64().expect("an id"), l["text"].as_str().expect("text").to_owned())).collect()
}

quickcheck! {
    /// Renaming or merging speakers, in any order, changes who a line is said by and never which lines there are: none is lost, none repeated, and the ids and
    /// text stay in the order they were said.
    fn a_rename_or_merge_never_loses_or_duplicates_a_line(lines: u8, turns: Vec<(u8, u8, u8)>, actions: Vec<(bool, u8, u8, String)>) -> bool {
        let (mut ring, mut speakers) = labelled(lines, &turns);
        let before = ids_and_texts(&ring);
        for (merge, a, b, name) in actions {
            let (a, b) = (format!("speaker_{}", a % 6), format!("speaker_{}", b % 6));
            if merge {
                if speakers.merge(&a, &b).is_ok() {
                    let to = speakers.name_of(&b).to_owned();
                    ring.amend(|l| { let mine = l["speaker"] == json!(a); if mine { l["speaker"] = json!(b); l["name"] = json!(to); } mine });
                }
            } else if let Ok(kept) = speakers.rename(&a, &name) {
                ring.amend(|l| { let mine = l["speaker"] == json!(a); if mine { l["name"] = json!(kept); } mine });
            }
        }
        ids_and_texts(&ring) == before
    }

    /// A line is labelled only by a speaker who is on the roster, and after a merge nobody the roster dropped is named on any line it was merged out of.
    fn lines_are_only_ever_given_to_a_known_speaker(lines: u8, turns: Vec<(u8, u8, u8)>, from: u8, into: u8) -> bool {
        let (mut ring, mut speakers) = labelled(lines, &turns);
        let (from, into) = (format!("speaker_{}", from % 6), format!("speaker_{}", into % 6));
        if speakers.merge(&from, &into).is_ok() {
            ring.amend(|l| { let mine = l["speaker"] == json!(from); if mine { l["speaker"] = json!(into); } mine });
            return !speakers.knows(&from) && ring.recent(usize::MAX).iter().all(|l| l["speaker"] != json!(from));
        }
        true
    }

    /// However many voices a backend reports, the roster and the turns it keeps stay within their bounds.
    fn the_roster_and_turns_are_bounded(turns: Vec<(u8, u8, u8)>, many: u8) -> bool {
        let mut s = Speakers::default();
        for (i, (w, a, l)) in turns.iter().enumerate() {
            let mut t = turn(*w, *a, *l);
            t.speaker = format!("v{}", usize::from(*w) + i * usize::from(many));
            s.note(&t);
        }
        s.len() <= MAX_SPEAKERS && s.view().len() == s.len()
    }

    /// A name is at most `MAX_NAME` characters with nothing to trim and no control characters, and cleaning it again changes nothing.
    fn a_name_is_bounded_and_cleaning_it_twice_changes_nothing(raw: String) -> bool {
        let once = clean_name(&raw);
        once.chars().count() <= MAX_NAME && once == once.trim() && !once.chars().any(char::is_control) && clean_name(&once) == once
    }

    /// The speaker a line is given is the one whose turns overlap it most, and a line no turn touches is given to nobody.
    fn a_line_goes_to_the_speaker_with_the_most_overlap(a: u8, b: u8, from: u8, len: u8) -> bool {
        let (mut s, from, to) = (Speakers::default(), f64::from(from), f64::from(from) + f64::from(len % 30) + 1.0);
        let (x, y) = (Turn { speaker: "x".into(), confidence: 0.5, start: f64::from(a % 60), end: f64::from(a % 60) + 10.0 }, Turn { speaker: "y".into(), confidence: 0.5, start: f64::from(b % 60), end: f64::from(b % 60) + 10.0 });
        s.note(&x);
        s.note(&y);
        let share = |t: &Turn| (to.min(t.end) - from.max(t.start)).max(0.0);
        match s.who(from, to) {
            None => share(&x) <= 0.0 && share(&y) <= 0.0,
            Some((id, _)) => {
                let (mine, other) = if id == "x" { (share(&x), share(&y)) } else { (share(&y), share(&x)) };
                mine > 0.0 && mine >= other
            }
        }
    }
}

#[test]
fn a_stretch_that_goes_away_releases_the_lane_and_one_that_ends_stops_it() {
    let mut mem = Memory { owned_until: Some(1000), names: vec!["Service".to_owned()], ..Memory::default() };
    assert_eq!(decide(&[], 500, true, false, &mut mem), Action::Release, "before its end, with no service left: released, not stopped");
    assert_eq!(mem.owned_until, None, "and the lane is the operator's now");
    let mut mem = Memory { owned_until: Some(1000), ..Memory::default() };
    assert_eq!(decide(&[], 1000, true, false, &mut mem), Action::Stop, "at its end: stopped");
    let mut mem = Memory { owned_until: Some(1000), ..Memory::default() };
    assert_eq!(decide(&[], 1000, false, false, &mut mem), Action::Nothing, "a lane that is no longer listening needs nothing");
}

#[test]
fn stretches_join_names_once_and_a_service_with_no_length_is_none() {
    let a = window(100, 200);
    let mut b = window(200, 300);
    b.names = a.names.clone();
    let all = spans(&[a.clone(), b], 0, 0);
    assert_eq!(all, vec![relay_module_talkback::follow::Span { start: 100, stop: 300, names: a.names }], "touching services are one stretch, each name once");
    assert!(spans(&[window(100, 100), window(300, 200)], 5, 5).is_empty(), "a service that ends when it starts, or before, is no stretch even with a lead");
    assert!(relay_module_talkback::follow::wall() > 1_700_000_000, "the clock reads real time");
}

fn window(start: i64, stop: i64) -> Window {
    Window { start, stop, names: vec![format!("s{start}")], ids: vec![format!("s{start}")], tz: "America/New_York".to_owned() }
}

// ------------------------------------------------------------------ merging, the roster and voices (#96)
use relay_module_talkback::roster::{Roster, MAX_PEOPLE};
use relay_module_talkback::voice::{self, best, cosine, unit, Print, DIM, MAX_WEIGHT, THRESHOLD};

/// Merge `from` into `into` the way a lane does: the roster, and every line `from` said.
fn merge_lines(ring: &mut Ring, speakers: &mut Speakers, from: &str, into: &str) {
    if speakers.merge(from, into).is_ok() {
        ring.amend(|l| {
            let mine = l["speaker"] == json!(from);
            if mine {
                l["speaker"] = json!(into);
            }
            mine
        });
    }
}

fn owners(ring: &Ring) -> Vec<(u64, Value)> {
    ring.recent(usize::MAX).iter().map(|l| (l["id"].as_u64().unwrap(), l["speaker"].clone())).collect()
}

fn dir() -> std::path::PathBuf {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    std::env::temp_dir().join(format!("relay-talkback-props-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)))
}

/// A vector of `DIM` numbers made from `seed`, not all zero.
fn vector(seed: &[i8]) -> Vec<f32> {
    (0..DIM).map(|i| f32::from(seed.get(i % seed.len().max(1)).copied().unwrap_or(1)) + (i % 7) as f32).collect()
}

quickcheck! {
    /// Merging is associative: folding a into b and then b into c leaves every line with the same owner as folding b into c and then a into c, whatever was said.
    fn merging_is_associative(lines: u8, turns: Vec<(u8, u8, u8)>, a: u8, b: u8, c: u8) -> bool {
        let id = |n: u8| format!("speaker_{}", n % 6);
        let (a, b, c) = (id(a), id(b), id(c));
        if a == b || b == c || a == c {
            return true;
        }
        let ((mut r1, mut s1), (mut r2, mut s2)) = (labelled(lines, &turns), labelled(lines, &turns));
        if ![&a, &b, &c].iter().all(|x| s1.knows(x)) {
            return true; // a merge of a speaker who is not there is refused, and refusals depend on order
        }
        merge_lines(&mut r1, &mut s1, &a, &b);
        merge_lines(&mut r1, &mut s1, &b, &c);
        merge_lines(&mut r2, &mut s2, &b, &c);
        merge_lines(&mut r2, &mut s2, &a, &c);
        owners(&r1) == owners(&r2) && s1.view().len() == s2.view().len()
    }

    /// A speaker merged away never comes back, even when the backend goes on reporting its id: its turns are heard as the speaker it went into, and no line is
    /// given to it again.
    fn a_merged_speaker_never_reappears(turns: Vec<(u8, u8, u8)>, from: u8, into: u8, later: Vec<(u8, u8)>) -> bool {
        let mut s = Speakers::default();
        for (w, a, l) in &turns {
            s.note(&turn(*w, *a, *l));
        }
        let (from, into) = (format!("speaker_{}", from % 6), format!("speaker_{}", into % 6));
        if s.merge(&from, &into).is_err() {
            return true;
        }
        for (at, len) in later {
            let mut t = turn(0, at, len);
            t.speaker = from.clone();
            s.note(&t);
        }
        !s.knows(&from) && s.resolve(&from) == into && s.view().iter().all(|v| v["id"] != json!(from)) && s.who(0.0, 300.0).is_none_or(|(id, _)| id != from)
    }

    /// Merging never loses or repeats a line, in any order, any number of times.
    fn merging_in_any_order_keeps_every_line(lines: u8, turns: Vec<(u8, u8, u8)>, merges: Vec<(u8, u8)>) -> bool {
        let (mut ring, mut speakers) = labelled(lines, &turns);
        let before = ids_and_texts(&ring);
        for (a, b) in merges {
            merge_lines(&mut ring, &mut speakers, &format!("speaker_{}", a % 6), &format!("speaker_{}", b % 6));
        }
        ids_and_texts(&ring) == before
    }

    /// Any names, in any spelling: the roster holds each person once, no more than its bound, every name clean, and what is saved is what is loaded.
    fn the_roster_is_bounded_clean_and_survives_a_restart(names: Vec<String>) -> bool {
        let d = dir();
        let mut r = Roster::open(&d);
        for n in names.iter().take(8) {
            let _ = r.add(n);
        }
        let people: Vec<String> = r.people().iter().map(|(n, _)| (*n).to_owned()).collect();
        let again = Roster::open(&d);
        let same = again.people().iter().map(|(n, _)| (*n).to_owned()).collect::<Vec<_>>() == people;
        let distinct = people.iter().enumerate().all(|(i, n)| people[..i].iter().all(|m| !relay_core::text::same_name(m, n)));
        let clean = people.iter().all(|n| clean_name(n) == *n && !n.is_empty());
        let _ = std::fs::remove_dir_all(&d);
        people.len() <= MAX_PEOPLE.min(8) && same && distinct && clean
    }

    /// A print is kept only for a person who is in the roster, and forgetting that person leaves neither their name nor anything of their voice on disk.
    fn a_print_needs_a_name_and_forgetting_leaves_nothing(name: String, other: String, seed: Vec<i8>) -> bool {
        let d = dir();
        let mut r = Roster::open(&d);
        let Ok(kept) = r.add(&name) else { return true };
        let v = unit(vector(&seed)).unwrap();
        let strangers = !relay_core::text::same_name(&kept, &other) && !r.learn(&other, &v);
        let learned = r.learn(&kept, &v) && r.prints() == 1;
        let on_disk = std::fs::read_to_string(d.join("prints.json")).unwrap_or_default().matches("\"print\"").count() == 1;
        r.forget(&kept);
        // The files are compared whole: a name such as "[" is in any JSON text, so searching for it says nothing.
        let left = |f: &str| serde_json::from_str::<Value>(&std::fs::read_to_string(d.join(f)).unwrap_or_default()).unwrap_or_default();
        let gone = left("roster.json") == serde_json::json!({"version": 1, "people": [], "last": {}}) && left("prints.json") == serde_json::json!({"version": 1, "prints": []});
        let _ = std::fs::remove_dir_all(&d);
        strangers && learned && on_disk && gone && r.people().is_empty()
    }

    /// A print is always length 1 and the right size, or nothing; how alike two are is symmetric and between -1 and 1.
    fn prints_are_unit_and_cosine_is_symmetric_and_bounded(a: Vec<i8>, b: Vec<i8>) -> bool {
        let (Some(a), Some(b)) = (unit(vector(&a)), unit(vector(&b))) else { return false };
        let c = cosine(&a, &b);
        (cosine(&a, &a) - 1.0).abs() < 1e-4 && (c - cosine(&b, &a)).abs() < 1e-6 && (-1.001..=1.001).contains(&c) && a.len() == DIM
    }

    /// Anything that is not DIM finite numbers is no print.
    fn a_print_of_the_wrong_size_or_with_junk_is_nothing(n: u16, junk: f32) -> bool {
        let n = usize::from(n % 600);
        let mut v = vec![0.5_f32; n];
        if let Some(x) = v.first_mut() {
            *x = junk;
        }
        match unit(v) {
            Some(u) => n == DIM && junk.is_finite() && (cosine(&u, &u) - 1.0).abs() < 1e-3,
            None => true,
        }
    }

    /// A number too big to square is junk too, not a print of all zeros.
    fn a_print_too_big_to_measure_is_nothing(negative: bool) -> bool {
        let mut v = vec![0.5_f32; DIM];
        v[0] = if negative { f32::MIN } else { f32::MAX };
        unit(v).is_none()
    }

    /// Refining a print by any number of voices keeps it a print and its weight bounded, so one stretch of speech cannot take it over.
    fn refining_keeps_a_print_a_print_and_its_weight_bounded(first: Vec<i8>, more: Vec<Vec<i8>>) -> bool {
        let mut p = Print::new(unit(vector(&first)).unwrap());
        for m in more.iter().take(40) {
            p.blend(&unit(vector(m)).unwrap());
        }
        p.n <= MAX_WEIGHT && (cosine(&p.vec, &p.vec) - 1.0).abs() < 1e-3
    }

    /// A voice is only ever suggested as someone at or over the threshold, never as a name that was turned down, and never when two people are too close to choose.
    fn a_suggestion_is_over_the_threshold_clear_of_the_runner_up_and_not_rejected(voice_seed: Vec<i8>, people: Vec<Vec<i8>>, rejected: Vec<u8>) -> bool {
        let v = unit(vector(&voice_seed)).unwrap();
        let prints: Vec<(String, Vec<f32>)> = people.iter().take(8).enumerate().map(|(i, s)| (format!("P{i}"), unit(vector(s)).unwrap())).collect();
        let rej: Vec<String> = rejected.iter().map(|r| format!("p{}", r % 8)).collect();
        match best(&v, prints.iter().map(|(n, p)| (n.as_str(), p.as_slice())), &rej) {
            None => true,
            Some((name, score)) => {
                let mut scores: Vec<f32> = prints.iter().map(|(_, p)| cosine(&v, p)).collect();
                scores.sort_by(|a, b| b.total_cmp(a));
                score >= THRESHOLD && !rej.iter().any(|r| relay_core::text::same_name(r, &name)) && scores.get(1).is_none_or(|next| score - next >= voice::MARGIN)
            }
        }
    }

    /// Resampling any audio gives finite samples and about the right length, whatever the rates; features of any finite audio are finite.
    fn resampling_and_features_are_finite_for_any_audio(samples: Vec<i16>, from: u16, to: u16) -> bool {
        let x: Vec<f32> = samples.iter().map(|s| f32::from(*s) / 32768.0).collect();
        let (from, to) = (u32::from(from % 48_000) + 8_000, u32::from(to % 48_000) + 8_000);
        let y = voice::resample(&x, from, to);
        let want = x.len() as f64 * f64::from(to) / f64::from(from);
        let (f, frames) = voice::features(&y);
        (y.len() as f64 - want).abs() <= 1.0 && y.iter().all(|v| v.is_finite()) && f.len() == frames * 80 && f.iter().all(|v| v.is_finite())
    }

    /// What the tape gives back for a span is never more than the span, whatever was pushed and in whatever order.
    fn the_tape_never_gives_back_more_than_was_asked(chunks: Vec<(u8, u8)>, from: u8, len: u8) -> bool {
        let mut t = relay_module_talkback::heard::Tape::default();
        for (at, n) in chunks.iter().take(60) {
            t.push(f64::from(*at) / 4.0, &vec![100_i16; usize::from(*n) * 24]);
        }
        let (from, to) = (f64::from(from) / 4.0, f64::from(from) / 4.0 + f64::from(len) / 4.0);
        let got = t.between(from, to).len() as f64;
        got <= (to - from) * 16_000.0 + 40.0
    }
}

quickcheck! {
    /// Whatever a client writes in `X-Forwarded-For`, the address a proxy on this computer adds after it is the one counted (#880).
    fn what_a_client_wrote_before_the_proxys_address_never_counts(written: String, proxy_saw: std::net::IpAddr) -> bool {
        let written: String = written.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').collect();
        let mut headers = axum::http::HeaderMap::new();
        let Ok(value) = axum::http::HeaderValue::from_str(&format!("{written}, {proxy_saw}")) else { return false };
        headers.insert("x-forwarded-for", value);
        relay_core::access::client_ip(std::net::IpAddr::from([127, 0, 0, 1]), &headers) == proxy_saw
    }
}
quickcheck! {
    /// Whatever panels send (#827): a press's chunks are taken in order only, never past the longest talk, never more
    /// presses at once than allowed, and a press id that was used does not start again.
    fn presses_stay_bounded(ops: Vec<(u8, u8, u8, u16, bool)>, max: u8) -> bool {
        let max = usize::from(max % 3);
        let now = std::time::Instant::now();
        let mut p = Presses::default();
        let mut open: std::collections::HashMap<String, (String, u64, usize)> = std::collections::HashMap::new();
        let mut used: std::collections::HashSet<String> = std::collections::HashSet::new();
        ops.into_iter().all(|(panel, id, seq, len, end)| {
            let (panel, id) = (format!("p{}", panel % 3), format!("i{}", id % 8));
            let (seq, len) = (u64::from(seq % 4), usize::from(len));
            let ours = open.get(&panel).is_some_and(|o| o.0 == id);
            let taken = p.chunk(&panel, &id, seq, len, max, now);
            let ok = match taken {
                Ok(false) => ours && open.get_mut(&panel).is_some_and(|o| {
                    let right = seq == o.1;
                    o.1 += 1;
                    o.2 += len;
                    right && o.2 <= TALK_MAX_S * 48_000
                }),
                Ok(true) => {
                    let fresh = !ours && seq == 0 && used.insert(id.clone());
                    open.insert(panel.clone(), (id.clone(), 1, len));
                    fresh && open.len() <= max
                }
                Err(_) => true,
            };
            if end && p.end(&panel, &id) {
                open.remove(&panel);
            }
            ok && p.idle(&panel, &id, now + IDLE).unwrap_or(true)
        })
    }
}
