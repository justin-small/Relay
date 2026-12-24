//! Starting and stopping the whole server (#664): what the `relay-server` program and the desktop app both do.
//!
//! A Relay that is one of two (#1136, [`crate::spare`]) starts either as the active one, which is the whole server, or as the
//! standby. When that changes, [`Running::role_changed`] resolves and the caller stops this run and starts another.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use relay_core::{paths, Config, Host, Registry, Shutdown};

use crate::app::{App, Options, TICK};
use crate::spare::{rules::Leaving, Spare, Start, SPARE};
use crate::{announce, modules};

/// How long the modules get to stop before the caller goes on anyway.
const STOP_GRACE: Duration = Duration::from_secs(10);
/// How long what still reads or writes the database gets after that.
const DB_GRACE: Duration = Duration::from_secs(3);

pub struct Launch {
    pub config_path: PathBuf,
    /// The folder holding `static/`, `templates/` and `modules/`; `config.example.json` and `blocklist.txt` are beside it.
    pub app_dir: PathBuf,
    pub version: String,
}

impl Launch {
    /// A server on its own, with this machine's config.
    pub fn standalone(app_dir: PathBuf, version: String) -> Self {
        Self { config_path: paths::config_path(), app_dir, version }
    }
}

/// A started server.
pub struct Running {
    spare: Arc<Spare>,
    kind: Kind,
}

enum Kind {
    Active(Active),
    Standby(tokio::task::JoinHandle<()>),
}

struct Active {
    app: Arc<App>,
    registry: Arc<Registry>,
    shutdown: Shutdown,
    db: Option<Arc<sqlx::SqlitePool>>,
    watch: tokio::task::JoinHandle<()>,
    beside: tokio::task::JoinHandle<()>,
}

impl Running {
    /// The server itself; `None` while this computer stands by.
    pub fn app(&self) -> Option<&Arc<App>> {
        match &self.kind {
            Kind::Active(a) => Some(&a.app),
            Kind::Standby(_) => None,
        }
    }

    pub fn is_standby(&self) -> bool {
        matches!(self.kind, Kind::Standby(_))
    }

    /// On a standby whose main computer does not answer: a sentence that says so.
    pub fn alone(&self) -> Option<String> {
        self.spare.alone().filter(|_| self.is_standby())
    }

    /// End the pairing from the spare's side; the sentence says how it went. [`Running::role_changed`] resolves if it did.
    pub fn leave_pair(&self) -> impl std::future::Future<Output = Result<&'static str, &'static str>> + Send + 'static {
        let spare = Arc::clone(&self.spare);
        async move { spare.leave().await.map(crate::spare::pair::left) }
    }

    /// False once the watch over the network has ended without [`Running::stop`]: it only does so when it has failed.
    pub fn is_alive(&self) -> bool {
        match &self.kind {
            Kind::Active(a) => !a.watch.is_finished(),
            Kind::Standby(task) => !task.is_finished(),
        }
    }

    /// Resolves when this computer became the active one, or stopped being it: stop this run and start again.
    pub async fn role_changed(&self) {
        self.spare.role_changed().await;
    }

    pub fn viewer_port(&self) -> u16 {
        self.app().map_or_else(|| self.spare.own_ports().0, |a| a.viewer_port())
    }

    pub fn admin_port(&self) -> u16 {
        self.app().map_or_else(|| self.spare.own_ports().1, |a| a.admin_port())
    }

    /// The panel certificate's fingerprint: a standby passes connections on to a server that presents the same one.
    pub fn fingerprint(&self) -> String {
        self.app().map_or_else(|| crate::tls::disk_fingerprint(&crate::tls::cert_dir()).unwrap_or_default(), |a| a.fingerprint())
    }

    pub fn captions_dropped(&self) -> bool {
        self.app().is_some_and(|a| a.captions_dropped())
    }

    /// The lines printed at start-up.
    pub fn banner(&self) -> Vec<String> {
        self.app().map_or_else(|| self.spare.banner(), |a| a.banner())
    }

    /// Stop accepting, stop the modules, and give them [`STOP_GRACE`]. The other computer is told whether this one comes back.
    pub async fn stop(self, leaving: Leaving) {
        self.spare.goodbye(leaving).await;
        match self.kind {
            Kind::Active(a) => {
                a.beside.abort();
                a.shutdown.trigger();
                let stopped = tokio::time::timeout(STOP_GRACE, async {
                    a.registry.stop_all().await;
                    let _ = a.watch.await;
                })
                .await;
                if stopped.is_err() {
                    tracing::warn!("something did not stop in time; going on anyway");
                }
                // What still holds the pool would keep the file open into the next run in this process, and Windows moves no open
                // file: a computer that became the spare could then never put the other one's database in place.
                if let Some(db) = a.db {
                    if tokio::time::timeout(DB_GRACE, db.close()).await.is_err() {
                        tracing::warn!("the database was still in use when Relay stopped");
                    }
                }
            }
            Kind::Standby(task) => task.abort(),
        }
        self.spare.stop().await;
    }
}

/// The state folder and config.json from the packaged example, and on a new install the packaged blocklist beside it. An
/// existing file is only made owner-only.
fn first_run_files(settings: &relay_config::Settings, app_dir: &Path) -> Result<(), String> {
    let root = app_dir.parent().unwrap_or_else(|| Path::new(""));
    let config = settings.path();
    let new_install = !config.exists();
    settings.ensure_file(Some(&root.join("config.example.json"))).map_err(|e| e.cause().unwrap_or("config.json could not be made").to_owned())?;
    if new_install {
        let blocklist = config.with_file_name("blocklist.txt");
        if !blocklist.exists() {
            if let Err(e) = std::fs::copy(root.join("blocklist.txt"), &blocklist) {
                tracing::warn!("the packaged blocklist was not copied: {e}");
            }
        }
    }
    Ok(())
}

/// Open everything and start the modules that are on, or stand by for the computer that has. Needs a Tokio runtime and a
/// rustls crypto provider.
pub async fn start(launch: Launch) -> Result<Running, String> {
    tracing::info!(config = %launch.config_path.display(), "reading config");
    crate::openfiles::raise();
    let sealed = Arc::new(relay_config::Settings::new(&launch.config_path));
    let spare = Spare::open(Arc::clone(&sealed), &launch.version, &announce::install_name())?;
    let (took_over, resume) = match spare.begin()? {
        Start::Active { took_over, resume } => (took_over, resume),
        Start::Standby => {
            tracing::info!("this Relay has a second computer: asking it which of the two is in charge");
            let task = tokio::spawn(Arc::clone(&spare).stand_by());
            return Ok(Running { spare, kind: Kind::Standby(task) });
        }
    };
    let shutdown = Shutdown::new();
    match start_active(launch, sealed, &spare, shutdown.clone()).await {
        Ok((active, host)) => {
            if let Some(why) = took_over {
                tracing::warn!("{why}");
                relay_core::timeline::add(&host, "spare", relay_core::timeline::Kind::Connection, relay_core::timeline::Level::Warning, &why);
            }
            resume_captions(&active, resume);
            Ok(Running { spare, kind: Kind::Active(active) })
        }
        Err(e) => {
            shutdown.trigger();
            // The other computer gets its turn rather than both waiting for this one.
            spare.failed();
            spare.stop().await;
            Err(e)
        }
    }
}

fn resume_captions(active: &Active, resume: BTreeSet<String>) {
    if !resume.is_empty() {
        let (app, shutdown) = (Arc::clone(&active.app), active.shutdown.clone());
        tokio::spawn(async move {
            tokio::select! {
                () = shutdown.wait() => {}
                () = app.resume_captions(resume) => {}
            }
        });
    }
}

async fn start_active(launch: Launch, sealed: Arc<relay_config::Settings>, spare: &Arc<Spare>, shutdown: Shutdown) -> Result<(Active, Host), String> {
    let path = launch.config_path;
    first_run_files(&sealed, &launch.app_dir)?;
    crate::upgrade::config(&path)?;
    let config = Arc::new(Config::load(&path).map_err(|e| e.to_string())?);
    // The cached copy is from before the upgrade.
    sealed.load().map_err(|e| e.to_string())?;
    spare.take_address().await;
    let facts = Arc::clone(spare);
    tokio::task::spawn_blocking(move || facts.read_facts()).await.map_err(|e| e.to_string())?;
    let viewer_port = relay_core::ViewerPort::default();
    let router = Arc::new(crate::netsock::RoutedNet::new(Arc::clone(&config), std::collections::BTreeMap::new()));
    let host = Host::new(shutdown.clone())
        .with_viewer_port(viewer_port.clone())
        .with_store(Arc::new(crate::modulehost::SealedStore(Arc::clone(&sealed))))
        .with_net(relay_core::Net::new(std::sync::Arc::clone(&router) as _));
    host.provide("core", relay_core::caps::SECRETS, Arc::new(relay_core::caps::SecretsCap(Arc::new(crate::modulehost::SealedSecrets(Arc::clone(&sealed))))));
    host.provide("core", SPARE, Arc::clone(spare));
    let mut registry = Registry::new(Arc::clone(&config), host.clone());
    modules::register_all(&mut registry).map_err(|e| e.to_string())?;
    registry.write_missing_switches().map_err(|e| e.to_string())?;
    let registry = Arc::new(registry);
    router.set_classes(crate::netroute::module_classes(&registry));

    let options = Options {
        config_path: path,
        settings: sealed,
        app_dir: launch.app_dir,
        version: launch.version,
        install_name: announce::install_name(),
        announce: announce::enabled(),
        tick: TICK,
        audio: true,
    };
    let app = App::start(options, Arc::clone(&registry), host.clone(), shutdown.clone()).await?;
    viewer_port.set(app.viewer_port());
    registry.start_enabled().await;
    tracing::info!(modules = registry.ids().len(), viewer_port = app.viewer_port(), admin_port = app.admin_port(), "Relay is up");
    let watch = tokio::spawn(Arc::clone(&app).run());
    let seen = Arc::clone(&app);
    let beside = tokio::spawn(Arc::clone(spare).serve_beside(move || seen.seen()));
    let db = host.using::<sqlx::SqlitePool>(relay_core::screens::DB);
    Ok((Active { app, registry, shutdown, db, watch, beside }, host))
}
