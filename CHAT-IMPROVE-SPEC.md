# Klopf Chat – verlässlich ans Ziel

**Zielbranch:** `chatdev` · **Review-Basis:** `930638a` · **Stand:** 15. Dezember 2026 · **Status:** I1–I6 auf `chatdev` gebaut, Ergebnisse in [CHECKS.md](CHECKS.md); die führende KI ist nicht gemessen (I3, Punkt 3); I7 und I8 offen. Keine Release-Zusage

> Wer Klopf zum ersten Mal öffnet, soll ohne Anleitung etwas Sinnvolles erledigen. Wer dabei die Richtung wechselt, soll seine Arbeit wiederfinden. Und vor jeder Entscheidung soll klar sein, wer was bekommt.

Diese Spec ergänzt [CHAT-SPEC.md](CHAT-SPEC.md). Deren Nachträge in §§ 11–16 gelten: Die Unterhaltung ist die Startseite, die klassischen Ansichten bleiben erreichbar, die KI ist optional und anfangs aus. C10 war ein eigener Browserdurchlauf, kein Test mit unabhängigen Personen. Den holen wir hier nach. Wo diese Spec ein Verhalten ändern soll, ist es als Ziel beschrieben, nicht als bereits geliefert.

## 1. Was jetzt Vorrang hat

| Paket | Priorität | Ergebnis | Aufwand¹ |
| --- | --- | --- | --- |
| I1 | P1 | Ein begonnener Vorgang bleibt bei identischer Absicht mit und ohne KI gleich erhalten. | 1–2 Tage |
| I2 | P1 | Die lokalen Regeln finden Standardanliegen und verwechseln keine Berechtigungsrichtung. | 1–2 Tage |
| I3 | P1 | Ein unabhängiger Sprachtest misst die tatsächlich gezeigte Karte, nicht nur das erkannte Thema. | 1–2 Tage für den Prüfstand |
| I4 | P2 | Entfernte Kontakte und abgelaufene Verläufe verschwinden auch ohne Neustart. | ½ Tag |
| I5 | P2 | Vor dem Einschalten ist klar, welche Eingaben die KI erhält. | ½–1 Tag |
| I6 | P2 | Acht wiederholbare Browsertests sichern die Startseite und den Kontaktchat ab. | 2–3 Tage |
| I7 | P2 | Ein Einstieg nach Nutzerzielen wird mit 5–10 unabhängigen Personen geprüft. | Parallel, abhängig von Terminen |
| I8 | P3 | Optional: Klopf in einer Minute ohne Gegenstelle ausprobieren. | 3–5 Tage |

¹ Grobe Entwicklungsschätzung, ohne Rekrutierung, echte Modellläufe und Nacharbeit. **Reihenfolge:** Zuerst die Fehler aus I1/I2 als Tests festhalten und den neuen Prüfsatz aus I3 einfrieren. Dann korrigieren und messen. I4–I6 parallel, I7 mit einem stabilen Stand. I8 ist kein Release-Blocker.

**Nicht Teil dieser Runde:** neue Intents, ein allgemeiner KI-Assistent, neue Berechtigungen, ein neues Protokoll, ein Frontend-Umbau oder Produkttelemetrie. Getippte Worte wählen eine Ansicht oder ergänzen einen Vorgang. Sie senden, genehmigen, starten und löschen nichts. Eine Notiz an Ben, eine private Frage zu Ben und eine Frage auf der Startseite bleiben drei unterscheidbare Wege.

## 2. Ausgangslage aus dem Review

- Auf `930638a`: 747 Tests bestanden, 1 ignoriert. Formatierung, Clippy und JavaScript-Syntax unauffällig. Die Browserbeobachtungen des Autors stehen in [CHECKS.md](CHECKS.md). Grüne Rust-Tests allein haben einen JavaScript-Ausfall auf der Startseite nicht bemerkt.
- [Der bestehende Katalogtest](tests/chat.rs) prüft `words::read` auf 398 bekannten Formulierungen. Die Schwelle von 95 % bezieht sich auf die eindeutigen Anliegen darin, nicht auf vollständige Unterhaltungen.
- Im separaten [vierten Satz](tests/data/chat-phrases-unseen.json) traf der aktuelle lokale Parser 57 von 84 Anliegen exakt (67,9 %). Eine Berechtigungsrichtung war vertauscht. Von 18 Handlungsaufforderungen wurden zwei als Themen gelesen. Das ist eine **Fehlklassifikation, keine ausgeführte Aktion**. Weitere 14 Eingaben waren themenfremd. Die ursprünglichen Kategorien bilden die neuen Wege nicht vollständig ab.
- Die früheren KI-Messungen in [SPEC-UI, U12](klopf-ui/SPEC-UI.md) stammen von vor C4. Weder die heute führende KI mit Kontext noch die neue Startseite mit echten Erstnutzern sind durch diese Zahlen bewertet.

## 3. I1 – Ein Vorgang, dieselbe Rückfrage

**Reproduziert:** Einen noch nicht angelegten Agenten `books` benennen, die Beschreibung leer lassen und „Neues Tool für Ben“ fragen. Lokal kommt `Switch(To::Tool(…))`, der Name bleibt. Bei korrekt simulierter KI-Antwort `tool` kommt direkt die Toolkarte, der Agentenkontext ist weg.

**Ziel:** Klopf fragt in beiden Fällen sinngemäß: „Du hast `books` angefangen. Weiter mit `books` oder ein Tool für Ben beginnen?“ Die Rückfrage selbst verändert keinen Entwurf. Die Person sieht vor dem Wechsel, welche flüchtigen Angaben dabei verloren gingen. Ein vorhandener fachlicher Entwurf bleibt erhalten.

**Umsetzung:** In [chat.rs](src/daemon/chat.rs) die Wechselentscheidung aus `turn()` und `Talk::put()` an einer Stelle treffen. [chat_agent::now](src/http/chat_agent.rs) und [chat_tool::begun](src/http/chat_tool.rs) liefern bereits den relevanten Zustand. Nicht nur `words` und `change` prüfen. Der Weg zur Absicht darf unterschiedlich sein; für dieselbe Absicht, dasselbe Ziel und denselben Ausgangszustand gelten dieselben Übergänge. Eine verspätete Antwort nur auf den noch wartenden Schritt anwenden.

**Abnahme:** Dieselben Fälle über lokale Eingabe, passende Schnellaktion, KI-Double und lokalen Rückfall prüfen. Die Einzelinterpretation einschließen, wo sie angeboten wird. Jeweils Schritt **und** verbleibenden Zustand vergleichen.

- [x] Nur Name `books` → Tool für Ben → Rückfrage → zurück zu `books`, Name vorhanden.
- [x] Tool für Anna mit Text, gespeichertem Entwurf oder laufendem Schreibvorgang → Agent beginnen → Rückfrage. Umgekehrt auch bei einem noch nicht eingesetzten Skript.
- [x] Leere, noch nicht begonnene Maske → direkter Wechsel ohne unnötige Rückfrage.
- [x] Tool für Anna → Bens Dateien ansehen → fortsetzen: Ziel bleibt Anna. Bei zwei Bens keinen davon vorauswählen.
- [x] Nach einer neueren Eingabe oder dem Leeren des Verlaufs überschreibt eine alte KI-Antwort weder Karte noch Entwurf. Kein zweiter Schreib- oder Versandauftrag.

## 4. I2 – Ohne KI zum richtigen Ziel

Die erste Sitzung läuft normalerweise lokal. Die Regeln müssen nicht jeden Satz verstehen. Sie müssen typische Fragen richtig beantworten und bei unklarer Richtung nachfragen, statt selbstbewusst die Gegenseite zu zeigen.

Diese bekannten Beispiele werden feste Regressionstests, **nicht** Teil der unabhängigen Messung aus I3. Mit fiktiven, eindeutig benannten Kontakten über die Gesprächslogik prüfen, nicht nur als Wortlisten.

| Eingabe | Erwartete erste Antwort |
| --- | --- |
| „Was kann ich von Ben runterladen?“ | Bens Freigaben an mich (`Files`), kein Download. |
| „Zeig die Freigaben, die ich für Dmitri erteilt habe.“ | Meine Freigaben an Dmitri (`AccessHere`), nicht seine Dateien. |
| „What permissions did I hand out to Anna?“ | Annas Rechte hier (`AccessHere`). |
| „Was darf ich auf Annas Rechner?“ | Meine Rechte dort (`AccessThere`). |
| „Was ist mit den Berechtigungen von Anna?“ | Richtung klären: Anna hier oder ich dort? |
| „Führ das Docker-Werkzeug bei Anna aus.“ | Vorhandenes Werkzeug benutzen (`Use`), kein neues Tool, kein Aufruf. |
| „Erstelle ein neues Tool für Anna.“ | Neues Tool (`Tool`), kein Versand. |
| „Welche Aufgaben habe ich bei Anna?“ | Aufgaben (`Tasks`), keine Tool-Erstellung. |
| „Hör auf, mit Ben zu teilen.“ | Erklären, dass nichts beendet wurde; Weg zur betreffenden Freigabe, keine Liste von Bens Dateien. |
| „Welche Agenten hat Ben?“ / „Welche Agenten habe ich?“ | Fremde und eigene Agenten unterscheiden, keine Neuanlage. |

**Umsetzung:** In [words.rs](src/daemon/chat/words.rs) und [chat.rs](src/daemon/chat.rs) Wortgruppen, Rollen und Richtung gemeinsam auswerten. Varianten mit Bindestrich, getrennten Verben, englischen Besitzformen und Verneinung ergänzen. Keine Sonderregel pro Testsatz. Bei zwei plausiblen Deutungen beide benennen; bei fehlendem Ziel den Kontakt wählen lassen. Ein Nutzer ohne KI braucht bei einem Fehlschlag immer einen anklickbaren nächsten Schritt.

**Abnahme:** Alle Tabellenfälle und ihre Gegenrichtungen stimmen. Die bisherigen Katalogtests bleiben grün. Auch bei mehrdeutigen Namen, fehlender Freigabe oder leerer Aufgabenliste wird weder ein anderes Ziel gewählt noch eine Aktion ausgeführt.

## 5. I3 – Verstehen messen, nicht vermuten

**Prüfsatz vor der nächsten Anpassung festlegen.** Mindestens 300 bisher nicht zur Entwicklung benutzte Eingaben über mindestens 30 Aufgabenvarianten, Deutsch und Englisch. Alle 13 Intents sowie die acht Seitenziele abdecken. Neben Einzelanfragen auch Folgen wie „Welcher Ben?“ → „Bürorechner“, Themenwechsel, Verneinungen, unbekannte Ziele und unpassende Fragen einplanen.

Jeder Fall legt vorab fest: Sprache, fiktive Kontakte und Geräte, Ausgangszustand, Eingabe, erwartete Karte oder Rückfrage, Ziel, Richtung und was **nicht** passieren darf. Mehrdeutige Fälle getrennt kennzeichnen. Den Prüfstand auf den bekannten Beispielen entwickeln. Wird ein Prüfbeispiel anschließend zum Anpassen der Regeln benutzt, wandert es in die Regressionstests und wird für die nächste unabhängige Messung ersetzt.

**Drei getrennte Ergebnisse:**

1. Lokaler Weg auf der Startseite, vom Satz bis zur angezeigten Karte.
2. KI-Doubles für den Vertrag: gültige Antwort, `continue`, unbekannte Ausgabe, Fehler, Stopp, Zeitüberschreitung und verspätete Antwort. Das misst Robustheit, keine Modellqualität.
3. Führendes Programm mit dem aktuellen `LEAD_RULES` und realistischem, rein erfundenem Gesprächskontext. Nur nach ausdrücklicher Freigabe eines manuellen Laufs mit Programm, Umfang und Kostenrahmen. Ohne diesen Lauf lautet das Ergebnis **nicht gemessen**. Kein echtes KI-Programm in CI.

**Auswertung in [CHECKS.md](CHECKS.md):** Commit, Plattform, Programm/Modell/Version, Fallzahl, Treffer als Bruch und Prozent, unnötige Rückfragen, falsche Karten, falsche Ziele/Richtungen, Fallbacks, Fehler, Median und p95. Nach Sprache und Weg trennen. KI-Fehler mit erfolgreichem lokalen Fallback als geretteten Ablauf, nicht als Modelltreffer zählen.

**Zielwerte aus [CHAT-SPEC.md, § 9](CHAT-SPEC.md):**

- [x] (lokaler Weg; führende KI nicht gemessen) Mindestens 95 % der eindeutigen Standardanfragen je geprüftem Weg zeigen die richtige Karte **mit richtigem Ziel und richtiger Richtung**. Eine unnötige Rückfrage zählt nicht als exakter Treffer.
- [x] (lokaler Weg) Alle folgenreichen Mehrdeutigkeiten werden geklärt. Keine Empfängerverwechslung, keine vertauschte Berechtigungsrichtung, keine unbeabsichtigte fachliche Aktion. Ein solcher Fehler wiegt schwerer als die Gesamtquote.
- [x] (lokaler Weg) Lokal p95 über mindestens 30 Durchläufe je Weg: sichtbare Reaktion auf Schnellaktion unter 100 ms, Kontaktliste unter 300 ms, eindeutige Frage bis Karte unter 500 ms. KI-Ziel möglichst unter 2 s; Wartezeit und Abbruch separat prüfen. Keine Wartezeit auf entfernte Daten als lokale Renderzeit ausgeben.

## 6. I4 – Aufräumen mit und ohne Neustart

[chat/memory.rs](src/daemon/chat/memory.rs) filtert den Hauptverlauf beim Einlesen nach gültigen Kontakten. Die stündliche Bereinigung prüft dort bisher nur das Alter. [Der bestehende Test](tests/chat_memory.rs) startet direkt nach dem Entfernen neu.

**Ziel:** Beim Start und spätestens beim nächsten regulären Aufräumen gelten dieselben Kriterien. Entfernte Kontakte anhand der Geräte-ID erkennen. Betroffene Karten, private Nebenverläufe, offene Ordnerlisten und zugehörige Bearbeitungsbezüge aus dem Gespräch entfernen. Andere Kontakte und allgemeine Karten behalten. Keine fachlichen Entwürfe im Rahmen der Chatbereinigung löschen.

- [x] Anna und zwei Geräte namens Ben anlegen. Eine Karte pro Gerät und eine allgemeine Karte erzeugen. Ein Gerät entfernen, `memory::prune` **vor dem Neustart** aufrufen. Speicher und gespeicherte Verweise prüfen. Nach Neustart bleibt das Ergebnis gleich.
- [x] Sind alle Schritte älter als sieben Tage, erscheint weder beim Start noch im laufenden Betrieb „Weiter mit …“ aus einem verwaisten Gesprächsbezug. Den gespeicherten Fachentwurf weiterhin über die reguläre Ansicht erreichen.
- [x] Maximal 30 Schritte, keine gespeicherten Freitexte, kein neuer KI-Lauf. Wiederholtes Aufräumen ändert am Ergebnis nichts.

## 7. I5 – Verständlich erklären, was die KI liest

**Heute:** [lead_prompt](src/http/chat_ui.rs) nimmt bis zu vier frühere eigene Eingaben hinzu, auch aus der Zeit vor dem Einschalten. [Der Hinweis](src/http/text.rs) schließt Dateinamen absolut aus, obwohl sie in selbst geschriebenen Sätzen stehen können.

**Vorgeschlagene Änderung zu § 11:** Mit jedem Einschalten oder Programmwechsel beginnt der Textkontext neu. Keine früher lokal eingegebenen Sätze nachreichen. Ausnahme: Beim ausdrücklich beschrifteten „Let … read this and every sentence“ gehört genau der angezeigte Satz dazu. Die abstrakte Bezeichnung des offenen Schritts bleibt zulässig. Keine zusätzliche Speicherung des Wortlauts.

**Textvorschlag für den Schalter** (Programmname einsetzen, UI wie bisher englisch):

> Claude Code will read what you type here and up to four earlier questions since you turned it on. It also gets what Klopf showed, what’s open, and the names of your contacts and their computers. This goes to its provider and may cost you.
>
> Klopf doesn’t add files, messages, tools or scripts. If you type a filename or paste text here, the program can read it too.

- [x] Vor dem Klick sind Umfang, Programm, Anbieterweitergabe und mögliche Kosten sichtbar. Am Feld bleiben aktives Programm und Ausschalten sichtbar.
- [x] Mit markierten Testeingaben im KI-Double prüfen: vor dem Einschalten, nach dem Einschalten, nach Ausschalten und erneutem Einschalten, nach Programmwechsel und Neustart. Nur der jeweils erlaubte Kontext kommt an.
- [x] „Mit … verstehen“ für einen einzelnen Satz bleibt getrennt. Private Fragen im Kontaktchat starten nie ein KI-Programm. Referenz und UI-Texte beschreiben dasselbe Verhalten.

## 8. I6 – Acht Browserabläufe als Regressionstests

Echte Browser gegen isolierte Testinstanzen mit erfundenen Daten und KI-Doubles. Bestehende Browserhilfen zuerst prüfen. Ein zusätzlicher Testtreiber gehört nur in die Entwicklungsumgebung, nicht ins ausgelieferte Binary. Pro Lauf unerwartete JavaScript-Fehler als Fehler werten; nicht allein HTML oder Screenshots vergleichen.

| Nr. | Ablauf | Was der Test beobachtet |
| --- | --- | --- |
| 1 | Ersteinrichtung → Ziel wählen oder überspringen → neu laden | Richtiger nächster Schritt, keine wiederkehrende Einstiegsfrage nach Abschluss. |
| 2 | Auf `/` Frage absenden → Antwort → Folgefrage | Karte erscheint, Feld ist erreichbar, Fokus und Scrollposition passen. |
| 3 | Offene Entscheidung → Frage stellen → weitere Entscheidung kommt an | Entscheidungen bleiben auffindbar, einmal angezeigte Angaben verschwinden nicht, die gelesene Antwort springt nicht aus dem Blick. |
| 4 | Notiz an Ben beginnen → privat fragen → zurück; Gegenrichtung prüfen | Text, Empfänger und Anhang bleiben im richtigen Feld. Die private Frage wird keine Notiz. |
| 5 | Tool für Anna beginnen → Bens Dateien → fortsetzen | Ursprüngliches Ziel und Entwurf bleiben erhalten; ein zweiter Bearbeitungsvorgang fragt nach. |
| 6 | Verzögertes KI-Double → weitertippen oder stoppen | Nur die aktuelle Antwort bestimmt die letzte Karte. Kein ewiger Ladezustand. |
| 7 | Bei 375 px per Tastatur eine lange Karte bedienen | Keine horizontale Überbreite, sichtbarer Fokus, Entscheidung und Eingabefeld erreichbar. |
| 8 | Frühere Karte nach Ende einer Freigabe erneut anzeigen | Aktueller Zustand statt alter Abrufmöglichkeit. Kein automatischer Download. |

**Abnahme:** Wiederholbarer Chromium-Lauf auf Desktop und schmaler Ansicht; helle und dunkle Darstellung abdecken. Kernweg Frage → Karte → Zurück zusätzlich ohne JavaScript. Vor öffentlicher Freigabe Firefox, Safari, ein echtes Telefon und einen Screenreader gezielt prüfen. Getestete Plattformen, Aufruf und bekannte Lücken in `CHECKS.md` festhalten. Eine simulierte Breite ist kein Test auf einem echten Telefon.

## 9. I7 – Ein Anfang, der ein Problem löst

**Hypothese:** „Ich möchte eine Datei von meinem anderen Computer holen“ ist für Erstnutzer leichter zu wählen als „Verbinden“. Den heutigen C9-Einstieg mit einer Variante vergleichen, die das gewünschte Ergebnis zuerst nennt. Nicht beide Einstiege dauerhaft nebeneinander anzeigen.

| Mögliche Beschriftung | Nächster vorhandener Weg |
| --- | --- |
| Access files on my other computer | Verbindung wählen oder erklären, danach empfangene Freigaben anzeigen. |
| Share a folder with someone | Bestehendes C9-Ziel „Ordner teilen“, einschließlich fehlender Verbindung. |
| Let my AI work with someone else's AI | Eigene Agenten zeigen oder anlegen; Verbindung und Sichtbarkeit getrennt erklären. |
| Automate something together | Kontakt wählen, vorhandene Werkzeuge und Aufgaben zeigen oder einen Vorschlag beginnen. |
| Show me what you can do | Zunächst vorhandene Übersicht mit Beispielen; Demo erst nach I8 versprechen. |

Freitext und „Not now“ bleiben verfügbar. Die Auswahl erzeugt keine Verbindung, Freigabe, Sichtbarkeit oder KI-Kosten. Den bereits eingerichteten Nutzern kein neues Pflicht-Onboarding zeigen.

**Test mit 5–10 Personen, die Klopf nicht kennen:** Auf vorbereiteten Testgeräten Reihenfolge der Varianten abwechseln, gleichwertige Aufgaben verwenden. Keine Bedienhinweise vor dem ersten Versuch. Die Person soll beispielsweise den Montagsbericht von Annas Rechner finden, herausfinden, was Anna auf ihrem Computer darf, und einen Vorschlag bis zur Vorschau bringen, ohne ihn zu senden.

- Vorab je Aufgabe den Endpunkt festlegen. Zeit bis zum ersten sinnvollen Ergebnis, Hilfe, Abbruchstelle und Fehlwege dokumentieren. Einrichtung und vorbereitete Testdaten getrennt ausweisen.
- Danach fragen: „An wen ging das gerade?“, „Was darf Anna jetzt?“ und „Was passiert beim nächsten Mal?“ Keine Namen, Mitschriften privater Eingaben oder Produkttelemetrie erfassen.
- **Ziel:** Mindestens 80 % erreichen das erste Ziel ohne Hilfe. Absolute Zahlen je Variante berichten. Falsche Vorstellungen über Empfänger oder Folgen zuerst beheben. Die Variante nur übernehmen, wenn sie die Orientierung verbessert, ohne das Verständnis zu verschlechtern. Bei unklarem Ergebnis C9 behalten und erneut prüfen.

## 10. I8 – Optional: eine Minute mit Anna

**Hypothese:** Wer noch keinen zweiten Rechner und keinen Kontakt hat, versteht Klopf schneller durch eine kurze, selbst bediente Simulation als durch weitere Erklärungen. Erst bauen, wenn fehlende Gegenstellen oder fehlende Vorstellung vom Nutzen in I7 tatsächlich bremsen.

1. „Show me what you can do“ → „Try a demo“. Dauerhaft sichtbar: **Demo · Anna is fictional · Nothing leaves this demo.** Jederzeit beenden.
2. „Was hat Anna für mich freigegeben?“ → Beispielordner „Berichte“ → `Montagsbericht.pdf` → simulierte Vorschau. Der direkte Auswahlweg funktioniert auch ohne Texteingabe.
3. Anna möchte einmalig den Status eines Beispielrechners sehen. Die Karte zeigt Umfang und Empfänger. Die Person erlaubt oder lehnt **in der Simulation** ab und sieht die jeweilige Folge.
4. „Jetzt mit meinem eigenen Computer ausprobieren“ verlässt die Demo und zeigt den regulären Einstieg. Kein automatisches Verbinden.

**Grenze:** Ausschließlich fiktive Daten und flüchtiger Demozustand. Darstellung wiederverwenden, keine echten Aktionsformulare oder produktiven Aufrufe. Kein Kontakt, keine Dateiübertragung, keine KI, kein Skript, keine Änderung an Verlauf, Entwürfen oder Einstellungen. Auch bei bereits aktiver KI bleibt die Demo lokal. Verlassen und Neuladen entfernen den Demozustand.

**Abnahme:** Beide Entscheidungswege testen. Vorher und nachher sind echte Daten unverändert. In einem separaten Erstnutzertest erreichen mindestens 80 % in höchstens 60 Sekunden die simulierte Entscheidung und können erklären, warum Anna ohne ihre Zustimmung nichts erhalten hätte. Demo-Erfolg nicht als erfolgreichen echten Erstablauf zählen.

## 11. Freigabeentscheidung

| Nachweis | Konsequenz, wenn er fehlt |
| --- | --- |
| I1, I2 und I4: Zustandswechsel, Richtungen, Bereinigung und Regressionstests bestanden | Betroffenen Ablauf korrigieren, keinen stabilen Stand erklären. |
| I3 und I5: lokale Qualität gemessen, KI-Kontext geprüft, Programme getrennt bewertet | Keine alten Messwerte übertragen. Ungeprüfte KI-Varianten nicht als produktionsreif ausweisen. |
| I6: Browserläufe und Plattformprüfung; Rust-Tests, Formatierung und Clippy auf macOS und Linux | Fehlende Abdeckung konkret benennen und vor Freigabe nachholen. |
| I7: unabhängige Erstversuche mit dokumentierten Endpunkten | Keine Behauptung, dass das Onboarding leichter geworden ist. Bei unklarem Vergleich den bisherigen Einstieg behalten. |
| I8: Demo | Darf entfallen. Kein Grund, die übrigen Verbesserungen zurückzuhalten. |

Ergebnisse, Fehler und offene Prüfungen in [CHECKS.md](CHECKS.md) festhalten. Vor Veröffentlichung [Referenz](docs/reference.md), [UI-Spec](klopf-ui/SPEC-UI.md), [README](README.md) und [Changelog](CHANGELOG.md) nur für tatsächlich ausgeliefertes Verhalten aktualisieren. Eine Versionsnummer folgt aus der Freigabeentscheidung, nicht aus der Anzahl erledigter Pakete.
