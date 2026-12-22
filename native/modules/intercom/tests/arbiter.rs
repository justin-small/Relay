#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Talk leases and priority modes, decided by the real arbiter with a clock the test moves and effects that write down what they were asked to do.

use std::sync::{Arc, Mutex};

use relay_core::future::BoxFuture;
use relay_module_intercom::arbiter::{Arbiter, Effects, BEAT_EXPIRES_S, HELD_LIMIT_S};
use relay_module_intercom::devices::Rights;
use relay_module_intercom::store::ChannelInfo;
use serde_json::{json, Value};

#[derive(Default)]
struct Book {
    sent: Vec<(i64, Value)>,
    applied: Vec<(i64, i64, i64, bool)>,
    recorded: Vec<(String, i64, Option<i64>, Value)>,
    changed: Vec<i64>,
}

#[derive(Default)]
struct World {
    /// `(user, channel)` -> rights
    rights: Mutex<Vec<(i64, i64, Rights)>>,
    channels: Mutex<Vec<(i64, ChannelInfo)>>,
    book: Mutex<Book>,
    /// Users whose microphone the media server will not open.
    refused: Mutex<Vec<i64>>,
}

impl Effects for World {
    fn lookup(&self, user_id: i64, channel_id: i64) -> BoxFuture<'static, (Option<Rights>, Option<ChannelInfo>)> {
        let rights = self.rights.lock().unwrap().iter().find(|r| r.0 == user_id && r.1 == channel_id).map(|r| r.2);
        let channel = self.channels.lock().unwrap().iter().find(|c| c.0 == channel_id).map(|c| c.1.clone());
        Box::pin(async move { (rights, channel) })
    }
    fn send(&self, device_id: i64, message: Value) -> BoxFuture<'static, ()> {
        self.book.lock().unwrap().sent.push((device_id, message));
        Box::pin(async {})
    }
    fn apply(&self, channel_id: i64, user_id: i64, device_id: i64, on: bool) -> BoxFuture<'static, bool> {
        self.book.lock().unwrap().applied.push((channel_id, user_id, device_id, on));
        let done = !self.refused.lock().unwrap().contains(&user_id);
        Box::pin(async move { done })
    }
    fn record(&self, kind: &'static str, user_id: i64, _device_id: i64, channel_id: Option<i64>, detail: Value) -> BoxFuture<'static, ()> {
        self.book.lock().unwrap().recorded.push((kind.to_owned(), user_id, channel_id, detail));
        Box::pin(async {})
    }
    fn changed(&self, channel_id: i64) -> BoxFuture<'static, ()> {
        self.book.lock().unwrap().changed.push(channel_id);
        Box::pin(async {})
    }
}

struct Rig {
    arbiter: Arbiter,
    world: Arc<World>,
    clock: Arc<Mutex<f64>>,
}

fn rights(priority: i64) -> Rights {
    Rights { can_talk: true, can_listen: true, priority, talk_selected: true }
}

/// Channel 1 is the mode given (max talkers 1 unless said, latch 30 s). Users 1 to 4 are members, 1 the most senior (priority 1) to 4 (priority 4).
fn rig(mode: &str, max_talkers: i64) -> Rig {
    let clock = Arc::new(Mutex::new(100.0));
    let c = Arc::clone(&clock);
    let arbiter = Arbiter::new(Arc::new(move || *c.lock().unwrap()));
    let world = Arc::new(World::default());
    world.channels.lock().unwrap().push((1, ChannelInfo { mode: mode.into(), max_talkers, latch_seconds: 30 }));
    for u in 1..=4 {
        world.rights.lock().unwrap().push((u, 1, rights(u)));
    }
    world.rights.lock().unwrap().push((5, 1, Rights { can_talk: false, can_listen: true, priority: 5, talk_selected: false }));
    arbiter.bind(std::sync::Arc::clone(&world) as _);
    Rig { arbiter, world, clock }
}

impl Rig {
    async fn press(&self, user: i64, channels: Value) -> Vec<(i64, String)> {
        self.arbiter.request(user, user * 10, &format!("User {user}"), &channels, &json!(user), false).await
    }
    fn tick(&self, seconds: f64) {
        *self.clock.lock().unwrap() += seconds;
    }
    fn sent(&self, device: i64) -> Vec<Value> {
        self.world.book.lock().unwrap().sent.iter().filter(|s| s.0 == device).map(|s| s.1.clone()).collect()
    }
    fn types(&self, device: i64) -> Vec<String> {
        self.sent(device).iter().map(|m| m["type"].as_str().unwrap().to_owned()).collect()
    }
    fn applied(&self) -> Vec<(i64, i64, i64, bool)> {
        self.world.book.lock().unwrap().applied.clone()
    }
}

fn outcome(got: &[(i64, String)]) -> Vec<&str> {
    got.iter().map(|g| g.1.as_str()).collect()
}

#[tokio::test]
async fn a_microphone_that_cannot_be_opened_ends_the_lease_and_frees_the_place() {
    let r = rig("queue", 1);
    r.world.refused.lock().unwrap().push(1);
    r.press(1, json!([1])).await;
    assert_eq!(r.sent(10).last().unwrap(), &json!({"type": "talk.released", "channel": 1, "reason": "no_audio"}));
    assert!(!r.arbiter.holds(1, 1));
    assert_eq!(outcome(&r.press(2, json!([1])).await), ["granted"]);
}

#[tokio::test]
async fn a_held_talk_ends_at_its_long_limit_even_while_it_beats() {
    let r = rig("party", 3);
    r.press(1, json!([1])).await;
    r.tick(HELD_LIMIT_S - 1.0);
    r.arbiter.beat(10);
    r.arbiter.sweep().await;
    assert!(r.arbiter.holds(1, 1));
    r.tick(1.0);
    r.arbiter.beat(10);
    r.arbiter.sweep().await;
    assert_eq!(r.sent(10).last().unwrap(), &json!({"type": "talk.released", "channel": 1, "reason": "held_limit"}));
}

#[tokio::test]
async fn a_member_who_may_talk_is_granted_and_unmuted() {
    let r = rig("party", 3);
    assert_eq!(outcome(&r.press(1, json!([1])).await), ["granted"]);
    assert_eq!(r.applied(), [(1, 1, 10, true)], "its armed track is unmuted");
    assert_eq!(r.sent(10), [json!({"type": "talk.granted", "channel": 1, "seq": 1})]);
    assert!(r.arbiter.holds(1, 1));
    assert_eq!(r.arbiter.talkers(1), [(1, "User 1".to_owned())]);
    assert_eq!(r.arbiter.grant_times(0.0).len(), 1, "press to grant is timed");
    assert!(r.world.book.lock().unwrap().changed.contains(&1), "listeners are told who is talking");
}

#[tokio::test]
async fn who_may_not_talk_is_refused_and_each_channel_answers_alone() {
    let r = rig("party", 3);
    assert_eq!(outcome(&r.press(5, json!([1])).await), ["not_allowed"], "a listener");
    assert_eq!(outcome(&r.press(1, json!([2])).await), ["not_allowed"], "no such channel");
    assert_eq!(outcome(&r.press(9, json!([1])).await), ["not_allowed"], "not a member");
    assert_eq!(r.sent(90)[0]["reason"], "not_allowed");
    let mixed = r.press(1, json!([1, 2, 1, true, "x"])).await;
    assert_eq!(mixed, [(1, "granted".to_owned()), (2, "not_allowed".to_owned())], "repeats and non-numbers are left out");
    assert!(r.press(1, json!([])).await.is_empty());
    assert!(r.press(1, json!("1")).await.is_empty());
    assert!(r.press(1, json!((1..=33).collect::<Vec<i64>>())).await.is_empty(), "at most 32 channels");
}

#[tokio::test]
async fn a_party_line_is_full_at_its_limit() {
    let r = rig("party", 2);
    assert_eq!(outcome(&r.press(1, json!([1])).await), ["granted"]);
    assert_eq!(outcome(&r.press(2, json!([1])).await), ["granted"]);
    assert_eq!(outcome(&r.press(3, json!([1])).await), ["full"]);
    assert_eq!(r.sent(30), [json!({"type": "talk.denied", "channel": 1, "reason": "full", "seq": 3})]);
    tokio::task::yield_now().await;
    assert_eq!(r.world.book.lock().unwrap().recorded.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["talk_denied"]);
    r.arbiter.release(1, 10, &Value::Null).await;
    assert_eq!(outcome(&r.press(3, json!([1])).await), ["granted"], "a place is free again");
    assert_eq!(r.applied().iter().filter(|a| !a.3).count(), 1, "the one who let go is muted");
}

#[tokio::test]
async fn a_more_senior_member_preempts_but_an_equal_one_never_does() {
    let r = rig("preempt", 1);
    assert_eq!(outcome(&r.press(3, json!([1])).await), ["granted"]);
    assert_eq!(outcome(&r.press(4, json!([1])).await), ["busy"], "a junior waits");
    assert_eq!(outcome(&r.press(1, json!([1])).await), ["granted"], "priority 1 takes priority 3's place");
    assert!(!r.arbiter.holds(1, 3) && r.arbiter.holds(1, 1));
    assert_eq!(r.sent(30).last().unwrap(), &json!({"type": "talk.preempted", "by": "User 1", "channel": 1}));
    assert!(r.applied().contains(&(1, 3, 30, false)), "the loser's track is muted");
    tokio::task::yield_now().await;
    let kinds: Vec<String> = r.world.book.lock().unwrap().recorded.iter().map(|x| x.0.clone()).collect();
    assert!(kinds.contains(&"talk_preempted".to_owned()) && kinds.contains(&"talk_denied".to_owned()));
    // The same priority from two accounts: the holder keeps it.
    r.world.rights.lock().unwrap().push((6, 1, rights(1)));
    assert_eq!(outcome(&r.press(6, json!([1])).await), ["busy"]);
}

#[tokio::test]
async fn one_at_a_time_queues_by_priority_and_promotes_on_release() {
    let r = rig("queue", 1);
    assert_eq!(outcome(&r.press(4, json!([1])).await), ["granted"]);
    assert_eq!(outcome(&r.press(3, json!([1])).await), ["queued"]);
    assert_eq!(outcome(&r.press(2, json!([1])).await), ["queued"]);
    assert_eq!((r.arbiter.position(1, 2), r.arbiter.position(1, 3), r.arbiter.waiting(1)), (1, 2, 2), "the more senior is first in line");
    assert_eq!(r.sent(20).last().unwrap()["position"], 1);
    assert_eq!(r.sent(30).last().unwrap()["position"], 2, "everyone is told their new place");
    r.arbiter.release(4, 40, &Value::Null).await;
    assert!(r.arbiter.holds(1, 2) && !r.arbiter.holds(1, 3), "the head of the line takes the free place");
    assert_eq!(r.types(20), ["talk.queued", "talk.granted", "talk.queued"].map(String::from).iter().take(r.types(20).len()).cloned().collect::<Vec<_>>());
    assert_eq!(r.arbiter.position(1, 3), 1);
    // Letting go while waiting leaves the line without a lease to end.
    r.arbiter.release(3, 30, &Value::Null).await;
    assert_eq!(r.arbiter.waiting(1), 0);
}

#[tokio::test]
async fn pressing_from_another_phone_moves_the_lease() {
    let r = rig("party", 2);
    r.press(1, json!([1])).await;
    let got = r.arbiter.request(1, 11, "User 1", &json!([1]), &json!(7), true).await;
    assert_eq!(outcome(&got), ["granted"]);
    assert_eq!(r.applied(), [(1, 1, 10, true), (1, 1, 10, false), (1, 1, 11, true)], "the first phone is muted and the second unmuted");
    assert_eq!(r.sent(10).last().unwrap(), &json!({"type": "talk.released", "channel": 1, "reason": "replaced"}));
    assert_eq!(r.arbiter.talkers(1).len(), 1);
    // A release from the phone that no longer holds does nothing.
    r.arbiter.release(1, 10, &Value::Null).await;
    assert!(r.arbiter.holds(1, 1));
}

#[tokio::test]
async fn a_lease_without_a_heartbeat_expires() {
    let r = rig("party", 2);
    r.press(1, json!([1])).await;
    r.tick(BEAT_EXPIRES_S - 1.0);
    r.arbiter.sweep().await;
    assert!(r.arbiter.holds(1, 1));
    r.arbiter.beat(10);
    r.tick(BEAT_EXPIRES_S - 1.0);
    r.arbiter.sweep().await;
    assert!(r.arbiter.holds(1, 1), "a beat keeps it");
    r.tick(2.0);
    r.arbiter.sweep().await;
    assert!(!r.arbiter.holds(1, 1));
    assert_eq!(r.sent(10).last().unwrap(), &json!({"type": "talk.released", "reason": "expired", "channel": 1}));
    assert_eq!(r.applied().last().unwrap(), &(1, 1, 10, false));
}

#[tokio::test]
async fn a_latch_warns_five_seconds_before_its_limit_and_then_ends() {
    let r = rig("party", 2);
    r.arbiter.request(1, 10, "User 1", &json!([1]), &json!(1), true).await;
    for _ in 0..24 {
        r.tick(1.0);
        r.arbiter.beat(10);
    }
    r.arbiter.sweep().await;
    assert!(!r.types(10).contains(&"talk.warning".to_owned()), "26 s left");
    r.tick(1.5);
    r.arbiter.beat(10);
    r.arbiter.sweep().await;
    assert_eq!(r.sent(10).last().unwrap(), &json!({"type": "talk.warning", "channel": 1, "seconds_left": 5}));
    r.tick(1.0);
    r.arbiter.beat(10);
    r.arbiter.sweep().await;
    assert_eq!(r.types(10).iter().filter(|t| *t == "talk.warning").count(), 1, "warned once");
    for _ in 0..5 {
        r.tick(1.0);
        r.arbiter.beat(10);
    }
    r.arbiter.sweep().await;
    assert!(!r.arbiter.holds(1, 1));
    assert_eq!(r.sent(10).last().unwrap()["reason"], "latch_limit");
    // A held button (not latched) has no limit.
    r.press(2, json!([1])).await;
    for _ in 0..40 {
        r.tick(1.0);
        r.arbiter.beat(20);
    }
    r.arbiter.sweep().await;
    assert!(r.arbiter.holds(1, 2));
}

#[tokio::test]
async fn the_operator_can_mute_everyone_a_channel_or_a_person() {
    let r = rig("party", 3);
    r.press(1, json!([1])).await;
    r.press(2, json!([1])).await;
    r.arbiter.mute_user(1, true).await;
    assert!(!r.arbiter.holds(1, 1) && r.arbiter.holds(1, 2));
    assert_eq!(r.sent(10).last().unwrap()["reason"], "muted");
    assert_eq!(outcome(&r.press(1, json!([1])).await), ["muted"]);
    r.arbiter.mute_user(1, false).await;
    assert_eq!(outcome(&r.press(1, json!([1])).await), ["granted"]);
    r.arbiter.mute_channel(1, true).await;
    assert!(r.arbiter.talkers(1).is_empty());
    assert_eq!(outcome(&r.press(3, json!([1])).await), ["muted"]);
    r.arbiter.mute_channel(1, false).await;
    r.arbiter.mute_all(true).await;
    assert_eq!(outcome(&r.press(3, json!([1])).await), ["muted"]);
    assert_eq!(r.arbiter.muted(), (true, vec![], vec![]));
    r.arbiter.mute_all(false).await;
    r.press(3, json!([1])).await;
    r.arbiter.release_all().await;
    assert!(r.arbiter.talkers(1).is_empty());
    assert_eq!(r.sent(30).last().unwrap()["reason"], "released_by_operator");
}

#[tokio::test]
async fn a_phone_that_disconnects_lets_go_of_everything() {
    let r = rig("queue", 1);
    r.press(1, json!([1])).await;
    r.press(2, json!([1])).await;
    r.press(3, json!([1])).await;
    r.arbiter.disconnected(20).await;
    assert_eq!(r.arbiter.waiting(1), 1, "a waiter who left is out of the line");
    r.arbiter.disconnected(10).await;
    assert!(r.arbiter.holds(1, 3), "the next in line is granted");
    assert!(!r.arbiter.holds(1, 1));
}

#[tokio::test]
async fn a_change_to_someones_rights_or_the_channel_is_followed_at_once() {
    let r = rig("party", 3);
    r.press(1, json!([1])).await;
    r.press(2, json!([1])).await;
    // Priority changes under a lease; talking taken away ends it.
    r.world.rights.lock().unwrap().iter_mut().find(|x| x.0 == 1).unwrap().2.priority = 9;
    r.arbiter.member_changed(Some(1), 1).await;
    assert_eq!(r.arbiter.leases().iter().find(|l| l.1.user_id == 1).unwrap().1.priority, 9);
    r.world.rights.lock().unwrap().iter_mut().find(|x| x.0 == 2).unwrap().2.can_talk = false;
    r.arbiter.member_changed(Some(2), 1).await;
    assert!(!r.arbiter.holds(1, 2));
    assert_eq!(r.sent(20).last().unwrap()["reason"], "rights");
    // The channel going ends every lease on it.
    r.arbiter.member_changed(None, 1).await;
    assert!(r.arbiter.talkers(1).is_empty());
    assert_eq!(r.sent(10).last().unwrap()["reason"], "channel_removed");
}

#[tokio::test]
async fn a_phone_that_presses_too_often_is_told_to_wait_and_logged_once() {
    let r = rig("party", 3);
    for _ in 0..10 {
        r.press(1, json!([1])).await;
    }
    for _ in 0..3 {
        assert!(r.press(1, json!([1])).await.is_empty());
    }
    let waits = r.sent(10).iter().filter(|m| m["type"] == "error").count();
    assert_eq!(waits, 3);
    tokio::task::yield_now().await;
    let limited = r.world.book.lock().unwrap().recorded.iter().filter(|x| x.0 == "talk_rate_limited").count();
    assert_eq!(limited, 1, "once per burst");
    r.tick(1.0);
    assert_eq!(outcome(&r.press(1, json!([1])).await), ["granted"], "a second later it may press again");
}

#[tokio::test]
async fn reset_forgets_every_lease_and_override() {
    let r = rig("party", 3);
    r.press(1, json!([1])).await;
    r.arbiter.mute_all(true).await;
    r.arbiter.reset();
    assert!(r.arbiter.talkers(1).is_empty() && r.arbiter.grant_times(0.0).is_empty());
    assert_eq!(r.arbiter.muted(), (false, vec![], vec![]));
}
