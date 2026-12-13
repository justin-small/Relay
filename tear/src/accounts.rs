//! Accounts on a real SQLite file: sign-ins that should have ended have ended, one at a time and when requests overlap.

use std::future::Future;

use relay_auth::{Auth, Cost, Error, NewUser, Refusal, User, UserChanges};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tear_host::{Choice, Failure, Host, HostCtx, Hosts, Test, TestInfo, World};

const PIN: &str = "4821";

fn broken(e: impl std::fmt::Debug) -> Failure {
    Failure::assert("accounts-error", format!("{e:?}"))
}

/// Passwords are made at run time, so none is written in the source.
fn password(n: u32) -> String {
    format!("tear-{}-{n:04}", std::process::id())
}

pub struct App {
    rt: tokio::runtime::Runtime,
    auth: Auth,
    owner: User,
    user: User,
    device: i64,
    /// The user's current password, counted up at each change.
    password: u32,
    /// Session cookies and API tokens handed out, and whether each should still work.
    sessions: Vec<(String, bool)>,
    tokens: Vec<(String, bool)>,
    disabled: bool,
    _dir: crate::TrialDir,
}

impl App {
    fn run<T>(&self, f: impl Future<Output = T>) -> T {
        self.rt.block_on(f)
    }

    fn open() -> Result<Self, Failure> {
        let dir = crate::TrialDir::new("auth").map_err(broken)?;
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().map_err(broken)?;
        let (auth, owner, user, device) = rt.block_on(async {
            let auth = Auth::open(&dir.0.join("relay.db"), Cost::fast()).await.map_err(broken)?;
            let secret = password(0);
            let make = |username: &'static str, role: &'static str| NewUser { username, name: username, role, password: &secret, temporary: false };
            let owner = auth.create_user(make("owner", "owner"), None).await.map_err(broken)?;
            let user = auth.create_user(make("sam", "admin"), None).await.map_err(broken)?;
            auth.set_pin(&user, &secret, PIN).await.map_err(broken)?;
            let (cookie, _) = auth.trust_device("desk", &owner, "tear").await.map_err(broken)?;
            let device = auth.device_for(&cookie).await.map_err(broken)?.ok_or_else(|| broken("no device"))?.id;
            Ok::<_, Failure>((auth, owner, user, device))
        })?;
        Ok(Self { rt, auth, owner, user, device, password: 0, sessions: Vec::new(), tokens: Vec::new(), disabled: false, _dir: dir })
    }

    fn end_sessions(&mut self) {
        self.sessions.iter_mut().for_each(|s| s.1 = false);
    }

    /// Every cookie and token works exactly when it should.
    fn verify(&self) -> Result<(), Failure> {
        self.run(async {
            for (i, (cookie, live)) in self.sessions.iter().enumerate() {
                if self.auth.session_user(cookie).await.map_err(broken)?.is_some() != *live {
                    return Err(Failure::assert("session-validity", format!("session {i} should {}work", if *live { "" } else { "not " })));
                }
            }
            for (i, (token, live)) in self.tokens.iter().enumerate() {
                if self.auth.token_user(token).await.map_err(broken)?.is_some() != (*live && !self.disabled) {
                    return Err(Failure::assert("token-validity", format!("token {i} is wrong: made {live}, user disabled {}", self.disabled)));
                }
            }
            Ok(())
        })
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Action {
    SignIn,
    MakeToken,
    Disable,
    Enable,
    ResetPassword,
    ChangeOwnPassword,
    SignOutEverywhere,
    Demote,
    Promote,
    DeleteOwner,
    /// The user's own password change while an admin resets it.
    RacePasswordReset,
    /// The user sets a PIN while an admin resets the password.
    RacePinReset,
    /// Wrong PINs and then the right one, all in flight at once.
    PinBurst { wrong: usize },
}

struct AccountsHost;

impl Host for AccountsHost {
    type App = App;
    type Action = Action;
    type Reply = Value;
    type Snap = ();

    fn open(&self, _ctx: &HostCtx) -> Result<App, Failure> {
        App::open()
    }

    fn act(&self, app: &mut App, action: Action, _ctx: &HostCtx) -> Result<Value, Failure> {
        let (id, admin) = (app.user.id, app.owner.clone());
        match action {
            Action::SignIn => {
                if !app.disabled {
                    let user = app.run(app.auth.get_user(id)).map_err(broken)?.ok_or_else(|| broken("no user"))?;
                    let s = app.run(app.auth.start_session(&user, "password", None, "tear")).map_err(broken)?;
                    app.sessions.push((s.token, true));
                }
            }
            Action::MakeToken => {
                let user = app.run(app.auth.get_user(id)).map_err(broken)?.ok_or_else(|| broken("no user"))?;
                if !user.disabled && user.can("tokens.own") {
                    let (secret, _) = app.run(app.auth.create_token(&user, "script", None)).map_err(broken)?;
                    app.tokens.push((secret, true));
                }
            }
            Action::Disable | Action::Enable => {
                let off = matches!(action, Action::Disable);
                let change = UserChanges { disabled: Some(off), ..UserChanges::default() };
                app.run(app.auth.update_user(id, change, Some(&admin))).map_err(broken)?;
                app.disabled = off;
                if off {
                    app.end_sessions();
                }
            }
            Action::ResetPassword => {
                app.password += 1;
                app.run(app.auth.set_password(id, &password(app.password), true, Some(&admin))).map_err(broken)?;
                app.end_sessions();
            }
            Action::ChangeOwnPassword => {
                let (old, new) = (password(app.password), password(app.password + 1));
                let user = app.user.clone();
                app.run(app.auth.change_own_password(&user, &old, &new, None)).map_err(broken)?;
                app.password += 1;
                app.end_sessions();
            }
            Action::SignOutEverywhere => {
                app.run(app.auth.end_sessions(id, None)).map_err(broken)?;
                app.end_sessions();
            }
            Action::Demote | Action::Promote => {
                let role = if matches!(action, Action::Demote) { "operator" } else { "admin" };
                let change = UserChanges { role: Some(role), ..UserChanges::default() };
                app.run(app.auth.update_user(id, change, Some(&admin))).map_err(broken)?;
                if role == "operator" {
                    app.tokens.iter_mut().for_each(|t| t.1 = false);
                }
            }
            Action::DeleteOwner => match app.run(app.auth.delete_user(admin.id, None)) {
                Err(Error::Refused(Refusal::LastOwner)) => {}
                other => return Err(Failure::assert("last-owner-kept", format!("deleting the only owner answered {other:?}"))),
            },
            Action::RacePasswordReset => return race_password_reset(app),
            Action::RacePinReset => return race_pin_reset(app),
            Action::PinBurst { wrong } => return pin_burst(app, wrong),
        }
        app.verify()?;
        Ok(json!({}))
    }
}

/// In either order the admin's temporary password must be the one that works afterwards.
fn race_password_reset(app: &mut App) -> Result<Value, Failure> {
    let (old, mine, temp) = (password(app.password), password(app.password + 1), password(app.password + 2));
    let (auth, user, admin) = (app.auth.clone(), app.user.clone(), app.owner.clone());
    let (changed, temp_works, mine_works) = app.run(async {
        let own = auth.change_own_password(&user, &old, &mine, None);
        let reset = auth.set_password(user.id, &temp, true, Some(&admin));
        let (changed, reset) = tokio::join!(own, reset);
        reset.map_err(broken)?;
        let temp_works = auth.authenticate(&user.username, &temp).await.is_ok();
        let mine_works = auth.authenticate(&user.username, &mine).await.is_ok();
        Ok::<_, Failure>((changed.is_ok(), temp_works, mine_works))
    })?;
    Ok(json!({ "own_change_succeeded": changed, "temporary_password_works": temp_works, "own_password_works": mine_works }))
}

/// In either order the reset clears the PIN, or the PIN change is refused because the password is gone.
fn race_pin_reset(app: &mut App) -> Result<Value, Failure> {
    let (old, temp) = (password(app.password), password(app.password + 1));
    let (auth, user, admin) = (app.auth.clone(), app.user.clone(), app.owner.clone());
    let (pin_set, pin_works) = app.run(async {
        let mine = auth.set_pin(&user, &old, "7263");
        let reset = auth.set_password(user.id, &temp, true, Some(&admin));
        let (_, reset) = tokio::join!(mine, reset);
        reset.map_err(broken)?;
        let pin_set = auth.get_user(user.id).await.map_err(broken)?.is_some_and(|u| u.pin_set);
        Ok::<_, Failure>((pin_set, auth.authenticate_pin(user.id, "7263", Some(app.device)).await.is_ok()))
    })?;
    Ok(json!({ "pin_still_set": pin_set, "pin_signs_in": pin_works }))
}

/// The server answers PIN attempts concurrently, so this many can be in flight together.
fn pin_burst(app: &mut App, wrong: usize) -> Result<Value, Failure> {
    let (auth, id, device) = (app.auth.clone(), app.user.id, app.device);
    let right = app.run(async {
        let mut running = Vec::new();
        for n in 0..wrong {
            let auth = auth.clone();
            running.push(tokio::spawn(async move { auth.authenticate_pin(id, &format!("{:04}", 1000 + n), Some(device)).await.is_ok() }));
        }
        let last = tokio::spawn(async move { auth.authenticate_pin(id, PIN, Some(device)).await.is_ok() });
        for t in running {
            t.await.map_err(broken)?;
        }
        last.await.map_err(broken)
    })?;
    Ok(json!({ "wrong_sent_first": wrong, "right_pin_signed_in": right }))
}

fn send(w: &mut World<'_, ()>, action: Action) -> Result<(), Failure> {
    w.send("accounts", action);
    Ok(())
}

fn hosts() -> Hosts {
    Hosts::new().host("accounts", AccountsHost)
}

pub struct LifecycleTest;

impl Test for LifecycleTest {
    type State = ();
    type Action = Action;

    fn info(&self) -> TestInfo {
        crate::info("accounts-lifecycle", "sessions and tokens work exactly while they should", "accounts", 20)
    }

    fn hosts(&self) -> Hosts {
        hosts()
    }

    fn state(&self) {}

    fn choices(&self, w: &World<'_, ()>) -> Vec<Choice<Action>> {
        use Action::{ChangeOwnPassword, DeleteOwner, Demote, Disable, Enable, MakeToken, Promote, ResetPassword, SignIn, SignOutEverywhere};
        let mut out = vec![
            Choice::exact(SignIn).weight(5),
            Choice::exact(MakeToken).weight(3),
            Choice::exact(Disable),
            Choice::exact(Enable).weight(2),
            Choice::exact(ResetPassword),
            Choice::exact(SignOutEverywhere),
            Choice::exact(Demote),
            Choice::exact(Promote).weight(2),
            Choice::exact(DeleteOwner),
        ];
        if !w.app::<App>("accounts").disabled {
            out.push(Choice::exact(ChangeOwnPassword));
        }
        out
    }

    fn act(&self, w: &mut World<'_, ()>, action: Action) -> Result<(), Failure> {
        send(w, action)
    }
}

/// A test that is one overlapping step, judged by what its reply says.
macro_rules! race {
    ($name:ident, $id:literal, $what:literal, [$($action:expr),+], $ok:expr, $assertion:literal) => {
        pub struct $name;

        impl Test for $name {
            type State = ();
            type Action = Action;

            fn info(&self) -> TestInfo {
                crate::info($id, $what, "accounts", 1)
            }

            fn hosts(&self) -> Hosts {
                hosts()
            }

            fn state(&self) {}

            fn choices(&self, _w: &World<'_, ()>) -> Vec<Choice<Action>> {
                vec![$(Choice::exact($action)),+]
            }

            fn act(&self, w: &mut World<'_, ()>, action: Action) -> Result<(), Failure> {
                send(w, action)
            }

            fn reply(&self, _w: &mut World<'_, ()>, _sent: &tear_host::Sent, reply: Value) -> Result<(), Failure> {
                let ok: fn(&Value) -> bool = $ok;
                if ok(&reply) { Ok(()) } else { Err(Failure::assert($assertion, reply.to_string())) }
            }
        }
    };
}

race!(PasswordResetRace, "password-reset-race", "an admin's password reset wins over an overlapping own change",
    [Action::RacePasswordReset], |r| r["temporary_password_works"] == true, "admin-reset-holds");
race!(PinResetRace, "pin-reset-race", "a password reset leaves no PIN behind",
    [Action::RacePinReset], |r| r["pin_signs_in"] == false && r["pin_still_set"] == false, "reset-clears-pin");
race!(PinBurst, "pin-burst", "the PIN is cleared after five wrong tries, however they arrive",
    // Well over five, so the right PIN cannot be among the first five counted just by being scheduled early.
    [Action::PinBurst { wrong: 20 }, Action::PinBurst { wrong: 40 }], |r| r["right_pin_signed_in"] == false, "five-tries-only");
