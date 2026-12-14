//! Relay's server (#652, part of #650). It reads config.json in place, opens the viewer, panel and module ports with their
//! port rules, starts the modules that are on, and waits for Ctrl-C or SIGTERM.
//!
//!   relay-server [--app-dir DIR]
//!   relay-server --reset-owner USERNAME | --restore-backup FILE [--passphrase] [--to DATABASE] | --fingerprint
//!
//! `--app-dir` (or `RELAY_APP_DIR`, default `app` beside the program or in the current folder) is the folder with `static/`,
//! `templates/` and `modules/`. The second form runs one command and exits.

use std::path::PathBuf;
use std::process::ExitCode;

use relay_core::paths;
use relay_server::launch::{self, Launch};
use tracing_subscriber::EnvFilter;

fn arg(name: &str, env: &str) -> Option<String> {
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        if a == name {
            return it.next();
        }
        if let Some(v) = a.strip_prefix(&format!("{name}=")) {
            return Some(v.to_owned());
        }
    }
    std::env::var(env).ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// `app` beside the program (an installed copy), else `app` in the current folder (a checkout).
fn default_app_dir() -> PathBuf {
    let beside = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.join("app")));
    beside.filter(|d| d.is_dir()).unwrap_or_else(|| "app".into())
}

#[tokio::main]
async fn main() -> ExitCode {
    if let Some(code) = relay_server::diarize_if_asked() {
        return ExitCode::from(code);
    }
    // RELAY_LOG takes tracing's filter syntax ("relay_core=debug,info"); the default is info.
    let filter = EnvFilter::try_from_env("RELAY_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();
    if rustls::crypto::ring::default_provider().install_default().is_err() {
        tracing::debug!("a crypto provider was already installed");
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = relay_server::cli::run(&args).await {
        return ExitCode::from(code);
    }
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("Relay could not start: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let running = launch::start(Launch {
        config_path: paths::config_path(),
        app_dir: arg("--app-dir", "RELAY_APP_DIR").map_or_else(default_app_dir, Into::into),
        // The release build sets RELAY_VERSION while compiling; a checkout says "dev".
        version: std::env::var("RELAY_VERSION").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| option_env!("RELAY_VERSION").unwrap_or("dev").to_owned()),
    })
    .await?;
    for line in running.app.banner() {
        println!("{line}");
    }
    wait_for_signal().await;
    tracing::info!("shutting down");
    running.stop().await;
    Ok(())
}

async fn wait_for_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
