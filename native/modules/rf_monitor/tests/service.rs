#![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "a test panics to fail")]
//! The RF monitor (#360) against a radio played on this computer: a fake tuner that hands over synthetic IQ with a
//! carrier wherever a test puts one. Everything above the USB stack is the real code: the reader thread, the levels, the
//! dropout watch, the alert button, sweeps, baselines and clips.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use relay_core::caps::{AlertButtons, AlertButtonsCap, CrewNotify, CrewPosition, PositionCheck, WirelessReadings, ALERT_BUTTONS, CREW_NOTIFY, CREW_POSITION, WIRELESS_READINGS};
use relay_core::store::PlainStore;
use relay_core::{Config, Host, Module, Shutdown};
use relay_module_rf_monitor::reader::{Device, Opener, Radio};
use relay_module_rf_monitor::service::Service;
use relay_module_rf_monitor::store::Store;
use relay_module_rf_monitor::{widgets, RfMonitor};
use relay_rf::rtltcp::Tunable;
use relay_rf::{dsp, IqSource};
use serde_json::{json, Value};
use tower::ServiceExt;

/// Carriers on the air: (frequency Hz, amplitude). A test turns them on and off.
type Air = Arc<Mutex<Vec<(f64, f32)>>>;

struct Fake {
    air: Air,
    lost: Arc<AtomicBool>,
    center: u32,
    rate: u32,
    gain: Arc<Mutex<Option<i32>>>,
}

impl IqSource for Fake {
    fn tune(&mut self, hz: u32) -> Result<(), String> {
        self.center = hz;
        Ok(())
    }
    fn read(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        if self.lost.load(Ordering::Relaxed) {
            return Err("The device was unplugged".to_owned());
        }
        let tones: Vec<(f64, f32)> = self.air.lock().unwrap().iter().map(|(hz, a)| (hz - f64::from(self.center), *a)).collect();
        buf.copy_from_slice(&dsp::synth(self.rate, &tones, buf.len() / 2, 0.05));
        Ok(buf.len())
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
}

impl Tunable for Fake {
    fn set_rate(&mut self, hz: u32) -> Result<(), String> {
        self.rate = hz;
        Ok(())
    }
    fn set_gain(&mut self, manual: bool, tenth_db: i32) -> Result<(), String> {
        *self.gain.lock().unwrap() = manual.then_some(tenth_db);
        Ok(())
    }
    fn set_ppm(&mut self, _ppm: i32) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Default)]
struct Board(Mutex<Vec<String>>);

impl AlertButtons for Board {
    fn buttons(&self) -> Vec<(String, String)> {
        vec![("b1".to_owned(), "rf".to_owned())]
    }
    fn is_on(&self, _id: &str) -> bool {
        self.0.lock().unwrap().last().is_some_and(|l| l == "press")
    }
    fn exists(&self, id: &str) -> bool {
        id == "b1"
    }
    fn press(&self, _id: &str, _by: &str) -> bool {
        self.0.lock().unwrap().push("press".to_owned());
        true
    }
    fn cancel(&self, _id: &str) -> bool {
        self.0.lock().unwrap().push("cancel".to_owned());
        true
    }
}

struct Rig {
    host: Host,
    module: RfMonitor,
    air: Air,
    /// Set, the SDR fails every read, as one that was pulled out does.
    lost: Arc<AtomicBool>,
    gain: Arc<Mutex<Option<i32>>>,
    board: Arc<Board>,
    dir: PathBuf,
}

impl Rig {
    fn service(&self) -> &Arc<Service> {
        self.module.service().unwrap()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A host with the alert button, a roster of two mics at 518.425 and 521.1 MHz on one SDR that is there, and the first
/// carrier on the air. `extra` is merged over the settings.
fn rig(extra: &Value, plugged_in: bool) -> Rig {
    rig_on(None, extra, plugged_in)
}

/// [`rig`] with the settings kept in `store` in place of a config file.
fn rig_on(store: Option<Arc<relay_core::testkit::Store>>, extra: &Value, plugged_in: bool) -> Rig {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!("relay-rf-monitor-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.json"), "{}").unwrap();
    let config = Arc::new(Config::load(Path::new(&dir.join("config.json"))).unwrap());
    let host = Host::new(Shutdown::new());
    let host = match store {
        Some(store) => host.with_store(store),
        None => host.with_store(Arc::new(PlainStore(Arc::clone(&config)))),
    };
    let board = Arc::new(Board::default());
    let cap: Arc<dyn AlertButtons> = Arc::clone(&board) as Arc<dyn AlertButtons>;
    host.provide("core", ALERT_BUTTONS, Arc::new(AlertButtonsCap(cap)));

    let air: Air = Arc::new(Mutex::new(vec![(518_425_000.0, 0.4), (521_100_000.0, 0.3)]));
    let gain = Arc::new(Mutex::new(None));
    let lost = Arc::new(AtomicBool::new(false));
    let (a, g, l) = (Arc::clone(&air), Arc::clone(&gain), Arc::clone(&lost));
    let open: Opener = Arc::new(move |_: &Device| -> Result<Box<dyn Radio>, String> {
        if plugged_in {
            Ok(Box::new(Fake { air: Arc::clone(&a), lost: Arc::clone(&l), center: 0, rate: 2_400_000, gain: Arc::clone(&g) }))
        } else {
            Err("No SDR found".to_owned())
        }
    });
    let mut settings = json!({
        "devices": [{"id": "d1", "name": "Roof"}],
        "mics": [{"id": "m1", "name": "Pastor", "mhz": 518.425, "device": "d1"}, {"id": "m2", "name": "Choir", "mhz": 521.1, "device": "d1"}],
        "dropout_s": 1, "margin_db": 10, "button": "RF", "band": {"start_mhz": 515.0, "stop_mhz": 525.0},
    });
    settings.as_object_mut().unwrap().extend(extra.as_object().cloned().unwrap_or_default());
    host.replace_settings("rf_monitor", &settings).unwrap();

    // The module's own constructor makes the service with the USB opener; a test needs the fake, so it builds the service
    // the way `attach` does and lets the module hold it.
    let module = RfMonitor::new();
    let service = Service::with_parts(host.clone(), open, Store::new(dir.join("rf")));
    module.use_service(service);
    Rig { host, module, air, lost, gain, board, dir }
}

/// Wait for `f` to be true. Polls; a wait is only ever the time a thread or a tick takes.
async fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(20)).await; // allow-sleep: poll the reader thread and the tick
    }
}

fn mic<'a>(view: &'a Value, id: &str) -> &'a Value {
    view["mics"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap()
}

#[tokio::test]
async fn levels_are_read_per_mic_and_a_mic_that_goes_quiet_drops_out_flashes_the_button_and_keeps_a_clip() {
    let rig = rig(&json!({}), true);
    let told: Arc<Mutex<Vec<String>>> = Arc::default();
    let kept = Arc::clone(&told);
    let timeline = relay_core::timeline::Timeline(Box::new(move |e| kept.lock().unwrap().push(e.summary)));
    rig.host.provide("core", relay_core::timeline::TIMELINE, Arc::new(timeline));
    let service = Arc::clone(rig.service());
    service.start();

    until("both mics to read", || {
        let v = service.view();
        mic(&v, "m1")["status"] == "on" && mic(&v, "m2")["status"] == "on"
    })
    .await;
    let v = service.view();
    let (a, b) = (mic(&v, "m1")["over"].as_f64().unwrap(), mic(&v, "m2")["over"].as_f64().unwrap());
    assert!(a > 25.0 && b > 20.0 && a > b + 1.0, "0.4 reads stronger than 0.3: {a} {b}");
    assert_eq!(v["devices"][0]["state"], "reading");
    until("the watch to have heard the pastor", || mic(&service.view(), "m1")["heard"] == true).await;
    assert!(rig.board.0.lock().unwrap().is_empty(), "nothing is wrong yet");
    assert_eq!(rig.module.health().detail, "Reading.");

    // The pastor's mic is switched off.
    rig.air.lock().unwrap().retain(|(hz, _)| *hz > 520e6);
    until("the dropout", || service.view()["events"].as_array().unwrap().iter().any(|e| e["kind"] == "dropout")).await;
    let v = service.view();
    assert_eq!(mic(&v, "m1")["status"], "dropout");
    assert_eq!(mic(&v, "m2")["status"], "on", "the choir mic is untouched");
    assert!(v["events"][0]["text"].as_str().unwrap().contains("Pastor has dropped out"));
    until("the button", || *rig.board.0.lock().unwrap() == ["press"]).await;
    assert_eq!(rig.module.health().detail, "A mic has dropped out.");
    assert!(told.lock().unwrap().iter().any(|s| s.contains("Pastor has dropped out")), "and in the timeline");

    // A clip of the raw samples was kept for it, with its description.
    let t = Instant::now();
    while service.store().clips().await.is_empty() {
        assert!(t.elapsed() < Duration::from_secs(10), "timed out waiting for the clip");
        tokio::time::sleep(Duration::from_millis(20)).await; // allow-sleep: poll for the capture task
    }
    let clips = service.store().clips().await;
    assert_eq!(clips.len(), 1, "one clip for one dropout, however long it lasts");
    assert_eq!(clips[0]["mic"], "Pastor");
    assert!(clips[0]["bytes"].as_u64().unwrap() > 4_000_000, "a second of IQ and what came before it");
    let path = service.store().clip_path(clips[0]["id"].as_str().unwrap()).unwrap();
    assert_eq!(std::fs::metadata(path).unwrap().len(), clips[0]["bytes"].as_u64().unwrap());

    // It comes back: the alarm ends and the button is cancelled.
    rig.air.lock().unwrap().push((518_425_000.0, 0.4));
    until("the mic to be back", || mic(&service.view(), "m1")["status"] == "on").await;
    until("the button to be cancelled", || *rig.board.0.lock().unwrap() == ["press", "cancel"]).await;
    assert!(service.view()["events"].as_array().unwrap().iter().any(|e| e["kind"] == "back"));
    service.stop().await;
}

/// #1159: the alarm comes seconds after the mic goes, and the clip must still hold the moment it went.
#[tokio::test]
async fn a_clip_holds_the_moment_the_mic_went_quiet_however_long_the_alarm_waits() {
    let rig = rig(&json!({"dropout_s": 6}), true);
    let service = Arc::clone(rig.service());
    service.start();
    until("the watch to have heard the pastor", || mic(&service.view(), "m1")["heard"] == true).await;
    rig.air.lock().unwrap().retain(|(hz, _)| *hz > 520e6);
    until("the dropout", || service.view()["events"].as_array().unwrap().iter().any(|e| e["kind"] == "dropout")).await;
    let t = Instant::now();
    while service.store().clips().await.is_empty() {
        assert!(t.elapsed() < Duration::from_secs(10), "timed out waiting for the clip");
        tokio::time::sleep(Duration::from_millis(20)).await; // allow-sleep: poll for the capture task
    }
    let clip = service.store().clips().await[0].clone();
    let iq = std::fs::read(service.store().clip_path(clip["id"].as_str().unwrap()).unwrap()).unwrap();
    let before = usize::try_from(clip["before_bytes"].as_u64().unwrap()).unwrap();
    let center = u32::try_from(clip["center_hz"].as_u64().unwrap()).unwrap();
    // One reading is 4096 x 16 samples of two bytes.
    let readings = iq[..before].as_chunks::<{ 4096 * 16 * 2 }>().0;
    let there: Vec<bool> = readings.iter().map(|r| relay_rf::mics::measure(&dsp::power_spectrum(r, 4096), 2_400_000, center, 518_425_000.0).over() > 20.0).collect();
    assert!(there[0] && !there[there.len() - 1], "it starts with the carrier and ends without: {there:?}");
    service.stop().await;
}

#[tokio::test]
async fn a_mic_that_was_never_on_is_not_a_dropout_and_alerts_can_be_switched_off() {
    let rig = rig(&json!({"alerts_on": false}), true);
    let service = Arc::clone(rig.service());
    rig.air.lock().unwrap().clear();
    service.start();
    until("a reading", || mic(&service.view(), "m1")["over"].is_number()).await;
    assert_eq!(mic(&service.view(), "m1")["status"], "off");
    rig.air.lock().unwrap().push((518_425_000.0, 0.4));
    until("the mic", || mic(&service.view(), "m1")["status"] == "on").await;
    rig.air.lock().unwrap().clear();
    until("it to be quiet", || mic(&service.view(), "m1")["status"] != "on").await;
    tokio::time::sleep(Duration::from_millis(1800)).await; // allow-sleep: shows no dropout arrives while alerts are off, which takes the dropout time to be sure of
    assert!(service.view()["events"].as_array().unwrap().is_empty());
    assert!(rig.board.0.lock().unwrap().is_empty());
    service.stop().await;
}

#[tokio::test]
async fn an_sdr_that_is_not_there_is_said_plainly_and_is_not_a_dropout() {
    let rig = rig(&json!({}), false);
    let service = Arc::clone(rig.service());
    service.start();
    until("the failure", || service.view()["devices"][0]["state"] == "failed").await;
    let v = service.view();
    assert_eq!(v["devices"][0]["detail"], "No SDR found. Plug in an RTL-SDR dongle.");
    assert_eq!(mic(&v, "m1")["status"], "nosignal");
    assert_eq!(rig.module.health().detail, "No SDR found. Plug in an RTL-SDR dongle.");
    assert_eq!(service.test()["ok"], false);
    assert!(service.sweep(None, None).await.is_err());
    assert!(rig.board.0.lock().unwrap().is_empty());
    service.stop().await;
}

#[tokio::test]
async fn a_sweep_finds_the_carriers_and_suggests_channels_that_keep_clear_of_them_and_of_the_mics() {
    let rig = rig(&json!({}), true);
    let service = Arc::clone(rig.service());
    rig.air.lock().unwrap().push((523_300_000.0, 0.5)); // a carrier that is not on the roster
    service.start();
    until("the SDR", || service.view()["devices"][0]["state"] == "reading").await;

    assert!(service.clean_frequencies(4, 400.0, 100.0).is_err(), "nothing to pick from before a sweep");
    let swept = service.sweep(None, None).await.unwrap();
    let peaks: Vec<f64> = swept["peaks"].as_array().unwrap().iter().map(|p| p["mhz"].as_f64().unwrap()).collect();
    for want in [518.425, 521.1, 523.3] {
        assert!(peaks.iter().any(|p| (p - want).abs() < 0.05), "{want} in {peaks:?}");
    }
    let strangers: Vec<f64> = swept["strangers"].as_array().unwrap().iter().map(|p| p["mhz"].as_f64().unwrap()).collect();
    assert_eq!(strangers.len(), 1, "only the carrier nobody expects: {strangers:?}");
    assert!((strangers[0] - 523.3).abs() < 0.05);
    assert!(swept["points"].as_array().unwrap().len() > 300 && swept["seconds"].as_f64().unwrap() >= 0.0);
    assert_eq!(service.last_sweep()["at"], swept["at"], "a page opened later sees it");

    let clean = service.clean_frequencies(4, 400.0, 100.0).unwrap();
    let picked: Vec<f64> = clean["mhz"].as_array().unwrap().iter().map(|f| f.as_f64().unwrap()).collect();
    assert_eq!(picked.len(), 4, "{picked:?}");
    for f in &picked {
        for taken in [518.425, 521.1, 523.3] {
            assert!((f - taken).abs() >= 0.2, "{f} is on top of {taken}");
        }
    }
    service.stop().await;
}

#[tokio::test]
async fn a_baseline_remembers_the_room_and_a_new_carrier_stands_out_against_it() {
    let rig = rig(&json!({}), true);
    let service = Arc::clone(rig.service());
    service.start();
    until("the SDR", || service.view()["devices"][0]["state"] == "reading").await;
    assert!(service.save_baseline("Main room").await.is_err(), "no sweep to keep yet");
    service.sweep(None, None).await.unwrap();
    assert!(service.save_baseline("  ").await.is_err(), "a baseline needs a name");
    let saved = service.save_baseline("Main room").await.unwrap();
    let id = saved["id"].as_str().unwrap().to_owned();
    assert_eq!(service.store().baselines().await[0]["name"], "Main room");

    // The same room again: nothing is new. Then a transmitter turns up.
    service.sweep(None, None).await.unwrap();
    assert!(service.compare(&id).await.unwrap()["new"].as_array().unwrap().is_empty());
    rig.air.lock().unwrap().push((516_800_000.0, 0.5));
    service.sweep(None, None).await.unwrap();
    let found = service.compare(&id).await.unwrap();
    let at: Vec<f64> = found["new"].as_array().unwrap().iter().map(|n| n["mhz"].as_f64().unwrap()).collect();
    assert_eq!(at.len(), 1, "{found}");
    assert!((at[0] - 516.8).abs() < 0.05);
    assert!(service.compare("nope").await.is_err());
    assert!(service.store().delete_baseline(&id).await);
    service.stop().await;
}

#[tokio::test]
async fn the_pre_service_check_says_which_mics_have_a_carrier() {
    let rig = rig(&json!({}), true);
    let service = Arc::clone(rig.service());
    service.start();
    rig.air.lock().unwrap().retain(|(hz, _)| *hz < 520e6); // the choir mic is off
    until("the SDR", || service.view()["devices"][0]["state"] == "reading").await;
    let report = service.preflight().await.unwrap();
    assert_eq!(report["ok"], false);
    let results = report["mics"].as_array().unwrap();
    assert_eq!(results[0]["ok"], true, "{report}");
    assert_eq!(results[1]["ok"], false);
    assert!(results[1]["detail"].as_str().unwrap().contains("No carrier"));
    assert_eq!(service.view()["preflight"]["at"], report["at"], "kept for the page");
    service.stop().await;
}

/// #1133 and #1134: the board widget reads the roster; with Crew on, the check is written for the audio position and its people are paged, and
/// with Crew off neither happens.
#[tokio::test]
async fn the_audio_position_gets_the_check_and_the_pages_and_boards_get_the_levels() {
    let rig = rig(&json!({"audio": {"ref": "team:pco:12", "name": ""}, "notify": [4]}), true);
    let service = Arc::clone(rig.service());
    service.start();
    rig.air.lock().unwrap().retain(|(hz, _)| *hz < 520e6); // the choir mic is off
    until("the pastor", || mic(&service.view(), "m1")["status"] == "on").await;
    assert_eq!(service.preflight().await.unwrap()["checklist"], false, "Crew is off");

    let items = [json!({"id": "w1", "type": widgets::WIDGET})];
    let lines = widgets::data(&items, &service.meters())["w1"]["lines"].clone();
    assert!(lines[0].as_str().unwrap().starts_with("Pastor") && lines[0].as_str().unwrap().ends_with("on air"), "{lines}");
    assert!(lines[1].as_str().unwrap().ends_with("off"), "{lines}");

    let written: Arc<Mutex<Vec<PositionCheck>>> = Arc::default();
    let told: Arc<Mutex<Vec<Vec<i64>>>> = Arc::default();
    let (w, t) = (Arc::clone(&written), Arc::clone(&told));
    rig.host.provide(
        "crew",
        CREW_POSITION,
        Arc::new(CrewPosition {
            members: Box::new(|reference, _| Box::pin(async move { if reference == "team:pco:12" { vec![7, 4] } else { Vec::new() } })),
            check: Box::new(move |c| {
                w.lock().unwrap().push(c);
                Box::pin(async { true })
            }),
        }),
    );
    rig.host.provide(
        "crew",
        CREW_NOTIFY,
        Arc::new(CrewNotify(Box::new(move |_, ids| {
            t.lock().unwrap().push(ids);
            Box::pin(async { Some(1) })
        }))),
    );
    assert_eq!(service.preflight().await.unwrap()["checklist"], true);
    let check = written.lock().unwrap()[0].clone();
    assert_eq!(check.position_ref, "team:pco:12");
    assert_eq!(check.items, [("Pastor: pass".to_owned(), true), ("Choir: FAIL, no carrier".to_owned(), false)]);
    until("the page", || !told.lock().unwrap().is_empty()).await;
    assert_eq!(told.lock().unwrap()[0], [4, 7], "the chosen account and the position, once each");
    service.stop().await;
}

#[tokio::test]
async fn auto_gain_sets_the_highest_gain_that_does_not_overload_and_saves_it() {
    let rig = rig(&json!({}), true);
    let service = Arc::clone(rig.service());
    *rig.air.lock().unwrap() = vec![(518_425_000.0, 0.2)]; // -14 dBFS: under the headroom at every gain, since the fake has none
    service.start();
    until("the SDR", || service.view()["devices"][0]["state"] == "reading").await;
    let got = service.auto_gain("d1").await.unwrap();
    let gain = got["gain"].as_i64().unwrap();
    assert_eq!(gain, 496, "nothing overloads, so the highest step");
    assert_eq!(rig.host.settings("rf_monitor").unwrap()["devices"][0]["gain"], gain);
    until("the readers to be rebuilt with it", || *rig.gain.lock().unwrap() == Some(i32::try_from(gain).unwrap())).await;
    assert!(service.auto_gain("nope").await.is_err());
    service.stop().await;
}

/// The strongest mic decides, wherever it is on the roster: here the second one, a tune away from the first.
#[tokio::test]
async fn auto_gain_is_held_down_by_a_strong_mic_that_is_not_the_first() {
    let rig = rig(&json!({}), true);
    let service = Arc::clone(rig.service());
    *rig.air.lock().unwrap() = vec![(518_425_000.0, 0.2), (521_100_000.0, 0.9)]; // the second overloads at every gain
    service.start();
    until("the SDR", || service.view()["devices"][0]["state"] == "reading").await;
    assert_eq!(service.auto_gain("d1").await.unwrap()["gain"], 0, "so the lowest step");
    service.stop().await;
}

#[tokio::test]
async fn an_sdr_that_stops_answering_is_not_blamed_on_another_program() {
    let rig = rig(&json!({}), true);
    let service = Arc::clone(rig.service());
    service.start();
    until("the SDR", || service.view()["devices"][0]["state"] == "reading").await;
    rig.lost.store(true, Ordering::Relaxed);
    until("the failure", || service.view()["devices"][0]["state"] == "failed").await;
    assert_eq!(service.view()["devices"][0]["detail"], "The SDR stopped answering. Check it is plugged in.");
    service.stop().await;
}

/// TEST-05: the two routes that save what the radio found say so when they could not.
#[tokio::test]
async fn what_the_radio_found_is_not_reported_as_saved_when_it_could_not_be() {
    let store = Arc::new(relay_core::testkit::Store::default());
    let rig = rig_on(Some(Arc::clone(&store)), &json!({}), true);
    rig.host.set_authorizer(Arc::new(relay_core::testkit::Gate::default()));
    let service = Arc::clone(rig.service());
    service.start();
    until("the SDR", || service.view()["devices"][0]["state"] == "reading").await;
    for (uri, body) in [("/api/admin/rf-monitor/autogain", json!({"device": "d1"})), ("/api/admin/rf-monitor/spurs", json!({}))] {
        let said = store.refuses(rig.module.routes(), "POST", uri, &body).await;
        assert!(said.contains("could not be saved"), "{uri}: {said}");
        until("the SDR again", || service.view()["devices"][0]["state"] == "reading").await;
    }
    service.stop().await;
}

#[tokio::test]
async fn the_sdr_is_checked_against_the_receiver_that_hears_the_same_mic() {
    let rig = rig(&json!({}), true);
    let service = Arc::clone(rig.service());
    assert_eq!(service.cross_check()["available"], false, "no receivers module: nothing to compare");
    rig.host.provide(
        "wireless_mics",
        WIRELESS_READINGS,
        Arc::new(WirelessReadings(Box::new(|| {
            vec![
                json!({"name": "pastor", "present": true, "online": true, "rf_dbm": -60, "battery": 80}),
                json!({"name": "Choir", "present": true, "online": true, "rf_dbm": -62, "battery": 90}),
            ]
        }))),
    );
    service.start();
    rig.air.lock().unwrap().retain(|(hz, _)| *hz > 520e6); // the pastor's mic is off: the SDR cannot see it
    until("both read", || mic(&service.view(), "m2")["status"] == "on" && mic(&service.view(), "m1")["over"].is_number()).await;
    let report = service.cross_check();
    assert_eq!(report["available"], true);
    assert_eq!(report["matched"], 2, "names match whatever their case");
    let findings = report["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{report}");
    assert_eq!(findings[0]["name"], "Pastor");
    assert_eq!(findings[0]["level"], "bad");
    service.stop().await;
}

#[tokio::test]
async fn a_missing_alert_button_is_said_and_one_chosen_by_id_is_found_whatever_its_name() {
    let missing = rig(&json!({"button": "Stage lights"}), true);
    let service = Arc::clone(missing.service());
    service.start();
    until("the SDR", || service.view()["devices"][0]["state"] == "reading").await;
    assert_eq!(service.view()["button_problem"], "No alert button is named Stage lights.");
    assert_eq!(missing.module.health().detail, "No alert button is named Stage lights.");
    service.stop().await;

    let by_id = rig(&json!({"button": "b1"}), true);
    let v = by_id.service().view();
    assert_eq!((&v["button_id"], &v["button_problem"]), (&json!("b1"), &Value::Null));
}

#[tokio::test]
async fn a_sweep_given_up_on_does_not_leave_the_sdr_busy_and_a_check_during_one_is_refused() {
    let rig = rig(&json!({}), true);
    let service = Arc::clone(rig.service());
    service.start();
    until("the SDR", || service.view()["devices"][0]["state"] == "reading").await;
    // Polled once and dropped, as the server does when the browser goes away.
    assert!(tokio::time::timeout(Duration::ZERO, service.sweep(None, None)).await.is_err());
    service.sweep(None, None).await.unwrap();

    let (swept, checked) = tokio::join!(service.sweep(None, None), service.preflight());
    swept.unwrap();
    assert!(checked.unwrap_err().contains("busy"));
    assert!(service.view()["preflight"].is_null(), "no report, so nobody was told");
    service.stop().await;
}

#[tokio::test]
async fn an_offline_receiver_and_gear_typed_in_by_hand_are_not_blamed() {
    let rig = rig(&json!({}), true);
    let service = Arc::clone(rig.service());
    rig.host.provide(
        "wireless_mics",
        WIRELESS_READINGS,
        Arc::new(WirelessReadings(Box::new(|| {
            vec![
                json!({"name": "Pastor", "present": false, "online": false, "rf_dbm": null, "battery": null}),
                json!({"name": "Choir", "present": false, "online": null, "rf_dbm": null, "battery": null}),
            ]
        }))),
    );
    service.start();
    until("both read", || mic(&service.view(), "m2")["status"] == "on" && mic(&service.view(), "m1")["over"].is_number()).await;
    let report = service.cross_check();
    assert!(report["findings"].as_array().unwrap().is_empty(), "{report}");
    assert_eq!(report["offline"], json!(["Pastor"]));
    service.stop().await;
}

#[tokio::test]
async fn a_carrier_in_the_chosen_baseline_is_not_an_unknown_one() {
    let rig = rig(&json!({}), true);
    let service = Arc::clone(rig.service());
    rig.air.lock().unwrap().push((523_300_000.0, 0.5));
    service.start();
    until("the SDR", || service.view()["devices"][0]["state"] == "reading").await;
    assert_eq!(service.sweep(None, None).await.unwrap()["strangers"].as_array().unwrap().len(), 1);
    let id = service.save_baseline("Main room").await.unwrap()["id"].as_str().unwrap().to_owned();
    assert!(service.use_baseline("nope").await.is_err());
    assert_eq!(service.use_baseline(&id).await.unwrap()["settings"]["baseline"], json!(id));
    assert!(service.sweep(None, None).await.unwrap()["strangers"].as_array().unwrap().is_empty());
    service.stop().await;
}

#[tokio::test]
async fn every_route_wants_a_signed_in_user() {
    let rig = rig(&json!({}), true);
    let routes = rig.module.routes();
    let p = "/api/admin/rf-monitor";
    for (method, path) in [
        ("GET", p.to_owned()),
        ("GET", format!("{p}/history")),
        ("GET", format!("{p}/found")),
        ("GET", format!("{p}/people")),
        ("PUT", format!("{p}/settings")),
        ("POST", format!("{p}/sweep")),
        ("GET", format!("{p}/sweep/last")),
        ("POST", format!("{p}/autogain")),
        ("POST", format!("{p}/preflight")),
        ("POST", format!("{p}/clean")),
        ("POST", format!("{p}/spurs")),
        ("POST", format!("{p}/forget")),
        ("GET", format!("{p}/crosscheck")),
        ("GET", format!("{p}/baselines")),
        ("POST", format!("{p}/baselines")),
        ("GET", format!("{p}/baselines/b1/compare")),
        ("DELETE", format!("{p}/baselines/b1")),
        ("GET", format!("{p}/clips")),
        ("GET", format!("{p}/clips/c1")),
        ("DELETE", format!("{p}/clips/c1")),
    ] {
        let request = Request::builder().method(method).uri(&path).header("content-type", "application/json").body(Body::from("{}")).unwrap();
        let response = routes.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{method} {path}");
    }
}
