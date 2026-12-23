//! The church's YouTube channel, as the shared sign-in ([`relay_core::oauth`], #1130) needs it described: where Google and relay-cloud are, and how to read
//! the channel's name. Signing in, keeping and refreshing the tokens, disconnecting and the routes are core's.

use std::time::Duration;

use relay_core::oauth::{Identity, Provider, Urls};
use serde_json::Value;

pub use relay_core::oauth::{Account, Client, Fail, Tokens, CLOUD_DOWN};

pub const NAME: &str = "YouTube";

/// Where the calls go. Google's and relay-cloud's addresses are plain constants (CodeQL treats a value read from an environment variable named like OAUTH as a
/// password); a test's server answers in their place.
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub api: String,
    pub device_url: String,
    pub token_url: String,
    pub revoke_url: String,
    pub cloud: String,
    /// Never ask more often than this, whatever the service says.
    pub min_interval: f64,
    /// A test's server answers over plain HTTP.
    pub plain: bool,
}

impl Default for Endpoints {
    fn default() -> Self {
        // A debug build may be pointed at relay-mock's stand-in on this computer (docs/mock-server.md). A release build has no such path.
        #[cfg(debug_assertions)]
        if let Some(base) = std::env::var("RELAY_FAKE_GOOGLE").ok().filter(|b| b.starts_with("http://127.0.0.1:")) {
            return Self {
                api: format!("{base}/youtube/v3"),
                device_url: format!("{base}/device/code"),
                token_url: format!("{base}/token"),
                revoke_url: format!("{base}/revoke"),
                cloud: format!("{base}/cloud"),
                min_interval: 1.0,
                plain: true,
            };
        }
        Self {
            api: "https://www.googleapis.com/youtube/v3".to_owned(),
            device_url: "https://oauth2.googleapis.com/device/code".to_owned(),
            token_url: "https://oauth2.googleapis.com/token".to_owned(),
            revoke_url: "https://oauth2.googleapis.com/revoke".to_owned(),
            cloud: "https://cloud.relaysystems.dev".to_owned(),
            min_interval: 1.0,
            plain: false,
        }
    }
}

/// Google's sign-in, for the shared helper.
pub fn provider(ends: &Endpoints, timeout: Duration) -> Provider {
    Provider {
        id: crate::KEY,
        name: NAME,
        traffic: crate::http::TRAFFIC,
        timeout,
        urls: Urls {
            device: ends.device_url.clone(),
            token: ends.token_url.clone(),
            revoke: ends.revoke_url.clone(),
            broker: format!("{}/v1/oauth/google", ends.cloud),
            identity: format!("{}/channels?part=snippet&mine=true", ends.api),
            min_interval: ends.min_interval,
            plain: ends.plain,
        },
        identity: channel,
    }
}

/// The channel that signed in, from `channels?mine=true`.
fn channel(status: u16, d: &Value) -> Result<Identity, &'static str> {
    let Some(items) = d["items"].as_array().filter(|_| status == 200) else { return Err("YouTube did not say which channel this is. Try again.") };
    let Some(ch) = items.first() else { return Err("That Google account has no YouTube channel. Sign in with the church's channel.") };
    Ok(Identity { id: ch["id"].as_str().unwrap_or("").to_owned(), name: ch["snippet"]["title"].as_str().unwrap_or("").chars().take(120).collect() })
}
