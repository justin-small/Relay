#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! The offline engine (#935): cutting the room into lines, taking the program out of its release, checking a download and a
//! session against a stand-in engine.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use relay_captions::offline::install::{self, Asset, MODELS};
use relay_captions::offline::segment::{self, Cut, Segmenter, RATE};
use relay_captions::offline::{Offline, NOT_DOWNLOADED};
use relay_captions::session::{Connect, WsRequest};
use relay_core::Net;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("relay-offline-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn tone(seconds: f64) -> Vec<i16> {
    (0..(seconds * RATE as f64) as usize).map(|i| if i % 20 < 10 { 4000 } else { -4000 }).collect()
}

fn quiet(seconds: f64) -> Vec<i16> {
    vec![0; (seconds * RATE as f64) as usize]
}

#[test]
fn silence_says_nothing_and_a_pause_ends_a_line() {
    let mut s = Segmenter::default();
    assert!(s.push(&quiet(3.0)).is_empty());
    assert!(!s.pending());
    let mut cuts = s.push(&tone(2.0));
    assert!(matches!(cuts.as_slice(), [Cut::Partial(_)]));
    cuts = s.push(&quiet(1.0));
    let [.., Cut::Final(line)] = cuts.as_slice() else { panic!("no line: {cuts:?}") };
    // The speech, a little before it and the pause that ended it.
    assert!(line.len() >= 2 * RATE && line.len() < 3 * RATE, "{}", line.len());
    assert!(!s.pending());
}

#[test]
fn a_line_that_never_pauses_is_cut_and_a_stop_commits_the_rest() {
    let mut s = Segmenter::default();
    let cuts = s.push(&tone(20.0));
    let lines: Vec<usize> = cuts.iter().filter_map(|c| if let Cut::Final(l) = c { Some(l.len()) } else { None }).collect();
    assert_eq!(lines.len(), 1);
    assert!(lines[0] <= 12 * RATE && lines[0] >= 9 * RATE, "{}", lines[0]);
    let Some(Cut::Final(rest)) = s.finish() else { panic!("the rest was lost") };
    assert_eq!(rest.len() + lines[0], 20 * RATE);
    assert!(s.finish().is_none());
}

#[test]
fn audio_is_resampled_across_frame_edges_and_written_as_wav() {
    let pcm: Vec<u8> = [3_i16, 10, 20, -3, -10, -20].iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut carry = Vec::new();
    let mut out = segment::to_16k(&mut carry, &pcm[..5]);
    out.extend(segment::to_16k(&mut carry, &pcm[5..]));
    assert_eq!(out, [3, 15, -3, -15]);
    let wav = segment::wav(&out);
    assert_eq!((&wav[..4], &wav[8..12], wav.len()), (&b"RIFF"[..], &b"WAVE"[..], 44 + 8));
    assert_eq!(wav[24..28], 16_000_u32.to_le_bytes());
}

#[test]
fn only_the_engine_program_is_taken_from_a_release() {
    let mut tar = tar::Builder::new(Vec::new());
    for (name, body) in [("rel/README.md", "no"), (&*format!("rel/{}", install::ENGINE_EXE), "engine")] {
        let mut h = tar::Header::new_gnu();
        h.set_size(body.len() as u64);
        h.set_mode(0o755);
        h.set_cksum();
        tar.append_data(&mut h, name, body.as_bytes()).unwrap();
    }
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&tar.into_inner().unwrap()).unwrap();
    assert_eq!(install::extract(false, &gz.finish().unwrap()).as_deref(), Some(&b"engine"[..]));

    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file(format!("rel/{}", install::ENGINE_EXE), zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(b"engine").unwrap();
    assert_eq!(install::extract(true, zip.finish().unwrap().get_ref()).as_deref(), Some(&b"engine"[..]));
    assert_eq!(install::extract(true, b"not a zip"), None);
}

#[test]
fn every_platform_and_model_is_pinned() {
    for (os, arch) in [("linux", "x86_64"), ("linux", "aarch64"), ("macos", "x86_64"), ("macos", "aarch64"), ("windows", "x86_64")] {
        let a = install::engine_asset(os, arch).unwrap();
        assert!(a.url.starts_with("https://") && a.sha256.len() == 64, "{a:?}");
    }
    assert!(install::engine_asset("freebsd", "x86_64").is_none());
    assert!(MODELS.iter().all(|m| m.sha256.len() == 64 && install::model_asset(m).url.starts_with("https://")));
    // Speaker labels come for the same kinds of computer.
    for (os, arch) in [("linux", "x86_64"), ("linux", "aarch64"), ("macos", "x86_64"), ("macos", "aarch64"), ("windows", "x86_64")] {
        let a = install::library_asset(os, arch).unwrap();
        assert!(a.url.starts_with("https://") && a.sha256.len() == 64, "{a:?}");
    }
    assert!(install::library_asset("freebsd", "x86_64").is_none());
    let model = install::diar_model_asset();
    assert!(model.url.starts_with("https://") && model.sha256.len() == 64, "{model:?}");
}

/// Run by hand after changing a pin: fetches every speaker file from where Relay will and checks its sum.
#[tokio::test]
#[ignore = "downloads about 130 MB"]
async fn the_pinned_speaker_files_download() {
    let dir = tmp("pins");
    let mut assets = vec![install::diar_model_asset()];
    for (os, arch) in [("linux", "x86_64"), ("linux", "aarch64"), ("macos", "x86_64"), ("macos", "aarch64"), ("windows", "x86_64")] {
        assets.push(install::library_asset(os, arch).unwrap());
    }
    for asset in assets {
        let got = install::download(&Net::unrouted(), "translation", &asset, &dir.join("file"), install::DIAR_MODEL_SIZE, &|_| {}).await;
        assert_eq!(got, Ok(()), "{}", asset.url);
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn only_an_offline_address_is_asked_who_spoke() {
    let mut url = "offline://parakeet-redux".to_owned();
    relay_captions::offline::ask_speakers(&mut url);
    assert_eq!(url, "offline://parakeet-redux?speakers");
    let mut url = "wss://example.test/".to_owned();
    relay_captions::offline::ask_speakers(&mut url);
    assert_eq!(url, "wss://example.test/");
}

/// Serves `body` to every request.
async fn serve(body: &'static [u8]) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/file", listener.local_addr().unwrap());
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut asked = [0; 1024];
            let _ = socket.read(&mut asked).await;
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = socket.write_all(head.as_bytes()).await;
            let _ = socket.write_all(body).await;
        }
    });
    url
}

#[tokio::test]
async fn a_download_is_kept_only_with_the_right_checksum_and_size() {
    let dir = tmp("download");
    let url = serve(b"hello").await;
    let sum = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
    let to = dir.join("model.gguf");
    let get = |sum: &str, limit| {
        let asset = Asset { url: url.clone(), sha256: sum.to_owned() };
        let to = to.clone();
        async move { install::download(&Net::unrouted(), "translation", &asset, &to, limit, &|_| {}).await }
    };
    assert_eq!(get(&"0".repeat(64), 100).await, Err(install::WRONG_SUM));
    assert_eq!(get(sum, 3).await, Err(install::WRONG_SUM));
    assert!(!to.exists() && !to.with_extension("part").exists());
    assert_eq!(get(sum, 5).await, Ok(()));
    assert_eq!(std::fs::read(&to).unwrap(), b"hello");
}

struct NoRemote;

impl Connect for NoRemote {
    fn open<'a>(&'a self, _req: &'a WsRequest) -> relay_core::future::BoxFuture<'a, Result<relay_captions::session::Conn, String>> {
        Box::pin(async { Err("remote".to_owned()) })
    }
}

fn request(url: &str) -> WsRequest {
    WsRequest { url: url.to_owned(), subprotocols: Vec::new(), headers: Vec::new() }
}

#[tokio::test]
async fn an_offline_session_needs_its_model_and_other_addresses_go_on() {
    let offline = Offline::new(Net::unrouted(), tmp("empty"), Arc::new(NoRemote));
    assert!(!offline.installed("parakeet-redux") && !offline.offline_ready("parakeet-redux"));
    assert_eq!(offline.open(&request("offline://parakeet-redux")).await.err().as_deref(), Some(NOT_DOWNLOADED));
    assert_eq!(offline.open(&request("wss://example.test/")).await.err().as_deref(), Some("remote"));
    assert!(offline.download("nothing").is_err());
}

/// The engine played by a script: it answers `/health` and reads every clip as the same sentence.
#[cfg(unix)]
#[tokio::test]
async fn an_offline_session_turns_audio_into_lines() {
    use relay_captions::session::{Incoming, Outgoing};
    const STAND_IN: &str = r#"#!/usr/bin/env python3
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer
class H(BaseHTTPRequestHandler):
    def reply(self, body):
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        self.reply(b'{"status":"ok"}')
    def do_POST(self):
        got = self.rfile.read(int(self.headers["Content-Length"]))
        self.reply(b'{"text":" grace and peace "}' if b"RIFF" in got else b'{"text":""}')
    def log_message(self, *a):
        pass
HTTPServer(("127.0.0.1", int(sys.argv[sys.argv.index("--port") + 1])), H).serve_forever()
"#;
    let dir = tmp("session");
    let engine = install::engine_path(&dir);
    std::fs::create_dir_all(engine.parent().unwrap()).unwrap();
    std::fs::write(&engine, STAND_IN).unwrap();
    std::fs::set_permissions(&engine, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    sized(&install::model_path(&dir, &MODELS[0]), MODELS[0].size);

    let offline = Offline::new(Net::unrouted(), dir, Arc::new(NoRemote));
    let mut conn = offline.open(&request("offline://parakeet-redux")).await.unwrap();
    // One second of speech at 24 kHz, then nothing: the capture holds silence back.
    let speech: Vec<u8> = (0..24_000).flat_map(|i| if i % 30 < 15 { 4000_i16 } else { -4000 }.to_le_bytes()).collect();
    conn.out.send(Outgoing::Binary(speech.into())).await.unwrap();
    let got = tokio::time::timeout(Duration::from_secs(5), conn.inc.recv()).await.unwrap();
    let Some(Incoming::Text(event)) = got else { panic!("no line") };
    let event: serde_json::Value = serde_json::from_str(&event).unwrap();
    assert_eq!(event, serde_json::json!({"type": "transcript-final", "text": "grace and peace"}));
}

/// The diarizer played by a script: its line reaches the session as a turn, which the transcript reads.
#[cfg(unix)]
#[tokio::test]
async fn an_offline_session_asked_who_spoke_passes_on_the_turns() {
    use relay_captions::session::{Incoming, Outgoing};
    use relay_captions::transcript::{Dialect, Emit, Transcript};
    // The engine only has to say it is well; the diarizer answers the first audio with a turn.
    const ENGINE: &str = r#"#!/usr/bin/env python3
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer
class H(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"{}")
    def log_message(self, *a):
        pass
HTTPServer(("127.0.0.1", int(sys.argv[sys.argv.index("--port") + 1])), H).serve_forever()
"#;
    const DIARIZER: &str = r#"#!/usr/bin/env python3
import sys
if sys.argv[1] == "--diarize" and sys.stdin.buffer.read(2):
    print("junk", flush=True)
    print("1 0.25 0.75", flush=True)
    sys.stdin.buffer.read()
"#;
    let dir = tmp("speakers");
    let script = |path: &std::path::Path, body: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    };
    script(&install::engine_path(&dir), ENGINE);
    script(&dir.join("diarizer"), DIARIZER);
    sized(&install::model_path(&dir, &MODELS[0]), MODELS[0].size);
    sized(&install::diar_model_path(&dir), install::DIAR_MODEL_SIZE);
    std::fs::write(install::library_path(&dir), b"stand-in").unwrap();
    let offline = Offline::new(Net::unrouted(), dir.clone(), Arc::new(NoRemote)).with_diarizer(dir.join("diarizer"));
    assert!(offline.speakers_installed());
    let mut conn = offline.open(&request("offline://parakeet-redux?speakers")).await.unwrap();
    // Silence: the captions have nothing to read, the diarizer still hears it.
    conn.out.send(Outgoing::Binary(vec![0; 48_000].into())).await.unwrap();
    let got = tokio::time::timeout(Duration::from_secs(5), conn.inc.recv()).await.unwrap();
    let Some(Incoming::Text(event)) = got else { panic!("no turn") };
    let mut transcript = Transcript::new(Dialect::Scribe, None, None);
    transcript.sent(1.0, 100.0);
    let (said, fault) = transcript.handle(&serde_json::from_str(&event).unwrap(), 0.0, 0.0);
    let [Emit::Turn(turn)] = said.as_slice() else { panic!("{said:?}") };
    assert!(fault.is_none());
    assert_eq!((turn.speaker.as_str(), turn.start, turn.end), ("speaker_0", 100.25, 100.75));
}

/// Every engine and diarizer running is told its share of the computer, and a closed session gives its share back (#1216).
#[cfg(unix)]
#[tokio::test]
async fn sessions_side_by_side_divide_the_threads() {
    // Both write the threads they were given to a file named after their process.
    const ENGINE: &str = r#"#!/usr/bin/env python3
import os, sys
from http.server import BaseHTTPRequestHandler, HTTPServer
class H(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Length", "2")
        self.end_headers()
        self.wfile.write(b"{}")
    def log_message(self, *a):
        pass
root = os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0])))
with open(os.path.join(root, "engine-threads"), "a") as f:
    f.write(sys.argv[sys.argv.index("--threads") + 1] + "\n")
HTTPServer(("127.0.0.1", int(sys.argv[sys.argv.index("--port") + 1])), H).serve_forever()
"#;
    const DIARIZER: &str = r#"#!/usr/bin/env python3
import os, sys
with open(os.path.join(os.path.dirname(os.path.abspath(sys.argv[0])), "diarizer-threads"), "a") as f:
    f.write(sys.argv[4] + "\n")
sys.stdin.buffer.read()
"#;
    let dir = tmp("threads");
    let script = |path: &std::path::Path, body: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    };
    script(&install::engine_path(&dir), ENGINE);
    script(&dir.join("diarizer"), DIARIZER);
    sized(&install::model_path(&dir, &MODELS[0]), MODELS[0].size);
    sized(&install::diar_model_path(&dir), install::DIAR_MODEL_SIZE);
    std::fs::write(install::library_path(&dir), b"stand-in").unwrap();
    let given = |file: &str| -> Vec<usize> { std::fs::read_to_string(dir.join(file)).unwrap_or_default().lines().map(|l| l.parse().unwrap()).collect() };
    let offline = Offline::new(Net::unrouted(), dir.clone(), Arc::new(NoRemote)).with_diarizer(dir.join("diarizer"));

    let computer = std::thread::available_parallelism().unwrap().get();
    let alone = computer.min(4);
    let first = offline.open(&request("offline://parakeet-redux")).await.unwrap();
    assert_eq!(given("engine-threads"), [alone], "one feed keeps what it always had");
    let second = offline.open(&request("offline://parakeet-redux?speakers")).await.unwrap();
    until("the diarizer started", || given("diarizer-threads").len() == 1).await;
    let beside = (computer / 2).saturating_sub(alone).clamp(2.min(computer), 4);
    assert_eq!(given("engine-threads"), [alone, beside]);
    assert_eq!(given("diarizer-threads"), [(computer / 2).saturating_sub(alone + beside).clamp(1, 4)]);

    drop((first, second));
    let waiting = async {
        loop {
            drop(offline.open(&request("offline://parakeet-redux")).await.unwrap());
            if given("engine-threads").last() == Some(&alone) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await; // allow-sleep: closed sessions end on their own tasks, a moment later
        }
    };
    tokio::time::timeout(Duration::from_secs(5), waiting).await.expect("the threads came back");
}

/// The real engine on real speech, run by hand. `RELAY_OFFLINE_DIR` holds the release archive (`engine.archive`) and the models
/// that are there; `RELAY_OFFLINE_CLIP` is a 16 kHz mono 16-bit WAV.
#[tokio::test]
#[ignore = "needs the engine, a model and a clip on this computer"]
async fn a_real_engine_reads_real_speech() {
    use relay_captions::session::{Incoming, Outgoing};
    let dir = PathBuf::from(std::env::var("RELAY_OFFLINE_DIR").unwrap());
    let zipped = install::engine_asset(std::env::consts::OS, std::env::consts::ARCH).unwrap().url.ends_with(".zip");
    install::unpack(zipped, &dir.join("engine.archive"), &dir).unwrap();
    let wav = std::fs::read(std::env::var("RELAY_OFFLINE_CLIP").unwrap()).unwrap();
    let clip: Vec<i16> = wav[44..].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
    // To the 24 kHz the capture sends.
    let speech: Vec<u8> = (0..clip.len() * 3 / 2).flat_map(|i| clip[i * 2 / 3].to_le_bytes()).collect();
    let offline = Offline::new(Net::unrouted(), dir, Arc::new(NoRemote));
    for model in MODELS.iter().filter(|m| offline.installed(m.id)) {
        let began = std::time::Instant::now();
        let mut conn = offline.open(&request(&format!("offline://{}", model.id))).await.unwrap();
        println!("{}: loaded in {:?}", model.id, began.elapsed());
        for chunk in speech.chunks(4800) {
            conn.out.send(Outgoing::Binary(chunk.to_vec().into())).await.unwrap();
        }
        let mut lines = 0;
        while let Ok(got) = tokio::time::timeout(Duration::from_secs(10), conn.inc.recv()).await {
            let event = match got {
                Some(Incoming::Text(event)) => event,
                Some(Incoming::Closed(why)) => panic!("{} closed: {why:?}", model.id),
                Some(Incoming::Behind(behind)) => {
                    println!("{}: behind {behind}", model.id);
                    continue;
                }
                None => break,
            };
            println!("{}: {event}", model.id);
            lines += usize::from(event.contains("transcript-final"));
        }
        assert!(lines > 0, "{} heard nothing", model.id);
    }
}

/// A file the size the model is meant to be, taking no room on the disk.
fn sized(path: &std::path::Path, size: u64) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::File::create(path).unwrap().set_len(size).unwrap();
}

#[tokio::test]
async fn a_model_cut_short_is_not_installed_and_is_fetched_again() {
    let dir = tmp("short");
    sized(&install::engine_path(&dir), 1);
    let model = install::model_path(&dir, &MODELS[0]);
    let offline = Offline::new(Net::unrouted(), dir.clone(), Arc::new(NoRemote));
    sized(&model, MODELS[0].size - 1);
    assert!(!offline.installed(MODELS[0].id));
    assert_eq!(offline.status()["models"][0]["installed"], false, "so the page offers Download");
    sized(&model, MODELS[0].size);
    assert!(offline.installed(MODELS[0].id));

    // Download fetches a short file again, and leaves a whole one alone.
    let asset = Asset { url: serve(b"hello").await, sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824".to_owned() };
    let small = dir.join("small.gguf");
    std::fs::write(&small, b"he").unwrap();
    for _ in 0..2 {
        assert_eq!(install::ensure(&Net::unrouted(), "translation", &asset, &small, 5, &|_| {}).await, Ok(()));
        assert_eq!(std::fs::read(&small).unwrap(), b"hello");
    }
    std::fs::write(&small, b"HELLO").unwrap();
    assert_eq!(install::ensure(&Net::unrouted(), "translation", &asset, &small, 5, &|_| {}).await, Ok(()));
    assert_eq!(std::fs::read(&small).unwrap(), b"HELLO");
}

/// An engine that says which process it is (`pid` beside the program's folder) and reads every clip as the same words.
#[cfg(unix)]
const PID_ENGINE: &str = r#"#!/usr/bin/env python3
import os, sys
from http.server import BaseHTTPRequestHandler, HTTPServer
class H(BaseHTTPRequestHandler):
    def reply(self, body):
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        self.reply(b'{"status":"ok"}')
    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        self.reply(b'{"text":"the last words"}')
    def log_message(self, *a):
        pass
with open(os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0]))), "pid"), "w") as f:
    f.write(str(os.getpid()))
HTTPServer(("127.0.0.1", int(sys.argv[sys.argv.index("--port") + 1])), H).serve_forever()
"#;

#[cfg(unix)]
fn pid_engine(dir: &std::path::Path) {
    let engine = install::engine_path(dir);
    std::fs::create_dir_all(engine.parent().unwrap()).unwrap();
    std::fs::write(&engine, PID_ENGINE).unwrap();
    std::fs::set_permissions(&engine, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    sized(&install::model_path(dir, &MODELS[0]), MODELS[0].size);
}

#[cfg(unix)]
fn alive(pid: &str) -> bool {
    std::process::Command::new("kill").args(["-0", pid]).stderr(std::process::Stdio::null()).status().unwrap().success()
}

#[cfg(unix)]
async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let waiting = async {
        while !ok() {
            tokio::time::sleep(Duration::from_millis(20)).await; // allow-sleep: the wait between looks at another process
        }
    };
    tokio::time::timeout(Duration::from_secs(5), waiting).await.expect(what);
}

/// One second of speech at 24 kHz, with no pause after it.
#[cfg(unix)]
fn speech() -> Vec<u8> {
    (0..24_000).flat_map(|i| if i % 30 < 15 { 4000_i16 } else { -4000 }.to_le_bytes()).collect()
}

#[cfg(unix)]
#[tokio::test]
async fn stopping_during_speech_reads_the_last_words_and_ends_the_engine() {
    use relay_captions::session::{AudioFeed, Session};
    let dir = tmp("last-words");
    pid_engine(&dir);
    let offline = Arc::new(Offline::new(Net::unrouted(), dir.clone(), Arc::new(NoRemote)));
    let backend = relay_captions::transcribe::Backends::builtin().get("offline").unwrap().clone();
    let spec = (backend.session)(&serde_json::json!({}), "", "ENGLISH");
    let said = Arc::new(std::sync::Mutex::new(Vec::new()));
    let heard = Arc::clone(&said);
    let session = Session::new("transcribe", spec, offline, Arc::new(|_| {}), Arc::new(move |t| heard.lock().unwrap().push(t.to_owned())), Arc::new(|| {}));
    let (audio, feed) = AudioFeed::channel(16);
    session.start(feed);
    until("connected", || session.state() == "connected").await;
    audio.push(speech());
    session.stop().await;
    assert_eq!(*said.lock().unwrap(), ["the last words"]);
    let pid = std::fs::read_to_string(dir.join("pid")).unwrap();
    until("the engine ends with its session", || !alive(&pid)).await;
}

#[cfg(unix)]
#[tokio::test]
async fn the_engine_does_not_outlive_a_killed_relay() {
    const AS_RELAY: &str = "RELAY_TEST_KILLED_RELAY";
    // Run again as the program that is going to be killed: start the engine, then wait to die.
    if let Ok(dir) = std::env::var(AS_RELAY) {
        let offline = Offline::new(Net::unrouted(), PathBuf::from(&dir), Arc::new(NoRemote));
        let _conn = offline.open(&request(&format!("offline://{}", MODELS[0].id))).await.unwrap();
        std::fs::write(PathBuf::from(dir).join("up"), "").unwrap();
        std::future::pending::<()>().await;
    }
    let dir = tmp("killed");
    pid_engine(&dir);
    let mut relay = tokio::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "the_engine_does_not_outlive_a_killed_relay"])
        .env(AS_RELAY, &dir)
        .stdout(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    until("the engine started", || dir.join("up").exists()).await;
    let pid = std::fs::read_to_string(dir.join("pid")).unwrap();
    assert!(alive(&pid));
    relay.kill().await.unwrap();
    until("the engine ends with it", || !alive(&pid)).await;
}
