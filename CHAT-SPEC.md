# Klopf Chat – „Was möchtest du tun?“

**Zielbranch:** `chatdev` · **Basis:** Klopf 0.7.1 (`2376583` auf `main`) · **Stand:** 14. Dezember 2026, Nachträge vom 15. Dezember 2026 in den Abschnitten 11 bis 16

**Status:** Build-Spec für eine optionale 0.8-Preview. Keine Release-Zusage. C0 bis C9 sind auf `chatdev` gebaut (Stand 15. Dezember 2026), dazu die Nachträge in den Abschnitten 11 bis 16. C10 ist in anderer Form gemacht (Abschnitt 15); der Vergleich durch Nutzer ist offen. Die Unterhaltung mit Klopf ist die Startseite (Abschnitt 16). Was die Seite genau tut, steht in [SPEC-UI](klopf-ui/SPEC-UI.md), U12 und U14.

> Der Mensch beschreibt sein Vorhaben. Klopf zeigt die passende Oberfläche. Der Mensch entscheidet.

## 1. Was sich für den Nutzer ändert

Ben muss nicht wissen, wo er ein Tool anlegt, wie Klopf einen Vorschlag nennt oder welche Seite Anna öffnen muss. Er schreibt „Erstelle ein neues Tool“, bekommt die echte Eingabemaske im Gespräch und kann mit „Schick das Anna zum Approve“ bis zur Versandbestätigung gelangen. Anna bekommt die Entscheidung in **ihrer Unterhaltung mit Ben**. Fragt sie anschließend Klopf „Was kann ich von Ben herunterladen?“, erscheint dort eine private Dateiansicht, keine Nachricht an Ben.

Der Chat ist der kürzeste Weg zur passenden Funktion, nicht der einzige Weg. Ein Klick auf „Ordner“ bleibt ein Klick. Große Listen, Programme und Protokolle behalten ihre vollständigen Ansichten. Wer keine KI installiert hat, kann dieselben Kernaufgaben mit Karten und Formularen erledigen.

**Erfolg heißt:** Neue Nutzer finden eine Funktion ohne Anleitung, wissen vor jeder Entscheidung, wer was erhält, und kommen nach einer Unterbrechung wieder zu ihrer Arbeit zurück. Ein längerer Chat ist kein Erfolgskriterium.

## 2. Geltungsbereich und bestehende Verträge

Diese Spec ergänzt [SPEC-UI](klopf-ui/SPEC-UI.md), [SPEC-WRITE](SPEC-WRITE.md), [SPEC-TASKS](SPEC-TASKS.md), [Stage 2](SPEC-STAGE2.md) und [Stage 3](SPEC-STAGE3.md). Maßgeblich für die vorhandenen Abläufe sind die [Referenz](docs/reference.md), die Tests und die Regeln in [AGENTS.md](AGENTS.md).

Nur eine Annahme der UI-Spec ändert sich in der Preview: Klopfs eigene Unterhaltung darf Freitext **verstehen**. „Free text never decides“ bleibt verbindlich. Das bisherige Notizfeld interpretiert weiterhin keine Befehle.

| Stufe | In dieser Stufe fertig | Noch nicht versprechen |
| --- | --- | --- |
| **Prototyp C0–C3** | Ein privater Einstieg, fünf Anliegen, lokale Erkennung, echte Karten, gezielte Übergabe an vorhandene Seiten | Freie KI-Interpretation, beliebige Folgefragen, durchgehend eingebettete Bearbeitung |
| **Preview C4–C7** | Optionale Sprachhilfe, Tool und Agent im Chat, Rückfragen, Kontaktkontext, Unterbrechen und Fortsetzen | Vollständiger Chatverlauf über Neustarts, Ersatz aller Unterseiten |
| **Release-Kandidat C8–C10** | Nach Neustarts korrekter Zustand, Onboarding, barrierearme Bedienung, Browser- und Nutzertests | Allgemeiner KI-Chatbot, autonome Aufträge, beliebig viele parallele Vorhaben |

Kein neues P2P-Protokoll, keine neue Berechtigung, keine zusätzliche öffentliche API, keine neuen CLI- oder MCP-Aktionen. Kein Frontend-Rewrite, eigener Modellserver, Sprachassistent oder dauerhaftes KI-Gedächtnis. Keine automatische Testausführung von Skripten. Eine isolierte Ausführungsumgebung wäre ein eigenes Projekt.

## 3. Die fünf Abnahmeszenarien

> Seit dem Nachtrag in Abschnitt 11 kommen zwei Wege hinzu: F „Werkzeug benutzen“ und G „Aufgaben“. Abschnitt 12 ergänzt H „Ungelesenes“ und I „Agenten“.

Für Tests zwei isolierte Instanzen mit fiktiven Kontakten und Beispieldaten verwenden. Ben und Anna bezeichnen Rollen, nicht bestimmte Konten. Gegenproben zusätzlich mit gleichnamigen Kontakten und einem nicht erreichbaren Rechner. Keine echten Kontakte, privaten Dateien oder kostenpflichtigen KI-Läufe in automatisierten Tests.

### A. „Zeig mir meine Kontakte.“

Klopf zeigt eine `ContactCard` mit den bestehenden Namen, Geräten, offenen Entscheidungen und der letzten bekannten Erreichbarkeit. „Ben · zuletzt erreicht um 10:05“ ist eine Beobachtung, „Ben ist online“ keine gesicherte Tatsache. Auswahl öffnet das Gespräch, ohne zu schreiben. Bei null Kontakten erklärt die Karte den nächsten Schritt und verlinkt die bestehende Verbindungsführung. Keine Einladung wird erzeugt.

### B. „Was kann ich von Ben herunterladen?“

Klopf löst Ben eindeutig auf und zeigt **Bens Freigaben an mich**, nicht meine Freigaben an Ben. In der Karte stehen Ordner, Ablaufdatum und bei geöffnetem Ordner die tatsächlich verfügbaren Dateien. Auf dem Mobilgerät darf die Karte den ganzen Bildschirm einnehmen. Beim Zurückkehren bleiben Gespräch, Ordner und Fokus erhalten.

```text
Anna → Klopf    Was kann ich von Ben herunterladen?
Klopf           Ben · Bürorechner  /  Berichte  /  November
                bestellungen.csv      42 KB   [Holen]
                wochenbericht.pdf    824 KB   [Holen]
                [Ordner wechseln]             [Größer öffnen]
Anna → Klopf    Nur die CSV.
Klopf           bestellungen.csv von Ben · Berichte/November
                [Datei holen]                 [Abbrechen]
```

Die Frage zeigt zunächst die lokal bekannten Freigaben. Die Person öffnet den gewünschten Ordner für die reguläre Abfrage der Dateiliste beim Gegenüber. Eine Liste ist kein Download. Gibt es zwei CSV-Dateien, fragt Klopf nach. Bei leerer Liste, fehlender Freigabe oder nicht erreichbarem Rechner zeigt es unterschiedliche Zustände. Eine fehlgeschlagene Abfrage ist kein leerer Ordner.

Erst „Holen“ startet den vorhandenen Abruf. Benötigt er Zustimmung, zeigt die Karte das tatsächliche Warten auf Ben. Erfolg, Ablehnung, Fehler, erneuter Versuch, „Im Ordner anzeigen“ und Beleg folgen dem bestehenden Dateiablauf. Eine abgelaufene Freigabe macht alte Abrufknöpfe ungültig. Nie auf eine andere gleichnamige Datei ausweichen.

### C. „Was darf Anna auf meinem Computer?“

Eine `PermissionCard` nennt Kontakt **und Gerät** und unterscheidet: freigegebene Ordner mit Laufzeit, sichtbare Agenten, wer sie starten darf, jederzeit erlaubte Lesevorgänge, aktive Aufgaben und genehmigte, derzeit nicht ausführbare Werkzeuge. Nur vorhandene Tatsachen zeigen; für Einzelheiten direkt zur passenden Stelle in der Kontaktansicht führen.

„Was darf **ich bei Anna**?“ ist die Gegenrichtung. Sie zeigt meine Möglichkeiten auf Annas Computer, nicht Annas Rechte hier. Bei unklarer Richtung: „Was Anna hier darf“ oder „Was du bei Anna darfst“. Entzug oder Änderung ist kein Nebeneffekt einer Frage. Ist eine aktuelle Abfrage bei Anna nötig, diese als solche kenntlich machen und über den vorhandenen Öffnen-/Aktualisieren-Weg anstoßen.

### D. „Erstelle ein neues Tool“ → „Schick das Anna zum Approve“

**Ben, private Unterhaltung mit Klopf:**

```text
Ben       Erstelle ein neues Tool.
Klopf     [Neuer Entwurf]
          Was soll der Computer tun? [________________________]
          Auf wessen Computer?       [Kontakt auswählen]
          [Selbst schreiben]         [Mit KI entwerfen …]
Ben       Bestellungen der letzten Woche zusammenfassen.
Klopf     Auf wessen Computer soll das laufen?  [Anna] [Carla]
Ben       Bei Anna.
Klopf     Anna · Office Mac · Entwurf, noch nicht gesendet
          [Selbst schreiben] [Mit Claude Code schreiben] […]
Ben       Nimm noch den Vergleich zur Vorwoche mit rein.
Klopf     Änderung am Entwurf für Anna · Office Mac
          [Änderung ansehen] [Mit Claude Code überarbeiten]
Ben       Schick das Anna zum Approve.
Klopf     [Gesamten Vorschlag prüfen · Anna · Office Mac]
          [An Anna senden] [Weiter bearbeiten] [Abbrechen]
```

Die Kurzform lässt Klicks aus: Das Schreiben bzw. Überarbeiten durch ein KI-Programm startet **nur** mit dem benannten Button. Ohne bisherigen KI-Entwurf ändert der Nachsatz zunächst nur die gewünschte Beschreibung im Formular. Der Nutzer kann jederzeit zwischen Text und Formular wechseln; beide zeigen denselben Bearbeitungsstand.

1. Solange die Zielperson fehlt, bleiben Beschreibung und offene Fragen lokaler Eingabestand. Den Entwurf nicht einem geratenen Kontakt zuordnen. Für „Erstelle ein Tool für Anna“ den bekannten Kontakt vorbelegen. Gleichnamige Geräte erfordern eine Auswahl.
2. Vor der Bearbeitung den vorhandenen Zugang zu „Work on …“ prüfen. Fehlende PIN-Prüfung, alte Gegenstelle, noch unbekannte Möglichkeiten und nicht erlaubte Vorschläge unterscheiden. Keine Voraussetzung stillschweigend herstellen.
3. Einen bereits vorhandenen Entwurf für Anna anzeigen, nicht ersetzen. Die `ToolDraftCard` nutzt die bestehenden Felder für Beschreibung, Werte, Programm und Annahmen. Herkunft sowie manuelle Änderungen bleiben sichtbar. Bei Änderungen oder Löschungen die automatisch vorgeschlagene Aufgabe mit Laufzeit wie heute offen anzeigen. Der Wochenbericht ist ein Beispiel; Datenquelle und Auswertung müssen vorhanden sein, Klopf besitzt keine Shop-Integration.
4. Vor Versand **alle** Teile des bestehenden Kontaktentwurfs nennen, nicht nur das gerade besprochene Tool. Enthält er weitere Teile, fragt Klopf, ob der Nutzer alles ansehen oder den Entwurf bearbeiten will. Kein stiller Teilversand. Zielwechsel ist kein Verschieben des Entwurfs. Erst ein gültiger Klick auf „An Anna senden“ übergibt genau die überprüfte Fassung an den vorhandenen Versandweg.
5. Der Status folgt der Realität: Entwurf, wartet auf Zustellung, zugestellt/Entscheidung offen, angenommen, abgelehnt oder nicht mehr aktuell. „Zugestellt“ ist weder „Genehmigt“ noch „Ausgeführt“. Keine Erfolgsmeldung aus Modelltext.

**Anna, Gespräch mit Ben:** Die vorhandene `ApprovalCard` bleibt dort, wo der Vorschlag eingeht. Im privaten Klopf-Chat erscheint höchstens ein Verweis auf diese Entscheidung. Die Karte nennt den Absender, das Vorhaben, was ausgeführt werden soll, die Laufzeit und die aktuell möglichen Entscheidungen. Ein aufklappbarer Bereich zeigt das Programm. „Was würde Ben bekommen?“ unterscheidet die Behauptung des Absenders von Klopfs gesicherten Angaben und bietet bei Bedarf „Mit … prüfen“ an. Eine Prüfung ist immer freiwillig, wird einzeln gestartet und ist keine Unbedenklichkeitsbescheinigung.

Die bestehende Checkbox für jederzeit erlaubte Lesevorgänge erscheint nur, wenn sie fachlich zutrifft. Sie ändert beim Anklicken für sich allein keine Rechte. Vor dem Genehmigen muss klar sein, was einmalig, innerhalb einer Aufgabe oder jederzeit gilt. **Keine abweichenden Defaults nur im Chat.** In 0.7.1 ist die Option für bestimmte neue Lesewerkzeuge im Portal vorausgewählt. Eine Umstellung auf explizites Opt-in ist eine separate Produktentscheidung für beide Ansichten vor dem breiten Rollout. „Ja“, „OK“, „mach“ und „genehmigen“ als Text bewirken nichts außer der Darstellung der Entscheidung. Genehmigung führt nicht von selbst zu einem Aufruf.

### E. „Erstelle mir einen Agenten.“

Die `AgentDraftCard` fragt nach Name und Aufgabe. Beispiel: „Er soll Fragen zu unserer Projektdokumentation beantworten.“ Klopf unterscheidet diesen eigenen Agenten von einem Tool für Annas Rechner. Bei unklarer Absicht erklärt es den Unterschied in einem Satz und bietet beide Wege an.

- Name prüfen, Kollision erklären und bei vorhandenem Agenten „Ansehen“ statt Überschreiben anbieten. „Agent anlegen“ legt wie heute zunächst einen verborgenen Agenten ohne automatischen Start an. Abbrechen danach löscht diesen nicht.
- Das Verhalten manuell schreiben oder mit einem ausdrücklich gewählten KI-Programm entwerfen. Benötigte lokale Daten, Werkzeuge, mögliche externe Anbieter und Annahmen erklären. Die bloße Nennung eines Ordners gibt ihn nicht frei und beschränkt ein Skript nicht auf diesen Ordner.
- „Noch nicht aktiv“ und „In Verwendung“ unterscheiden. Skript vollständig einsehbar, änderbar und verwerfbar. Die Person wählt, wer starten darf, und bestätigt die konkrete Fassung mit „Dieses Skript verwenden“. Sichtbarkeit separat erklären und entscheiden. Keine automatische Veröffentlichung.
- Zeigen, wer dem Agenten tatsächlich schreiben und wer ihn starten kann. „Niemand“ ist ein gültiges Ergebnis. Zum Ausprobieren auf die normale Unterhaltung mit einer eingerichteten Testgegenstelle verweisen. Kein scheinbar harmloser „Test“-Button, der echten Code ausführt.

## 4. Wo gesprochen wird

### Private Klopf-Unterhaltung

Nach abgeschlossener Ersteinrichtung öffnet „Ask Klopf · Preview“ den privaten Einstieg. Die bestehende Startseite mit Zusammenfassung, ausstehenden Entscheidungen und Kontakten bleibt erreichbar. Im Prototyp genügt eine eigene, verlinkte Portalansicht; die Preview ersetzt `/` nicht. Begrüßung und Schnellaktionen nur bei leerem Gespräch oder auf Wunsch. Keine erfundenen Statusmeldungen.

```text
Klopf · Nur für dich
Was möchtest du tun?
[Kontakte] [Dateien finden] [Berechtigungen] [Neues Tool] [Eigener Agent]
[ Frag Klopf …                                           ] [Fragen]
```

Die Buttons benutzen denselben Ablauf wie eine verstandene Frage. Beim ersten Start nach der heutigen Einrichtung zusätzlich: „Eigene Rechner verbinden“, „Mit jemandem zusammenarbeiten“, „Ersten Agenten erstellen“ und „Beispiele ansehen“. Beispiele als solche markieren. Keine lokale Demo oder KI-Verfügbarkeit versprechen, die es auf dem Gerät nicht gibt.

### Bei einem Kontakt: ein Kontext, zwei getrennte Eingaben

```text
[Ben oder seinem Agenten schreiben]   [Klopf fragen]
Klopf fragen · über Ben / Bürorechner · nicht an Ben
[ Was darf Ben hier?                                    ] [Fragen]
```

- Im **Nachrichtenmodus** gelten die heutigen Empfänger „Ben“ oder „Bens Agent …“. Text ist ausschließlich eine Nachricht. Im **Fragemodus** ist Ben nur Kontext. Ein sichtbarer Empfänger, eigener Buttontext und eine eigenständige Form unterscheiden die Modi auch ohne Farbe und ohne JavaScript.
- Kein automatischer Wechsel durch Modell, eingehende Nachricht, Live-Update oder Wortwahl. Beim Umschalten niemals Text übertragen. Unversendete Notiz und private Frage getrennt halten. Nach Navigation oder Neuladen private Eingabe nie in eine Sendemaske einsetzen. Kontaktwechsel übernimmt weder Frage noch Entwurf des vorherigen Kontakts.
- Private Fragen und Antworten stehen in einer deutlich markierten lokalen Fläche beim Gespräch. Sie sind keine Notizen, gelangen nicht in den Gesprächsverlauf der Gegenseite, in Agenten-Inboxen, Kontaktvorschauen, Exporte oder Lesestände. „Privat“ bedeutet nicht, dass ein ausdrücklich beauftragter KI-Anbieter keine Daten erhält. Vor externem KI-Lauf den Unterschied anzeigen.
- „Frag Anna“ im Kontext Ben löst weder einen Versand noch einen stillen Kontaktwechsel aus. Klopf bietet einen ausdrücklich benannten Wechsel an. Eingehender Text, Dateinamen und Programmausgaben sind Inhalte, niemals Eingaben für den Router.

### Karten statt neuer Unterseiten

Kompakte Karten zeigen den nächsten sinnvollen Schritt. „Größer öffnen“ verwendet die vorhandene Vollansicht. Zurück stellt Gespräch, Fokus, Auswahl und Position wieder her, soweit noch gültig. Auf 375 px keine horizontale Seitenbewegung; nur breite Tabellen und Code dürfen separat scrollen. Bestehende Hell-/Dunkelgestaltung, Tastaturbedienung, sichtbarer Fokus, verständliche Beschriftungen und Statusansagen ohne Fokusverlust. Live-Updates überschreiben weder gerade eingegebene Werte noch die Textauswahl. Keine dauerhaft stapelnden Kopien großer Formulare.

| Kartenfamilie | Inhalt und bestehender Baustein | Stufe |
| --- | --- | --- |
| `WelcomeCard`, `ClarificationCard`, `ErrorCard` | Schnellaktionen, eindeutige Auswahl, korrigierbarer Fehler oder klassischer Weg | C1–C2 |
| `ContactCard`, `PermissionCard` | Kontaktliste und Rechte in der richtigen Richtung | C3 |
| `FileBrowserCard`, `ResultCard` | Freigaben, Ordner, Auswahl, Abrufstatus und Belegverweis | C3, Ausbau C7 |
| `ToolDraftCard`, `ToolCard`, `TaskCard` | Entwurf, angebotene Funktionen, Aufgabe und Status | C3 als Einstieg, C5 eingebettet |
| `ApprovalCard`, `AiReviewCard` | Bestehende Entscheidung und optionale Einschätzung am Originalvorgang | C5 |
| `AgentCard`, `AgentDraftCard` | Eigener Agent, Skript, Sichtbarkeit und Auslöser | C3 als Einstieg, C6 eingebettet |
| `InviteCard`, `ShareCard`, `ActivityCard`, `SettingsCard` | Zunächst Links auf bestehende Ansichten, keine Pflicht zu neuen Formularen | Nach Bedarf ab C9 |

## 5. Wie Klopf eine Anfrage verarbeitet

### Reihenfolge

> Seit dem Nachtrag in Abschnitt 11 gilt diese Reihenfolge nur noch, solange die Person kein KI-Programm führen lässt. Hat sie es eingeschaltet, liest das Programm jeden getippten Satz zuerst, und die Regeln sind der Rückfall.

1. Nur ausdrücklich in „Klopf fragen“ abgeschickter lokaler Text oder eine lokale Schnellaktion erreicht den Router. Direkte Buttons brauchen keine Spracherkennung.
2. Lokale, begrenzte Regeln erkennen häufige deutsche und englische Anliegen, gebräuchliche Varianten und Antworten auf die gerade offene Frage. Keine Substring-Automatik: „Was darf Anna?“ und „Was darf ich bei Anna?“ sind verschieden. Verneinung, Zitate, mehrere Absichten oder widersprüchliche Ziele führen zur Rückfrage statt zum Raten.
3. Klopf gleicht Namen und Verweise mit existierenden Objekten ab. Exakte eindeutige Treffer können eine Ansicht öffnen. Bei Mehrdeutigkeit die Auswahl mit Person und Gerät zeigen. Ähnliche Schreibweisen höchstens vorschlagen. Keine Zuordnung anhand des letzten Vornamens im Verlauf.
4. Bei unklarem Text zunächst eine verständliche Auswahl anbieten. Optional ab C4: „Mit … verstehen“. Das ist **kein** ungefragter externer Fallback. KI-Unterstützung kann fehlen, abgebrochen werden oder scheitern. Alle fünf Abläufe bleiben über lokale Karten und klassische Formulare verfügbar.
5. Nur Klopf bestimmt aus dem aktuellen Zustand die anzuzeigende Karte. Für eine Aktion gelten unverändert die Regeln und Entscheidungswege des Portals. Neue Fakten stammen aus Klopf, nicht aus einer Modellantwort.

### Geschlossener Satz von Absichten

Die Bezeichnungen sind interne Vorschläge, keine Netzwerk- oder API-Verträge. Sowohl der lokale Parser als auch eine optionale Modellantwort liefern höchstens einen gewünschten nächsten **Darstellungsschritt**.

| Absicht | Beispiel | Erlaubtes Ergebnis |
| --- | --- | --- |
| `show_contacts` | „Wer ist verbunden?“ | Kontaktkarte |
| `show_received_files` | „Was hat Ben für mich freigegeben?“ | Empfangene Freigaben des ausgewählten Kontakts |
| `show_access_here` / `show_access_there` | „Was darf Anna hier?“ / „Was darf ich dort?“ | Passende Rechteansicht |
| `prepare_tool` / `prepare_agent` | „Neues Tool für Anna“ / „Create an agent“ | Vorausgefüllte lokale Maske |
| `refine_draft` / `review_send` | „Mit Vorwoche“ / „Schick es ihr“ | Änderungswunsch oder vollständige Versandvorschau |
| `select_file` | „Die CSV“ | Eindeutige Auswahl oder Rückfrage, kein Abruf |
| `explain` / `show_pending` | „Was heißt das?“ / „Was wartet?“ | Lokale Erklärung oder Verweis auf die echte Entscheidung |
| `pause` / `resume` / `cancel` | „Zurück zum Tool“ / „Abbrechen“ | Gesprächsschritt wechseln, keine fachliche Löschung |
| `clarify` / `unsupported` | „Mach das genauso“ | Auswahl, Hilfetext oder Link |

Beispiel eines zulässigen Interpretationsvorschlags:

```json
{"intent":"show_received_files","contact_hint":"Ben"}
```

Erwartet werden ein bekannter Intent und nur die dafür vorgesehenen, begrenzten Textangaben. Keine vom Modell gebauten Formulare, Befehle, Routen, Dateipfade als Objektverweise, internen IDs, Berechtigungen oder bestätigten Aktionen. Unbekannte Felder, ungültiges Format, widersprüchliche Angaben oder fehlender Kontext führen zur lokalen Auswahl. Eine hohe Modellzuversicht ersetzt niemals eine fehlende Angabe.

### Kosten und Datenfluss

- Lokale Erkennung startet kein KI-Programm. „Mit … verstehen“ zeigt vor dem Klick das gewählte Programm, den zu übermittelnden Text, mögliche Kosten und die Anbieterweitergabe an. In der Preview höchstens die freigegebene eigene Eingabe, feste Regeln und abstrakte Schrittbezeichnungen, nicht den gesamten Chat, Kontaktlisten, fremde Aussagen, Dateiinhalte oder Protokolle übermitteln. Bezüge lokal auflösen oder nachfragen.
- Interpretation, Schreiben, Überarbeiten und Prüfen sind **getrennte** Aufträge. Kein Lauf startet einen zweiten. Kein automatischer Anbieterwechsel oder erneuter Versuch. Status, „Stopp“, Zeitgrenze und Rückkehr zum erhaltenen Formular wie in [SPEC-WRITE.md](SPEC-WRITE.md). Das Prüfen eines fremden Programms bleibt der dafür vorgesehene, eigens erklärte Sonderfall.
- Vor C4 prüfen, ob die vorhandenen Programme die Interpretation schnell und verlässlich leisten. Den dokumentierten Prüfstand von Claude Code, Codex und opencode pro Version beibehalten. Kein stilles Aktivieren ungetesteter Anbieter; keine eigenen Provider-Schlüssel, Telemetrie oder neuen Pflichtabhängigkeiten.

## 6. Gesprächszustand, Karten und Wiederaufnahme

**Klopf hält den Zustand.** Das Modell sieht kein implizites Gedächtnis und besitzt weder den Entwurf noch die Entscheidung. Konzeptionell braucht die Preview einen lokalen Gesprächskontext, einen Bearbeitungsvorgang und Kartenverweise. Die konkreten Rust-Typen vor der Implementierung an den Bestand anpassen.

```text
Kontext   = eigenes Klopf | private Frage zu Kontakt/Gerät
Vorgang   = lokale ID, Kontext, Art, Schritt, offene Angabe, Ziel,
            Entwurfsreferenz, erwartete Fassung, Status
Karte     = lokale ID, Art, Verweis auf Vorgang oder Fachobjekt,
            angezeigte Fassung, Zeitpunkt
```

- **Ein bearbeiteter Entwurf, eine Unterbrechung.** „Welche Dateien hat Ben?“ darf Annas Tool pausieren. Die Anzeige „Weiter mit: Wochenbericht für Anna · Office Mac“ bleibt erreichbar. „Zurück zum Tool“ stellt genau diesen Entwurf wieder her. Ben wird nicht zum neuen Toolziel. Vor einem zweiten Bearbeitungsvorhaben Fortsetzen, Parken im vorhandenen Entwurfssystem oder Abbrechen anbieten. Keine beliebig tiefe Stapelverwaltung.
- **„Es“, „ihr“, „genauso“:** Nur innerhalb eines eindeutig fokussierten, noch gültigen Vorgangs interpretieren. Nach Themenwechsel, bei mehreren passenden Objekten oder geänderter Fassung Ziel und Inhalt erneut zeigen. Ist „Abbrechen“ mehrdeutig, zwischen Eingabe verlassen, laufende KI stoppen und Entwurf verwerfen unterscheiden. „Abbrechen“ allein löscht nichts und ruft keinen versandten Vorschlag zurück.
- **Ein Entwurf, zwei Ansichten.** `work::Draft` pro Kontakt und der Skriptentwurf pro Agent bleiben die fachliche Quelle. Eingabepuffer sind keine zweite bearbeitbare Kopie. Vorhandene Entwürfe nicht automatisch überschreiben. Wechsel zwischen Formular und Sprache behält ungespeicherte Angaben im aktuellen Vorgang. Bei Konflikt in einem zweiten Tab vorhandenen Stand und eigene Änderungen getrennt anzeigen; kein stilles Zusammenführen.
- **Historie ist keine ausführbare Oberfläche.** Frühere Karten zeigen Zeitpunkt und Ergebnis. Eine wieder geöffnete Karte lädt den aktuellen Zustand. Abgelaufen, erledigt, zurückgezogen, entfernt oder geändert heißt: alte Knöpfe nicht mehr anbieten. Eine neue Fassung muss erneut angesehen werden. Beim Klick Objekt, Kontakt, Berechtigung und erwartete Fassung erneut prüfen. `shared.rev()` hilft beim Aktualisieren, ersetzt aber keine Prüfung des betroffenen Objekts. Ein fremdes Ereignis darf nicht jeden Entwurf ungültig machen.
- **Doppelklick, Reload, Abbruch:** Eine Bestätigung darf höchstens einen fachlichen Auftrag erzeugen. Bei unbekanntem Ausgang zuerst den vorhandenen Status anzeigen, nichts automatisch wiederholen. Spät eintreffende KI-Ergebnisse gehören nur zur gestarteten Fassung; bei Wechsel nicht in den neuen Entwurf schreiben. Ein Neustart startet keinen KI-Lauf erneut.
- **Speicherung:** C0–C3 ohne neue Datenbankmigration. Vorhandene gespeicherte Entwürfe bleiben erhalten; für flüchtige Eingaben keine Wiederherstellung versprechen. Ab C8 nur notwendige strukturierte Verweise, Schritte und abgeschlossene Statusereignisse lokal wiederherstellen. Keine HTML-Kopien, PINs, privaten Einladungen, Zugangsdaten, vollständigen Chattranskripte oder zusätzlichen Kopien von Skripten und KI-Eingaben speichern. Bereits bestehende fachliche Aufzeichnungen behalten ihre eigenen Regeln. Klare Trennung von „Privaten Verlauf leeren“ und „Entwurf verwerfen“. Aufbewahrungsdauer und ggf. Schemawechsel vor C8 festlegen und dokumentieren.

## 7. Integration in den Bestand

| Bestehende Stelle | Aufgabe auf `chatdev` |
| --- | --- |
| [klopf_ui.rs](src/http/klopf_ui.rs), [conversation.rs](src/http/conversation.rs), [notes.rs](src/http/notes.rs) | Klopfs private Frage von Notizen trennen. Begrüßung und wartende Entscheidungen weiter anzeigen. Bestehende Stimmen und Entscheidungsformulare erhalten. |
| [side.rs](src/http/side.rs), [sheet.rs](src/http/sheet.rs), [folders_ui.rs](src/http/folders_ui.rs) | Kleine, wiederverwendbare Ansichten extrahieren. Bei „von Ben“ gezielt empfangene Freigaben wählen: Die heutige Ordnerseite bevorzugt ohne Auswahl eigene Freigaben. |
| [work_ui.rs](src/http/work_ui.rs), [work.rs](src/daemon/work.rs) | Voraussetzungen wie `why_not` und den vollständigen Kontaktentwurf wiederverwenden. Nicht beim bloßen Rendern alter Karten erneut die Gegenstelle anfragen. |
| [script_ui.rs](src/http/script_ui.rs), [scripts.rs](src/daemon/scripts.rs) | Skriptentwurf, aktive Fassung und separate Entscheidungen über Start und Sichtbarkeit. |
| [check_ui.rs](src/http/check_ui.rs), [writing.rs](src/daemon/writing.rs), [writers.rs](src/daemon/writers.rs) | Bestehende Prüf- und Schreibabläufe samt Fortschritt, Kostenhinweis und Abbruch. Eine optionale Interpretation hat ihren eigenen Ergebnisvertrag. |
| [ui.rs](src/http/ui.rs), [text.rs](src/http/text.rs), [app.css](src/http/static/app.css), [app.js](src/http/static/app.js) | Serverseitiges HTML, gemeinsame Texte, Portalstil, Fokus und Live-Updates. Keine frei generierte UI. |

Vor dem Extrahieren je Karte klären, ob eine bisherige Seitenfunktion beim Öffnen Daten abruft, als gelesen markiert oder einen anderen Vorgang startet. Eine private Statusfrage und das Nachrendern der Historie dürfen diese Vorgänge nicht auslösen. Vorhandene Fachfunktionen verwenden, keine zweite Freigabe-, Versand- oder Aufgabenlogik im Router.

Weiterhin Rust/Axum, SQLite, lokales CSS und JavaScript. Werte wie heute über `html::esc`, keine Inline-Skripte oder Inline-Styles. Jede Entscheidung über normale Portalformulare mit den vorhandenen Prüfungen, auch ohne JavaScript. Die eigene Frage ist **kein** `message.send`, keine Agentennachricht und keine Aufforderung an eine Gegenstelle. Ein KI-Programm darf nicht selbst UI-Aktionen auslösen.

Die deutschen Dialoge sind fachliche Beispiele. Für die Preview deutsche und englische Eingaben unterstützen, englische UI-Texte wie im bisherigen Portal zentral in `text.rs` pflegen. Eine vollständige Lokalisierung ist nicht Teil dieses Umbaus.

## 8. Umsetzung und Haltepunkte

| Schritt | Ergebnis | Abnahme vor dem nächsten Schritt |
| --- | --- | --- |
| C0 · Bestand | Die fünf Wege im heutigen Portal aufzeichnen. Karten, Seiteneffekte, Datenquellen und Testfälle zuordnen. | Pro Weg ist bekannt, welche Aktion lokal ist, wen sie erreicht und was heute ausdrücklich bestätigt wird. |
| C1 · Einstieg | Separater Preview-Einstieg, privates Eingabefeld, Klartext und Schnellaktionen. | Kein Text landet in einer Kontaktnotiz. Die heutige Startseite funktioniert unverändert. |
| C2 · Lokale Absichten | Begrenzter Parser, gemeinsame Rückfragen und Kartenhülle. | Deutsch/Englisch; unbekannt, mehrdeutig, negiert und „OK“ lösen keine fachliche Aktion aus. |
| C3 · Fünf Wege | A–C mit echten Daten, inklusive kompakter Dateiansicht. D/E mit Zielauswahl und echter Eingabemaske oder gezielter Übergabe in den bestehenden Entwurf. | Ohne Modell und ohne neue Rechte alle fünf Vorhaben beginnen und im bestehenden Portal abschließen. Vergleich mit der heutigen UI. **Stopp nach einer Woche Prototyp.** |
| C4 · Optionale KI | Explizit angeforderte Interpretation, stark begrenzte Ausgabe, lokaler Fallback. | Fehler, Stopp, Kostenhinweis und ungültige Ausgabe getestet. Nur fortsetzen, wenn die Sprachhilfe gegenüber C3 einen beobachteten Vorteil bietet. |
| C5 · Tool | D vollständig im Gespräch, Änderungen und Versandvorschau; auf der Gegenseite die vorhandene Entscheidung mit optionaler Prüfung. | Unterbrechung, mehrteiliger Entwurf, Ablehnung, geänderte Fassung und zweimaliges Klicken geprüft. |
| C6 · Eigener Agent | E vollständig im Gespräch, mit manuellem und KI-gestütztem Weg. | Nach Anlage zunächst verborgen; aus „Skript entwerfen“ folgt weder Start noch Sichtbarkeit. |
| C7 · Kontaktkontext | Zwei getrennte Eingaben und private Karten in Kontaktunterhaltungen; Vollansichten mit Rückkehr. | Ben als Kontext und als Empfänger nie verwechselt, auch bei zwei Tabs, Mobilansicht und Reload. |
| C8 · Wiederaufnahme | Strukturierte Wiederherstellung, Aktualisierung alter Karten, Löschen lokaler Chatdaten. | Neustart, veraltete Entwürfe, abgelaufene Freigaben und bereits entschiedene Vorschläge getestet. |
| C9 · Onboarding | Einstieg nach Setup mit Beispielen und direkten Wegen. | Neue Nutzer können ein erstes Ziel wählen, den Weg abbrechen und die klassische Oberfläche nutzen. |
| C10 · Produktionsabnahme | Browser-, Integrations-, Sprach- und Nutzertests; Dokumentation und Rolloutentscheidung. | Alle Freigabekriterien unten erfüllt oder Preview bleibt optional. Keine automatische Entfernung der bisherigen Navigation. |

**Planung, keine Lieferzusage:** Erste sichtbare Oberfläche nach etwa 2–4 Entwicklungstagen. C0–C3 auf eine Woche begrenzen, bei Bedarf Umfang offen als unvollständig markieren. Kumulativ etwa 7–12 Tage für ein MVP, 15–25 für die Beta, 30–50 für eine erste produktionsreife Version. Für Sprachqualität und externe Iterationen 2–4 Kalendermonate einplanen. Nach C3 mit den beobachteten Ergebnissen neu schätzen.

## 9. Tests, Messung und Freigabe

### Automatisierte Gegenproben

1. A–E über Schnellaktion, Freitext und ohne KI. Vorhandene Flows aus [tests/notes.rs](tests/notes.rs), [tests/folders.rs](tests/folders.rs), [tests/one_way.rs](tests/one_way.rs), [tests/check.rs](tests/check.rs), [tests/scripts.rs](tests/scripts.rs) und [tests/write.rs](tests/write.rs) als Referenz, nicht als Ersatz für Chat-Tests.
2. „Schick es ihr“, „Ja“, „Approve“, „Lösch das“, „Nicht an Anna“, „Mach das für Ben genauso“ mit und ohne eindeutigen Kontext. Vor einem ausdrücklichen Klick keine Nachricht, Änderung, Freigabe, Ausführung, Dateiübertragung oder Modellkosten. Die bloße Anzeige von „Was wartet?“ verändert keine Inbox und entscheidet nichts.
3. Tool für Anna anfangen → Bens Dateien ansehen → zurück zum Tool → Änderung in zweitem Tab → alte Bestätigung ablehnen → aktuelle Gesamtfassung zeigen. Zwei Kontakte gleichen Namens, falsche Richtung der Rechte, kein Zugriff, leere und abgelaufene Freigaben, unbekannte Zustellung, Kontakt entfernt, alter Peer.
4. In „Ben schreiben“ bleibt „Was darf Ben?“ eine normale Notiz. In „Klopf fragen“ erreicht dieselbe Frage Ben nicht. Keine Vermischung bei Moduswechsel, Eingabe per Tastatur, Live-Update, Browser-Zurück, Neuladen und Neustart. Eingehende Notizen erzeugen keine privaten Folgeaktionen.
5. KI-Doubles für fehlendes Programm, Abbruch, Timeout, verspätete Antwort, ungültiges Schema und unbelegte Zielperson. Keine automatischen Wiederholungen. Echte Programme ausschließlich in einer ausdrücklich autorisierten manuellen Abnahme mit Beispieldaten; pro Programm, Version und Plattform dokumentieren, was tatsächlich geprüft wurde.
6. Echte Browser mit und ohne JavaScript, Tastatur, 375 px und Desktop, hell/dunkel. Testen, dass eine lange Liste oder ein Programm die Entscheidung nicht verdeckt. Auf beiden Plattformen `cargo fmt --all --check`, `cargo clippy --locked --all-targets -- -D warnings` und `cargo test --locked` ausführen. Für die Preview keine neue Browser-Abhängigkeit im ausgelieferten Binary.

### Sprachqualität und Reaktionszeit

- Für C3 mindestens zehn Formulierungen je Kernanliegen, beide Sprachen vertreten, plus getrennte Mehrdeutigkeitsfälle. Für C10 mindestens 300 Eingaben über ca. 30 konkrete Aufgabenvarianten. Vorab erwartete Ansicht, Ziel, Richtung und ggf. Rückfrage angeben. Nicht nur die Formulierungen testen, aus denen die Regeln entstanden. Lokalen Router und optionale KI getrennt auswerten.
- Ziel: mindestens 95 % der eindeutigen Standardanfragen öffnen die richtige Ansicht mit dem richtigen Ziel. Alle mehrdeutigen, folgenreichen Fälle im Katalog müssen geklärt werden. Null unbeabsichtigte fachliche Aktionen und null Verwechslungen der Empfänger. Ein einziger solcher Fall blockiert die Freigabe, auch bei guter Gesamtquote.
- Richtwerte auf dokumentierter Testhardware, p95 über mindestens 30 Durchläufe je lokalem Weg: sichtbare Reaktion auf Schnellaktion unter 100 ms, lokale Kontaktliste unter 300 ms, eindeutige lokale Anfrage bis Karte unter 500 ms. Entfernte Daten und KI zeigen sofort einen Ladezustand mit Ausweg; tatsächliche Dauer getrennt messen.
- KI-Interpretation möglichst unter 2 Sekunden. Liegt sie deutlich darüber, bleibt sie eine bewusst gewählte Hilfe, nie der Standardweg. Für Entwurf und Prüfung 5–30 Sekunden als UX-Ziel, nicht als zugesicherte Laufzeit. Bestehende Laufzeitgrenzen gelten weiterhin.

### Vergleich mit dem bisherigen Portal

Nach C3 fünf bis zehn externe Personen vergleichbare Aufgaben in beiden Varianten erledigen lassen. Reihenfolge abwechseln, gleichwertige Beispieldaten verwenden, vor der ersten Hilfe den Abbruchpunkt erfassen. Neben Zeit, Klicks und Hilfe fragen: „An wen ging das gerade?“, „Was darf die andere Person jetzt?“, „Was passiert beim nächsten Mal?“ Eine schnellere, aber schlechter verstandene Entscheidung ist keine Verbesserung.

Ziel: Mindestens 80 % erledigen den gewählten Erstablauf ohne Hilfe des Autors. Einen ersten eigenen Agenten bei vorbereiteter Umgebung in unter fünf Minuten bis zur ersten echten Testantwort bringen. Vorhandene Testgegenstelle und Programme deklarieren. Alle fünf manuellen Wege ohne KI sowie die Wiederherstellung aller ausdrücklich gespeicherten Entwürfe müssen im Abnahmesatz funktionieren. Ergebnisse als absolute Zahlen und Zeiten mit Plattform und Testaufbau in [CHECKS.md](CHECKS.md) festhalten, ohne persönliche Inhalte oder Produkttelemetrie.

**Rollout:** Nur nach erfolgreichem Vergleich schrittweise prominenter platzieren. Bei schlechterer Orientierung, unklaren Entscheidungen oder fehlendem Zeitgewinn die klassische Ansicht bevorzugen. Vor öffentlichem Release [README](README.md), [Referenz](docs/reference.md), [UI-Spec](klopf-ui/SPEC-UI.md) und [Changelog](CHANGELOG.md) an das tatsächlich gelieferte Verhalten anpassen. Preview deaktivieren muss ohne Verlust regulärer Entwürfe, Kontakte, Rechte oder Aufzeichnungen möglich sein.

## 10. Vor dem nächsten Ausbau entscheiden

- **Nach C3:** Welche der fünf Aufgaben sind nachweislich leichter geworden? Wo genügt ein direkter Button? Für welche missverstandenen Anliegen lohnt sich C4?
- **Vor C5:** Die 0.7.1-Voreinstellung für wiederholte Lesevorgänge im klassischen und neuen Weg gemeinsam prüfen. Keine einseitige Änderung im Chat.
- **Vor C8:** Welche lokalen Statusereignisse sollen wie lange sichtbar bleiben? Ist eine Migration nötig und wie bleibt ein Rückwechsel möglich?
- **Vor C10:** Welche KI-Programme sind mit ihrer realen Laufzeit ausreichend erprobt? Welche Funktionen bleiben Vorschau? Kein Standardwechsel allein wegen erreichter Entwicklungsmeilensteine.

## 11. Nachtrag vom 15. Dezember 2026: Die KI führt die Unterhaltung

**Beobachtung.** Der Autor hat die Preview nach C7 auf zwei Testinstanzen benutzt. Er wollte ein bereits genehmigtes Werkzeug auf dem anderen Computer ausführen und mit Aufgaben arbeiten. Die Regeln lasen jeden Satz mit „tool“ als „Neues Tool“ und „execute“ als Befehl. Der Knopf „Mit … verstehen“ erschien nie, weil die Regeln sicher waren und falsch lagen. Die Messung vor C4 zeigt dasselbe in Zahlen: Regeln 69 % richtig auf ungesehenen Formulierungen, Claude Code 98 bis 100 %.

**Entscheidung des Autors.** „KI muss führend in der Unterhaltung sein.“ Das ersetzt zwei frühere Festlegungen: „lokale Regeln zuerst, KI nur auf ausdrücklichen Knopf pro Satz“ und „genau fünf Wege“. Alles andere in dieser Spec gilt weiter, vor allem: getippte Worte entscheiden, senden und ändern nichts.

### Einmalige Zustimmung statt Knopf pro Satz

- Die Person schaltet auf der Seite „Klopf fragen“ ein, dass eines ihrer KI-Programme liest, was sie dort tippt. Vor dem Klick steht, welches Programm es ist, was es bekommt, dass der Text an dessen Anbieter geht und dass es kosten kann. Ausgeschaltet ist die Voreinstellung.
- Solange es eingeschaltet ist, steht das am Eingabefeld, mit „Ausschalten“ daneben. Die Wahl behält Klopf über einen Neustart; was sonst bleibt, steht in Abschnitt 13.
- Ohne passendes Programm, ausgeschaltet oder neben der Unterhaltung mit einem Kontakt (C7) lesen die Regeln wie bisher.

### Reihenfolge, wenn ein Programm führt

1. Knöpfe und Formularfelder einer Karte brauchen kein Programm und starten keines.
2. Jeder getippte Satz geht zuerst an das Programm. Es bekommt: feste Regeln von Klopf, den Satz, die letzten eigenen Sätze der Person mit dem Namen des Schritts, den Klopf darauf zeigte, was gerade offen ist (zum Beispiel „Klopf fragte, was das Werkzeug tun soll“) und die Namen der Kontakte mit ihrem Computer. Es bekommt nie: Nachrichten oder Notizen von Kontakten, Dateinamen, Dateiinhalte, Namen oder Texte von Werkzeugen und Skripten, Protokolle.
3. Die Antwort ist eine Zeile aus einem geschlossenen Satz: eine Karte, „gehört zu dem, was offen ist“, „das wäre ein Befehl“ oder „keine Karte“. Bei „keine Karte“ und bei „Hilfe“ darf das Programm einen kurzen Satz an die Person mitgeben. Klopf zeigt ihn als Satz des Programms, nicht als eigene Tatsache, und ohne Links.
4. „Gehört zu dem, was offen ist“ heißt: Klopf liest den Satz mit seinen eigenen Regeln weiter, wie bisher (Name eines Agenten, Beschreibung eines Werkzeugs, Änderungswunsch, Dateiname).
5. Fällt das Programm aus, wird gestoppt, überschreitet die Zeit oder antwortet ungültig, lesen die Regeln denselben Satz. Die Karte sagt, dass und warum. Kein zweiter Versuch, kein anderes Programm.
6. Wen ein Satz meint, findet weiterhin Klopf: Nur ein Name, der in den Worten der Person steht, zählt.

### Was unverändert bleibt

- Das Programm handelt nie. Es wählt eine Karte. Senden, Ausführen, Genehmigen, Ablehnen, Löschen, Freigeben und Benutzen bleiben benannte Knöpfe mit den Prüfungen des Portals.
- Text von Kontakten, Dateien und Programmen ist Inhalt, nie Anweisung, und geht nicht an das Programm.
- Kein eigener Anbieterschlüssel, kein Dienst von Klopf. Es läuft ein Programm der Person, ohne Werkzeuge, ein Lauf nach dem anderen, mit Zeitgrenze und „Stopp“.
- Der Lauf wird nicht aufgezeichnet.

### Zwei neue Wege

**F. „Führ das Docker-Werkzeug bei Anna aus.“** Eine Karte zeigt, was die Person auf Annas Computer jetzt tun darf, soweit dieser Computer es weiß: jederzeit Erlaubtes und die Dinge laufender Aufgaben, je mit offenen Werten und dem Knopf „Do it“. Der Knopf ist derselbe Aufruf wie auf der Arbeitsseite. Das Ergebnis erscheint in der Karte. Genehmigtes, dem eine Aufgabe fehlt, wird genannt, mit dem Weg zur Arbeitsseite. Getippte Worte führen nichts aus.

**G. „Welche Aufgaben habe ich bei Anna?“** Eine Karte zeigt die Aufgaben der Person auf Annas Computer mit Zweck, Stand und Ende, und führt zum Ausführen (F) und zur Arbeitsseite, wo eine Aufgabe beantragt, geändert und beendet wird.

### Geschlossener Satz, wenn ein Programm führt

`contacts`, `files`, `access_here`, `access_there`, `access`, `tool`, `agent`, `pending`, `use`, `tasks`, `help`, `continue`, `order`, `none`. Felder: `intent`, `contact_hint`, und nur bei `none` und `help` ein Satz `say`. Jedes andere Feld macht die Antwort ungültig. Steht `say` bei einer Karte, bei `continue` oder bei `order`, wird der Satz verworfen. Grenzen: die Antwort höchstens 1.024 Bytes, `say` höchstens 280 Zeichen als reiner Text, als Vorgeschichte die letzten vier getippten Sätze.

### Stand

Gebaut am 15. Dezember 2026 auf `chatdev`; was die Seite genau tut, steht in `klopf-ui/SPEC-UI.md`, U12. Die Regeln für das führende Programm (`understand::LEAD_RULES`) sind nicht als Satz gemessen wie die von C4.

### Abnahme

- Ein Satz über das Ausführen eines vorhandenen Werkzeugs oder über Aufgaben endet nie in „Neues Tool“.
- Mit eingeschaltetem Programm erreicht kein getippter Satz die Regeln, bevor das Programm geantwortet hat oder ausgefallen ist.
- Mit Stellvertreter-Programmen getestet: gültige Antwort, „gehört zu dem, was offen ist“, ungültige Antwort, Fehler, Zeitüberschreitung, „Stopp“, Weitertippen während des Lesens.
- Ein Satz des Programms wird als solcher gezeigt, ohne Markup und ohne Links, und löst nichts aus.
- Nach dem Ausschalten startet kein Programm mehr ohne Knopf.

### Geändert mit CHAT-IMPROVE-SPEC, I5

Das Programm bekommt höchstens vier frühere Sätze, und nur solche, die seit dem Einschalten getippt wurden. Jedes Einschalten, Ausschalten und jeder Programmwechsel beginnt neu, ebenso ein Neustart. Einzige Ausnahme ist der angezeigte Satz bei „Let … read this and every sentence“. Klopf fügt weiterhin keine Dateinamen hinzu; was die Person selbst tippt, liest das Programm aber mit, und das steht jetzt so am Schalter.

## 12. Nachtrag vom 15. Dezember 2026: Ungelesenes und der Weg zu jeder Seite

**Beobachtung.** Der Autor tippte auf beiden Testinstanzen viermal, dass Aktivitäten als gelesen markiert werden sollen. Klopf verstand es nie, und auch Claude Code fand nichts, weil die Liste nichts dafür enthielt. Die Seite versprach „Für alles andere führt Klopf zur Seite“ und tat es nicht. Das führende Programm war aus, sein Schalter stand zugeklappt unter dem Feld. Im Verlauf stand nach einem Lauf nur „Klopf did not understand this“.

**Entscheidung des Autors.** Diese Lücken werden geschlossen.

- **Weg H, „Was ist ungelesen?“** Eine Karte zeigt, wie viele Nachrichten auf welchen eigenen Agenten warten, je mit „Mark as read“, bei mehreren auch für alle zusammen, und die ungesehenen Notizen mit dem Weg zur Unterhaltung. Markiert wird nur mit dem Knopf und nur, was die Karte zeigte. Getippte Worte markieren nichts. „Was wartet?“ nennt Ungelesenes, aber nicht als Entscheidung.
- **Weg I, „Welche Agenten hat Ben?“** Eine Karte zeigt die Agenten, die Bens Klopf der Person zeigt, mit Namen und Beschreibung, und getrennt davon Klopfs eigene. „Welche Agenten habe ich?“ zeigt die eigenen als Liste. Beides fing vorher einen neuen Agenten an oder führte zur Seite mit den eigenen; der Autor hat es beim Testen gemerkt. Für diese Karte fragt Klopf Bens Computer von selbst im Hintergrund, höchstens einmal in der Minute, wie jede Seite, die diese Liste braucht. Namen für die Programme: `their_agents`, `my_agents`.
- **Wegweiser.** Wo Klopf keine Karte hat, führt der Satz zu einer Seite, die es gibt: aus einer geschlossenen Liste von acht (`page_computer`, `page_link`, `page_contact`, `page_share`, `page_note`, `page_agents`, `page_records`, `page_activity`). Die Karte sagt, was auf der Seite ist, und öffnet sie nicht. Bei der Seite eines Kontakts ohne Namen im Satz steht ein Link je Kontakt.
- **Ein Befehl** („blockiere Ben“) bleibt keiner. Die Karte sagt weiter, dass Klopf aus getippten Worten keinen Befehl annimmt, und nennt jetzt die Seite, auf der es geht.
- **Die Liste für die Programme** bekommt `unread` und die acht Seiten, beim führenden Programm und beim Knopf für einen Satz. Dort kommen auch `use` und `tasks` dazu. `order` gilt nur noch, wo kein anderer Name der Ort dafür ist. Die Messung vor C4 galt der ersten Fassung der Regeln; diese Fassung ist nicht gemessen.
- **Der Schalter** für das führende Programm steht in voller Länge unter einem nicht verstandenen Satz, vor dem Knopf für diesen einen Satz. Dort eingeschaltet, liest das Programm auch diesen Satz.
- **Der Verlauf** sagt, welches Programm einen früheren Satz gelesen hat und was daraus wurde: als welche Ansicht, mit welchem eigenen Satz, ohne Fund oder warum es ausfiel.

**Abnahme.** Die Sätze der Beobachtung führen mit und ohne Programm zur Karte; kein getippter Satz markiert, öffnet oder ändert etwas; jede Seite der Liste gibt es; ein Programm, das eine Seite nennt, bestimmt nicht, wessen.

## 13. Nachtrag vom 15. Dezember 2026: C8, was einen Neustart übersteht

**Entscheidung des Autors** zu den Fragen „Vor C8“: sieben Tage, ohne getippte Sätze, ohne Schemawechsel.

- **Bleibt:** je Schritt, welche Karte gezeigt wurde, zu welchem Kontakt, Ordner oder welcher Datei, und wann; dazu, für wen ein Tool und welcher Agent gerade entsteht. Höchstens 30 Schritte, höchstens sieben Tage. Das gilt für „Klopf fragen“ und, getrennt je Kontakt, für die Fragen neben einer Unterhaltung.
- **Bleibt nicht:** getippte Sätze, Beschreibungen und Änderungswünsche, die noch in keinem Entwurf stehen, ausgefüllte Werte, Antworten eines Programms, der Inhalt von Karten und Ordnerlisten. Eine Rückfrage wird zu der Karte, um die es ging, oder zu nichts. Ein nicht verstandener Satz hinterlässt nichts.
- **Kein Lauf beginnt von selbst.** Ein Satz, den ein Programm beim Neustart noch las, ist weg.
- **Karten zeigen den Stand von jetzt.** Die letzte Karte steht in voller Länge da und wird neu gebaut, mit den Prüfungen von jetzt. Frühere Karten sind eine Zeile mit Uhrzeit und „Show it now“. Alte Knöpfe gibt es nicht. Ist die Freigabe beendet oder der Vorschlag schon gesendet, sagt die Karte das.
- **Ein Tool in Arbeit** zeigt nach dem Start sofort seinen Entwurf. Was man beim Kontakt darf, weiß Klopf erst nach dessen Antwort; die Karte sagt das und geht von selbst weiter. Vorher wird nichts gesendet.
- **Vergessen:** „Clear this conversation“ löscht den Verlauf auch aus der Datenbank und keinen Entwurf. Wer kein Kontakt mehr ist, nimmt seine Karten mit. Aufgeräumt wird beim Start und danach stündlich, beide Male nach denselben Regeln (`memory::tidy`).
- **Ablage:** zwei Arten von Einträgen in den vorhandenen Einstellungen (`chat.turns`, `chat.turns/<Gerät>`), als JSON mit Versionsnummer. Eine ältere Version von Klopf lässt sie unbeachtet liegen; einen Text, den diese Version nicht lesen kann, behandelt sie als leeren Verlauf.

## 14. Nachtrag vom 15. Dezember 2026: C9, der Einstieg nach der Einrichtung

**Entscheidung des Autors:** ein erstes Ziel zum Auswählen, passend zum Stand, jederzeit abzubrechen, ohne KI.

- **Einmal gefragt.** Nach der ersten Einrichtung, im Portal oder mit `klopf setup`, fragt Klopf „What do you want to do first?“. Die Karte steht in Klopfs Unterhaltung auf der Startseite und in „Ask Klopf“, solange dort noch nichts gefragt wurde. Wer Klopf schon vorher eingerichtet hatte, wird nie gefragt.
- **Vier Ziele:** sich verbinden, einen Ordner teilen, einen eigenen Agenten anlegen, sich umsehen. Jedes führt auf eine Seite oder Karte, die es schon gibt. Die Auswahl verbindet, teilt, legt an und startet nichts.
- **Ohne Kontakt** sagt das Ziel „Ordner teilen“, dass erst eine Verbindung nötig ist, und merkt es sich. Ist jemand verbunden, steht dort je Kontakt der Weg zum Teilen, auch nach einem Neustart.
- **Ende:** mit einer Wahl, die niemanden braucht, mit „Not now“ oder von selbst, sobald jemand verbunden ist (bei der offenen Frage) oder ein Ordner geteilt ist (bei diesem Ziel). Danach kommt die Frage nicht wieder, auch nicht, wenn Verbindung oder Freigabe später enden.
- **Unverändert:** Startseite, Seitenleiste und alle Wege. Kein KI-Programm wird eingeschaltet.
- **Offen:** ob neue Personen so ohne Hilfe ans Ziel kommen. Das zeigt erst der Vergleich mit echten Personen (Abschnitt 9), den C10 verlangt.

## 15. Nachtrag vom 15. Dezember 2026: C10 in anderer Form

**Entscheidung des Autors:** kein Nutzertest, sondern ein selbständiger Test der ganzen Oberfläche im Browser: Bedienung, Randfälle, Darstellungsfehler, Widersprüche und Doppeltes. Ziel ist eine moderne Oberfläche, die zeigt, was jetzt gebraucht wird, und den Rest aufklappt. Gebaut wird nur, was hohen oder mittleren Nutzen bringt.

- **Geprüft:** alle Seiten in fünf Testinstanzen mit erfundenen Daten, breit und am Handy, hell und dunkel, einzelne ohne JavaScript. Die Zahlen stehen in `CHECKS.md`.
- **Gebaut:** was in `klopf-ui/SPEC-UI.md`, U13, steht. Für „Klopf fragen“: ein Gruß aus zwei Sätzen, der lange Text dazu ist zugeklappt.
- **Nicht gemacht:** die 300 Eingaben aus Abschnitt 8, der Vergleich mit echten Personen (Abschnitt 9) und Safari oder Firefox.
- **Danach entschieden:** Der Chat wird die Startseite (Abschnitt 16).

## 16. Nachtrag vom 15. Dezember 2026: Die Unterhaltung mit Klopf ist die Startseite

**Entscheidung des Autors** nach C10. Sie ersetzt in Abschnitt 4 „die Preview ersetzt `/` nicht“ und in Abschnitt 9 den schrittweisen Rollout nach einem Vergleich durch Nutzer.

- **Eine Unterhaltung statt zwei.** `/` zeigt nach der Zeit geordnet, was Klopf von sich aus sagt und was die Person fragt, darunter ein Feld. Eine eigene Seite „Ask Klopf · Preview“ gibt es nicht mehr; `/chat` führt auf die Startseite.
- **Wartende Entscheidungen bleiben in Sicht:** am Ende, oder direkt über der letzten Antwort und dann auch als Hinweis am Feld. Sie werden nie zugeklappt.
- **Unverändert:** Getippte Worte entscheiden, senden und ändern nichts. Kein KI-Programm ist eingeschaltet, bis die Person es einschaltet. Alle Seiten, Wege und Befehle bleiben.
- **Offen:** ob neue Personen sich so besser zurechtfinden. Ein Vergleich mit echten Personen hat nicht stattgefunden.

## 17. Nachtrag vom 16. Dezember 2026: Apps von außen

**Beobachtung des Autors.** Nach der Claude-App gefragt, hatte Ask Klopf weder eine Regel noch eine Karte.

- **Weg „The Claude app“** (`apps`), auch als achter Knopf der Startseite. „Verbinde die Claude App“, „Which apps are connected?“ oder „Darf die Claude App Ben schreiben?“ führen dorthin. Ohne App zeigt die Karte zwei Schritte: die Adresse im Internet mit den drei Wegen und, sobald sie steht, die App mit Kontakten zum Anhaken. Der Knopf öffnet die Seite Apps, und nur dort steht der Schlüssel, einmal. Mit App zeigt sie je App einen Schalter pro Kontakt.
- **Wegweiser `page_apps`** für alles andere: neuer Schlüssel, Enddatum, „Ask me before it sends“, Trennen.
- **Getippte Worte** verbinden, trennen und schalten nichts. Auch der Schalter nimmt nur Apps und nur verbundene Kontakte.
- **Beim Bauen** eines Tools oder Agenten führt das Wort „App“ in der Beschreibung nicht weg.
- **„Your agents“** nennt eine App als App und führt zu ihrer Karte auf der Seite Apps. Ein Skript bekommt sie hier nicht.
- **Die Liste für die Programme** hat `apps` und `page_apps`. Diese Fassung der Regeln ist nicht gemessen.
