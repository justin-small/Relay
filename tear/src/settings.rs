//! config.json: changes made at the same moment, through two stores on one file, are all kept.

use std::sync::Arc;

use relay_config::settings::Settings;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Sent, Test, TestInfo, World};

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Action {
    /// Several threads each add one through `update`, spread over both stores.
    Count { threads: u64 },
    /// `update` on one store while the other saves a different key.
    UpdateAndSave { px: u64 },
    /// Someone edits the file by hand.
    HandEdit { n: u64 },
}

pub struct App {
    stores: [Arc<Settings>; 2],
    _dir: crate::TrialDir,
}

fn broken(e: impl std::fmt::Debug) -> Failure {
    Failure::assert("settings-error", format!("{e:?}"))
}

fn add_one(store: &Settings) -> Result<(), Failure> {
    store
        .update(|cfg| {
            let n = cfg["tear_count"].as_u64().unwrap_or(0);
            cfg["tear_count"] = json!(n + 1);
            Ok::<_, ()>(())
        })
        .map_err(broken)?
        .map_err(broken)?;
    Ok(())
}

struct SettingsHost;

impl Host for SettingsHost {
    type App = App;
    type Action = Action;
    type Reply = Value;
    type Snap = ();

    fn open(&self, _ctx: &HostCtx) -> Result<App, Failure> {
        let dir = crate::TrialDir::new("settings").map_err(broken)?;
        let path = dir.0.join("config.json");
        let stores = [Arc::new(Settings::new(&path)), Arc::new(Settings::new(&path))];
        stores[0].ensure_file(None).map_err(broken)?;
        Ok(App { stores, _dir: dir })
    }

    fn act(&self, app: &mut App, action: Action, _ctx: &HostCtx) -> Result<Value, Failure> {
        let [a, b] = &app.stores;
        match action {
            Action::Count { threads } => std::thread::scope(|s| {
                let running: Vec<_> = (0..threads).map(|i| s.spawn(move || add_one(if i % 2 == 0 { a } else { b }))).collect();
                running.into_iter().try_for_each(|t| t.join().map_err(|_| broken("a thread panicked"))?)
            })?,
            Action::UpdateAndSave { px } => std::thread::scope(|s| {
                let first = s.spawn(|| add_one(a));
                b.save(&json!({ "default_font_px": px }), &[]).map_err(broken)?;
                first.join().map_err(|_| broken("a thread panicked"))?
            })?,
            Action::HandEdit { n } => {
                let mut raw = a.read_raw();
                raw["tear_hand"] = json!(n);
                std::fs::write(a.path(), raw.to_string()).map_err(broken)?;
                add_one(b)?;
            }
        }
        Ok(a.read_raw())
    }
}

#[derive(Default, Serialize)]
pub struct State {
    count: u64,
    px: Option<u64>,
    hand: Option<u64>,
}

pub struct SettingsTest;

impl Test for SettingsTest {
    type State = State;
    type Action = Action;

    fn info(&self) -> TestInfo {
        crate::info("settings-no-lost-update", "changes made together are all saved", "settings", 8)
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("settings", SettingsHost)
    }

    fn state(&self) -> State {
        State::default()
    }

    fn choices(&self, _w: &World<'_, State>) -> Vec<Choice<Action>> {
        vec![
            Choice::exact(Action::Count { threads: 2 }),
            Choice::exact(Action::Count { threads: 8 }),
            Choice::exact(Action::UpdateAndSave { px: 20 }),
            Choice::exact(Action::UpdateAndSave { px: 72 }),
            Choice::exact(Action::HandEdit { n: 1 }),
            Choice::exact(Action::HandEdit { n: 2 }),
        ]
    }

    fn act(&self, w: &mut World<'_, State>, action: Action) -> Result<(), Failure> {
        w.send("settings", action);
        Ok(())
    }

    fn reply(&self, w: &mut World<'_, State>, sent: &Sent, file: Value) -> Result<(), Failure> {
        match sent.decode::<Action>()? {
            Action::Count { threads } => w.state.count += threads,
            Action::UpdateAndSave { px } => {
                w.state.count += 1;
                w.state.px = Some(px);
            }
            Action::HandEdit { n } => {
                w.state.count += 1;
                w.state.hand = Some(n);
            }
        }
        let checks = [
            ("every-update-kept", file["tear_count"].as_u64(), Some(w.state.count)),
            ("save-kept", w.state.px.and(file["default_font_px"].as_u64()), w.state.px),
            ("hand-edit-kept", file["tear_hand"].as_u64(), w.state.hand),
        ];
        for (name, got, expect) in checks {
            if got != expect {
                return Err(Failure::assert(name, format!("the file has {got:?}, expected {expect:?}")));
            }
        }
        Ok(())
    }
}
