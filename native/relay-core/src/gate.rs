//! Puts one permission in front of a route (#662). It uses [`Host`] to reach the server's [`Authorizer`](crate::access::Authorizer),
//! so it sits above both `module` and `access`.
//!
//! [`gate`] asks about the whole church. [`gate_in`] is for a route that acts on equipment in a building (#1024): someone the
//! church-wide check refuses is let through when a role they hold in that building allows it.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{FromRequestParts, RawPathParams, Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::MethodRouter;
use serde_json::Value;

use crate::error::{AppError, ErrorCode};
use crate::module::Host;

/// The most of a body read to find which equipment a refused request is about.
const BODY_MAX: usize = 64 * 1024;

/// What a request names, for finding the building it acts in.
pub struct Asked {
    pub path: BTreeMap<String, String>,
    /// The JSON body; `null` when there is none.
    pub body: Value,
}

/// The buildings a request acts in, all of which the caller needs the permission in. `None` when any of it belongs to the whole
/// church or cannot be told.
pub type Buildings = Arc<dyn Fn(&Asked) -> Option<Vec<String>> + Send + Sync>;

async fn check(State((host, permission)): State<(Host, &'static str)>, request: Request, next: Next) -> Response {
    let Some(authorizer) = host.authorizer() else {
        return AppError::new(ErrorCode::SignInRequired).into_response();
    };
    let (parts, body) = request.into_parts();
    if let Err(refusal) = authorizer.require(&parts, permission).await {
        return refusal;
    }
    next.run(Request::from_parts(parts, body)).await
}

async fn check_in(State((host, permission, buildings)): State<(Host, &'static str, Buildings)>, request: Request, next: Next) -> Response {
    let Some(authorizer) = host.authorizer() else {
        return AppError::new(ErrorCode::SignInRequired).into_response();
    };
    let (mut parts, body) = request.into_parts();
    let Err(refusal) = authorizer.require(&parts, permission).await else {
        return next.run(Request::from_parts(parts, body)).await;
    };
    // Only a signed-in person without the church-wide permission is worth looking further for.
    if refusal.status() != StatusCode::FORBIDDEN {
        return refusal;
    }
    let path = match RawPathParams::from_request_parts(&mut parts, &()).await {
        Ok(params) => params.iter().map(|(k, v)| (k.to_owned(), v.to_owned())).collect(),
        Err(_) => BTreeMap::new(),
    };
    let Ok(bytes) = axum::body::to_bytes(body, BODY_MAX).await else { return refusal };
    let asked = Asked { path, body: serde_json::from_slice(&bytes).unwrap_or(Value::Null) };
    let Some(wanted) = buildings(&asked).filter(|b| !b.is_empty()) else { return refusal };
    for building in &wanted {
        if authorizer.require_in(&parts, permission, building).await.is_err() {
            return refusal;
        }
    }
    next.run(Request::from_parts(parts, Body::from(bytes))).await
}

/// `route` answers only a caller who holds `permission`.
pub fn gate<S: Clone + Send + Sync + 'static>(host: &Host, permission: &'static str, route: MethodRouter<S>) -> MethodRouter<S> {
    route.layer(middleware::from_fn_with_state((host.clone(), permission), check))
}

/// `route` answers a caller who holds `permission` church-wide, or in every building `buildings` says the request acts in.
pub fn gate_in<S: Clone + Send + Sync + 'static>(host: &Host, permission: &'static str, buildings: Buildings, route: MethodRouter<S>) -> MethodRouter<S> {
    route.layer(middleware::from_fn_with_state((host.clone(), permission, buildings), check_in))
}

/// The building of the item with `id` in `list` of a module's settings block; `None` when it belongs to the whole church.
pub fn building_of_item(settings: Option<&Value>, list: &str, id: &str) -> Option<String> {
    let item = settings?.get(list)?.as_array()?.iter().find(|i| i.get("id").and_then(Value::as_str) == Some(id))?;
    item.get("building").and_then(Value::as_str).filter(|b| !b.is_empty()).map(str::to_owned)
}
