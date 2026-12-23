//! Who may read (#97, #843): the PIN's rules and hash, each lane's PIN, the tokens and their cookie, the limit on wrong tries, and who gets which lane. The
//! routes and the streams are in `talkback.rs` and `members.rs`.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::time::{Duration, Instant};

use axum::http::{header, HeaderMap, HeaderValue};
use quickcheck::quickcheck;
use relay_module_talkback::access::{
    hash_pin, is_hash, lanes_for, lanes_opened, token_id, tokens_in, valid_pin, verify_pin, Access, TokenId, ALL_ADDRESSES, COOKIE, MAX_TOKENS, PER_ADDRESS,
    TOKEN_LIFE, WINDOW,
};
use relay_module_talkback::settings;
use serde_json::json;

fn ip(n: u8) -> IpAddr {
    IpAddr::from([10, 0, 0, n])
}

fn cookies(values: &[&str]) -> HeaderMap {
    let mut h = HeaderMap::new();
    for v in values {
        if let Ok(v) = HeaderValue::from_bytes(v.as_bytes()) {
            h.append(header::COOKIE, v);
        }
    }
    h
}

fn set(lanes: &[&str]) -> BTreeSet<String> {
    lanes.iter().map(|l| (*l).to_owned()).collect()
}

fn issue(access: &Access, now: Instant, lanes: &[&str], had: Option<TokenId>) -> (String, TokenId) {
    let token = access.issue(access.generation(), now, set(lanes), had).expect("a token");
    let id = token_id(&token).expect("its shape");
    (token, id)
}

#[test]
fn a_pin_is_six_to_twelve_digits_and_is_kept_as_a_salted_hash() {
    for (pin, ok) in [("123456", true), ("123456789012", true), ("12345", false), ("1234567890123", false), ("12345 ", false), ("-12345", false), ("", false)] {
        assert_eq!(valid_pin(pin), ok, "{pin:?}");
    }
    let (a, b) = (hash_pin("246810").expect("a hash"), hash_pin("246810").expect("a hash"));
    assert!(is_hash(&a) && a != b, "salted");
    assert!(verify_pin("246810", Some(&a)) && verify_pin("246810", Some(&b)));
    assert!(!verify_pin("246811", Some(&a)) && !verify_pin("246810", None) && !verify_pin("246810", Some("246810")));
    assert!(!is_hash("246810") && !is_hash("$argon2id$") && !is_hash(&format!("{a}{}", "A".repeat(200))));
}

#[test]
fn a_pin_opens_the_lanes_it_is_the_pin_of_and_no_others() {
    let (shared, own) = (hash_pin("111111").expect("a hash"), hash_pin("222222").expect("a hash"));
    let pins: BTreeMap<String, String> = [("a", &shared), ("b", &own), ("c", &shared)].map(|(l, h)| (l.to_owned(), h.clone())).into();
    assert_eq!(lanes_opened("111111", &pins), set(&["a", "c"]));
    assert_eq!(lanes_opened("222222", &pins), set(&["b"]));
    assert!(lanes_opened("333333", &pins).is_empty());
    assert!(lanes_opened("111111", &BTreeMap::new()).is_empty());
}

#[test]
fn a_token_opens_its_lanes_for_its_time_and_is_dropped_with_everyone() {
    let access = Access::default();
    let now = Instant::now();
    let (token, id) = issue(&access, now, &["a"], None);
    let nearly = now + TOKEN_LIFE.saturating_sub(Duration::from_secs(1));
    assert!(access.may(&id, "a", nearly) && !access.may(&id, "b", now));
    assert_eq!(access.opens(&id, nearly), set(&["a"]));
    assert!(!access.may(&id, "a", now + TOKEN_LIFE) && access.opens(&id, now + TOKEN_LIFE).is_empty(), "it runs out");
    let mine = format!("{COOKIE}={token}");
    assert_eq!(access.reader(&cookies(&["relay_talkback=junk", &format!("a=b; {mine}")]), now), Some(id), "found among other cookies");
    assert_eq!(access.reader(&cookies(&[&format!("x{mine}")]), now), None, "under its own name only");
    assert_eq!(access.reader(&cookies(&[&mine]), now + TOKEN_LIFE), None);
    assert!(access.issue(access.generation(), now, BTreeSet::new(), None).is_none(), "nothing to open is no token");

    let before = access.generation();
    let mut watch = access.watch();
    assert!(!watch.has_changed().expect("open"));
    access.revoke_all();
    assert!(watch.has_changed().expect("open"), "an open stream is told");
    watch.mark_unchanged();
    assert!(!access.may(&id, "a", now));
    assert!(access.issue(before, now, set(&["a"]), None).is_none(), "a PIN checked before the change gives nothing after it");
    assert!(access.issue(access.generation(), now, set(&["a"]), None).is_some());
}

#[test]
fn another_pin_adds_its_lanes_and_a_changed_pin_takes_one_away() {
    let access = Access::default();
    let now = Instant::now();
    let (_, first) = issue(&access, now, &["a"], None);
    let (_, both) = issue(&access, now, &["b"], Some(first));
    assert_eq!(access.opens(&both, now), set(&["a", "b"]));
    assert!(access.opens(&first, now).is_empty(), "the token it replaced is gone");
    let (_, other) = issue(&access, now, &["a"], None);

    let before = access.generation();
    access.revoke_lane("a");
    assert_ne!(access.generation(), before);
    assert_eq!(access.opens(&both, now), set(&["b"]));
    assert!(access.opens(&other, now).is_empty());

    let (_, old) = issue(&access, now, &["a"], None);
    let (_, new) = issue(&access, now + TOKEN_LIFE, &["b"], Some(old));
    assert_eq!(access.opens(&new, now + TOKEN_LIFE), set(&["b"]), "a token that has run out hands nothing on");
}

#[test]
fn signing_one_browser_out_ends_what_that_sign_in_reads_and_no_other() {
    let access = Access::default();
    let watch = access.watch_members();
    access.session_ended("shared-computer");
    assert!(watch.borrow().session_over("shared-computer") && !watch.borrow().session_over("their-phone"));
}

#[test]
fn a_member_s_stream_ends_when_they_are_signed_out_or_everyone_is_dropped() {
    let access = Access::default();
    let watch = access.watch_members();
    let (dana, sam) = (watch.borrow().mark(1), watch.borrow().mark(2));
    access.members_changed();
    assert!(watch.has_changed().expect("open") && !watch.borrow().ended(1, dana));
    access.signed_out(1);
    assert!(watch.borrow().ended(1, dana) && !watch.borrow().ended(2, sam));
    let again = watch.borrow().mark(1);
    assert!(!watch.borrow().ended(1, again), "signing in again is a new stream");
    access.revoke_all();
    assert!(watch.borrow().ended(2, sam) && watch.borrow().ended(1, again));
}

#[test]
fn only_so_many_tokens_are_held_and_the_oldest_goes_first() {
    let access = Access::default();
    let now = Instant::now();
    let ids: Vec<_> = (0..=MAX_TOKENS as u64).map(|i| issue(&access, now + Duration::from_millis(i), &["a"], None).1).collect();
    let later = now + Duration::from_secs(1);
    assert!(!access.may(&ids[0], "a", later), "the first made room");
    assert!(ids[1..].iter().all(|id| access.may(id, "a", later)));
}

#[test]
fn wrong_tries_are_counted_for_a_window_and_a_right_one_is_forgiven() {
    let access = Access::default();
    let now = Instant::now();
    for _ in 0..PER_ADDRESS * 3 {
        assert!(access.attempt(ip(1), now).is_ok());
        access.forgive(ip(1), now);
    }
    for _ in 0..PER_ADDRESS {
        assert!(access.attempt(ip(1), now).is_ok());
    }
    let later = now + Duration::from_secs(60);
    assert_eq!(access.attempt(ip(1), later), Err(WINDOW.saturating_sub(Duration::from_mins(1))), "the wait is until the oldest try leaves the window");
    assert!(access.attempt(ip(1), now + WINDOW).is_ok(), "and then it may try again");

    let access = Access::default();
    for i in 0..ALL_ADDRESSES {
        assert!(access.attempt(ip(i as u8), now).is_ok());
    }
    assert_eq!(access.attempt(ip(200), now), Err(WINDOW), "all addresses together have a limit");
}

quickcheck! {
    /// For any membership table a person gets exactly their lanes: through the saved settings, in the lanes' order, and none that is not a lane.
    fn a_person_gets_exactly_their_lanes(count: u8, table: Vec<(u8, Vec<u8>)>, who: u8) -> bool {
        let ids: Vec<String> = (0..=count % 8).map(|i| format!("lane-{i}")).collect();
        let lanes: Vec<_> = ids.iter().map(|id| json!({"id": id})).collect();
        let mut wanted: BTreeMap<String, BTreeSet<i64>> = BTreeMap::new();
        for (lane, people) in &table {
            wanted.insert(format!("lane-{}", lane % 12), people.iter().map(|p| i64::from(p % 6)).collect());
        }
        let saved = settings::clean_settings(&json!({"lanes": lanes, "members": wanted}));
        let user = i64::from(who % 6);
        let expected: Vec<String> = ids.iter().filter(|id| user > 0 && wanted.get(*id).is_some_and(|m| m.contains(&user))).cloned().collect();
        lanes_for(&settings::members(&saved), &ids, user) == expected
    }

    fn only_sixty_four_hex_digits_are_a_token(raw: String) -> bool {
        token_id(&raw).is_some() == (raw.len() == 64 && raw.chars().all(|c| "0123456789abcdef".contains(c)))
    }

    fn any_cookie_header_is_read_without_harm_and_gives_only_our_tokens(parts: Vec<(bool, String)>, seed: u8) -> bool {
        let token = format!("{seed:02x}").repeat(32);
        let header = parts.iter().map(|(ours, v)| if *ours { format!("{COOKIE}={v}") } else { v.clone() }).collect::<Vec<_>>().join(";");
        let alone = tokens_in(&cookies(&[&header])).count();
        let with: Vec<_> = tokens_in(&cookies(&[&format!("{header}; {COOKIE}={token}")])).collect();
        // a header that is not visible ASCII is not read at all
        let readable = HeaderValue::from_bytes(header.as_bytes()).is_ok_and(|v| v.to_str().is_ok());
        let found = !readable || with.contains(&token_id(&token).expect("its shape"));
        alone <= header.split(';').count() && found
    }

    fn never_more_wrong_tries_than_the_limits(tries: Vec<(u8, u8)>) -> bool {
        let access = Access::default();
        let start = Instant::now();
        let mut at = start;
        let mut let_in: Vec<(Instant, IpAddr)> = Vec::new();
        tries.iter().all(|(who, gap)| {
            at += Duration::from_secs(u64::from(*gap));
            let who = ip(who % 12);
            if access.attempt(who, at).is_ok() {
                let_in.push((at, who));
            }
            let recent = || let_in.iter().filter(|(t, _)| at.duration_since(*t) < WINDOW);
            recent().count() <= ALL_ADDRESSES && recent().filter(|(_, w)| *w == who).count() <= PER_ADDRESS
        })
    }
}
