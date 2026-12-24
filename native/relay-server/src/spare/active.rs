//! What the computer in charge does because it has a spare: it holds the shared address, stays in touch, remembers which captions
//! run, and steps down when it is the one that is cut off. A Relay with no spare runs this too, waiting for one to be paired.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::task::JoinSet;

use super::rules::Step;
use super::{address, blocking, lock, shared_address, state, Spare, BEAT, LOOK};

const HOLD: Duration = Duration::from_secs(5);
/// How long a start or a stop waits for the system to move the address.
const MOVE: Duration = Duration::from_secs(3);
/// How often the running captions are written down though nothing changed, so a crash knows how recent they are.
const REMEMBER: u64 = 60;

/// What is running, for the other computer.
#[derive(Default)]
pub struct Seen {
    /// The buildings whose captions run; `""` is the first.
    pub captions: BTreeSet<String>,
    /// The open ports by listener.
    pub listeners: BTreeMap<String, u16>,
}

impl Spare {
    /// Hold the shared address the settings name, and let go of one they no longer do. Blocks.
    fn hold(&self) {
        let want = shared_address(&self.config());
        let mut held = lock(&self.held);
        // Asked under the lock, so that nothing takes back what `let_go` has just released.
        if *self.change.borrow() {
            return;
        }
        if held.is_some() && *held != want {
            held.take().into_iter().for_each(address::release);
            crate::netinfo::set_shared(None);
        }
        let Some(ip) = want else { return };
        match address::take(ip) {
            Ok(()) => {
                if held.replace(ip).is_none() {
                    tracing::info!("Relay holds the shared address {ip}");
                }
                crate::netinfo::set_shared(Some(ip));
            }
            // The operator page says why; the log says it once.
            Err(why) => {
                if held.take().is_some() {
                    tracing::error!("the shared address was lost: {why}");
                }
                crate::netinfo::set_shared(None);
            }
        }
    }

    /// Let go of the shared address, whoever put it there. Blocks.
    fn let_go(&self) {
        let mut held = lock(&self.held);
        let named = shared_address(&self.config());
        for ip in held.take().into_iter().chain(named).collect::<BTreeSet<_>>() {
            address::release(ip);
        }
        crate::netinfo::set_shared(None);
    }

    /// Before anything listens, so that nothing is announced at an address about to change. Never holds a start up for long.
    pub async fn take_address(self: &Arc<Self>) {
        let me = Arc::clone(self);
        let _ = tokio::time::timeout(MOVE, blocking(move || me.hold())).await;
    }

    pub async fn release_address(self: &Arc<Self>) {
        let me = Arc::clone(self);
        let _ = tokio::time::timeout(MOVE, blocking(move || me.let_go())).await;
    }

    /// Note what runs now; true when it has to be written down.
    fn note(&self, seen: Seen) -> bool {
        let mut inner = lock(&self.inner);
        inner.mine.listeners = seen.listeners;
        let Some(saved) = inner.saved.as_mut() else { return false };
        let now = state::now();
        let news = saved.captions != seen.captions || (!seen.captions.is_empty() && now.saturating_sub(saved.captions_at) >= REMEMBER);
        if news {
            saved.captions = seen.captions;
            saved.captions_at = now;
        }
        news
    }

    /// The spare knows that the pairing is over: nothing of it is left here.
    async fn forget_told(self: &Arc<Self>) -> bool {
        {
            let mut inner = lock(&self.inner);
            if !inner.told {
                return false;
            }
            inner.told = false;
            inner.saved = None;
            inner.secret.clear();
            inner.client = None;
            inner.heard = None;
        }
        self.persist_soon().await;
        true
    }

    /// Runs beside the server until this computer has to stop being the active one.
    pub async fn serve_beside(self: Arc<Self>, seen: impl Fn() -> Seen + Send + Sync + 'static) {
        let mut paired = self.paired.subscribe();
        let mut tasks = JoinSet::new();
        let mut linked = false;
        let mut noted: Option<Instant> = None;
        {
            let me = Arc::clone(&self);
            // Not in `tasks`: the address is held whether or not there is a spare.
            tokio::spawn(async move {
                let mut change = me.change.subscribe();
                loop {
                    tokio::select! {
                        _ = change.wait_for(|c| *c) => return,
                        () = tokio::time::sleep(HOLD) => {}
                    }
                    let holder = Arc::clone(&me);
                    let _ = blocking(move || holder.hold()).await;
                }
            });
        }
        loop {
            let there = lock(&self.inner).saved.is_some();
            if there != linked || paired.has_changed().unwrap_or(false) {
                paired.mark_unchanged();
                tasks.shutdown().await;
                if there {
                    self.keep_in_touch(&mut tasks).await;
                }
                linked = there;
            }
            if noted.is_none_or(|at| at.elapsed() >= BEAT) {
                noted = Some(Instant::now());
                if self.note(seen()) {
                    self.persist_soon().await;
                }
                self.forget_told().await;
            }
            if self.look(|_| Step::Stay) == Step::StepDown {
                tracing::warn!("this computer is no longer the active Relay: the other one is in charge, or this one is cut off from the network");
                self.step_down(false).await;
                self.release_address().await;
                return;
            }
            tokio::time::sleep(LOOK).await;
        }
    }
}
