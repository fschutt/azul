# Style of the translations

To ship a language, set `status = "released"` for it in `doc/l10n/languages.toml` once its catalog is complete.

## Tone

- Colloquial, short sentences, simple words. A sentence that needs a second reading is cut in two.
- The formal address: German always writes Sie.
- No idiom is carried over word for word, and no joke. Say what the English means. When a headline plays with words, write a
  plain sentence with the same message.
- US spelling in English. In the other languages the spelling of the language, and the typographic quotes of the language
  (German: the low opening and the high closing mark). A straight double quote is only in a mirror file.

## Names

- `Azul` and `Azlin` are terms (`{ -azul }`, `{ -azlin }`) and stay as they are in every language.
- The names of the products and the apps are translated per language. Where the language uses the English word, as German does
  for Mail, Chat, Code, Review and Builder, the English word is the name.
- An acronym is kept or replaced as the language writes it. German keeps CI, SDK, API, UI, WASM and GUI and joins a word to them
  with a hyphen: Sync-SDK, UI-Framework, WASM-CI.
- A message with a name must read well without the name changing its case. Put the name after a noun or in front of a
  compound, never in a place where the grammar declines it: "der Speicherserver von { -azlin }", "das { -azlin }-Projekt".

## What stays English

Code, commands, flags, file names, addresses, the names of environment variables and the text of a terminal panel. A key name on
the keyboard follows the keyboard of the language (Ctrl is Strg in German).

## Numbers, dates, units

- Numbers follow the language: German writes 1.234,5 and the count of a plural message is a variable, never a word.
- A date is written out in the language (17. Dezember 2026) or as ISO digits in a table.
- A unit has a space before it (12 MB), and the symbol stays.

## Length of a slot

A slot is the place a text has: a menu entry, a button, a headline. The translation fits where the English does.

- A menu entry or a button is at most 30 percent longer than its English, and at most 24 characters.
- A headline is at most 30 percent longer than its English.
- A slot that does not hold the words gets shorter words, not a smaller font.

`azul-doc l10n report --lang de` lists the long ones.

## Glossary of the German picks

This file is plain ASCII, so the umlauts are written ae, oe and ue here. The catalogs hold the real letters.

- Workspace: Arbeitsbereich
- Overview: Ueberblick
- Guide: Anleitung
- Documentation: Dokumentation
- Reference: Referenz
- Donate: Spenden
- Storage Server: Speicherserver
- Sync SDK: Sync-SDK
- WASM CI: WASM-CI
- ShareDot Pages: ShareDot Seiten
- Page Proxy: Seiten-Proxy
- Calendar, Notes, Tasks, Contacts: Kalender, Notizen, Aufgaben, Kontakte
- Passwords: Passwoerter
- Sheets, Writer, Present: Tabellen, Dokumente, Praesentationen
- Review Companion: Review-Begleiter
- run (of a job): Lauf
- runner: Runner
- machine, device: Rechner, Geraet
- encrypted: verschluesselt
- download: Download, herunterladen
- beta: Beta

Drive, Mail, Meet, Chat, Code, Review, Builder, Blog, Widgets, Reftests, FAQ and Releases stay as they are.

## German slots that run long

German text is about a third longer than English. These slots grow the most (characters of the English, then of the German), so
a design with a fixed width has to give them room. 77 of the 495 German keys are more than 30 percent longer. The list is made
by comparing the two catalogs, tags and variables left out.

- `pp-sdk-uc-estimate-sync-name`: 22 to 48
- `pp-sdk-uc-list-sync-files-name`: 17 to 33
- `pp-sdk-uc-sync-problems-name`: 19 to 35
- `pp-sdk-uc-move-copy-name`: 19 to 32
- `pp-storage-headline`: 38 to 65
- `pp-storage-intro`: 113 to 176
- `pp-ci-f1-name`: 13 to 22
- `pp-ci-cta`: 50 to 80
- `nav-short-workspace`, `nav-product-workspace`, `nav-page-app-workspace`: 9 to 14
- the widgets page: the group names "Wiring up" (9 to 22), "Basic controls" (14 to 27), "Wizard controls" (15 to 26) and "Life of a node" (14 to 24)
- the notify page: "Get notified" (12 to 21), the button "Notify me" (9 to 15) and the error line (52 to 83)
