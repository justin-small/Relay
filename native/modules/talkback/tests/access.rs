//! Who may read (#97): the PIN's rules and hash, the tokens and their cookie, and the limit on wrong tries. The routes and the stream are in `talkback.rs`.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use axum::http::{header, HeaderMap, HeaderValue};
use quickcheck::quickcheck;
use relay_module_talkback::access::{
    hash_pin, is_hash, token_id, tokens_in, valid_pin, verify_pin, Access, ALL_ADDRESSES, COOKIE, MAX_TOKENS, PER_ADDRESS, TOKEN_LIFE, WINDOW,
};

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
fn a_token_lasts_its_time_and_is_dropped_with_everyone() {
    let access = Access::default();
    let now = Instant::now();
    let token = access.issue(access.generation(), now).expect("a token");
    let id = token_id(&token).expect("its shape");
    assert!(access.good(&id, now + TOKEN_LIFE.saturating_sub(Duration::from_secs(1))));
    assert!(!access.good(&id, now + TOKEN_LIFE), "it runs out");
    let mine = format!("{COOKIE}={token}");
    assert_eq!(access.reader(&cookies(&["relay_talkback=junk", &format!("a=b; {mine}")]), now), Some(id), "found among other cookies");
    assert_eq!(access.reader(&cookies(&[&format!("x{mine}")]), now), None, "under its own name only");

    let before = access.generation();
    let mut watch = access.watch();
    assert!(!watch.has_changed().expect("open"));
    access.revoke_all();
    assert!(watch.has_changed().expect("open"), "an open stream is told");
    watch.mark_unchanged();
    assert!(!access.good(&id, now));
    assert!(access.issue(before, now).is_none(), "a PIN checked before the change gives nothing after it");
    assert!(access.issue(access.generation(), now).is_some());
}

#[test]
fn only_so_many_tokens_are_held_and_the_oldest_goes_first() {
    let access = Access::default();
    let now = Instant::now();
    let ids: Vec<_> = (0..=MAX_TOKENS as u64).map(|i| token_id(&access.issue(0, now + Duration::from_millis(i)).expect("a token")).expect("its shape")).collect();
    let later = now + Duration::from_secs(1);
    assert!(!access.good(&ids[0], later), "the first made room");
    assert!(ids[1..].iter().all(|id| access.good(id, later)));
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
