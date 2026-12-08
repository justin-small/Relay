#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The camera screens' feed is answered on the viewer port with no switch (#754): a server started without the audio bus or captions
//! provides `core.tally` and streams what a module publishes into it. A camera linked to a core channel shows that channel's name (#753).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use relay_audio::channels::Channels;
use relay_auth::{Auth, Cost, NewUser};
use relay_core::caps::{TallyCap, TALLY};
use relay_core::config::Config;
use relay_core::{Host, Registry, Shutdown};
use relay_server::app::{App, Options};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// The next `data:` frame of an open stream, whatever chunks it arrives in.
async fn next_frame(stream: &mut TcpStream, seen: &mut String) -> Value {
    loop {
        if let Some(start) = seen.find("data: ") {
            if let Some(end) = seen[start..].find("\n\n") {
                let frame = serde_json::from_str(&seen[start + 6..start + end]).expect("a frame is JSON");
                seen.drain(..start + end + 2);
                return frame;
            }
        }
        let mut chunk = [0u8; 1024];
        let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk)).await.expect("a frame arrives").unwrap();
        assert!(n > 0, "the stream stayed open: {seen}");
        seen.push_str(std::str::from_utf8(&chunk[..n]).unwrap());
    }
}

/// Read frames until camera 3 is shown as `name`.
async fn until_named(stream: &mut TcpStream, seen: &mut String, name: &str) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while next_frame(stream, seen).await["cameras"][0]["name"] != json!(name) {}
    })
    .await
    .unwrap_or_else(|_| panic!("the camera was never shown as {name}"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_tally_feed_needs_no_switch() {
    let dir = std::env::temp_dir().join(format!("relay-tallyfeed-{}-{:x}", std::process::id(), rand::random::<u32>()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("config.json");
    std::fs::write(&config, json!({"port": 0, "admin_port": 0, "host": "127.0.0.1", "admin_host": "127.0.0.1"}).to_string()).unwrap();
    // This test is the only one in its process.
    std::env::set_var("RELAY_HOME", &dir);
    std::env::set_var("RELAY_DATABASE", dir.join("relay.db"));
    std::env::set_var("RELAY_CERT_DIR", dir.join("certs"));
    let auth = Auth::open(&dir.join("relay.db"), Cost::fast()).await.unwrap();
    let password = format!("{:016x}{:016x}", rand::random::<u64>(), rand::random::<u64>());
    auth.create_user(NewUser { username: "admin", name: "admin", role: "admin", password: &password, temporary: false }, None).await.unwrap();

    // Two ends of one camera as modules would report them.
    let channels = Channels::new(auth.pool().clone());
    let end = |key: &str, name: &str| json!({"key": key, "kind": "video", "direction": "source", "gear_name": name});
    let atem = channels.sync("blackmagic", &[end("a:in1", "BOOTH (Camera 2)")], None, "").await.unwrap()["a:in1"].clone();
    let ndi = channels.sync("ndi", &[end("cam", "NDI cam")], None, "").await.unwrap()["cam"].clone();

    let shutdown = Shutdown::new();
    let host = Host::new(shutdown.clone());
    let registry = Registry::new(Arc::new(Config::load(&config).unwrap()), host.clone());
    let options = Options {
        config_path: config.clone(),
        settings: Arc::new(relay_config::Settings::new(&config)),
        app_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app"),
        version: "9.9.9".into(),
        install_name: "Test".into(),
        announce: false,
        tick: Duration::from_secs(3600),
        audio: false,
    };
    let app = App::start(options, Arc::new(registry), host.clone(), shutdown.clone()).await.unwrap();
    let run = tokio::spawn(Arc::clone(&app).run());

    let tally = host.using::<TallyCap>(TALLY).expect("the server holds the tally");
    let mut stream = TcpStream::connect(("127.0.0.1", app.viewer_port())).await.unwrap();
    let request = format!("GET /stream?stream=tally HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", app.viewer_port());
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut seen = String::new();
    assert_eq!(next_frame(&mut stream, &mut seen).await["active"], json!(false));
    tally.0.publish("switcher", vec![json!({"n": 3, "name": "Choir", "program": true, "preview": false})]);
    let shown = next_frame(&mut stream, &mut seen).await;
    assert_eq!((shown["live"].clone(), shown["cameras"][0]["name"].clone()), (json!([3]), json!("Choir")));

    // A linked camera shows its channel's name, though the switcher calls it something else.
    tally.0.publish("switcher", vec![json!({"n": 3, "name": "SDI 3", "program": true, "preview": false, "channel": ndi})]);
    until_named(&mut stream, &mut seen, "NDI cam").await;
    // Written by another copy of the registry, as the app behind the server writes it: a merge (the old ref still works), then a rename.
    let id = |r: &str| relay_core::caps::channel_id(r).unwrap();
    channels.merge(id(&atem), id(&ndi)).await.unwrap();
    until_named(&mut stream, &mut seen, "BOOTH (Camera 2)").await;
    channels.rename(id(&atem), "Wide").await.unwrap();
    until_named(&mut stream, &mut seen, "Wide").await;

    // A panel's tally view (#246) asks for one camera.
    let mut one = TcpStream::connect(("127.0.0.1", app.viewer_port())).await.unwrap();
    let request = format!("GET /stream?stream=tally&camera=3 HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", app.viewer_port());
    one.write_all(request.as_bytes()).await.unwrap();
    let mut got = String::new();
    let camera = |name: &str, program: bool, preview: bool, known: bool| {
        json!({"type": "tally", "camera": 3, "name": name, "program": program, "preview": preview, "active": true, "known": known})
    };
    assert_eq!(next_frame(&mut one, &mut got).await, camera("Wide", true, false, true));
    tally.0.publish("switcher", vec![json!({"n": 3, "name": "Choir", "program": false, "preview": true})]);
    assert_eq!(next_frame(&mut one, &mut got).await, camera("Choir", false, true, true));
    tally.0.publish("switcher", vec![json!({"n": 4, "name": "Other", "program": true, "preview": false})]);
    assert_eq!(next_frame(&mut one, &mut got).await, camera("Camera 3", false, false, false));

    drop(one);
    drop(stream);
    shutdown.trigger();
    let _ = tokio::time::timeout(Duration::from_secs(5), run).await;
    let _ = std::fs::remove_dir_all(&dir);
}
