//! The one small HTTPS client the YouTube Data API calls with a JSON body go through (`netsock.fetch` on the `youtube` traffic class in Python; sign-in and
//! plain reads are `relay_core::oauth`, on the same class). Every
//! connection leaves through the network port the operator chose for that class (`Host::net()`), and is checked against the public roots.
//!
//! A reply that did not come is [`Unreachable`]; its cause goes to the log, never to a page.

use std::time::Duration;

use relay_core::http::{Method, Request};
use relay_core::Net;
use serde_json::Value;

pub const TRAFFIC: &str = "youtube";
pub const TIMEOUT: Duration = Duration::from_secs(15);
/// A reply larger than this is not read.
const LIMIT: usize = 4 * 1024 * 1024;

/// The connection failed, timed out or sent something that is not HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unreachable;

pub enum Body {
    None,
    /// `application/x-www-form-urlencoded`
    Form(Vec<(String, String)>),
    Json(Value),
}

#[derive(Clone)]
pub struct Http {
    net: Net,
    /// A test's server answers over plain HTTP; the real one never does.
    plain: bool,
    timeout: Duration,
}

impl Http {
    pub fn new(net: Net, plain: bool, timeout: Duration) -> Self {
        Self { net, plain, timeout }
    }

    /// One request; `(status, body)`. `headers` are added to `Host`, `Connection` and the body's own.
    pub async fn request(&self, method: &str, url: &str, headers: &[(String, String)], body: Body) -> Result<(u16, Vec<u8>), Unreachable> {
        if !(url.starts_with("https://") || self.plain && url.starts_with("http://")) {
            return Err(Unreachable);
        }
        let (content_type, bytes) = match body {
            Body::None => (None, Vec::new()),
            Body::Form(f) => (Some("application/x-www-form-urlencoded"), url::form_urlencoded::Serializer::new(String::new()).extend_pairs(f).finish().into_bytes()),
            Body::Json(v) => (Some("application/json"), serde_json::to_vec(&v).unwrap_or_default()),
        };
        let method = Method::from_bytes(method.as_bytes()).map_err(|_| Unreachable)?;
        let mut request = Request::new(method, url, self.timeout, LIMIT).map_err(|_| Unreachable)?.body(bytes);
        for (k, v) in headers {
            request = request.header(k, v);
        }
        if let Some(ct) = content_type {
            request = request.header("Content-Type", ct);
        }
        let reply = self.net.fetch(TRAFFIC, request).await.map_err(|_| Unreachable)?;
        Ok((reply.status, reply.body.into()))
    }
}
