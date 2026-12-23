//! Failed sign-ins per client address (app/main.py `_login_failed`, `_login_locked`): five failures lock an address for ten
//! minutes (#278). Shared by password sign-in, PIN sign-in, first-run setup and the password change.
//!
//! The server keeps the table on disk (`Lockout::persisted`, #691), so a restart does not hand a guesser a fresh five tries, and it
//! counts failures per account as well as per address (a LAN NAT shares one address across many people, and a guesser can change
//! address). An account takes more failures to lock than an address does, so one stranger cannot lock someone out with a few tries.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const MAX_FAILS: u32 = 5;
pub const LOCKOUT: Duration = Duration::from_secs(600);
/// Failures against one account, from any address, that lock it for `LOCKOUT`.
pub const ACCOUNT_MAX_FAILS: u32 = 20;
/// Every failed attempt costs this long before it is answered, so a guesser on the venue LAN is capped long before the
/// lock-out bites and an operator who mistyped waits under a second.
pub const FAIL_DELAY: Duration = Duration::from_millis(750);
const KEEP_AT_MOST: usize = 4096;

#[derive(Default)]
pub struct Lockout {
    fails: Mutex<HashMap<String, (u32, Instant)>>,
    file: Option<PathBuf>,
}

/// An account's key in the table: `user:` and its name folded, so `Ann` and `ann ` are one.
fn user_key(name: &str) -> String {
    format!("user:{}", name.trim().to_lowercase())
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Lockout {
    pub fn new() -> Self {
        Self::default()
    }

    /// A table kept in `file` (a JSON object of `key: [count, unix seconds of the last failure]`). What is there and still inside the
    /// lock-out window is loaded; a missing or damaged file is an empty table.
    pub fn persisted(file: PathBuf) -> Self {
        let now = Instant::now();
        let age = unix_now();
        let mut fails = HashMap::new();
        if let Some(saved) = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<HashMap<String, (u32, u64)>>(&b).ok()) {
            for (key, (count, at)) in saved {
                let since = Duration::from_secs(age.saturating_sub(at));
                if count > 0 && since < LOCKOUT {
                    if let Some(last) = now.checked_sub(since) {
                        fails.insert(key, (count, last));
                    }
                }
            }
        }
        Self { fails: Mutex::new(fails), file: Some(file) }
    }

    /// Write the table (owner-only, beside where it is read); a failure is logged and the table stays in memory.
    fn save(&self, fails: &HashMap<String, (u32, Instant)>) {
        let Some(file) = &self.file else { return };
        let now = Instant::now();
        let at = unix_now();
        let out: HashMap<&String, (u32, u64)> = fails.iter().filter(|(_, (_, last))| now.saturating_duration_since(*last) < LOCKOUT).map(|(k, (c, last))| (k, (*c, at.saturating_sub(now.saturating_duration_since(*last).as_secs())))).collect();
        let Ok(bytes) = serde_json::to_vec(&out) else { return };
        let tmp = file.with_extension("json.tmp");
        let written = std::fs::write(&tmp, bytes).and_then(|()| {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
            }
            std::fs::rename(&tmp, file)
        });
        if let Err(e) = written {
            tracing::warn!("the sign-in lock-outs could not be saved to {}: {e}", file.display());
        }
    }

    /// Time of lock-out left for this address, or `None` when it may try.
    pub fn locked(&self, ip: &str) -> Option<Duration> {
        self.locked_at(ip, Instant::now())
    }

    pub fn locked_at(&self, ip: &str, at: Instant) -> Option<Duration> {
        self.locked_key(ip, MAX_FAILS, at)
    }

    /// Time of lock-out left for this account, or `None`.
    pub fn user_locked(&self, name: &str) -> Option<Duration> {
        self.locked_key(&user_key(name), ACCOUNT_MAX_FAILS, Instant::now())
    }

    fn locked_key(&self, key: &str, max: u32, at: Instant) -> Option<Duration> {
        let mut fails = self.fails.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let &(count, last) = fails.get(key)?;
        if count < max {
            return None;
        }
        let used = at.saturating_duration_since(last);
        if used >= LOCKOUT {
            fails.remove(key);
            self.save(&fails);
            return None;
        }
        Some(LOCKOUT.saturating_sub(used))
    }

    /// Count one failed attempt against an account; true when this one locked it.
    pub fn user_failed(&self, name: &str) -> bool {
        self.failed_key(&user_key(name), ACCOUNT_MAX_FAILS, Instant::now())
    }

    /// Who is locked now: `(key, time left)`, an address or `user:<name>`.
    pub fn active(&self) -> Vec<(String, Duration)> {
        let now = Instant::now();
        let fails = self.fails.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out: Vec<(String, Duration)> = fails
            .iter()
            .filter_map(|(k, &(count, last))| {
                let max = if k.starts_with("user:") { ACCOUNT_MAX_FAILS } else { MAX_FAILS };
                let used = now.saturating_duration_since(last);
                (count >= max && used < LOCKOUT).then(|| (k.clone(), LOCKOUT.saturating_sub(used)))
            })
            .collect();
        out.sort();
        out
    }

    /// Count one failed attempt. Returns true when this one started a lock-out (the caller writes it to the audit log; the
    /// attempts refused during the lock-out are not, they would only fill it).
    pub fn failed(&self, ip: &str) -> bool {
        self.failed_at(ip, Instant::now())
    }

    pub fn failed_at(&self, ip: &str, at: Instant) -> bool {
        self.failed_key(ip, MAX_FAILS, at)
    }

    fn failed_key(&self, ip: &str, max: u32, at: Instant) -> bool {
        let mut fails = self.fails.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if fails.len() >= KEEP_AT_MOST {
            fails.retain(|_, (_, last)| at.saturating_duration_since(*last) < LOCKOUT);
        }
        // Still full of fresh names: the oldest that locks nobody goes, so a flood of names cannot grow the table.
        while fails.len() >= KEEP_AT_MOST && !fails.contains_key(ip) {
            let oldest = fails.iter().min_by_key(|(k, (c, last))| (*c >= if k.starts_with("user:") { ACCOUNT_MAX_FAILS } else { MAX_FAILS }, *last)).map(|(k, _)| k.clone());
            let Some(oldest) = oldest else { break };
            fails.remove(&oldest);
        }
        let (mut count, last) = fails.get(ip).copied().unwrap_or((0, at));
        // A quiet lock-out window clears the slate rather than accumulating forever.
        if count > 0 && at.saturating_duration_since(last) > LOCKOUT {
            count = 0;
        }
        count += 1;
        fails.insert(ip.to_string(), (count, at));
        self.save(&fails);
        count == max
    }

    /// A successful sign-in clears the address's count.
    pub fn clear(&self, ip: &str) {
        let mut fails = self.fails.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if fails.remove(ip).is_some() {
            self.save(&fails);
        }
    }

    /// A successful sign-in to an account clears the account's count.
    pub fn user_clear(&self, name: &str) {
        self.clear(&user_key(name));
    }
}

/// The sentence for a locked address (`_locked_sentence`).
pub fn sentence(left: Duration) -> String {
    format!("Too many attempts. Try again in {} min.", left.as_secs() / 60 + 1)
}
