//! The pages of the portal "Ask Klopf" leads to where it has no card of its own (CHAT-SPEC,
//! section 12): a closed list. A sentence names one by its words
//! ([`super::words::Read::page`]), or an AI program names one by its key. Klopf shows what the page holds and the way to it; it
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
    /// Apps from outside: the way in, their keys, and disconnecting one.
    Apps,
}

impl Goto {
    pub const ALL: [Goto; 9] = [
        Goto::Computer,
        Goto::Link,
        Goto::Contact,
        Goto::Share,
        Goto::Note,
        Goto::Agents,
        Goto::Records,
        Goto::Activity,
        Goto::Apps,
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
            Goto::Apps => "page_apps",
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::chat::words;

    #[test]
    fn words_name_a_page_that_exists_or_none() {
        let names: Vec<Vec<String>> = ["Ben", "Carla", "Jonas"].iter().map(|n| words::tokens(n)).collect();
        let at = |typed: &str, _named: bool| words::read_with(typed, &names).page;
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
            ("Disconnect the Claude app", false, Some(Goto::Apps)),
            ("Trenne die App", false, Some(Goto::Apps)),
            ("new key for the Claude app", false, Some(Goto::Apps)),
            ("Wie richte ich NetBird ein?", false, Some(Goto::Apps)),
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
