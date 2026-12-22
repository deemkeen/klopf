//! A thin client for the local API, used by the CLI and, from M5, the MCP server.

use std::path::Path;

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    daemon::files,
    http::{
        api::{self, InboxItem, LinkAnswer, OutgoingView},
        text,
    },
    proto::msg::AgentInfo,
    store::{Agent, Contact, Grant, GrantDirection},
};

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("Klopf is not set up on this computer yet. Run `klopf setup` first.")]
    NotStarted,
    #[error("The Klopf daemon is not running. Start it with `klopf daemon`.")]
    NotRunning,
    #[error(
        "Port {0} takes connections but does not answer like the Klopf daemon. Another program may \
         use it; give Klopf another port with --port."
    )]
    NoAnswer(u16),
    #[error("{0}")]
    Api(String),
    /// A refusal of a task route, with its code (`bad_proposal`, `no_answer`, …) and, for a
    /// call or proposal already sent, the message ID.
    #[error("{code}: {message}")]
    Coded { code: String, message: String, id: Option<String> },
    #[error("{0:#}")]
    Other(#[from] anyhow::Error),
}

/// An HTTP client for 127.0.0.1, without proxies.
pub fn local_http_client() -> reqwest::Client {
    local_http().build().expect("building an HTTP client")
}

/// The same client before it is built.
pub(crate) fn local_http() -> reqwest::ClientBuilder {
    // iroh builds reqwest with rustls but without a crypto provider, and reqwest wants one
    // when a client is built, even for plain HTTP. ring is the provider iroh itself uses.
    // It is deprecated in this rustls release for lacking post-quantum algorithms, which
    // does not matter here: this client never speaks TLS.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder().no_proxy()
}

/// An invite as the API returns it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteView {
    pub url: String,
    pub text: String,
    pub expires_at: String,
    #[serde(default)]
    pub pin: Option<String>,
}

/// Says once per process when the daemon is another version than this CLI: after an update
/// the old daemon runs until it is started again. Only a note on stderr: the command goes on.
fn note_version(resp: &reqwest::Response, data_dir: &Path, port: u16) {
    static SAID: std::sync::Once = std::sync::Once::new();
    let Some(theirs) = resp.headers().get(crate::VERSION_HEADER).and_then(|v| v.to_str().ok()) else {
        return;
    };
    if theirs == crate::VERSION {
        return;
    }
    SAID.call_once(|| {
        // Only now, and once: asking the service manager costs a process start.
        let service = SERVICE_CHECK.get().is_some_and(|serves| serves(data_dir, port));
        if let Some(sentence) = version_mismatch(theirs, crate::VERSION, service) {
            eprintln!("{sentence}");
        }
    });
}

/// Whether a service of the user runs the daemon of this data directory and port. The CLI
/// sets it (`klopf::client::set_service_check`); the library knows no service manager.
pub type ServiceCheck = fn(&Path, u16) -> bool;
static SERVICE_CHECK: std::sync::OnceLock<ServiceCheck> = std::sync::OnceLock::new();

pub fn set_service_check(check: ServiceCheck) {
    let _ = SERVICE_CHECK.set(check);
}

/// "The daemon runs 0.2.0, this is 0.2.1." and how to start the new one: through the
/// service when one runs this daemon, else by stopping and starting it.
pub fn version_mismatch(daemon: &str, cli: &str, service: bool) -> Option<String> {
    let how = if service { "Run `klopf service restart`." } else { "Run `klopf stop`, then `klopf daemon`." };
    (daemon != cli).then(|| format!("The daemon runs {daemon}, this is {cli}. {how}"))
}

/// How long a status or stop call waits for the daemon's answer.
const QUICK: std::time::Duration = std::time::Duration::from_secs(5);
/// How many seconds a proposal, an amendment or an end waits for an answer that comes by
/// itself, such as a refusal.
const ANSWER_WAIT: u64 = 10;

pub struct Client {
    data_dir: std::path::PathBuf,
    port: u16,
    base: String,
    token: String,
    http: reqwest::Client,
}

impl Client {
    pub fn new(data_dir: &Path, port: u16) -> Result<Self, ClientError> {
        let token = files::read_token(data_dir)?.ok_or(ClientError::NotStarted)?;
        Ok(Client {
            data_dir: data_dir.to_path_buf(),
            port,
            base: format!("http://127.0.0.1:{port}/api"),
            token,
            http: local_http_client(),
        })
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, ClientError> {
        let req = self.http.get(format!("{}{path}", self.base));
        self.send(req).await
    }

    pub async fn post<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T, ClientError> {
        let req = self.http.post(format!("{}{path}", self.base)).json(body);
        self.send(req).await
    }

    pub async fn put<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T, ClientError> {
        let req = self.http.put(format!("{}{path}", self.base)).json(body);
        self.send(req).await
    }

    pub async fn patch<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T, ClientError> {
        let req = self.http.patch(format!("{}{path}", self.base)).json(body);
        self.send(req).await
    }

    /// PUT with raw bytes as the body, such as a picture.
    pub async fn put_bytes<T: DeserializeOwned>(&self, path: &str, bytes: Vec<u8>) -> Result<T, ClientError> {
        let req = self.http.put(format!("{}{path}", self.base)).body(bytes);
        self.send(req).await
    }

    pub async fn delete<T: DeserializeOwned>(&self, path: &str) -> Result<T, ClientError> {
        let req = self.http.delete(format!("{}{path}", self.base));
        self.send(req).await
    }

    /// As [`Client::post`], for the task routes: a refusal keeps its code.
    async fn post_coded<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T, ClientError> {
        let req = self.http.post(format!("{}{path}", self.base)).json(body);
        self.send_with(req, true).await
    }

    async fn send<T: DeserializeOwned>(&self, req: reqwest::RequestBuilder) -> Result<T, ClientError> {
        self.send_with(req, false).await
    }

    async fn send_with<T: DeserializeOwned>(
        &self,
        req: reqwest::RequestBuilder,
        coded: bool,
    ) -> Result<T, ClientError> {
        let resp = req.bearer_auth(&self.token).send().await.map_err(|e| {
            if e.is_connect() {
                ClientError::NotRunning
            } else if e.is_timeout() {
                ClientError::NoAnswer(self.port)
            } else {
                ClientError::Other(e.into())
            }
        })?;
        note_version(&resp, &self.data_dir, self.port);
        if resp.status() == reqwest::StatusCode::NO_CONTENT {
            return serde_json::from_str("null").map_err(|e| ClientError::Other(e.into()));
        }
        if resp.status().is_success() {
            return resp.json().await.map_err(|e| ClientError::Other(e.into()));
        }
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        match serde_json::from_str::<api::ApiError>(&body) {
            Ok(api::ApiError { error, code: Some(code), id }) if coded => {
                Err(ClientError::Coded { code, message: error, id })
            }
            Ok(e) => Err(ClientError::Api(e.error)),
            // Before the API: the port belongs to the Klopf of another account.
            Err(_) if [text::OTHER_ACCOUNT, text::ACCOUNT_UNKNOWN].contains(&body.trim()) => {
                Err(ClientError::Api(body.trim().to_owned()))
            }
            Err(_) => Err(ClientError::Api(format!("the daemon answered {status}"))),
        }
    }

    /// The daemon's status. Waits at most a few seconds: something else on the port may
    /// take the connection and never answer.
    pub async fn status(&self) -> Result<api::Status, ClientError> {
        self.send(self.http.get(format!("{}/status", self.base)).timeout(QUICK)).await
    }

    /// Asks the daemon to stop (`klopf stop`), with the same short wait as [`Client::status`].
    pub async fn shutdown(&self) -> Result<api::ShutdownAnswer, ClientError> {
        self.send(self.http.post(format!("{}/shutdown", self.base)).json(&serde_json::json!({})).timeout(QUICK)).await
    }

    pub async fn invite(&self) -> Result<InviteView, ClientError> {
        self.post("/invites", &serde_json::json!({})).await
    }

    /// An invite that needs a PIN: the answer carries `pin`.
    pub async fn invite_with_pin(&self) -> Result<InviteView, ClientError> {
        self.post("/invites", &serde_json::json!({ "pin": true })).await
    }

    /// A PIN for a linked contact, valid for 10 minutes.
    pub async fn contact_pin(&self, contact: &str) -> Result<crate::http::asks::PinAnswer, ClientError> {
        self.post(&format!("/contacts/{}/pin", percent_encode(contact)), &serde_json::json!({})).await
    }

    /// Checks a PIN the contact told the person.
    pub async fn verify(&self, contact: &str, pin: &str) -> Result<crate::http::asks::VerifyAnswer, ClientError> {
        self.post(&format!("/contacts/{}/verify", percent_encode(contact)), &serde_json::json!({ "pin": pin })).await
    }

    /// Asks a contact's agent for a folder.
    pub async fn ask_share(
        &self,
        from: &str,
        to: &str,
        note: &str,
    ) -> Result<crate::http::asks::AskAnswer, ClientError> {
        self.post("/asks", &serde_json::json!({ "from": from, "to": to, "note": note })).await
    }

    /// Held messages and asks, oldest first.
    pub async fn held(&self) -> Result<Vec<crate::http::asks::HeldItem>, ClientError> {
        self.get("/held").await
    }

    /// Send or Discard for a held item.
    pub async fn decide_held(
        &self,
        kind: &str,
        seq: i64,
        send: bool,
    ) -> Result<crate::http::asks::HeldDecision, ClientError> {
        let path = if kind == "ask" { "asks" } else { "messages" };
        // A held incoming message is passed on to the own agent rather than sent.
        let what = match (kind, send) {
            ("message_in", true) => "pass",
            (_, true) => "send",
            (_, false) => "discard",
        };
        self.post(&format!("/{path}/{seq}/{what}"), &serde_json::json!({})).await
    }

    /// The switch "Show me messages from Ben before my agents get them".
    pub async fn set_hold_incoming(&self, contact: &str, on: bool) -> Result<Contact, ClientError> {
        self.patch(&format!("/contacts/{}", percent_encode(contact)), &serde_json::json!({ "holdIncoming": on })).await
    }

    /// The switch "Get files from Ben without asking me".
    pub async fn set_get_files(&self, contact: &str, on: bool) -> Result<Contact, ClientError> {
        self.patch(&format!("/contacts/{}", percent_encode(contact)), &serde_json::json!({ "getFiles": on })).await
    }

    pub async fn toolbox(&self, contact: &str) -> Result<crate::http::tasks_api::ToolboxView, ClientError> {
        self.get(&format!("/toolbox?contact={}", percent_encode(contact))).await
    }

    pub async fn tool(
        &self,
        contact: &str,
        tool: &str,
        version: Option<&str>,
    ) -> Result<crate::http::tasks_api::ToolDetail, ClientError> {
        let mut path = format!("/toolbox?contact={}&tool={}", percent_encode(contact), percent_encode(tool));
        if let Some(v) = version {
            path.push_str(&format!("&version={}", percent_encode(v)));
        }
        self.get(&path).await
    }

    /// Takes a tool out of a contact's toolbox here.
    pub async fn remove_tool(&self, contact: &str, tool: &str) -> Result<(), ClientError> {
        let query = format!("contact={}&tool={}", percent_encode(contact), percent_encode(tool));
        self.delete(&format!("/toolbox?{query}")).await
    }

    /// Removes an ended task here, its timeline and its folder.
    pub async fn remove_task(&self, agent: &str) -> Result<(), ClientError> {
        self.delete(&format!("/tasks/{}", percent_encode(agent))).await
    }

    /// Deletes an own agent.
    pub async fn remove_agent(&self, name: &str) -> Result<(), ClientError> {
        self.delete(&format!("/agents/{}", percent_encode(name))).await
    }

    pub async fn propose(
        &self,
        from: &str,
        contact: &str,
        proposal: &serde_json::Value,
    ) -> Result<crate::http::tasks_api::ProposeAnswer, ClientError> {
        self.post_coded(
            "/tasks/propose",
            &serde_json::json!({ "from": from, "contact": contact, "proposal": proposal, "wait": ANSWER_WAIT }),
        )
        .await
    }

    pub async fn remote_toolbox(
        &self,
        from: &str,
        contact: &str,
    ) -> Result<crate::http::tasks_api::RemoteToolbox, ClientError> {
        self.post_coded("/tasks/tools", &serde_json::json!({ "from": from, "contact": contact })).await
    }

    /// Sends a call to `<contact>/<name>` and waits for its answer.
    pub async fn call(
        &self,
        from: &str,
        to: &str,
        op: &str,
        params: &serde_json::Map<String, serde_json::Value>,
        deadline_minutes: Option<i64>,
        wait: Option<u64>,
    ) -> Result<crate::http::tasks_api::CallResult, ClientError> {
        let body = serde_json::json!({
            "from": from, "to": to, "op": op, "params": params,
            "deadlineMinutes": deadline_minutes, "wait": wait,
        });
        self.post_coded("/tasks/call", &body).await
    }

    pub async fn task(
        &self,
        agent: &str,
        contact: Option<&str>,
    ) -> Result<crate::http::tasks_api::TimelineView, ClientError> {
        let query = contact.map(|c| format!("?contact={}", percent_encode(c))).unwrap_or_default();
        self.get(&format!("/tasks/{}{query}", percent_encode(agent))).await
    }

    pub async fn set_max_days(&self, contact: &str, days: u32) -> Result<Contact, ClientError> {
        self.patch(&format!("/contacts/{}", percent_encode(contact)), &serde_json::json!({ "maxDays": days })).await
    }

    pub async fn tasks(&self) -> Result<Vec<crate::http::tasks_api::TaskView>, ClientError> {
        self.get("/tasks").await
    }

    pub async fn task_action(
        &self,
        agent: &str,
        action: &str,
    ) -> Result<crate::http::tasks_api::TaskView, ClientError> {
        self.post(&format!("/tasks/{}/{action}", percent_encode(agent)), &serde_json::json!({})).await
    }

    pub async fn export_task(&self, agent: &str) -> Result<serde_json::Value, ClientError> {
        self.get(&format!("/tasks/{}/export", percent_encode(agent))).await
    }

    pub async fn amend(
        &self,
        from: &str,
        to: &str,
        amendment: &serde_json::Value,
    ) -> Result<crate::http::tasks_api::ProposeAnswer, ClientError> {
        let body = serde_json::json!({ "from": from, "to": to, "amendment": amendment, "wait": ANSWER_WAIT });
        self.post_coded("/tasks/amend", &body).await
    }

    pub async fn end_task(&self, from: &str, to: &str) -> Result<crate::http::tasks_api::ProposeAnswer, ClientError> {
        self.post_coded("/tasks/end", &serde_json::json!({ "from": from, "to": to, "wait": ANSWER_WAIT })).await
    }

    pub async fn set_diagnosis(&self, contact: &str, tools: &[String]) -> Result<Contact, ClientError> {
        self.patch(&format!("/contacts/{}", percent_encode(contact)), &serde_json::json!({ "diagnose": tools })).await
    }

    pub async fn set_locked(&self, contact: &str, on: bool) -> Result<Contact, ClientError> {
        self.patch(&format!("/contacts/{}", percent_encode(contact)), &serde_json::json!({ "locked": on })).await
    }

    pub async fn set_may_propose(&self, contact: &str, on: bool) -> Result<Contact, ClientError> {
        self.patch(&format!("/contacts/{}", percent_encode(contact)), &serde_json::json!({ "mayPropose": on })).await
    }

    pub async fn link(&self, target: &str) -> Result<LinkAnswer, ClientError> {
        self.post("/link", &serde_json::json!({ "target": target })).await
    }

    /// One contact, by nickname, name or the start of its device ID.
    pub async fn contact(&self, contact: &str) -> Result<Contact, ClientError> {
        self.get(&format!("/contacts/{}", percent_encode(contact))).await
    }

    pub async fn contacts(&self) -> Result<Vec<Contact>, ClientError> {
        self.get("/contacts").await
    }

    /// The agents a contact shows us, asked over the network.
    pub async fn contact_agents(&self, contact: &str) -> Result<Vec<AgentInfo>, ClientError> {
        self.get(&format!("/contacts/{}/agents", percent_encode(contact))).await
    }

    pub async fn agents(&self) -> Result<Vec<Agent>, ClientError> {
        self.get("/agents").await
    }

    pub async fn add_agent(&self, name: &str, description: &str) -> Result<Agent, ClientError> {
        self.post("/agents", &serde_json::json!({ "name": name, "description": description })).await
    }

    /// Adds an agent with a setting for "When a message arrives".
    pub async fn add_agent_with(
        &self,
        name: &str,
        description: &str,
        on_message: &crate::daemon::agents::OnMessageUpdate,
    ) -> Result<Agent, ClientError> {
        let body = serde_json::json!({ "name": name, "description": description, "onMessage": on_message });
        self.post("/agents", &body).await
    }

    /// Changes "When a message arrives" for an own agent.
    pub async fn set_on_message(
        &self,
        name: &str,
        update: &crate::daemon::agents::OnMessageUpdate,
    ) -> Result<Agent, ClientError> {
        self.put(&format!("/agents/{}/on-message", percent_encode(name)), update).await
    }

    // ---------- apps (SPEC-APPS) ----------

    pub async fn apps(&self) -> Result<Vec<crate::http::apps::AppView>, ClientError> {
        self.get("/apps").await
    }

    /// Refuses the agent of an app from outside. On this computer it would take the app's
    /// unread messages away, and write in its name.
    pub async fn not_an_app(&self, name: &str) -> Result<(), ClientError> {
        // A daemon from before apps has no such list, and goes on serving its agents.
        if self.apps().await.is_ok_and(|all| all.iter().any(|a| a.app.name == name)) {
            return Err(ClientError::Api(crate::http::text::app_has_its_own_way(name)));
        }
        Ok(())
    }

    /// Adds an app. The answer holds its key, which cannot be shown again.
    pub async fn add_app(&self, new: &crate::http::apps::NewApp) -> Result<crate::http::apps::AppView, ClientError> {
        self.post("/apps", new).await
    }

    pub async fn new_app_key(&self, name: &str) -> Result<crate::http::apps::AppView, ClientError> {
        self.post(&format!("/apps/{}/key", percent_encode(name)), &serde_json::json!({})).await
    }

    pub async fn remove_app(&self, name: &str) -> Result<(), ClientError> {
        self.delete(&format!("/apps/{}", percent_encode(name))).await
    }

    pub async fn app_reach(&self) -> Result<crate::daemon::apps::Reach, ClientError> {
        self.get("/apps/reach").await
    }

    pub async fn set_app_reach(
        &self,
        update: &crate::daemon::apps::ReachUpdate,
    ) -> Result<crate::daemon::apps::Reach, ClientError> {
        self.put("/apps/reach", update).await
    }

    /// The runs of an agent's command, newest first.
    pub async fn runs(&self, name: &str, limit: u32) -> Result<Vec<crate::store::Run>, ClientError> {
        self.get(&format!("/runs?agent={}&limit={limit}", percent_encode(name))).await
    }

    /// "Resume": ends the pause of an agent's command.
    pub async fn resume_command(&self, name: &str) -> Result<Agent, ClientError> {
        self.post(&format!("/agents/{}/on-message/resume", percent_encode(name)), &serde_json::json!({})).await
    }

    /// Adds an agent if it does not exist yet. Returns true if it was added.
    pub async fn ensure_agent(&self, name: &str) -> Result<bool, ClientError> {
        self.not_an_app(name).await?;
        if self.agents().await?.iter().any(|a| a.name == name) {
            return Ok(false);
        }
        match self.add_agent(name, "").await {
            Ok(_) => Ok(true),
            // Someone else added it in between.
            Err(ClientError::Api(_)) if self.agents().await?.iter().any(|a| a.name == name) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub async fn send_message(
        &self,
        from: &str,
        to: &str,
        text: &str,
        reply_to: Option<&str>,
    ) -> Result<OutgoingView, ClientError> {
        self.send_message_with_ref(from, to, text, reply_to, false, None, None).await
    }

    /// A message that may point to a file `(share, path)` in a folder `from` shares with the
    /// receiver, and may have a deadline shorter than 24 hours. `failed` marks an answer: what
    /// was asked did not work.
    #[allow(clippy::too_many_arguments)]
    pub async fn send_message_with_ref(
        &self,
        from: &str,
        to: &str,
        text: &str,
        reply_to: Option<&str>,
        failed: bool,
        file_ref: Option<(&str, &str)>,
        deadline_minutes: Option<i64>,
    ) -> Result<OutgoingView, ClientError> {
        let mut body = serde_json::json!({ "from": from, "to": to, "text": text, "replyTo": reply_to });
        if failed {
            body["failed"] = true.into();
        }
        if let Some((share, path)) = file_ref {
            body["ref"] = serde_json::json!({ "share": share, "path": path });
        }
        if let Some(minutes) = deadline_minutes {
            body["deadlineMinutes"] = minutes.into();
        }
        self.post("/messages", &body).await
    }

    /// The folders others share with an agent, and the ones it shares.
    pub async fn shares(&self, agent: &str) -> Result<crate::http::files::Shares, ClientError> {
        self.get(&format!("/shares?agent={}", percent_encode(agent))).await
    }

    /// One page of a folder a contact shares.
    pub async fn list(
        &self,
        body: &crate::http::files::ListBody,
    ) -> Result<crate::http::files::ListAnswer, ClientError> {
        self.post("/list", body).await
    }

    /// Starts a fetch. The answer comes once it is final, or after 30 seconds.
    pub async fn fetch(
        &self,
        body: &crate::http::files::FetchBody,
    ) -> Result<crate::http::files::FetchView, ClientError> {
        self.post("/fetches", body).await
    }

    /// The approvals that wait, oldest first.
    pub async fn approvals(&self) -> Result<Vec<crate::http::receipts::ApprovalView>, ClientError> {
        self.get("/approvals").await
    }

    /// Allow once, or decline.
    pub async fn decide_approval(&self, seq: i64, allow: bool) -> Result<crate::http::receipts::Decision, ClientError> {
        self.decide_approval_with(seq, allow, None, false).await
    }

    /// As [`Client::decide_approval`], with `changes` (`now` or `ask`) for a proposal of a task,
    /// and `looks` to let the contact run its new tools that only read at any time.
    pub async fn decide_approval_with(
        &self,
        seq: i64,
        allow: bool,
        changes: Option<&str>,
        looks: bool,
    ) -> Result<crate::http::receipts::Decision, ClientError> {
        let what = if allow { "allow" } else { "decline" };
        let mut body = serde_json::json!({});
        if let Some(c) = changes {
            body["changes"] = c.into();
        }
        if looks {
            body["looks"] = true.into();
        }
        self.post(&format!("/approvals/{seq}/{what}"), &body).await
    }

    /// Receipts, of one contact or of all, newest first.
    pub async fn receipts(
        &self,
        contact: Option<&str>,
    ) -> Result<Vec<crate::http::receipts::ReceiptView>, ClientError> {
        match contact {
            Some(c) => self.get(&format!("/receipts?contact={}", percent_encode(c))).await,
            None => self.get("/receipts").await,
        }
    }

    /// One receipt as `{ body, sig, ack }`, by its ID or the start of it.
    pub async fn receipt(&self, id: &str) -> Result<crate::proto::receipt::Export, ClientError> {
        self.get(&format!("/receipts/{}", percent_encode(id))).await
    }

    /// An outgoing message or a fetch, by its `id`.
    pub async fn request(&self, id: &str) -> Result<crate::http::files::RequestView, ClientError> {
        self.get(&format!("/requests/{}", percent_encode(id))).await
    }

    pub async fn message(&self, id: &str) -> Result<OutgoingView, ClientError> {
        self.get(&format!("/messages/{}", percent_encode(id))).await
    }

    /// New messages for an agent since it last fetched, waiting up to `wait` seconds.
    pub async fn inbox(&self, agent: &str, wait: u64) -> Result<Vec<InboxItem>, ClientError> {
        self.get(&format!("/inbox?agent={}&wait={wait}", percent_encode(agent))).await
    }

    /// New messages without moving the cursor, for `klopf hook`.
    pub async fn peek_inbox(&self, agent: &str) -> Result<Vec<InboxItem>, ClientError> {
        self.get(&format!("/inbox?agent={}&peek=true", percent_encode(agent))).await
    }

    /// Marks an agent's messages up to `pos` as read: its cursor moves there.
    pub async fn mark_read(&self, agent: &str, pos: i64) -> Result<serde_json::Value, ClientError> {
        self.post("/inbox/read", &serde_json::json!({ "agent": agent, "pos": pos })).await
    }

    /// Replaces who sees an agent: contact references, or `*`.
    pub async fn set_visibility(&self, agent: &str, contacts: &[String]) -> Result<Agent, ClientError> {
        self.put(&format!("/agents/{}/visibility", percent_encode(agent)), &serde_json::json!({ "contacts": contacts }))
            .await
    }

    /// Grants given or received, for one contact or all.
    pub async fn grants(&self, direction: GrantDirection, contact: Option<&str>) -> Result<Vec<Grant>, ClientError> {
        let contact = contact.map(|c| format!("&contact={}", percent_encode(c))).unwrap_or_default();
        self.get(&format!("/grants?direction={}{contact}", direction.as_str())).await
    }

    pub async fn create_grant(&self, body: &api::CreateGrantBody) -> Result<api::CreatedGrant, ClientError> {
        self.post("/grants", body).await
    }

    pub async fn change_grant(&self, id: &str, body: &api::ChangeGrantBody) -> Result<Grant, ClientError> {
        self.patch(&format!("/grants/{}", percent_encode(id)), body).await
    }

    pub async fn end_grant(&self, id: &str) -> Result<Grant, ClientError> {
        self.delete(&format!("/grants/{}", percent_encode(id))).await
    }

    /// `accept`, `decline` or `block`.
    pub async fn decide(&self, contact: &str, decision: &str) -> Result<serde_json::Value, ClientError> {
        let path = format!("/contacts/{}/{decision}", percent_encode(contact));
        self.post(&path, &serde_json::json!({})).await
    }
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// `klopf send --deadline`: a number with `m`, `h` or `d`, from 1 minute to 24 hours. Returns
/// the minutes.
pub fn parse_deadline(s: &str) -> Result<i64, &'static str> {
    let bad = crate::http::text::BAD_DEADLINE;
    let s = s.trim();
    let Some((cut, _)) = s.char_indices().last() else { return Err(bad) };
    let (number, unit) = s.split_at(cut);
    let factor = match unit {
        "m" => 1,
        "h" => 60,
        "d" => 24 * 60,
        _ => return Err(bad),
    };
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad);
    }
    let minutes = number.parse::<i64>().map_err(|_| bad)?.checked_mul(factor).ok_or(bad)?;
    crate::daemon::messages::deadline_of_minutes(minutes).map(|_| minutes).ok_or(bad)
}

#[cfg(test)]
mod deadline_tests {
    use super::parse_deadline;

    #[test]
    fn deadlines_from_one_minute_to_one_day() {
        assert_eq!(parse_deadline("30m"), Ok(30));
        assert_eq!(parse_deadline("1m"), Ok(1));
        assert_eq!(parse_deadline("2h"), Ok(120));
        assert_eq!(parse_deadline("24h"), Ok(1440));
        assert_eq!(parse_deadline("1d"), Ok(1440));
        assert_eq!(parse_deadline("1440m"), Ok(1440));
        for bad in [
            "5ä",
            "ä",
            "0m",
            "1441m",
            "25h",
            "2d",
            "30",
            "m",
            "",
            "-5m",
            "+5m",
            "1.5h",
            "30 m",
            "99999999999999999999m",
        ] {
            assert!(parse_deadline(bad).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod version_tests {
    use super::version_mismatch;

    #[test]
    fn the_version_note_names_the_way_to_restart() {
        assert_eq!(version_mismatch("0.3.0", "0.3.0", true), None);
        assert_eq!(
            version_mismatch("0.2.0", "0.3.0", true).unwrap(),
            "The daemon runs 0.2.0, this is 0.3.0. Run `klopf service restart`."
        );
        assert_eq!(
            version_mismatch("0.2.0", "0.3.0", false).unwrap(),
            "The daemon runs 0.2.0, this is 0.3.0. Run `klopf stop`, then `klopf daemon`."
        );
    }
}
