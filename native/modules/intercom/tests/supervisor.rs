//! The media server's keeper: which binary it runs, the config it writes, and that a real process is started, watched, restarted and stopped.

mod common;

use relay_core::{Host, Shutdown};
use relay_module_intercom::supervisor::{config_text, find_binary, State, Supervisor, Timing};

#[test]
fn the_config_holds_no_secret_and_signalling_stays_on_this_computer() {
    let text = config_text(7880, "10.0.0.5", "relay", "http://127.0.0.1:8000/intercom/livekit-webhook", false);
    assert!(text.contains("bind_addresses:\n  - \"127.0.0.1\""), "{text}");
    assert!(text.contains("  node_ip: \"10.0.0.5\""), "{text}");
    assert!(text.contains("  auto_create: false"), "{text}");
    assert!(text.contains("webhook:\n  api_key: \"relay\""), "{text}");
    assert!(!text.contains("keys:") && !text.contains("includes:"), "{text}");
    let routed = config_text(7880, "10.0.0.5", "relay", "", true);
    assert!(routed.contains("      - \"10.0.0.5/32\"") && !routed.contains("webhook:"), "{routed}");
}

#[test]
fn a_given_path_is_used_or_nothing_is() {
    let folder = common::folder();
    let exe = if cfg!(windows) { "livekit-server.exe" } else { "livekit-server" };
    assert_eq!(find_binary(None, "", &folder, &[]), None);
    std::fs::write(folder.join(exe), "x").unwrap();
    std::fs::write(folder.join("mine"), "x").unwrap();
    assert_eq!(find_binary(None, "", &folder, &[]), Some(folder.join(exe)));
    let mine = folder.join("mine").display().to_string();
    assert_eq!(find_binary(None, &mine, &folder, &[]), Some(folder.join("mine")));
    assert_eq!(find_binary(None, "/not/there", &folder, &[]), None, "the copy is not run in place of a wrong path");
    assert_eq!(find_binary(Some(&folder.join("mine")), "/not/there", &folder, &[]), Some(folder.join("mine")));
    assert_eq!(find_binary(Some(&folder.join("no")), &mine, &folder, &[]), None);
}

#[test]
fn an_installed_copy_is_found_after_the_folders_own() {
    let (folder, brew) = (common::folder(), common::folder());
    let exe = if cfg!(windows) { "livekit-server.exe" } else { "livekit-server" };
    let looked = [folder.join("empty"), brew.clone()];
    std::fs::write(brew.join(exe), "x").unwrap();
    assert_eq!(find_binary(None, "", &folder, &looked), Some(brew.join(exe)));
    assert_eq!(find_binary(None, "/not/there", &folder, &looked), None, "an install is not run in place of a wrong path");
    std::fs::write(folder.join(exe), "x").unwrap();
    assert_eq!(find_binary(None, "", &folder, &looked), Some(folder.join(exe)));
}

#[tokio::test]
async fn an_installed_copy_needs_no_setting() {
    let brew = common::folder();
    let exe = if cfg!(windows) { "livekit-server.exe" } else { "livekit-server" };
    std::fs::write(brew.join(exe), "x").unwrap();
    let server = Supervisor::new(Host::new(Shutdown::new()), common::folder(), 1, Timing::default());
    assert_eq!(server.view()["binary"], false);
    server.look_in(&[brew.to_str().unwrap()]);
    assert_eq!(server.view()["binary"], true);
}

#[tokio::test]
async fn with_no_binary_it_says_so() {
    let server = Supervisor::new(Host::new(Shutdown::new()), common::folder(), 1, Timing::default());
    server.begin();
    wait_for(&server, State::Missing).await;
    assert_eq!(server.view()["binary"], false);
    assert!(server.detail().ends_with("then press Restart LiveKit."), "{}", server.detail());
    server.end().await;
    assert_eq!(server.state(), State::Off);
}

async fn wait_for(server: &Supervisor, want: State) {
    tokio::time::timeout(std::time::Duration::from_secs(4), async {
        while server.state() != want {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never {want:?}: {}", server.view()));
}

/// By hand, against a real server: `RELAY_LIVEKIT=$(which livekit-server) cargo nextest run -p relay-module-intercom --run-ignored only`.
#[tokio::test]
#[ignore = "needs livekit-server and its ports"]
async fn a_real_livekit_comes_up_and_takes_a_room_call() {
    use relay_module_intercom::livekit;

    let folder = common::folder();
    let viewer = relay_core::ViewerPort::default();
    viewer.set(8000);
    let host = Host::new(Shutdown::new()).with_viewer_port(viewer);
    let timing = Timing { health_every: std::time::Duration::from_millis(200), ..Timing::default() };
    let server = Supervisor::new(host.clone(), folder.clone(), livekit::SIGNAL_PORT, timing);
    server.begin();
    wait_for(&server, State::Running).await;
    let keys = livekit::keys_in(&folder, None).unwrap();
    livekit::call(host.net(), livekit::SIGNAL_PORT, &keys, "CreateRoom", &serde_json::json!({"name": "ch-1"})).await.expect("room made");
    let rooms = livekit::call(host.net(), livekit::SIGNAL_PORT, &keys, "ListRooms", &serde_json::json!({})).await.expect("rooms listed");
    assert!(rooms.to_string().contains("ch-1"), "{rooms}");
    server.end().await;
}

/// Windows closes a dead process's handles, so dropping the job is what a hard crash of Relay does to LiveKit. `ping` stands in for it.
#[cfg(windows)]
#[tokio::test]
async fn closing_the_job_ends_the_process_tied_to_it() {
    use relay_module_intercom::supervisor::tie_to_this_process;
    use std::process::Stdio;

    let mut child = tokio::process::Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
    let job = tie_to_this_process(&child).expect("tied to a job");
    assert!(child.try_wait().unwrap().is_none(), "it runs while the job is open");
    drop(job);
    tokio::time::timeout(std::time::Duration::from_secs(4), child.wait()).await.expect("ended with the job").unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn a_busy_port_that_frees_up_needs_no_restart() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    let folder = common::folder();
    let exe = folder.join("livekit-server");
    std::fs::write(&exe, "#!/bin/sh\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = held.local_addr().unwrap().port();
    let timing = Timing { health_every: Duration::from_millis(10), startup_grace: Duration::from_secs(30), backoff: vec![Duration::from_millis(10)], ..Timing::default() };
    let viewer = relay_core::ViewerPort::default();
    viewer.set(8000);
    let server = Supervisor::new(Host::new(Shutdown::new()).with_viewer_port(viewer), folder, port, timing);
    server.begin();
    wait_for(&server, State::Error).await;
    assert!(server.detail().contains("already in use"), "{}", server.detail());
    drop(held);
    wait_for(&server, State::Starting).await;
    server.end().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_server_left_by_a_crashed_run_is_ended_at_the_next_start() {
    use std::time::Duration;

    let folder = common::folder();
    std::fs::write(folder.join("livekit-server"), "x").unwrap();
    let mut left = tokio::process::Command::new("sleep").arg("30").spawn().unwrap();
    relay_core::child::remember(&folder.join("livekit.pid"), left.id().unwrap());
    let viewer = relay_core::ViewerPort::default();
    viewer.set(8000);
    let server = Supervisor::new(Host::new(Shutdown::new()).with_viewer_port(viewer), folder, 1, Timing::default());
    server.begin();
    tokio::time::timeout(Duration::from_secs(4), left.wait()).await.expect("ended").unwrap();
    server.end().await;
}

/// A shell script stands in for LiveKit, so this is for Unix only.
#[cfg(unix)]
#[tokio::test]
async fn a_server_that_keeps_stopping_is_given_up_on_and_its_secret_never_reaches_the_log() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    let folder = common::folder();
    let exe = folder.join("livekit-server");
    std::fs::write(&exe, "#!/bin/sh\necho \"started with $LIVEKIT_KEYS\"\n").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ms = Duration::from_millis;
    // A long grace: the script stops by itself, and a short one kills it on a busy machine before it has printed.
    let timing = Timing { health_every: ms(10), startup_grace: Duration::from_secs(30), fails_to_restart: 2, backoff: vec![ms(5)], give_up_window: Duration::from_secs(60) };
    // The signalling port is one nothing listens on; the media ports are LiveKit's own, so no LiveKit may be running here.
    let viewer = relay_core::ViewerPort::default();
    viewer.set(8000);
    let server = Supervisor::new(Host::new(Shutdown::new()).with_viewer_port(viewer), folder.clone(), 1, timing);
    server.begin();
    wait_for(&server, State::Error).await;
    let view = server.view();
    assert!(view["detail"].as_str().unwrap().contains("gave up"), "{view}");
    let log = view["log"].to_string();
    assert!(log.contains("started with relay: ***"), "{log}");
    let (_, secret) = relay_module_intercom::livekit::keys_in(&folder, None).unwrap();
    assert!(!std::fs::read_to_string(folder.join("livekit.yaml")).unwrap().contains(&secret));
    server.end().await;
}
