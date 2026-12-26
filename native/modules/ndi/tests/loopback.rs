//! The whole path on real NDI: a sender in this process, the pool's receiver, the viewer's JPEG. Skipped when the NDI runtime is not installed.

use std::sync::Arc;
use std::time::Duration;

use relay_module_ndi::pool::{Changes, Pool};
use relay_module_ndi::viewer::{Limits, Viewers};

/// A test that needs `tool` and cannot have it: a skip, or a failure where `RELAY_REQUIRE_TOOLS` names the tool.
fn without(tool: &str) {
    assert!(!std::env::var("RELAY_REQUIRE_TOOLS").is_ok_and(|r| r.split(',').any(|n| n == tool)), "{tool} is required here");
    eprintln!("skipped: {tool} is not installed"); // allow-skip: fails when RELAY_REQUIRE_TOOLS names the tool
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sent_picture_comes_out_as_a_jpeg() {
    if relay_ndi::api().is_err() {
        without("ndi");
        return;
    }
    let name = format!("RELAYTEST{} (loop)", std::process::id());
    let sender = Arc::new(relay_ndi::send::Sender::open(&name, 320, 180, 15.0, "BGRA").expect("sender"));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let feeder = {
        let (s, stop) = (Arc::clone(&sender), Arc::clone(&stop));
        std::thread::spawn(move || {
            let mut px = vec![0u8; 320 * 180 * 4];
            for (i, c) in px.chunks_mut(4).enumerate() {
                c.copy_from_slice(&[(i % 255) as u8, 80, 200, 255]);
            }
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = s.send(&px, None);
            }
        })
    };
    let pool = Pool::new(Arc::new(Changes::default()), None, Arc::new(|_| None));
    let limits = Limits::from_settings(&serde_json::json!({"view_fps": 30, "view_width": 160}));
    let viewers = Viewers::new(Arc::clone(&pool), Arc::new(move || limits));
    let found = tokio::task::spawn_blocking({
        let name = name.clone();
        // NDI names a source "<machine> (<name>)", so the sender's name is matched at the end.
        move || {
            let mut f = relay_ndi::find::Finder::open(true).ok()?;
            let end = std::time::Instant::now() + Duration::from_secs(8);
            while std::time::Instant::now() < end {
                if let Some(s) = f.sources().into_iter().find(|s| s.name.ends_with(&format!("({name})"))) {
                    return Some(s);
                }
                f.wait(500);
            }
            None
        }
    })
    .await
    .expect("join");
    let Some(found) = found else {
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = feeder.join();
        panic!("the finder did not see the sender this test started");
    };
    let feed = viewers.open(&found.name).expect("feed");
    let got = feed.next(0, Duration::from_secs(8)).await;
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    viewers.close(&feed);
    let _ = feeder.join();
    let (_, jpeg) = got.expect("a JPEG within 8 seconds");
    assert!(jpeg.windows(4).any(|w| w == [b'\n', 0xFF, 0xD8, 0xFF]), "a JPEG follows the part's headers");
    assert!(pool.info(&found.name).is_none_or(|i| i.width == 320 && i.height == 180));
}

/// Keep sending a 320x180 picture with sound until told to stop.
fn send_av(name: &str) -> (Arc<std::sync::atomic::AtomicBool>, std::thread::JoinHandle<()>) {
    let sender = relay_ndi::send::Sender::open(name, 320, 180, 30.0, "BGRA").expect("sender");
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let s2 = Arc::clone(&stop);
    let thread = std::thread::spawn(move || {
        let (px, sound) = (vec![120u8; 320 * 180 * 4], vec![0.25f32; 2 * 1600]);
        while !s2.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = sender.send(&px, Some((&sound, 2, 1600)));
        }
    });
    (stop, thread)
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(std::time::Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10)); // allow-sleep: polls what the receiver's thread changes
    }
}

fn address_of(name: &str) -> relay_ndi::find::SourceInfo {
    let mut found = None;
    until("the sender to be found", || {
        found = relay_ndi::find::scan(1.0).expect("a finder").into_iter().find(|s| s.name.ends_with(&format!("({name})")));
        found.is_some()
    });
    found.expect("found")
}

/// Real receivers at a known address: audio only on its own, shared with a picture, and a picture's pixels only for who wants them.
#[test]
fn real_receivers_carry_sound_and_pictures() {
    use relay_module_ndi::pool::Picture;
    use relay_ndi::recv::Bandwidth;
    use std::sync::atomic::{AtomicUsize, Ordering};

    if relay_ndi::api().is_err() {
        without("ndi");
        return;
    }
    let short = format!("RELAYSHARE{}", std::process::id());
    let (stop, sending) = send_av(&short);
    let source = address_of(&short);
    let name = source.name.clone();
    let pool = Pool::new(Arc::default(), None, Arc::new(move |_| Some(source.clone())));
    let chunks = Arc::new(AtomicUsize::new(0));
    let heard = |from: usize| chunks.load(Ordering::SeqCst) > from + 5;
    let c2 = Arc::clone(&chunks);
    let sound = pool.acquire_audio(&name, Arc::new(move |_| {
        c2.fetch_add(1, Ordering::SeqCst);
    }))
    .expect("lease");
    until("sound from the audio-only receiver", || heard(0));
    assert_eq!(sound.connected(), Some(true), "the library says the source is connected");
    assert_eq!(pool.receivers(&name), [Bandwidth::AudioOnly]);
    assert!(pool.info(&name).is_none(), "an audio-only receiver gets no picture");

    // Nobody hears it any more, so the next listener to sound can share a picture receiver.
    drop(sound);
    let timing = pool.acquire(&name, false, None, None).expect("lease");
    let c3 = Arc::clone(&chunks);
    let sound = pool.acquire_audio(&name, Arc::new(move |_| {
        c3.fetch_add(1, Ordering::SeqCst);
    }))
    .expect("lease");
    assert_eq!(pool.receivers(&name), [Bandwidth::Highest]);
    until("the picture's size without its pixels", || pool.info(&name).is_some_and(|i| (i.width, i.height) == (320, 180)));
    let shared = chunks.load(Ordering::SeqCst);
    until("sound from the shared receiver", || heard(shared));

    let (idle, wanted) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (i2, w2) = (Arc::clone(&idle), Arc::clone(&wanted));
    let not_due = Picture { due: Arc::new(|| false), on: Arc::new(move |_| {
        i2.fetch_add(1, Ordering::SeqCst);
    }) };
    let first = pool.acquire(&name, false, Some(not_due), None).expect("lease");
    let before = chunks.load(Ordering::SeqCst);
    until("more of the source", || heard(before + 10));
    assert_eq!(idle.load(Ordering::SeqCst), 0, "no pixels were copied while nobody was due a picture");
    let second = pool.acquire(&name, false, Some(Picture::every(Arc::new(move |v| {
        assert_eq!(v.data.len(), v.nbytes());
        w2.fetch_add(1, Ordering::SeqCst);
    }))), None)
    .expect("lease");
    until("pixels for a listener that is due them", || wanted.load(Ordering::SeqCst) > 3);

    drop((first, second, timing));
    assert_eq!(pool.receivers(&name), [Bandwidth::Highest]);
    let alone = chunks.load(Ordering::SeqCst);
    until("sound after the picture left", || heard(alone));
    drop(sound);
    assert!(pool.receivers(&name).is_empty());
    pool.close_all();
    stop.store(true, Ordering::SeqCst);
    let _ = sending.join();
}

/// A receiver opened straight at an address, with no finder of its own, follows its source when it comes back on another port.
#[test]
fn a_receiver_opened_at_an_address_follows_its_source_when_it_restarts() {
    use relay_ndi::recv::{Bandwidth, Event, Receiver};

    if relay_ndi::api().is_err() {
        without("ndi");
        return;
    }
    let short = format!("RELAYMOVE{}", std::process::id());
    let (stop, sending) = send_av(&short);
    let source = address_of(&short);
    relay_ndi::find::close();
    let rx = Receiver::open_source(&source, Bandwidth::Highest).expect("receiver");
    let picture = |rx: &Receiver| matches!(rx.next(Duration::from_millis(100)), Some(Event::Video(..)));
    until("the first picture", || picture(&rx));
    assert!(rx.connected());
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = sending.join();
    until("the library to notice the source has gone", || !rx.connected());
    // Another sender takes the freed port, so the source comes back somewhere else.
    let squatter = send_av(&format!("RELAYSQUAT{}", std::process::id()));
    let (stop, sending) = send_av(&short);
    while rx.next(Duration::ZERO).is_some() {}
    until("a picture from the restarted source", || picture(&rx));
    rx.close();
    assert!(!rx.connected(), "a closed receiver is not asked");
    for (stop, sending) in [(stop, sending), squatter] {
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = sending.join();
    }
}

/// The module's own hooks on real NDI: an output another module registers is found by the service's scan, and `subscribe` hands its pictures
/// to the caller. Skipped when the NDI runtime is not installed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_registered_output_is_found_and_its_pictures_reach_a_subscriber() {
    use relay_core::ndi::NdiHooks;
    use relay_core::{Host, Shutdown};
    use relay_module_ndi::hooks::Hooks;
    use relay_module_ndi::service::Service;
    use std::sync::atomic::{AtomicUsize, Ordering};

    if relay_ndi::api().is_err() {
        without("ndi");
        return;
    }
    let service = Arc::new(Service::new(Host::new(Shutdown::new()), serde_json::json!({"interval": 5})));
    service.start().expect("the NDI runtime starts");
    let hooks = Hooks(Arc::downgrade(&service));
    let name = format!("RELAYHOOK{}", std::process::id());
    let out = hooks.register_output(&name, 320, 180, 15.0).expect("an output");
    assert!(hooks.register_output(&name, 320, 180, 15.0).is_none(), "the name is taken");
    let sender = {
        let out = Arc::clone(&out);
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let s2 = Arc::clone(&stop);
        let h = std::thread::spawn(move || {
            let px = vec![120u8; 320 * 180 * 4];
            while !s2.load(Ordering::SeqCst) {
                let _ = out.send(&px);
            }
        });
        (stop, h)
    };
    let mut found = None;
    for _ in 0..16 {
        service.scan().await;
        found = hooks.sources().into_iter().find(|s| s["name"].as_str().is_some_and(|n| n.ends_with(&format!("({name})")))).map(|s| s["name"].as_str().unwrap_or("").to_owned());
        if found.is_some() {
            break;
        }
    }
    let found = found.expect("the service's scan found the registered output");
    let frames = Arc::new(AtomicUsize::new(0));
    let f2 = Arc::clone(&frames);
    let stop_listening = hooks
        .subscribe(&found, Arc::new(move |f| {
            if f.width == 320 && f.height == 180 {
                f2.fetch_add(1, Ordering::SeqCst);
            }
        }))
        .expect("a subscription");
    let end = std::time::Instant::now() + Duration::from_secs(8);
    while frames.load(Ordering::SeqCst) < 5 && std::time::Instant::now() < end {
        tokio::time::sleep(Duration::from_millis(50)).await; // allow-sleep: polls a counter the receiver's thread bumps
    }
    stop_listening();
    sender.0.store(true, Ordering::SeqCst);
    let _ = sender.1.join();
    out.close();
    assert!(frames.load(Ordering::SeqCst) >= 5, "pictures reached the subscriber");
    assert!(hooks.register_output(&name, 320, 180, 15.0).is_some(), "closing the output frees its name");
    service.stop().await;
}

/// A source that was not there when first asked for is received once it is.
#[test]
fn a_source_that_was_absent_is_tried_again() {
    use relay_module_ndi::pool::Picture;
    use relay_ndi::recv::Receiver;
    use std::sync::atomic::{AtomicUsize, Ordering};

    if relay_ndi::api().is_err() {
        without("ndi");
        return;
    }
    let short = format!("RELAYLATE{}", std::process::id());
    let (stop, sending) = send_av(&short);
    let source = address_of(&short);
    let tries = Arc::new(AtomicUsize::new(0));
    let (at, t2) = (source.clone(), Arc::clone(&tries));
    let pool = Pool::with_opener(Arc::default(), None, Arc::new(move |_, bandwidth| {
        if t2.fetch_add(1, Ordering::SeqCst) == 0 {
            return Err("not on the network".to_owned());
        }
        Receiver::open_source(&at, bandwidth)
    }));
    let pictures = Arc::new(AtomicUsize::new(0));
    let p2 = Arc::clone(&pictures);
    let lease = pool
        .acquire(&source.name, false, Some(Picture::every(Arc::new(move |_| {
            p2.fetch_add(1, Ordering::SeqCst);
        }))), None)
        .expect("lease");
    until("a picture after the first refusal", || pictures.load(Ordering::SeqCst) > 0);
    assert!(pool.error(&source.name).is_empty());
    drop(lease);
    stop.store(true, Ordering::SeqCst);
    let _ = sending.join();
}

/// The discovery settings the runtime was loaded with outlive the module being switched off and on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restart_stays_needed_after_the_module_is_switched_off_and_on() {
    use relay_core::{Host, Shutdown};
    use relay_module_ndi::service::Service;

    if relay_ndi::api().is_err() {
        without("ndi");
        return;
    }
    let first = Arc::new(Service::new(Host::new(Shutdown::new()), serde_json::json!({})));
    first.start().expect("starts");
    first.stop().await;
    let second = Arc::new(Service::new(Host::new(Shutdown::new()), serde_json::json!({"servers": ["10.9.9.9"]})));
    second.start().expect("starts");
    assert!(second.restart_needed());
    second.stop().await;
}

/// A combined output's sound goes on when its picture source stops.
#[test]
fn a_combined_outputs_sound_outlives_its_picture() {
    use relay_ndi::recv::{Bandwidth, Event, Receiver};
    use relay_ndi::sink::Combiner;

    if relay_ndi::api().is_err() {
        without("ndi");
        return;
    }
    let (pic, mic) = (format!("RELAYPIC{}", std::process::id()), format!("RELAYMIC{}", std::process::id()));
    let ((stop_pic, picture), (stop_mic, sound)) = (send_av(&pic), send_av(&mic));
    let (video, audio) = (address_of(&pic).name, address_of(&mic).name);
    let out = format!("RELAYMIX{}", std::process::id());
    let combiner = Combiner::open(&out, &video, &audio, 8.0).expect("combiner");
    let source = address_of(&out);
    let rx = Receiver::open_source(&source, Bandwidth::Highest).expect("receiver");
    let heard = |rx: &Receiver| matches!(rx.next(Duration::from_millis(100)), Some(Event::Audio(_)));
    until("sound with the picture", || heard(&rx));
    stop_pic.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = picture.join();
    let after = std::time::Instant::now() + Duration::from_secs(2);
    until("sound well after the picture stopped", || heard(&rx) && std::time::Instant::now() > after);
    combiner.close();
    rx.close();
    stop_mic.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = sound.join();
}

/// A combined output is created while its sources are away, and takes them up when they appear.
#[test]
fn a_combined_output_waits_for_its_sources() {
    use relay_ndi::recv::{Bandwidth, Event, Receiver};
    use relay_ndi::sink::Combiner;

    if relay_ndi::api().is_err() {
        without("ndi");
        return;
    }
    // NDI names a source "<machine> (<name>)": learn the machine from a sender before the late ones exist.
    let probe = format!("RELAYHOST{}", std::process::id());
    let (stop, sending) = send_av(&probe);
    let machine = address_of(&probe).name.replace(&format!(" ({probe})"), "");
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = sending.join();
    let (pic, mic) = (format!("RELAYLATEPIC{}", std::process::id()), format!("RELAYLATEMIC{}", std::process::id()));
    let out = format!("RELAYWAIT{}", std::process::id());
    let combiner = Combiner::open(&out, &format!("{machine} ({pic})"), &format!("{machine} ({mic})"), 0.5).expect("made with its sources away");
    let rx = Receiver::open_source(&address_of(&out), Bandwidth::Highest).expect("receiver");
    let ((stop_pic, picture), (stop_mic, sound)) = (send_av(&pic), send_av(&mic));
    until("the late source's sound", || matches!(rx.next(Duration::from_millis(100)), Some(Event::Audio(a)) if a.peak_db > -40.0));
    until("the late source's picture", || matches!(rx.next(Duration::from_millis(100)), Some(Event::Video(v, _)) if v.width == 320));
    combiner.close();
    rx.close();
    for (stop, sending) in [(stop_pic, picture), (stop_mic, sound)] {
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = sending.join();
    }
}

/// Closing an output while another thread is still sending to it ends the sending ("closed") and never crashes the process: the NDI runtime
/// raises a C++ exception when a sender is destroyed under a call that is using it.
#[test]
fn closing_an_output_under_a_sender_that_is_still_sending_is_safe() {
    if relay_ndi::api().is_err() {
        without("ndi");
        return;
    }
    let out = Arc::new(relay_ndi::send::Sender::open(&format!("RELAYCLOSE{}", std::process::id()), 320, 180, 30.0, "BGRA").expect("sender"));
    let sending = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (o2, n2) = (Arc::clone(&out), Arc::clone(&sending));
    let worker = std::thread::spawn(move || {
        let px = vec![9u8; 320 * 180 * 4];
        while o2.send(&px, None).is_ok() {
            n2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    while sending.load(std::sync::atomic::Ordering::SeqCst) < 3 {
        std::thread::yield_now();
    }
    out.close();
    worker.join().expect("the sending thread ended instead of crashing");
    assert!(out.send(&vec![0u8; 320 * 180 * 4], None).is_err(), "a closed output refuses a picture");
}
