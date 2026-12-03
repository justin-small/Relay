//! The camera screens' feed is answered on the viewer port with no switch (#754): a server started with none of `--rust-audio`, `--rust-captions` and
//! `--rust-show` provides `core.tally` and streams what a module publishes into it.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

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

    let shutdown = Shutdown::new();
    let host = Host::new(shutdown.clone());
    let registry = Registry::new(Arc::new(Config::load(&config).unwrap()), host.clone());
    let options = Options {
        config_path: config.clone(),
        app_dir: PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../app"),
        upstream: None,
        token: None,
        version: "9.9.9".into(),
        install_name: "Test".into(),
        announce: false,
        tick: Duration::from_secs(3600),
        rust_audio: false,
        rust_captions: false,
        rust_show: false,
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

    drop(stream);
    shutdown.trigger();
    let _ = tokio::time::timeout(Duration::from_secs(5), run).await;
    let _ = std::fs::remove_dir_all(&dir);
}
