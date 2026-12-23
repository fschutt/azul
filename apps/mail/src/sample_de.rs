//! The sample mailbox in German: the mails of [`crate::sample_showcase`] in their order, the words of the other mails, the folders.

/// One mail of the showcase: the name of its sender, its subject, its text and the name of its attachment (`""` for the English one).
pub(crate) struct German {
    pub from: &'static str,
    pub subject: &'static str,
    pub body: &'static str,
    pub attachment: &'static str,
}

pub(crate) static INBOX: [German; 12] = [
    German {
        from: "Mira Solberg",
        subject: "Angebot für Q4",
        body: "Guten Tag Frau Lovelace,\n\nvielen Dank für das Gespräch gestern. Hier ist das Angebot für das vierte Quartal: \
               zwölf Plakate, zwei Probedrucke und die Lieferung ins Studio bis zum 10. Dezember.\n\n\
               Wenn Ihnen der Zeitplan passt, buche ich die Druckzeit noch heute.\n\nMit freundlichen Grüßen\nMira Solberg",
        attachment: "",
    },
    German {
        from: "Orchard Credit Union",
        subject: "Ihr Kontoauszug für November ist da",
        body: "Guten Tag Frau Lovelace,\n\nIhr Kontoauszug für November liegt in der App bereit.\n\n\
               Zu Ihrer Sicherheit schicken wir den Auszug selbst nie per E-Mail.\n\nOrchard Credit Union",
        attachment: "",
    },
    German {
        from: "Kestrel Cloud",
        subject: "Rechnung 2026-11",
        body: "Guten Tag,\n\ndie Rechnung für November liegt bei. Der Betrag wird am 15. Dezember von Ihrem Konto \
               abgebucht.\n\nKestrel Cloud, Buchhaltung",
        attachment: "rechnung-2026-11.pdf",
    },
    German {
        from: "Noor Haddad",
        subject: "Re: Frühjahrskatalog: Probedruck und Papier",
        body: "Mir gefallen beide. Ich würde das matte Papier nehmen, die Farben wirken darauf besser.\n\n\
               > Tobias hat den Probedruck heute Nachmittag geschickt.\n> > Welches Papier möchten Sie, matt oder glänzend?\n\n\
               Noor",
        attachment: "",
    },
    German {
        from: "Tobias Wren",
        subject: "Re: Frühjahrskatalog: Probedruck und Papier",
        body: "Guten Tag zusammen,\n\nder Probedruck liegt bei. Welches Papier möchten Sie, matt oder glänzend? Die Druckerei \
               braucht die Antwort bis Freitag.\n\n> Können Sie den Probedruck schicken, sobald er fertig ist?\n\nTobias",
        attachment: "katalog-probedruck.pdf",
    },
    German {
        from: "Lena Vogt",
        subject: "Mittagessen am Donnerstag?",
        body: "Hallo Frau Lovelace,\n\nhaben Sie am Donnerstag um zwölf Zeit? Das neue Lokal am Fluss hat einen Tisch frei.\n\nLena Vogt",
        attachment: "",
    },
    German {
        from: "Harbor & Pine Cafe",
        subject: "Noch ein Kaffee bis zum Freikaffee",
        body: "Guten Tag Frau Lovelace,\n\nIhre Treuekarte hat neun Stempel. Noch ein Kaffee, und der nächste geht auf uns.\n\n\
               Bis bald\nHarbor & Pine Cafe",
        attachment: "",
    },
    German {
        from: "Oskar Pell",
        subject: "Fotos vom See",
        body: "Hallo Frau Lovelace,\n\nhier sind die Fotos vom Samstag. Das mit dem Reiher gefällt mir am besten.\n\nOskar Pell",
        attachment: "fotos-vom-see.txt",
    },
    German {
        from: "Iris Takahashi",
        subject: "Planungsrunde jetzt um 14:00 Uhr",
        body: "Guten Tag zusammen,\n\ndie Planungsrunde beginnt erst um 14:00 Uhr, im kleinen Raum. Die Themen bleiben.\n\nIris Takahashi",
        attachment: "",
    },
    German {
        from: "Kestrel Kundendienst",
        subject: "Re: Vorgang 4471: Druckauftrag hängt",
        body: "Guten Tag Frau Lovelace,\n\nder Auftrag ist frei und druckt wieder. Bitte melden Sie sich, wenn er noch einmal stehen bleibt.\n\n\
               Kestrel Kundendienst",
        attachment: "",
    },
    German {
        from: "Bäckerei Felder",
        subject: "Ihre Bestellung: 24 Brötchen für Freitag",
        body: "Guten Tag Frau Lovelace,\n\nIhre Bestellung über 24 Brötchen für Freitagmorgen ist notiert. Sie können sie \
               ab 7:30 Uhr abholen.\n\nBäckerei Felder",
        attachment: "",
    },
    German {
        from: "Rundbrief des Studios",
        subject: "Was wir im November gedruckt haben",
        body: "Guten Tag,\n\nin diesem Monat: ein Plakat in sieben Farben, ein Buch mit Karten und ein sehr langes Banner.\n\n\
               Das Studio",
        attachment: "",
    },
];

/// The names of the sample's folders.
pub(crate) static FOLDERS: &[(&str, &str)] = &[("Work", "Arbeit"), ("Work/Projects", "Arbeit/Projekte")];

/// The words of the mails in `scripts/sample_mail`, a piece of the file and what stands there in German. A header takes ASCII only.
pub(crate) static MAILS: &[(&str, &str)] = &[
    // the answer in the Inbox
    ("Subject: Re: Garden plan for October", "Subject: Re: Gartenplan im Oktober"),
    ("Hi Ada,\n\nsounds good. I can bring the tulip bulbs on Saturday.", "Hallo Ada,\n\ndas passt gut. Die Tulpenzwiebeln bringe ich am Samstag mit."),
    ("> Shall we plant the bulbs before the first frost?", "> Sollen die Zwiebeln vor dem ersten Frost in die Erde?"),
    ("> > The forecast says frost from the 15th.", "> > Die Vorhersage sagt Frost ab dem 15."),
    ("> > > Last year it came early.", "> > > Letztes Jahr kam er früh."),
    ("> Then Saturday is our day.", "> Dann machen wir es am Samstag."),
    // the newsletter
    ("From: Garden Weekly <", "From: Gartenwoche <"),
    ("Subject: Garden Weekly: bulbs, frost and a sale", "Subject: Gartenwoche: Zwiebeln, Frost und Rabatt"),
    ("GARDEN WEEKLY", "GARTENWOCHE"),
    ("Plant bulbs before the first frost. Tulips need six weeks of cold.", "Zwiebeln vor dem ersten Frost setzen. Tulpen brauchen sechs kalte Wochen."),
    ("Sale: 20% off all bulbs until Sunday.", "Bis Sonntag: 20 % Rabatt auf alle Zwiebeln."),
    ("<title>Garden Weekly</title>", "<title>Gartenwoche</title>"),
    ("<b>Garden Weekly</b>", "<b>Gartenwoche</b>"),
    ("Plant bulbs <i>before</i> the first frost&nbsp;&mdash; tulips need six weeks of cold.", "Zwiebeln <i>vor</i> dem ersten Frost setzen, Tulpen brauchen sechs kalte Wochen."),
    ("alt=\"Tulips in a row\"", "alt=\"Eine Reihe Tulpen\""),
    ("<li>Tulips<li>Daffodils<li>Crocuses", "<li>Tulpen<li>Narzissen<li>Krokusse"),
    ("Sale: <strong>20% off</strong> all bulbs until Sunday &amp; free delivery.", "Bis Sonntag: <strong>20 % Rabatt</strong> auf alle Zwiebeln, die Lieferung ist frei."),
    ("See the sale", "Zu den Angeboten"),
    (">Unsubscribe<", ">Abbestellen<"),
    ("<button>Sign in</button>", "<button>Anmelden</button>"),
    // the invoice
    ("Subject: Seed invoice 2026-114", "Subject: Rechnung 2026-114 zum Saatgut"),
    ("Hello Ada,\n\nthe invoice for the seeds is attached.", "Guten Tag,\n\ndie Rechnung für das Saatgut liegt bei."),
    ("invoice-2026-114.csv", "rechnung-2026-114.csv"),
    // Sent, Work/Projects
    ("Subject: Garden plan for October", "Subject: Gartenplan im Oktober"),
    ("Hi Ben,\n\nshall we plant the bulbs before the first frost?", "Hallo Ben,\n\nsollen die Zwiebeln vor dem ersten Frost in die Erde?"),
    ("Subject: Project kickoff notes", "Subject: Notizen zum Projektstart"),
    ("Notes from today's kickoff are in the shared folder.", "Die Notizen vom Projektstart heute liegen im gemeinsamen Ordner."),
];
