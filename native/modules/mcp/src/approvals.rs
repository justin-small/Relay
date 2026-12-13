//! The calls from outside AI apps that wait for a person to say yes on the Command Center page. Nothing a client or a model
//! sends can answer one: only a signed-in browser.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};

use relay_core::access::Caller;
use serde_json::{json, Value};
use tokio::sync::oneshot;

pub const WAITING_MAX: usize = 32;
const PER_PERSON: usize = 8;

struct Waiting {
    user: i64,
    name: String,
    client: String,
    words: String,
    needs: BTreeSet<&'static str>,
    answer: oneshot::Sender<bool>,
}

/// Who may answer: the person whose key asked, or someone who runs Command Center and may do it themselves.
fn may(waiting: &Waiting, who: &Caller) -> bool {
    waiting.user == who.id || (who.can("mcp.manage") && waiting.needs.iter().all(|p| who.can(p)))
}

#[derive(Default)]
pub struct Approvals {
    next: Mutex<(u64, BTreeMap<u64, Waiting>)>,
}

impl Approvals {
    /// Ask. `None` when too many are waiting already.
    pub fn ask(&self, who: &Caller, client: &str, words: String, needs: BTreeSet<&'static str>) -> Option<(u64, oneshot::Receiver<bool>)> {
        let (send, hear) = oneshot::channel();
        let mut held = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        if held.1.len() >= WAITING_MAX || held.1.values().filter(|w| w.user == who.id).count() >= PER_PERSON {
            return None;
        }
        held.0 += 1;
        let id = held.0;
        held.1.insert(id, Waiting { user: who.id, name: who.shown().to_owned(), client: client.to_owned(), words, needs, answer: send });
        Some((id, hear))
    }

    /// What this person can answer, oldest first.
    pub fn waiting(&self, who: &Caller) -> Vec<Value> {
        let held = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        held.1.iter().filter(|(_, w)| may(w, who)).map(|(id, w)| json!({"id": id, "name": w.name, "client": w.client, "words": w.words})).collect()
    }

    /// Say yes or no; the words of what was answered, or `None` when it is gone or not theirs to answer.
    pub fn answer(&self, id: u64, who: &Caller, yes: bool) -> Option<String> {
        let mut held = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        if !held.1.get(&id).is_some_and(|w| may(w, who)) {
            return None;
        }
        let waiting = held.1.remove(&id)?;
        waiting.answer.send(yes).ok()?;
        Some(waiting.words)
    }

    pub fn drop_one(&self, id: u64) {
        self.next.lock().unwrap_or_else(PoisonError::into_inner).1.remove(&id);
    }

    /// Everything waiting is refused: the module is going off.
    pub fn clear(&self) {
        self.next.lock().unwrap_or_else(PoisonError::into_inner).1.clear();
    }
}
