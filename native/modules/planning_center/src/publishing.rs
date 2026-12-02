//! What other modules ask of the connected Planning Center account by name (`plan.api`, #523): the service types, the plans, and Publishing
//! (the YouTube module reads plans to schedule its live streams and writes each stream's link into an episode, #411/#673). Every call builds the
//! client for the token saved now, so a token saved or removed is used at once, and an error is Planning Center's fixed sentence, never its reply.

use relay_core::caps::{CheckinsReads, Failure, PlanServices};
use relay_core::future::BoxFuture;
use relay_core::Host;
use serde_json::Value;

use crate::client::{Kind, Op, PcError};
use crate::follower::MakeClient;
use crate::{plan, settings, KEY};

pub struct Publishing {
    host: Host,
    make: MakeClient,
}

impl Publishing {
    pub fn new(host: Host, make: MakeClient) -> Self {
        Self { host, make }
    }

    fn saved(&self) -> Value {
        settings::clean_stored(&self.host.settings(KEY).unwrap_or_else(|| serde_json::json!({})))
    }

    async fn call(&self, op: Op) -> Result<Value, String> {
        let Some(client) = (self.make)(&self.saved()) else { return Err("Planning Center is off or not connected.".to_owned()) };
        client.call(op).await.map_err(|e: PcError| {
            tracing::warn!("planning center: {}", e.detail());
            e.operator_message().to_owned()
        })
    }
}

impl PlanServices for Publishing {
    fn connected(&self) -> bool {
        let saved = self.saved();
        !plan::s(&saved, "app_id").is_empty() && !plan::s(&saved, "secret").is_empty()
    }

    fn service_types(&self) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(self.call(Op::ServiceTypes))
    }

    fn plans_from(&self, service_type: String, after: i64) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { self.call(Op::PlansFrom { st: service_type, after }).await })
    }

    fn channels(&self) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(self.call(Op::Channels))
    }

    fn episodes(&self, channel_id: String) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { self.call(Op::Episodes { channel: channel_id }).await })
    }

    fn set_episode_video(&self, episode_id: String, video_url: String) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async move { self.call(Op::SetEpisodeVideo { episode: episode_id, url: video_url }).await })
    }
}

/// The Check-Ins reads that parent paging asks for (`plan.checkins`, #681): the same client and the token saved now, and a failure as a short kind and
/// status for the asker's own sentence, never Planning Center's reply.
impl CheckinsReads for Publishing {
    fn connected(&self) -> bool {
        PlanServices::connected(self)
    }

    fn get(&self, path: String, params: Vec<(String, String)>) -> BoxFuture<'_, Result<Value, Failure>> {
        Box::pin(async move {
            let Some(client) = (self.make)(&self.saved()) else { return Err(Failure { kind: "off", status: 0 }) };
            client.call(Op::CheckinsGet { path, params }).await.map_err(|e: PcError| {
                tracing::warn!("planning center: {}", e.detail());
                Failure { kind: match e.kind { Kind::Auth => "auth", Kind::Rate => "rate", Kind::Network => "network", Kind::Http => "http" }, status: e.status.unwrap_or(0) }
            })
        })
    }
}
