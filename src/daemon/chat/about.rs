//! A private question beside a contact's conversation (CHAT-SPEC, C7): the contact is what
//! the question is about, never who gets it.
//!
//! The rules are those of "Ask Klopf", with one thing fixed: whom a card is about. It is
//! the contact of the conversation, named in the words or not. Another contact named in
//! the words changes nothing: Klopf says so and names the way to their conversation, and
//! the question does not go along. Nothing is made here and no program reads here: a tool
//! and an agent of one's own are made in "Ask Klopf", one at a time, and the card leads
//! there.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, Weak},
};

use super::{Intent, Known, Reason, Said, Seen, Step, Talk, memory, plain, route, stands_in, words};
use crate::daemon::Shared;

/// The step for what the person said beside the conversation with `about` (a device ID).
///
/// Whatever the words say, the result is something to look at. A button here is about this
/// contact whatever it names, and a button of a folder of someone else shows this
/// contact's folders.
pub fn route_about(said: &Said, last: Option<&Step>, seen: Option<&Seen>, contacts: &[Known], about: &str) -> Step {
    let Some(this) = contacts.iter().find(|c| c.id == about) else {
        return Step::NotUnderstood(Reason::Unknown);
    };
    let here = || Some(about.to_owned());
    match said {
        Said::Button(intent @ (Intent::Agent | Intent::Unread | Intent::MyAgents | Intent::Apps), _) => {
            return Step::Show(*intent, None);
        }
        Said::Button(intent, _) => return Step::Show(*intent, here()),
        Said::Open(place) | Said::Back(place) | Said::Pick(place, _) | Said::Get(place, _) if place.who != about => {
            return Step::Show(Intent::Files, here());
        }
        Said::Understand(_) | Said::Make(_) | Said::Agent(_) => return Step::NotUnderstood(Reason::Unknown),
        // "Do it" of a card about someone else that an old page still shows: nothing is
        // done, and the card of this contact is shown.
        Said::Run { .. } => return Step::Show(Intent::Use, here()),
        Said::MarkRead(_) => return Step::Show(Intent::Unread, None),
        Said::AppFor { .. } => return Step::Show(Intent::Apps, None),
        Said::Words(typed) => {
            // Someone else named: this before anything the words may mean, also "send it to
            // Anna" and "not to Anna". Another contact of the same name is not someone else
            // while this one is named too.
            let tokens = words::tokens(typed);
            let named: Vec<&Known> = contacts.iter().filter(|c| stands_in(&plain(&c.name), &tokens)).collect();
            let this_too = named.iter().any(|c| c.id == about);
            let others: Vec<String> = named
                .iter()
                .filter(|c| c.id != about && !(this_too && c.name.to_lowercase() == this.name.to_lowercase()))
                .map(|c| c.id.clone())
                .collect();
            if !others.is_empty() {
                return Step::Elsewhere(others);
            }
        }
        _ => {}
    }
    // The rules of "Ask Klopf", as if this contact were the only one.
    match route(said, last, seen, std::slice::from_ref(this)) {
        // "Which agents are there?" beside Ben's conversation means Ben's.
        Step::Show(Intent::MyAgents, _) if matches!(said, Said::Words(w) if !words::says_mine(&words::tokens(w))) => {
            Step::Show(Intent::TheirAgents, here())
        }
        Step::Show(intent @ (Intent::Agent | Intent::Unread | Intent::MyAgents | Intent::Apps), _) => {
            Step::Show(intent, None)
        }
        Step::Guide(page, _) => Step::Guide(page, here().filter(|_| page.of_a_contact())),
        Step::Show(intent, _) => Step::Show(intent, here()),
        Step::Several(wishes, _) => Step::Several(wishes, here()),
        step => step,
    }
}

/// The private questions beside the contacts' conversations: one conversation for each
/// contact, by their device ID. Kept as "Ask Klopf" is, the words as long as Klopf runs and
/// the cards for some days ([`memory`]), and nowhere else: not with the messages, not in a
/// record, not in an export.
#[derive(Default)]
pub struct Asides {
    talks: Mutex<HashMap<String, Arc<Talk>>>,
    shared: OnceLock<Weak<Shared>>,
}

impl Asides {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Talk>>> {
        self.talks.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Where the cards are kept from now on.
    pub(super) fn settle(&self, shared: Weak<Shared>) {
        let _ = self.shared.set(shared);
    }

    /// Every conversation, with the contact's device ID.
    pub(super) fn all(&self) -> Vec<(String, Arc<Talk>)> {
        self.lock().iter().map(|(id, talk)| (id.clone(), talk.clone())).collect()
    }

    /// The questions beside this contact's conversation; begun where there were none.
    pub fn of(&self, contact: &str) -> Arc<Talk> {
        self.lock()
            .entry(contact.to_owned())
            .or_insert_with(|| {
                let talk = Arc::new(Talk::default());
                if let Some(shared) = self.shared.get().and_then(Weak::upgrade) {
                    memory::settle_beside(&shared, &talk, contact);
                }
                talk
            })
            .clone()
    }

    /// The questions beside this contact's conversation, where there are any.
    pub fn held(&self, contact: &str) -> Option<Arc<Talk>> {
        self.lock().get(contact).cloned()
    }

    /// Forgets the questions beside this contact's conversation. Nothing else changes.
    pub fn forget(&self, contact: &str) {
        let gone = self.lock().remove(contact);
        if let Some(talk) = gone {
            talk.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon::chat::{Place, Which};

    fn known(id: &str, name: &str, device: &str) -> Known {
        Known { id: id.into(), name: name.into(), device: device.into() }
    }

    fn people() -> Vec<Known> {
        vec![known("b1", "Ben", "Office Mac"), known("a1", "Anna", "Laptop"), known("b2", "Ben", "Laptop")]
    }

    fn ask(words: &str) -> Step {
        route_about(&Said::words(words).expect("words"), None, None, &people(), "b1")
    }

    fn ben() -> Option<String> {
        Some("b1".into())
    }

    #[test]
    fn a_question_is_about_the_contact_of_the_conversation() {
        // Named or not, and also where another contact has the same name.
        for words in ["Was darf Ben?", "Was darf er hier?", "What may they do here?", "Was darf Ben hier?"] {
            assert!(
                matches!(ask(words), Step::Show(Intent::Access | Intent::AccessHere, who) if who == ben()),
                "{words}: {:?}",
                ask(words)
            );
        }
        assert_eq!(ask("Welche Dateien gibt es?"), Step::Show(Intent::Files, ben()));
        assert_eq!(ask("Zeig mir meine Kontakte"), Step::Show(Intent::Contacts, ben()));
        assert_eq!(ask("Was wartet?"), Step::Show(Intent::Pending, ben()));
        assert_eq!(ask("Mach ein Tool"), Step::Show(Intent::Tool, ben()));
        // An agent of one's own is about nobody.
        assert_eq!(ask("Erstelle mir einen Agenten"), Step::Show(Intent::Agent, None));
    }

    #[test]
    fn another_contact_named_is_never_a_silent_change() {
        for words in [
            "Frag Anna",
            "Was darf Anna?",
            "Schick es Anna",
            "Nicht an Anna",
            "Zeig Anna Bens Dateien",
            "Annas Dateien",
        ] {
            assert_eq!(ask(words), Step::Elsewhere(vec!["a1".into()]), "{words}");
        }
        // The other Ben is someone else only where this one is not the Ben of the place.
        let from_anna = route_about(&Said::words("Was darf Ben?").expect("words"), None, None, &people(), "a1");
        assert_eq!(from_anna, Step::Elsewhere(vec!["b1".into(), "b2".into()]));
    }

    #[test]
    fn words_that_would_decide_or_send_show_nothing_else() {
        for words in ["Schick es ihr", "Ja", "Approve", "Lösch das", "Mach das für Ben genauso", "Senden"] {
            assert!(matches!(ask(words), Step::NotUnderstood(_)), "{words}: {:?}", ask(words));
        }
    }

    #[test]
    fn a_button_is_about_this_contact_whatever_it_names() {
        let press = |said: Said| route_about(&said, None, None, &people(), "b1");
        assert_eq!(press(Said::Button(Intent::Files, Some("a1".into()))), Step::Show(Intent::Files, ben()));
        assert_eq!(press(Said::Button(Intent::Access, None)), Step::Show(Intent::Access, ben()));
        assert_eq!(press(Said::Button(Intent::Agent, Some("a1".into()))), Step::Show(Intent::Agent, None));
        let annas = Place { who: "a1".into(), grant: "g".into(), dir: String::new() };
        assert_eq!(press(Said::Open(annas.clone())), Step::Show(Intent::Files, ben()));
        assert_eq!(press(Said::Get(annas, "plan.pdf".into())), Step::Show(Intent::Files, ben()));
        let bens = Place { who: "b1".into(), grant: "g".into(), dir: String::new() };
        assert_eq!(press(Said::Open(bens.clone())), Step::Folder(bens));
    }

    #[test]
    fn a_name_nobody_has_is_said_and_offers_only_this_contact() {
        match ask("Was darf Carla?") {
            Step::Choose(_, Which::Nobody(typed) | Which::Similar(typed), ids) => {
                assert_eq!(typed, "Carla");
                assert_eq!(ids, vec!["b1".to_owned()]);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn each_contact_has_questions_of_their_own() {
        let asides = Asides::default();
        assert!(asides.held("b1").is_none());
        asides.of("b1").say_about(Said::words("Was darf Ben?").expect("words"), &people(), "b1");
        asides.of("a1").say_about(Said::words("Welche Dateien?").expect("words"), &people(), "a1");
        assert_eq!(asides.of("b1").turns().len(), 1);
        assert_eq!(asides.of("a1").turns().len(), 1);
        asides.forget("b1");
        assert!(asides.held("b1").is_none());
        assert_eq!(asides.held("a1").expect("kept").turns().len(), 1);
    }
}
