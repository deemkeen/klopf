//! The cards an app shows in its chat (SPEC-APPS, "Cards in the chat"): MCP Apps, the extension
//! `io.modelcontextprotocol/ui`. Each is one page with its script and style inside, and names no
//! address. The one thing that may come from elsewhere is Claude's typeface, see [`TYPEFACE`].

use std::sync::LazyLock;

use rmcp::model::{ExtensionCapabilities, MetaObject, Resource, ResourceContents};
use serde_json::{Value, json};

pub const EXTENSION: &str = "io.modelcontextprotocol/ui";
pub const MIME: &str = "text/html;profile=mcp-app";

/// Where Claude keeps its typeface. Claude hands a card the rules that load it, and the frame
/// lets in only what the card's own list names. An app that hands over none loads nothing.
const TYPEFACE: &str = "https://assets.claude.ai";

pub struct Card {
    name: &'static str,
    title: &'static str,
    page: String,
    /// An app may keep a page as long as it likes, so a changed page gets another address.
    uri: String,
}

impl Card {
    fn new(name: &'static str, title: &'static str, page: &str) -> Card {
        let page = page
            .replace("/*base.css*/", include_str!("base.css").trim_end())
            .replace("/*base.js*/", include_str!("base.js").trim_end())
            // Without the room around it that the side list needs.
            .replace("<!--logo-->", &crate::http::side::LOGO.replace("227 166 1323 554", "287 226 1203 434"))
            .replace("<!--icons-->", include_str!("icons.html").trim_end());
        let uri = format!("ui://klopf/{name}/{}", &crate::tasks::sha256_hex(page.as_bytes())[..8]);
        Card { name, title, page, uri }
    }

    /// For a tool whose answer this card shows.
    pub fn shows(&self) -> MetaObject {
        // The second key is the older form of the first.
        meta(json!({ "ui": { "resourceUri": self.uri }, "ui/resourceUri": self.uri }))
    }
}

pub static FILES: LazyLock<Card> = LazyLock::new(|| Card::new("file", "Folders and files", include_str!("files.html")));
pub static MESSAGES: LazyLock<Card> =
    LazyLock::new(|| Card::new("messages", "Contacts and messages", include_str!("messages.html")));
pub static TOOLS: LazyLock<Card> =
    LazyLock::new(|| Card::new("tools", "Tools on a contact's computer", include_str!("tools.html")));
pub static STATUS: LazyLock<Card> =
    LazyLock::new(|| Card::new("status", "Where it stands", include_str!("status.html")));
pub static PROFILE: LazyLock<Card> =
    LazyLock::new(|| Card::new("profile", "Your profile", include_str!("profile.html")));

fn all() -> [&'static Card; 5] {
    [&FILES, &MESSAGES, &TOOLS, &STATUS, &PROFILE]
}

fn meta(v: Value) -> MetaObject {
    let Value::Object(o) = v else { unreachable!("always an object") };
    MetaObject(o)
}

/// For a tool that only a card calls: the app hides it from the model.
pub fn card_only() -> MetaObject {
    meta(json!({ "ui": { "visibility": ["app"] } }))
}

pub fn extension() -> ExtensionCapabilities {
    let mut e = ExtensionCapabilities::new();
    e.insert(EXTENSION.into(), serde_json::Map::from_iter([("mimeTypes".into(), json!([MIME]))]));
    e
}

pub fn list() -> Vec<Resource> {
    all().map(|c| Resource::new(&c.uri, c.name).with_title(c.title).with_mime_type(MIME)).into()
}

/// The page with this address. An address of an older version gets today's page: the tools it
/// calls are today's too.
pub fn read(uri: &str) -> Option<ResourceContents> {
    let name = uri.strip_prefix("ui://klopf/")?.split('/').next()?;
    let card = all().into_iter().find(|c| c.name == name)?;
    Some(
        ResourceContents::text(&card.page, uri)
            .with_mime_type(MIME)
            .with_meta(meta(json!({ "ui": { "prefersBorder": false, "csp": { "resourceDomains": [TYPEFACE] } } }))),
    )
}
