# AzContacts' words in German (src/l10n.rs): Outlook's terms, formal, never "du".

## A label the tests switch the language by
azcontacts-new = Neu

## What the address book tells you

azcontacts-problem-no-name = Ein Kontakt braucht einen Namen oder eine Firma.
azcontacts-problem-not-email = „{ $value }“ ist keine gültige E-Mail-Adresse.
azcontacts-problem-not-a-date = „{ $value }“ ist kein Datum (TT.MM.JJJJ, oder TT.MM. ohne Jahr).
azcontacts-vcard-no-end = Zeile { $line }: eine Karte ohne END:VCARD
azcontacts-vcard-no-begin = Zeile { $line }: END:VCARD ohne BEGIN
azcontacts-vcard-read-as-3 = Zeile { $line }: vCard { $version } als 3.0 gelesen
azcontacts-vcard-bad-line = Zeile { $line }: { $why }
azcontacts-vcard-last-no-end = die letzte Karte hat kein END:VCARD
azcontacts-load-not-a-file-name = { $file }: kein gültiger Kontakt-Dateiname
azcontacts-load-no-vcard = { $file }: keine vCard in der Datei
azcontacts-load-many-cards = { $file }: { $count } Karten, die erste wird verwendet
azcontacts-import-new = { $count } neu
azcontacts-import-duplicates = { $count ->
    [one] 1 mögliches Duplikat
   *[other] { $count } mögliche Duplikate
 }
azcontacts-import-updates = { $count ->
    [one] 1 Aktualisierung
   *[other] { $count } Aktualisierungen
 }
azcontacts-dupe-same-name = gleicher Name
azcontacts-dupe-same-email = gleiche E-Mail-Adresse { $email }
azcontacts-dupe-same-phone = gleiche Telefonnummer
azcontacts-field-skip = Nicht importieren
azcontacts-first-name = Vorname
azcontacts-last-name = Nachname
azcontacts-field-full-name = Vollständiger Name
azcontacts-nickname = Spitzname
azcontacts-field-email = E-Mail
azcontacts-field-mobile-phone = Mobiltelefon
azcontacts-field-work-phone = Telefon geschäftlich
azcontacts-field-home-phone = Telefon privat
azcontacts-company = Firma
azcontacts-department = Abteilung
azcontacts-job-title = Position
azcontacts-birthday = Geburtstag
azcontacts-street = Straße
azcontacts-city = Ort
azcontacts-field-region = Bundesland / Region
azcontacts-field-postal-code = Postleitzahl
azcontacts-country = Land
azcontacts-field-web-page = Webseite
azcontacts-notes = Notizen
azcontacts-groups = Gruppen
azcontacts-csv-birthday-no-date = Zeile { $row }: Der Geburtstag „{ $value }“ ist kein gültiges Datum; der Kontakt wurde ohne ihn importiert.
azcontacts-import-not-a-file = „{ $path }“ ist keine Datei.
azcontacts-files-not-read = { $count ->
    [one] 1 Kontaktdatei konnte nicht vollständig gelesen werden
   *[other] { $count } Kontaktdateien konnten nicht vollständig gelesen werden
 }
azcontacts-file-missing = „{ $file }“ existiert nicht.
azcontacts-import-no-person = Keine Zeile der Datei nennt eine Person: Die Spalten unten zuordnen.
azcontacts-import-no-vcard = Die Datei enthält keine vCard-Einträge.
azcontacts-import-type-path = Den Pfad einer .vcf-Datei eingeben oder eine auswählen.

## The window

azcontacts-about-summary = Kontaktverwaltung für lokale vCard-Dateien mit Gruppen, Suche, Duplikaterkennung sowie vCard- und CSV-Import/-Export.
azcontacts-contacts = Kontakte
azcontacts-new-contact = Neuer Kontakt
azcontacts-shortcut-edit = Den ausgewählten Kontakt bearbeiten
azcontacts-shortcut-save = Den bearbeiteten Kontakt speichern
azcontacts-shortcut-cancel = Das Bearbeiten abbrechen
azcontacts-shortcut-up-down = Vorheriger / nächster Kontakt in der Liste
azcontacts-shortcut-import = Eine vCard-Datei importieren
azcontacts-shortcut-export = Die Liste als vCard exportieren
azcontacts-possible-duplicates = Mögliche Duplikate
azcontacts-shortcut-panes = Bereiche
azcontacts-shortcut-panes-next = Nächster / vorheriger Bereich
azcontacts-category-contacts = Kontakte
azcontacts-label-mobile = Mobil
azcontacts-label-work = Geschäftlich
azcontacts-label-home = Privat
azcontacts-label-main = Haupt
azcontacts-label-fax = Fax
azcontacts-label-other = Weitere
azcontacts-no-name = (kein Name)
azcontacts-duplicates-count = Mögliche Duplikate ({ $count })
azcontacts-contacts-and-groups = Kontakte und Gruppen
azcontacts-all-contacts = Alle Kontakte
azcontacts-favorites = Favoriten
azcontacts-search = Kontakte durchsuchen
azcontacts-reading-contacts = Lese Kontakte …
azcontacts-no-contacts = Noch keine Kontakte
azcontacts-no-contacts-detail = Einen anlegen oder eine vCard-Datei importieren.
azcontacts-nobody-here = Niemand hier
azcontacts-group-empty = Diese Gruppe hat keine Kontakte.
azcontacts-no-match = Kein Kontakt passt zu „{ $query }“.
azcontacts-edit = Bearbeiten
azcontacts-favorite = Favorit
azcontacts-copy-vcard = vCard kopieren
azcontacts-mail = E-Mail
azcontacts-delete = Löschen
azcontacts-delete-ask = { $name } löschen? Die Datei wird mit gelöscht.
azcontacts-keep = Behalten
azcontacts-label-birthday = Geburtstag
azcontacts-label-nickname = Spitzname
azcontacts-label-groups = Gruppen
azcontacts-label-photo = Foto
azcontacts-label-notes = Notizen
azcontacts-picture-in-card = ein Bild in der Karte
azcontacts-file = Datei: { $file }
azcontacts-label = Bezeichnung
azcontacts-add-birthday = Geburtstag hinzufügen
azcontacts-year-unknown = Jahr unbekannt
azcontacts-year = Jahr
azcontacts-birth-year = Geburtsjahr
azcontacts-edit-contact = Kontakt bearbeiten
azcontacts-save = Speichern
azcontacts-change-photo = Foto ändern…
azcontacts-remove-photo = Foto entfernen
azcontacts-photo-set = Ein Foto ist gesetzt.
azcontacts-discard-ask = Änderungen verwerfen?
azcontacts-discard = Verwerfen
azcontacts-keep-editing = Weiter bearbeiten
azcontacts-name = Name
azcontacts-phone = Telefon
azcontacts-add-phone = Telefon hinzufügen
azcontacts-email = E-Mail
azcontacts-add-email = E-Mail hinzufügen
azcontacts-postcode = PLZ
azcontacts-region = Region
azcontacts-add-address = Adresse hinzufügen
azcontacts-address = Adresse
azcontacts-birthday-format = TT.MM.JJJJ, oder TT.MM. ohne Jahr
azcontacts-add-to-a-group = Zu einer Gruppe hinzufügen
azcontacts-add = Hinzufügen
azcontacts-field-name = Feldname
azcontacts-value = Wert
azcontacts-add-field = Feld hinzufügen
azcontacts-more-fields = Weitere Felder
azcontacts-status-new = neu
azcontacts-status-updates = aktualisiert { $name }
azcontacts-status-duplicate = Duplikat von { $name } ({ $score })
azcontacts-columns = Spalten
azcontacts-column = Spalte { $header }
azcontacts-import-contacts = Kontakte importieren
azcontacts-import-path = Pfad zu einer .vcf- oder .csv-Datei
azcontacts-read = Lesen
azcontacts-choose-file = Datei auswählen…
azcontacts-reading = Wird gelesen…
azcontacts-import-one = { $name } importieren
azcontacts-add-to-group = Zur Gruppe hinzufügen
azcontacts-group-optional = Gruppe (optional)
azcontacts-import = Importieren
azcontacts-import-what = Importiert vCard-Dateien (3.0/4.0) oder CSV-Exporte von Outlook und Google. Vor dem Klick auf „Importieren“ wird noch nichts übernommen.
azcontacts-no-duplicates = Keine möglichen Duplikate
azcontacts-no-duplicates-detail = Keine zwei Kontakte haben denselben Namen, dieselbe E-Mail-Adresse oder dieselbe Telefonnummer.
azcontacts-left = Links
azcontacts-right = Rechts
azcontacts-pair-of = { $pair } von { $pairs }
azcontacts-pair = { $a } ↔ { $b }   Ähnlichkeit { $score } ({ $why })
azcontacts-photo = Foto
azcontacts-keep-both-notes = Beide Notizen behalten
azcontacts-kept-from-both = Von beiden übernommen
azcontacts-not-a-duplicate = Kein Duplikat
azcontacts-merge-contacts = Kontakte zusammenführen
azcontacts-none-selected = Kein Kontakt ausgewählt
azcontacts-none-selected-detail = Jemanden in der Liste wählen oder einen Kontakt anlegen.
azcontacts-settings = Einstellungen
azcontacts-jump-to-letter = Zum Buchstaben springen
azcontacts-status-duplicates = { $count ->
    [one] 1 mögliches Duplikat – prüfen
   *[other] { $count } mögliche Duplikate – prüfen
 }
azcontacts-list-and-files = Liste und Dateien
azcontacts-sort-by = Sortieren nach
azcontacts-export-as = Exportieren als
azcontacts-files-note = Jeder Kontakt ist eine vCard-Datei in { $folder }. { $count ->
    [one] 1 Paar als kein Duplikat markiert.
   *[other] { $count } Paare als kein Duplikat markiert.
 }
azcontacts-nothing-to-export = Keine Kontakte zum Exportieren.
azcontacts-exporting = { $count ->
    [one] 1 Kontakt wird nach { $path } exportiert
   *[other] { $count } Kontakte werden nach { $path } exportiert
 }
azcontacts-imported-group = Importiert
azcontacts-exported = Exportiert nach { $path }
azcontacts-both-kept = { $name } wurde auch auf einem anderen Gerät geändert. Beide Fassungen bleiben erhalten: siehe Duplikate.
azcontacts-both-kept-some = Ein Kontakt wurde auch auf einem anderen Gerät geändert. Beide Fassungen bleiben erhalten: siehe Duplikate.
azcontacts-not-written = { $count ->
    [one] 1 Datei konnte nicht geschrieben werden - siehe das Protokoll
   *[other] { $count } Dateien konnten nicht geschrieben werden - siehe das Protokoll
 }
azcontacts-not-written-close = { $count ->
    [one] 1 Datei konnte nicht geschrieben werden. Das Fenster noch einmal schließen, um ohne sie zu beenden.
   *[other] { $count } Dateien konnten nicht geschrieben werden. Das Fenster noch einmal schließen, um ohne sie zu beenden.
 }
azcontacts-copied-vcard = { $name } als vCard { $version } kopiert
azcontacts-deleted = { $name } gelöscht
azcontacts-choose-photo = Ein Foto auswählen
azcontacts-reading-file = { $path } wird gelesen
azcontacts-photo-done = Foto gesetzt
azcontacts-photo-too-large = Dieses Bild ist größer als 2 MB.
azcontacts-imported = { $count ->
    [one] 1 Kontakt importiert
   *[other] { $count } Kontakte importiert
 }
azcontacts-merged = Zusammengeführt in { $name }

## The frame: the tabs, the sidebar, the ribbon, the Preview

azcontacts-tab-file = Datei
azcontacts-tab-home = Start
azcontacts-tab-share = Teilen
azcontacts-tab-view = Ansicht
azcontacts-address-books = Adressbücher
azcontacts-recently-added = Zuletzt hinzugefügt
azcontacts-help = Hilfe
azcontacts-status-duplicates-label = Duplikate
azcontacts-preview-title = Kontakt
azcontacts-file-detail = Datei
azcontacts-group-new = Neu
azcontacts-group-contact = Kontakt
azcontacts-group-reach = Erreichen
azcontacts-group-manage = Verwalten
azcontacts-group-share = Teilen
azcontacts-group-export = Exportieren
azcontacts-group-print = Drucken
azcontacts-group-sort = Sortieren nach
azcontacts-group-layout = Anordnung
azcontacts-cmd-call = Anrufen
azcontacts-cmd-merge = Duplikate zusammenführen
azcontacts-cmd-share = Teilen
azcontacts-cmd-export-contact = Kontakt exportieren
azcontacts-cmd-export-list = Liste exportieren
azcontacts-cmd-print-contact = Kontakt drucken
azcontacts-cmd-print-list = Liste drucken
azcontacts-cmd-preview = Vorschau
azcontacts-cmd-sidebar = Seitenleiste
azcontacts-shortcuts = Tastenkürzel
azcontacts-about = Über AzContacts
azcontacts-close = Schließen
azcontacts-shortcut-print = Den Kontakt drucken
azcontacts-call-number = { $number } anrufen
azcontacts-mail-address = { $address } schreiben
azcontacts-favorite-add = Zu den Favoriten hinzufügen
azcontacts-favorite-remove = Aus den Favoriten entfernen
azcontacts-select-first = Zuerst einen Kontakt auswählen.
azcontacts-no-phone = Dieser Kontakt hat keine Telefonnummer.
azcontacts-no-email = Dieser Kontakt hat keine E-Mail-Adresse.
azcontacts-link-failed = Der Link konnte nicht geöffnet werden.
azcontacts-nothing-to-print = Keine Kontakte zum Drucken.
azcontacts-print-failed = Das PDF konnte nicht erstellt werden.
azcontacts-list-more = { $count ->
    [one] 1 weiterer Kontakt wird nicht aufgelistet: Suchen oder eine Gruppe wählen.
   *[other] { $count } weitere Kontakte werden nicht aufgelistet: Suchen oder eine Gruppe wählen.
 }
azcontacts-arrive-not-contacts = { $count ->
    [one] { $name } ist keine Kontaktdatei (.vcf, .vcard oder .csv).
   *[other] { $count } Dateien sind keine Kontaktdateien (.vcf, .vcard oder .csv), die erste ist { $name }.
 }
azcontacts-arrive-left-out =
    { $count ->
    [one] 1 weitere Kontaktdatei wurde übersprungen: Es lässt sich immer nur eine Datei gleichzeitig öffnen.
       *[other] { $count } weitere Kontaktdateien wurden übersprungen: Es lässt sich immer nur eine Datei gleichzeitig öffnen.
     }
azcontacts-remove-phone = Diese Telefonnummer entfernen
azcontacts-remove-email = Diese E-Mail-Adresse entfernen
azcontacts-remove-address = Diese Adresse entfernen
azcontacts-remove-field = Dieses Feld entfernen
azcontacts-merge-previous = Vorheriges Paar
azcontacts-merge-next = Nächstes Paar
azcontacts-share-failed = Teilen fehlgeschlagen: { $why }
azcontacts-bar-call = Anrufen
azcontacts-bar-share = Den Kontakt teilen
azcontacts-bar-export-contact = Den Kontakt als vCard-Datei exportieren
azcontacts-bar-export-list = Die Liste als vCard-Datei exportieren
azcontacts-bar-print-contact = Die Karte des Kontakts drucken
azcontacts-bar-print-list = Die Liste drucken
azcontacts-bar-sort = Die Liste sortieren
azcontacts-bar-preview = Die Vorschau zeigen oder verbergen
azcontacts-bar-sidebar = Die Seitenleiste zeigen oder verbergen
azcontacts-bar-number = Die Stelle in der Liste nennen, 1 für die erste.
azcontacts-bar-sort-word = Nach first oder last sortieren.
azcontacts-bar-unknown = Unbekannter Befehl
azcontacts-bar-needs-contact = Zuerst einen Kontakt auswählen.
azcontacts-shortcut-bar = Die Kontakte durchsuchen, oder / für einen Befehl tippen

## Address books on a server (server_book.rs)

azcontacts-category-accounts = Konten
azcontacts-this-device = Dieses Gerät
azcontacts-address-book = Adressbuch
azcontacts-server-read-only = Dieses Adressbuch ist nur lesbar.
azcontacts-server-unreadable = Dieser Kontakt kann hier nicht geändert werden.
azcontacts-server-both-kept = Der Kontakt wurde auch auf dem Server geändert. Beide Fassungen sind erhalten.
