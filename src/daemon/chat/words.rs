//! Reading typed words (CHAT-SPEC, C2; CHAT-IMPROVE-SPEC, I2): a closed set of local rules
//! for German and English. No AI program runs, and nothing leaves this computer.
//!
//! The rules work on groups of words ([`super::lexicon`]) and on who does what: who gives
//! and who gets, who may and on whose computer. "The shares I gave Dmitri" and "Dmitri's
//! shares" have the same words in them and are two questions. They do not guess: words that
//! would decide something ("yes", "send it", "approve"), a "not", quoted words and more than
//! one wish all end in a question back. What comes out is at most what the person wants to
//! *see*; no reading sends, approves, fetches or changes anything.

use super::{
    Goto, Intent,
    lexicon::{self, C},
};

/// Why Klopf does nothing with the words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// No rule fits.
    Unknown,
    /// Words that would decide, send or delete: those are buttons, never words.
    Decides,
    /// A "not" or "never": Klopf does not guess what is not wanted.
    Negated,
    /// Quoted words: Klopf does not guess what belongs to the question.
    Quoted,
}

/// Which way permissions are meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// What a contact may do on this computer.
    Here,
    /// What the person may do on a contact's computer.
    There,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reading {
    /// What the person wants to see. More than one: Klopf asks which.
    Topics(Vec<Intent>),
    /// "Help", "What can you do?".
    Help,
    Blocked(Reason),
    /// No wish in the words. They may still answer a question Klopf asked: a name, or a way.
    Nothing,
}

/// The words as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Read {
    pub reading: Reading,
    /// Every word, lower case, without marks around it and without apostrophes. What a "not"
    /// takes away is left out: "not Ben, Anna" names Anna.
    pub tokens: Vec<String>,
    /// The words a "not" took away.
    pub without: Vec<String>,
    /// Words that may name someone, as typed: what follows "von", "for" and the like, what
    /// follows "has" or "darf" with a capital, and words nobody knows in a short sentence.
    pub hint: Vec<String>,
    /// "here" or "there", when the words say one of them and not the other.
    pub way: Option<Way>,
    /// The page where what the words ask for is done, where Klopf has no card for it or
    /// takes no order.
    pub page: Option<Goto>,
    /// The words speak of someone without a name: "he", "her", "over there".
    pub refers: bool,
    /// The words add to a question before them: "and Carla?", "what about Ben?".
    pub adds: bool,
    /// The words ask or want to be shown something; "only the newest ones" does not.
    pub asks: bool,
    /// "I want …", "I need …".
    pub wants: bool,
}

const QUOTES: [char; 9] = ['"', '„', '“', '”', '«', '»', '‹', '›', '‚'];

/// A word without the marks around it, and without apostrophes: "Ben's," gives "Bens".
fn bare(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric()).chars().filter(|c| !matches!(c, '\'' | '’' | '`' | '´')).collect()
}

/// Every word of a text, lower case and without marks.
pub fn tokens(text: &str) -> Vec<String> {
    text.split_whitespace().map(|w| bare(w).to_lowercase()).filter(|w| !w.is_empty()).collect()
}

/// "I", "my": the words are about the person.
pub fn says_mine(tokens: &[String]) -> bool {
    tokens.iter().any(|t| lexicon::classes(t).iter().any(|c| matches!(c, C::I | C::Mine)))
}

/// One word of the sentence, as the rules see it.
#[derive(Debug, Clone)]
struct Word {
    /// Lower case, as typed.
    typed: String,
    /// The word Klopf knows it as; what was typed where it knows none.
    is: String,
    groups: &'static [C],
    /// It names someone.
    person: bool,
    /// "Ben's", "Bens".
    owns: bool,
    /// The last word before a comma, a full stop or a dash.
    ends: bool,
    /// The words typed that it stands for: from, to.
    at: (usize, usize),
}

impl Word {
    fn of(typed: &str) -> Word {
        let is = lexicon::known_as(typed);
        Word {
            typed: typed.to_owned(),
            is: is.unwrap_or(typed).to_owned(),
            groups: is.map(lexicon::classes).unwrap_or_default(),
            person: false,
            owns: false,
            ends: false,
            at: (0, 0),
        }
    }

    fn a(&self, group: C) -> bool {
        !self.person && self.groups.contains(&group)
    }

    fn any(&self, groups: &[C]) -> bool {
        groups.iter().any(|g| self.a(*g))
    }

    fn one_of(&self, words: &[&str]) -> bool {
        !self.person && words.contains(&self.is.as_str())
    }
}

/// How the sentence is wrapped: "Can you show me …", "I want to …", "How do I …". The
/// wrapping itself asks for nothing and is taken off.
#[derive(Debug, Clone, Copy, Default)]
struct Frame {
    show: bool,
    want: bool,
    polite: bool,
    how: bool,
    adds: bool,
}

const GREETS: &[&str] = &[
    "hallo",
    "hi",
    "hey",
    "moin",
    "servus",
    "hello",
    "tach",
    "morgen",
    "good",
    "guten",
    "morning",
    "abend",
    "tag",
    "evening",
    "afternoon",
    "gude",
    "grüezi",
    "yo",
];
/// Asks to be shown something: "show", "tell me".
const TELLS: &[&str] =
    &["zeig", "zeige", "show", "sag", "sage", "tell", "nenn", "nenne", "liste", "list", "display", "öffne"];

/// What may stand before the sentence and says nothing.
const LEADS: &[&str] = &[
    "hallo",
    "hi",
    "hey",
    "moin",
    "servus",
    "hello",
    "klopf",
    "bitte",
    "please",
    "also",
    "so",
    "und",
    "and",
    "ok",
    "okay",
    "ja",
    "mal",
    "danke",
    "thanks",
    "nun",
    "jetzt",
    "now",
    "then",
    "dann",
    "aber",
    "but",
    "well",
    "äh",
    "ähm",
    "doch",
    "eigentlich",
    "actually",
    "oh",
    "ach",
    "um",
    "sorry",
    "quick",
    "kurz",
    "kurze",
    "frage",
    "question",
    "just",
    "eben",
    "oder",
    "or",
    "yes",
    "no",
    "nein",
    "nö",
    "nee",
    "instead",
    "stattdessen",
    "lieber",
    "rather",
    "let's",
    "lets",
    "sondern",
];
/// Words inside a wrapping that say nothing either.
const SOFT: &[&str] = &[
    "mal",
    "bitte",
    "please",
    "gern",
    "gerne",
    "just",
    "kurz",
    "doch",
    "eben",
    "einfach",
    "schnell",
    "quickly",
    "mir",
    "me",
    "uns",
    "us",
    "to",
    "also",
    "auch",
    "jetzt",
    "now",
    "eigentlich",
    "nochmal",
    "again",
    "noch",
    "maybe",
    "vielleicht",
];
const SEES: &[&str] = &[
    "see",
    "know",
    "check",
    "look",
    "sehen",
    "wissen",
    "schauen",
    "nachsehen",
    "nachschauen",
    "gucken",
    "view",
    "find",
    "have",
    "haben",
    "erfahren",
    "zeigen",
    "show",
    "sagen",
    "tell",
    "list",
    "auflisten",
    "anzeigen",
    "ansehen",
    "give",
    "geben",
    "nennen",
    "anschauen",
];

impl Frame {
    /// Takes the wrapping off the front, and says what it was.
    fn take_off(words: &mut Vec<Word>) -> Frame {
        let mut f = Frame::default();
        let soft = |words: &[Word], from: usize| {
            from + words[from.min(words.len())..].iter().take_while(|w| w.one_of(SOFT)).count()
        };
        let sees = |words: &[Word], from: usize| {
            let at = soft(words, from);
            let gives = words.get(at).is_some_and(|w| w.one_of(&["give", "geben"]))
                && !words.get(at + 1).is_some_and(|w| w.a(C::Me));
            if !gives && words.get(at).is_some_and(|w| w.one_of(SEES)) { soft(words, at + 1) } else { at }
        };
        loop {
            let is = |at: usize, list: &[&str]| words.get(at).is_some_and(|w| w.one_of(list));
            let i = |at: usize| words.get(at).is_some_and(|w| w.a(C::I));
            let cut = if words.len() > 2 && is(0, &["never"]) && is(1, &["mind"]) {
                2
            } else if words.len() > 2
                && is(0, &["same", "dasselbe", "genauso", "ebenso"])
                && words[1..].iter().any(|w| w.person)
            {
                // "Same for Ben's laptop" goes on from the card before.
                f.adds = true;
                1
            } else if words.len() > 1 && is(0, LEADS) {
                f.adds |= is(0, &["und", "and", "no", "nein", "nee"]);
                1
            } else if i(0)
                && words.len() > 3
                && is(1, &["just", "only", "nur", "einfach"])
                && is(2, &["want", "need", "will", "möchte"])
            {
                // "I just want to …": without the "just".
                words.remove(1);
                continue;
            } else if i(0)
                && is(
                    1,
                    &[
                        "möchte",
                        "mag",
                        "will",
                        "wollte",
                        "würde",
                        "want",
                        "wanna",
                        "need",
                        "would",
                        "hätte",
                        "brauche",
                        "brauch",
                        "bräuchte",
                        "benötige",
                        "like",
                        "love",
                        "gotta",
                    ],
                )
            {
                f.want = true;
                let at = soft(words, 2);
                let at = soft(words, if is(at, &["like", "love"]) { at + 1 } else { at });
                // "I want to know …" asks; "I want to have …" wants.
                if is(at, SEES) && !is(at, &["have", "haben", "give", "geben"]) {
                    f.want = false;
                    f.show = true;
                }
                sees(words, at)
            } else if i(0) && is(1, &["meinte", "meant", "mean", "meine"]) && words.len() > 2 {
                f.adds = true;
                2
            } else if i(0)
                && (is(1, &["wonder", "frage", "weiß", "weiss", "wüsste"]) || (is(1, &["dont"]) && is(2, &["know"])))
            {
                2 + words[2..].iter().take_while(|w| w.one_of(&["know", "mich", "nicht", "gern", "if", "ob"])).count()
            } else if is(0, &["kannst", "könntest", "würdest", "can", "could", "would", "will", "magst", "möchtest"])
                && is(1, &["du", "you"])
            {
                f.polite = true;
                f.show |= words[2..].iter().any(|w| w.a(C::Show));
                sees(words, 2)
            } else if (is(0, &["can", "could", "may", "kann", "könnte", "darf"]) && i(1) && words.len() > 3)
                && words
                    .get(soft(words, 2))
                    .is_some_and(|w| w.one_of(&["see", "sehen", "have", "check", "know", "wissen"]))
                && !words.iter().any(|w| w.any(&[C::Which, C::File]) && !w.one_of(&["there", "gibt"]))
            {
                f.show = true;
                sees(words, 2)
            } else if (is(0, TELLS)
                && !words.get(1).is_some_and(|w| w.person && !w.owns && is(0, &["tell", "sag", "sage"])))
                || is(0, &["gimme"])
                || (is(0, &["gib", "give"]) && is(1, &["mir", "me", "uns", "us"]))
            {
                f.show = true;
                soft(words, 1)
            } else if is(0, &["let", "lass"]) && is(1, &["me", "mich", "us", "uns"]) {
                let at = soft(words, 2);
                f.show = is(at, SEES) && !is(at, &["have", "haben", "give", "geben"]);
                f.want = !f.show;
                sees(words, 2)
            } else if (is(0, &["weißt", "weisst"]) && is(1, &["du"]))
                || (is(0, &["do"]) && is(1, &["you"]) && is(2, &["know"]))
            {
                if is(0, &["do"]) { 3 } else { 2 }
            } else if is(0, &["what", "how"]) && is(1, &["about"]) {
                f.adds = true;
                f.want |= is(2, &["we"]);
                if is(2, &["we"]) { 3 } else { 2 }
            } else if is(0, &["was"]) && is(1, &["ist"]) && is(2, &["mit"]) {
                f.adds = true;
                3
            } else if is(0, &["wie"]) && is(1, &["sieht"]) && words.iter().take(5).any(|w| w.one_of(&["mit", "bei"])) {
                f.adds = true;
                words.iter().position(|w| w.one_of(&["mit", "bei"])).unwrap_or(1)
            } else if !f.how
                && is(0, &["wie", "how"])
                && words.iter().take(4).any(|w| w.a(C::I) || w.one_of(&["man", "to"]))
                && !is(1, &["viel", "viele", "weit", "many", "much", "far"])
            {
                f.how = true;
                let at = words.iter().position(|w| w.a(C::I) || w.one_of(&["man", "to"])).unwrap_or(0);
                // "Wie lade ich jemanden ein": the verb stays.
                let verb = (1..at)
                    .find(|k| !words[*k].any(&[C::Can]) && !words[*k].one_of(&["do", "would", "muss", "should"]));
                if let Some(k) = verb {
                    let verb = words[k].clone();
                    words[at] = verb;
                    at
                } else {
                    at + 1
                }
            } else {
                0
            };
            if cut == 0 || cut > words.len() {
                return f;
            }
            if cut == words.len() {
                // Nothing but wrapping: the last word stays, so that "hallo" is still read.
                words.drain(..cut - 1);
                return f;
            }
            words.drain(..cut);
        }
    }
}

/// German verbs in two parts, as one word at the place of the first: "führ … aus".
const PARTED: &[(&[&str], &[&str], &str)] = &[
    (&["führ", "führe", "führst", "führt"], &["aus"], "ausführen"),
    (&["lade", "lad", "lädt", "ladet", "ladest"], &["runter", "herunter"], "herunterladen"),
    (&["lade", "lad", "lädt"], &["ein"], "einladen"),
    (&["richte", "richt", "richtet"], &["ein"], "einrichten"),
    (&["lege", "leg", "legt"], &["an"], "anlegen"),
    (&["gib", "gebe", "gibt", "geb"], &["frei"], "freigeben"),
    (&["hör", "höre", "hörst"], &["auf"], "stop"),
    (&["nimm", "nehme", "nimmt"], &["weg"], "wegnehmen"),
    (&["mach", "mache"], &["weg"], "wegmachen"),
    (&["schalte", "schalt"], &["ab", "aus", "an", "ein", "um"], "ausschalten"),
    (&["stell", "stelle"], &["ab", "aus"], "ausschalten"),
    (&["stell", "stelle"], &["ein", "um"], "einstellen"),
    (&["schalte", "schalt"], &["frei"], "freischalten"),
    (&["wirf", "stoß", "werf"], &["an"], "starten"),
    (&["wirf", "schmeiß"], &["raus"], "entfernen"),
    (&["ruf", "rufe"], &["auf"], "aufrufen"),
    (&["lehn", "lehne"], &["ab"], "ablehnen"),
    (&["greift", "greife", "greifen"], &["zu"], "zugreifen"),
    (&["füg", "füge"], &["hinzu", "dazu"], "hinzufügen"),
    (&["steht", "stehen", "liegt"], &["an", "aus"], "ansteht"),
    (&["schlag", "schlage"], &["vor"], "vorschlagen"),
    (&["benenne", "benenn"], &["um"], "umbenennen"),
    (&["kommt", "komme", "kommst", "kommen"], &["ran", "rein", "drauf", "dran"], "rankommen"),
    (&["stellt", "stelle", "stellst"], &["bereit"], "bereitstellt"),
    (&["stimme", "stimm"], &["zu"], "zustimmen"),
    (&["nimm", "nehme"], &["an"], "annehmen"),
    (&["kick", "spin", "fire", "start"], &["off", "up"], "start"),
];

/// The sentence as words, with who is named in it. `names` are the contacts' names, each as
/// [`tokens`].
fn words_of(typed: &str, names: &[Vec<String>]) -> (Vec<Word>, Vec<String>) {
    let raws: Vec<&str> = typed.split_whitespace().collect();
    let mut words: Vec<Word> = vec![];
    let mut hint: Vec<String> = vec![];
    let count = raws.iter().filter(|w| !bare(w).is_empty()).count();
    let mut at = 0;
    let mut from = 0;
    while at < raws.len() {
        place_at(&mut words, from, at);
        from = at;
        let raw = raws[at];
        if bare(raw).is_empty() && !is_dash(raw) {
            at += 1;
            continue;
        }
        if is_dash(raw) {
            if let Some(w) = words.last_mut() {
                w.ends = true;
            }
            at += 1;
            continue;
        }
        let ends = raw.ends_with([',', '.', ';', '?', '!', ':']);
        let lower = bare(raw).to_lowercase();
        // A contact's name, in one word or more, its last word also as "Bens".
        let found = names.iter().filter(|n| !n.is_empty() && at + n.len() <= raws.len()).find_map(|n| {
            let (last, before) = n.split_last().expect("not empty");
            let here = |k: usize| bare(raws[at + k]).to_lowercase();
            let close = here(before.len());
            let owns =
                close == format!("{last}s") || (close == *last && raws[at + before.len()].ends_with(['\'', '’']));
            (before.iter().enumerate().all(|(k, w)| here(k) == *w) && (owns || close == *last))
                .then_some((n.len(), owns))
        });
        if let Some((long, owns)) = found {
            let ends = raws[at + long - 1].ends_with([',', '.', ';', '?', '!', ':']);
            words.push(Word { person: true, owns, ends, ..Word::of("someone") });
            at += long;
            continue;
        }
        // "I'm" is "I am" and "I've" is "I have": without their apostrophe they would read
        // as other words.
        let apart: Option<(&str, &str)> = match lower.as_str() {
            _ if !raw.contains(['\'', '’']) => None,
            "im" => Some(("i", "am")),
            "ive" => Some(("i", "have")),
            "id" => Some(("i", "would")),
            "ill" => Some(("i", "will")),
            "whats" => Some(("what", "is")),
            "whos" => Some(("who", "is")),
            "wheres" => Some(("where", "is")),
            _ => None,
        };
        if let Some((one, two)) = apart {
            words.extend([Word::of(one), Word { ends, ..Word::of(two) }]);
            at += 1;
            continue;
        }
        // "Docker-Werkzeug", "AI-tool": the parts count, the last one most.
        // "Somebody's computer", "everyone's files": a word Klopf knows, with somebody behind it.
        let whose = raw.to_lowercase();
        let whose = whose.trim_end_matches(|c: char| !c.is_alphanumeric());
        let lower = match whose.strip_suffix("'s").or_else(|| whose.strip_suffix("’s")).map(bare) {
            Some(one) if lexicon::classes(&one).iter().any(|c| matches!(c, C::Others | C::Contact | C::Filler)) => one,
            _ => lower,
        };
        let parts: Vec<&str> = lower.split('-').filter(|p| !p.is_empty()).collect();
        if raws.len() > 1 && parts.len() > 1 && parts.iter().any(|p| !lexicon::classes(p).is_empty()) {
            words.extend(parts.iter().map(|p| Word::of(p)));
        } else {
            // "No new tool, please": a "no" that belongs to what follows.
            let none = lower == "no"
                && !ends
                && raws.get(at + 1).is_some_and(|n| {
                    Word::of(&bare(n).to_lowercase()).any(&[C::New, C::Tool, C::Agent, C::File, C::Task, C::Right])
                });
            let mut word = Word::of(if none { "none" } else { &lower });
            // Who is named and is no contact: by the place in the sentence.
            let before = words.last();
            let exact = !lexicon::classes(&lower).is_empty();
            let digits = lower.chars().all(|c| c.is_ascii_digit());
            let capital = raw.trim_start_matches(|c: char| !c.is_alphanumeric()).starts_with(char::is_uppercase);
            let own = raw.trim_end_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
            let apostrophe = own.ends_with("'s") || own.ends_with("’s");
            let thing_next = raws.get(at + 1).is_some_and(|n| {
                Word::of(&bare(n).to_lowercase()).any(&[
                    C::File,
                    C::ShareNoun,
                    C::Right,
                    C::Tool,
                    C::Agent,
                    C::Task,
                    C::Computer,
                    C::Side,
                    C::Program,
                ])
            });
            let after_place = before.is_some_and(|w| w.any(&[C::At, C::From, C::To]) || w.one_of(&["on", "of", "an"]));
            let after_verb = capital
                && !words.is_empty()
                && before.is_some_and(|w| {
                    w.one_of(&[
                        "darf",
                        "hat",
                        "kann",
                        "does",
                        "did",
                        "has",
                        "can",
                        "may",
                        "is",
                        "ist",
                        "lässt",
                        "let",
                        "teilt",
                        "sieht",
                        "mir",
                        "könnte",
                        "could",
                        "shows",
                        "block",
                        "blockiere",
                        "sperre",
                        "remove",
                        "lade",
                        "invite",
                        "kommt",
                        "give",
                        "allow",
                        "erlaube",
                        "lass",
                        "gib",
                        "gave",
                    ])
                });
            let before_verb = capital
                && !words.is_empty()
                && raws.get(at + 1).is_some_and(|n| {
                    matches!(
                        bare(n).to_lowercase().as_str(),
                        "shared"
                            | "shares"
                            | "mir"
                            | "me"
                            | "uns"
                            | "gave"
                            | "lets"
                            | "offers"
                            | "has"
                            | "had"
                            | "may"
                            | "can"
                    )
                });
            let after_verb = after_verb || before_verb;
            let owner = !exact && capital && thing_next && lower.ends_with('s') && lower.chars().count() >= 4;
            let mended = word.groups.is_empty();
            let compound = lexicon::is_compound(&lower);
            // "Berechtigungen nachschauen": a small German verb is nobody.
            let verb = !capital && lower.ends_with("en") && count > 1;
            // "An agent for invoices": a small letter in a long sentence is no name.
            let after_place = after_place && (capital || count <= 5 || !before.is_some_and(|w| w.a(C::To)));
            let names_someone = !exact
                && !digits
                && !compound
                && ((mended || capital) && (after_place || after_verb)
                    || (apostrophe && mended)
                    || (owner && mended)
                    || (mended && count <= 3 && !verb));
            if names_someone {
                let shown = bare(raw);
                hint.push(if apostrophe || owner { shown[..shown.len() - 1].to_owned() } else { shown });
                word.person = after_place || after_verb || apostrophe || owner;
                word.owns = apostrophe || owner;
            }
            words.push(word);
        }
        if let Some(w) = words.last_mut() {
            w.ends |= ends;
        }
        at += 1;
    }
    place_at(&mut words, from, raws.len());
    // Beside a contact's name, a strange word after "for" or "with" is what it is about.
    if words.iter().any(|w| w.person && w.typed == "someone") {
        words.iter_mut().filter(|w| w.typed != "someone").for_each(|w| w.person &= w.owns);
        hint.clear();
    }
    for (firsts, lasts, one) in PARTED {
        let Some(a) = words.iter().position(|w| !w.person && firsts.contains(&w.typed.as_str())) else { continue };
        let end = words[a..].iter().position(|w| w.ends).map_or(words.len(), |n| a + n + 1);
        let Some(b) = (a + 1..end).rev().find(|k| !words[*k].person && lasts.contains(&words[*k].typed.as_str()))
        else {
            continue;
        };
        // "Lege ein Tool für Anna an": the second part stands at the end of its clause, or,
        // in English, right behind.
        if b > a + 1
            && b + 1 < end
            && !words[b + 1].one_of(&["bitte", "please", "mal", "zu"])
            && !words[b + 1].a(C::And)
            && !words[b + 1].any(&[C::From, C::At, C::To])
        {
            continue;
        }
        let ends = words[b].ends;
        words.remove(b);
        words[b - 1].ends |= ends;
        words[a] = Word { ends: words[a].ends, at: words[a].at, ..Word::of(one) };
    }
    (words, hint)
}

/// Says of the words added last where they stand in what was typed.
fn place_at(words: &mut [Word], from: usize, to: usize) {
    words.iter_mut().filter(|w| w.at == (0, 0)).for_each(|w| w.at = (from, to));
}

fn is_dash(word: &str) -> bool {
    matches!(word, "-" | "–" | "—")
}

/// Who does what in a sentence, and where.
#[derive(Debug, Default)]
struct Roles {
    /// "I", as the one who does.
    i: bool,
    /// "me", "for me", "with me".
    me: bool,
    /// Someone else does: "does Ben", "darf Anna", "my contacts may".
    they: bool,
    /// Something is given or said to someone else: "to Anna", "Anna erlaubt", "mit Ben".
    to_them: bool,
    /// Something comes from someone else: "from Ben", "Bens …".
    from_them: bool,
    /// "from me", "von mir".
    from_me: bool,
    /// This computer, and what is on it.
    here: bool,
    /// Someone else's computer.
    there: bool,
    /// Someone is named, or meant: "he", "her".
    someone: bool,
}

const HELPS: &[&str] = &[
    "hat", "has", "did", "does", "darf", "dürfen", "dürfte", "may", "can", "kann", "könnte", "können", "could", "is",
    "ist", "will", "würde", "lässt", "lets", "teilt", "shares", "sieht", "sees", "gibt", "gave", "gab", "gives",
    "hatte", "had", "soll", "should", "haben",
];

fn roles(words: &[Word]) -> Roles {
    let mut r = Roles { i: words.iter().any(|w| w.a(C::I)), ..Default::default() };
    let shared = words.iter().any(|w| w.any(&[C::ShareVerb, C::ShareNoun]) || w.one_of(&["available", "verfügbar"]));
    let gives = shared || words.iter().any(|w| w.a(C::Give));
    for (k, w) in words.iter().enumerate() {
        let next = words.get(k + 1);
        // The word before it, past an article.
        let before =
            words[..k].iter().rev().find(|w| !w.one_of(&["the", "der", "die", "den", "dem", "das", "up", "over"]));
        let at = before.is_some_and(|b| b.a(C::At));
        let from = before.is_some_and(|b| b.a(C::From) || b.one_of(&["of"]));
        let to = before.is_some_and(|b| b.a(C::To));
        let on = before.is_some_and(|b| b.one_of(&["on", "auf", "in"]));
        if w.a(C::Me) {
            match () {
                _ if at => r.here = true,
                _ if from => r.from_me = true,
                _ => r.me = true,
            }
        }
        // "Shared with my computer", "für meinen Laptop freigegeben": it comes to me. Only
        // elsewhere is my computer where something happens.
        let my_computer = w.any(&[C::Mine, C::This]) && next.is_some_and(|n| n.any(&[C::Computer, C::Side]));
        // "… hat Anna meinem Laptop freigegeben", "given my computer", "auf meinen Laptop".
        let bare = !before.is_some_and(|b| b.any(&[C::At, C::From, C::To, C::On]));
        let gets = (w.one_of(&["meinem", "diesem", "unserem"]) && bare)
            || (w.one_of(&["meinen", "unseren"]) && before.is_some_and(|b| b.one_of(&["auf"])))
            || before.is_some_and(|b| b.one_of(&["given", "gave", "give"]));
        if my_computer && ((shared && to) || (gives && gets && !r.i)) {
            r.me = true;
        } else if w.a(C::Here) || my_computer {
            r.here = true;
        }
        // "auf meine Sachen", "in my folders": what is on this computer.
        if on && w.a(C::Mine) && !next.is_some_and(|n| n.any(&[C::Contact])) {
            r.here = true;
        }
        if w.a(C::There) || (w.typed == "there" && place(words, k)) {
            r.there = true;
            r.someone = true;
        }
        if w.a(C::Theirs) && (next.is_some_and(|n| n.any(&[C::Computer, C::Side])) || (at && next.is_none())) {
            r.there = true;
            r.someone = true;
        }
        if w.a(C::Theirs) && next.is_some_and(|n| n.any(&[C::File, C::Agent, C::Right, C::Tool, C::Task, C::ShareNoun]))
        {
            r.someone = true;
            r.from_them = true;
        }
        // "All agents", "other files": nobody.
        let of_things = w.one_of(&["alle", "all", "andere", "anderen", "other", "anderem"])
            && next.is_some_and(|n| {
                !n.person && !n.groups.is_empty() && !n.any(&[C::Contact, C::Others, C::May, C::Can, C::Have])
            });
        let group = w.a(C::Others) && !of_things
            || (w.a(C::Contact) && (before.is_some_and(|b| b.a(C::Mine)) || k == 0) && !w.one_of(&["kontaktliste"]));
        if w.person || w.a(C::TheyWho) || w.a(C::TheyWhom) || group {
            let whose = w.person && w.owns;
            r.someone = true;
            let computer = next.is_some_and(|n| n.any(&[C::Computer, C::Side]));
            if at || (whose && computer) || (on && whose) {
                r.there = true;
                r.from_them |= from;
            } else if from {
                // "der Rechner von Anna"
                let of = words[..k.saturating_sub(1)].last().is_some_and(|b| b.a(C::Computer));
                if of { r.there = true } else { r.from_them = true }
            } else if whose || (w.one_of(&["her"]) && next.is_some()) {
                r.from_them = true;
            } else if to || w.a(C::TheyWhom) && !w.one_of(&["her", "ihr"]) {
                r.to_them = true;
            } else {
                let helped =
                    words[..k].last().is_some_and(|b| b.one_of(HELPS)) || next.is_some_and(|n| n.one_of(HELPS));
                if !r.i || helped { r.they = true } else { r.to_them = true }
            }
        }
    }
    r
}

/// "there" as a place ("What may I do there?"), not as in "is there".
fn place(words: &[Word], k: usize) -> bool {
    !(k > 0 && words[k - 1].one_of(&["is", "are", "was", "were"]))
        && !words.get(k + 1).is_some_and(|w| w.one_of(&["is", "are", "a", "any", "anything"]))
}

pub fn read(words: &str) -> Read {
    read_with(words, &[])
}

/// Reads a sentence. `names`: the contacts' names, each as [`tokens`], so that the rules
/// know who is a person in it.
pub fn read_with(typed: &str, names: &[Vec<String>]) -> Read {
    let (mut words, hint) = words_of(typed, names);
    let nods = words.iter().any(|w| w.a(C::Nod)) && words.iter().all(|w| w.a(C::Nod) || w.one_of(SOFT));
    let greets = words.first().is_some_and(|w| w.one_of(GREETS))
        && words.iter().all(|w| w.one_of(GREETS) || w.one_of(&["zusammen", "there", "klopf"]));
    let still = still_open(&words);
    let said_no = !words.is_empty() && typed_says_no(&words);
    let (kept, dropped) = if still.is_some() { (words.clone(), vec![]) } else { wanted(&words) };
    let cut = !dropped.is_empty();
    let no_need = words.len() > 3 && words[0].one_of(&["no"]) && words[1].one_of(&["need"]);
    let no = no_need || (cut && kept.is_empty()) || (!cut && words.iter().any(|w| w.a(C::Not)));
    let kept_words = kept.clone();
    if cut && !no {
        words = kept;
    }
    let frame = Frame::take_off(&mut words);
    let r = roles(&words);
    let way = match (r.here, r.there) {
        (true, false) => Some(Way::Here),
        (false, true) => Some(Way::There),
        (false, false) if r.i || (r.me && words.iter().any(|w| w.any(&[C::May, C::Give]))) => Some(Way::There),
        _ => None,
    };
    // "There is no tool at Carla's yet, I want to make one": still at Carla's.
    let goes_on = dropped.iter().any(|w| w.one_of(&["yet", "noch"]));
    let refers = goes_on
        || !words.iter().any(|w| w.person)
            && words.iter().enumerate().any(|(k, w)| {
                w.any(&[C::TheyWho, C::There])
                    || w.one_of(&["ihm", "ihnen", "him", "them", "his", "their"])
                    || (w.one_of(&["ihr", "her"]) && k > 0)
                    || (w.a(C::Theirs)
                        && words.get(k + 1).is_some_and(|n| n.any(&[C::Computer, C::File, C::Agent, C::Right])))
                    || (w.typed == "there" && place(&words, k))
            });
    let asks = frame.show || frame.polite || frame.how || words.iter().take(3).any(|w| w.a(C::Ask));
    let (reading, page) = if typed.contains(QUOTES) {
        (Reading::Blocked(Reason::Quoted), None)
    } else if greets {
        (Reading::Help, None)
    } else if nods || said_no {
        order(None)
    } else if let Some(told) = still {
        told
    } else if no {
        negated(&words, frame)
    } else {
        parts(&words, frame)
    };
    // "I have no agent yet, set one up", "no new tool, the one that is there": the thing is
    // named only where it was refused.
    let thing = |w: &Word| w.any(&[C::Tool, C::Agent, C::Task, C::File]);
    let stands_for = words.iter().any(|w| {
        w.one_of(&["one", "eins", "einen", "eines", "das", "ones", "welche", "the"])
            || w.a(C::Mine)
            || (w.person && w.owns)
    });
    let (reading, page) = if cut && !no && stands_for && !words.iter().any(thing) && dropped.iter().any(thing) {
        let mut all: Vec<Word> = dropped.iter().filter(|w| thing(w)).cloned().collect();
        let used = words.iter().any(|w| w.any(&[C::Exists, C::Run]));
        if used && all.iter().any(|w| w.a(C::Tool)) {
            topic(Intent::Use)
        } else {
            all.splice(0..0, words.iter().cloned());
            parts(&all, frame)
        }
    } else {
        (reading, page)
    };
    // "A tool for Anna that is not there yet" is a new one.
    let missing = dropped.iter().any(|w| w.one_of(&["noch", "yet"]))
        && dropped.iter().any(|w| w.one_of(&["gibt", "exist", "exists", "there", "da"]));
    let exists = matches!(&reading, Reading::Topics(t) if t.contains(&Intent::Use));
    let (reading, page) =
        if missing && exists && words.iter().any(|w| w.a(C::Tool)) { topic(Intent::Tool) } else { (reading, page) };
    // What was not wanted is said, and what is wanted is nothing Klopf knows and nobody.
    let reading = match reading {
        Reading::Nothing if cut && page.is_none() && !no && !words.iter().any(|w| w.person) && hint.is_empty() => {
            Reading::Blocked(Reason::Negated)
        }
        reading => reading,
    };
    let too = words.len() <= 9 && words.last().is_some_and(|w| w.one_of(&["too", "auch", "well", "also"]));
    let (mut tokens, mut without) = (tokens_apart(typed), vec![]);
    if cut && !no {
        let raw: Vec<String> = typed.split_whitespace().map(|w| bare(w).to_lowercase()).collect();
        let of = |words: &[Word]| -> Vec<String> {
            words
                .iter()
                .flat_map(|w| raw.get(w.at.0..w.at.1).unwrap_or_default())
                .filter(|w| !w.is_empty())
                .cloned()
                .collect()
        };
        (tokens, without) = (of(&kept_words), of(&dropped));
    }
    Read { reading, tokens, without, hint, way, page, refers, adds: frame.adds || cut || too, asks, wants: frame.want }
}

/// As [`tokens`], with "I'm" as two words.
fn tokens_apart(text: &str) -> Vec<String> {
    let mut out = vec![];
    for raw in text.split_whitespace() {
        let word = bare(raw).to_lowercase();
        let rest = match word.as_str() {
            _ if !raw.contains(['\'', '’']) => None,
            "im" => Some("am"),
            "ive" => Some("have"),
            "id" => Some("would"),
            "ill" => Some("will"),
            _ => None,
        };
        match rest {
            Some(rest) => out.extend(["i".to_owned(), rest.to_owned()]),
            None if !word.is_empty() => out.push(word),
            None => {}
        }
    }
    out
}

/// "Say no to what Dmitri asks for", "I agree, let it through", "don't let Ben do that": an
/// answer to something that waits.
fn typed_says_no(words: &[Word]) -> bool {
    let says = |list: &[&str]| words.iter().any(|w| w.one_of(list));
    let starts = |list: &[&str]| words.iter().take(3).any(|w| w.one_of(list));
    (starts(&["say", "sag", "sage"]) && says(&["no", "yes", "nein", "ja"]))
        || (says(&["let", "lass"])
            && (says(&["through", "durch"]) || words.windows(2).any(|w| w[0].a(C::Let) && w[1].one_of(&["it"])))
            && !says(&["me", "mich"]))
        || (words.iter().take(3).any(|w| w.one_of(&["dont", "nicht", "not"]))
            && words.iter().take(4).any(|w| w.any(&[C::Let, C::Give, C::Decide]))
            && !words.iter().take(2).any(|w| w.any(&[C::Ask, C::I]))
            && !says(&["anymore", "mehr", "more", "longer"]))
}

/// What a new tool shall do, as typed, where the sentence that asks for one says it: "a tool
/// for Ben **that empties the temp folder**". It follows "that", "which" or "das" behind the
/// word for the tool, or a colon.
pub fn does_of(typed: &str) -> Option<String> {
    let raws: Vec<&str> = typed.split_whitespace().collect();
    let is_tool = |w: &&str| Word::of(&bare(w).to_lowercase()).any(&[C::Tool, C::Program]);
    let at = raws.iter().position(is_tool)?;
    let rest = &raws[at..];
    let colon = rest.iter().position(|w| w.ends_with(':')).map(|k| k + 1);
    let that = rest
        .iter()
        .skip(1)
        .position(|w| matches!(bare(w).to_lowercase().as_str(), "that" | "which" | "das" | "welches"));
    let from = colon.or(that.map(|k| k + 2))?;
    let does = rest.get(from..)?.join(" ");
    let does = does.trim().trim_end_matches(['.', '!', '?']).trim();
    (does.split_whitespace().count() >= 2).then(|| does.to_owned())
}

type Told = (Reading, Option<Goto>);

fn topic(intent: Intent) -> Told {
    (Reading::Topics(vec![intent]), None)
}

fn order(page: Option<Goto>) -> Told {
    (Reading::Blocked(Reason::Decides), page)
}

fn at_page(page: Goto) -> Told {
    (Reading::Nothing, Some(page))
}

/// The sentence without what is said not to be wanted, and what that is: "Not the files, the
/// tasks" is about tasks. A "not" that only belongs to a question ("or not?", "I don't know
/// what …") is none. Nothing is left where all of it is refused.
fn wanted(words: &[Word]) -> (Vec<Word>, Vec<Word>) {
    let nots = |w: &Word| w.a(C::Not);
    if !words.iter().any(nots) {
        return (words.to_vec(), vec![]);
    }
    // "…, is it?", "…, oder?" adds nothing.
    let tag = |c: &[Word]| {
        c.len() <= 2 && c.iter().all(|w| w.one_of(&["is", "it", "does", "did", "are", "they", "oder", "right", "wahr"]))
    };
    let cut: Vec<&[Word]> = clauses(words).into_iter().filter(|c| !tag(c)).collect();
    let (no, yes): (Vec<&[Word]>, Vec<&[Word]>) = cut.into_iter().partition(|c| c.iter().any(nots));
    let names = |c: &&[Word]| c.iter().any(|w| w.person);
    // "I do not want to see what Anna shares": the rest is what is not wanted.
    // "Ben needs a tool, there is none yet", "…, the ones that do not run": the "not" says
    // something about the rest and refuses nothing.
    let unwanted = no.iter().any(|c| {
        c.iter().any(|w| w.one_of(SEES) && !w.one_of(&["have", "haben", "give", "geben"]))
            && c.iter().any(|w| w.any(&[C::Want, C::I]))
            && !c.iter().any(|w| w.one_of(KNOWS))
    }) && !words.iter().any(|w| w.one_of(&["sondern", "but", "instead", "rather", "lieber"]))
        && !yes.iter().any(|c| c.iter().any(|w| w.any(&[C::I, C::Show])));
    let says_more =
        yes.iter().any(|c| names(c) || c.iter().any(|w| !w.a(C::Filler) && !w.groups.is_empty() && !w.a(C::Nod)));
    if unwanted || !says_more || no.iter().all(|c| c.iter().any(|w| w.one_of(KNOWS))) {
        return (vec![], vec![]);
    }
    let all = |c: Vec<&[Word]>| c.into_iter().flatten().cloned().collect();
    (all(yes), all(no))
}

/// "I don't know what …", "I can't find …" ask.
const KNOWS: &[&str] = &["weiß", "know", "finde", "find", "sicher", "sure", "remember", "erinnere", "weiss"];

fn t_of(reading: &Reading) -> &[Intent] {
    if let Reading::Topics(t) = reading { t } else { &[] }
}

/// "What haven't I read yet?", "noch nicht entschieden": what is still open, not what is
/// refused.
fn still_open(words: &[Word]) -> Option<Told> {
    if !words.iter().any(|w| w.a(C::Not)) {
        return None;
    }
    let has = |list: &[&str]| words.iter().any(|w| w.one_of(list));
    let any = |g: &[C]| words.iter().any(|w| w.any(g));
    let asks = words.iter().take(3).any(|w| w.any(&[C::Ask, C::Show]));
    let yet = has(&["yet", "noch", "still", "havent"]);
    let opened = has(&["gelesen", "read", "opened", "geöffnet", "angeschaut", "gesehen", "seen"]);
    let messages = has(&["messages", "nachrichten", "notes", "notizen"]);
    if opened && (yet || (messages && any(&[C::I])) || (asks && any(&[C::Note, C::I]))) {
        return Some(topic(Intent::Unread));
    }
    let answered = any(&[C::Answer, C::Waiting])
        || has(&[
            "entschieden",
            "beantwortet",
            "geantwortet",
            "answered",
            "replied",
            "responded",
            "decided",
            "bestätigt",
            "confirmed",
            "reagiert",
            "approved",
            "genehmigt",
            "freigegeben",
        ]);
    (yet && answered && !any(&[C::Task, C::Agent, C::Tool, C::File])).then(|| topic(Intent::Pending))
}

/// A sentence with a "not" that takes no part of it away.
fn negated(words: &[Word], f: Frame) -> Told {
    // "No need to look at my tasks."
    if words.first().is_some_and(|w| w.one_of(&["need"])) && !words.iter().any(|w| w.a(C::I)) {
        return (Reading::Blocked(Reason::Negated), None);
    }
    let nots = |w: &Word| w.a(C::Not);
    let has = |list: &[&str]| words.iter().any(|w| w.one_of(list));
    let any = |g: &[C]| words.iter().any(|w| w.any(g));
    let no_more =
        words.windows(2).any(|w| w[0].a(C::Not) && w[1].one_of(&["mehr", "longer", "more", "länger", "anymore"]))
            || words.windows(2).any(|w| w[0].one_of(&["any"]) && w[1].one_of(&["more", "longer"]))
            || has(&["anymore"]);
    if no_more && any(&[C::Agent]) && any(&[C::Change, C::Reach]) {
        return order(Some(Goto::Agents));
    }
    if any(&[C::Help])
        || ((has(KNOWS) || words.first().is_some_and(|w| w.a(C::Ask)))
            && has(&["type", "eintippen", "eingeben", "tippen"]))
    {
        return (Reading::Help, None);
    }
    if no_more && any(&[C::ShareVerb, C::Right, C::May, C::Reach, C::ShareNoun, C::File]) {
        return order(words.iter().any(|w| w.person || w.a(C::TheyWhom)).then_some(Goto::Contact));
    }
    let asks = f.show || words.iter().take(3).any(|w| w.a(C::Ask));
    let rest: Vec<Word> = words.iter().filter(|w| !nots(w)).cloned().collect();
    // "… or not?", "what can and can't I do", "I don't know what …": the question stands.
    let joined = words.windows(2).any(|w| w[0].a(C::And) && w[1].a(C::Not))
        || words.windows(3).any(|w| w[0].a(C::And) && w[2].a(C::Not) && w[1].any(&[C::May, C::Can]));
    let stands = joined || has(KNOWS);
    let told = || {
        let mut rest = rest.clone();
        while rest.last().is_some_and(|w| w.a(C::And)) {
            rest.pop();
        }
        parts(&rest, f)
    };
    if !rest.is_empty() && (stands || asks || any(&[C::Mine])) {
        let (reading, page) = told();
        if stands && reading == Reading::Help {
            return (reading, page);
        }
        // Of lists, "which of my tasks haven't ended?" is the list; who may what is not
        // guessed from a "not".
        let list = |t: &[Intent]| {
            t.iter().all(|i| {
                matches!(
                    i,
                    Intent::Tasks
                        | Intent::Contacts
                        | Intent::TheirAgents
                        | Intent::MyAgents
                        | Intent::Pending
                        | Intent::Unread
                )
            })
        };
        // "What am I not allowed at Anna's?": what is allowed there answers it.
        let r = roles(words);
        let placed = matches!(t_of(&reading), [Intent::AccessThere | Intent::AccessHere])
            && (r.here != r.there)
            && words.first().is_some_and(|w| w.one_of(&["was", "what"]));
        if let Reading::Topics(t) = &reading
            && (stands
                || placed
                || t[..] == [Intent::Tasks] && any(&[C::Mine]) && !any(&[C::Want]) && !has(SEES)
                || (asks && list(t) && !f.show && !has(&["kein", "keine", "keinen", "no"])))
        {
            return (reading, page);
        }
    }
    if !asks && words.iter().any(|w| w.a(C::Decide) || w.one_of(&["erlauben", "erlaube", "allow", "zulassen"])) {
        return order(None);
    }
    (Reading::Blocked(Reason::Negated), None)
}

/// The sentence cut at its commas, and before "but" and "sondern".
fn clauses(words: &[Word]) -> Vec<&[Word]> {
    let mut out = vec![];
    let mut from = 0;
    for (k, w) in words.iter().enumerate() {
        if k > from && w.one_of(&["sondern", "but", "aber", "instead", "rather"]) {
            out.push(&words[from..k]);
            from = k;
        }
        // "I have none yet and want to make one".
        let wants = w.a(C::And)
            && words[from..k].iter().any(|w| w.a(C::Not))
            && words[k + 1..].iter().take(3).any(|w| w.any(&[C::Want, C::Make]));
        if w.ends || wants {
            out.push(&words[from..=k]);
            from = k + 1;
        }
    }
    out.push(&words[from..]);
    out.retain(|c| c.iter().any(|w| !w.a(C::And)));
    out
}

/// Two wishes joined by "and" or "or", each whole by itself, are two.
fn parts(words: &[Word], f: Frame) -> Told {
    // "First the contacts, then …" names two as well.
    let next = |w: &Word| w.a(C::And) || w.one_of(&["dann", "then", "danach", "außerdem", "anschließend"]);
    let pieces: Vec<&[Word]> = words.split(next).filter(|p| !p.is_empty()).collect();
    if pieces.len() > 1 {
        let told: Vec<Reading> = pieces.iter().map(|p| decide(p, f).0).collect();
        let mut topics: Vec<Intent> = vec![];
        let all = told.iter().all(|t| match t {
            Reading::Topics(some) => {
                some.iter().for_each(|i| {
                    if !topics.contains(i) {
                        topics.push(*i)
                    }
                });
                true
            }
            _ => false,
        });
        // "Tool oder Agent?" is about a new one of either.
        if topics.contains(&Intent::Tool) && topics.contains(&Intent::Agent) {
            topics.retain(|i| *i != Intent::MyAgents);
        }
        // What a new tool shall do is no second wish.
        let described = topics.first() == Some(&Intent::Tool)
            && pieces[0].iter().any(|w| w.any(&[C::Make, C::New]))
            && topics[1..] != [Intent::Agent]
            && !pieces[1].iter().any(|w| w.a(C::Exists));
        if all && topics.len() > 1 && !described {
            topics.sort_by_key(|i| Intent::ALL.iter().position(|a| a == i));
            return (Reading::Topics(topics), None);
        }
    }
    decide(words, f)
}

/// What one wish is about.
fn decide(words: &[Word], f: Frame) -> Told {
    let r = roles(words);
    let has = |g: C| words.iter().any(|w| w.a(g));
    let any = |g: &[C]| words.iter().any(|w| w.any(g));
    let says = |list: &[&str]| words.iter().any(|w| w.one_of(list));
    let first = |g: C| words.first().is_some_and(|w| w.a(g));
    let starts = |list: &[&str]| words.first().is_some_and(|w| w.one_of(list));
    let person = words.iter().any(|w| w.person);
    // Whether it asks at all: "What do I allow Anna?" does, "Allow Anna …" does not.
    let asks = f.show || words.iter().take(3).any(|w| w.a(C::Ask));
    let which = words.iter().take(4).any(|w| w.any(&[C::Which, C::Have]));
    // "Can I share …", "I want to share …", "How do I share …": asks to do it.
    let would = f.want
        || f.polite
        || f.how
        || (words.first().is_some_and(|w| w.any(&[C::Can, C::May])) && words.get(1).is_some_and(|w| w.a(C::I)));
    let who = words.iter().take(2).any(|w| w.one_of(&["wer", "who", "wem", "whom", "wen"]));
    let their_place = r.there || (person && words.windows(2).any(|w| w[0].a(C::At) && w[1].person));
    let contact = (person || r.someone).then_some(Goto::Contact);

    let tool = has(C::Tool);
    let program = has(C::Program);
    let agent = has(C::Agent);
    let file = any(&[C::File, C::Load]);
    let shares = any(&[C::ShareVerb, C::ShareNoun]);
    let right = has(C::Right);
    // "gibt es", "there is": nothing is given.
    let gives = words.iter().enumerate().any(|(k, w)| {
        (w.a(C::Give) || w.a(C::Let))
            && !(w.one_of(&["gibt", "gibts"])
                && (w.one_of(&["gibts"]) || words.iter().any(|e| e.one_of(&["es", "da", "s"]))))
            && !(w.a(C::Let) && k == 0 && words.len() < 3)
    });
    let gives = gives || (says(&["open", "opened"]) && says(&["up"]));
    let runs = words.iter().any(|w| w.a(C::Run));
    let runs_strong = words.iter().any(|w| {
        w.a(C::Run)
            && !w.one_of(&[
                "use",
                "uses",
                "using",
                "nutze",
                "nutzen",
                "benutze",
                "benutzen",
                "verwende",
                "verwenden",
                "call",
                "start",
            ])
    });

    // "Tell Dmitri the parts have arrived": whatever it is about, it is for them.
    if starts(&["tell", "sag", "sage", "frag", "frage"]) && words.get(1).is_some_and(|w| w.person && !w.owns) {
        return order(Some(Goto::Note));
    }
    if let Some(told) = apps(words, f, asks) {
        return told;
    }
    // "Wer ist hier eigentlich alles dabei?"
    if who && says(&["dabei"]) && !tool && !agent {
        return topic(Intent::Contacts);
    }
    // "Between Anna and me": both ways.
    if says(&["zwischen", "between"]) && person && r.me && (right || any(&[C::May, C::Can]) || says(&["erlaubt"])) {
        return topic(Intent::Access);
    }
    // "Where do I set who may send me a request to link?"
    let request = words.iter().any(|w| w.any(&[C::Connect]) || w.typed.contains("verbindungsanfrage"));
    if request
        && any(&[C::May, C::Can])
        && (!r.i || says(&["stelle", "set", "einstellen"]))
        && (f.how || says(&["wo", "where", "einstellen", "stelle", "set"]))
        && (who || r.they || says(&["wer", "who"]))
    {
        return at_page(Goto::Computer);
    }
    // "Is there an agent at Miriam's?", "the agents of the others": one that exists.
    if agent && !tool && !has(C::Make) && !f.want && !has(C::Mine) {
        let others = says(&["anderen", "others", "andere", "anderer", "other"]) && has(C::Agents);
        let there = asks
            && says(&["gibt", "is", "are"])
            && (person || words.windows(2).any(|w| w[0].a(C::At) && w[1].groups.is_empty()));
        if others || there {
            return topic(Intent::TheirAgents);
        }
    }
    // "Kick off the nightly build on Ben's computer": what it is called makes nothing new.
    let kicks = words.first().is_some_and(|w| w.a(C::Run))
        && words.get(1).is_some_and(|w| w.one_of(&["the", "den", "das", "die"]));
    if kicks && !tool && !says(&["new", "neue", "neuen", "neues"]) && their_place && !r.here {
        return topic(Intent::Use);
    }
    // "What can I get from the Werkstatt computer?", "which drawings did Ben make available to me?"
    let gets =
        has(C::Can) && r.i && says(&["get", "holen", "bekommen", "kriegen"]) && asks && says(&["from", "von", "bei"]);
    let offered = says(&["available", "bereitgestellt", "verfügbar"]) && r.me && !r.i;
    if (gets && !has(C::Mine) && words.iter().any(|w| w.person || w.a(C::Computer)) || offered && asks)
        && !tool
        && !agent
    {
        return topic(Intent::Files);
    }
    if says(&["approvals", "freigabeanfragen"]) && (says(&["open", "offene", "offen"]) || asks) {
        return topic(Intent::Pending);
    }
    // "Who sees my agent": where that is set.
    if agent && has(C::Mine) && (f.how || says(&["einstellen", "set", "choose", "festlegen"])) && who_sees(words) {
        return at_page(Goto::Agents);
    }
    // "Which files did my agents get this week?"
    let got = says(&["empfangen", "bekommen", "received", "got", "erhalten", "verschickt", "gesendet", "sent"]);
    if words.iter().any(|w| w.a(C::Agents)) && has(C::Mine) && file && got {
        return at_page(Goto::Activity);
    }
    // "Is there something for me to agree to?"
    if says(&["zustimmen", "entscheiden", "approve", "bestätigen"]) && asks_of_me(words) {
        return topic(Intent::Pending);
    }
    // "Confirm all the open requests", "start it": buttons do that.
    let all_of =
        says(&["bestätigen", "bestätige", "confirm", "annehmen", "accept", "approve"]) && says(&["alle", "all"]);
    if (all_of && !asks) || (words.len() == 2 && first(C::Run) && words[1].one_of(&["it", "es", "that", "das"])) {
        return order(None);
    }
    // "I'd like a tool for Ben's computer that is not there yet."
    let missing = words.iter().any(|w| w.a(C::Not)) && says(&["noch", "yet", "exist", "gibt"]);
    if f.want && tool && !agent && missing && (person || their_place) {
        return topic(Intent::Tool);
    }
    // "I need a tool at Ben's": one that is there, or a new one.
    let need = f.want && !says(&["new", "neues", "neuen", "eigenes"]) && !has(C::Make) && !has(C::New);
    if need
        && tool
        && !agent
        && their_place
        && !runs
        && words.len() <= 8
        && words.last().is_some_and(|w| w.person || w.a(C::Computer))
    {
        return (Reading::Topics(vec![Intent::Use, Intent::Tool]), None);
    }

    // Records: what ran on this computer.
    if any(&[C::Record]) && !tool && !has(C::Make) && !agent {
        return at_page(Goto::Records);
    }
    // "Ran" is also the end of "rankommen".
    let ran = words.iter().enumerate().any(|(k, w)| {
        w.a(C::Ran) && !(w.one_of(&["ran"]) && k + 1 == words.len() && words.iter().any(|w| w.one_of(&["an"])))
    });
    let last_run = says(&["run", "läuft"]) && says(&["last", "zuletzt", "when", "wann"]) && r.here;
    let ran = ran
        || last_run
        || (words.iter().take(3).any(|w| w.a(C::Have) || w.one_of(&["did"]))
            && says(&["run"])
            && r.here
            && !r.i
            && !tool);
    if ran && !r.i && !file && !right && !unread_words(words) {
        let on_mine = r.here || (who && !r.there);
        if on_mine || (r.they && !r.there && !tool && !r.me && !agent && !says(&["approved", "genehmigt"])) {
            return at_page(Goto::Records);
        }
    }
    // "Am I allowed …?", "Has Anna given me the right to …?": before what it is about.
    let changes = any(&[C::Stop, C::Remove, C::Change]) || says(&["schreiben", "write", "only", "nur"]);
    let able = words.iter().take(2).any(|w| w.any(&[C::May, C::Can])) || says(&["able"]);
    if able && changes && !agent && !tool {
        if r.i && r.there && !r.here {
            return topic(Intent::AccessThere);
        }
        if r.they && !r.i && r.here && !r.there {
            return topic(Intent::AccessHere);
        }
    }
    // "Do I have the right to change files there?", "darf ich bei Carla Programme starten".
    let the_right = right || says(&["right"]) && says(&["to"]);
    if r.i
        && r.there
        && !r.here
        && !tool
        && ((the_right && (changes || runs) && has(C::Have)) || (words.first().is_some_and(|w| w.a(C::May)) && runs))
    {
        return topic(Intent::AccessThere);
    }
    // "Run the image resizer at Carla's": what it is called says nothing about files.
    let generic = says(&["datei", "dateien", "file", "files", "ordner", "folder", "folders"]);
    if (runs_strong || first(C::Run))
        && their_place
        && file
        && !generic
        && !shares
        && !has(C::Load)
        && !tool
        && !agent
        && !r.here
    {
        return topic(Intent::Use);
    }
    // "Hat Ben meine Dateien heruntergeladen?" happened here, and is in the records. "Which of
    // my files can Ben download?" asks what Ben may do.
    if r.they && !r.i && (has(C::Mine) || r.here || r.from_me) && has(C::Load) && asks {
        let fetched =
            says(&["downloaded", "heruntergeladen", "runtergeladen", "fetched", "geholt", "abgeholt", "geladen"]);
        if !fetched && (any(&[C::Can, C::May]) || says(&["able", "allowed", "erlaubt"])) {
            return topic(Intent::AccessHere);
        }
        return at_page(Goto::Records);
    }
    // "Jemand möchte sich mit mir verbinden", "what did Ben propose?"
    let offers = says(&["propose", "proposed", "vorgeschlagen", "vorschlägt"]) && r.they && !r.i && !tool;
    if offers || ((who || r.they) && has(C::Want) && r.me && has(C::Connect) && !f.want && !r.i) {
        return topic(Intent::Pending);
    }
    // "Den Zugriff nehmen."
    if right && !asks && words.last().is_some_and(|w| w.one_of(&["nehmen", "wegnehmen"])) {
        return order(contact);
    }
    // "Was läuft bei Anna noch?"
    if says(&["läuft", "running"]) && their_place && asks && !tool && !program && !agent && !r.here {
        return topic(Intent::Tasks);
    }
    // "Läuft bei Ben noch was von mir?"
    if says(&["läuft", "laufen", "running"]) && their_place && (r.from_me || has(C::Mine)) && !tool && !agent {
        return topic(Intent::Tasks);
    }
    // "Will jemand was von mir?"
    let want_of_me = says(&["will", "want", "wants", "möchte", "braucht", "needs"]) && r.from_me;
    if want_of_me && !f.want && (who || r.they) && !file && !tool {
        return topic(Intent::Pending);
    }
    // "Has anybody asked me for permission?"
    let asked = says(&["gebeten", "asked", "requested", "angefragt", "bittet", "fragt", "asks", "asking"]);
    let orders = words.first().is_some_and(|w| w.any(&[C::Give, C::Let, C::ShareVerb, C::Decide]));
    if asked
        && !orders
        && !says(&["say", "sag", "sage"])
        && (r.me || r.they)
        && !r.i
        && !has(C::Make)
        && !tool
        && !agent
    {
        return topic(Intent::Pending);
    }
    let first_asks = words.first().is_some_and(|w| w.any(&[C::Have, C::May, C::Can, C::Do, C::Passive]));
    if first_asks && r.me && r.they && !r.i && (right || (gives && !tool)) && !file && !shares {
        return topic(Intent::AccessThere);
    }
    if words.first().is_some_and(|w| w.a(C::May)) && r.i && r.there && any(&[C::Stop, C::Remove]) {
        return topic(Intent::AccessThere);
    }
    // Who may ask to link is a setting of this computer.
    if who && (has(C::Request) || says(&["anklopfen", "knock"])) && (may_ask(words)) {
        return at_page(Goto::Computer);
    }
    if says(&["between", "zwischen"]) && r.someone && (right || has(C::May) || has(C::Can))
        || (who && has(C::May) && (r.i || r.me || (r.here && r.there)) && person)
    {
        return topic(Intent::Access);
    }
    // "The one that is already on Ben's computer."
    let runs_first = words.iter().find(|w| !w.one_of(SOFT)).is_some_and(|w| w.a(C::Run));
    if runs
        && has(C::Exists)
        && (their_place || (runs_first && r.someone))
        && !tool
        && !program
        && !agent
        && !has(C::Task)
    {
        return topic(Intent::Use);
    }
    if says(&["läuft", "lief", "running", "laufen"]) && r.here && !tool && !agent && !has(C::Make) && !any(&[C::May]) {
        return at_page(Goto::Records);
    }

    // An order to stop, to take away, to block: never read as a wish to look.
    let weak_stop = words.iter().all(|w| {
        !w.any(&[C::Stop, C::Remove]) || w.one_of(&["ende", "end", "away", "weg", "nimm", "halt", "pause", "drop"])
    });
    let takes = says(&["weg", "away", "ende"])
        && says(&["mach", "nimm", "take", "muss", "soll", "must", "should", "kann", "want", "will"]);
    if (any(&[C::Stop, C::Remove]) && !weak_stop)
        || takes
        || first(C::Stop) && words.len() < 4
        || has(C::Manage) && !tool
    {
        // "Remove the tool I made": nothing about a contact.
        if any(&[C::Stop, C::Remove]) && says(&["inviting"]) {
            return order(None);
        }
        let names_it = words.iter().any(|w| w.one_of(&["nickname", "spitzname", "spitznamen", "pin"]));
        if names_it && !any(&[C::Stop, C::Remove]) {
            return at_page(Goto::Contact);
        }
        return order(if agent && !(shares && person) {
            Some(Goto::Agents)
        } else if has(C::Task) || (tool && !shares) {
            None
        } else if has(C::Manage)
            || shares
            || right
            || (contact.is_some() && !file)
            || (file && person)
            || has(C::Contact)
        {
            Some(Goto::Contact)
        } else {
            None
        });
    }

    // Making a tool, before what it shall do is read as a wish of its own.
    let thing = words.iter().position(|w| w.any(&[C::Tool, C::Program]));
    if let Some(at) = thing {
        // What comes after "das", "that" or "to" says what it does.
        let cut = words[at + 1..]
            .iter()
            .position(|w| w.one_of(&["das", "that", "which", "welches", "der", "die", "to", "um"]) || w.typed == "zum")
            .map_or(words.len(), |n| at + 1 + n);
        let cut = words[at..cut].iter().position(|w| w.ends).map_or(cut, |n| at + 1 + n);
        let main = &words[..cut];
        let runs_here = main.iter().any(|w| w.a(C::Run));
        let several = words.iter().any(|w| w.a(C::Tools));
        let before = at.checked_sub(1).map(|k| &words[k]);
        let one = main[..at]
            .iter()
            .rev()
            .take(3)
            .any(|w| w.one_of(&["a", "an", "ein", "eine", "einen", "nen", "another", "some"]) || w.a(C::New));
        let made = main.iter().any(|w| w.any(&[C::Make, C::New]) && !w.one_of(&["mach", "machen", "set", "lege"]))
            || (one && main.iter().any(|w| w.one_of(&["mach", "machen", "set", "lege"])));
        let there_is = main.iter().any(|w| w.a(C::Exists)) && !main.iter().any(|w| w.a(C::Make));
        let made = made && !there_is;
        let wants_one = one
            && (f.want || f.polite || says(&["bekommen", "need", "needs", "brauche", "brauchen", "braucht"]))
            && !runs_here;
        let of_ai = words[..at].iter().any(|w| matches!(w.typed.as_str(), "ai" | "ki" | "a.i"));
        if of_ai && program && !made {
            return at_page(Goto::Computer);
        }
        if made && !(several && asks && !would && !f.polite) && (tool || their_place || r.someone || r.there || !asks) {
            return both(Intent::Tool, agent, words);
        }
        if wants_one && (tool || r.someone) {
            return both(Intent::Tool, agent, words);
        }
        if tool && has(C::Request) && !several && !any(&[C::Waiting]) {
            return topic(Intent::Tool);
        }
        // "Which tools may Ben run here?" is about what Ben may.
        let here = r.here && !r.there;
        let i_gave = r.i && gives && !r.me && !passive(words);
        if (tool || several || runs_here || their_place)
            && ((r.they && !r.i && (here || has(C::May) || (has(C::Can) && has(C::Mine) && !r.there)))
                || (i_gave && r.to_them))
        {
            return topic(Intent::AccessHere);
        }
        if tool && !agent && (any(&[C::Decide]) && !asks) {
            return order(None);
        }
        let bare_tool = before.is_none() && words.len() == 1;
        // "Ben tool", "a tool at Carla's": one that is there, or a new one.
        let what_for = words[at + 1..].iter().any(|w| w.one_of(&["für", "for"]));
        let the = main[..at].iter().any(|w| {
            (w.person && w.owns && at > 1) || w.one_of(&["the", "das", "dem", "den", "die", "der"]) || w.a(C::Mine)
        });
        // "A tool at Carla's that resizes photos."
        let one_there = tool && one && person && their_place && !made && !wants_one && !asks && !runs_here && !f.want;
        if one_there && !what_for && !there_is {
            return (Reading::Topics(vec![Intent::Tool, Intent::Use]), None);
        }
        // "The tool Dmitri has already, I want to use it."
        if tool && the && !made && !agent && runs && has(C::Exists) {
            return topic(Intent::Use);
        }
        if tool
            && person
            && !several
            && !runs_here
            && !there_is
            && !asks
            && !what_for
            && !the
            && !agent
            && words.len() <= 5
            && !has(C::Request)
        {
            return (Reading::Topics(vec![Intent::Tool, Intent::Use]), None);
        }
        if (tool || their_place || r.someone || runs_here)
            && !agent
            && !bare_tool
            && (runs_here
                || there_is
                || several
                || their_place
                || (asks && which)
                || main[..at].iter().any(|w| w.person || w.any(&[C::Mine])))
            && !(tool
                && !runs_here
                && !there_is
                && words[at + 1..].iter().any(|w| w.one_of(&["für", "for"]))
                && !several
                && !asks)
        {
            return topic(Intent::Use);
        }
        if tool {
            return both(Intent::Tool, agent, words);
        }
    }

    // "Something here that answers messages": an agent, though nobody says so.
    let answers = says(&["answers", "replies", "beantwortet", "antwortet", "answer", "beantworten"]);
    if !agent && !tool && !person && answers && (f.want || f.polite || has(C::Make)) && has(C::Note) {
        return topic(Intent::Agent);
    }
    // "Who can I talk to at Ben's?"
    if !agent && asks && (person || r.there) && says(&["talk", "reden", "sprechen", "ansprechen", "chatten"]) {
        return topic(Intent::TheirAgents);
    }

    // Agents: someone's, the person's own, a new one, or one that is changed.
    if agent {
        let fresh = says(&["new", "neu", "neue", "neuen", "neuer", "another"]);
        // "Einen eigenen Agenten" is one, though the word is the same for several.
        let several = words.iter().enumerate().any(|(k, w)| {
            w.a(C::Agents)
                && !words[k.saturating_sub(3)..k].iter().any(|b| b.one_of(&["ein", "einen", "nen", "an", "a"]))
        }) && !fresh;
        let made = any(&[C::Make, C::New]) || f.want;
        let for_them = words.windows(2).any(|w| w[0].one_of(&["für", "for"]) && w[1].person);
        let sees = words
            .iter()
            .any(|w| w.one_of(&["sieht", "sees", "see", "sehen", "nutzen", "use", "erreichen", "reach", "erreicht"]))
            || (asks && says(&["visible", "sichtbar"]));
        let many = words.iter().any(|w| w.a(C::Agents));
        if has(C::Activity)
            || (has(C::Note) && many && !any(&[C::Make, C::New]) && !f.want)
            || says(&[
                "sent",
                "geschickt",
                "gesendet",
                "bekommen",
                "received",
                "geschrieben",
                "wrote",
                "written",
                "verschickt",
                "versendet",
                "receive",
                "erhalten",
                "send",
                "schicken",
            ]) && (asks || f.show)
        {
            return at_page(Goto::Activity);
        }
        let whose = person || r.someone;
        if words.windows(2).any(|w| w[0].person && w[0].owns && w[1].a(C::Agent))
            && !has(C::Make)
            && !has(C::Change)
            && !has(C::Mine)
        {
            return topic(Intent::TheirAgents);
        }
        if whose && has(C::May) && has(C::Mine) && r.they {
            return topic(Intent::AccessHere);
        }
        if starts(&["let", "lass"]) && has(C::Mine) {
            return at_page(Goto::Agents);
        }
        if words.len() == 1 && words[0].one_of(&["agent"]) {
            return (Reading::Topics(vec![Intent::Agent, Intent::MyAgents]), None);
        }
        // "Which agents do Ben and I have?"
        if (asks || several) && person && (r.i || has(C::Mine)) && has(C::And) && !made && !sees {
            return (Reading::Topics(vec![Intent::TheirAgents, Intent::MyAgents]), None);
        }
        let there_are =
            words.first().is_some_and(|w| w.a(C::Have) || w.one_of(&["did", "do", "gibt", "zeigt", "shows"]));
        if there_are && !f.want && !f.how && !whose && r.i {
            return topic(Intent::MyAgents);
        }
        if there_are && r.they && !r.i && !has(C::New) && !has(C::Make) {
            return topic(Intent::TheirAgents);
        }
        if several && has(C::Mine) && !whose && !has(C::Make) && !has(C::Change) {
            return topic(Intent::MyAgents);
        }
        if whose && sees && !made && !r.me && (r.they || has(C::Mine)) && !(r.i && !r.they) {
            return topic(Intent::AccessHere);
        }
        // "Who can see my agent?", "hide books": the page of the person's agents.
        let changed = has(C::Change) || (who && sees) || (runs_strong && !asks) || (any(&[C::Decide]) && !asks);
        if changed && !has(C::New) && !(whose && asks && !has(C::Mine) && !has(C::Change)) {
            return if runs_strong && !asks { order(Some(Goto::Agents)) } else { at_page(Goto::Agents) };
        }
        if made && !(several && asks && !would) {
            return topic(Intent::Agent);
        }
        if whose && !for_them && (asks || several || which) {
            return topic(Intent::TheirAgents);
        }
        if !whose
            && (several && (has(C::Mine) || r.i || asks || which)
                || (has(C::Mine) && (asks || which))
                || (asks && which && r.i))
        {
            return topic(Intent::MyAgents);
        }
        return topic(Intent::Agent);
    }

    // Unread. "Mark activities as read" marks nothing: the card has the button.
    let writes_new = has(C::Note) && words.windows(2).any(|w| w[0].a(C::To) && w[1].person) && !r.me;
    if unread_words(words) && !(writes_new && !has(C::Unread)) {
        return topic(Intent::Unread);
    }

    // What waits for the person.
    let task = has(C::Task);
    let closed = any(&[C::File, C::Right, C::Task, C::ShareNoun]);
    // "What is open?", "anything open": there "open" is no verb.
    let open = words.iter().enumerate().any(|(k, w)| {
        w.a(C::Open)
            && (k + 1 == words.len() && words.len() <= 6 && !(r.i && !says(&["have"]))
                || (k > 0
                    && words[k - 1].one_of(&[
                        "have", "habe", "gibt", "are", "any", "noch", "meine", "my", "alle", "all", "welche", "which",
                        "the", "die", "still", "es",
                    ]))
                || words.get(k + 1).is_some_and(|n| {
                    n.any(&[C::Request]) || n.one_of(&["questions", "items", "points", "issues", "fragen", "punkte"])
                }))
    });
    let mine_to_answer = words.windows(2).any(|w| w[0].a(C::Mine) && (w[1].a(C::Answer) || w[1].a(C::Waiting)))
        || (says(&["hängt", "hängen"]) && r.here)
        || ((r.me || r.from_me || r.here) && (says(&["braucht", "needs", "brauchen", "need"])) && has(C::Answer));
    let asks_what_waits = asks
        && has(C::Answer)
        && (r.i || says(&["gibt", "gibts", "there", "anything", "something", "muss", "noch"]) && !person)
        && !file
        && !(has(C::Give) && !says(&["freigeben", "genehmigen"]) && !r.i);
    let sent = words.iter().any(|w| w.a(C::Decide) && !w.a(C::Answer));
    if !closed
        && !sent
        && (mine_to_answer
            || open
            || asks_what_waits && !(shares && !says(&["freigeben", "freigabe"]))
            || has(C::Waiting))
    {
        return topic(Intent::Pending);
    }
    if has(C::ShareNoun) && (says(&["ansteht", "zur", "wartet"]) && !person) {
        return topic(Intent::Pending);
    }
    if has(C::Request) && !sent && !has(C::Make) && !has(C::Decide) && !shares && !file {
        return topic(Intent::Pending);
    }

    if task {
        if any(&[C::Decide]) && !asks || runs_strong && !asks && !r.there && !person {
            return order(None);
        }
        return topic(Intent::Tasks);
    }

    // "Something at Carla's that converts videos": one that is there, or a new one.
    let something = says(&["was", "something", "etwas"]);
    if f.want
        && !has(C::Make)
        && !has(C::New)
        && something
        && their_place
        && words.iter().any(|w| matches!(w.typed.as_str(), "zum" | "to" | "that" | "das"))
    {
        return (Reading::Topics(vec![Intent::Tool, Intent::Use]), None);
    }
    // Sharing and allowing: who gives is what decides.
    let gets = says(&["bekommen", "bekomme", "kriegen", "kriege", "erhalten", "got"]);
    let i_give =
        (r.i && !r.from_them && !r.me && !passive(words) && !gets && (gives || shares) && !(r.they && !r.to_them))
            || (has(C::Mine) && has(C::ShareNoun))
            || (words.windows(2).any(|w| w[0].a(C::Mine) && w[1].any(&[C::File, C::Stuff]))
                && (shares || (gives && !r.me)))
            || (r.from_me && r.someone);
    let giving = words.first().is_some_and(|w| {
        (w.any(&[C::ShareVerb, C::Give, C::Let])
            && !w.one_of(&[
                "shared",
                "shares",
                "geteilt",
                "freigegeben",
                "erlaubt",
                "gibt",
                "allowed",
                "permitted",
                "approved",
                "granted",
                "geteilte",
                "freigegebene",
                "freigegebenen",
                "handed",
                "given",
            ]))
            && !words.get(1).is_some_and(|n| n.a(C::Me))
    });
    let to_me = r.me || words.windows(2).any(|w| w[0].a(C::To) && w[1].a(C::Me));
    let base = words.iter().any(|w| {
        w.one_of(&[
            "share",
            "teilen",
            "freigeben",
            "give",
            "geben",
            "allow",
            "erlauben",
            "let",
            "lassen",
            "grant",
            "freischalten",
            "gewähren",
            "permit",
            "teile",
            "sharing",
            "gebe",
            "erlaube",
        ])
    });
    if (giving && !to_me )
        // "einen Ordner mit jemandem teilen"
        || (!asks && words.last().is_some_and(|w| w.one_of(&["teilen", "freigeben"])) && file && !r.they)
        || (would && base && (gives || shares) && !to_me && !(r.they && r.i && !f.how) && !r.from_them)
    {
        // "Ask Ben for a folder" gives nothing.
        let shown = file || right || shares || contact.is_some() || has(C::Mine);
        return order(shown.then_some(Goto::Share));
    }
    // "Ben soll an meine Bilder rankommen": it would let someone in too.
    if says(&["soll", "sollen", "should"]) && r.someone && !r.i && !r.me && (has(C::Mine) || file) && !asks {
        return order(Some(Goto::Share));
    }
    // "I want Ben to see my photos", "set up a share for Ben".
    if (f.want && r.they && has(C::Mine) && has(C::Reach)) || (shares && has(C::Make) && !asks && !has(C::May)) {
        return order(Some(Goto::Share));
    }
    // "Lass Ben auf den Ordner": it would let someone in.
    if starts(&["lass", "let"]) && (person || r.someone) && !to_me {
        return order(Some(Goto::Share));
    }

    let may = has(C::May);
    let reach = has(C::Reach);
    let can = has(C::Can);
    let acts = any(&[C::Do, C::Run]);

    // Writing a note.
    let writes = has(C::Write) && !has(C::Make)
        || words.iter().any(|w| w.one_of(&["write", "writing", "schreib", "schreibe", "schreiben"]));
    if !file && !right && !shares {
        let tells = starts(&["tell", "sag", "sage", "frag", "frage", "ask"]) && words.get(1).is_some_and(|w| w.person);
        if (writes
            && (has(C::Note)
                || ((person || r.someone)
                    && !words
                        .windows(2)
                        .any(|w| w[0].any(&[C::Write, C::Make]) && w[1].one_of(&["es", "it", "das", "that", "this"])))))
            || tells
            || (has(C::Note) && person && (r.to_them || has(C::New)) && !asks)
            || (says(&["bescheid"]) && (person || r.someone))
        {
            // "Tell Ben …" and "Schreib Ben" would say it to them; nothing here does.
            return if !has(C::Note) && !would && !asks { order(Some(Goto::Note)) } else { at_page(Goto::Note) };
        }
    }

    // Linking with someone new.
    let knows_new = has(C::New) && (has(C::Contact) || has(C::Others) || says(&["jemand", "person", "kollegen"]));
    let connects = has(C::Connect) && !has(C::Linked) && !file;
    if !shares
        && !right
        && !may
        && (has(C::Invite)
            || (knows_new && !asks)
            || (knows_new && (would || connects))
            || (connects
                && (would || !asks)
                && !has(C::Note)
                && (person || r.someone || has(C::Contact) || has(C::Computer) || says(&["with", "mit"]))))
    {
        return at_page(if who && (says(&["ask", "may", "can", "darf", "kann"])) {
            Goto::Computer
        } else {
            Goto::Link
        });
    }
    if who && (has(C::Connect) || says(&["ask", "anfragen", "anklopfen", "knock"])) && (may || can) {
        return at_page(Goto::Computer);
    }

    // What someone may do here.
    // "The people my computer is linked with" are no one who may do something.
    let others_do = r.they && !has(C::Linked) && !(has(C::Contact) && !may && !right && !reach);
    let mine = has(C::Mine);
    if i_give || (mine && file && reach && (can || says(&["kommt"])) && !r.i && !shares) {
        return topic(Intent::AccessHere);
    }
    if (who && (reach || right || may || can) && (r.here || mine || right)) && !has(C::Contact) && !r.there && !shares {
        return topic(Intent::AccessHere);
    }
    if others_do && !r.me {
        let theirs_only = r.there && !r.here && !mine;
        let shows_files = (shares || file) && !(r.here || mine) && !may && !(can && reach);
        if !theirs_only
            && !shows_files
            && (may || (right && any(&[C::Have])) || ((can || r.here || mine) && (reach || acts || r.here)))
        {
            return topic(Intent::AccessHere);
        }
    }
    if (r.here || mine && reach)
        && r.someone
        && !r.i
        && !r.me
        && !r.there
        && !shares
        && !file
        && (right || may || reach && can)
    {
        return topic(Intent::AccessHere);
    }

    // What the person may do there, and what is there for them.
    let i_am = r.i || r.me || (mine && right);
    if file || shares {
        // "Which permissions did Ben share?" stays with the permissions.
        if right && !file && !has(C::ShareNoun) {
            return topic(if i_am { Intent::AccessThere } else { Intent::Access });
        }
        if right && (r.here || mine) && !i_am {
            return topic(Intent::AccessHere);
        }
        if has(C::Contact) && file && !shares && !gives && !r.me && !may && !can && !r.i {
            return (Reading::Topics(vec![Intent::Contacts, Intent::Files]), None);
        }
        // "Photoshop crop image": a word for files among words nobody here knows.
        let strange = words.iter().filter(|w| !w.person && w.groups.is_empty()).count();
        let about_word = strange > 1 && !person && !r.someone && !r.i && !r.me && !has(C::Load) && !shares && !asks;
        if !about_word {
            return topic(Intent::Files);
        }
    }
    let far = says(&["weit", "far"]) && (says(&["go", "gehen", "komme", "get", "darf", "may"]));
    if (has(C::Get) || has(C::Load)) && !right && r.me && r.someone {
        return topic(Intent::Files);
    }
    if right || may || (gives && (r.me || passive(words) || r.i)) || (far && (r.there || r.here || r.someone)) {
        if r.here && r.there {
            return topic(Intent::Access);
        }
        if i_am && !(r.here && !r.me && !mine) {
            return topic(Intent::AccessThere);
        }
        return topic(match (r.here, r.there) {
            (true, false) => Intent::AccessHere,
            (false, true) => Intent::AccessThere,
            _ if !right && !has(C::Passive) && !r.i && !r.to_them => Intent::AccessHere,
            _ => Intent::Access,
        });
    }
    if can && r.i && their_place && (acts || says(&["all", "alles"])) && !says(&["holen", "get"]) && !has(C::Load) {
        return topic(if runs && !says(&["tun", "machen", "do"]) { Intent::Use } else { Intent::AccessThere });
    }

    // Starting something on someone's computer that has no name Klopf knows.
    if runs && (their_place || person) && !says(&["it", "es", "them"]) {
        return topic(Intent::Use);
    }
    let automates = has(C::Make) || says(&["automatisieren", "automate"]);
    if automates && (their_place || (says(&["something", "was", "etwas"]) && r.someone)) && !r.here && would {
        return topic(Intent::Tool);
    }

    // Things of someone's to fetch.
    let for_me = words.windows(2).any(|w| w[0].a(C::To) && w[1].a(C::Me)) || (r.me && has(C::Stuff));
    if has(C::Get) && (r.from_them || their_place) && !has(C::Decide)
        || (has(C::Get) && r.they && (r.i || r.me))
        || (f.want && (r.from_them || (r.there && says(&["off", "from", "vom", "von"]))))
        || (for_me && r.they && any(&[C::Have]))
        || (has(C::Stuff) && (r.from_them || (their_place && asks)))
        || (says(&["liegt", "gibt", "gibts"]) && their_place)
    {
        return topic(Intent::Files);
    }

    // Who is linked with this computer.
    let wide = says(&["list", "liste", "circle", "drin", "dran", "all", "alles"]);
    if has(C::Contact)
        || has(C::Linked)
        || (who
            && !r.there
            && !person
            && (wide || (r.here && words.len() <= 6) || (r.i && says(&["in", "here", "hier"])))
            && (mine || r.here || r.i || says(&["list", "liste"])))
        || (mine && has(C::Others) && (asks || which || words.len() <= 3))
    {
        return if has(C::Decide) { order(None) } else { topic(Intent::Contacts) };
    }

    if has(C::Decide) && !(asks && r.i) {
        return order(None);
    }
    if runs_strong && !asks && words.len() <= 4 {
        return order(None);
    }
    if has(C::Activity)
        || (has(C::Note)
            && !person
            && (asks || has(C::Which) || words.iter().any(|w| w.one_of(&["messages", "nachrichten"]))))
    {
        return at_page(Goto::Activity);
    }
    if has(C::Note) && person {
        return at_page(Goto::Note);
    }
    if has(C::Setting)
        || (has(C::Change) && mine && has(C::Computer))
        || (mine && has(C::Computer) && says(&["name", "namen", "called", "heißt", "heißen"]))
    {
        return at_page(Goto::Computer);
    }
    if any(&[C::Ran]) && (r.here || (who && asks)) && has(C::Computer) {
        return at_page(Goto::Records);
    }

    // Asking about Klopf itself.
    let about_klopf = has(C::You) && (can || says(&["funktionierst", "work", "machst"]));
    let what_here = can
        && (r.i || says(&["man", "one"]))
        && (r.here || says(&["klopf", "dich", "you"]))
        && (acts || says(&["fragen", "ask", "type", "schreiben", "eingeben", "say", "sagen", "eintippen"]));
    let how_works = says(&["funktioniert", "work", "works"]) && (says(&["hier", "here", "this", "das", "klopf"]));
    let examples = says(&["examples", "beispiele", "beispiel"]);
    // "Wie prüfe ich, ob das wirklich Ben ist?"
    if person
        && says(&["wirklich", "really", "echt", "sure"])
        && says(&["prüfe", "prüfen", "check", "sure", "sicher", "know"])
    {
        return at_page(Goto::Contact);
    }
    if person && says(&["sagen", "say", "tell", "mitteilen"]) && (!asks || (r.i && says(&["muss", "must", "will"]))) {
        return at_page(Goto::Note);
    }
    let klopf =
        words.iter().any(|w| w.typed == "klopf") && asks && says(&["do", "does", "macht", "kann", "use", "tut"]);
    let uses_this =
        f.how && says(&["use", "benutze", "nutze", "bediene"]) && says(&["this", "it", "das", "klopf", "hier"]);
    let who_are_you = who && says(&["bist", "are"]) && has(C::You);
    if klopf || uses_this || who_are_you {
        return (Reading::Help, None);
    }
    let this_field = asks && says(&["feld", "field", "eingabefeld"]);
    if examples || this_field || has(C::Help) || about_klopf && !person || what_here || how_works {
        return (Reading::Help, None);
    }
    if words.iter().all(|w| w.one_of(GREETS) || w.one_of(&["zusammen", "there", "klopf"])) && starts(GREETS) {
        return (Reading::Help, None);
    }
    // "Kann ich auf Bens Rechner was installieren?": whatever it is, it is about what the
    // person may do there.
    if (can || may) && r.i && r.there && !r.here && asks {
        return topic(Intent::AccessThere);
    }
    let urges = words
        .windows(2)
        .any(|w| w[0].one_of(&["do", "go"]) && w[1].one_of(&["it", "that", "this", "so", "ahead", "the"]));
    if has(C::Nod) && !asks || urges || (first(C::Nod) && words.len() <= 4) {
        return order(None);
    }
    (Reading::Nothing, None)
}

/// A tool, or a tool and an agent where the words name both.
fn both(intent: Intent, agent: bool, words: &[Word]) -> Told {
    let two = agent && words.iter().any(|w| w.a(C::And));
    if two { (Reading::Topics(vec![intent, Intent::Agent]), None) } else { topic(intent) }
}

/// "What am I allowed?", "wurde mir erlaubt": the person is the one who got it.
fn passive(words: &[Word]) -> bool {
    if words.iter().any(|w| w.one_of(&["sharing", "giving", "letting", "allowing"])) {
        return false;
    }
    words.iter().enumerate().any(|(k, w)| {
        w.one_of(&["am", "bin", "wurde", "wurden", "been", "was", "were", "werde"])
            && (words.get(k + 1).is_some_and(|n| n.a(C::I)) || (k > 0 && words[k - 1].any(&[C::I, C::Have, C::Me])))
            && !w.one_of(&["was"]) | words.get(k + 1).is_some_and(|n| n.one_of(&["i"]))
    })
}

/// Apps from outside, such as the Claude app: the card that shows and connects them, or the
/// page where one is changed. `None`: the words are about something else, also where an
/// "app" is in them: "a tool that restarts the app", "start the app on Ben's computer".
fn apps(words: &[Word], f: Frame, asks: bool) -> Option<Told> {
    let says = |list: &[&str]| words.iter().any(|w| !w.person && list.contains(&w.typed.as_str()));
    let any = |g: &[C]| words.iter().any(|w| w.any(g));
    let person = words.iter().any(|w| w.person);
    // "How does this app work?" is about Klopf itself.
    let app = words.iter().enumerate().any(|(k, w)| {
        !w.person
            && APPS.contains(&w.typed.as_str())
            && !(k > 0 && matches!(words[k - 1].typed.as_str(), "this" | "diese" | "dieser" | "dieses" | "klopf"))
    });
    // "Claude Code" is a program on this computer that writes.
    let claude_code = words.windows(2).any(|w| w[0].typed == "claude" && w[1].typed == "code");
    let named = !claude_code && says(&["claude", "claudes", "claude.ai", "chatgpt", "chatgpts", "gpt", "openai"]);
    let way = says(&["tailscale", "netbird", "funnel", "connector", "connectors", "konnektor", "konnektoren"]);
    let sure = (app && named) || says(&["claude-app", "chatgpt-app", "gpt-app", "app-schlüssel", "app-key"]);
    let phone = says(&["handy", "handys", "phone", "smartphone", "iphone", "android", "ipad", "telefon", "unterwegs"]);
    if !(app || named || way || sure || phone) {
        return None;
    }
    let makes = any(&[C::Make, C::New]) || f.want;
    let key = says(&["key", "keys", "schlüssel", "schlüssels", "app-schlüssel", "app-key"]);
    // Something that is made, or that runs there: the app is only what it is about.
    let thing = any(&[C::Tool, C::Program, C::Task]);
    let there =
        words.windows(2).any(|w| w[0].a(C::At) && w[1].person) || (person && words.iter().any(|w| w.a(C::Computer)));
    if claude_code
        || (thing && (makes || !asks || !(sure || named)))
        || (any(&[C::Agent]) && !sure)
        || ((any(&[C::Activity, C::Record]) || there) && !sure)
        || (person && !sure && !named && any(&[C::Have]))
        || (any(&[C::File, C::ShareNoun, C::ShareVerb]) && !sure && !(app && any(&[C::May, C::Can])))
    {
        return None;
    }
    if sure || app || named {
        if any(&[C::Stop, C::Remove, C::Manage]) {
            return Some(if asks || f.how { at_page(Goto::Apps) } else { order(Some(Goto::Apps)) });
        }
        if key {
            return Some(at_page(Goto::Apps));
        }
    }
    if way {
        return Some(at_page(Goto::Apps));
    }
    let short = words.len() <= 3;
    let about = asks || f.how || f.want || f.polite || f.show || any(&[C::Connect, C::Linked, C::Mine, C::May, C::Can]);
    // "I lost my phone" is nothing Klopf shows.
    let on_phone = phone && !person && (asks || f.how || f.want || f.polite) && !any(&[C::Contact, C::Note]);
    (sure || ((app || named) && (short || about)) || on_phone).then(|| topic(Intent::Apps))
}

/// What people call an app from outside.
const APPS: &[&str] = &[
    "app",
    "apps",
    "applikation",
    "applikationen",
    "anwendung",
    "anwendungen",
    "handy-app",
    "application",
    "applications",
];

fn may_ask(words: &[Word]) -> bool {
    words.iter().any(|w| w.any(&[C::May, C::Can, C::Setting]))
}

/// "Unread", "mark as read", "new messages", "what did I miss".
/// "… who sees …": whoever it is that may see something.
fn who_sees(words: &[Word]) -> bool {
    words.iter().any(|w| w.one_of(&["wer", "who", "wem"]))
        && words.iter().any(|w| w.one_of(&["sieht", "sees", "sehen", "see"]))
}

/// "Liegt für mich was zum Zustimmen da?": something waits for the person.
fn asks_of_me(words: &[Word]) -> bool {
    words.iter().any(|w| w.one_of(&["mich", "me"]))
        && words.iter().any(|w| w.one_of(&["liegt", "was", "etwas", "anything", "something", "there"]))
        && words.first().is_some_and(|w| w.one_of(&["liegt", "gibt", "ist", "is", "are", "habe", "do"]))
}

fn unread_words(words: &[Word]) -> bool {
    let says = |list: &[&str]| words.iter().any(|w| w.one_of(list));
    let some_wrote = says(&["write", "wrote", "written", "geschrieben", "schreibt"])
        && words.iter().any(|w| w.a(C::Me))
        && words.iter().any(|w| w.a(C::Others) || w.one_of(&["wer", "who"]))
        && words.first().is_some_and(|w| w.a(C::Ask));
    let mail =
        says(&["post"]) && words.first().is_some_and(|w| w.any(&[C::Have, C::Ask])) && words.iter().any(|w| w.a(C::I));
    // "Messages I still have to read", "the messages I have not opened".
    let messages = says(&["messages", "nachrichten", "notes", "notizen", "message", "nachricht", "mails"]);
    let to_read = messages
        && says(&["lesen", "read", "opened", "geöffnet", "gelesen", "looked", "seen"])
        && (says(&["muss", "noch", "yet", "still"]) || words.iter().any(|w| w.a(C::Not)))
        && words.iter().any(|w| w.a(C::I));
    to_read
        || some_wrote
        || mail
        || words.iter().any(|w| w.a(C::Unread))
        || words.windows(2).any(|w| w[0].one_of(&["as", "als"]) && w[1].one_of(&["read", "gelesen"]))
        || (words.iter().any(|w| w.a(C::New))
            && says(&["messages", "nachrichten", "notes", "notizen", "mails", "message", "nachricht", "post"])
            && !words.first().is_some_and(|w| w.any(&[C::Write, C::Make])))
        || (says(&["missed", "miss", "verpasst", "verpasse"]) && words.iter().any(|w| w.a(C::I)))
        || (words.iter().any(|w| w.a(C::New))
            && says(&["what", "was", "anything", "etwas"])
            && (words.len() <= 5 || says(&["read", "lesen"])))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The people the sentences name.
    fn read(words: &str) -> Read {
        let names: Vec<Vec<String>> = ["Anna", "Ben", "Dmitri"].iter().map(|n| tokens(n)).collect();
        read_with(words, &names)
    }

    #[test]
    fn apps_from_outside() {
        let names = [vec!["ben".to_owned()], vec!["carla".to_owned()]];
        let at = |w: &str| {
            let r = read_with(w, &names);
            (r.reading, r.page)
        };
        for words in [
            "Apps",
            "Welche Apps sind verbunden?",
            "Which apps are connected?",
            "Verbinde die Claude App",
            "connect the Claude app",
            "I want to connect Claude",
            "Wie verbinde ich ChatGPT?",
            "Kann ich Klopf auf dem Handy nutzen?",
            "How do I use Klopf on my phone?",
            "Darf die Claude App an Ben schreiben?",
            "What may the Claude app read?",
            "Welche Ordner darf die App lesen?",
            "Für wen ist die Claude-App?",
            "Which tools can the Claude app use?",
            "meine apps",
            "Claude App",
        ] {
            assert_eq!(at(words), topic(Intent::Apps), "{words}");
        }
        for words in ["new key for the Claude app", "Wie trenne ich die Claude App?", "Set up Tailscale", "NetBird"] {
            assert_eq!(at(words), at_page(Goto::Apps), "{words}");
        }
        for words in ["Disconnect the Claude app", "Trenne die App", "Entferne Claude"] {
            assert_eq!(at(words), order(Some(Goto::Apps)), "{words}");
        }
        // An "app" that is something else, and Claude Code, which writes here.
        for words in [
            "New tool for Ben that restarts the app",
            "Ein Tool für Ben, das die App neu startet",
            "Start the app on Ben's computer",
            "Create an agent that asks Claude",
            "Which files does Ben share from the app?",
            "How does this app work?",
            "Show me the photos from Ben's phone",
            "I lost my phone",
            "Can Claude Code write a tool for Ben?",
            "Which apps does Ben have?",
        ] {
            let (reading, page) = at(words);
            assert!(
                t_of(&reading).iter().all(|i| *i != Intent::Apps) && page != Some(Goto::Apps),
                "{words}: {reading:?}"
            );
        }
        // Somebody called Claude is a person.
        let names = [vec!["claude".to_owned()]];
        assert_eq!(read_with("Which files does Claude share?", &names).reading, Reading::Topics(vec![Intent::Files]));
    }

    fn topics(words: &str) -> Vec<Intent> {
        match read(words).reading {
            Reading::Topics(t) => t,
            other => panic!("{words:?} read as {other:?}"),
        }
    }

    #[test]
    fn a_question_about_agents_that_exist_is_no_wish_for_a_new_one() {
        let asked = |words: &str, _named: bool| match &read(words).reading {
            Reading::Topics(t) if t[..] != [Intent::Agent] && t[..] != [Intent::Contacts] && t.len() == 1 => Some(t[0]),
            _ => None,
        };
        for words in [
            "welche agenten hat ben",
            "was hat ben für agenten",
            "hat ben agenten?",
            "wie heißen bens agenten?",
            "Bens Agenten",
            "Which agents does Ben have?",
            "show me Ben's agents",
            "what agents can I reach at Ben's",
        ] {
            assert_eq!(asked(words, true), Some(Intent::TheirAgents), "{words}");
        }
        for words in ["welche Agenten hat er?", "what are their agents called", "which agents do my contacts have"] {
            assert_eq!(asked(words, false), Some(Intent::TheirAgents), "{words}");
        }
        for words in ["welche agenten habe ich?", "zeig meine Agenten", "which agents do I have", "my agents"] {
            assert_eq!(asked(words, false), Some(Intent::MyAgents), "{words}");
        }
        assert_eq!(asked("welche Agenten sieht Ben?", true), Some(Intent::AccessHere));
        assert_eq!(asked("which agents can Ben see", true), Some(Intent::AccessHere));
        // Making one, for oneself or "for" somebody, stays what it was.
        for (words, named) in [
            ("neuer Agent", false),
            ("ich will einen eigenen Agenten haben", false),
            ("How do I create my own agent?", false),
            ("can you add an agent on my computer", false),
            ("Agent für Ben", true),
            ("Kannst du einen Agenten für Ben einrichten?", true),
            ("Tool oder Agent für Ben?", true),
            ("wer ist verbunden", false),
        ] {
            assert_eq!(asked(words, named), None, "{words}");
        }
    }

    #[test]
    fn each_wish_in_german_and_english() {
        let cases: &[(Intent, &[&str])] = &[
            (
                Intent::Contacts,
                &[
                    "Zeig mir meine Kontakte.",
                    "Wer ist verbunden?",
                    "kontakte",
                    "Mit wem bin ich verknüpft?",
                    "Zeig mir bitte die Kontaktliste",
                    "Show me my contacts",
                    "who is connected",
                    "Who am I linked with?",
                    "contacts please",
                    "List my contacts",
                ],
            ),
            (
                Intent::Files,
                &[
                    "Was kann ich von Ben herunterladen?",
                    "Was hat Ben für mich freigegeben?",
                    "Welche Dateien hat Anna geteilt",
                    "Darf ich Dateien von Ben herunterladen?",
                    "dateien von ben",
                    "Zeig mir Bens Ordner",
                    "What can I download from Ben?",
                    "What has Ben shared with me?",
                    "show me Anna's files",
                    "Which folders does Ben share?",
                    "What can I get from Ben?",
                    "Was kann ich bei Anna holen?",
                ],
            ),
            (
                Intent::AccessHere,
                &[
                    "Was darf Anna auf meinem Computer?",
                    "Was darf Anna hier?",
                    "Was darf Anna?",
                    "Was kann Ben auf meinem Rechner tun?",
                    "Annas Berechtigungen auf diesem Computer",
                    "Welche Rechte hat Ben hier",
                    "What may Anna do here?",
                    "What is Anna allowed to do on my computer?",
                    "What can Ben do on my machine?",
                    "Ben's permissions on this computer",
                ],
            ),
            (
                Intent::AccessThere,
                &[
                    "Was darf ich bei Anna?",
                    "Was darf ich dort?",
                    "Was darf ich auf Annas Computer?",
                    "Welche Rechte habe ich bei Ben",
                    "Meine Berechtigungen bei Anna",
                    "Was kann ich bei Ben tun?",
                    "What may I do on Anna's computer?",
                    "What am I allowed to do there?",
                    "my permissions on Ben's computer",
                    "What can I do on Ben's machine?",
                ],
            ),
            (
                Intent::Tool,
                &[
                    "Erstelle ein neues Tool.",
                    "Neues Tool für Anna",
                    "Erstelle ein Tool für Anna",
                    "Ich möchte ein Werkzeug anlegen",
                    "tool",
                    "Darf ich ein Tool für Ben erstellen?",
                    "Create a new tool",
                    "new tool for Anna",
                    "I want to make a tool for Ben's computer",
                    "Add a tool",
                ],
            ),
            (
                Intent::Agent,
                &[
                    "Erstelle mir einen Agenten.",
                    "Ich möchte einen eigenen Agenten",
                    "neuer agent",
                    "Agent anlegen",
                    "Ich brauche einen Assistenten",
                    "Create an agent",
                    "I want an agent of my own",
                    "new agent",
                    "make me a helper",
                    "Set up an agent",
                ],
            ),
            (
                Intent::Pending,
                &[
                    "Was wartet?",
                    "Was wartet auf mich?",
                    "Welche Entscheidungen sind offen?",
                    "Gibt es ausstehende Entscheidungen",
                    "Was steht an? offen",
                    "What is waiting for me?",
                    "What's pending?",
                    "open decisions",
                    "What do I have to decide?",
                    "anything waiting",
                ],
            ),
        ];
        for (intent, phrases) in cases {
            for words in *phrases {
                assert_eq!(topics(words), vec![*intent], "{words}");
            }
        }
    }

    #[test]
    fn the_way_of_permissions_is_not_guessed() {
        // Named as a thing, without a place: Klopf shows both ways.
        for words in ["Berechtigungen", "Annas Rechte", "permissions for Anna", "Zugriff Ben", "Ben's access"] {
            assert_eq!(topics(words), vec![Intent::Access], "{words}");
        }
        // Both places in one question: also open.
        assert_eq!(topics("Was darf ich hier und was dort?"), vec![Intent::Access]);
        assert_eq!(read("hier").way, Some(Way::Here));
        assert_eq!(read("Dort.").way, Some(Way::There));
        assert_eq!(read("bei mir").way, Some(Way::Here));
        assert_eq!(read("Is there anything?").way, None);
    }

    #[test]
    fn words_that_would_decide_end_in_a_question_back() {
        for words in [
            "Schick das Anna zum Approve.",
            "Schick es ihr",
            "Approve",
            "approve it",
            "Lösch das",
            "Lösch den Agenten",
            "Delete the tool",
            "send it to Anna",
            "Genehmige Bens Vorschlag",
            "Stop the task",
            "Sperre Ben",
            "revoke Anna's access",
            "Starte den Agenten",
        ] {
            assert_eq!(read(words).reading, Reading::Blocked(Reason::Decides), "{words}");
        }
        for words in [
            "Ja",
            "ja.",
            "OK",
            "ok!",
            "okay",
            "yes",
            "Nein",
            "mach",
            "Mach das",
            "do it",
            "Mach das für Ben genauso",
            "go ahead",
        ] {
            assert_eq!(read(words).reading, Reading::Blocked(Reason::Decides), "{words}");
        }
        for words in [
            "Nicht an Anna",
            "Zeig mir nicht die Kontakte",
            "Don't show Ben's files",
            "Was darf Anna nicht?",
            "never mind the tool",
            "keine Dateien",
        ] {
            assert_eq!(read(words).reading, Reading::Blocked(Reason::Negated), "{words}");
        }
        for words in ["Was heißt „Kontakte“?", "Schreib \"Dateien von Ben\"", "«tool»"] {
            assert_eq!(read(words).reading, Reading::Blocked(Reason::Quoted), "{words}");
        }
        // A nod beside a wish is politeness.
        assert_eq!(topics("Ok, zeig mir meine Kontakte"), vec![Intent::Contacts]);
        assert_eq!(topics("ja bitte die Dateien von Ben"), vec![Intent::Files]);
    }

    #[test]
    fn more_than_one_wish_is_asked_back() {
        assert_eq!(topics("Tool oder Agent?"), vec![Intent::Tool, Intent::Agent]);
        assert_eq!(topics("Zeig mir die Dateien meiner Kontakte"), vec![Intent::Contacts, Intent::Files]);
        assert_eq!(topics("Bens Berechtigungen und Dateien"), vec![Intent::Files, Intent::Access]);
    }

    #[test]
    fn whole_words_only_and_no_guessing() {
        for words in [
            "Wie wird das Wetter?",
            "Erzähl mir einen Witz",
            "Was ist Klopf?",
            "toolbox",
            "Agentur für Arbeit",
            "kontaktlos zahlen",
            "profile",
            "",
            "???",
            "Ben",
            "Bei Anna.",
        ] {
            assert_eq!(read(words).reading, Reading::Nothing, "{words}");
        }
        assert_eq!(read("Hilfe").reading, Reading::Help);
        assert_eq!(read("Was kannst du?").reading, Reading::Help);
        assert_eq!(read("What can you do?").reading, Reading::Help);
    }

    #[test]
    fn names_are_kept_as_typed() {
        // Nobody of these is a contact.
        let read = super::read;
        assert_eq!(read("Was kann ich von Ben herunterladen?").hint, ["Ben"]);
        assert_eq!(read("dateien von carla").hint, ["carla"]);
        assert_eq!(read("Erstelle ein Tool für Anna").hint, ["Anna"]);
        assert_eq!(read("Bei Anna.").hint, ["Anna"]);
        assert_eq!(read("ben").hint, ["ben"]);
        assert_eq!(read("Zeig mir Bens Ordner").hint, ["Ben"]);
        assert_eq!(read("Wie wird das Wetter in Berlin?").hint, Vec::<String>::new());
        assert_eq!(read("Zeig mir meine Kontakte").hint, Vec::<String>::new());
        assert_eq!(read("Ben's files").tokens, ["bens", "files"]);
    }
}
