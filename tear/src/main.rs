//! Every tear model test for Relay, served by one host binary. `./run.sh` builds it and runs them all.

mod accounts;
mod hub;
mod lockout;
mod settings;

use tear_host::{serve_tests, ErasedTest, TestInfo};

/// The parts of a test's description that differ between Relay's tests.
pub fn info(id: &str, description: &str, host: &str, max_steps: u32) -> TestInfo {
    TestInfo {
        id: id.to_owned(),
        description: Some(description.to_owned()),
        max_steps: Some(max_steps),
        bug: None,
        services: None,
        hosts: vec![host.to_owned()],
        concurrency: None,
        allow_pending: None,
        processes: None,
    }
}

/// A scratch folder for one trial, removed when the trial ends.
pub struct TrialDir(pub std::path::PathBuf);

impl TrialDir {
    pub fn new(tag: &str) -> std::io::Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("relay-tear-{tag}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for TrialDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn main() {
    let tests: Vec<Box<dyn ErasedTest>> = vec![
        Box::new(lockout::LockoutTest),
        Box::new(hub::HubTest),
        Box::new(settings::SettingsTest),
        Box::new(accounts::LifecycleTest),
        Box::new(accounts::PasswordResetRace),
        Box::new(accounts::PinResetRace),
        Box::new(accounts::PinBurst),
    ];
    if let Err(err) = serve_tests(tests) {
        eprintln!("relay tear host: {err}");
        std::process::exit(1);
    }
}
