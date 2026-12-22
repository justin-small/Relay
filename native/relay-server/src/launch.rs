//! Starting and stopping the whole server (#664): what the `relay-server` program and the desktop app both do.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use relay_core::{paths, Config, Host, Registry, Shutdown};

use crate::app::{App, Options, TICK};
use crate::{announce, modules};

/// How long the modules get to stop before the caller goes on anyway.
const STOP_GRACE: Duration = Duration::from_secs(10);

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
    pub app: Arc<App>,
    registry: Arc<Registry>,
    shutdown: Shutdown,
    watch: tokio::task::JoinHandle<()>,
}

impl Running {
    /// False once the watch over the network has ended without [`Running::stop`]: it only does so when it has failed.
    pub fn is_alive(&self) -> bool {
        !self.watch.is_finished()
    }

    /// Stop accepting, stop the modules, and give them [`STOP_GRACE`].
    pub async fn stop(self) {
        self.shutdown.trigger();
        let stopped = tokio::time::timeout(STOP_GRACE, async {
            self.registry.stop_all().await;
            let _ = self.watch.await;
        })
        .await;
        if stopped.is_err() {
            tracing::warn!("something did not stop in time; going on anyway");
        }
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

/// Open everything and start the modules that are on. Needs a Tokio runtime and a rustls crypto provider.
pub async fn start(launch: Launch) -> Result<Running, String> {
    let path = launch.config_path;
    tracing::info!(config = %path.display(), "reading config");
    crate::openfiles::raise();
    let sealed = Arc::new(relay_config::Settings::new(&path));
    first_run_files(&sealed, &launch.app_dir)?;
    crate::upgrade::config(&path)?;
    let config = Arc::new(Config::load(&path).map_err(|e| e.to_string())?);
    let shutdown = Shutdown::new();
    let viewer_port = relay_core::ViewerPort::default();
    let router = Arc::new(crate::netsock::RoutedNet::new(Arc::clone(&config), std::collections::BTreeMap::new()));
    let host = Host::new(shutdown.clone())
        .with_viewer_port(viewer_port.clone())
        .with_store(Arc::new(crate::modulehost::SealedStore(Arc::clone(&sealed))))
        .with_net(relay_core::Net::new(std::sync::Arc::clone(&router) as _));
    host.provide("core", relay_core::caps::SECRETS, Arc::new(relay_core::caps::SecretsCap(Arc::new(crate::modulehost::SealedSecrets(Arc::clone(&sealed))))));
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
    let app = App::start(options, Arc::clone(&registry), host, shutdown.clone()).await?;
    viewer_port.set(app.viewer_port());
    registry.start_enabled().await;
    tracing::info!(modules = registry.ids().len(), viewer_port = app.viewer_port(), admin_port = app.admin_port(), "Relay is up");
    let watch = tokio::spawn(Arc::clone(&app).run());
    Ok(Running { app, registry, shutdown, watch })
}
