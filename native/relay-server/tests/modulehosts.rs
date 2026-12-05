//! A module's own name for this install (the remote-access tunnel's public host name) is saved while the server runs, by enrolling. The running program
//! must start answering to it without a restart.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const NAME: &str = "abcd1234.cloud.example.test";

struct Server(Child, std::path::PathBuf);

impl Drop for Server {
    fn drop(&mut self) {
        self.0.kill().ok();
        self.0.wait().ok();
        std::fs::remove_dir_all(&self.1).ok();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).expect("a free port").port()
}

/// The status of a core file asked for with this `Host`, or `None` while nothing listens.
fn status(port: u16, host: &str) -> Option<u16> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    write!(stream, "GET /static/relay-ui.js HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").ok()?;
    let mut reply = String::new();
    stream.read_to_string(&mut reply).ok()?;
    reply.split_whitespace().nth(1)?.parse().ok()
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !f() {
        assert!(Instant::now() < end, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_host_name_saved_while_running_is_answered_without_a_restart() {
    let home = std::env::temp_dir().join(format!("relay-modulehosts-{}", std::process::id()));
    std::fs::create_dir_all(&home).expect("folder");
    let config = home.join("config.json");
    let (viewer, panel) = (free_port(), free_port());
    let mut settings: Value = json!({"host": "127.0.0.1", "admin_host": "127.0.0.1", "port": viewer, "admin_port": panel,
        "modules": {"remote_access": {"enabled": true}}});
    std::fs::write(&config, settings.to_string()).expect("config");
    let child = Command::new(env!("CARGO_BIN_EXE_relay-server"))
        .current_dir(&home)
        .env("RELAY_HOME", &home)
        .env("RELAY_CONFIG", &config)
        .env("RELAY_APP_DIR", concat!(env!("CARGO_MANIFEST_DIR"), "/../../app"))
        .env("RELAY_ANNOUNCE", "0")
        .env("RELAY_KEY_STORE", "file")
        .env("RELAY_CLOUDFLARED", home.join("no-cloudflared"))
        .env_remove("RELAY_UPSTREAM")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("relay-server");
    let _server = Server(child, home.clone());
    wait_for("the viewer port", || status(viewer, "127.0.0.1") == Some(200));
    assert_eq!(status(viewer, NAME), Some(421), "not a name of this install yet");
    settings = serde_json::from_slice(&std::fs::read(&config).expect("config")).expect("json");
    // What enrolling saves: the address counts only with all three.
    for (field, value) in [("hostname", NAME), ("secret", "s"), ("tunnel_token", "t")] {
        settings["remote_access"][field] = json!(value);
    }
    std::fs::write(&config, settings.to_string()).expect("config");
    wait_for("the saved name is answered", || status(viewer, NAME) == Some(200));
    assert_eq!(status(viewer, "other.example.test"), Some(421));
}
