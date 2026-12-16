//! `/api/apps`: apps and whether they can reach this Klopf (SPEC-APPS). All of it is the
//! person's; no MCP tool calls it.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};

use super::{
    api::{double_option, error, internal},
    text,
};
use crate::{
    daemon::{
        Shared, app_files,
        apps::{self, AppError, ReachUpdate, WithKey},
        messages,
    },
    store::App,
};

/// An app as the API shows it. The key comes only with a new one.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppView {
    #[serde(flatten)]
    pub app: App,
    /// The device IDs of the contacts it knows.
    pub contacts: Vec<String>,
    /// The folders those contacts share with it or with all agents.
    #[serde(default)]
    pub folders: Vec<FolderView>,
    /// Whether its key has ended.
    pub ended: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// A folder a contact shares with an app's agent or with all agents.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderView {
    /// `contact/agent/share`, as `PUT /apps/{name}/folders` takes it.
    pub folder: String,
    pub expires: Option<String>,
    /// Whether the person ticked it: the app may read every file in it.
    pub on: bool,
}

fn view(shared: &Shared, app: App, key: Option<String>) -> anyhow::Result<AppView> {
    let contacts = apps::contacts_of(shared, &app.name)?.into_iter().map(|c| c.device_id).collect();
    let all = shared.store.contacts()?;
    let folders = app_files::offered(shared, &app.name)?
        .into_iter()
        .map(|f| {
            let from = messages::address(&messages::contact_handle(&all, &f.grant.contact), &f.grant.peer_agent);
            FolderView { folder: format!("{from}/{}", f.grant.label), expires: f.grant.expires_at, on: f.on }
        })
        .collect();
    Ok(AppView { contacts, folders, ended: app.ended(&crate::proto::msg::now()), app, key })
}

fn refusal(e: &AppError) -> Response {
    let status = match e {
        AppError::NoSuchContact | AppError::NoSuchApp | AppError::NoSuchFolder => StatusCode::NOT_FOUND,
        AppError::Taken | AppError::Ambiguous | AppError::NotLinked | AppError::Everyone => StatusCode::CONFLICT,
        _ => StatusCode::BAD_REQUEST,
    };
    error(status, &e.to_string())
}

fn answer(status: StatusCode, v: anyhow::Result<AppView>) -> Response {
    match v {
        Ok(v) => (status, Json(v)).into_response(),
        Err(e) => internal(e),
    }
}

pub async fn list(State(shared): State<Arc<Shared>>) -> Response {
    let all = || shared.store.apps()?.into_iter().map(|a| view(&shared, a, None)).collect::<anyhow::Result<Vec<_>>>();
    match all() {
        Ok(v) => Json(v).into_response(),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewApp {
    pub name: String,
    /// `claude`.
    pub provider: String,
    /// By nickname, name or device ID.
    #[serde(default)]
    pub contacts: Vec<String>,
    /// "Ask me before it sends". Left out: off.
    #[serde(default)]
    pub ask_first: bool,
    /// The days until its key ends, or `null` for no end. Left out: 90.
    #[serde(default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub days: Option<Option<u32>>,
}

pub async fn add(State(shared): State<Arc<Shared>>, Json(new): Json<NewApp>) -> Response {
    let add = apps::Add {
        name: &new.name,
        provider: &new.provider,
        contacts: &new.contacts,
        ask_first: new.ask_first,
        days: new.days.unwrap_or(Some(apps::DEFAULT_DAYS)),
    };
    match apps::add(&shared, &add) {
        Ok(Ok(WithKey { app, key })) => answer(StatusCode::CREATED, view(&shared, app, Some(key))),
        Ok(Err(e)) => refusal(&e),
        Err(e) => internal(e),
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AppUpdate {
    #[serde(default)]
    pub ask_first: Option<bool>,
    /// The whole new list. Left out: unchanged.
    #[serde(default)]
    pub contacts: Option<Vec<String>>,
    /// A new end for its key, in days from today, or `null` for no end. Left out: unchanged.
    #[serde(default, deserialize_with = "double_option")]
    pub days: Option<Option<u32>>,
}

pub async fn change(State(shared): State<Arc<Shared>>, Path(name): Path<String>, Json(u): Json<AppUpdate>) -> Response {
    let change = apps::Change { ask_first: u.ask_first, contacts: u.contacts, days: u.days };
    match apps::change(&shared, &name, &change) {
        Ok(Ok(app)) => answer(StatusCode::OK, view(&shared, app, None)),
        Ok(Err(e)) => refusal(&e),
        Err(e) => internal(e),
    }
}

/// Ticks one folder for an app, or takes the tick away.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FolderTick {
    /// `contact/agent/share`, or `contact/share` for one the contact's person shares.
    pub folder: String,
    pub on: bool,
}

pub async fn put_folder(
    State(shared): State<Arc<Shared>>,
    Path(name): Path<String>,
    Json(t): Json<FolderTick>,
) -> Response {
    let done = app_files::tick_named(&shared, &name, &t.folder, t.on).and_then(|r| Ok((r, shared.store.app(&name)?)));
    match done {
        Ok((Ok(()), Some(app))) => answer(StatusCode::OK, view(&shared, app, None)),
        Ok((Ok(()), None)) => refusal(&AppError::NoSuchApp),
        Ok((Err(e), _)) => refusal(&e),
        Err(e) => internal(e),
    }
}

pub async fn new_key(State(shared): State<Arc<Shared>>, Path(name): Path<String>) -> Response {
    match apps::renew_key(&shared, &name) {
        Ok(Ok(WithKey { app, key })) => answer(StatusCode::OK, view(&shared, app, Some(key))),
        Ok(Err(e)) => refusal(&e),
        Err(e) => internal(e),
    }
}

pub async fn remove(State(shared): State<Arc<Shared>>, Path(name): Path<String>) -> Response {
    match apps::remove(&shared, &name) {
        Ok(true) => StatusCode::NO_CONTENT.into_response(),
        Ok(false) => error(StatusCode::NOT_FOUND, text::NO_SUCH_APP),
        Err(e) => internal(e),
    }
}

pub async fn get_reach(State(shared): State<Arc<Shared>>) -> Response {
    match apps::reach(&shared) {
        Ok(r) => Json(r).into_response(),
        Err(e) => internal(e),
    }
}

pub async fn put_reach(State(shared): State<Arc<Shared>>, Json(u): Json<ReachUpdate>) -> Response {
    match apps::set_reach(&shared, &u).await {
        Ok(Ok(r)) => Json(r).into_response(),
        Ok(Err(e)) => refusal(&e),
        Err(e) => internal(e),
    }
}
