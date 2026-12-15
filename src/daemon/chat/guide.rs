//! The pages of the portal "Ask Klopf" leads to where it has no card of its own (CHAT-SPEC,
//! section 12): a closed list. A sentence names one by its words ([`page`]), or an AI
//! program names one by its key. Klopf shows what the page holds and the way to it; it
//! opens nothing and does nothing that is done there.

/// A page that exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goto {
    /// "This computer": the own address, invites, who may ask to link, notices, programs.
    Computer,
    /// The guide that links with someone new.
    Link,
    /// What a contact may do: permissions, lock, end the link; and their name and block.
    Contact,
    /// Sharing a folder with a contact.
    Share,
    /// The conversation with a contact, where a note is written.
    Note,
    /// The agents on this computer.
    Agents,
    /// What contacts ran here, and what is approved for them.
    Records,
    /// Every message and file of the agents.
    Activity,
}

impl Goto {
    pub const ALL: [Goto; 8] = [
        Goto::Computer,
        Goto::Link,
        Goto::Contact,
        Goto::Share,
        Goto::Note,
        Goto::Agents,
        Goto::Records,
        Goto::Activity,
    ];

    /// The name a program gives back ([`super::understand`]).
    pub fn key(self) -> &'static str {
        match self {
            Goto::Computer => "page_computer",
            Goto::Link => "page_link",
            Goto::Contact => "page_contact",
            Goto::Share => "page_share",
            Goto::Note => "page_note",
            Goto::Agents => "page_agents",
            Goto::Records => "page_records",
            Goto::Activity => "page_activity",
        }
    }

    pub fn of(key: &str) -> Option<Goto> {
        Goto::ALL.into_iter().find(|g| g.key() == key)
    }

    /// Whether the page is one contact's.
    pub fn of_a_contact(self) -> bool {
        matches!(self, Goto::Contact | Goto::Share | Goto::Note)
    }
}

const NOTE: &[&str] = &["note", "notes", "notiz", "notizen"];
const MESSAGE: &[&str] = &["message", "messages", "nachricht", "nachrichten"];
const WRITES: &[&str] =
    &["write", "schreib", "schreibe", "schreiben", "send", "sende", "senden", "schick", "schicke", "schicken"];
const LINK: &[&str] = &[
    "invite",
    "invites",
    "invitation",
    "invitations",
    "einladung",
    "einladungen",
    "einladen",
    "koppeln",
    "verknüpfen",
];
const AGENT: &[&str] = &["agent", "agenten", "agents"];
const SHARE: &[&str] = &["share", "sharing", "teile", "teilen", "freigeben", "freigabe"];
const FOLDER: &[&str] =
    &["folder", "folders", "ordner", "file", "files", "datei", "dateien", "documents", "dokumente", "freigabe"];
const STOPS: &[&str] = &["stop", "stopp", "stoppe", "stoppen", "beende", "beenden", "end", "unshare"];
/// What is done on a contact's own page, whoever is named.
const CONTACT: &[&str] = &[
    "block",
    "blockier",
    "blockiere",
    "blockieren",
    "unblock",
    "lock",
    "unlock",
    "sperre",
    "sperren",
    "entsperren",
    "nickname",
    "spitzname",
    "spitznamen",
    "rename",
    "umbenennen",
    "verify",
    "pin",
    "unlink",
    "revoke",
    "widerrufe",
    "widerrufen",
    "entzieh",
    "entziehe",
    "entziehen",
];
/// The same, but only beside a contact's name: "delete Ben", not "delete that".
const REMOVES: &[&str] = &["remove", "entferne", "entfernen", "delete", "lösch", "lösche", "löschen", "weg"];
const RECORDS: &[&str] =
    &["record", "records", "protokoll", "protokolle", "aufzeichnung", "aufzeichnungen", "audit", "toolbox"];
const ACTIVITY: &[&str] = &["activity", "activities", "aktivität", "aktivitäten", "verlauf", "history"];
const COMPUTER: &[&str] = &[
    "settings",
    "setting",
    "einstellung",
    "einstellungen",
    "address",
    "adresse",
    "notices",
    "notification",
    "notifications",
    "benachrichtigung",
    "benachrichtigungen",
];

/// The page the words are about, if they name one. `tokens` are [`super::words::Read`]'s;
/// `named` says whether a contact's name stands in them. Asked only where the words are no
/// wish Klopf has a card for.
pub fn page(tokens: &[String], named: bool) -> Option<Goto> {
    let has = |list: &[&str]| tokens.iter().any(|t| list.contains(&t.as_str()));
    if has(NOTE) || (has(MESSAGE) && has(WRITES)) {
        Some(Goto::Note)
    } else if has(LINK) {
        Some(Goto::Link)
    } else if has(AGENT) {
        Some(Goto::Agents)
    } else if has(SHARE) && (named || has(FOLDER)) {
        Some(if has(STOPS) { Goto::Contact } else { Goto::Share })
    } else if tokens.iter().any(|t| t == "gib") && tokens.iter().any(|t| t == "frei") && (named || has(FOLDER)) {
        Some(Goto::Share)
    } else if has(CONTACT) || (named && has(REMOVES)) {
        Some(Goto::Contact)
    } else if has(RECORDS) {
        Some(Goto::Records)
    } else if has(ACTIVITY) || has(MESSAGE) {
        Some(Goto::Activity)
    } else if has(COMPUTER) {
        Some(Goto::Computer)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::chat::words;

    #[test]
    fn words_name_a_page_that_exists_or_none() {
        let at = |typed: &str, named: bool| page(&words::read(typed).tokens, named);
        for (typed, named, want) in [
            ("where are the settings?", false, Some(Goto::Computer)),
            ("was ist meine Adresse", false, Some(Goto::Computer)),
            ("create an invite", false, Some(Goto::Link)),
            ("block Ben", true, Some(Goto::Contact)),
            ("Lösch Carla aus meiner Liste", true, Some(Goto::Contact)),
            ("Entzieh Jonas bitte alle Rechte", true, Some(Goto::Contact)),
            ("Share my documents with Ben", true, Some(Goto::Share)),
            ("gib den Ordner für Ben frei", true, Some(Goto::Share)),
            ("stop sharing the folder with Ben", true, Some(Goto::Contact)),
            ("write a message to Ben", true, Some(Goto::Note)),
            ("stopp den Agenten", false, Some(Goto::Agents)),
            ("zeig das Protokoll", false, Some(Goto::Records)),
            ("show me the activity", false, Some(Goto::Activity)),
            // Nothing to lead to: what "that" is stands nowhere.
            ("delete that", false, None),
            ("send it to Ben", true, None),
            ("yes", false, None),
            ("wie wird das Wetter morgen", false, None),
        ] {
            assert_eq!(at(typed, named), want, "{typed}");
        }
        for g in Goto::ALL {
            assert_eq!(Goto::of(g.key()), Some(g));
        }
    }
}
