//! Properties that hold for any input: what an admin's or the browser's JSON is cleaned into, the titles YouTube accepts, and when the quota comes back.

use quickcheck::{quickcheck, TestResult};
use relay_module_youtube::schedule::{pick, rule_times, title_for, Cand, Svc};
use relay_module_youtube::service::quota_reset;
use relay_module_youtube::settings::{clean_created, clean_links, clean_schedule, clean_settings, is_rid, is_vid, new_id, public};
use serde_json::{json, Value};

const TZ: &str = "America/New_York";

fn schedule_of(days: i64, stream: String, title: String, privacy: String, rules: Vec<(i64, String, String)>, types: Vec<String>, from: bool) -> Value {
    json!({"on": days % 2 == 0, "privacy": privacy, "stream_id": stream, "title": title, "days_ahead": days,
           "plan_types": types, "days_from": if from { "sunday" } else { "monday" },
           "rules": rules.into_iter().map(|(d, t, n)| json!({"day": d, "time": t, "name": n})).collect::<Vec<_>>()})
}

quickcheck! {
    /// Cleaning what was already cleaned changes nothing: no rule is renumbered twice, no id is made twice.
    fn cleaning_settings_twice_is_cleaning_once(head: (i64, String, String, String), rules: Vec<(i64, String, String)>, types: Vec<String>, from: bool, live: i64) -> bool {
        let (days, stream, title, privacy) = head;
        let raw = json!({"live_s": live, "idle_s": live.to_string(), "client_id": title.clone(), "schedule": schedule_of(days, stream, title, privacy, rules, types, from)});
        let once = clean_settings(&raw);
        clean_settings(&once) == once
    }

    /// A cleaned schedule only holds what the rest of the module relies on.
    fn a_cleaned_schedule_is_in_range(days: i64, stream: String, title: String, privacy: String, rules: Vec<(i64, String, String)>, types: Vec<String>, from: bool) -> bool {
        let s = clean_schedule(&schedule_of(days, stream, title, privacy, rules, types, from));
        let rules_ok = s["rules"].as_array().unwrap().iter().all(|r| {
            (0..=6).contains(&r["day"].as_i64().unwrap()) && relay_core::timewin::is_clock(r["time"].as_str().unwrap()) && is_rid(r["id"].as_str().unwrap()) && r["name"].as_str().unwrap().chars().count() <= 80
        });
        (1..=14).contains(&s["days_ahead"].as_i64().unwrap())
            && ["public", "unlisted", "private"].contains(&s["privacy"].as_str().unwrap())
            && s["title"].as_str().unwrap().chars().count() <= 100
            && s["rules"].as_array().unwrap().len() <= 20
            && s["plan_types"].as_array().unwrap().len() <= 10
            && rules_ok
    }

    /// Links that survive cleaning have ids that go into a path and a video that goes into an address.
    fn cleaned_links_are_safe_to_put_in_an_address(ids: Vec<(String, String, String, String)>) -> bool {
        let raw: Vec<Value> = ids.into_iter().map(|(c, e, v, p)| json!({"channel_id": c, "episode_id": e, "video": v, "pushed": p, "id": e})).collect();
        let out = clean_links(&Value::Array(raw));
        out.as_array().unwrap().iter().all(|l| {
            l["channel_id"].as_str().unwrap().bytes().all(|b| b.is_ascii_digit()) && l["episode_id"].as_str().unwrap().bytes().all(|b| b.is_ascii_digit())
                && (l["video"] == json!("") || is_vid(l["video"].as_str().unwrap())) && (l["pushed"] == json!("") || is_vid(l["pushed"].as_str().unwrap())) && is_rid(l["id"].as_str().unwrap())
        })
    }

    fn what_was_created_has_keys_and_ids_that_are_safe(rows: Vec<(String, String)>) -> bool {
        let raw: serde_json::Map<String, Value> = rows.into_iter().map(|(k, v)| (k, json!({"id": v, "at": 1.0}))).collect();
        clean_created(&Value::Object(raw)).as_object().unwrap().values().all(|v| is_vid(v["id"].as_str().unwrap()))
    }

    /// Whatever is saved, the page reads only whether a secret is set, never the secret or the tokens.
    fn the_public_settings_never_hold_the_secret_or_the_account(secret: String, account: String) -> bool {
        let p = public(&clean_settings(&json!({"client_secret": secret, "account": account})));
        p.get("client_secret").is_none() && p.get("account").is_none() && p["client_secret_set"] == json!(!secret.trim().is_empty())
    }

    /// YouTube refuses a title over 100 characters, whatever the template and the names.
    fn a_title_is_never_over_100_characters(template: String, name: String, plan_title: String, start: i32) -> bool {
        let svc = Svc { key: "k".into(), name, start: f64::from(start), title: plan_title };
        title_for(&template, &svc, TZ).chars().count() <= 100
    }

    /// The quota comes back soon after midnight Pacific: after now, and within a day and a few minutes.
    fn the_quota_resets_within_a_day(secs: u32) -> bool {
        let now = f64::from(secs);
        let at = quota_reset(now);
        at > now && at <= now + 86400.0 + 300.0
    }

    fn rule_times_stay_inside_the_days_ahead(day: u8, mins: u16, days: u8, secs: u32) -> TestResult {
        let (day, days) = (i64::from(day % 7), i64::from(days % 14) + 1);
        let time = format!("{:02}:{:02}", (mins / 60) % 24, mins % 60);
        let now = f64::from(secs);
        let got = rule_times(&[json!({"id": "r1", "name": "S", "day": day, "time": time})], now, days, TZ);
        TestResult::from_bool(got.iter().all(|s| s.start > now && s.start <= now + (days * 86400) as f64) && got.len() <= (days / 7 + 1) as usize)
    }

    fn a_pick_is_always_one_of_the_candidates_or_the_manual_video(slot: u32, starts: Vec<u32>, mode: u8, now: u32) -> bool {
        let cands: Vec<Cand> = starts.iter().enumerate().map(|(i, s)| Cand { id: format!("video{i:04}"), title: String::new(), start: Some(f64::from(*s)), privacy: String::new(), bound: true, live: false }).collect();
        let kind = ["date", "next", "manual"][usize::from(mode % 3)];
        let link = json!({"match": kind, "slot": f64::from(slot), "video": "manual0001"});
        match pick(&link, &cands, TZ, f64::from(now)) {
            None => true,
            Some(b) => b.id == "manual0001" || cands.iter().any(|c| c.id == b.id),
        }
    }

    fn a_new_id_is_a_valid_rule_id(_n: u8) -> bool {
        is_rid(&new_id())
    }
}
