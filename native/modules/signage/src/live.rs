//! What changes reach the players, and what each screen reports it is playing (`live.py`, #205).
//!
//! `version` goes up on every signage change. Each player's event stream checks it once a second and, when it has moved, works out that
//! screen's state again and sends it only if it differs. Players report the item they are showing, which the admin page lists with when
//! each screen was last heard from. Both live in memory: a restart loses nothing that matters, since players reconnect and report again.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const NOW_MAX: usize = 500;

/// The most items one report may name as not loading.
pub const SKIPPED_MAX: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub item_id: Option<i64>,
    pub label: String,
    /// The items that would not load on their last turn.
    pub skipped: Vec<i64>,
    pub since: f64,
    pub seen: f64,
}

#[derive(Default)]
pub struct Live {
    version: AtomicU64,
    now: Mutex<HashMap<String, Now>>,
    /// Screen slug -> the "once" pushes it has finished playing (#207).
    done: Mutex<HashMap<String, BTreeSet<i64>>>,
}

/// A screen has at most one push per target (its own, its group's, all screens), so this is far more than are ever in the table.
const DONE_PER_SCREEN: usize = 16;

fn epoch() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

impl Live {
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::SeqCst)
    }

    pub fn bump(&self) {
        self.version.fetch_add(1, Ordering::SeqCst);
    }

    pub fn report(&self, slug: &str, item_id: Option<i64>, label: &str, skipped: Vec<i64>) {
        let mut map = self.now.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !map.contains_key(slug) && map.len() >= NOW_MAX {
            return;
        }
        let at = epoch();
        let since = map.get(slug).filter(|p| p.item_id == item_id).map_or(at, |p| p.since);
        map.insert(slug.to_owned(), Now { item_id, label: label.chars().take(120).collect(), skipped, since, seen: at });
    }

    pub fn playing(&self, slug: &str) -> Option<Now> {
        self.now.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(slug).cloned()
    }

    pub fn forget(&self, slug: Option<&str>) {
        let mut map = self.now.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match slug {
            Some(s) => {
                map.remove(s);
            }
            None => map.clear(),
        }
    }

    /// A player says it has played a "once" push to its end.
    pub fn done(&self, slug: &str, push_id: i64) {
        {
            let mut map = self.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if map.contains_key(slug) || map.len() < NOW_MAX {
                let set = map.entry(slug.to_owned()).or_default();
                set.insert(push_id);
                if set.len() > DONE_PER_SCREEN {
                    set.pop_first();
                }
            }
        }
        self.bump();
    }

    pub fn has_done(&self, slug: &str, push_id: i64) -> bool {
        self.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(slug).is_some_and(|s| s.contains(&push_id))
    }

    /// Forget finished pushes that are no longer in the takeover table (`kept`). Ids are never used twice.
    pub fn done_keep(&self, kept: &BTreeSet<i64>) {
        let mut map = self.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        map.retain(|_, set| {
            set.retain(|id| kept.contains(id));
            !set.is_empty()
        });
    }

    pub fn done_clear(&self) {
        self.done.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
    }
}
