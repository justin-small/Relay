#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! `tests/test_youtube_schedule.py` against a fake YouTube on real sockets and a fake Planning Center offered by name (`plan.api`): creating and binding
//! broadcasts once, taking one made in Studio, sending links once and on Send, refusals, and the routes and their permissions.

mod fake;

use axum::http::StatusCode;
use relay_core::SettingsStore;
use fake::{account, google, lock, now, rig, until, Google, Rig, API, CLOUD_SCOPE};
use relay_module_youtube::schedule::{local, Problem, NO_PC};
use relay_module_youtube::service::READ_SCOPE;
use serde_json::{json, Value};

const UPCOMING: &str = "/liveBroadcasts?part=id,snippet,status,contentDetails&broadcastStatus=upcoming";

fn upcoming_url() -> String {
    format!("{API}{UPCOMING}")
}

/// An upcoming broadcast as YouTube lists it.
fn item(id: &str, title: &str, start: f64) -> Value {
    json!({"id": id, "snippet": {"title": title, "scheduledStartTime": relay_core::timewin::iso(start as i64)}, "status": {"privacyStatus": "public"}, "contentDetails": {}})
}

fn link(over: Value) -> Value {
    let mut base = json!({"id": "l1", "channel_id": "25769", "channel": "Live", "episode_id": "533082", "episode": "Sunday Morning", "slot": 1_794_754_800.0, "match": "date", "video": "", "auto": true});
    for (k, v) in over.as_object().unwrap() {
        base[k] = v.clone();
    }
    base
}

async fn scheduled() -> (Rig, Google) {
    let g = google().await;
    let r = rig(&g).await;
    r.store.replace("timezone", &json!("America/New_York")).unwrap();
    r.connect(CLOUD_SCOPE);
    (r, g)
}

fn posts(g: &Google) -> Vec<fake::Seen> {
    g.seen().into_iter().filter(|s| s.method == "POST").collect()
}

#[tokio::test]
async fn nothing_set_up_spends_no_quota_but_check_now_lists() {
    let (r, g) = scheduled().await;
    r.planner().run(true, false).await;
    assert!(g.seen().is_empty(), "not asked");
    g.script("GET", &upcoming_url(), vec![(200, json!({"items": []}))]);
    r.planner().run(true, true).await;
    assert_eq!(g.seen().iter().map(|s| s.url.split('?').next().unwrap().to_owned()).collect::<Vec<_>>(), [format!("{API}/liveBroadcasts")], "Check now lists anyway");
}

#[tokio::test]
async fn it_creates_each_services_broadcast_once_bound_to_the_stream_key() {
    let (r, g) = scheduled().await;
    let soon = now() + 3.0 * 86400.0;
    let (date, minute) = local(soon, "America/New_York");
    let plan_at = (now() + 5.0 * 86400.0 + 600.0).floor();
    r.save(json!({"schedule": {"on": true, "privacy": "unlisted", "stream_id": "key1", "days_from": "sunday",
        "rules": [{"id": "r1", "day": date.weekday(), "time": format!("{:02}:{:02}", minute / 60, minute % 60), "name": "Prayer"}], "plan_types": ["671659"]}}));
    lock(&r.plan.plans).insert("671659".into(), vec![
        json!({"id": "77", "title": "Advent 1", "series_title": "", "sort_date": plan_at, "times": []}),
        json!({"id": "78", "title": "Far", "series_title": "", "sort_date": now() + 86400.0 * 30.0, "times": []}),
    ]);
    g.script("GET", &upcoming_url(), vec![(200, json!({"items": [item("already001", "Made in Studio", now() + 86400.0 * 5.0)]}))]);
    g.script("POST", &format!("{API}/liveBroadcasts?part=id,snippet,status,contentDetails"), vec![(200, json!({"id": "made0000001"}))]);
    g.script("POST", &format!("{API}/liveBroadcasts/bind"), vec![(200, json!({}))]);
    r.planner().run(true, false).await;

    let made = posts(&g);
    assert_eq!(made.iter().map(|p| p.url.split('?').next().unwrap().trim_start_matches(API).to_owned()).collect::<Vec<_>>(), ["/liveBroadcasts", "/liveBroadcasts/bind"], "one insert and one bind");
    let body = &made[0].json;
    assert_eq!(body["status"], json!({"privacyStatus": "unlisted", "selfDeclaredMadeForKids": false}), "privacy");
    assert_eq!((&body["contentDetails"]["enableAutoStart"], &body["contentDetails"]["enableAutoStop"]), (&json!(true), &json!(true)), "starts and stops with the encoder");
    assert!(body["snippet"]["title"].as_str().unwrap().starts_with("Prayer · "), "titled from the rule: {}", body["snippet"]["title"]);
    assert!(body["snippet"]["scheduledStartTime"].as_str().unwrap().ends_with('Z'));
    assert!(made[1].url.contains("id=made0000001&streamId=key1"), "bound to the stream key: {}", made[1].url);
    assert_eq!(made[0].bearer, "yt-access");

    let created = r.planner().stored().created;
    assert_eq!(created["plan:77"], json!({"id": "already001", "at": plan_at, "made": false}), "the plan took the broadcast already made in Studio");
    let mut kinds: Vec<&str> = created.iter().filter(|(_, v)| v["made"] == json!(true)).map(|(k, _)| k.split(':').next().unwrap()).collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["rule"], "the rule's was made by Relay");
    assert!(!created.contains_key("plan:78"), "the far plan is not made yet");

    g.clear_seen();
    g.script("GET", &upcoming_url(), vec![(200, json!({"items": [item("already001", "Made in Studio", now() + 86400.0 * 5.0), item("made0000001", "Prayer", soon)]}))]);
    r.planner().run(true, false).await;
    assert!(posts(&g).is_empty(), "the second run creates nothing");
    let snap = r.planner().snapshot();
    let mut relay: Vec<bool> = snap["upcoming"].as_array().unwrap().iter().map(|b| b["relay"].as_bool().unwrap()).collect();
    relay.sort_unstable();
    assert_eq!(relay, [false, true], "upcoming marks Relay's");
    assert_eq!(snap["made"], json!([]), "and what the last run made is empty now");
}

#[tokio::test]
async fn a_read_only_sign_in_says_so_and_creates_nothing() {
    let (r, g) = scheduled().await;
    r.save(json!({"account": account(READ_SCOPE, "cloud"), "schedule": {"on": true, "days_from": "sunday", "rules": [{"id": "r1", "day": 0, "time": "10:00", "name": "Sun"}]}}));
    g.script("GET", &upcoming_url(), vec![(200, json!({"items": []}))]);
    r.planner().run(true, false).await;
    assert!(posts(&g).is_empty(), "no insert");
    assert!(r.planner().snapshot()["problem"].as_str().unwrap().contains("Connect again"), "it tells the operator to connect again");
    assert_eq!(r.planner().snapshot()["can_write"], json!(false));
}

#[tokio::test]
async fn a_link_is_sent_as_soon_as_its_broadcast_is_scheduled_and_once() {
    let (r, g) = scheduled().await;
    let sun = now() + 2.0 * 86400.0;
    r.save(json!({"links": [link(json!({"slot": sun - 7.0 * 86400.0}))]}));
    g.script("GET", &upcoming_url(), vec![(200, json!({"items": [item("sunday0001", "Sunday", sun)]})); 2]);
    r.planner().run(true, false).await;
    assert_eq!(*lock(&r.plan.writes), [("533082".to_owned(), "https://www.youtube.com/watch?v=sunday0001".to_owned())], "written");
    assert_eq!(r.planner().stored().links[0]["pushed"], json!("sunday0001"), "remembered");
    r.planner().run(true, false).await;
    assert_eq!(lock(&r.plan.writes).len(), 1, "not again");
    let out = r.planner().push("l1", true).await;
    assert_eq!((&out["ok"], lock(&r.plan.writes).len()), (&json!(true), 2), "Send writes again");
    let snap = r.planner().snapshot();
    assert_eq!((&snap["links"][0]["target"]["id"], &snap["links"][0]["error"]), (&json!("sunday0001"), &json!("")), "the page shows which broadcast it points at");
}

#[tokio::test]
async fn sending_refusals_are_fixed_sentences() {
    let (r, g) = scheduled().await;
    let sun = now() + 2.0 * 86400.0;
    r.save(json!({"links": [link(json!({"slot": sun - 7.0 * 86400.0}))]}));
    g.script("GET", &upcoming_url(), vec![(200, json!({"items": [item("sunday0001", "Sunday", sun)]})), (200, json!({"items": []}))]);
    r.planner().run(false, false).await;
    r.plan.off.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(r.planner().push("l1", true).await, json!({"ok": false, "error": NO_PC}), "Planning Center off");
    r.plan.off.store(false, std::sync::atomic::Ordering::Relaxed);
    *lock(&r.plan.fail) = Some("Planning Center accepted the token, but the person who made it does not have access to this in Services.".to_owned());
    let out = r.planner().push("l1", true).await;
    assert_eq!(out["error"], json!("Planning Center accepted the token, but the person who made it does not have access to this in Services."), "Planning Center refused: its own sentence");
    assert_eq!(r.planner().snapshot()["links"][0]["error"], out["error"], "and the page shows it on the link");
    *lock(&r.plan.fail) = None;
    r.planner().run(false, false).await; // the list is empty now
    assert_eq!(r.planner().push("l1", true).await["error"], json!("No upcoming YouTube broadcast matches this episode yet."), "no broadcast");
    assert_eq!(r.planner().push("zzz", true).await["ok"], json!(false), "an unknown link");
}

#[tokio::test]
async fn youtube_refusals_are_fixed_sentences() {
    let (r, g) = scheduled().await;
    let reply = |status: u16, reason: &str| (status, json!({"error": {"errors": [{"reason": reason}]}}));
    for (status, reason, key) in [(403, "quotaExceeded", "quota"), (403, "forbidden", "permission"), (403, "liveStreamingNotEnabled", "not_enabled"), (500, "backendError", "other")] {
        g.script("GET", &upcoming_url(), vec![reply(status, reason)]);
        r.planner().run(false, true).await;
        assert_eq!(r.planner().snapshot()["problem"], json!(Problem::key(key).words()), "{reason}");
        r.service().set_quota_until(0.0);
    }
    g.script("GET", &upcoming_url(), vec![(401, json!({}))]);
    r.planner().run(false, true).await;
    assert_eq!(r.planner().snapshot()["problem"], json!("YouTube refused Relay's sign-in. Relay will try again."));
    r.planner().run(false, true).await; // nothing scripted: cannot reach
    assert_eq!(r.planner().snapshot()["problem"], json!(Problem::Unreachable.words()));
    r.service().set_quota_until(now() + 3600.0);
    let n = g.seen().len();
    r.planner().run(false, true).await;
    assert_eq!(g.seen().len(), n, "no asking while the quota is used up");
}

#[tokio::test]
async fn the_schedule_routes_and_their_permissions() {
    let (r, g) = scheduled().await;
    let a = "/api/admin/youtube";
    r.as_role("viewer");
    assert_eq!(r.get(&format!("{a}/schedule")).await.0, StatusCode::OK, "a viewer reads the schedule");
    assert_eq!(r.put(&format!("{a}/schedule"), json!({"on": true})).await.0, StatusCode::FORBIDDEN, "a viewer cannot change it");
    r.as_role("admin");
    let (s, d, _) = r.put(&format!("{a}/schedule"), json!({"days_ahead": 3, "privacy": "private", "junk": 1})).await;
    assert_eq!((s, &d["schedule"]["days_ahead"], &d["schedule"]["privacy"]), (StatusCode::OK, &json!(3), &json!("private")), "the owner saves");
    assert!(d["schedule"].get("junk").is_none(), "and only what the schedule has");
    let (_, d, _) = r.put(&format!("{a}/schedule"), json!({"days_from": "monday", "rules": [{"id": "s1", "day": 0, "time": "09:00", "name": "Sun"}]})).await;
    assert_eq!(d["schedule"]["rules"][0]["day"], json!(0), "a day the page sends counts from Sunday, whatever days_from it claims");
    assert_eq!(r.planner().stored().schedule["rules"][0]["day"], json!(0), "and it is stored that way");
    r.put(&format!("{a}/schedule"), json!({"on": true})).await;
    r.put(&format!("{a}/schedule"), json!({"on": false})).await;
    let said: Vec<String> = r.notes().into_iter().filter(|n| n.0 == "youtube.schedule").map(|n| n.1).collect();
    assert_eq!(said, ["Changed the YouTube stream schedule", "Changed the YouTube stream schedule", "Turned scheduled YouTube streams on", "Turned scheduled YouTube streams off"], "the audit log says what changed");

    g.script("GET", &format!("{API}/liveStreams"), vec![(200, json!({"items": [{"id": "key1", "snippet": {"title": "SERVICE"}, "cdn": {"ingestionInfo": {"streamName": "SECRET-KEY"}}, "status": {"streamStatus": "ready"}}]}))]);
    let (s, d, text) = r.get(&format!("{a}/streams")).await;
    assert_eq!((s, &d["streams"][0]["title"], &d["streams"][0]["id"]), (StatusCode::OK, &json!("SERVICE"), &json!("key1")), "stream keys");
    assert!(!text.contains("SECRET-KEY") && !g.seen().last().unwrap().url.contains("cdn"), "never the part that holds the key");
    assert_eq!(r.get(&format!("{a}/schedule")).await.1["streams"][0]["id"], json!("key1"), "the page keeps what it was shown");
    r.as_role("operator");
    assert_eq!(r.get(&format!("{a}/streams")).await.0, StatusCode::FORBIDDEN, "an operator cannot list them");
    r.as_role("admin");
    g.script("GET", &format!("{API}/liveStreams"), vec![(403, json!({"error": {"errors": [{"reason": "insufficientPermissions"}]}}))]);
    let (s, d, _) = r.get(&format!("{a}/streams")).await;
    assert_eq!((s, &d["error"]), (StatusCode::BAD_REQUEST, &json!(Problem::key("permission").words())), "a YouTube refusal is a fixed sentence");
}

#[tokio::test]
async fn the_publishing_routes_ask_planning_center_by_name() {
    let (r, _g) = scheduled().await;
    let a = "/api/admin/youtube";
    let (s, d, _) = r.get(&format!("{a}/publishing")).await;
    assert_eq!((s, &d["channels"][0]["name"], d["service_types"].as_array().map(Vec::len)), (StatusCode::OK, &json!("Live"), Some(0)), "channels, and no service types until Planning Center follows some");
    r.store.replace("planning_center", &json!({"service_types": ["671659"]})).unwrap();
    let ids: Vec<Value> = r.get(&format!("{a}/publishing")).await.1["service_types"].as_array().unwrap().iter().map(|t| t["id"].clone()).collect();
    assert_eq!(ids, [json!("671659")], "only followed service types");
    assert_eq!(r.get(&format!("{a}/publishing/25769/episodes")).await.1["episodes"][0]["id"], json!("533082"), "episodes");
    assert_eq!(*lock(&r.plan.asked), ["25769"]);
    assert_eq!(r.get(&format!("{a}/publishing/2x/episodes")).await.0, StatusCode::NOT_FOUND, "a channel id that is not one");
    assert_eq!(lock(&r.plan.asked).len(), 1, "never asked");
    r.plan.no_types.store(true, std::sync::atomic::Ordering::Relaxed);
    let (s, d, _) = r.get(&format!("{a}/publishing")).await;
    assert_eq!((s, &d["error"]), (StatusCode::BAD_GATEWAY, &json!("Planning Center did not answer.")), "never an empty list for one that was not read");
    r.plan.off.store(true, std::sync::atomic::Ordering::Relaxed);
    let (s, d, _) = r.get(&format!("{a}/publishing")).await;
    assert_eq!((s, &d["error"]), (StatusCode::CONFLICT, &json!(NO_PC)), "Planning Center off");
    assert_eq!(r.get(&format!("{a}/publishing/25769/episodes")).await.0, StatusCode::CONFLICT);
    r.host.withdraw_all("planning_center");
    assert_eq!(r.get(&format!("{a}/publishing")).await.0, StatusCode::CONFLICT, "and when Planning Center is switched off, the name is gone");
    assert_eq!(r.planner().snapshot()["pc"], json!(false));
}

#[tokio::test]
async fn the_links_routes_keep_what_was_sent_and_the_send_button_is_the_operators() {
    let (r, g) = scheduled().await;
    let a = "/api/admin/youtube";
    let sun = now() + 2.0 * 86400.0;
    r.save(json!({"links": [link(json!({"slot": sun - 7.0 * 86400.0, "pushed": "sunday0001", "pushed_at": 5.0}))]}));
    let saved = r.planner().stored().links;
    let mut forged = saved[0].clone();
    forged["pushed"] = json!("forged0001");
    let (s, d, _) = r.put(&format!("{a}/links"), json!({"links": [forged, link(json!({"id": "new1", "episode_id": "607878"}))]})).await;
    assert_eq!(s, StatusCode::OK);
    let after: Vec<(&str, &str)> = d["links"].as_array().unwrap().iter().map(|l| (l["id"].as_str().unwrap(), l["pushed"].as_str().unwrap())).collect();
    assert_eq!(after, [("l1", "sunday0001"), ("new1", "")], "an unchanged link keeps what was sent, not what the browser said; a new one has sent nothing");
    let mut changed = d["links"][0].clone();
    changed["match"] = json!("next");
    let (_, d, _) = r.put(&format!("{a}/links"), json!({"links": [changed]})).await;
    assert_eq!(d["links"][0]["pushed"], json!(""), "changing which broadcast forgets the last send");
    let note = r.notes().into_iter().rfind(|n| n.0 == "youtube.links").unwrap();
    assert_eq!(note.3, Some(json!({"episodes": ["Sunday Morning"]})));

    g.script("GET", &upcoming_url(), vec![(200, json!({"items": [item("sunday0002", "Sunday", now() + 86400.0)]}))]);
    r.planner().run(false, true).await;
    r.as_role("viewer");
    assert_eq!(r.post(&format!("{a}/links/l1/send"), json!({})).await.0, StatusCode::FORBIDDEN, "a viewer cannot send");
    r.as_role("operator");
    let (s, d, _) = r.post(&format!("{a}/links/l1/send"), json!({})).await;
    assert_eq!((s, &d["sent"]["video"]), (StatusCode::OK, &json!("sunday0002")), "an operator sends");
    assert_eq!(lock(&r.plan.writes).last().unwrap().1, "https://www.youtube.com/watch?v=sunday0002");
    let sent = r.notes().into_iter().find(|n| n.0 == "youtube.send").unwrap();
    assert_eq!((sent.2.as_str(), &sent.3), ("Sunday Morning", &Some(json!({"video": "sunday0002"}))), "the audit log says which episode got which video");
    assert_eq!(r.post(&format!("{a}/links/BAD!/send"), json!({})).await.0, StatusCode::NOT_FOUND, "a bad link id");
    assert_eq!(r.put(&format!("{a}/links"), json!({"links": []})).await.0, StatusCode::FORBIDDEN, "an operator cannot change links");
    r.as_role("admin");
    *lock(&r.plan.fail) = Some("Planning Center refused the request (HTTP 422).".to_owned());
    let (s, d, _) = r.post(&format!("{a}/links/l1/send"), json!({})).await;
    assert_eq!((s, &d["error"]), (StatusCode::CONFLICT, &json!("Planning Center refused the request (HTTP 422).")), "a refusal is the sentence, and a 409");
}

#[tokio::test]
async fn the_planner_runs_in_the_background_only_while_the_module_is_on() {
    let (r, g) = scheduled().await;
    r.save(json!({"links": [link(json!({"slot": now() - 86400.0}))]}));
    g.script("GET", &upcoming_url(), vec![(200, json!({"items": []})); 3]);
    g.script("GET", &format!("{API}/liveBroadcasts?part=id,snippet,status&broadcastStatus=active"), vec![(200, json!({"items": []})); 3]);
    r.start().await;
    assert!(until(3.0, || g.seen().iter().any(|s| s.url.contains("broadcastStatus=upcoming"))).await, "a link set up: it looks at the upcoming broadcasts");
    r.stop().await;
    let after = g.seen().len();
    // allow-sleep: shows that nothing more is sent once the module is off
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(g.seen().len(), after, "off: it asks YouTube nothing");
    assert_eq!(r.planner().snapshot()["upcoming"], json!([]), "and nothing is remembered");
}

/// A rule for a service `minutes` from now (local time, so it is the same weekday whenever the test runs).
fn rule_in(id: &str, minutes: f64) -> Value {
    let (date, minute) = local(now() + minutes * 60.0, "America/New_York");
    json!({"id": id, "day": date.weekday(), "time": format!("{:02}:{:02}", minute / 60, minute % 60), "name": id})
}

#[tokio::test]
async fn a_service_too_soon_is_left_and_a_broadcast_near_one_is_its_own() {
    let (r, g) = scheduled().await;
    r.save(json!({"schedule": {"on": true, "days_from": "sunday", "days_ahead": 1, "rules": [rule_in("soon", 10.0), rule_in("later", 20.0)]}}));
    g.script("GET", &upcoming_url(), vec![(200, json!({"items": []}))]);
    g.script("POST", &format!("{API}/liveBroadcasts?part=id,snippet,status,contentDetails"), vec![(200, json!({"id": "made0000001"})), (200, json!({"id": "made0000002"}))]);
    r.planner().run(false, false).await;
    let titles: Vec<String> = posts(&g).iter().map(|p| p.json["snippet"]["title"].as_str().unwrap_or("").to_owned()).collect();
    assert_eq!(titles.len(), 1, "a service starting in 10 minutes is too soon to make a broadcast for: {titles:?}");
    assert!(titles[0].starts_with("later · "), "the one in 20 minutes is made: {titles:?}");
    assert!(r.planner().stored().created.keys().all(|k| k.starts_with("rule:later:")), "and only it is remembered");

    // A broadcast already scheduled within 45 minutes of a service is that service's: 30 minutes is, an hour is not.
    for (id, apart_minutes, made) in [("near", 30.0, false), ("far", 70.0, true)] {
        let (r, g) = scheduled().await;
        r.save(json!({"schedule": {"on": true, "days_from": "sunday", "days_ahead": 1, "rules": [rule_in("svc", 120.0)]}}));
        let (date, minute) = local(now() + 120.0 * 60.0, "America/New_York");
        let start = (relay_core::schedules::localize(date, minute, "America/New_York") * 60) as f64;
        g.script("GET", &upcoming_url(), vec![(200, json!({"items": [item("studio0001", "Made in Studio", start + apart_minutes * 60.0)]}))]);
        g.script("POST", &format!("{API}/liveBroadcasts?part=id,snippet,status,contentDetails"), vec![(200, json!({"id": "made0000001"}))]);
        r.planner().run(false, false).await;
        assert_eq!(!posts(&g).is_empty(), made, "{id}: a broadcast {apart_minutes} minutes from the service");
        let c = r.planner().stored().created;
        assert_eq!(c.values().next().unwrap()["made"], json!(made), "{id}: made by Relay, or taken as it was");
    }
}

#[tokio::test]
async fn the_upcoming_list_drops_the_abandoned_and_reads_what_is_bound() {
    let (r, g) = scheduled().await;
    let bound = |id: &str, bound: Value| {
        let mut i = item(id, "T", now() + 3600.0);
        i["contentDetails"] = json!({ "boundStreamId": bound });
        i
    };
    g.script("GET", &upcoming_url(), vec![(200, json!({"items": [
        item("stale00001", "Abandoned", now() - 2.0 * 86400.0), item("recent0001", "Yesterday", now() - 3600.0),
        bound("bound00001", json!("key1")), bound("empty00001", json!("")), item("bad id!", "Bad", now()), item("nostart001", "No time", 0.0)]}))]);
    let got = r.planner().list_upcoming().await.unwrap();
    let ids: Vec<(&str, bool)> = got.iter().map(|b| (b.id.as_str(), b.bound)).collect();
    assert!(!ids.iter().any(|(i, _)| *i == "stale00001" || *i == "bad id!"), "an abandoned broadcast and an id that is not one are left out: {ids:?}");
    assert!(ids.contains(&("recent0001", false)) && ids.contains(&("bound00001", true)) && ids.contains(&("empty00001", false)), "{ids:?}");
    assert_eq!(r.planner().zone(), "America/New_York");
    r.store.replace("timezone", &json!("America/Chicago")).unwrap();
    assert_eq!(r.planner().zone(), "America/Chicago", "the zone is Relay's");
}

#[tokio::test]
async fn a_broadcast_being_tested_is_offered_to_a_link_like_a_live_one() {
    let (r, g) = scheduled().await;
    g.script("GET", &format!("{API}/liveBroadcasts?part=id,snippet,status&broadcastStatus=active"), vec![(200, json!({"items": [
        {"id": "testing0001", "snippet": {"title": "Test"}, "status": {"lifeCycleStatus": "testing"}},
        {"id": "created0001", "snippet": {"title": "Not yet"}, "status": {"lifeCycleStatus": "created"}}]}))]);
    r.service().check().await;
    let ids: Vec<String> = r.planner().candidates().into_iter().map(|c| c.id).collect();
    assert_eq!(ids, ["testing0001"], "one being tested counts; one only created does not");
}
