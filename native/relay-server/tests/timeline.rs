//! The incident timeline's stream feed (#1147): what the status feed tells a watcher.

use std::sync::{Arc, Mutex};

use relay_server::status::{Change, Publish, StreamStatus};

#[test]
fn a_stream_is_told_of_once_when_it_starts_is_lost_comes_back_and_stops() {
    let status = StreamStatus::new();
    let told: Arc<Mutex<Vec<Change>>> = Arc::default();
    let kept = Arc::clone(&told);
    status.set_watch(Box::new(move |_, _, change| kept.lock().unwrap().push(change)));
    let say = |on_air| {
        status.publish("youtube", Publish { label: "YouTube", on_air, health: "ok", live_since: None, viewers: None, detail: "" }).unwrap();
    };

    // Not yet known, then off: nothing has changed for anyone.
    say(None);
    say(Some(false));
    assert!(told.lock().unwrap().is_empty());

    say(Some(true));
    say(Some(true));
    say(None);
    say(None);
    say(Some(true));
    say(Some(false));
    say(Some(false));
    assert_eq!(*told.lock().unwrap(), [Change::Started, Change::Lost, Change::Recovered, Change::Stopped]);
}
