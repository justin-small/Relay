//! Relay's server (#652, part of #650). It reads config.json in place, opens the viewer, panel and module ports with their
//! port rules, starts the modules that are on, and waits for Ctrl-C or SIGTERM.
//!
//!   relay-server [--app-dir DIR]
//!   relay-server --reset-owner USERNAME | --restore-backup FILE [--passphrase] [--to DATABASE] | --fingerprint | --leave-pair
//!
//! `--app-dir` (or `RELAY_APP_DIR`, default `app` beside the program or in the current folder) is the folder with `static/`,
//! `templates/` and `modules/`. The second form runs one command and exits.

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use relay_core::paths;
use relay_server::launch::{self, Launch};
use relay_server::spare::rules::Leaving;
use tokio::sync::watch;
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

/// How long what a run left behind gets to end.
const LEFT_OVER: Duration = Duration::from_secs(5);
/// The pause before another try when a run after the first cannot start.
const AGAIN: Duration = Duration::from_secs(2);

enum Ended {
    Signal,
    /// This computer became the active one of two, or stopped being it.
    Role,
}

fn main() -> ExitCode {
    if let Some(code) = relay_server::diarize_if_asked() {
        return ExitCode::from(code);
    }
    // RELAY_LOG takes tracing's filter syntax ("relay_core=debug,info"); the default is info.
    let filter = EnvFilter::try_from_env("RELAY_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();
    if rustls::crypto::aws_lc_rs::default_provider().install_default().is_err() {
        tracing::debug!("a crypto provider was already installed");
    }

    match serve() {
        Ok(code) => code,
        Err(e) => {
            tracing::error!("Relay could not start: {e}");
            ExitCode::FAILURE
        }
    }
}

/// One run after another, each on a runtime of its own, so that nothing of one is left in the next.
fn serve() -> Result<ExitCode, String> {
    let runtime = || tokio::runtime::Runtime::new().map_err(|e| e.to_string());
    let first = runtime()?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = first.block_on(relay_server::cli::run(&args)) {
        return Ok(ExitCode::from(code));
    }
    // The signals are waited for here for as long as the program runs: between two runs nobody else would hear one.
    let (told, mut stop) = watch::channel(false);
    first.spawn(async move {
        wait_for_signal().await;
        told.send_replace(true);
        // Kept, so that waiting for it never ends for want of a sender.
        std::future::pending::<()>().await;
    });
    let mut up = false;
    loop {
        let own = runtime()?;
        let ended = own.block_on(run(&mut stop));
        own.shutdown_timeout(LEFT_OVER);
        match ended {
            Ok(Ended::Signal) => return Ok(ExitCode::SUCCESS),
            Ok(Ended::Role) => up = true,
            // It ran before: go on trying, for there may be nobody at this computer.
            Err(e) if up => {
                tracing::error!("Relay could not start: {e}");
                let stopped = first.block_on(async { tokio::time::timeout(AGAIN, stop.wait_for(|s| *s)).await.is_ok() });
                if stopped {
                    return Ok(ExitCode::SUCCESS);
                }
            }
            Err(e) => return Err(e),
        }
    }
}

async fn run(stop: &mut watch::Receiver<bool>) -> Result<Ended, String> {
    let starting = launch::start(Launch {
        config_path: paths::config_path(),
        app_dir: arg("--app-dir", "RELAY_APP_DIR").map_or_else(default_app_dir, Into::into),
        // The release build sets RELAY_VERSION while compiling; a checkout says "dev".
        version: std::env::var("RELAY_VERSION").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| option_env!("RELAY_VERSION").unwrap_or("dev").to_owned()),
    });
    let running = tokio::select! {
        running = starting => running?,
        _ = stop.wait_for(|s| *s) => return Ok(Ended::Signal),
    };
    for line in running.banner() {
        println!("{line}");
    }
    let (ended, leaving) = tokio::select! {
        _ = stop.wait_for(|s| *s) => (Ended::Signal, Leaving::Gone),
        () = running.role_changed() => (Ended::Role, Leaving::BackSoon),
    };
    tracing::info!("shutting down");
    running.stop(leaving).await;
    Ok(ended)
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
