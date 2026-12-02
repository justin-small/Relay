//! The one-time setup code of a headless install (`app/setupcode.py`, ported by #768).
//!
//! A machine with no screen cannot open the first-run page on itself. With `RELAY_SETUP_CODE=1` (the systemd unit sets it) a code
//! is made while no account exists, printed to the log and kept in `setup-code` beside config.json, where the installer reads it.
//! The first-run page then takes it from any device. It is removed once the first Owner exists.

use std::io::Write;
use std::path::Path;

use rand::Rng;
use subtle::ConstantTimeEq;

/// No 0/O, 1/I/L: the code is read off a terminal and typed on another device.
const ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const FILE: &str = "setup-code";

pub fn enabled_by_env() -> bool {
    std::env::var("RELAY_SETUP_CODE").is_ok_and(|v| v == "1")
}

fn normal(text: &str) -> String {
    text.to_uppercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// `XXXX-XXXX-XXXX`: about 59 bits.
fn make() -> String {
    let mut rng = rand::rngs::OsRng;
    let group = |rng: &mut rand::rngs::OsRng| (0..4).map(|_| char::from(ALPHABET[rng.gen_range(0..ALPHABET.len())])).collect::<String>();
    [group(&mut rng), group(&mut rng), group(&mut rng)].join("-")
}

/// The code kept in `dir`, or `""`.
pub fn active(dir: &Path) -> String {
    std::fs::read_to_string(dir.join(FILE)).map(|t| t.trim().to_owned()).unwrap_or_default()
}

/// Whether `supplied` is the code (case, dashes and spaces ignored). Constant time.
pub fn matches(dir: &Path, supplied: &str) -> bool {
    let (real, given) = (normal(&active(dir)), normal(supplied));
    !real.is_empty() && !given.is_empty() && bool::from(given.as_bytes().ct_eq(real.as_bytes()))
}

/// Keep the pending code, so the journal and the installer agree across restarts, or make one. The app behind the server may be
/// doing the same: the file is only ever created, never overwritten, so both announce one code.
pub fn prepare(dir: &Path) -> std::io::Result<String> {
    let kept = active(dir);
    if !kept.is_empty() {
        return Ok(kept);
    }
    relay_config::private::make_private_dir(dir)?;
    let code = make();
    let path = dir.join(FILE);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&path) {
        Ok(mut file) => writeln!(file, "{code}")?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && !active(dir).is_empty() => return Ok(active(dir)),
        Err(e) => return Err(e),
    }
    relay_config::private::restrict(&path);
    Ok(code)
}

/// The first Owner exists: the code is spent.
pub fn clear(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(FILE));
}
