//! The whole path on real NDI: a sender in this process, the pool's receiver, the viewer's JPEG. Skipped when the NDI runtime is not installed.

use std::sync::Arc;
use std::time::Duration;

use relay_module_ndi::pool::{Changes, Pool};
use relay_module_ndi::viewer::{Limits, Viewers};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sent_picture_comes_out_as_a_jpeg() {
    if relay_ndi::api().is_err() {
        eprintln!("skipped: the NDI runtime is not installed");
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
    let pool = Pool::new(Arc::new(Changes::default()), None);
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
    assert_eq!(&jpeg[..2], &[0xFF, 0xD8], "a JPEG starts with its marker");
    assert!(pool.info(&found.name).is_none() || pool.info(&found.name).is_some_and(|i| i.width == 320 && i.height == 180));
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
        eprintln!("skipped: the NDI runtime is not installed");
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

/// Closing an output while another thread is still sending to it ends the sending ("closed") and never crashes the process: the NDI runtime
/// raises a C++ exception when a sender is destroyed under a call that is using it.
#[test]
fn closing_an_output_under_a_sender_that_is_still_sending_is_safe() {
    if relay_ndi::api().is_err() {
        eprintln!("skipped: the NDI runtime is not installed");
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
    assert!(out.send(&[0u8; 320 * 180 * 4], None).is_err(), "a closed output refuses a picture");
}
