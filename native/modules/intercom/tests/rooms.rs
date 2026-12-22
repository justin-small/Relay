#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The rooms service: one room per channel, who may publish in it, tokens, and muting what is open without a lease, against a stand-in LiveKit that checks
//! every call's signed token.

mod common;

use axum::http::Method;
use common::{with_fake, Fake, Rig};
use relay_module_intercom::livekit;
use relay_module_intercom::rooms::{Refusal, Rooms};
use serde_json::{json, Value};
use std::sync::Arc;

struct World {
    rig: Rig,
    fake: Fake,
    rooms: Arc<Rooms>,
    main: i64,
    room: String,
}

/// Channel "Main": Ada (1) talks and listens, Ben (2) listens only. Each has a phone (devices 1 and 2 are made by the first calls to `phone`).
async fn world() -> World {
    let (rig, fake) = with_fake().await;
    let rooms = Rooms::build(&rig.host, rig.pool.clone(), fake.port, rig.folder.clone());
    let main = rig.channel("Main", "party", 4, &[(1, true, true, 1), (2, false, true, 5)]).await;
    let room = livekit::room_name(main);
    World { rig, fake, rooms, main, room }
}

fn ident(user: i64, device: i64) -> String {
    livekit::identity(user, device)
}

async fn talk_selected(w: &World, user: i64, on: bool) {
    sqlx::query("insert into intercom_user_choices (user_id, channel_id, talk_selected, listen_selected, volume) values (?, ?, ?, 1, 100) on conflict (user_id, channel_id) do update set talk_selected = excluded.talk_selected")
        .bind(user)
        .bind(w.main)
        .bind(i64::from(on))
        .execute(&w.rig.pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_room_is_made_once_per_channel_with_a_signed_call() {
    let w = world().await;
    w.rooms.ensure_room(w.main).await.unwrap();
    w.rooms.ensure_room(w.main).await.unwrap();
    assert!(w.fake.has_room(&w.room));
    assert_eq!(w.fake.calls("CreateRoom")[0], json!({"name": w.room, "emptyTimeout": 3600}));
    assert_eq!(w.fake.state.lock().unwrap().refused, 0, "every call carried a token the media server accepts");
    w.rooms.ensure_all().await;
    assert_eq!(w.fake.calls("CreateRoom").len(), 3);
    w.fake.set_broken(true);
    assert_eq!(w.rooms.ensure_room(w.main).await.unwrap_err().0, "LiveKit did not answer.");
    w.fake.set_broken(false);
}

#[tokio::test]
async fn a_media_server_that_is_not_there_is_a_fixed_sentence() {
    let (rig, _fake) = with_fake().await;
    let lonely = Rooms::build(&rig.host, rig.pool.clone(), 1, rig.folder.clone());
    assert_eq!(lonely.ensure_room(1).await.unwrap_err().0, "LiveKit did not answer.");
    lonely.ensure_all().await;
    lonely.watch_once(true).await;
}

#[tokio::test]
async fn a_token_is_for_one_room_and_cannot_publish_at_join() {
    let w = world().await;
    let got = w.rooms.issue(1, 11, "Ada", &json!(w.main)).await.unwrap();
    assert_eq!((got["room"].clone(), got["channel"].clone(), got["expires_in"].clone()), (json!(w.room), json!(w.main), json!(300)));
    assert!(w.fake.has_room(&w.room), "the room is there before the phone joins it");
    let token = got["token"].as_str().unwrap();
    let (key, secret) = w.rooms.keys().unwrap();
    let parts: Vec<&str> = token.split('.').collect();
    let claims: Value = serde_json::from_slice(&base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, parts[1]).unwrap()).unwrap();
    assert_eq!((claims["iss"].clone(), claims["sub"].clone(), claims["name"].clone()), (json!(key), json!("u1-d11"), json!("Ada")));
    assert_eq!(claims["video"], json!({"roomJoin": true, "room": w.room, "canSubscribe": true, "canPublish": false, "canPublishSources": ["microphone"], "canPublishData": false, "hidden": false}));
    assert_eq!(parts[2], livekit::sign(&claims, &secret).split('.').nth(2).unwrap(), "signed with this computer's secret");
    assert_eq!(claims["exp"].as_i64().unwrap() - claims["nbf"].as_i64().unwrap(), 305);
}

#[tokio::test]
async fn a_token_is_refused_for_anything_but_a_channel_the_user_is_on() {
    let w = world().await;
    for (channel, sentence) in [(json!("x"), "Pick a channel."), (json!(true), "Pick a channel."), (json!(null), "Pick a channel."), (json!(w.main + 50), "You are not on that channel.")] {
        assert_eq!(w.rooms.issue(1, 11, "Ada", &channel).await, Err(Refusal(sentence)));
    }
    assert_eq!(w.rooms.issue(3, 13, "Cy", &json!(w.main)).await, Err(Refusal("You are not on that channel.")));
    w.fake.set_broken(true);
    assert_eq!(w.rooms.issue(1, 11, "Ada", &json!(w.main)).await, Err(Refusal("The intercom server is not running.")));
    w.fake.set_broken(false);
    let listener = w.rooms.issue(2, 12, "Ben", &json!(w.main)).await.unwrap();
    let body = listener["token"].as_str().unwrap().split('.').nth(1).unwrap().to_owned();
    let claims: Value = serde_json::from_slice(&base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, body).unwrap()).unwrap();
    assert_eq!(claims["video"]["canSubscribe"], true);
}

#[tokio::test]
async fn who_may_talk_with_talk_selected_is_armed_and_the_rest_only_listen() {
    let w = world().await;
    w.fake.join(&w.room, &ident(1, 11), false, false);
    w.fake.join(&w.room, &ident(2, 12), false, false);
    w.rooms.apply(1, w.main).await.unwrap();
    w.rooms.apply(2, w.main).await.unwrap();
    let ada = w.fake.participant(&w.room, &ident(1, 11)).unwrap();
    assert_eq!((ada.can_subscribe, ada.can_publish), (true, false), "talk not selected: it listens only");
    assert!(!w.rooms.is_armed(w.main, 11));
    talk_selected(&w, 1, true).await;
    talk_selected(&w, 2, true).await;
    w.rooms.apply(1, w.main).await.unwrap();
    w.rooms.apply(2, w.main).await.unwrap();
    let ada = w.fake.participant(&w.room, &ident(1, 11)).unwrap();
    assert_eq!((ada.can_subscribe, ada.can_publish), (true, true));
    assert!(w.rooms.is_armed(w.main, 11));
    let ben = w.fake.participant(&w.room, &ident(2, 12)).unwrap();
    assert_eq!((ben.can_subscribe, ben.can_publish), (true, false), "a listener is never armed");
    // Another person's phone is left alone, and an up to date one is not touched again.
    let calls = w.fake.calls("UpdateParticipant").len();
    w.rooms.apply(1, w.main).await.unwrap();
    assert_eq!(w.fake.calls("UpdateParticipant").len(), calls);
    talk_selected(&w, 1, false).await;
    w.rooms.apply(1, w.main).await.unwrap();
    assert!(!w.fake.participant(&w.room, &ident(1, 11)).unwrap().can_publish && !w.rooms.is_armed(w.main, 11));
}

#[tokio::test]
async fn a_member_who_lost_every_right_is_taken_out_of_the_room() {
    let w = world().await;
    w.fake.join(&w.room, &ident(1, 11), true, false);
    w.fake.join(&w.room, &ident(3, 13), true, false);
    w.rooms.apply(3, w.main).await.unwrap();
    assert!(w.fake.participant(&w.room, &ident(3, 13)).is_none(), "not a member");
    assert!(w.fake.participant(&w.room, &ident(1, 11)).is_some(), "a member stays");
    w.rig.admin(Method::PUT, &format!("/api/admin/intercom/channels/{}", w.main), Some(json!({"version": 2, "name": "Main", "mode": "party", "max_talkers": 4, "latch_seconds": 30, "members": []}))).await;
    w.rooms.member_changed(Some(1), w.main).await;
    assert!(w.fake.participant(&w.room, &ident(1, 11)).is_none());
    w.rooms.remove_user(2).await;
}

#[tokio::test]
async fn a_lease_unmutes_the_armed_track_and_its_end_mutes_it() {
    let w = world().await;
    talk_selected(&w, 1, true).await;
    w.fake.join(&w.room, &ident(1, 11), true, true);
    w.fake.publish(&w.room, &ident(1, 11), "TR_1", true);
    w.rooms.apply(1, w.main).await.unwrap();
    w.rooms.set_talking(w.main, 1, 11, true).await.unwrap();
    assert_eq!(w.fake.muted(&w.room, &ident(1, 11), "TR_1"), Some(false));
    assert!(w.rooms.is_talking(w.main, 11));
    let n = w.fake.calls("MutePublishedTrack").len();
    w.rooms.set_talking(w.main, 1, 11, true).await.unwrap();
    assert_eq!(w.fake.calls("MutePublishedTrack").len(), n, "an open track is not unmuted twice");
    w.rooms.set_talking(w.main, 1, 11, false).await.unwrap();
    assert_eq!(w.fake.muted(&w.room, &ident(1, 11), "TR_1"), Some(true));
    assert!(!w.rooms.is_talking(w.main, 11));
}

#[tokio::test]
async fn a_lease_for_a_phone_that_was_not_armed_arms_it_first_and_a_listener_never_talks() {
    let w = world().await;
    w.fake.join(&w.room, &ident(1, 11), true, false);
    w.fake.join(&w.room, &ident(2, 12), true, false);
    w.rooms.set_talking(w.main, 1, 11, true).await.unwrap();
    let ada = w.fake.participant(&w.room, &ident(1, 11)).unwrap();
    assert!(ada.can_publish && w.rooms.is_armed(w.main, 11), "the slow path");
    w.rooms.set_talking(w.main, 2, 12, true).await.unwrap();
    assert!(!w.fake.participant(&w.room, &ident(2, 12)).unwrap().can_publish && !w.rooms.is_talking(w.main, 12));
}

#[tokio::test]
async fn a_track_that_opens_itself_is_muted_again() {
    let w = world().await;
    talk_selected(&w, 1, true).await;
    w.fake.join(&w.room, &ident(1, 11), true, true);
    w.rooms.apply(1, w.main).await.unwrap();
    w.fake.publish(&w.room, &ident(1, 11), "TR_1", false);
    w.rooms.watch_once(false).await;
    assert_eq!(w.fake.muted(&w.room, &ident(1, 11), "TR_1"), Some(true), "no lease, so it is closed");
    w.rooms.set_talking(w.main, 1, 11, true).await.unwrap();
    w.rooms.watch_once(false).await;
    assert_eq!(w.fake.muted(&w.room, &ident(1, 11), "TR_1"), Some(false), "a lease keeps it open");
    // A phone that is not ours to police (not armed) is left alone.
    w.fake.join(&w.room, &ident(2, 12), true, false);
    w.fake.publish(&w.room, &ident(2, 12), "TR_2", false);
    w.rooms.watch_once(false).await;
    assert_eq!(w.fake.muted(&w.room, &ident(2, 12), "TR_2"), Some(false));
}

#[tokio::test]
async fn the_reconcile_pass_heals_a_room_that_drifted() {
    let w = world().await;
    talk_selected(&w, 1, true).await;
    w.fake.join(&w.room, &ident(1, 11), false, false); // joined while Relay was down
    w.fake.join(&w.room, &ident(3, 13), true, true); // not a member at all
    w.rooms.watch_once(true).await;
    assert!(w.fake.participant(&w.room, &ident(1, 11)).unwrap().can_publish);
    assert!(w.rooms.is_armed(w.main, 11));
    assert!(w.fake.participant(&w.room, &ident(3, 13)).is_none());
}

#[tokio::test]
async fn webhook_events_keep_armed_state_and_tracks_in_line() {
    let w = world().await;
    talk_selected(&w, 1, true).await;
    w.fake.join(&w.room, &ident(1, 11), false, false);
    w.rooms.event("participant_joined", w.main, Some(1), Some(11)).await;
    assert!(w.rooms.is_armed(w.main, 11));
    w.fake.publish(&w.room, &ident(1, 11), "TR_1", false);
    w.rooms.event("track_published", w.main, Some(1), Some(11)).await;
    assert_eq!(w.fake.muted(&w.room, &ident(1, 11), "TR_1"), Some(true));
    w.rooms.event("participant_left", w.main, Some(1), Some(11)).await;
    assert!(!w.rooms.is_armed(w.main, 11));
    w.rooms.event("participant_joined", w.main, None, None).await;
    w.rooms.event("room_started", w.main, Some(1), Some(11)).await;
}

#[tokio::test]
async fn a_lease_is_heard_again_after_the_phone_rejoins_its_room() {
    let w = world().await;
    talk_selected(&w, 1, true).await;
    w.fake.join(&w.room, &ident(1, 11), true, true);
    w.rooms.apply(1, w.main).await.unwrap();
    w.rooms.set_talking(w.main, 1, 11, true).await.unwrap();
    w.fake.leave(&w.room, &ident(1, 11));
    w.rooms.event("participant_left", w.main, Some(1), Some(11)).await;
    w.fake.join(&w.room, &ident(1, 11), true, false);
    w.rooms.event("participant_joined", w.main, Some(1), Some(11)).await;
    w.fake.publish(&w.room, &ident(1, 11), "TR_2", true);
    w.rooms.event("track_published", w.main, Some(1), Some(11)).await;
    assert_eq!(w.fake.muted(&w.room, &ident(1, 11), "TR_2"), Some(false));
}

#[tokio::test]
async fn a_lease_for_a_phone_that_is_not_in_the_room_is_an_error() {
    let w = world().await;
    talk_selected(&w, 1, true).await;
    w.rooms.ensure_room(w.main).await.unwrap();
    w.fake.join(&w.room, &ident(1, 11), true, true);
    w.rooms.apply(1, w.main).await.unwrap();
    w.fake.leave(&w.room, &ident(1, 11));
    assert!(w.rooms.set_talking(w.main, 1, 11, true).await.is_err());
    w.rooms.set_talking(w.main, 1, 11, false).await.unwrap();
}

#[tokio::test]
async fn a_removed_phone_leaves_every_room_and_a_removed_channel_takes_its_room() {
    let w = world().await;
    talk_selected(&w, 1, true).await;
    w.fake.join(&w.room, &ident(1, 11), true, true);
    w.rooms.apply(1, w.main).await.unwrap();
    w.rooms.remove_device(11, 1).await;
    assert!(w.fake.participant(&w.room, &ident(1, 11)).is_none() && !w.rooms.is_armed(w.main, 11));
    w.rooms.ensure_room(w.main).await.unwrap();
    w.rooms.member_changed(None, w.main).await;
    assert!(!w.fake.has_room(&w.room));
    w.rooms.clear();
}
