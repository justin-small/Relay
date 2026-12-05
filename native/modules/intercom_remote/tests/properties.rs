//! What holds for any input: the saved feeds, the sign-in limit and the session descriptions a phone sends.

use std::collections::HashSet;
use std::time::Duration;

use quickcheck::quickcheck;
use relay_module_intercom_remote::feeds::{clean_list, Feed, GAIN_MAX, GAIN_MIN, LANES, MAX_FEEDS};
use relay_module_intercom_remote::remote::{sdp, MAX_SDP};
use relay_module_intercom_remote::routes::{Limiter, SIGN_INS_PER_WINDOW, SIGN_IN_WINDOW};
use serde_json::{json, Value};
use tokio::time::Instant;

quickcheck! {
    /// Whatever is saved comes out in range, one per channel and lane, and cleaning it again changes nothing.
    fn feeds_come_out_clean(items: Vec<(i64, i8, i32)>, junk: String) -> bool {
        let mut raw: Vec<Value> = items.iter().map(|(c, l, g)| json!({"channel": c, "lane": l, "gain_db": f64::from(*g) / 7.0})).collect();
        raw.push(json!(junk));
        raw.push(json!({"channel": junk, "lane": junk}));
        let out = clean_list(&Value::Array(raw));
        let pairs: HashSet<(i64, i64)> = out.iter().map(|f| (f.channel, f.lane)).collect();
        out.len() <= MAX_FEEDS
            && pairs.len() == out.len()
            && out.iter().all(|f| f.channel >= 1 && (1..=LANES).contains(&f.lane) && (GAIN_MIN..=GAIN_MAX).contains(&f.gain_db))
            && clean_list(&Value::Array(out.iter().map(Feed::json).collect())) == out
    }

    fn a_description_is_an_offer_or_an_answer_of_a_sane_size(kind: String, text: String) -> bool {
        let ok = (kind == "offer" || kind == "answer") && !text.is_empty() && text.chars().count() <= MAX_SDP;
        sdp(&json!({"type": kind, "sdp": text})).is_some() == ok
    }

    /// No address ever gets more than five tries inside one window, however they are spread.
    fn never_more_than_five_tries_in_a_window(gaps: Vec<u16>) -> bool {
        let mut limiter = Limiter::default();
        let mut now = Instant::now();
        let mut let_in: Vec<Instant> = Vec::new();
        for gap in gaps {
            now += Duration::from_secs(u64::from(gap % 400));
            if !limiter.slow("a", now) {
                let_in.push(now);
            }
        }
        let_in.windows(SIGN_INS_PER_WINDOW + 1).all(|w| w[SIGN_INS_PER_WINDOW].duration_since(w[0]) > SIGN_IN_WINDOW)
    }
}
