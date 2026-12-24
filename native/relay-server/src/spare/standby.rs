//! The computer that waits: it copies from the active one, passes anyone who opens its own address on to it, and takes over when
//! [`super::rules`] say so.
//!
//! What is passed on is raw TCP, TLS included: both computers present the same certificate, so a browser notices nothing.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use super::copy::{self, Known};
use super::rules::{self, Leaving, Step};
use super::{blocking, lock, Spare, LOOK};
use crate::app::Settings;

/// Connections passed on at once.
const MAX_PASSED: usize = 1024;
const CONNECT: Duration = Duration::from_secs(3);
/// How often a copy is asked for, and how soon again after one that failed.
const COPY_EVERY: Duration = Duration::from_secs(5);
/// What a planned switch may spend on the last copy before the other one takes back.
const LAST_COPY: Duration = Duration::from_secs(20);

/// One port of this computer whose connections go to the active one.
struct Passing {
    to: u16,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Passing {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn pass(spare: Arc<Spare>, listener: TcpListener, to: u16) {
    let room = Arc::new(Semaphore::new(MAX_PASSED));
    let mut open = JoinSet::new();
    loop {
        while open.try_join_next().is_some() {}
        let Ok((mut near, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let Ok(place) = Arc::clone(&room).try_acquire_owned() else { continue };
        let at = spare.pages();
        open.spawn(async move {
            let _place = place;
            let mut found = None;
            for ip in at {
                if let Ok(Ok(sock)) = tokio::time::timeout(CONNECT, TcpStream::connect((ip, to))).await {
                    found = Some(sock);
                    break;
                }
            }
            let Some(mut far) = found else { return };
            for sock in [&near, &far] {
                let _ = sock.set_nodelay(true);
                crate::serve::keep_alive(sock);
            }
            let _ = tokio::io::copy_bidirectional(&mut near, &mut far).await;
        });
    }
}

impl Spare {
    /// This computer's own ports for the viewer pages and the panel, as config.json has them.
    pub fn own_ports(&self) -> (u16, u16) {
        let own = self.own_settings();
        (own.port, own.admin_port)
    }

    fn own_settings(&self) -> Settings {
        Settings::from_value(&self.config())
    }

    /// Open the ports the active one has open, and close those it does not.
    fn pass_on(self: &Arc<Self>, open: &mut BTreeMap<String, Passing>) {
        let (theirs, same_computer) = {
            let inner = lock(&self.inner);
            let same = inner.saved.as_ref().is_some_and(|s| s.same_computer);
            (inner.heard.as_ref().map_or_default(|(b, _)| b.listeners.clone()), same)
        };
        if theirs.is_empty() {
            return; // it is starting, or gone: what is open stays open for when it is back
        }
        open.retain(|key, p| theirs.get(key) == Some(&p.to) && !p.task.is_finished());
        let own = self.own_settings();
        for (key, to) in theirs {
            let (host, port) = match key.as_str() {
                "viewers" => (&own.host, own.port),
                "panel" => (&own.admin_host, own.admin_port),
                // A module's port is the same on both, so on one computer it is taken.
                _ if same_computer => continue,
                _ => (&own.host, to),
            };
            if open.contains_key(&key) {
                continue;
            }
            // The active one would take whoever comes through here for someone at the computer itself.
            let host = if same_computer { crate::listen::LOOPBACK } else { host.as_str() };
            let alt = crate::listen::fallback(port);
            let Ok(opened) = crate::listen::listen_via(host, port, "spare", alt) else { continue };
            let Ok(listener) = TcpListener::from_std(opened.socket) else { continue };
            open.insert(key, Passing { to, task: tokio::spawn(pass(Arc::clone(self), listener, to)) });
        }
    }

    fn reason(&self) -> String {
        let inner = lock(&self.inner);
        let Some(saved) = inner.saved.as_ref() else { return String::new() };
        let name = &saved.peer.name;
        let leaving = inner.heard.as_ref().and_then(|(b, _)| b.leaving);
        if saved.me.fresh {
            // The one that was in charge goes on; nobody took over in between.
            String::new()
        } else if leaving == Some(Leaving::Gone) {
            format!("{} took over because Relay on {name} was stopped.", self.name)
        } else {
            format!("{} took over because {name} stopped answering.", self.name)
        }
    }

    /// Runs until this computer's role changes.
    pub async fn stand_by(self: Arc<Self>) {
        // What a crash while in charge left behind.
        self.release_address().await;
        let me = Arc::clone(&self);
        let _ = blocking(move || {
            copy::clean(&me.dir);
            me.read_facts();
        })
        .await;
        let mut tasks = JoinSet::new();
        self.keep_in_touch(&mut tasks).await;
        let mut change = self.change.subscribe();
        let mut open = BTreeMap::new();
        let known = Arc::new(tokio::sync::Mutex::new(Known::default()));
        let mut copying: Option<tokio::task::JoinHandle<()>> = None;
        loop {
            if *change.borrow_and_update() {
                break;
            }
            self.pass_on(&mut open);
            let step = self.look(rules::standby);
            if step != Step::Follow {
                if let Some(task) = copying.take() {
                    task.abort();
                }
            }
            match step {
                Step::Follow => {
                    if copying.as_ref().is_none_or(tokio::task::JoinHandle::is_finished) {
                        copying = Some(tokio::spawn(Arc::clone(&self).copy_on(Arc::clone(&known))));
                    }
                }
                Step::TakeAfterCopy => {
                    let copied = tokio::time::timeout(LAST_COPY, async { self.copy_round(&mut *known.lock().await, true).await }).await;
                    match copied {
                        Ok(Ok(true)) => {
                            // Asked again: it may have taken back meanwhile.
                            self.say().await;
                            if self.look(rules::standby) == Step::TakeAfterCopy {
                                let why = format!("{} took over because someone switched to it.", self.name);
                                self.take(&why).await;
                            }
                        }
                        Ok(Err(why)) => self.copy_failed(why),
                        _ => {}
                    }
                }
                Step::Take => {
                    let why = self.reason();
                    if !why.is_empty() {
                        tracing::warn!("{why}");
                    }
                    if !self.take(&why).await {
                        tokio::time::sleep(rules::LOST).await;
                    }
                }
                Step::Stay | Step::StepDown => {}
            }
            tokio::select! {
                _ = change.changed() => {}
                () = tokio::time::sleep(LOOK) => {}
            }
        }
        if let Some(task) = copying {
            task.abort();
        }
        drop(open);
        tasks.shutdown().await;
    }

    async fn copy_on(self: Arc<Self>, known: Arc<tokio::sync::Mutex<Known>>) {
        let mut known = known.lock().await;
        loop {
            if let Err(why) = self.copy_round(&mut known, false).await {
                self.copy_failed(why);
            }
            tokio::time::sleep(COPY_EVERY).await;
        }
    }

    /// Where the active one is reached, for the desktop app's own window.
    pub fn active_at(&self) -> Option<IpAddr> {
        self.pages().first().copied()
    }
}
