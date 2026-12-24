//! First run (#768, `admin_setup` and `admin_import` of `app/main.py`): the form that makes the first Owner and signs them in, and
//! the import of an old Docker install. Both work only while no account exists.

use std::path::{Path, PathBuf};

use relay_config::importdocker::{self, Failure};
use relay_core::Registry;

use super::request::{Who, form, field, failure, detail, see_other, home_for, set_cookie};
use super::{json, Arc, State, Accounts, Value, Response, setupcode, Conn, Request, lockout, ConstantTimeEq, Record, MISMATCH, NewUser, Error, Map, ADMIN_COOKIE, Shared, Router, post};

const BAD_TOKEN: &str = "That admin token is not right.";
const BAD_CODE: &str = "That setup code is not right.";
const LOCAL_ONLY: &str = "Finish setting up Relay on the computer it runs on: open this page there.";
const ALREADY_SET_UP: &str = "Relay is already set up. Sign in instead.";
const UNREADABLE: &str = "The old folder could not be read.";
const NOT_UPDATED: &str = "Relay could not bring the old settings up to date, so schedules, the audio input or blocked terms may be missing. Check them after you sign in.";
const NOT_LOADED: &str =
    "Relay could not read the imported settings. Check the Relay log before you go on.";
const NOT_SWITCHED: &str =
    "Relay could not switch on the modules the old settings use. Turn them on in Modules.";

const JOINED: &str = "This computer is now the spare. It copies everything from the main Relay and takes over by itself if that one stops. In a moment this address shows the main Relay's sign-in page.";

enum Barred {
    /// It has to be done at the machine.
    Elsewhere,
    /// The sentence, and what was wrong.
    Wrong(&'static str, &'static str),
}

/// What first run needs beyond the accounts.
pub struct FirstRun {
    /// The folder holding `static/` and `templates/`; the packaged blocklist.txt is beside it.
    pub app_dir: PathBuf,
    /// Modules an import sets up are switched on and started. `None` in a test with no modules.
    pub registry: Option<Arc<Registry>>,
    /// Lets a new install become the spare of another Relay.
    pub spare: Option<Arc<crate::spare::Spare>>,
}

type FirstState = State<(Arc<Accounts>, Arc<FirstRun>)>;

/// Done from the machine itself. Behind a proxy `who.ip` is the client the proxy reports, not the peer.
fn local(who: &Who) -> bool {
    ["127.0.0.1", "::1", "localhost", "::ffff:127.0.0.1"].contains(&who.ip.as_str())
}

/// What a setup page shows besides the form itself.
#[derive(Default)]
pub(super) struct Shown<'a> {
    pub error: &'a str,
    pub notice: &'a str,
    pub username: &'a str,
    pub name: &'a str,
    pub church: &'a str,
    /// It has just become a spare: only the notice is shown.
    pub joined: bool,
}

impl Accounts {
    fn state_dir(&self) -> &Path {
        self.config_path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."))
    }

    /// The admin token in config.json, opened; `""` when there is none.
    pub(super) fn admin_token(&self) -> String {
        match self.settings().get() {
            Ok(cfg) => cfg.get("admin_token").and_then(Value::as_str).unwrap_or("").trim().to_owned(),
            Err(e) => {
                tracing::error!("config.json could not be read for the admin token: {}", e.cause().unwrap_or(""));
                String::new()
            }
        }
    }

    pub(super) fn setup_page(&self, who: &Who, shown: Shown<'_>, status: u16) -> Response {
        let token_set = !self.admin_token().is_empty();
        let code_set = !token_set && self.setup_code() && !setupcode::active(self.state_dir()).is_empty();
        Accounts::render(
            self,
            "login.html",
            json!({"mode": "setup", "error": shown.error, "notice": shown.notice, "username": shown.username, "name": shown.name, "church": shown.church, "joined": shown.joined,
                   "token_set": token_set, "code_set": code_set, "remote": !token_set && !code_set && !local(who)}),
            status,
        )
    }

    /// At start-up: say how to finish setting up, or drop a setup code that is no longer needed.
    pub async fn announce_first_run(&self) {
        if !self.admin_token().is_empty() {
            return;
        }
        match self.any_users().await {
            Ok(true) if self.setup_code() => setupcode::clear(self.state_dir()),
            Ok(false) if self.setup_code() => match setupcode::prepare(self.state_dir()) {
                Ok(code) => println!(
                    "\n  Relay is waiting for its first Owner. From any device on this network open the operator panel\n  and enter this setup code:\n      {code}\n  (shown again by: journalctl -u relay | grep -A1 'setup code')\n"
                ),
                Err(e) => tracing::error!("the setup code could not be written: {e}"),
            },
            Ok(false) => tracing::info!("No users yet: open the operator panel on this computer to finish setting up Relay."),
            Ok(true) => {}
            Err(e) => tracing::warn!("could not tell whether anyone has an account: {e:?}"),
        }
    }

    /// Why this request may not set Relay up: it needs the admin token or the setup code where there is one, and otherwise has to
    /// come from the machine itself.
    fn barred(&self, who: &Who, token: &str) -> Option<Barred> {
        let real = self.admin_token();
        if !real.is_empty() {
            (!bool::from(token.as_bytes().ct_eq(real.as_bytes()))).then_some(Barred::Wrong(BAD_TOKEN, "admin token"))
        } else if self.setup_code() && !setupcode::active(self.state_dir()).is_empty() {
            // A headless install: the code printed by the installer stands in for being at the machine.
            (!setupcode::matches(self.state_dir(), token)).then_some(Barred::Wrong(BAD_CODE, "setup code"))
        } else {
            (!local(who)).then_some(Barred::Elsewhere)
        }
    }

    async fn setup_refused(&self, who: &Who, what: &str) {
        self.auth.record("setup.failed", &format!("First-run setup refused: wrong {what}"), Record { ip: &who.ip, ..Default::default() }).await;
        self.fail(&who.ip, None).await;
    }

    /// Make this new install the spare of the Relay whose page shows the code (#1136).
    async fn admin_spare(State((acc, first)): FirstState, conn: Option<axum::Extension<Conn>>, req: Request) -> Response {
        let who = Who::of(req.headers(), conn.map(|c| c.0));
        let body = axum::body::to_bytes(req.into_body(), 1 << 16).await.unwrap_or_default();
        let f = form(&body);
        let refused = |error: &str, status: u16| acc.setup_page(&who, Shown { error, ..Default::default() }, status);
        if let Some(left) = acc.locked_for(&who.ip, None, "/admin/spare") {
            return refused(&lockout::sentence(left), 429);
        }
        let _guard = acc.first_run_lock.lock().await;
        match acc.any_users().await {
            Ok(false) => {}
            Ok(true) => return Accounts::login_page(&acc, &who, ALREADY_SET_UP, 403, "", false, None).await,
            Err(e) => return failure(e),
        }
        match acc.barred(&who, f.get("token").map_or("", String::as_str).trim()) {
            None => {}
            Some(Barred::Elsewhere) => return refused(LOCAL_ONLY, 403),
            Some(Barred::Wrong(sentence, what)) => {
                acc.setup_refused(&who, what).await;
                return refused(sentence, 401);
            }
        }
        let Some(spare) = &first.spare else { return detail(404, "Not found") };
        match spare.join(&field(&f, "main", 300), &field(&f, "pairing", 60)).await {
            Ok(()) => {
                setupcode::clear(acc.state_dir());
                acc.setup_page(&who, Shown { notice: JOINED, joined: true, ..Default::default() }, 200)
            }
            Err(why) => refused(&why, 400),
        }
    }

    async fn admin_setup(State((acc, _)): FirstState, conn: Option<axum::Extension<Conn>>, req: Request) -> Response {
        let who = Who::of(req.headers(), conn.map(|c| c.0));
        let body = axum::body::to_bytes(req.into_body(), 1 << 16).await.unwrap_or_default();
        let f = form(&body);
        let (username, name, church) = (field(&f, "username", 100), field(&f, "name", 200), field(&f, "church", relay_show::org::NAME_MAX));
        let again = |error: &'static str| Shown { error, username: &username, name: &name, church: &church, ..Default::default() };
        if let Some(left) = acc.locked_for(&who.ip, None, "/admin/setup") {
            let sentence = lockout::sentence(left);
            return acc.setup_page(&who, Shown { error: &sentence, username: &username, name: &name, church: &church, ..Default::default() }, 429);
        }

        // One first-run setup at a time, so two valid posts arriving together cannot both create an Owner.
        let guard = acc.first_run_lock.lock().await;
        match acc.any_users().await {
            Ok(false) => {}
            Ok(true) => return Accounts::login_page(&acc, &who, ALREADY_SET_UP, 403, "", false, None).await,
            Err(e) => return failure(e),
        }
        let token = f.get("token").map_or("", String::as_str).trim();
        let real = acc.admin_token();
        match acc.barred(&who, token) {
            None => {}
            Some(Barred::Elsewhere) => return acc.setup_page(&who, Shown { error: LOCAL_ONLY, ..Default::default() }, 403),
            Some(Barred::Wrong(sentence, what)) => {
                drop(guard);
                acc.setup_refused(&who, what).await;
                return acc.setup_page(&who, again(sentence), 401);
            }
        }
        let password = f.get("password").map_or("", String::as_str);
        if password != f.get("confirm").map_or("", String::as_str) {
            return acc.setup_page(&who, again(MISMATCH), 400);
        }
        let new = NewUser { username: &username, name: &name, role: "owner", password, temporary: false };
        let user = match acc.auth.create_user(new, None).await {
            Ok(u) => u,
            Err(Error::Refused(r)) => return acc.setup_page(&who, again(r.message()), r.status()),
            Err(e) => return failure(e),
        };
        // The church's name belongs to the organization in relay.db, not to config.json. A form without one (an old import) leaves it to be named later.
        if !church.is_empty() {
            if let Err(e) = relay_show::org::Org::new(acc.auth.pool().clone()).set_name(&church).await {
                tracing::error!("the church's name could not be saved: {e:?}");
                if let Err(e) = acc.auth.discard_first_owner(user.id).await {
                    tracing::error!("the new Owner could not be taken back: {e:?}");
                }
                return detail(500, "Something went wrong inside Relay");
            }
        }
        let api_key: String = f.get("api_key").map_or_default(|k| k.trim().chars().take(300).collect());
        let mut changes = Map::new();
        if !api_key.is_empty() {
            changes.insert("openai_api_key".into(), json!(api_key));
        }
        if !real.is_empty() {
            // The shared token did its one job (it made the first Owner); accounts replace it.
            changes.insert("admin_token".into(), json!(""));
        }
        if !changes.is_empty() {
            if let Err(e) = acc.settings().save(&Value::Object(changes), &[]) {
                tracing::error!("first-run settings could not be saved: {}", e.cause().unwrap_or(""));
                // No Owner without the settings: the form, and the setup code, work again.
                if let Err(e) = acc.auth.discard_first_owner(user.id).await {
                    tracing::error!("the new Owner could not be taken back: {e:?}");
                }
                return detail(500, "Something went wrong inside Relay");
            }
        }
        // Setup signs the Owner in without a password check, so the sign-in is stamped here.
        if let Err(e) = acc.auth.stamp_sign_in(user.id).await {
            return failure(e);
        }
        let extra = (!api_key.is_empty()).then(|| json!({"openai_key": true}));
        acc.auth
            .record("setup.owner", "Set up Relay and made the first Owner", Record { actor: Some(&user), target: &user.username, detail: extra.as_ref(), ip: &who.ip })
            .await;
        if !church.is_empty() {
            acc.auth.record("org.rename", "Named the church at first-run setup", Record { actor: Some(&user), target: "", ip: &who.ip, ..Default::default() }).await;
        }
        setupcode::clear(acc.state_dir());
        match acc.auth.start_session(&user, "password", None, who.user_agent()).await {
            Ok(s) => {
                acc.lockout.clear(&who.ip);
                let mut resp = see_other(home_for(&user));
                set_cookie(&mut resp, &who, ADMIN_COOKIE, &s.token, s.max_age);
                resp
            }
            Err(e) => failure(e),
        }
    }

    /// Bring an old file's audio input and blocklist forward, seal what it kept in plain text, then switch on what it had set
    /// up. What did not work, as sentences for the operator.
    async fn finish_import(&self, registry: Option<&Registry>) -> Vec<String> {
        let mut problems = Vec::new();
        if let Err(e) = crate::upgrade::config(&self.config_path) {
            tracing::error!("the imported settings could not be brought up to date: {e}");
            problems.push(NOT_UPDATED.to_owned());
        }
        if let Err(e) = self.settings().load() {
            tracing::error!(
                "the imported settings could not be read: {}",
                e.cause().unwrap_or("")
            );
            problems.push(NOT_LOADED.to_owned());
        }
        // Panels that found Relay 2.0 by name go on looking for that name (a Mac announced its computer name).
        crate::announce::save_computer_name(self.settings());
        let Some(registry) = registry else {
            return problems;
        };
        if let Err(e) = registry.write_missing_switches() {
            tracing::error!("the module switches could not be saved: {e}");
            problems.push(NOT_SWITCHED.to_owned());
            return problems;
        }
        registry.start_enabled().await;
        let stopped: Vec<String> = registry
            .states()
            .into_iter()
            .filter(|(_, (enabled, running))| *enabled && !*running)
            .map(|(id, _)| {
                registry
                    .describe(id)
                    .and_then(|d| d["name"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| id.to_owned())
            })
            .collect();
        if !stopped.is_empty() {
            problems.push(format!(
                "These modules did not start: {}. Check them in Modules.",
                stopped.join(", ")
            ));
        }
        problems
    }

    async fn admin_import(
        State((acc, first)): FirstState,
        conn: Option<axum::Extension<Conn>>,
        req: Request,
    ) -> Response {
        let who = Who::of(req.headers(), conn.map(|c| c.0));
        let body = axum::body::to_bytes(req.into_body(), 1 << 16)
            .await
            .unwrap_or_default();
        let posted = form(&body);
        let (folder, replace) = (
            field(&posted, "folder", 1000),
            posted.contains_key("replace"),
        );
        let _guard = acc.first_run_lock.lock().await;
        match acc.any_users().await {
            Ok(false) => {}
            Ok(true) => return Accounts::login_page(&acc, &who, ALREADY_SET_UP, 403, "", false, None).await,
            Err(e) => return failure(e),
        }
        let refused = |error: &'static str, status: u16| acc.setup_page(&who, Shown { error, ..Default::default() }, status);
        if !local(&who) {
            return refused(LOCAL_ONLY, 403);
        }
        let config_path = acc.config_path.clone();
        let blocklist = first
            .app_dir
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .join("blocklist.txt");
        let copied = tokio::task::spawn_blocking(move || {
            importdocker::import_from(
                folder.trim().trim_matches('"'),
                &config_path,
                &blocklist,
                replace,
            )
        })
        .await;
        let report = match copied {
            Ok(Ok(r)) => r,
            Ok(Err(Failure::Refused(sentence))) => return refused(sentence, 400),
            Ok(Err(Failure::Io(e))) => {
                tracing::warn!("the import failed: {e}");
                return refused(UNREADABLE, 400);
            }
            Err(e) => {
                tracing::error!("the import did not finish: {e}");
                return refused(UNREADABLE, 400);
            }
        };
        let problems = acc.finish_import(first.registry.as_deref()).await;
        acc.auth
            .record(
                "setup.import",
                "Imported the settings of a Docker install",
                Record {
                    detail: Some(&json!({"copied": report.copied})),
                    ip: &who.ip,
                    ..Default::default()
                },
            )
            .await;
        let what = if report.copied.is_empty() {
            "nothing new".to_owned()
        } else {
            report.copied.join(", ")
        };
        let lead = if problems.is_empty() {
            "Imported"
        } else {
            "Imported with problems"
        };
        let mut parts = vec![format!("{lead}: {what}.")];
        parts.extend(problems);
        parts.extend(report.notes);
        if let Some(fp) = crate::tls::disk_fingerprint(&crate::tls::cert_dir()) {
            parts.push(format!("New certificate fingerprint (SHA-256): {fp}"));
        }
        acc.setup_page(&who, Shown { notice: &parts.join(" "), ..Default::default() }, 200)
    }
}

/// `POST /admin/setup`, `POST /admin/import` and `POST /admin/spare`.
pub fn routes(acc: Shared, first: Arc<FirstRun>) -> Router {
    Router::new().route("/admin/setup", post(Accounts::admin_setup)).route("/admin/spare", post(Accounts::admin_spare)).route("/admin/import", post(Accounts::admin_import)).with_state((acc, first))
}
