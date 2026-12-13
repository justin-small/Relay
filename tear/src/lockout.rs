//! Sign-in lock-outs on a virtual clock: five failures lock an address for ten minutes, and nothing else does.

use std::time::{Duration, Instant};

use relay_auth::lockout::{Lockout, LOCKOUT, MAX_FAILS};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Sent, Test, TestInfo, World};

const WHO: [&str; 2] = ["10.0.0.1", "10.0.0.2"];

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Action {
    Fail { who: usize },
    Clear { who: usize },
    Wait { secs: u64 },
}

pub struct App {
    lockout: Lockout,
    start: Instant,
    elapsed: u64,
}

impl App {
    fn now(&self) -> Instant {
        self.start + Duration::from_secs(self.elapsed)
    }

    /// Seconds left for each address, as the server would see it now.
    fn left(&self) -> Vec<Option<u64>> {
        WHO.iter().map(|ip| self.lockout.locked_at(ip, self.now()).map(|d| d.as_secs())).collect()
    }
}

struct LockoutHost;

impl Host for LockoutHost {
    type App = App;
    type Action = Action;
    type Reply = Value;
    type Snap = ();

    fn open(&self, _ctx: &HostCtx) -> Result<App, Failure> {
        Ok(App { lockout: Lockout::new(), start: Instant::now(), elapsed: 0 })
    }

    fn act(&self, app: &mut App, action: Action, _ctx: &HostCtx) -> Result<Value, Failure> {
        match action {
            Action::Fail { who } => {
                // The server only counts a failure for an address that is not locked.
                let ip = WHO.get(who).copied().unwrap_or(WHO[0]);
                if app.lockout.locked_at(ip, app.now()).is_none() {
                    app.lockout.failed_at(ip, app.now());
                }
            }
            Action::Clear { who } => app.lockout.clear(WHO.get(who).copied().unwrap_or(WHO[0])),
            Action::Wait { secs } => app.elapsed += secs,
        }
        Ok(json!({ "at": app.elapsed, "left": app.left() }))
    }
}

#[derive(Default, Serialize)]
pub struct State {
    /// For each address: failures still counting, and when the last one was.
    fails: [(u32, u64); 2],
}

pub struct LockoutTest;

impl Test for LockoutTest {
    type State = State;
    type Action = Action;

    fn info(&self) -> TestInfo {
        crate::info("lockout", "five failures lock an address for ten minutes", "lockout", 30)
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("lockout", LockoutHost)
    }

    fn state(&self) -> State {
        State::default()
    }

    fn choices(&self, _w: &World<'_, State>) -> Vec<Choice<Action>> {
        let mut out = vec![Choice::exact(Action::Fail { who: 0 }).weight(8), Choice::exact(Action::Fail { who: 1 }).weight(3)];
        out.extend([Choice::exact(Action::Clear { who: 0 }), Choice::exact(Action::Clear { who: 1 })]);
        out.extend([1, 599, 600, 601].map(|secs| Choice::exact(Action::Wait { secs })));
        out
    }

    fn act(&self, w: &mut World<'_, State>, action: Action) -> Result<(), Failure> {
        w.send("lockout", action);
        Ok(())
    }

    fn reply(&self, w: &mut World<'_, State>, sent: &Sent, reply: Value) -> Result<(), Failure> {
        let at = reply["at"].as_u64().unwrap_or(0);
        let ten = LOCKOUT.as_secs();
        match sent.decode::<Action>()? {
            Action::Fail { who } => {
                if let Some((count, last)) = w.state.fails.get_mut(who) {
                    let locked = *count >= MAX_FAILS && at - *last < ten;
                    if !locked {
                        // A lock-out that ran out, or a quiet window, clears the slate.
                        if (*count >= MAX_FAILS && at - *last >= ten) || at - *last > ten {
                            *count = 0;
                        }
                        *count += 1;
                        *last = at;
                    }
                }
            }
            Action::Clear { who } => {
                if let Some(f) = w.state.fails.get_mut(who) {
                    f.0 = 0;
                }
            }
            Action::Wait { .. } => {}
        }
        for (i, (count, last)) in w.state.fails.iter().enumerate() {
            let expect = (*count >= MAX_FAILS && at - *last < ten).then(|| ten - (at - *last));
            let got = reply["left"][i].as_u64();
            if got != expect {
                return Err(Failure::assert("lockout-time-left", format!("address {i}: {got:?} s left, expected {expect:?}")));
            }
        }
        Ok(())
    }
}
