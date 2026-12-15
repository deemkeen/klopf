//! Reading typed words (CHAT-SPEC, C2): a small, closed set of local rules for German and
//! English. No AI program runs, and nothing leaves this computer.
//!
//! The rules work on whole words, never on parts of words, and they do not guess. Words
//! that would decide something ("yes", "send it", "approve"), a "not", quoted words and
//! more than one wish all end in a question back. What comes out is at most what the person
//! wants to *see*; no reading sends, approves, fetches or changes anything.

use super::Intent;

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
    /// Every word, lower case, without marks around it and without apostrophes.
    pub tokens: Vec<String>,
    /// Words that may name someone, as typed: what follows "von", "for" and the like, and
    /// words no rule knows that begin with a capital.
    pub hint: Vec<String>,
    /// "here" or "there", when the words say one of them and not the other.
    pub way: Option<Way>,
}

const QUOTES: [char; 9] = ['"', '„', '“', '”', '«', '»', '‹', '›', '‚'];

const NOT: &[&str] = &[
    "nicht", "kein", "keine", "keinen", "keinem", "keiner", "nie", "niemals", "nichts", "not", "never", "dont",
    "doesnt", "didnt", "wont", "cant", "havent", "hasnt", "hadnt", "wasnt", "werent", "wouldnt", "couldnt", "cannot",
    "shouldnt", "isnt", "arent", "nothing",
];

/// Words that would decide, send, delete, end or start something.
const DECIDES: &[&str] = &[
    "approve",
    "approved",
    "genehmige",
    "genehmigen",
    "genehmigt",
    "akzeptiere",
    "akzeptieren",
    "accept",
    "annehmen",
    "ablehnen",
    "lehne",
    "decline",
    "deny",
    "reject",
    "send",
    "sende",
    "senden",
    "schick",
    "schicke",
    "schicken",
    "abschicken",
    "absenden",
    "lösch",
    "lösche",
    "löschen",
    "delete",
    "remove",
    "entferne",
    "entfernen",
    "widerrufe",
    "widerrufen",
    "revoke",
    "entziehe",
    "entziehen",
    "entzieh",
    "stop",
    "stopp",
    "stoppe",
    "stoppen",
    "beende",
    "beenden",
    "sperre",
    "sperren",
    "sperr",
    "lock",
    "block",
    "blockiere",
    "blockieren",
    "execute",
    "ausführen",
    "führe",
    "starte",
    "starten",
    "run",
    "confirm",
    "bestätige",
    "bestätigen",
    "cancel",
    "abbrechen",
    "brich",
    "weg",
    "wegmachen",
    "trenne",
    "trennen",
    "unlink",
    "disconnect",
    "kick",
    "drop",
    "wirf",
    "kill",
    "kündige",
    "kündigen",
    "widerruf",
    "pause",
    "pausiere",
    "resume",
    "submit",
    "publish",
    "freigeben",
    "frei",
];

/// Words that agree, refuse or urge. With a wish beside them they are polite; without one
/// they would decide, and Klopf does not take them.
const NODS: &[&str] = &[
    "ja",
    "jo",
    "jep",
    "jawohl",
    "yes",
    "yep",
    "yeah",
    "ok",
    "okay",
    "oke",
    "k",
    "nein",
    "nö",
    "no",
    "nope",
    "klar",
    "sure",
    "mach",
    "machs",
    "los",
    "weiter",
    "genauso",
    "ebenso",
    "same",
    "gut",
    "fine",
    "passt",
    "einverstanden",
    "agreed",
    "proceed",
    "continue",
];
/// "do it", "go ahead".
const URGE: &[&str] = &["do", "go"];
const URGED: &[&str] = &["it", "that", "this", "so", "ahead"];

const CONTACTS: &[&str] = &[
    "kontakt",
    "kontakte",
    "kontakten",
    "kontaktliste",
    "contact",
    "contacts",
    "verbunden",
    "verknüpft",
    "connected",
    "linked",
    "leute",
    "people",
    "verbindungen",
    "connections",
    "verlinkt",
    "gekoppelt",
    "paired",
    "vernetzt",
];
const FILES: &[&str] = &[
    "datei",
    "dateien",
    "file",
    "files",
    "ordner",
    "ordnern",
    "folder",
    "folders",
    "herunterladen",
    "runterladen",
    "download",
    "downloads",
    "downloaden",
    "freigegeben",
    "freigabe",
    "freigaben",
    "geteilt",
    "teilt",
    "shared",
    "shares",
    "share",
    "dokument",
    "dokumente",
    "documents",
    "document",
    "sharing",
    "teilen",
    "ordners",
    "teile",
];
/// Count for files only when nothing else is asked.
const FILES_WEAK: &[&str] =
    &["get", "hol", "hole", "holen", "bekommen", "bekomme", "kriegen", "laden", "lade", "grab", "pull"];
/// "may", as the verb of a question about permissions. It is weaker than a thing named in
/// the same words: "May I download files from Ben?" asks for files.
const MAY: &[&str] = &[
    "darf",
    "darfst",
    "dürfen",
    "may",
    "allowed",
    "erlaubt",
    "erlaubst",
    "permitted",
    "gestattet",
    "berechtigt",
    "befugt",
    "dürfte",
    "darfs",
];
const RIGHTS: &[&str] = &[
    "berechtigung",
    "berechtigungen",
    "permission",
    "permissions",
    "recht",
    "rechte",
    "rechten",
    "rights",
    "zugriff",
    "zugriffe",
    "access",
    "erlaubnis",
    "erlaubnisse",
];
const TOOL: &[&str] = &["tool", "tools", "werkzeug", "werkzeuge"];
/// What runs on a computer and is not called a tool.
const PROGRAM: &[&str] = &["program", "programs", "programm", "programme", "command", "commands", "befehl", "befehle"];
/// Doing something that is there: "run the tool", "das Werkzeug benutzen".
const RUNS: &[&str] = &[
    "run",
    "runs",
    "execute",
    "ausführen",
    "ausfuehren",
    "führe",
    "starte",
    "starten",
    "start",
    "use",
    "benutze",
    "benutzen",
    "nutze",
    "nutzen",
    "verwende",
    "verwenden",
    "launch",
    "invoke",
    "aufrufen",
];
/// "The existing tool", "ein genehmigtes Werkzeug": one that is there.
const EXISTING: &[&str] = &[
    "existing",
    "bestehende",
    "bestehendes",
    "bestehenden",
    "vorhandene",
    "vorhandenes",
    "vorhandenen",
    "approved",
    "genehmigte",
    "genehmigtes",
    "genehmigten",
    "available",
    "verfügbare",
    "verfügbaren",
];
/// A tool that is made is not one that is used.
const MAKES: &[&str] = &[
    "new",
    "neu",
    "neue",
    "neues",
    "neuen",
    "create",
    "erstelle",
    "erstellen",
    "make",
    "build",
    "baue",
    "bauen",
    "anlegen",
    "write",
    "schreibe",
    "schreiben",
    "propose",
    "vorschlagen",
];
const TASKS: &[&str] = &["task", "tasks", "aufgabe", "aufgaben"];
/// "Unread messages", "ungelesene Nachrichten"; "mark as read" is told by its two words.
const UNREAD: &[&str] = &["unread", "ungelesen", "ungelesene", "ungelesenen", "ungelesenes"];
const AS: &[&str] = &["as", "als"];
const READ: &[&str] = &["read", "gelesen"];
const AGENT: &[&str] =
    &["agent", "agenten", "agents", "assistent", "assistenten", "assistant", "helfer", "helper", "bot"];
const PENDING: &[&str] = &[
    "wartet",
    "warten",
    "waits",
    "waiting",
    "pending",
    "ausstehend",
    "ausstehende",
    "ausstehenden",
    "offen",
    "entscheidung",
    "entscheidungen",
    "decision",
    "decisions",
    "entscheiden",
    "decide",
    "todo",
    "todos",
    "anstehend",
    "ansteht",
    "anstehen",
    "offene",
    "offenen",
    "offenes",
    "offener",
];
const HELP: &[&str] = &["hilfe", "help", "hilf"];

const CAN: &[&str] = &["kann", "kannst", "können", "könnte", "can", "could"];
const DOES: &[&str] = &["tun", "machen", "do", "anstellen"];
const YOU: &[&str] = &["du", "you", "klopf"];
const I: &[&str] = &["ich", "i"];
const MINE: &[&str] = &["my", "mein", "meine", "meinen", "meinem", "meiner"];
const THIS: &[&str] = &["diesem", "dieser", "diesen", "this"];
const COMPUTER: &[&str] =
    &["computer", "rechner", "mac", "pc", "laptop", "gerät", "machine", "device", "server", "notebook", "maschine"];
const HERE: &[&str] = &["hier", "here"];
const THERE: &[&str] = &["dort", "there", "drüben"];
/// After these a name may follow.
const BEFORE_NAME: &[&str] =
    &["von", "vom", "bei", "beim", "für", "an", "mit", "from", "at", "for", "of", "on", "with", "to", "by"];
/// Words that carry no wish and name nobody.
const FILLER: &[&str] = &[
    "was",
    "wer",
    "wem",
    "wen",
    "wie",
    "wo",
    "welche",
    "welcher",
    "welches",
    "welchen",
    "wessen",
    "zeig",
    "zeige",
    "zeigen",
    "mir",
    "mich",
    "uns",
    "sie",
    "er",
    "ihm",
    "ihr",
    "ist",
    "sind",
    "hat",
    "haben",
    "habe",
    "gibt",
    "der",
    "die",
    "den",
    "des",
    "ein",
    "eine",
    "einen",
    "einem",
    "einer",
    "neu",
    "neue",
    "neues",
    "neuen",
    "neuer",
    "erstelle",
    "erstellen",
    "erstell",
    "anlegen",
    "lege",
    "leg",
    "auf",
    "zu",
    "zum",
    "zur",
    "im",
    "in",
    "und",
    "oder",
    "bitte",
    "alle",
    "allen",
    "alles",
    "mal",
    "gerade",
    "denn",
    "eigentlich",
    "so",
    "noch",
    "schon",
    "aus",
    "liste",
    "list",
    "übersicht",
    "overview",
    "möchte",
    "will",
    "würde",
    "gern",
    "gerne",
    "brauche",
    "eigenen",
    "eigener",
    "eigene",
    "eigenes",
    "own",
    "what",
    "who",
    "whom",
    "whose",
    "which",
    "how",
    "where",
    "show",
    "see",
    "me",
    "us",
    "he",
    "she",
    "they",
    "them",
    "him",
    "her",
    "is",
    "are",
    "am",
    "has",
    "have",
    "does",
    "did",
    "the",
    "a",
    "new",
    "create",
    "make",
    "add",
    "build",
    "set",
    "up",
    "and",
    "or",
    "please",
    "all",
    "now",
    "currently",
    "there",
    "would",
    "like",
    "want",
    "need",
    "id",
    "im",
    "about",
    "any",
    "some",
    "something",
    "etwas",
    "öffne",
    "öffnen",
    "tell",
    "sag",
    "sage",
    "give",
    "gib",
    "look",
    "view",
    "ansehen",
    "anzeigen",
    "sehen",
    "be",
    "been",
    "bin",
    "sein",
    "werden",
    "wird",
    "soll",
    "sollte",
    "should",
    "let",
    "lass",
    "one",
    "einmal",
    "hallo",
    "hi",
    "hey",
    "danke",
    "thanks",
    "thank",
    "then",
    "dann",
    "also",
    "auch",
    "just",
    "nur",
    "mine",
    "yours",
    "deine",
    "dein",
    "your",
    "its",
    "their",
    "seine",
    "ihre",
    "seinen",
    "ihren",
    "man",
    "wir",
    "we",
    "if",
    "ob",
    "whether",
    "stuff",
    "things",
    "sachen",
    "dinge",
    "thing",
    "ding",
    "sache",
    "available",
    "verfügbar",
    "möglich",
    "possible",
    "da",
    "über",
    "per",
    "via",
    "into",
    "out",
    "raus",
    "rein",
    "her",
    "hin",
    "ab",
    "bis",
    "seit",
    "since",
    "until",
    "heute",
    "today",
    "jetzt",
    "gerad",
    "aktuell",
    "momentan",
    "eigentlich",
    "überhaupt",
    "actually",
    "really",
    "wirklich",
    "alles",
    "everything",
    "anything",
    "jemand",
    "someone",
    "anyone",
    "niemand",
    "nobody",
    "everyone",
    "jeder",
    "whats",
    "wheres",
    "whos",
    "hows",
    "ive",
    "youre",
    "theyre",
    "hes",
    "shes",
    "it",
    "es",
    "das",
    "that",
    "this",
    "go",
    "ahead",
    "dem",
];

/// Verbs of letting: in a question they ask what is allowed, otherwise they would allow.
const GRANTS: &[&str] = &["erlaube", "erlauben", "allow", "allows", "gestatte", "gestatten", "permit", "permits"];
/// How a question begins.
const ASKS: &[&str] = &[
    "was", "what", "whats", "welche", "welcher", "welches", "welchen", "which", "wem", "wen", "wer", "who", "whom",
    "wie", "how", "darf", "dürfen", "kann", "kannst", "können", "can", "could", "is", "ist", "hat", "has", "have",
    "does", "do", "did", "wo", "where", "gibt", "are", "sind", "zeig", "zeige", "show", "tell", "sag",
];
/// As the first word: "Share my folder with Ben" would give something away.
const SHARE: &[&str] = &["share", "teile", "teil", "freigeben"];
const WHO: &[&str] = &["wer", "who", "wem", "whom", "whos"];
const LIST: &[&str] = &["liste", "list"];
const OPEN: &[&str] = &["open"];
const ANSWER: &[&str] = &["answer", "antwort", "approval", "zustimmung", "attention", "ok", "okay", "reply"];
const ME: &[&str] = &["mir", "me"];
/// "What has Ben let me do …?"
const LET: &[&str] = &["let", "lets", "lässt", "lasse"];
const SHOW: &[&str] = &["zeig", "zeige", "zeigen", "show", "tell", "sag", "sage"];
const SIDE: &[&str] = &["side", "seite", "end"];
const THEIRS: &[&str] =
    &["his", "her", "their", "ihrem", "ihrer", "ihren", "ihr", "seinem", "seinen", "seiner", "sein", "deren", "dessen"];

/// Having let or given: "What have I allowed Anna?", "What did Ben give me?".
const GAVE: &[&str] = &[
    "erlaubt",
    "allowed",
    "given",
    "gave",
    "give",
    "gegeben",
    "gibt",
    "gab",
    "gebe",
    "granted",
    "grant",
    "gewährt",
    "eingeräumt",
    "permitted",
    "gestattet",
];
/// "What am I allowed?": the person is the one who may.
const AM: &[&str] = &["am", "bin", "werde", "wurde", "been"];
/// Verbs of answering a proposal. In a question about oneself they ask what waits.
const ANSWERS: &[&str] = &[
    "freigeben",
    "ablehnen",
    "genehmigen",
    "annehmen",
    "bestätigen",
    "approve",
    "decline",
    "accept",
    "confirm",
    "reject",
    "deny",
    "answer",
    "beantworten",
    "reply",
    "antworten",
    "respond",
    "entscheiden",
    "decide",
];
/// Before "open" as in "open requests".
const BEFORE_OPEN: &[&str] = &[
    "have", "habe", "hab", "gibt", "gibts", "are", "any", "noch", "meine", "my", "alle", "all", "welche", "which",
    "the", "die", "still", "es",
];

/// After "open": "open questions", "open requests".
const OPEN_WHAT: &[&str] = &[
    "questions",
    "requests",
    "items",
    "points",
    "issues",
    "fragen",
    "anfragen",
    "punkte",
    "tasks",
    "aufgaben",
    "proposals",
    "vorschläge",
];
const FROM: &[&str] = &["from", "von", "vom"];

/// Asking for a list of agents: "which", "show", "what are they called".
const WHICH: &[&str] = &[
    "welche", "welcher", "welchen", "which", "was", "what", "whats", "viele", "many", "zeig", "zeige", "show", "list",
    "liste", "heißen", "heissen", "names", "namen", "called", "gibt", "there",
];
/// Making an agent, beyond [`MAKES`].
const SETS_UP: &[&str] = &["einrichten", "richte", "set", "add", "hinzufügen", "setup", "eigenen", "own"];
const THEY: &[&str] = &["er", "sie", "he", "she", "they"];
const FOR: &[&str] = &["für", "for"];

/// Which agents the words ask about: [`Intent::TheirAgents`] for a contact's,
/// [`Intent::MyAgents`] for the person's own, [`Intent::AccessHere`] for "Which agents does
/// Ben see?", since who sees what is a permission. `None` where they name no agent, or make
/// one. `named` says whether a contact's name stands in the words.
pub fn agents_asked(tokens: &[String], named: bool) -> Option<Intent> {
    let has = |list: &[&str]| tokens.iter().any(|t| is(list, t));
    if !has(AGENT) || has(TOOL) || has(MAKES) || has(SETS_UP) {
        return None;
    }
    let asks = tokens.iter().any(|t| is(ASKS, t)) || has(WHICH);
    let several = tokens.iter().any(|t| t == "agenten" || t == "agents");
    let theirs = named || has(THEIRS) || has(THEY) || has(CONTACTS);
    if theirs && (asks || (several && !has(FOR))) {
        let sees = has(&["sieht", "sees"]) || (has(&["see", "sehen"]) && !says_mine(tokens));
        return Some(if named && sees { Intent::AccessHere } else { Intent::TheirAgents });
    }
    let i_have = tokens.windows(2).any(|w| is(&["habe", "hab"], &w[0]) && w[1] == "ich");
    let mine = several && has(MINE);
    (!theirs && (has(WHICH) || i_have || mine)).then_some(Intent::MyAgents)
}

/// "I", "my": the words are about the person.
pub fn says_mine(tokens: &[String]) -> bool {
    tokens.iter().any(|t| is(I, t) || is(MINE, t))
}

fn is(list: &[&str], word: &str) -> bool {
    list.contains(&word)
}

/// A word without the marks around it, and without apostrophes: "Ben's," gives "Bens".
fn bare(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric()).chars().filter(|c| !matches!(c, '\'' | '’' | '`' | '´')).collect()
}

pub fn read(words: &str) -> Read {
    // "I'm" is "I am" and "I've" is "I have": without their apostrophe they would read as
    // other words.
    let mut typed: Vec<String> = vec![];
    for raw in words.split_whitespace() {
        let word = bare(raw);
        let rest = match word.to_lowercase().as_str() {
            _ if !raw.contains(['\'', '’']) => None,
            "im" => Some("am"),
            "ive" => Some("have"),
            "id" => Some("would"),
            "ill" => Some("will"),
            _ => None,
        };
        match rest {
            Some(rest) => typed.extend(["I".to_owned(), rest.to_owned()]),
            None if !word.is_empty() => typed.push(word),
            None => {}
        }
    }
    let tokens: Vec<String> = typed.iter().map(|w| w.to_lowercase()).collect();
    let has = |list: &[&str]| tokens.iter().any(|t| is(list, t));
    let pair = |first: &[&str], second: &[&str]| tokens.windows(2).any(|w| is(first, &w[0]) && is(second, &w[1]));
    let first = |list: &[&str]| tokens.first().is_some_and(|t| is(list, t));
    let last = |list: &[&str]| tokens.last().is_some_and(|t| is(list, t));

    // What a rule knows, so that the rest can name someone.
    let known = |t: &str| {
        [
            NOT,
            DECIDES,
            GRANTS,
            NODS,
            URGED,
            CONTACTS,
            FILES,
            FILES_WEAK,
            MAY,
            RIGHTS,
            TOOL,
            AGENT,
            PENDING,
            HELP,
            CAN,
            DOES,
            YOU,
            I,
            MINE,
            THIS,
            THEIRS,
            COMPUTER,
            HERE,
            THERE,
            BEFORE_NAME,
            FILLER,
            ASKS,
            SHARE,
            WHO,
            LIST,
            OPEN,
            ANSWER,
            ME,
            LET,
            SHOW,
            SIDE,
            GAVE,
            AM,
            BEFORE_OPEN,
            ANSWERS,
            OPEN_WHAT,
            FROM,
        ]
        .iter()
        .any(|list| is(list, t))
    };
    let mut hint = vec![];
    for (i, t) in tokens.iter().enumerate() {
        if known(t) || t.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        // In a sentence only what follows "von", "for" and the like may be a name: German
        // writes every noun with a capital, so a capital says nothing.
        let after_before_name = i > 0 && is(BEFORE_NAME, &tokens[i - 1]);
        if after_before_name || tokens.len() <= 3 {
            hint.push(typed[i].clone());
        }
    }

    // Which way: "here" is this computer, "there" is theirs.
    //
    // Who gave: "What have I allowed Anna?" is about this computer, "What am I allowed?" and
    // "What did Ben give me?" are about theirs.
    let gave = has(GAVE) || has(GRANTS);
    let i_gave = has(I) && gave && !has(AM) && !has(ME);
    let here = has(HERE)
        || pair(MINE, COMPUTER)
        || pair(THIS, COMPUTER)
        || pair(MINE, SIDE)
        || tokens.windows(2).any(|w| w[0] == "bei" && w[1] == "mir")
        || i_gave;
    // "Annas Computer", "Ben's machine", "at Ben's", "der Rechner von Anna": someone's.
    let someones = tokens.windows(2).any(|w| {
        (is(COMPUTER, &w[1]) && w[0].ends_with('s') && !known(&w[0]))
            || (w[0] == "at" && !known(&w[1]))
            || (is(COMPUTER, &w[0]) && matches!(w[1].as_str(), "von" | "vom" | "of"))
    });
    let at_theirs = tokens.windows(2).any(|w| (w[0] == "bei" || w[0] == "beim") && w[1] != "mir" && w[1] != "uns");
    let there = tokens.iter().any(|t| is(THERE, t) && t != "there")
        || english_there(&tokens)
        || pair(THEIRS, COMPUTER)
        || someones
        || at_theirs;
    // Without a place: the person asks about themself, "What may I …?", "my permissions",
    // "What has Anna allowed me?". "Show me …" and "Give me …" are not that.
    let show_me = pair(SHOW, ME) || first(&["give", "gib"]);
    let about_me = (has(I) && !i_gave) || pair(MINE, RIGHTS) || (has(ME) && (has(MAY) || gave) && !show_me);
    let way = match (here, there) {
        (true, false) => Some(Way::Here),
        (false, true) => Some(Way::There),
        (false, false) if about_me => Some(Way::There),
        _ => None,
    };

    // "What do I allow Anna?" asks; "Allow Anna …" would decide.
    // The question word may come after a "So," or a "Hey,".
    let asks = tokens.iter().take(3).any(|t| is(ASKS, t));
    // "What do I still have to approve?" asks what waits. Any other order in the words, such
    // as "send" or "delete", and it stays an order.
    let asks_what_waits = asks && has(I) && has(ANSWERS) && tokens.iter().all(|t| !is(DECIDES, t) || is(ANSWERS, t));
    let reading = if words.contains(QUOTES) {
        Reading::Blocked(Reason::Quoted)
    } else if has(NOT) {
        Reading::Blocked(Reason::Negated)
    } else if asks_what_waits {
        Reading::Topics(vec![Intent::Pending])
    } else if has(UNREAD) || pair(AS, READ) {
        // "Mark activities as read" marks nothing: the card has the button.
        Reading::Topics(vec![Intent::Unread])
    } else if (has(TOOL) || has(PROGRAM)) && (has(RUNS) || has(EXISTING)) && !has(MAKES) {
        // "Run the docker tool at Ben's", "can I execute an existing program?": the card of
        // what can be done there, where the button is. The words run nothing.
        Reading::Topics(vec![Intent::Use])
    } else if has(DECIDES) || (has(GRANTS) && !asks) || first(SHARE) {
        Reading::Blocked(Reason::Decides)
    } else {
        let mut topics = vec![];
        if has(TASKS) {
            topics.push(Intent::Tasks);
        }
        if has(CONTACTS) || (has(WHO) && has(LIST)) {
            topics.push(Intent::Contacts);
        }
        if has(FILES) {
            topics.push(Intent::Files);
        }
        if has(RIGHTS) {
            topics.push(Intent::Access);
        }
        if has(TOOL) {
            topics.push(Intent::Tool);
        }
        if has(AGENT) {
            topics.push(Intent::Agent);
        }
        // "What is open?", "anything open", "do I have open requests": there "open" is no verb.
        if has(PENDING) || last(OPEN) || pair(BEFORE_OPEN, OPEN) || pair(OPEN, OPEN_WHAT) || pair(MINE, ANSWER) {
            topics.push(Intent::Pending);
        }
        // "What may my contacts do here?" asks for permissions; of whom, Klopf asks back.
        if topics == [Intent::Contacts] && has(MAY) {
            topics = vec![Intent::Access];
        }
        if topics.is_empty() {
            let may = has(MAY) || has(GRANTS) || (asks && pair(LET, ME) && has(DOES));
            // "What can you do?" asks about Klopf. "Could you show me what …" does not.
            if has(HELP) || (has(YOU) && has(CAN) && !may && !has(SHOW)) {
                return Read { reading: Reading::Help, tokens, hint, way };
            }
            // A question with "may" asks for permissions, and so does "What can Anna do on
            // my computer?". "What can I do?" alone asks nothing Klopf knows.
            if may || (has(CAN) && has(DOES) && (there || (here && !has(I)))) {
                topics.push(Intent::Access);
            } else if has(FILES_WEAK) && (there || has(FROM)) {
                topics.push(Intent::Files);
            }
        }
        // Permissions get their way. "What may Anna do?" is about this computer: Anna is the
        // one who may. Named as a thing ("Anna's permissions") the way stays open.
        for t in &mut topics {
            if *t == Intent::Access {
                *t = match way {
                    Some(Way::Here) => Intent::AccessHere,
                    Some(Way::There) => Intent::AccessThere,
                    None if !has(RIGHTS) && !(here && there) => Intent::AccessHere,
                    None => Intent::Access,
                };
            }
        }
        if !topics.is_empty() {
            Reading::Topics(topics)
        } else if has(NODS) || pair(URGE, URGED) {
            // A nod without a wish, such as "ok", "mach das" or "do it".
            Reading::Blocked(Reason::Decides)
        } else {
            Reading::Nothing
        }
    };
    Read { reading, tokens, hint, way }
}

/// "there" as a place ("What may I do there?"), not as in "is there".
fn english_there(tokens: &[String]) -> bool {
    tokens
        .iter()
        .enumerate()
        .any(|(i, t)| t == "there" && !(i > 0 && matches!(tokens[i - 1].as_str(), "is" | "are" | "was" | "were")))
        && !tokens
            .windows(2)
            .any(|w| w[0] == "there" && matches!(w[1].as_str(), "is" | "are" | "a" | "any" | "anything"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn topics(words: &str) -> Vec<Intent> {
        match read(words).reading {
            Reading::Topics(t) => t,
            other => panic!("{words:?} read as {other:?}"),
        }
    }

    #[test]
    fn a_question_about_agents_that_exist_is_no_wish_for_a_new_one() {
        let asked = |words: &str, named: bool| agents_asked(&read(words).tokens, named);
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
        assert_eq!(read("Was kann ich von Ben herunterladen?").hint, ["Ben"]);
        assert_eq!(read("dateien von carla").hint, ["carla"]);
        assert_eq!(read("Erstelle ein Tool für Anna").hint, ["Anna"]);
        assert_eq!(read("Bei Anna.").hint, ["Anna"]);
        assert_eq!(read("ben").hint, ["ben"]);
        assert_eq!(read("Zeig mir Bens Ordner").hint, Vec::<String>::new());
        assert_eq!(read("Wie wird das Wetter in Berlin?").hint, Vec::<String>::new());
        assert_eq!(read("Zeig mir meine Kontakte").hint, Vec::<String>::new());
        assert_eq!(read("Ben's files").tokens, ["bens", "files"]);
    }
}
