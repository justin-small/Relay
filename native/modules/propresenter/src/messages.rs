//! What parent paging asks of ProPresenter by name (`propresenter.messages`, #681): read a message, write its text token, trigger it and clear it.
//!
//! Every call goes through the follower's [`Client`], so view-only mode refuses a write before a socket is opened, and only `/v1/message/...` is
//! reachable: a caller cannot use this to send anything else. A failure is a short kind for the caller's own sentence, never ProPresenter's reply.

use std::sync::Arc;

use relay_core::caps::{Failure, MessageCalls};
use relay_core::future::BoxFuture;
use serde_json::Value;

use crate::client::{Client, Kind, ProError};
use crate::follower::Follower;

pub struct Messages {
    follower: Arc<Follower>,
}

impl Messages {
    pub fn new(follower: Arc<Follower>) -> Self {
        Self { follower }
    }

    fn client(&self) -> Result<Client, ProError> {
        self.follower.client_for_calls()
    }
}

/// `/v1/message/<name>` and what follows it, with the name percent-encoded: nothing that can change the path.
pub fn message_path(path: &str) -> bool {
    path.strip_prefix("/v1/message/").is_some_and(|rest| {
        !rest.is_empty() && !rest.contains("//") && rest.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != ".." && seg.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '%' | '-' | '_' | '.' | '~')))
    })
}

fn failure(e: &ProError) -> Failure {
    tracing::warn!("propresenter: {}", e.detail());
    let kind = match e.kind {
        Kind::ViewOnly => "view_only",
        Kind::Http => "http",
        Kind::Network | Kind::Helper => "network",
        Kind::Timeout => "timeout",
        Kind::Bad => "bad",
        Kind::Invalid => "invalid",
    };
    Failure { kind, status: e.status }
}

impl MessageCalls for Messages {
    fn configured(&self) -> bool {
        self.follower.configured()
    }

    fn read(&self, path: String) -> BoxFuture<'_, Result<Value, Failure>> {
        Box::pin(async move {
            if !message_path(&path) {
                return Err(Failure { kind: "invalid", status: 0 });
            }
            self.client().map_err(|e| failure(&e))?.read(&path).await.map_err(|e| failure(&e))
        })
    }

    fn put(&self, path: String, body: Value) -> BoxFuture<'_, Result<Value, Failure>> {
        Box::pin(async move {
            if !message_path(&path) {
                return Err(Failure { kind: "invalid", status: 0 });
            }
            self.client().map_err(|e| failure(&e))?.put(&path, &body).await.map_err(|e| failure(&e))
        })
    }

    fn post(&self, path: String, body: Option<Value>) -> BoxFuture<'_, Result<Value, Failure>> {
        Box::pin(async move {
            if !message_path(&path) {
                return Err(Failure { kind: "invalid", status: 0 });
            }
            self.client().map_err(|e| failure(&e))?.post(&path, body.as_ref()).await.map_err(|e| failure(&e))
        })
    }

    fn action(&self, path: String) -> BoxFuture<'_, Result<Value, Failure>> {
        Box::pin(async move {
            if !message_path(&path) {
                return Err(Failure { kind: "invalid", status: 0 });
            }
            self.client().map_err(|e| failure(&e))?.action(&path).await.map_err(|e| failure(&e))
        })
    }
}
