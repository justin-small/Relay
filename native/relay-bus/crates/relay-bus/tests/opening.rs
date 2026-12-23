#![allow(clippy::unwrap_used, reason = "a test or example panics to fail")]
//! Network audio runs while a sound card driver is slow to open (issue 1072, CAP-28).

mod common;
use common::*;
use relay_bus::fake::{signal, DeviceSpec, FakeBackend};
use relay_bus::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The fake backend, whose `input_format` can be made to hang the way a driver enumeration does.
struct Slow {
    fake: Arc<FakeBackend>,
    hang: AtomicBool,
    entered: Sender<()>,
    release: Mutex<Receiver<()>>,
}

impl Backend for Slow {
    fn now(&self) -> f64 {
        self.fake.now()
    }
    fn input_format(&self, device: Option<&str>) -> Result<DeviceFormat, String> {
        if self.hang.load(Ordering::SeqCst) {
            self.entered.send(()).unwrap();
            // Bounded, so that a failing test ends.
            let _ = self.release.lock().unwrap().recv_timeout(Duration::from_secs(5));
        }
        self.fake.input_format(device)
    }
    fn open_input(&self, device: Option<&str>, format: DeviceFormat, callback: InputCallback) -> Result<Box<dyn Stream>, String> {
        self.fake.open_input(device, format, callback)
    }
    fn output_format(&self, device: Option<&str>, channels: usize) -> Result<DeviceFormat, String> {
        self.fake.output_format(device, channels)
    }
    fn open_output(&self, device: Option<&str>, format: DeviceFormat, callback: OutputCallback) -> Result<Box<dyn Stream>, String> {
        self.fake.open_output(device, format, callback)
    }
}

#[test]
fn network_audio_does_not_wait_for_a_device_being_opened() {
    let fake = FakeBackend::new();
    fake.add_input("mic", DeviceSpec::new(1, 48_000, 480), signal::silence());
    let (entered, was_entered) = channel();
    let (release, released) = channel();
    let slow = Arc::new(Slow { fake: Arc::clone(&fake), hang: AtomicBool::new(false), entered, release: Mutex::new(released) });
    let eng = Arc::new(Engine::new(Arc::clone(&slow) as Arc<dyn Backend>));
    let mut cfg = Config {
        enabled: true,
        lanes: vec![lane(1, "ndi", "cam", ChannelSel::Index(0))],
        outputs: vec![OutputSpec { output: "ndi".into(), ..device_output("send", "Send", 2, 60) }],
        ..Default::default()
    };
    eng.apply(&cfg).unwrap();

    slow.hang.store(true, Ordering::SeqCst);
    cfg.lanes.push(device_lane(2, "mic", ChannelSel::Index(0)));
    let applying = {
        let eng = Arc::clone(&eng);
        std::thread::spawn(move || eng.apply(&cfg))
    };
    was_entered.recv_timeout(Duration::from_secs(5)).unwrap();

    let (done, finished) = channel();
    let audio = {
        let eng = Arc::clone(&eng);
        std::thread::spawn(move || {
            eng.push(&input_id("ndi", &Some("cam".into())), &[0.0; 480], 1, 48_000).unwrap();
            eng.pull_into("send", &mut [0.0; 960]).unwrap();
            done.send(()).unwrap();
        })
    };
    let ran = finished.recv_timeout(Duration::from_secs(2));
    release.send(()).unwrap();
    applying.join().unwrap().unwrap();
    audio.join().unwrap();
    assert!(ran.is_ok(), "push and pull_into ran while the driver was busy");
}
