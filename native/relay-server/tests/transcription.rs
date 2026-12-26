#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Talkback's seam (#680): `core.transcription` as the server gives it, on a real lane tap of the audio bus (the engine's fake sound card), the captions'
//! real backends and a scripted transcription socket. A session of its own opens its own tap, so the captions' capture is untouched.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use relay_audio::{AudioBus, Backing, Channels, Routing};
use relay_auth::{Auth, Cost};
use relay_captions::capture::Consumers;
use relay_captions::clock;
use relay_captions::engine::{Capture, Captions, Parts};
use relay_captions::recorder::Recorder;
use relay_captions::session::{AudioFeed, Conn, Connect, Incoming, Outgoing, WsRequest};
use relay_captions::transcribe::Backends;
use relay_captions::translate::Chat;
use relay_core::caps::{SessionRefused, SessionRequest, Transcription};
use relay_core::future::BoxFuture;
use relay_core::hub::Hub;
use relay_server::captions::ConfigSettings;
use relay_server::modcaps::TranscriptionForModules;
use serde_json::{json, Value};
use tokio::sync::mpsc;

static N: AtomicUsize = AtomicUsize::new(0);

/// A socket that counts the audio sent up it and says a line when told to.
#[derive(Default)]
struct Socket {
    bytes: Arc<AtomicUsize>,
    opened: Arc<AtomicUsize>,
    say: Mutex<Vec<mpsc::Sender<Incoming>>>,
    urls: Mutex<Vec<String>>,
    texts: Arc<Mutex<Vec<String>>>,
    headers: Mutex<Vec<(String, String)>>,
}

impl Connect for Socket {
    fn open<'a>(&'a self, req: &'a WsRequest) -> BoxFuture<'a, Result<Conn, String>> {
        Box::pin(async move {
            self.opened.fetch_add(1, Ordering::SeqCst);
            // Before the address: a test that has seen the address may read the headers.
            self.headers.lock().unwrap().extend(req.headers.clone());
            self.urls.lock().unwrap().push(req.url.clone());
            let (out_tx, mut out_rx) = mpsc::channel::<Outgoing>(64);
            let (inc_tx, inc_rx) = mpsc::channel::<Incoming>(64);
            self.say.lock().unwrap().push(inc_tx);
            let (bytes, texts) = (Arc::clone(&self.bytes), Arc::clone(&self.texts));
            tokio::spawn(async move {
                while let Some(o) = out_rx.recv().await {
                    match o {
                        Outgoing::Binary(b) => {
                            bytes.fetch_add(b.len(), Ordering::SeqCst);
                        }
                        Outgoing::Text(t) => texts.lock().unwrap().push(t),
                    }
                }
            });
            Ok(Conn { out: out_tx, inc: inc_rx })
        })
    }
}

struct NoChat;

impl Chat for NoChat {
    fn complete<'a>(&'a self, _url: &'a str, _key: &'a str, _body: &'a Value) -> BoxFuture<'a, Result<Value, String>> {
        Box::pin(async { Err("no translation here".to_owned()) })
    }
}

struct Idle(Arc<Consumers>);

impl Capture for Idle {
    fn start(&self, _lane: &str, _gate: bool) -> Result<(), String> {
        Ok(())
    }
    fn stop(&self) {}
    fn status(&self) -> Value {
        json!({"running": false})
    }
    fn add_consumer(&self) -> (u64, AudioFeed) {
        self.0.add()
    }
    fn remove_consumer(&self, id: u64) {
        self.0.remove(id);
    }
}

struct Rig {
    dir: PathBuf,
    bus: Arc<AudioBus>,
    socket: Arc<Socket>,
    seam: TranscriptionForModules,
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn rig(config: Value) -> Rig {
    let dir = std::env::temp_dir().join(format!("relay-transcription-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), config.to_string()).unwrap();
    let auth = Auth::open(&dir.join("relay.db"), Cost::fast()).await.unwrap();
    let cfg = Arc::new(relay_config::Settings::new(&dir.join("config.json")));
    let store = Arc::new(relay_server::audio::ConfigStore(Arc::clone(&cfg)));
    let channels = Channels::new(auth.pool().clone());
    let routing = Routing::new(std::sync::Arc::clone(&channels), auth.pool().clone());
    let bus = AudioBus::new(Backing::fake(), store, channels, routing);
    let settings = Arc::new(ConfigSettings::new(Arc::clone(&cfg), dir.clone()));
    let socket = Arc::new(Socket::default());
    let captions = Captions::new(Parts {
        hub: Hub::with(relay_captions::redact::factory(), Box::new(clock::wall)),
        settings: std::sync::Arc::clone(&settings) as _,
        capture: Arc::new(Idle(Consumers::new())),
        chat: Arc::new(NoChat),
        connect: std::sync::Arc::clone(&socket) as _,
        outside: relay_server::captions::ServerOutside::new(None, None),
        backends: Backends::builtin(),
        recorder: Recorder::new(clock::wall, clock::relay_zone),
    });
    let seam = TranscriptionForModules::new(Arc::clone(&bus), settings, captions, std::sync::Arc::clone(&socket) as _);
    Rig { dir, bus, socket, seam }
}

fn request(lane: usize, backend: &str, language: &str, lines: &Arc<Mutex<Vec<String>>>, deltas: &Arc<Mutex<Vec<String>>>) -> SessionRequest {
    let (l, d) = (Arc::clone(lines), Arc::clone(deltas));
    SessionRequest { name: "talkback".to_owned(), lane, backend: backend.to_owned(), language: language.to_owned(), on_delta: Arc::new(move |t| d.lock().unwrap().push(t.to_owned())), on_final: Arc::new(move |t| l.lock().unwrap().push(t.to_owned())), on_turn: None, on_merge: None, on_audio: None }
}

fn refused(r: Result<impl Sized, SessionRefused>) -> (&'static str, String) {
    let e = r.err().expect("refused");
    (e.key, e.message)
}

async fn until(secs: f64, mut cond: impl FnMut() -> bool) -> bool {
    let end = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
    while tokio::time::Instant::now() < end {
        if cond() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    cond()
}

fn lanes_config() -> Value {
    json!({"enabled": true, "lanes": [{"lane": 4, "name": "Room", "source": "portaudio", "device": "Fake Mic", "channel": 0}, {"lane": 3, "name": "Talkback", "source": "portaudio", "device": "Fake Mic", "channel": 0}], "outputs": [], "matrix": []})
}

#[tokio::test(flavor = "multi_thread")]
async fn the_page_lists_what_to_pick_from() {
    let r = rig(json!({"vercel_api_key": "vk_1", "audio_bus": {"lanes": [{"lane": 4, "name": "Room"}, {"lane": 3, "name": "Talkback"}, {"junk": 1}]}})).await;
    let env = r.seam.environment();
    assert_eq!(env["lanes"], json!([{"lane": 3, "name": "Talkback"}, {"lane": 4, "name": "Room"}]), "the lanes, in order, with what is not a lane left out");
    assert_eq!((env["max_lane"].clone(), env["bus_running"].clone(), env["main_backend"].clone(), env["source_language"].clone()), (json!(32), json!(false), json!("scribe"), json!("ENGLISH")));
    let backends: BTreeMap<String, bool> = env["backends"].as_array().unwrap().iter().map(|b| (b["id"].as_str().unwrap().to_owned(), b["available"].as_bool().unwrap())).collect();
    assert_eq!(backends, BTreeMap::from([("elevenlabs".to_owned(), false), ("offline".to_owned(), true), ("openai".to_owned(), false), ("openrouter".to_owned(), false), ("scribe".to_owned(), true)]), "a backend is available when its key is saved, or needs none");
    assert_eq!(r.seam.main_billed(), json!({"running": false, "audio_s": 0.0, "cost_usd": null}), "the captions have streamed nothing");
    assert!(!r.seam.demo());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backend_without_its_key_is_refused_or_falls_back() {
    let r = rig(json!({})).await;
    let (key, message) = refused(r.seam.plan("", ""));
    assert_eq!((key, message.as_str()), ("no_vercel_key", "No Vercel AI Gateway API key set. Add one in the admin panel, or pick OpenAI to transcribe."), "the captions' backend wants a key it lacks");
    assert_eq!(refused(r.seam.plan("openai", "")).0, "no_key");
    let (key, message) = refused(r.seam.plan("openrouter", ""));
    assert_eq!((key, message.as_str()), ("no_openrouter_key", "No OpenRouter API key set. Add one in the admin panel, or pick another way to transcribe."));
    let r = rig(json!({"openai_api_key": "sk-1"})).await;
    let planned = r.seam.plan("", "").unwrap();
    assert_eq!(planned["label"], json!("OpenAI"), "with only an OpenAI key, OpenAI runs");
    assert!(planned["warning"].as_str().unwrap().contains("needs a Vercel AI Gateway key"), "and says why: {planned}");
    let r = rig(json!({"vercel_api_key": "vk_1", "openai_api_key": "sk-1"})).await;
    assert_eq!(r.seam.plan("scribe", "").unwrap()["warning"], Value::Null, "the backend that was chosen has no warning");
    assert_eq!(r.seam.plan("nowhere", "").unwrap()["warning"].as_str().unwrap(), "The transcription backend \"nowhere\" is not installed or switched on, so OpenAI is used.", "an unknown backend falls back");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lane_that_cannot_be_opened_is_the_taps_sentence() {
    let r = rig(json!({"vercel_api_key": "vk_1"})).await;
    let (none, deltas) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let (key, message) = refused(r.seam.open(request(3, "", "", &none, &deltas)).await);
    assert_eq!(key, "capture");
    assert_eq!(message, "The audio bus is not running, so there is no talkback mic to listen to. Set up the audio bus first.");
    assert_eq!(r.socket.opened.load(Ordering::SeqCst), 0, "no session was opened");
    assert_eq!(refused(rig(json!({})).await.seam.open(request(3, "", "", &none, &deltas)).await).0, "no_vercel_key", "a missing key comes before the lane");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lane_tap_feeds_a_session_of_its_own() {
    let r = rig(json!({"vercel_api_key": "vk_1", "audio_bus": {"lanes": [{"lane": 3, "name": "Talkback"}]}})).await;
    r.bus.apply(&lanes_config()).await;
    assert!(r.bus.running());
    assert_eq!(r.seam.environment()["bus_running"], json!(true));
    let (lines, deltas) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let session = r.seam.open(request(3, "", "", &lines, &deltas)).await.expect("opens");
    assert_eq!((session.language(), session.backend()["id"].clone(), session.backend()["warning"].clone()), ("ENGLISH".to_owned(), json!("scribe"), Value::Null));
    assert_eq!(session.backend()["price_per_hour"], json!(0.39), "the price of the backend it runs on");
    assert!(until(4.0, || !r.socket.urls.lock().unwrap().is_empty()).await, "it connects");
    assert!(r.socket.urls.lock().unwrap()[0].contains("scribe-v2-realtime"), "it connected to the backend's own address");

    // the room's sound reaches the session: the sound card is simulated, so time is moved here
    let fake = std::sync::Arc::clone(r.bus.fake().expect("a fake sound card"));
    let heard = until(8.0, || {
        fake.advance(0.1);
        r.socket.bytes.load(Ordering::SeqCst) > 0
    })
    .await;
    assert!(heard, "audio of the lane went up the socket");
    assert_eq!(session.state().0, "connected");
    assert!(session.audio()["running"].as_bool().unwrap(), "the tap is running");
    assert!(session.health()["audio_s"].as_f64().unwrap() > 0.0, "and is counted, for the cost");
    assert!(session.health()["cost_usd"].as_f64().is_some(), "with a price, the cost");

    // what the service says arrives at the callbacks and nowhere else
    let say = r.socket.say.lock().unwrap().last().cloned().unwrap();
    say.send(Incoming::Text(json!({"type": "transcript-final", "text": "Camera two, tight on the pastor."}).to_string())).await.unwrap();
    assert!(until(4.0, || !lines.lock().unwrap().is_empty()).await, "a line is told");
    assert_eq!(lines.lock().unwrap().clone(), ["Camera two, tight on the pastor."]);

    session.stop().await;
    assert!(!session.audio()["running"].as_bool().unwrap(), "stopping closes the tap");
    assert_eq!(session.state().0, "idle");
    let after = r.socket.bytes.load(Ordering::SeqCst);
    fake.advance(0.5);
    tokio::time::sleep(Duration::from_millis(100)).await; // allow-sleep: shows that no more audio arrives
    assert_eq!(r.socket.bytes.load(Ordering::SeqCst), after, "nothing more is sent once it is stopped");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_module_that_asks_hears_the_lane_too_and_only_while_the_session_runs() {
    let r = rig(json!({"vercel_api_key": "vk_1", "audio_bus": {"lanes": [{"lane": 3, "name": "Talkback"}]}})).await;
    r.bus.apply(&lanes_config()).await;
    let (lines, deltas) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let heard: Arc<Mutex<Vec<(usize, f64)>>> = Arc::new(Mutex::new(Vec::new()));
    let mut asked = request(3, "", "", &lines, &deltas);
    let sink = Arc::clone(&heard);
    asked.on_audio = Some(Arc::new(move |pcm, began| sink.lock().unwrap().push((pcm.len(), began))));
    let session = r.seam.open(asked).await.expect("opens");
    let fake = std::sync::Arc::clone(r.bus.fake().expect("a fake sound card"));
    let before = clock::wall();
    assert!(
        until(8.0, || {
            fake.advance(0.1);
            heard.lock().unwrap().iter().map(|h| h.0).sum::<usize>() > relay_core::caps::AUDIO_RATE as usize / 10
        })
        .await,
        "the module is given the lane's audio"
    );
    assert!(r.socket.bytes.load(Ordering::SeqCst) > 0 || until(4.0, || r.socket.bytes.load(Ordering::SeqCst) > 0).await, "and the transcription still hears it too");
    let first = heard.lock().unwrap()[0];
    assert!(first.1 > before - 2.0 && first.1 <= clock::wall(), "a chunk says when it began, on the wall clock: {first:?}");
    session.stop().await;
    let after = heard.lock().unwrap().len();
    fake.advance(0.5);
    tokio::time::sleep(Duration::from_millis(100)).await; // allow-sleep: shows that no more audio is told once the session is stopped
    assert_eq!(heard.lock().unwrap().len(), after, "nothing more is told once it is stopped");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backend_and_language_of_its_own_win() {
    let r = rig(json!({"openai_api_key": "sk-1", "vercel_api_key": "vk_1"})).await;
    r.bus.apply(&lanes_config()).await;
    let (lines, deltas) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let session = r.seam.open(request(4, "openai", "ENGLISH", &lines, &deltas)).await.expect("opens");
    assert_eq!((session.backend()["id"].clone(), session.language()), (json!("openai"), "ENGLISH".to_owned()));
    assert!(until(4.0, || !r.socket.urls.lock().unwrap().is_empty()).await, "it connects");
    assert!(r.socket.urls.lock().unwrap()[0].starts_with("wss://api.openai.com/"), "{:?}", r.socket.urls.lock().unwrap());
    session.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_lanes_are_two_sessions_each_on_its_own_tap_and_socket() {
    // Two Talkback lanes (#842) on two bus lanes: each opens a tap, a connection and a session of its own, hears only its own lane, and stopping one leaves the other.
    let r = rig(json!({"vercel_api_key": "vk_1", "audio_bus": {"lanes": [{"lane": 3, "name": "Talkback"}, {"lane": 4, "name": "Room"}]}})).await;
    r.bus.apply(&lanes_config()).await;
    let (production, audio) = ((Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new()))), (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new()))));
    let one = r.seam.open(request(3, "", "", &production.0, &production.1)).await.expect("the first lane opens");
    assert!(until(4.0, || r.socket.say.lock().unwrap().len() == 1).await, "the first session connects");
    let two = r.seam.open(request(4, "", "", &audio.0, &audio.1)).await.expect("the second lane opens on its own tap");
    assert!(until(4.0, || r.socket.say.lock().unwrap().len() == 2).await, "each session connects: {:?}", r.socket.urls.lock().unwrap());
    assert!(one.audio()["running"].as_bool().unwrap() && two.audio()["running"].as_bool().unwrap(), "two taps are running");

    let fake = std::sync::Arc::clone(r.bus.fake().expect("a fake sound card"));
    assert!(until(8.0, || { fake.advance(0.1); one.health()["audio_s"].as_f64().unwrap_or(0.0) > 0.0 && two.health()["audio_s"].as_f64().unwrap_or(0.0) > 0.0 }).await, "audio of both lanes is counted, each for its own session");

    // what one socket says reaches only the lane it belongs to
    let says = r.socket.say.lock().unwrap().clone();
    says[0].send(Incoming::Text(json!({"type": "transcript-final", "text": "Camera two, tight."}).to_string())).await.unwrap();
    says[1].send(Incoming::Text(json!({"type": "transcript-final", "text": "Mic five is hot."}).to_string())).await.unwrap();
    assert!(until(4.0, || !production.0.lock().unwrap().is_empty() && !audio.0.lock().unwrap().is_empty()).await, "both lanes tell their line");
    assert_eq!((production.0.lock().unwrap().clone(), audio.0.lock().unwrap().clone()), (vec!["Camera two, tight.".to_owned()], vec!["Mic five is hot.".to_owned()]), "each transcript is its own");

    // stopping one closes its tap and leaves the other listening
    one.stop().await;
    assert!(!one.audio()["running"].as_bool().unwrap(), "the first tap is closed");
    assert!(two.audio()["running"].as_bool().unwrap(), "the second is still open");
    let before = two.health()["audio_s"].as_f64().unwrap();
    assert!(until(8.0, || { fake.advance(0.1); two.health()["audio_s"].as_f64().unwrap() > before }).await, "and still hears");
    says[1].send(Incoming::Text(json!({"type": "transcript-final", "text": "Still here."}).to_string())).await.unwrap();
    assert!(until(4.0, || audio.0.lock().unwrap().len() == 2).await, "and still tells its text");
    assert_eq!(production.0.lock().unwrap().len(), 1, "nothing more reaches the lane that stopped");
    two.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backend_that_tells_voices_apart_reports_turns_and_merges_through_the_seam() {
    // #876: ElevenLabs Scribe v3 Live, from the lane tap to the callbacks, with only the socket scripted.
    let r = rig(json!({"elevenlabs_api_key": "el_1", "audio_bus": {"lanes": [{"lane": 3, "name": "Talkback"}]}})).await;
    r.bus.apply(&lanes_config()).await;
    let (lines, deltas) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let turns = Arc::new(Mutex::new(Vec::new()));
    let merges = Arc::new(Mutex::new(Vec::new()));
    let mut asked = request(3, "elevenlabs", "", &lines, &deltas);
    let (t, m) = (Arc::clone(&turns), Arc::clone(&merges));
    asked.on_turn = Some(Arc::new(move |turn| t.lock().unwrap().push(turn)));
    asked.on_merge = Some(Arc::new(move |from, into| m.lock().unwrap().push((from.to_owned(), into.to_owned()))));
    let before = clock::wall();
    let session = r.seam.open(asked).await.expect("opens");
    assert_eq!(session.backend()["price_per_hour"], json!(0.22));
    assert!(until(4.0, || !r.socket.urls.lock().unwrap().is_empty()).await, "it connects");
    let url = r.socket.urls.lock().unwrap()[0].clone();
    assert!(url.starts_with("wss://api.elevenlabs.io/v1/speech-to-text/realtime?model_id=scribe_v3_live&") && url.ends_with("&diarize=true"), "{url}");
    assert_eq!(r.socket.headers.lock().unwrap().clone(), [("xi-api-key".to_owned(), "el_1".to_owned())], "the key goes in a header, never the address");

    let fake = std::sync::Arc::clone(r.bus.fake().expect("a fake sound card"));
    assert!(until(8.0, || { fake.advance(0.1); !r.socket.texts.lock().unwrap().is_empty() }).await, "audio goes up");
    let first: Value = serde_json::from_str(&r.socket.texts.lock().unwrap()[0]).unwrap();
    assert_eq!((first["message_type"].clone(), first["sample_rate"].clone(), first["commit"].clone()), (json!("input_audio_chunk"), json!(24000), json!(false)), "and there is no hello first");
    assert!(first["audio_base_64"].as_str().is_some_and(|a| !a.is_empty()));

    let say = r.socket.say.lock().unwrap().last().cloned().unwrap();
    let send = |v: Value| say.send(Incoming::Text(v.to_string()));
    send(json!({"message_type": "committed_transcript", "segment_index": 0, "text": "Camera two. Copy."})).await.unwrap();
    let word = |text: &str, who: &str, start: f64| json!({"type": "word", "text": text, "speaker_id": who, "start": start, "end": start + 0.1, "logprob": 0.0});
    send(json!({"message_type": "diarized_transcript", "segment_index": 0, "words": [word("Camera", "speaker_0", 0.0), word("two.", "speaker_0", 0.1), word("Copy.", "speaker_1", 0.2)]})).await.unwrap();
    send(json!({"message_type": "speakers_merged", "from_speaker_id": "speaker_1", "to_speaker_id": "speaker_0"})).await.unwrap();
    assert!(until(4.0, || !merges.lock().unwrap().is_empty()).await, "the merge is told");
    assert_eq!(lines.lock().unwrap().clone(), ["Camera two. Copy."]);
    let told: Vec<relay_core::caps::Turn> = turns.lock().unwrap().clone();
    assert_eq!(told.iter().map(|t| t.speaker.as_str()).collect::<Vec<_>>(), ["speaker_0", "speaker_1"], "one turn for each run of a voice");
    assert!(told[0].start > before - 2.0 && told[0].start <= told[0].end && told[0].end <= clock::wall() + 1.0, "on the wall clock: {told:?}");
    assert_eq!(merges.lock().unwrap().clone(), [("speaker_1".to_owned(), "speaker_0".to_owned())]);
    session.stop().await;
}
