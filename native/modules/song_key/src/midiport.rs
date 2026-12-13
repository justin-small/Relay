//! A MIDI port of this computer (`CoreMIDI`, Windows MIDI, ALSA), behind a trait so tests can stand in for the hardware.
//! One thread owns the connection: it opens the port when it appears, drops it when it goes, and sends what it is given.

use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

pub trait Out: Send {
    fn send(&mut self, message: &[u8]) -> bool;
}

/// The computer's MIDI outputs.
pub trait Ports: Send + Sync + 'static {
    fn names(&self) -> Vec<String>;
    fn open(&self, name: &str) -> Option<Box<dyn Out>>;
}

/// The real ones.
pub struct System;

struct Connection(midir::MidiOutputConnection);

impl Out for Connection {
    fn send(&mut self, message: &[u8]) -> bool {
        self.0.send(message).is_ok()
    }
}

impl Ports for System {
    fn names(&self) -> Vec<String> {
        let Ok(out) = midir::MidiOutput::new("Relay") else { return Vec::new() };
        out.ports().iter().filter_map(|p| out.port_name(p).ok()).collect()
    }

    fn open(&self, name: &str) -> Option<Box<dyn Out>> {
        let out = midir::MidiOutput::new("Relay").ok()?;
        let port = out.ports().into_iter().find(|p| out.port_name(p).is_ok_and(|n| n == name))?;
        out.connect(&port, "Relay song key").ok().map(|c| Box::new(Connection(c)) as Box<dyn Out>)
    }
}

/// How often the port is looked for.
const LOOK: Duration = Duration::from_secs(2);
const QUEUE: usize = 8;

pub struct Keeper {
    pub send: SyncSender<Vec<Vec<u8>>>,
    up: Arc<Mutex<bool>>,
}

impl Keeper {
    pub fn up(&self) -> bool {
        *self.up.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The thread ends when the keeper is dropped. `None` when it could not be started.
    pub fn start(ports: Arc<dyn Ports>, name: String) -> Option<Self> {
        let (send, got) = std::sync::mpsc::sync_channel(QUEUE);
        let up = Arc::new(Mutex::new(false));
        let theirs = Arc::clone(&up);
        std::thread::Builder::new()
            .name("relay-song-key-midi".to_owned())
            .spawn(move || keep(ports.as_ref(), &name, &got, &theirs))
            .ok()?;
        Some(Self { send, up })
    }
}

fn keep(ports: &dyn Ports, name: &str, got: &Receiver<Vec<Vec<u8>>>, up: &Mutex<bool>) {
    let mut out: Option<Box<dyn Out>> = None;
    loop {
        if !ports.names().iter().any(|n| n == name) {
            out = None;
        } else if out.is_none() {
            out = ports.open(name);
        }
        *up.lock().unwrap_or_else(PoisonError::into_inner) = out.is_some();
        match got.recv_timeout(LOOK) {
            Ok(messages) => {
                // A key that cannot go now is dropped: sent later it could be the wrong song's.
                if let Some(o) = out.as_mut() {
                    if !messages.iter().all(|m| o.send(m)) {
                        out = None;
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}
