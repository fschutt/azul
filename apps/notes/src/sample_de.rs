//! The library of [`crate::sample`] in German: for each sample note, in its order, the notebook, the title, the tags and the text.

pub(crate) struct German {
    pub notebook: &'static str,
    pub title: &'static str,
    pub tags: &'static [&'static str],
    pub body: &'static str,
}

/// The empty notebook of the sample.
pub(crate) static ARCHIVE: &str = "Archiv";

pub(crate) static NOTES: [German; 13] = [
    German {
        notebook: "Arbeit/Klausur",
        title: "Ablauf der Klausur",
        tags: &["planung", "arbeit"],
        body: "# Ziele\n\n- Uns auf die **Schwerpunkte für Q4** einigen\n- Den Tag der Veröffentlichung festlegen\n  - vor den Feiertagen\n\n## Checkliste\n\n- [x] Raum buchen\n- [ ] Ablauf drucken\n- [ ] Link zur Einwahl schicken\n\n> Vormittags entscheiden, nachmittags wandern.\n\nZum Ort: [das Haus am See](https://example.org/lake-house).\n",
    },
    German {
        notebook: "Arbeit/Besprechungen",
        title: "Notizen der Morgenrunde",
        tags: &["team"],
        body: "**Kai:** wartet auf den Build-Cache.\n\n**Mia:** liefert heute die Korrektur der *Suche*.\n\n1. Den Cache auf einem leeren Volume noch einmal versuchen\n2. Den wackligen Test zu zweit ansehen\n",
    },
    German {
        notebook: "Privat",
        title: "Packliste",
        tags: &["reise"],
        body: "- [x] Reisepass\n- [ ] Ladegerät\n- [ ] Regenjacke\n- [ ] Buch für den Zug\n",
    },
    German {
        notebook: "Privat/Rezepte",
        title: "Pfannkuchen",
        tags: &["rezepte", "morgens"],
        body: "## Zutaten\n\n- 200 g Mehl\n- 2 Eier\n- 300 ml Milch\n- eine Prise Salz\n\n## Zubereitung\n\n1. Alles zu einem glatten Teig verrühren\n2. 20 Minuten ruhen lassen\n3. Dünn ausbacken, einmal wenden\n",
    },
    German {
        notebook: "Arbeit",
        title: "Skript für die Veröffentlichung",
        tags: &["ideen", "arbeit"],
        body: "Eine Veröffentlichung sind drei Befehle:\n\n```sh\ncargo build --release\n./scripts/sign.sh target/release/AzNotes\n./scripts/upload.sh\n```\n\n`sign.sh` nur auf dem Build-Rechner ausführen.\n",
    },
    German {
        notebook: "Lesen",
        title: "Lesekreis: Dune",
        tags: &["lesen"],
        body: "Kapitel 1-12 bis Donnerstag.\n\n> Ich darf mich nicht fürchten. Die Furcht tötet das Bewusstsein.\n\nFragen:\n\n- Warum vertraut Paul der Ausbildung durch Jessica?\n- Was *kostet* das Spice?\n",
    },
    German {
        notebook: "Lesen",
        title: "Artikel zum Lesen",
        tags: &["lesen", "ideen"],
        body: "- [Local-first software](https://www.inkandswitch.com/local-first/)\n- [Die Spezifikation von CommonMark](https://spec.commonmark.org/)\n- ~~Die alte Wiki-Seite~~ (verschoben)\n",
    },
    German {
        notebook: "Privat",
        title: "Gartenplan",
        tags: &["ideen"],
        body: "Zwei Beete am Zaun, Kräuter an der Tür.\n\n---\n\nSamen vor **März** bestellen.\n",
    },
    German {
        notebook: "Arbeit/Design",
        title: "Neu in dieser Version",
        tags: &["design", "release"],
        body: "## Neu in 2.4\n\n- Die Fotoübersicht lädt doppelt so schnell\n- Alben lassen sich nach Datum oder Namen sortieren\n- Die Einstellungen haben ein Suchfeld\n\n## Bekannte Fehler\n\n- [ ] Dunkle Ansicht: Codeblöcke brauchen mehr Kontrast\n- [ ] Große Alben ruckeln auf dem alten Tablet\n\nDie ganze Liste steht im [Änderungsprotokoll](https://example.org/lantern/changelog).\n",
    },
    German {
        notebook: "Arbeit/Design",
        title: "Ideen",
        tags: &["ideen", "design"],
        body: "- Eine ruhigere leere Seite mit einem Satz und einem Knopf\n- Größere Flächen zum Antippen in den Einstellungen\n- Ein *stilles* dunkles Design zum Lesen am Abend\n\n> Mit der kleinsten Änderung anfangen, die jemand bemerkt.\n",
    },
    German {
        notebook: "Arbeit/Design",
        title: "Vor der Durchsicht",
        tags: &["design", "planung"],
        body: "## Vor der Durchsicht\n\n- [x] Symbole in 1x und 2x exportieren\n- [x] Farben aktualisieren\n- [ ] Kontrast jeder Beschriftung prüfen\n- [ ] Einen kurzen Rundgang aufnehmen\n- [ ] Dateien an Mia schicken\n",
    },
    German {
        notebook: "Arbeit/Release",
        title: "Plan für den Start",
        tags: &["release", "planung"],
        body: "## Zeitplan\n\n1. Am Montag den Zweig einfrieren\n2. Am Dienstag alle Tests laufen lassen\n3. Am Mittwoch die Neuerungen veröffentlichen\n\n## Zuständig\n\n**Kai:** Build und Signatur.\n\n**Mia:** Texte und Bilder.\n",
    },
    German {
        notebook: "Privat/Rezepte",
        title: "Tomatensuppe",
        tags: &["rezepte", "abendessen"],
        body: "## Zutaten\n\n- 1 kg reife Tomaten\n- 1 Zwiebel, 2 Zehen Knoblauch\n- ein Löffel Olivenöl\n- Basilikum und eine Prise Zucker\n\n## Zubereitung\n\n1. Zwiebel und Knoblauch im Öl glasig dünsten\n2. Tomaten dazugeben, 25 Minuten köcheln lassen\n3. Pürieren, abschmecken, mit Brot servieren\n",
    },
];
