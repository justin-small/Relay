//! Relay's own transports (#629, ported for #767): a serial link (over TCP, UDP or a local port), a Modbus client on top of
//! it and an MQTT 3.1.1 client. They are written here, not taken from tokio-modbus or rumqttc, because those open their own
//! sockets, which would bypass the routing that keeps traffic on the network port the operator chose (#345). Every socket is
//! opened through `relay_core::Net`, and every error is a fixed sentence, safe to show on a page.

pub mod modbus;
pub mod mqtt;
pub mod parity;
pub mod serial;

use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// The traffic class a connection uses when a module names none.
pub const DEFAULT_TRAFFIC: &str = "connections";
/// Seconds before the first retry, and the most it grows to.
pub const BACKOFF: (Duration, Duration) = (Duration::from_millis(500), Duration::from_secs(30));

/// What a link, a Modbus request or an MQTT operation failed with: a fixed sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl Error {
    pub fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub(crate) fn epoch() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// What the operator typed as text: a string as it is, a number or a switch as written, anything empty as "".
pub(crate) fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) if n.as_f64() != Some(0.0) => n.to_string(),
        Some(Value::Bool(true)) => "True".to_owned(),
        _ => String::new(),
    }
}

/// A whole number from a number or text, as Python's `int()` reads it (a fraction is cut).
pub(crate) fn int_of(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

/// Python's truth of a JSON value.
pub(crate) fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// A host an operator typed: spaces squeezed away, no path, space or user part.
pub(crate) fn host_of(v: Option<&Value>) -> Option<String> {
    let host = text_of(v).split_whitespace().collect::<Vec<_>>().join(" ");
    let bad = host.is_empty() || host.chars().count() > 253 || host.chars().any(|c| matches!(c, '/' | '\\' | ' ' | '@'));
    (!bad).then_some(host)
}
