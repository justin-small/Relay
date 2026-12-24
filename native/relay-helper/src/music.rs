//! The `music` capability (#1135): play, pause, skip, set the volume and start a playlist in the Spotify and Apple Music
//! apps on this computer, over `AppleScript`. No account or web API: the apps do the playing and keep their own sign-in.
//! Scripts are fixed; what Relay sends reaches them only as arguments, never as script text. macOS only.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::capability::{CallFuture, Capability};

const MAX_NAME: usize = 200;
const MAX_PLAYLISTS: usize = 500;
/// Between the fields a script answers with: a track's name may hold anything a person can type.
const SEP: char = '\u{1f}';

const NOT_ALLOWED: &str = "This computer has not let Relay Helper control that app. On it, open System Settings, Privacy & Security, Automation, and allow it.";
const NOT_DONE: &str = "The player on the helper computer did not do that.";
const NO_PLAYER: &str = "Say which player: spotify or music.";
const BAD_LEVEL: &str = "The volume is a number from 0 to 100.";
const BAD_PLAYLIST: &str = "There is no such playlist in Apple Music on the helper computer.";
const BAD_LINK: &str = "Give a Spotify link or URI of a playlist, album, track or artist.";

/// Runs one fixed script with its arguments and returns what it printed; a test stands in for it.
pub trait Script: Send + Sync {
    /// # Errors
    /// What `osascript` wrote when the script failed.
    fn run(&self, script: &str, args: &[&str]) -> Result<String, String>;
}

pub struct Osascript;

impl Script for Osascript {
    fn run(&self, script: &str, args: &[&str]) -> Result<String, String> {
        let out = crate::child::hidden("osascript").arg("-e").arg(script).arg("--").args(args).output().map_err(|_| NOT_DONE.to_string())?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim_end_matches('\n').to_string())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).into_owned())
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Player {
    Spotify,
    Music,
}

impl Player {
    fn named(id: &str) -> Option<Self> {
        match id {
            "spotify" => Some(Self::Spotify),
            "music" => Some(Self::Music),
            _ => None,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Spotify => "spotify",
            Self::Music => "music",
        }
    }

    fn bundle(self) -> &'static str {
        match self {
            Self::Spotify => "com.spotify.client",
            Self::Music => "com.apple.Music",
        }
    }
}

/// `body` told to the player. `quiet` leaves a closed app closed; playing is what opens one.
fn script(player: Player, quiet: bool, body: &str) -> String {
    let bundle = player.bundle();
    let guard = if quiet { format!("if application id \"{bundle}\" is not running then return \"closed\"\n") } else { String::new() };
    format!("on run argv\n{guard}with timeout of 20 seconds\ntell application id \"{bundle}\"\n{body}\nend tell\nend timeout\nreturn \"\"\nend run")
}

const STATUS: &str = r#"set f to character id 31
set s to player state as text
set v to sound volume as text
set t to ""
set a to ""
set l to ""
try
set t to name of current track
set a to artist of current track
set l to album of current track
end try
return s & f & v & f & t & f & a & f & l"#;

fn failed(raw: &str) -> String {
    // -1743: the person said no to macOS's Automation question. -1712: nobody has answered it.
    if raw.contains("-1743") || raw.contains("-1712") { NOT_ALLOWED } else { NOT_DONE }.to_string()
}

/// A `spotify:` URI from one, or from the link its Share menu copies.
///
/// # Errors
/// When it is neither, so nothing else ever reaches Spotify.
pub fn spotify_uri(link: &str) -> Result<String, String> {
    let bad = || BAD_LINK.to_string();
    let link = link.trim();
    let (kind, id) = if let Some(rest) = link.strip_prefix("spotify:") {
        rest.split_once(':').ok_or_else(bad)?
    } else {
        let rest = link.strip_prefix("https://open.spotify.com/").ok_or_else(bad)?;
        let rest = rest.split(['?', '#']).next().unwrap_or("").trim_end_matches('/');
        let mut parts = rest.rsplit('/');
        let id = parts.next().ok_or_else(bad)?;
        (parts.next().ok_or_else(bad)?, id)
    };
    let known = matches!(kind, "playlist" | "album" | "track" | "artist");
    let plain = !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric());
    if known && plain { Ok(format!("spotify:{kind}:{id}")) } else { Err(bad()) }
}

#[derive(Clone)]
pub struct Music {
    script: Arc<dyn Script>,
}

impl Music {
    pub fn new(script: Arc<dyn Script>) -> Self {
        Self { script }
    }

    fn tell(&self, player: Player, quiet: bool, body: &str, args: &[&str]) -> Result<String, String> {
        self.script.run(&script(player, quiet, body), args).map_err(|e| failed(&e))
    }

    fn status_of(&self, player: Player) -> Value {
        let mut out = json!({"player": player.id(), "state": "closed", "volume": 0, "track": "", "artist": "", "album": ""});
        // Asked apart from `tell`: an app that is not installed fails to compile, which must not fail the other's answer.
        match self.script.run(&script(player, true, STATUS), &[]) {
            Ok(said) if said != "closed" => {
                let mut fields = said.split(SEP);
                out["state"] = json!(fields.next().unwrap_or("stopped"));
                out["volume"] = json!(fields.next().and_then(|v| v.parse::<u8>().ok()).unwrap_or(0));
                for key in ["track", "artist", "album"] {
                    out[key] = json!(fields.next().unwrap_or(""));
                }
            }
            Ok(_) => {}
            Err(raw) => {
                let why = failed(&raw);
                out["state"] = json!("unavailable");
                if why == NOT_ALLOWED {
                    out["error"] = json!(why);
                }
            }
        }
        out
    }

    /// One op, as Relay asks it.
    ///
    /// # Errors
    /// A sentence safe to show: what was wrong with the request, or that the player did not do it.
    pub fn handle(&self, op: &str, args: &Value) -> Result<Value, String> {
        if op == "status" {
            return Ok(json!({"players": [self.status_of(Player::Spotify), self.status_of(Player::Music)]}));
        }
        if op == "playlists" {
            let body = "set AppleScript's text item delimiters to (character id 31)\nreturn (name of user playlists) as text";
            let said = self.tell(Player::Music, false, body, &[])?;
            let names: Vec<&str> = said.split(SEP).filter(|n| !n.is_empty()).take(MAX_PLAYLISTS).collect();
            return Ok(json!({"playlists": names}));
        }
        let player = args["player"].as_str().and_then(Player::named).ok_or_else(|| NO_PLAYER.to_string())?;
        let done = match op {
            "play" => self.tell(player, false, "play", &[])?,
            "pause" => self.tell(player, true, "pause", &[])?,
            "next" => self.tell(player, true, "next track", &[])?,
            "previous" => self.tell(player, true, "previous track", &[])?,
            "volume" => {
                let level = args["level"].as_u64().filter(|l| *l <= 100).ok_or_else(|| BAD_LEVEL.to_string())?;
                self.tell(player, true, "set sound volume to ((item 1 of argv) as integer)", &[&level.to_string()])?
            }
            "open" => match player {
                Player::Spotify => {
                    let uri = spotify_uri(args["playlist"].as_str().unwrap_or(""))?;
                    self.tell(player, false, "play track (item 1 of argv)", &[&uri])?
                }
                Player::Music => {
                    let name = args["playlist"].as_str().filter(|n| !n.is_empty() && n.chars().count() <= MAX_NAME && !n.contains('\0'));
                    let name = name.ok_or_else(|| BAD_PLAYLIST.to_string())?;
                    let body = "if not (exists user playlist (item 1 of argv)) then return \"missing\"\nplay user playlist (item 1 of argv)";
                    let said = self.tell(player, false, body, &[name])?;
                    if said == "missing" {
                        return Err(BAD_PLAYLIST.to_string());
                    }
                    said
                }
            },
            _ => return Err("This helper cannot do that.".to_string()),
        };
        // "closed": there was nothing to pause or skip.
        Ok(json!({"done": done != "closed"}))
    }
}

impl Capability for Music {
    fn id(&self) -> &'static str {
        "music"
    }
    fn version(&self) -> u32 {
        1
    }
    fn label(&self) -> &'static str {
        "Music: control Spotify and Apple Music"
    }
    fn ops(&self) -> &'static [&'static str] {
        &["status", "play", "pause", "next", "previous", "volume", "playlists", "open"]
    }
    fn call<'a>(&'a self, op: &'a str, args: Value) -> CallFuture<'a> {
        let this = self.clone();
        let op = op.to_string();
        Box::pin(async move { tokio::task::spawn_blocking(move || this.handle(&op, &args)).await.unwrap_or_else(|_| Err(NOT_DONE.to_string())) })
    }
}

impl std::fmt::Debug for Music {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Music").finish_non_exhaustive()
    }
}
