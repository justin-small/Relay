//! Command Center (#494): Relay's own MCP server and the chat page that drives it. A module (#157): off, neither is there.
//!
//! The tools are the command list (#324): core and every module register what they can do, and each command is served as a tool
//! with its description, typed arguments, permission and risk. Nothing here names a module or a command, so a new tool is a new
//! command in the module that owns it. A tool runs as the person who asked, a `confirm` one only once a person has said yes,
//! and a `blocked` one is never there.

pub const KEY: &str = "mcp";

pub mod approvals;
pub mod chat;
pub mod history;
pub mod limit;
pub mod protocol;
pub mod routes;
pub mod run;
pub mod settings;
pub mod tools;

use std::sync::{Arc, OnceLock};

use axum::Router;
use relay_core::future::BoxFuture;
use relay_core::{AdminPage, AppError, Health, Host, Manifest, Module, Permission};
use serde_json::Value;
use sqlx::SqlitePool;

use crate::routes::{Ctx, Inner};

pub const MANIFEST: Manifest = Manifest {
    id: "mcp",
    name: "Command Center",
    version: "1.0.0",
    summary: "Drive Relay by chat, or from an AI app over MCP.",
    settings_key: KEY,
    guide: "https://github.com/justin-small/relay#command-center",
    uses: &[],
    route_prefixes: &["/api/mcp", "/api/admin/mcp"],
    renamed_from: "",
    section: "Show",
};

pub const PERMISSIONS: &[Permission] = &[
    Permission { id: "mcp.use", label: "Use Command Center and connect AI apps to Relay", group: "Command Center", min_role: "operator" },
    Permission { id: "mcp.manage", label: "Choose Command Center's tools and pipelines", group: "Command Center", min_role: "admin" },
];

const PAGES: &[AdminPage] = &[AdminPage {
    id: "commandcenter",
    title: "Command Center",
    template: "mcp.html",
    icon: r#"<path d="M2 3h12v8H7l-3 3v-3H2z"/><path d="M5 6h6M5 8.5h4"/>"#,
    permission: "mcp.use",
    tab_of: "",
}];

#[derive(Default)]
pub struct CommandCenter {
    ctx: OnceLock<Ctx>,
}

impl CommandCenter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Where conversations are kept; `None` while there is no database.
    pub fn use_database(&self, pool: Option<SqlitePool>) {
        if let Some(c) = self.ctx.get() {
            c.use_database(pool);
        }
    }
}

impl Module for CommandCenter {
    fn manifest(&self) -> &Manifest {
        &MANIFEST
    }

    fn traffic(&self) -> &'static [relay_core::Traffic] {
        &[relay_core::Traffic { id: KEY, label: "Command Center (the AI model)", media: false, exclusive: false }]
    }

    fn defaults(&self) -> Value {
        settings::defaults()
    }

    fn permissions(&self) -> &'static [Permission] {
        PERMISSIONS
    }

    fn clean(&self, raw: &Value) -> Value {
        settings::clean(raw)
    }

    fn admin_pages(&self) -> &'static [AdminPage] {
        PAGES
    }

    fn admin_scripts(&self) -> &'static [&'static str] {
        &["mcp.js"]
    }

    fn admin_styles(&self) -> &'static [&'static str] {
        &["mcp.css"]
    }

    fn routes(&self) -> Router {
        self.ctx.get().map_or_else(Router::new, |c| routes::router(Arc::clone(c)))
    }

    fn attach(&self, host: &Host) {
        // Attached once; a second call keeps the first.
        drop(self.ctx.set(Arc::new(Inner::new(host.clone()))));
    }

    fn start(&self, host: Host, _settings: Value) -> BoxFuture<'_, Result<(), AppError>> {
        Box::pin(async move {
            if let Some(pool) = host.using::<SqlitePool>(relay_core::screens::DB) {
                if history::migrate(&pool).await.is_ok() {
                    self.use_database(Some((*pool).clone()));
                } else {
                    tracing::warn!("mcp: its table could not be made, so conversations are not kept");
                }
            }
            Ok(())
        })
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(c) = self.ctx.get() {
                c.clear();
            }
        })
    }

    fn health(&self) -> Health {
        Health::idle()
    }
}
