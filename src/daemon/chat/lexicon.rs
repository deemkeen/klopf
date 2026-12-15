//! The words "Ask Klopf" knows, German and English, in groups: what a word can be about,
//! what it does, and whom it stands for. A word may be in more than one group. The reading
//! itself is in [`super::words`]; here is nothing but the list.

use std::{collections::HashMap, sync::LazyLock};

/// What a word can stand for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum C {
    // Things.
    File,
    ShareNoun,
    Right,
    Tool,
    Tools,
    Program,
    Agent,
    Agents,
    Task,
    Contact,
    Waiting,
    Request,
    Unread,
    Note,
    Invite,
    Record,
    Activity,
    Setting,
    Computer,
    Side,
    Stuff,
    // Doing.
    Load,
    Get,
    ShareVerb,
    Give,
    Let,
    May,
    Reach,
    Run,
    Ran,
    Make,
    New,
    Exists,
    Decide,
    Answer,
    Stop,
    Remove,
    Manage,
    Change,
    Write,
    Connect,
    Linked,
    Check,
    // Asking and talking.
    Not,
    Nod,
    Ask,
    Which,
    Show,
    Can,
    Do,
    Help,
    Open,
    Here,
    There,
    At,
    From,
    To,
    On,
    And,
    I,
    Me,
    Mine,
    This,
    You,
    TheyWho,
    TheyWhom,
    Theirs,
    Others,
    Have,
    Passive,
    How,
    Want,
    Filler,
}

const WORDS: &[(C, &str)] = &[
    (
        C::File,
        "daten data scans datei dateien file files ordner ordnern ordners folder folders verzeichnis verzeichnisse verzeichnissen \
         directory directories dokument dokumente dokumenten document documents docs doc unterlagen pdf pdfs foto fotos \
         photo photos bild bilder bildern picture pictures pics image images video videos tabelle tabellen spreadsheet \
         spreadsheets archiv archive datensätze",
    ),
    (C::ShareNoun, "freigabe freigaben shares sharings"),
    (
        C::Right,
        "berechtigung berechtigungen permission permissions recht rechte rechten rights zugriff zugriffe access \
         erlaubnis erlaubnisse zugang zugänge befugnis befugnisse privilege privileges privilegien clearance \
         authorization authorizations",
    ),
    (C::Tool, "tool tools werkzeug werkzeuge werkzeugen"),
    (
        C::Tools,
        "tools werkzeuge werkzeugen programs programme programmen commands befehle befehlen scripts skripte skripten",
    ),
    (
        C::Program,
        "program programs programm programme programmen command commands befehl befehle befehlen script scripts skript \
         skripte skripten",
    ),
    (C::Agent, "bots agent agenten agents assistent assistenten assistant assistants helfer helper helpers bot bots"),
    (C::Agents, "agenten agents assistants assistenten helpers bots"),
    (C::Task, "job jobs aufgabenliste taskliste todoliste task tasks aufgabe aufgaben auftrag aufträge aufträgen"),
    (
        C::Contact,
        "netz netzwerk network kontakt kontakte kontakten kontaktliste adressbuch contact contacts leute leuten people personen verbindungen \
         verbindung connections connection",
    ),
    (
        C::Waiting,
        "wartet warten waits waiting wait pending ausstehend ausstehende ausstehenden ausstehendes entscheidung \
         entscheidungen decision decisions entscheiden decide todo todos anstehend anstehende anstehenden ansteht \
         anstehen unerledigt unerledigte unerledigtes unerledigten unresolved undecided outstanding offen offene \
         offenen offenes offener unanswered unbeantwortet unbeantwortete unbeantworteten anliegt",
    ),
    (C::Request, "anfrage anfragen request requests vorschlag vorschläge vorschlägen proposal proposals"),
    (
        C::Unread,
        "ungeöffnet ungeöffnete ungeöffneten unopened unread ungelesen ungelesene ungelesenen ungelesenes ungelesener",
    ),
    (
        C::Note,
        "post note notes notiz notizen message messages nachricht nachrichten mail mails text zeile zeilen line lines \
         bescheid",
    ),
    (
        C::Invite,
        "invite invites invitation invitations inviting einladung einladungen einladen einlade einlädt einladungslink \
         koppeln kopplung pair pairing",
    ),
    (
        C::Record,
        "record records protokoll protokolle protokollen aufzeichnung aufzeichnungen audit log logs logbuch toolbox",
    ),
    (C::Activity, "activity activities aktivität aktivitäten verlauf history chatverlauf nachrichtenverlauf"),
    (
        C::Setting,
        "rechnername rechnernamen gerätename gerätenamen computername computernamen datenschutz privacy update updates einstellen settings setting einstellung einstellungen address adresse notices notification notifications \
         benachrichtigung benachrichtigungen mitteilungen hinweise konfiguration configuration preferences",
    ),
    (
        C::Computer,
        "computer computern computers rechner rechnern mac macs pc pcs laptop laptops gerät geräte geräten machine \
         machines device devices server notebook maschine maschinen kiste box system",
    ),
    (C::Side, "place platz side seite end"),
    (C::Stuff, "sachen zeug stuff things dinge material materials"),
    (
        C::Load,
        "herunterladen runterladen downloaden download downloads downloading downloadable herunterlade runterlade \
         heruntergeladen runtergeladen downloaded",
    ),
    (
        C::Get,
        "get hol hole holen abholen bekommen bekomme kriegen kriege krieg laden lade grab pull fetch pick nehmen saugen \
         ziehen mitnehmen",
    ),
    (
        C::ShareVerb,
        "share sharing shared shares teile teil teilt teilst teilen geteilt geteilte geteilten geteiltes freigegeben \
         freigegebene freigegebenen freigegebenes freigeben freigebe freigibt freigeteilt bereitgestellt bereitstellt \
         bereitgelegt hingelegt reingestellt unshare",
    ),
    (
        C::Give,
        "released release given erlaubt erlaube erlauben erlaubst allowed allow allows allowing given gave give gives giving gegeben gibt gib \
         gab gebe geben gibst granted grant grants gewährt gewähre gewähren eingeräumt einräumen permitted permit \
         permits gestattet gestatte gestatten erteilt erteile erteilen vergeben hand handed handing zugelassen freigeschaltet \
         freischalten authorized authorised approved genehmigt genehmigte genehmigten",
    ),
    (C::Let, "let lets lässt lasse lass lassen letting"),
    (
        C::May,
        "darf darfst dürfen dürfte darfs may allowed erlaubt permitted gestattet berechtigt befugt cleared entitled \
         authorized authorised",
    ),
    (
        C::Reach,
        "kommt look rankommen drankommen rankommen rankäme reingucken zugreifen zugreift sehen sieht see sees seeing einsehen einsieht anschauen reinschauen schauen gucken lesen \
         read reads access reach touch touching öffnen open opens view use uses nutzen nutzt benutzen benutzt verwenden \
         verwendet erreichen erreicht rankommen rankommt drankommen rankomme",
    ),
    (
        C::Run,
        "run runs running execute executes executing ausführen ausführe führe start starts starte starten startest use \
         uses using benutze benutzen nutze nutzen verwende verwenden launch launches invoke trigger call aufrufen \
         aufrufe laufen läuft anwerfen anstoßen anstossen auslösen auslöse fire kick loslaufen einsetzen",
    ),
    (
        C::Ran,
        "ran executed ausgeführt gelaufen lief liefen gestartet started launched used benutzt genutzt verwendet \
         aufgerufen passiert happened gemacht getan done",
    ),
    (
        C::Make,
        "machen create creating erstelle erstellen erstell erstellt make making build building baue bauen bau gebaut anlegen \
         lege leg angelegt anlege propose proposing vorschlagen vorschlage schlag schlage beantragen einrichten \
         einrichte richte setup set develop entwickeln entwickle schreib schreibe schreiben write writing hinzufügen \
         add adding machen mach basteln bastel programmieren programmiere zusammenstellen spin",
    ),
    (
        C::New,
        "new neu neue neues neuen neuer another weiteres weiteren weiterer eigenen eigener own zusätzliches additional",
    ),
    (
        C::Exists,
        "existing exists exist bestehende bestehendes bestehenden vorhanden vorhandene vorhandenes vorhandenen \
         available verfügbar verfügbare verfügbaren approved genehmigte genehmigtes genehmigten genehmigt installed \
         installiert installierte installierten already schon bereits freigeschaltet freigeschaltete",
    ),
    (
        C::Decide,
        "approve genehmige genehmigen akzeptiere akzeptieren accept annehmen ablehnen lehne lehn decline deny reject \
         send sende senden schick schicke schicken abschicken absenden confirm bestätige bestätigen submit publish \
         zustimmen zulassen",
    ),
    (
        C::Answer,
        "absegnen unterschreiben sign freigeben ablehnen genehmigen annehmen bestätigen approve decline accept confirm reject deny answer \
         beantworten reply antworten respond entscheiden decide antwort approval zustimmung attention ok okay \
         genehmigung bestätigung freigabe yes ja zustimmen absegnen review prüfen",
    ),
    (
        C::Stop,
        "anhalten anhalte stop stops stopping stopp stoppe stoppen beende beenden ende cancel abbrechen brich end aufhören pause \
         pausiere pausieren kill halt quit",
    ),
    (
        C::Remove,
        "werfen zurückziehen undo rückgängig zurücknehmen lösch lösche löschen delete deleting remove removing entferne entfernen entfern wegmachen wegnehmen weg nimm \
         entziehe entziehen entzieh revoke widerrufe widerrufen widerruf drop wirf rauswerfen rausschmeißen kick \
         kündige kündigen trenne trennen unlink disconnect away",
    ),
    (
        C::Manage,
        "block blocken blockier blockiere blockieren unblock lock unlock sperre sperren sperr entsperren entsperre \
         nickname spitzname spitznamen rename umbenennen umbenenne benenne verify verifizieren verifiziere pin \
         überprüfen",
    ),
    (
        C::Change,
        "change changes changing ändern ändere änder edit editing bearbeiten bearbeite anpassen passe rename umbenennen \
         hide hiding verstecken verstecke verberge verbergen ausblenden unsichtbar invisible hidden sichtbar visible \
         konfigurieren configure deaktivieren deaktiviere disable turn ausschalten schalte aktivieren activate enable \
         umstellen update aktualisieren adjust",
    ),
    (
        C::Write,
        "write writing schreib schreibe schreiben send sende senden schick schicke schicken verfassen tippen drop leave",
    ),
    (
        C::Connect,
        "connect connecting verbinden verbinde link linking verknüpfen verknüpfe vernetzen koppeln kopple add \
         hinzufügen aufnehmen",
    ),
    (C::Linked, "verbunden verknüpft connected linked verlinkt gekoppelt paired vernetzt hooked"),
    (C::Check, "check überprüfen"),
    (
        C::Not,
        "nicht kein keine keinen keinem keiner keins nie niemals nichts nix not never dont doesnt didnt wont cant havent \
         hasnt hadnt wasnt werent wouldnt couldnt cannot shouldnt isnt arent nothing without ohne none",
    ),
    (
        C::Nod,
        "agree ja jo jep jawohl yes yep yeah ok okay oke k nein nö no nope klar sure mach machs los weiter genauso ebenso \
         same gut fine passt einverstanden agreed proceed continue dasselbe",
    ),
    (
        C::Ask,
        "muss müssen anything anyone anybody somebody jemand was what whats welche welcher welches welchen welchem which wem wen wer who whom whos whose wessen wie how darf \
         dürfen kann kannst können can could is ist hat hab habe haben has have does do did wo where gibt gibts are sind \
         worauf woran wofür wieviel wieviele any may worüber läuft laufen warten wartet liegt liegen steht teilt teile \
         dürften darfst lässt",
    ),
    (
        C::Which,
        "welche welcher welchen welches which was what whats viele many liste list heißen heissen names namen called \
         gibt gibts there übersicht overview wer who",
    ),
    (C::Show, "zeig zeige zeigen show tell sag sage nenn nenne list liste display anzeigen auflisten"),
    (C::Can, "kann kannst können könnte can could"),
    (C::Do, "tun machen do anstellen mache macht doing anything alles"),
    (C::Help, "explain erklären erkläre erklär hilfe help hilf"),
    (C::Open, "open"),
    (C::Here, "hier here"),
    (C::There, "hers ihres seins dort drüben dorthin"),
    (C::At, "bei beim at"),
    (C::From, "from von vom by"),
    (C::To, "to an for für with mit"),
    (C::On, "on auf over in of an am"),
    (C::And, "und and oder or sowie plus"),
    (C::I, "ich i wir we"),
    (C::Me, "mir me mich uns us"),
    (C::Mine, "my mein meine meinen meinem meiner meines mine unser unsere unseren unserem our"),
    (C::This, "diesem dieser diesen this"),
    (C::You, "du you klopf ihr"),
    (C::TheyWho, "er sie he she they"),
    (C::TheyWhom, "ihm ihr ihnen him her them"),
    (C::Theirs, "his her their ihrem ihrer ihren ihre ihr seinem seinen seiner seine sein deren dessen"),
    (
        C::Others,
        "other others jemandem anderem anderen andere others everyone everybody anyone anybody someone somebody jemand jemanden jeder alle niemand \
         nobody colleagues kollegen kolleginnen team freunde friends",
    ),
    (C::Have, "habe hab haben hat has have had hatte got holds hold besitzt"),
    (C::Passive, "am bin werde wurde wurden been was were get got"),
    (C::How, "wie how"),
    (
        C::Want,
        "will möchte mag wollte würde want wanna wants need needs brauche brauch bräuchte benötige hätte like love",
    ),
    (
        C::Filler,
        "else sondern eintippen too nachschauen nachsehen angucken einblenden checken durchsehen place mehr zeigt der die den des dem das ein eine einen einem einer eines nen ne auf zu zum zur im in und oder bitte allen \
         alles mal gerade denn eigentlich so noch aus möglich gern gerne he she they a the these those and or please all \
         now currently there would should id about some something etwas öffne gesagt ansehen anzeigen be bin sein werden \
         wird soll sollen sollte muss must one einmal hallo hi hey moin servus danke thanks thank then dann also auch \
         just nur yours deine dein your its that this it es if ob whether thing ding sache possible da über per via into \
         out raus rein hin ab bis seit since until heute today jetzt gerad aktuell momentan überhaupt actually really \
         wirklich everything anything what wheres hows ive youre theyre hes shes go ahead pls plz mich sich selbst \
         self wann when warum why wieso weshalb welch as als than any anyone sehr very ganz quite kurz quick quickly \
         schnell maybe vielleicht still yet noch immer always again wieder nochmal back zurück on off aus an up down \
         right links left first second third erste ersten zweite zweiten letzte letzten last next nächste between \
         zwischen while during nach after before vor bevor unter under letting only einfach simply order reicht contract \
         contracts contrast because weil dass daß damit gonna gotta let's overall exactly genau know wissen weiß weißt \
         kennen kenne find finde finden look looking ask fragen frage question questions fragen say saying says sagen \
         heißt means mean here at for to of",
    ),
];

static TABLE: LazyLock<HashMap<&'static str, Vec<C>>> = LazyLock::new(|| {
    let mut table: HashMap<&'static str, Vec<C>> = HashMap::new();
    for (class, words) in WORDS {
        for word in words.split_whitespace() {
            table.entry(word).or_default().push(*class);
        }
    }
    table
});

/// The groups a word is in; none for a word Klopf does not know.
pub fn classes(word: &str) -> &'static [C] {
    TABLE.get(word).map(Vec::as_slice).unwrap_or_default()
}

/// Nouns at the end of a German compound that say what it is: "Dockerwerkzeug" is a tool.
const ENDS: &[&str] = &[
    "werkzeug",
    "werkzeuge",
    "programm",
    "programme",
    "skript",
    "skripte",
    "ordner",
    "dateien",
    "datei",
    "dokumente",
    "freigabe",
    "freigaben",
    "berechtigung",
    "berechtigungen",
    "rechte",
    "rechten",
    "aufgabe",
    "aufgaben",
    "agent",
    "agenten",
    "kontakte",
    "anfrage",
    "anfragen",
    "nachricht",
    "nachrichten",
    "einstellungen",
    "tool",
    "tools",
    "rechner",
    "computer",
];

/// Groups whose words are worth mending when one letter is wrong.
const MENDED: &[C] = &[
    C::File,
    C::ShareNoun,
    C::Right,
    C::Tool,
    C::Program,
    C::Agent,
    C::Task,
    C::Contact,
    C::Waiting,
    C::Request,
    C::Unread,
    C::Note,
    C::Invite,
    C::Record,
    C::Activity,
    C::Setting,
    C::Computer,
    C::Load,
    C::ShareVerb,
    C::May,
    C::Linked,
    C::Make,
    C::Which,
];

/// The word Klopf knows that this one stands for: itself, the noun a German compound ends
/// with, or the one word that differs by one slip of the fingers. `None` for all others.
pub fn known_as(word: &str) -> Option<&'static str> {
    if let Some((known, _)) = TABLE.get_key_value(word) {
        return Some(known);
    }
    // "Agentenübersicht", "Aufgabenliste": the first part says of what.
    for list in ["übersicht", "liste"] {
        if let Some((known, _)) = word.strip_suffix(list).and_then(|rest| TABLE.get_key_value(rest)) {
            return Some(known);
        }
    }
    if let Some(end) = ENDS.iter().find(|end| word.strip_suffix(**end).is_some_and(|rest| rest.chars().count() >= 3)) {
        return Some(end);
    }
    let long = word.chars().count();
    if long < 5 {
        return None;
    }
    let first = word.chars().next();
    let mut close: Vec<&'static str> = TABLE
        .iter()
        .filter(|(known, classes)| {
            known.chars().next() == first
                && known.chars().count() >= 5
                && known.chars().count().abs_diff(long) <= 1
                && classes.iter().any(|c| MENDED.contains(c))
                && one_slip(word, known)
        })
        .map(|(known, _)| *known)
        .collect();
    // Two words that both fit, such as a singular and a plural: the first by the alphabet,
    // so that the same slip always reads the same.
    close.sort_unstable();
    close.first().copied()
}

/// Whether it is a German compound that ends with a word Klopf knows: never a name.
pub fn is_compound(word: &str) -> bool {
    classes(word).is_empty()
        && known_as(word).is_some_and(|known| word.len() > known.len() + 2 && word.ends_with(known))
}

/// Whether one letter too many, too few or wrong, or two swapped, turn `a` into `b`.
fn one_slip(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[same..], &b[same..]);
    match (a, b) {
        ([x, y, ra @ ..], [z, w, rb @ ..]) if x == w && y == z && ra == rb => true,
        ([_, ra @ ..], [_, rb @ ..]) if ra == rb => true,
        ([_, ra @ ..], _) if ra == b => true,
        (_, [_, rb @ ..]) if rb == a => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slip_a_compound_and_a_strange_word() {
        for (word, want) in [
            ("dateien", Some("dateien")),
            ("dateein", Some("dateien")),
            ("berechtigungn", Some("berechtigung")),
            ("permisions", Some("permissions")),
            ("folers", Some("folders")),
            ("projektordner", Some("ordner")),
            ("backupwerkzeug", Some("werkzeug")),
            ("zugriffsrechte", Some("rechte")),
            ("wetter", None),
            ("kontaktlos", None),
            ("profile", None),
            ("kürbis", None),
            ("contract", Some("contract")),
        ] {
            assert_eq!(known_as(word), want, "{word}");
        }
        assert!(classes("contract").contains(&C::Filler) && !classes("contract").contains(&C::Contact));
    }
}
