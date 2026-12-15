# Klopf Chat – C0: Bestandsaufnahme

**Zu:** [CHAT-SPEC.md](CHAT-SPEC.md), Schritt C0 · **Stand:** 15. Dezember 2026 · **Code:** `chatdev` auf `2973c9b` (0.7.1 plus Spec)

C0 verlangt: Pro Weg ist bekannt, welche Aktion lokal ist, wen sie erreicht und was heute ausdrücklich bestätigt wird. Dieses Dokument hält das für die fünf Abnahmewege A–E fest und ordnet Bausteine, Seiteneffekte, Datenquellen und Tests zu.

## Wie geprüft wurde

- **Code gelesen:** die Handler der fünf Wege und die Fachfunktionen dahinter.
- **Durchgeklickt:** zwei eigene Test-Instanzen (Anna · Office Mac, Ben · Bürorechner) mit Beispieldateien, 0.7.1, Browser 1024 × 768, ohne KI-Lauf. Nach jedem Klick wurde in beiden Datenbanken gezählt, was dazukam: Nachrichten, Ereignisse, Abrufe, Entscheidungen.
- **Nicht geprüft:** 375 px, ohne JavaScript, dunkel/hell, die KI-Wege (Schreiben, Prüfen), ein nicht erreichbarer Rechner, gleichnamige Kontakte. Die Tests je Weg sind nach Namen zugeordnet, nicht einzeln gelesen.

Klicks zählen ab Klopfs Startseite; Felder sind getippte Eingaben.

## Die fünf Wege heute

| Weg | Heute im Portal | Klicks | Erreicht die Gegenseite | Ausdrücklich bestätigt |
| --- | --- | --- | --- | --- |
| A · Kontakte | Seitenliste auf jeder Seite; am Telefon `/people` | 0 | nein | nichts |
| B · Dateien von Ben | Ben → Folders → Ordner → Get | 4 | ja, ab dem Klick auf „Folders“ | nur „Get“ |
| C · Was darf Anna hier | Anna → What Anna may do | 2 | nein | jede Änderung einzeln |
| C · Was darf ich dort | Anna → Work on Anna's computer | 2 | ja, schon beim Öffnen | nichts |
| D · Tool, Bens Seite | Anna → Work on … → Other ways → Write it yourself → 3 Felder → Add to the draft → Send to Anna | 6 + 3 Felder | ja, mit „Send to Anna“ (und beim Öffnen) | „Send to Anna“, ein Klick |
| D · Tool, Annas Seite | Open Ben's conversation → Approve | 2 | ja, die Antwort | „Approve“ oder „Decline“ |
| E · Eigener Agent | Advanced → Agents → 2 Felder → Add agent → Let your AI write … → Other ways → Write it yourself → 1 Feld → Save it as the draft → Anna ankreuzen → Use this script → Show it to Anna | 10 + 3 Felder | bis „Use this script“ nein | Anlegen, Verwenden, Zeigen je einzeln |

### A · „Zeig mir meine Kontakte.“

- **Wo:** [side.rs](src/http/side.rs) `side_list` und `rows`; die Kontaktseite mit Klopfen und Sperren ist [ui.rs](src/http/ui.rs) `contacts_page` unter Advanced.
- **Daten, alle lokal:** `store.contacts()`, `store.reach()`, `store.waiting_approvals()`, gehaltene Nachrichten, offene Bitten, Notizen.
- **Passt schon zur Spec:** `Mark` kennt nur „reached 10:05“, „not reachable since …“ und „locked“, nie „online“. Die Zeile zeigt Name, Gerät, Marke und die Zahl der wartenden Entscheidungen.
- **Seiteneffekt bei der Auswahl:** Das Gespräch zu öffnen markiert die Notizen des Kontakts als gesehen ([conversation.rs](src/http/conversation.rs) `page` → [notes.rs](src/http/notes.rs) `mark_seen`). Das ist lokal und sendet nichts.
- **Für die `ContactCard`:** `rows()` liefert alles; es ist heute privat in `side.rs` und muss nur sichtbar werden. Bei null Kontakten gibt es `/link`.

### B · „Was kann ich von Ben herunterladen?“

- **Wo:** [folders_ui.rs](src/http/folders_ui.rs): `page`, `content`, `list_theirs`, Aktion `get`.
- **Lokal bekannt:** die Freigaben selbst (`grants`, Richtung `Received`: Name, Ablauf) und frühere Abrufe (`fetches`). Dateilisten werden nicht gespeichert, nur 60 Sekunden im Speicher gehalten.
- **Erreicht Ben:** Jede Dateiliste kommt von Bens Rechner (`documents::list`, bis 20 Sekunden) und wird dort als Ereignis `list` festgehalten. Gemessen: nach „Folders“ 1 Ereignis bei Ben, nach „November“ 2.
- **Der erste Klick fragt schon an:** Teilt Anna selbst nichts, öffnet das Fenster sofort Bens ersten Ordner und listet ihn. Teilt Anna etwas, steht ihr eigener Ordner vorn (`mine.first()` vor `theirs.first()`).
- **Bestätigt:** „Get“ startet den Abruf (`fetches::start_for_person`). Im Test kam die Datei ohne Rückfrage an; beide Seiten haben einen Beleg, und Ben sieht „Anna read bestellungen.csv from berichte. Receipt saved.“ Braucht ein Pfad Bens OK, wartet der Abruf bei Ben (`ask_person`).
- **Zustände gibt es schon getrennt:** leer (`POINT_EMPTY`), nicht erreichbar, Update nötig, nicht gelistet, Agent verborgen, abgelehnt mit Grund. Eine fehlgeschlagene Abfrage ist heute kein leerer Ordner.
- **Für die `FileBrowserCard`:** `content`, `entry_row` und `list_theirs` sind an das Fenster über dem Gespräch gebunden (`page` ruft `conversation::page` und damit `mark_seen`). Die Karte braucht eine eigene Hülle: erst die lokalen Freigaben, die Liste erst nach dem ausdrücklichen Öffnen.

### C · „Was darf Anna auf meinem Computer?“ und die Gegenrichtung

- **Hier, lokal:** [sheet.rs](src/http/sheet.rs) `page`. Die Seite zeigt Lesewerkzeuge mit „at any time“, genehmigte Werkzeuge mit „Take away“, „may propose tasks“ mit Höchstdauer, geteilte Ordner mit Ende, die Dateitypen, die Aufzeichnungen und das Sperren. Beim Öffnen kam im Test nichts bei Anna an.
- **Fehlt auf der Seite:** welche Agenten Anna sieht und wer sie starten darf. Das steht unter „Advanced: nickname, agents, …“ (`contact_advanced`) und auf `/agents`.
- **Dort, nicht lokal:** [work_ui.rs](src/http/work_ui.rs) `work_get` fragt beim Öffnen Annas Rechner: `agents::ask_soon`, dann `work::ask_what_i_may` (Nachricht `task.tools` an Annas `tasks`; nach einer Genehmigung auch `help` an `diagnose`). Gemessen: 1 Nachricht hin, 1 Antwort zurück, ohne weiteren Klick. Auch die Antwort auf ein Formular der Seite ist wieder `show` und kann erneut fragen, etwa wenn Anna inzwischen entschieden hat.
- **Ohne Anfrage lesbar:** `why_not` (PIN fehlt, altes Klopf, noch unbekannt, nicht erlaubt), `work::known_tools`, `work::tasks`, `work::looks`, `work::requests` lesen nur, was Annas Rechner zuletzt gesagt hat.
- **Für die `PermissionCard`:** Es gibt keine eine Quelle. Sie setzt sich aus dem Blatt, den Agenten-Schaltern und, für die Gegenrichtung, den zuletzt bekannten Antworten zusammen. Jede neue Abfrage braucht einen eigenen Knopf (heute „Ask again“).

### D · „Erstelle ein neues Tool“ → „Schick das Anna zum Approve“

**Bens Seite**

- **Wo:** [work_ui.rs](src/http/work_ui.rs) `write_card`, `form_page`, `thing_form`, `draft_card`, `draft_act`; [work.rs](src/daemon/work.rs) `Draft`, `save_draft`, `send_draft`, `place_written`.
- **Der Entwurf** ist ein Eintrag je Kontakt (`work_draft:<Kontakt>` in den Einstellungen) und übersteht Neustarts. Er kann mehrere Werkzeuge, eine Aufgabe, eine Änderung und Wegnahmen enthalten. Das passt zur Spec: ein Entwurf, zwei Ansichten.
- **Das Formular** `/work/new` liest nur und fragt niemanden. Es ist der Baustein für die `ToolDraftCard`.
- **„Selbst schreiben“ ist versteckt:** Sobald ein KI-Programm gefunden ist, liegt „Write it yourself“ hinter „Other ways“.
- **Der Entwurf zeigt das Kommando nicht:** In „What goes to Anna“ stehen Satz und Art; das Kommando sieht man nur über „Change“.
- **„Send to Anna“ ist ein Klick** ohne Vorschau und ohne Fassung im Formular. Ein zweiter Tab kann den Entwurf ändern, und der alte Knopf sendet dann den neuen Stand.
- **Erreicht Anna:** `send_draft` schickt den Vorschlag an Annas `tasks`. Geschriebene Programme legt `place_written` vorher in Klopfs Ordner und teilt ihn; das ist eine zweite Nachricht.
- **Status danach** stimmt mit der Spec überein: „Waits at Anna … since 00:01“, später angenommen oder „Anna declined it.“

**Annas Seite**

- **Wo:** [conversation.rs](src/http/conversation.rs) `decisions`, `tool_line`, `looks_choice`, `guided`; [check_ui.rs](src/http/check_ui.rs); [ui.rs](src/http/ui.rs) `approval_action`.
- **Die Karte** steht in Bens Gespräch; die Startseite verweist nur darauf („1 decision waits for you in Ben's conversation“). Das ist schon, was die Spec will.
- **Genehmigen führt nichts aus:** Nach „Approve“ lief bei Anna kein Werkzeug. Bens offene Seite hat von selbst nur `help` gefragt, also was er jetzt ansehen darf.
- **Das Häkchen** „Ben may look at this at any time“ ist vorausgewählt (`looks_choice`), wie die Spec festhält. Ein Klick auf „Approve“ hat im Test „at any time“ erlaubt.

### E · „Erstelle mir einen Agenten.“

- **Wo:** [ui.rs](src/http/ui.rs) `agents_page`, `add_agent`, `agent_visibility`; [script_ui.rs](src/http/script_ui.rs); [scripts.rs](src/daemon/scripts.rs).
- **Lokal** bis einschließlich „Use this script“: Im Test kam bis dahin bei Anna nichts an. „Show it to Anna“ macht den Agenten für Anna sichtbar; dieser letzte Klick wurde nicht ausgeführt.
- **Die Schritte sind schon getrennt**, wie die Spec es verlangt: „Add agent“ legt verborgen an („Visible to nobody“), der Entwurf des Skripts ist „Not in use yet“, „Use this script“ gilt für genau die gelesene Fassung (sha256 im Formular) und fragt, wer starten darf, „Show it to Anna“ ist ein eigener Knopf.
- **Kein Test-Knopf** vorhanden, auch das passt.
- **Der Weg ist lang und liegt unter Advanced.** Hier ist der Gewinn durch den Chat am größten.

## Seiten, die beim bloßen Öffnen etwas tun

Die Spec verlangt, dass eine private Frage und das Nachzeichnen alter Karten nichts auslösen. Diese Seitenfunktionen dürfen Karten deshalb nicht einfach aufrufen:

| Seite | Was das Öffnen tut | Wer es merkt |
| --- | --- | --- |
| `/contacts/{id}` | markiert Notizen als gesehen | nur lokal |
| `/contacts/{id}/folders` | dasselbe, und listet einen Ordner des Kontakts | der Kontakt: Ereignis `list` |
| `/contacts/{id}/work` und jede Antwort ihrer Formulare | fragt Agenten, Werkzeuge und Lesbares ab | der Kontakt: Nachrichten an `tasks` und `diagnose` |
| `/advanced` | startet gefundene KI-Programme mit `--version` und der Login-Abfrage, höchstens alle zehn Minuten | niemand außerhalb; kein KI-Lauf |

Ohne Wirkung nach außen, im Test an den Zählern geprüft: das Blatt, `/agents`, `/agents/{name}/script`, `/work/new`.

## Was im heutigen Portal auffiel

### Die Genehmigung zeigt das Kommando nicht

Hat ein Werkzeug kein Programm, sondern nur ein Kommando, zeigt Annas Karte allein Bens Satz. Im Test hieß ein Werkzeug „Show the time on this computer“, als „looks“ markiert, mit dem Kommando `/bin/sh -c "echo …"`. Die Karte zeigte den Satz, das vorausgewählte Häkchen „at any time“ und „Approve“. Das Kommando stand nirgends auf der Seite. `klopf approvals` zeigt dafür eine Zeile `runs:` (beim ersten Testwerkzeug `runs: /bin/date`); die Daten sind da (`ProposedTool.run`), nur `tool_line` gibt sie nicht aus. Geprüft an der einfachen Karte im Gespräch, nicht an der geführten Genehmigung.

Satz und Art sind Bens Angaben. Zusammen mit dem vorausgewählten Häkchen kann ein Klick ein beliebiges Kommando „jederzeit“ erlauben, ohne dass Anna es gesehen hat. Das betrifft das veröffentlichte 0.7.1 und ist unabhängig vom Chat. Der Testvorschlag wurde abgelehnt.

### Weitere Punkte

- **Fassung beim Senden:** „Send to Anna“ prüft keine Fassung. Die Skriptseite kann das schon (sha256); der Versand braucht dasselbe, bevor C5 „genau die überprüfte Fassung“ zusagen kann.
- **Versandvorschau:** Eine Ansicht, die alle Teile des Entwurfs mit Kommandos zeigt, gibt es nicht. `review_send` ist ein neuer Baustein.
- **Startseite:** „Klopf does not read free text. It asks, and you answer with a button.“ steht in Klopfs Gespräch und wird in [tests/klopf_conversation.rs](tests/klopf_conversation.rs) geprüft. In der Preview bleibt beides; beim Tausch der Startseite ändern sich Satz, Test und SPEC-UI zusammen.
- **Ersteinrichtung:** „Klopf starts with this computer from now on.“ steht auch dann da, wenn Klopf mit `klopf daemon` läuft und kein Dienst eingerichtet ist. Für C9 vormerken.
- **KI-Programme:** Eine Instanz findet die echten Programme über den PATH. Chat-Tests brauchen wie bisher Stellvertreter.

## Tests je Weg

Zugeordnet nach Namen der Testfunktionen; beim Schreiben der Chat-Tests einzeln lesen.

| Weg | Vorhandene Tests als Referenz |
| --- | --- |
| A | [web_ui.rs](tests/web_ui.rs), [portal.rs](tests/portal.rs), [one_way.rs](tests/one_way.rs) `the_list_of_contacts_is_a_page_for_a_phone` |
| B | [folders.rs](tests/folders.rs) `the_folders_window_shows_both_sides_gets_a_file_and_stops_a_share`, [fetches.rs](tests/fetches.rs), [documents.rs](tests/documents.rs), [notes.rs](tests/notes.rs) |
| C | [sheet.rs](tests/sheet.rs), [agent_access.rs](tests/agent_access.rs), [agents.rs](tests/agents.rs), [work.rs](tests/work.rs) `a_contact_who_does_not_let_the_person_propose_shows_no_work` |
| D | [work.rs](tests/work.rs), [one_way.rs](tests/one_way.rs), [write.rs](tests/write.rs), [approvals.rs](tests/approvals.rs), [check.rs](tests/check.rs), [task_flow.rs](tests/task_flow.rs) |
| E | [agents.rs](tests/agents.rs), [scripts.rs](tests/scripts.rs), [on_message.rs](tests/on_message.rs) |

## Was daraus für C1–C3 folgt

- **Karten rufen Fachfunktionen, keine Seitenfunktionen.** `rows`, `active` (Freigaben), `why_not`, `work::draft`, `work::known_tools`, `scripts::draft` lesen nur. `conversation::page`, `folders_ui::page` und `work_ui::show` tun mehr und bleiben den Vollansichten vorbehalten.
- **Jede Abfrage beim Gegenüber bekommt einen eigenen Knopf.** Die Karte sagt vorher, dass Ben die Abfrage sieht, und zeigt bis dahin den zuletzt bekannten Stand mit Zeitpunkt.
- **A und C (hier) sind rein lokal** und damit die ersten Karten. B braucht die zweistufige Dateiansicht. D und E beginnen in C3 mit Zielauswahl und der Übergabe an `/work/new` und `/agents`.
- **Der größte Gewinn liegt bei D und E:** sechs und zehn Klicks, beide hinter „Advanced“ oder „Other ways“. A ist heute schon null Klicks; dort ist die Karte vor allem für das Telefon und für die Folgefrage nützlich.
- **Vor C5 offen:** die Fassung beim Senden, die Versandvorschau, das Kommando in der Genehmigung und das vorausgewählte Häkchen.
