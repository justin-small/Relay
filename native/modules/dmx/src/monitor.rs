//! What each watched universe is doing: its sources, which one wins, and whether it has gone quiet. Time is passed in, so the rules are tested
//! without waiting.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use crate::packet::{Frame, SLOTS};
use crate::settings::Protocol;

/// E1.31's network data loss timeout.
pub const SOURCE_TIMEOUT: Duration = Duration::from_millis(2500);
/// How long a universe that was heard must be silent before the alert is raised.
pub const LOSS_HOLD: Duration = Duration::from_secs(5);
/// More sources than this on one universe are not followed.
pub const MAX_SOURCES: usize = 8;

pub struct Source {
    pub address: IpAddr,
    pub cid: [u8; 16],
    pub name: String,
    pub priority: u8,
    pub levels: Box<[u8; SLOTS]>,
    pub last: Instant,
}

impl Source {
    fn live(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last) < SOURCE_TIMEOUT
    }
}

#[derive(Default)]
pub struct Watch {
    sources: Vec<Source>,
    /// When the last packet arrived, ever.
    pub last: Option<Instant>,
}

impl Watch {
    pub fn packet(&mut self, address: IpAddr, frame: Frame, now: Instant) {
        self.sources.retain(|s| s.live(now));
        let at = self.sources.iter().position(|s| s.address == address && s.cid == frame.cid);
        if frame.terminated {
            if let Some(at) = at {
                self.sources.remove(at);
            }
            return;
        }
        self.last = Some(now);
        let source = Source { address, cid: frame.cid, name: frame.name, priority: frame.priority, levels: frame.levels, last: now };
        if let Some(s) = at.and_then(|at| self.sources.get_mut(at)) {
            *s = source;
        } else if self.sources.len() < MAX_SOURCES {
            self.sources.push(source);
        }
    }

    pub fn sources(&self, now: Instant) -> impl Iterator<Item = &Source> {
        self.sources.iter().filter(move |s| s.live(now))
    }

    /// The levels a receiver would show: the highest priority wins, and equals merge highest-takes-precedence. `None` when nothing is sending.
    pub fn merged(&self, now: Instant) -> Option<Box<[u8; SLOTS]>> {
        let top = self.sources(now).map(|s| s.priority).max()?;
        let mut out = Box::new([0u8; SLOTS]);
        for s in self.sources(now).filter(|s| s.priority == top) {
            for (to, from) in out.iter_mut().zip(s.levels.iter()) {
                *to = (*to).max(*from);
            }
        }
        Some(out)
    }

    /// `ok`, `conflict` (two sources share the top priority), `lost` (was sending, now silent) or `waiting` (never heard).
    pub fn state(&self, now: Instant) -> &'static str {
        match self.sources(now).map(|s| s.priority).max() {
            Some(top) if self.sources(now).filter(|s| s.priority == top).count() > 1 => "conflict",
            Some(_) => "ok",
            None if self.last.is_some() => "lost",
            None => "waiting",
        }
    }

    /// Silent long enough to alert about (only a universe that was heard).
    pub fn gone(&self, now: Instant) -> bool {
        self.last.is_some_and(|t| now.saturating_duration_since(t) >= LOSS_HOLD)
    }
}

/// A source's name as the page shows it.
pub fn source_label(protocol: Protocol, s: &Source) -> String {
    if s.name.is_empty() {
        format!("{} at {}", protocol.label(), s.address)
    } else {
        format!("{} ({})", s.name, s.address)
    }
}
