//! Keeping a helper program Relay runs (LiveKit, cloudflared) from outliving Relay. `kill_on_drop` covers an orderly stop. A Relay that is killed
//! or crashes runs no drops: Windows then closes the job the child is tied to, and elsewhere the next start ends the child written down here.

use std::path::Path;

#[cfg(windows)]
pub use win32job::Job;

/// A job that kills what is in it when its last handle closes, which Windows does when Relay's process goes for any reason.
#[cfg(windows)]
#[must_use]
pub fn job_for(process: isize) -> Option<Job> {
    let mut limits = win32job::ExtendedLimitInfo::new();
    limits.limit_kill_on_job_close();
    let job = Job::create_with_limit_info(&limits).ok()?;
    job.assign_process(process).ok()?;
    Some(job)
}

/// What tells one process from a later one with the same id: when it started and its command line.
#[cfg(unix)]
fn identity(pid: u32) -> Option<String> {
    let got = std::process::Command::new("ps").args(["-ww", "-o", "lstart=,command=", "-p", &pid.to_string()]).env("LC_ALL", "C").env("TZ", "UTC").output().ok()?;
    let line = String::from_utf8_lossy(&got.stdout).trim().to_owned();
    (got.status.success() && !line.is_empty()).then_some(line)
}

/// Write down a child just started, in `file`. Blocking: call it off the async workers.
pub fn remember(file: &Path, pid: u32) {
    #[cfg(unix)]
    if let Some(who) = identity(pid) {
        if std::fs::write(file, format!("{pid}\n{who}")).is_err() {
            tracing::warn!("could not write down a helper program's process; a crash of Relay may leave it running");
        }
    }
    #[cfg(not(unix))]
    let _ = (file, pid);
}

/// End the child written down in `file` if it is still running, and forget it. A process that only has the same id is
/// left alone. Blocking: call it off the async workers.
pub fn end_leftover(file: &Path) {
    #[cfg(unix)]
    {
        let Ok(kept) = std::fs::read_to_string(file) else { return };
        if let Some((pid, who)) = kept.split_once('\n') {
            if let Ok(pid) = pid.parse::<u32>() {
                if identity(pid).as_deref() == Some(who) {
                    tracing::warn!("ending a helper program an earlier run of Relay left running (process {pid})");
                    std::process::Command::new("kill").args(["-KILL", &pid.to_string()]).status().ok();
                }
            }
        }
        std::fs::remove_file(file).ok();
    }
    #[cfg(not(unix))]
    let _ = file;
}
