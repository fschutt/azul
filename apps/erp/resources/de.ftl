# AzERP's words in German (src/l10n.rs): the terms of German asset accounting (Anlagenbuchhaltung,
# AfA), "Sie". The views' labels are the last section.

## The window

azerp-about-summary = Anlagenverwaltung für Anlagevermögen, Abschreibungen, Kategorien, Standorte, Wartungsprotokolle, Ausleihe/Rückgabe, CSV-Import/-Export und Berichte.
azerp-close-question = Das geöffnete Formular speichern?
azerp-close-text = Ungespeicherte Änderungen gehen verloren.
azerp-close-discard = Nicht speichern
azerp-save = Speichern
azerp-back = Zurück
azerp-next = Weiter
azerp-none = Keine
azerp-status-assets =
    { $count ->
        [one] 1 Anlage
       *[other] { $count } Anlagen
    }
azerp-status-book-value = Buchwert { $value }
azerp-status-saving =
    { $count ->
        [one] Speichere 1 Datei...
       *[other] Speichere { $count } Dateien...
    }
azerp-reading-register = Lese das Anlagenverzeichnis...
azerp-reading-register-detail = Lade Anlagendateien...
azerp-nothing-here = Keine Einträge vorhanden
azerp-no-screen = Diese Seite hat noch keine Ansicht.
azerp-panel-not-built = Dieser Bereich ist noch nicht gebaut.
azerp-not-built = „{ $name }“ ist noch nicht gebaut.
azerp-tab-table-missing = Die Tabelle dieser Registerkarte fehlt.
azerp-table-no-records = Diese Tabelle liest keine Datensätze.
azerp-nothing-recorded-asset = Für diese Anlage ist noch nichts erfasst.
azerp-add-first = Den ersten mit der Schaltfläche unten hinzufügen.
azerp-nothing-recorded = Noch nichts erfasst.
azerp-none-yet = { $title }: noch keine
azerp-date-placeholder = JJJJ-MM-TT
azerp-type-to-find = Zum Suchen tippen: { $what }
azerp-choice-none = (keine)
azerp-delete-ask = { $number } löschen?
azerp-delete-what = { $number } { $name } mit seinen Wartungs- und Ausleihdatensätzen.
azerp-delete-detail = Löscht die Anlagendateien endgültig. Das lässt sich nicht rückgängig machen.
azerp-delete = Löschen

## The window's frame (the widget family: sidebar, ribbon, Preview, empty states)

azerp-modules = Module
azerp-module-assets = Anlagen
azerp-help = Hilfe
azerp-quick-import = CSV importieren
azerp-quick-export = CSV exportieren
azerp-quick-new = Neu
azerp-sync = Sync
azerp-sync-saved = Alles gespeichert
azerp-sync-saved-detail = Alle Änderungen werden lokal als Dateien gespeichert.
azerp-sync-saving = Speichere...
azerp-overdue = Überfällig
azerp-overdue-detail =
    { $checkouts ->
        [0] Keine Ausleihe
        [one] 1 Ausleihe
       *[other] { $checkouts } Ausleihen
    } und { $services ->
        [0] keine Wartung
        [one] 1 Wartung
       *[other] { $services } Wartungen
    } über dem Fälligkeitstag.
azerp-tab-file = Datei
azerp-tab-home = Start
azerp-tab-reports = Berichte
azerp-tab-view = Ansicht
azerp-group-list = Liste
azerp-group-form = Formular
azerp-group-record = Datensatz
azerp-group-report = Bericht
azerp-group-depreciation = Abschreibung
azerp-group-panes = Bereiche
azerp-open = Öffnen
azerp-select-first = Datensatz wählen
azerp-select-first-why = Zuerst einen Datensatz in der Tabelle wählen.
azerp-select-asset-why = Zuerst eine Anlage im Anlagenverzeichnis wählen.
azerp-cmd-open-reports = Berichte
azerp-cmd-export-register = CSV exportieren
azerp-cmd-run = Abschreibungslauf
azerp-cmd-export-schedule = Plan exportieren
azerp-cmd-preview = Vorschau
azerp-cmd-navigation-pane = Navigation
azerp-preview = Vorschau
azerp-preview-nothing = Kein Datensatz gewählt
azerp-preview-nothing-detail = Eine Zeile der Tabelle wählen, um den Datensatz hier zu sehen.
azerp-preview-properties = Eigenschaften
azerp-schedule-line = { $year }: { $depreciation } abgeschrieben, { $closing } übrig
azerp-more-lines = ... und { $count } weitere
azerp-banner-checkout-overdue =
    { $days ->
        [one] Überfällig: { $custodian }, 1 Tag
       *[other] Überfällig: { $custodian }, { $days } Tage
    }
azerp-banner-checkout-overdue-detail =
    { $days ->
        [one] An { $custodian } ausgeliehen, fällig am { $due }: 1 Tag überfällig.
       *[other] An { $custodian } ausgeliehen, fällig am { $due }: { $days } Tage überfällig.
    }
azerp-banner-service-overdue = Wartung überfällig seit { $when }
azerp-banner-service-due = Wartung fällig am { $when }
azerp-banner-service-detail = Diese Anlage wird alle { $every } Monate gewartet; die nächste Wartung ist { $when }.
azerp-no-screen-detail = Die Ansicht { $view } ist vom Typ { $kind }. AzERP listet die Zeilen seiner Tabellen und zeigt die Anlagenseiten. Diese Ansicht ist noch nicht gebaut.
azerp-load-sample = Beispieldaten laden
azerp-empty-first = Den ersten Datensatz anlegen, eine CSV-Datei importieren oder Beispieldaten laden, um sich umzusehen.

## The records' words

azerp-method-straight-line = Linear
azerp-method-declining-balance = Degressiv
azerp-status-in-use = In Gebrauch
azerp-status-in-storage = Eingelagert
azerp-status-checked-out = Ausgeliehen
azerp-status-in-repair = In Reparatur
azerp-status-disposed = Abgegangen
azerp-maintenance-service = Wartung
azerp-maintenance-inspection = Prüfung
azerp-maintenance-repair = Reparatur
azerp-maintenance-calibration = Kalibrierung
azerp-maintenance-other = Sonstiges

## The overview and the schedule

azerp-book-value-today = Buchwert heute
azerp-status = Status
azerp-custodian = Verantwortlich
azerp-next-service = Nächste Wartung
azerp-gain-on-disposal = Abgangsgewinn
azerp-loss-on-disposal = Abgangsverlust
azerp-col-year = Jahr
azerp-col-months = Monate
azerp-col-opening = Anfangswert
azerp-col-depreciation = Abschreibung
azerp-col-accumulated = Kumuliert
azerp-col-closing = Endwert
azerp-nothing-to-depreciate = Keine Anlagen abzuschreiben.
azerp-nothing-to-depreciate-detail = Alle Anlagen haben bereits ihren Restwert erreicht oder schieden vorab aus.
azerp-schedule = Abschreibungsplan
azerp-chart-year-end-value = Buchwert am Ende jedes Jahres
azerp-book-value = Buchwert

## The reports

azerp-assets-on-books = Anlagen im Bestand
azerp-cost = Anschaffungskosten
azerp-depreciation-year = Abschreibung { $year }
azerp-checked-out = Ausgeliehen
azerp-disposed = Abgegangen
azerp-chart-by-category = Buchwert nach Kategorie
azerp-chart-by-year = Abschreibung nach Jahr
azerp-services-due = Wartungen in den nächsten { $days } Tagen
azerp-service-due = { $number } { $name } - { $when }
azerp-service-overdue = { $number } { $name } - { $when } (überfällig)
azerp-overdue-checkouts = Überfällige Ausleihen
azerp-checkout-overdue =
    { $days ->
        [one] { $number } { $name } - { $custodian } - fällig { $due }, 1 Tag überfällig
       *[other] { $number } { $name } - { $custodian } - fällig { $due }, { $days } Tage überfällig
    }

## The depreciation run

azerp-step = Schritt { $step } von { $steps }: { $title }
azerp-nothing-depreciated = Im Jahr { $year } wird keine Anlage abgeschrieben.
azerp-total-year = Summe { $year }
azerp-run-and-post = Ausführen und buchen

## The import

azerp-choose-csv = CSV-Datei auswählen...
azerp-import-help = Eine CSV-Datei aus einer Tabellenkalkulation oder einem anderen Anlagenverzeichnis: eine Kopfzeile mit den Spaltennamen, eine Anlage pro Zeile (Komma, Semikolon oder Tabulator). Eine Zeile, deren Anlagennummer im Verzeichnis steht, aktualisiert diese Anlage.
azerp-import-summary = { $file }: { $rows } Zeilen – { $new } neu, { $changed } geändert, { $left } übersprungen
azerp-rows-left-out = Übersprungene Zeilen
azerp-import-assets =
    { $count ->
        [one] 1 Anlage importieren
       *[other] { $count } Anlagen importieren
    }
azerp-import-dialog = Anlagen aus CSV importieren
azerp-cannot-read = { $path } kann nicht gelesen werden.
azerp-import-field-skip = (überspringen)
azerp-import-field-number = Anlagennummer
azerp-import-field-name = Name
azerp-import-field-category = Kategorie
azerp-import-field-location = Standort
azerp-import-field-serial = Seriennummer
azerp-import-field-acquired = Anschaffungsdatum
azerp-import-field-cost = Anschaffungskosten
azerp-import-field-residual = Restwert
azerp-import-field-life = Nutzungsdauer (Jahre)
azerp-import-field-method = AfA-Methode
azerp-import-field-rate = Degressiver Satz (%)
azerp-import-field-status = Status
azerp-import-field-custodian = Verantwortlich
azerp-import-field-maintenance-months = Wartungsintervall (Monate)
azerp-import-field-disposed = Abgangsdatum
azerp-import-field-disposal-amount = Abgangserlös
azerp-import-field-book-value = Buchwert
azerp-import-field-notes = Notizen
azerp-import-number-twice = Zeile { $row }: Die Anlagennummer { $number } kommt zweimal vor; Zeile übersprungen.
azerp-import-row = Zeile { $row }: { $problems }
azerp-import-acquired-not-a-day = ungültiges Anschaffungsdatum „{ $text }“
azerp-import-no-acquisition-date = es gibt kein Anschaffungsdatum
azerp-import-no-acquisition-cost = es gibt keine Anschaffungskosten
azerp-import-life-not-years = Nutzungsdauer „{ $text }“ muss eine Jahreszahl sein
azerp-import-no-useful-life = es gibt keine Nutzungsdauer
azerp-import-unknown-method = unbekannte AfA-Methode „{ $text }“
azerp-import-rate-not-percent = degressiver Satz „{ $text }“ muss ein Prozentsatz sein
azerp-import-unknown-status = unbekannter Status „{ $text }“
azerp-import-interval-not-months = Wartungsintervall „{ $text }“ muss eine Monatszahl sein
azerp-import-disposal-not-a-day = ungültiges Abgangsdatum „{ $text }“

## Problems

azerp-problem-asset-needs-name = Die Anlage braucht einen Namen.
azerp-problem-asset-needs-number = Die Anlage braucht eine Anlagennummer.
azerp-problem-cost-negative = Die Anschaffungskosten können nicht negativ sein.
azerp-problem-residual-range = Der Restwert muss zwischen 0 und den Anschaffungskosten liegen.
azerp-problem-life-at-most = Die Nutzungsdauer beträgt höchstens { $years } Jahre.
azerp-problem-rate-at-most = Der degressive Satz beträgt höchstens 100 %.
azerp-problem-disposal-negative = Der Abgangserlös kann nicht negativ sein.
azerp-problem-disposal-before-acquisition = Das Abgangsdatum liegt vor dem Anschaffungsdatum.
azerp-problem-not-an-amount = „{ $text }“ ist kein gültiger Betrag: { $why }
azerp-amount-two-minus-signs = zwei Minuszeichen
azerp-amount-no-digits = keine Ziffern
azerp-amount-only-digits = nur Ziffern, ein Dezimaltrennzeichen und Tausendertrennzeichen
azerp-amount-two-decimal-separators = zwei Dezimaltrennzeichen
azerp-amount-more-than-two-decimals = mehr als zwei Nachkommastellen
azerp-amount-not-grouped-by-three = die Tausender sind nicht in Dreiergruppen
azerp-amount-too-large = zu groß
azerp-problem-not-a-day = „{ $text }“ ist kein gültiges Datum
azerp-problem-not-a-whole-number = „{ $text }“ muss eine ganze Zahl sein
azerp-problem-not-a-method = „{ $text }“ ist keine gültige AfA-Methode
azerp-problem-not-a-rate = „{ $text }“ ist kein gültiger Satz
azerp-problem-not-a-status = „{ $text }“ ist kein gültiger Status
azerp-problem-not-a-maintenance-kind = „{ $text }“ ist keine gültige Wartungsart
azerp-problem-required = { $label } ist erforderlich.
azerp-problem-at-least = { $label } muss mindestens { $min } sein.
azerp-problem-at-most = { $label } darf höchstens { $max } sein.
azerp-problem-whole-number = { $label } muss eine ganze Zahl sein.
azerp-problem-field-amount = { $label }: { $why }
azerp-problem-field-day = { $label } muss ein Tag sein (JJJJ-MM-TT).
azerp-problem-field-choice = { $label } muss eine der Auswahlmöglichkeiten sein.

## Notices

azerp-no-page = Unter { $path } wurde keine Seite gefunden.
azerp-form-not-savable = Dieses Formular kann noch nicht gespeichert werden.
azerp-record-gone = Der Datensatz ist nicht mehr da.
azerp-asset-gone = Die Anlage ist nicht mehr da.
azerp-saved = Gespeichert
azerp-number-taken = { $number } ist schon die Nummer von { $name }.
azerp-saved-asset = { $number } { $name } gespeichert
azerp-maintenance-logged = Wartung von { $number } erfasst.
azerp-checked-out-already = { $number } ist schon ausgeliehen; zuerst zurücknehmen.
azerp-disposed-no-checkout = Eine abgegangene Anlage kann nicht ausgeliehen werden.
azerp-checked-out-to = { $number } ist an { $custodian } ausgeliehen.
azerp-disposed-of = { $number } ist abgegangen.
azerp-not-checked-out = Die Anlage ist nicht ausgeliehen.
azerp-checked-in = { $number } ist zurückgegeben.
azerp-deleted = { $number } gelöscht
azerp-exported-register = Das Verzeichnis wurde nach { $key } exportiert.
azerp-exported-schedule = Der Plan wurde nach { $key } exportiert.
azerp-run-posted = Der AfA-Lauf { $year } ({ $total }) wurde nach { $key } gebucht.
azerp-files-unreadable =
    { $count ->
        [one] 1 Datei konnte nicht gelesen werden.
       *[other] { $count } Dateien konnten nicht gelesen werden.
    }
azerp-sample-in = Das Beispielverzeichnis ist da: { $count } Anlagen.
azerp-imported = { $new } neue und { $changed } geänderte Anlagen aus { $file } importiert.
azerp-imported-left-out = { $new } neue und { $changed } geänderte Anlagen aus { $file } importiert; { $left } Zeilen übersprungen.
azerp-not-saved = { $key } konnte nicht gespeichert werden: { $why }
azerp-file-missing = { $key } gibt es nicht.
azerp-status-local-only = Alle anderen Daten bleiben auf diesem Gerät, bis die Synchronisierung eingeschaltet ist.
azerp-db-not-saved = Die Datenbank hat es nicht übernommen: { $why }
azerp-records-unreadable =
    { $count ->
        [one] 1 Datensatz der Datenbank konnte nicht gelesen werden.
       *[other] { $count } Datensätze der Datenbank konnten nicht gelesen werden.
    }
azerp-assets-from-files = Die Datenbank konnte nicht gelesen werden. Die Anlagen kommen vorerst aus den Datensatzdateien: { $why }
azerp-migrated = Die alten Datensatzdateien sind in der Datenbank: { $assets } Anlagen, { $categories } Kategorien, { $locations } Standorte, { $maintenance } Wartungen, { $checkouts } Ausleihen.
azerp-migrated-skipped = Die alten Datensatzdateien sind in der Datenbank: { $assets } Anlagen, { $categories } Kategorien, { $locations } Standorte, { $maintenance } Wartungen, { $checkouts } Ausleihen. Ausgelassene Dateien: { $skipped }.

## Shortcuts

azerp-shortcuts-register = Verzeichnis
azerp-shortcuts-form = Formular
azerp-shortcut-move = Durch die Anlagen gehen
azerp-shortcut-open = Die Anlage öffnen
azerp-shortcut-sort = Nach einer Spalte sortieren, einen zweiten Schlüssel hinzufügen
azerp-shortcut-filter = Die Spalte des Cursors filtern
azerp-shortcut-close-form = Das Formular ohne Speichern schließen
azerp-shortcut-copy = Die ausgewählten Zeilen kopieren

## Set-up and sign-in

azerp-setup-title = AzERP einrichten
azerp-setup-intro = Das Unternehmen und den ersten Administrator anlegen.
azerp-setup-company = Name des Unternehmens
azerp-setup-language = Sprache
azerp-setup-language-en = English
azerp-setup-language-de = Deutsch
azerp-setup-name = Name
azerp-setup-email = E-Mail-Adresse
azerp-setup-password = Passwort
azerp-setup-password-again = Passwort wiederholen
azerp-setup-submit = Administrator anlegen
azerp-setup-busy = Die Einrichtung läuft...
azerp-setup-problem-empty = Füllen Sie jedes Feld aus.
azerp-setup-problem-email = Das ist keine E-Mail-Adresse.
azerp-setup-problem-short = Das Passwort braucht mindestens { $min } Zeichen.
azerp-setup-problem-long = Das Passwort darf höchstens { $max } Zeichen haben.
azerp-setup-problem-same = Die beiden Passwörter sind nicht gleich.
azerp-setup-problem-done = AzERP ist schon eingerichtet. Melden Sie sich an.
azerp-setup-problem-failed = Die Einrichtung hat nicht geklappt. Es wurde nichts gespeichert.
azerp-login-title = Anmelden
azerp-login-email = E-Mail-Adresse
azerp-login-password = Passwort
azerp-login-submit = Anmelden
azerp-login-busy = Das Passwort wird geprüft...
azerp-login-wrong = Die E-Mail-Adresse oder das Passwort stimmt nicht.
azerp-login-locked = Zu viele Versuche. { $seconds } Sekunden warten.
azerp-login-failed = Die Anmeldung hat nicht geklappt. Versuchen Sie es noch einmal.
azerp-login-idle = AzERP wurde nach { $minutes } Minuten ohne Nutzung gesperrt.
azerp-sign-out = Abmelden
azerp-sidebar-filter = Seiten filtern
azerp-sidebar-filter-none = Keine Seite passt
azerp-db-opening = Die Bücher werden geöffnet...
azerp-db-opening-detail = Die Datenbank dieses Geräts wird geöffnet.
azerp-db-unavailable = Die Datenbank konnte nicht geöffnet werden.
azerp-db-retry = Noch einmal versuchen
azerp-db-closed = Die Datenbank ist nicht geöffnet.
azerp-list-loading = Die Zeilen werden gelesen...
azerp-list-failed = Die Zeilen konnten nicht gelesen werden.
azerp-list-empty = Hier wurde noch nichts erfasst.
azerp-list-no-source = Diese Liste hat noch keine Tabelle, aus der sie liest.
azerp-list-capped = { $shown } von { $total } Zeilen werden gezeigt.

## The views' labels (views/en.json, by the ERP's keys)

azerp-label-actions-add-asset = Neue Anlage
azerp-label-actions-add-category = Neue Kategorie
azerp-label-actions-add-location = Neuer Standort
azerp-label-actions-cancel = Abbrechen
azerp-label-actions-check-in = Zurückgeben
azerp-label-actions-check-out = Ausleihen
azerp-label-actions-delete = Löschen
azerp-label-actions-depreciation-run = AfA-Lauf
azerp-label-actions-dispose = Abgang buchen
azerp-label-actions-edit = Bearbeiten
azerp-label-actions-export-csv = CSV exportieren
azerp-label-actions-export-schedule = Plan exportieren
azerp-label-actions-import-csv = CSV importieren
azerp-label-actions-log-maintenance = Wartung erfassen
azerp-label-actions-run-and-post = Ausführen und buchen
azerp-label-actions-save = Speichern
azerp-label-actions-view = Öffnen
azerp-label-actions-view-asset = Anlage öffnen
azerp-label-depreciation-declining-balance = Degressiv
azerp-label-depreciation-straight-line = Linear
azerp-label-fields-acquisition-cost-label = Anschaffungskosten
azerp-label-fields-acquisition-date-label = Angeschafft
azerp-label-fields-address-label = Adresse
azerp-label-fields-as-of-label = Stand
azerp-label-fields-asset-count-label = Anlagen
azerp-label-fields-asset-name-label = Name
azerp-label-fields-asset-number-label = Anlagen-Nr.
azerp-label-fields-book-value-label = Buchwert
azerp-label-fields-category-label = Kategorie
azerp-label-fields-category-name-label = Kategorie
azerp-label-fields-checked-in-label = Zurückgegeben
azerp-label-fields-checked-out-label = Ausgeliehen
azerp-label-fields-custodian-label = Verantwortlich
azerp-label-fields-declining-rate-percent-label = Degressiver Satz (%)
azerp-label-fields-depreciation-method-label = AfA-Methode
azerp-label-fields-description-label = Beschreibung
azerp-label-fields-disposal-amount-label = Abgangserlös
azerp-label-fields-disposal-date-label = Abgangsdatum
azerp-label-fields-due-date-label = Fällig
azerp-label-fields-location-label = Standort
azerp-label-fields-location-name-label = Standort
azerp-label-fields-maintenance-cost-label = Kosten
azerp-label-fields-maintenance-date-label = Datum
azerp-label-fields-maintenance-interval-months-label = Wartung alle (Monate)
azerp-label-fields-maintenance-kind-label = Art
azerp-label-fields-note-label = Notiz
azerp-label-fields-notes-label = Notizen
azerp-label-fields-performed-by-label = Durchgeführt von
azerp-label-fields-residual-value-label = Restwert
azerp-label-fields-run-date-label = Laufdatum
azerp-label-fields-run-year-label = Jahr
azerp-label-fields-serial-number-label = Seriennummer
azerp-label-fields-status-label = Status
azerp-label-fields-useful-life-years-label = Nutzungsdauer (Jahre)
azerp-label-maintenance-calibration = Kalibrierung
azerp-label-maintenance-inspection = Prüfung
azerp-label-maintenance-other = Sonstiges
azerp-label-maintenance-repair = Reparatur
azerp-label-maintenance-service = Wartung
azerp-label-menu-asset-categories = Kategorien
azerp-label-menu-asset-locations = Standorte
azerp-label-menu-asset-reports = Berichte
azerp-label-menu-checkouts = Ausleihen
azerp-label-menu-fixed-assets = Anlagenverzeichnis
azerp-label-menu-maintenance = Wartung
azerp-label-steps-parameters = Parameter
azerp-label-steps-preview = Vorschau
azerp-label-tab-checkouts = Ausleihen
azerp-label-tab-depreciation-schedule = Abschreibungsplan
azerp-label-tab-maintenance = Wartung
azerp-label-tab-overview = Übersicht
azerp-label-view-asset-categories-title = Anlagenkategorien
azerp-label-view-asset-edit-title = Anlage bearbeiten
azerp-label-view-asset-import-title = Anlagen aus CSV importieren
azerp-label-view-asset-locations-title = Standorte
azerp-label-view-asset-new-title = Neue Anlage
azerp-label-view-asset-reports-title = Anlagenberichte
azerp-label-view-category-edit-title = Kategorie bearbeiten
azerp-label-view-category-new-title = Neue Kategorie
azerp-label-view-checkout-new-title = Ausleihen
azerp-label-view-checkouts-title = Ausleihen
azerp-label-view-depreciation-run-new-title = AfA-Lauf
azerp-label-view-dispose-title = Abgang der Anlage buchen
azerp-label-view-fixed-assets-title = Anlagevermögen
azerp-label-view-location-edit-title = Standort bearbeiten
azerp-label-view-location-new-title = Neuer Standort
azerp-label-view-maintenance-title = Wartungsprotokoll
azerp-label-view-maintenance-new-title = Wartung erfassen

## Sidebar (generated by scripts/azerp_views_normalise.py: edit the PAGES table there)

azerp-group-dashboard = Übersicht
azerp-group-assets = Anlagen
azerp-group-accounting = Buchhaltung
azerp-group-sales = Vertrieb
azerp-group-purchasing = Einkauf
azerp-group-inventory = Lager
azerp-group-banking = Bank
azerp-group-manufacturing = Fertigung
azerp-group-logistics = Logistik
azerp-group-projects = Projekte
azerp-group-hr = Personal
azerp-group-support = Support
azerp-group-communication = Kommunikation
azerp-group-import = Datenimport
azerp-group-administration = Verwaltung
azerp-group-settings = Einstellungen

azerp-label-menu-dashboard-main = Übersicht
azerp-label-menu-accounting-coa-list = Kontenplan
azerp-label-menu-accounting-journal-entry-list = Buchungssätze
azerp-label-menu-receivables-payment-received-list = Zahlungseingänge
azerp-label-menu-receivables-dunning-run-list = Mahnläufe
azerp-label-menu-receivables-report-ar-aging = Altersstruktur der Forderungen
azerp-label-menu-ap-supplier-invoice-list = Eingangsrechnungen
azerp-label-menu-ap-payment-run-list = Zahlläufe
azerp-label-menu-accounting-budget-list = Budgets
azerp-label-menu-accounting-report-budget-vs-actuals = Plan-Ist-Vergleich
azerp-label-menu-accounting-tax-report-list = Steuerberichte
azerp-label-menu-accounting-datev-export-wizard = DATEV-Export
azerp-label-menu-accounting-report-center = Finanzberichte
azerp-label-menu-accounting-report-pl-statement = Gewinn- und Verlustrechnung
azerp-label-menu-accounting-report-balance-sheet = Bilanz
azerp-label-menu-sales-company-list = Firmen
azerp-label-menu-sales-contact-list = Kontakte
azerp-label-menu-crm-opportunity-pipeline = Verkaufschancen
azerp-label-menu-crm-activity-list = Aktivitäten
azerp-label-menu-sales-quote-list = Angebote
azerp-label-menu-sales-order-list = Kundenaufträge
azerp-label-menu-sales-invoice-list = Rechnungen
azerp-label-menu-subscription-list = Abonnements
azerp-label-menu-sales-promotion-list = Aktionen
azerp-label-menu-sales-channel-list = Vertriebskanäle
azerp-label-menu-settings-discount-rule-list = Rabattregeln
azerp-label-menu-billing-subscription-list = Abrechnung der Abonnements
azerp-label-menu-billing-subscription-plan-list = Abonnementpläne
azerp-label-menu-procurement-supplier-list = Lieferanten
azerp-label-menu-procurement-purchase-requisition-list = Bestellanforderungen
azerp-label-menu-procurement-purchase-order-list = Bestellungen
azerp-label-menu-procurement-product-list = Produkte
azerp-label-menu-procurement-product-category-list = Produktkategorien
azerp-label-menu-inventory-stock-level-list = Lagerbestände
azerp-label-menu-inventory-warehouse-list = Lager
azerp-label-menu-inventory-count-list = Inventuren
azerp-label-menu-returns-rma-list = Retouren
azerp-label-menu-banking-account-list = Bankkonten
azerp-label-menu-manufacturing-bom-list = Stücklisten
azerp-label-menu-manufacturing-routing-list = Arbeitspläne
azerp-label-menu-manufacturing-work-center-list = Arbeitsplätze
azerp-label-menu-manufacturing-work-order-list = Fertigungsaufträge
azerp-label-menu-quality-plan-list = Prüfpläne
azerp-label-menu-quality-inspection-list = Prüfungen
azerp-label-menu-logistics-carrier-list = Spediteure
azerp-label-menu-logistics-shipment-list = Sendungen
azerp-label-menu-logistics-vehicle-list = Fahrzeuge
azerp-label-menu-logistics-driver-list = Fahrer
azerp-label-menu-pm-project-list = Projekte
azerp-label-menu-pm-timesheet-user-view = Meine Zeiterfassung
azerp-label-menu-pm-expense-report-list = Meine Spesen
azerp-label-menu-hr-employee-list = Mitarbeitende
azerp-label-menu-hr-department-list = Abteilungen
azerp-label-menu-hr-position-list = Stellen
azerp-label-menu-hr-absence-list = Abwesenheiten
azerp-label-menu-hr-requisition-list = Stellenanforderungen
azerp-label-menu-hr-report-staffing-analysis = Personalbedarfsanalyse
azerp-label-menu-hr-report-talent-matrix = Talentmatrix
azerp-label-menu-support-ticket-list = Tickets
azerp-label-menu-comms-inbox-view = Posteingang
azerp-label-menu-core-document-list = Dokumente
azerp-label-menu-settings-ecommerce-channel-list = Onlineshop-Kanäle
azerp-label-menu-import-job-list = Importaufträge
azerp-label-menu-admin-user-list = Benutzer
azerp-label-menu-admin-role-list = Rollen
azerp-label-menu-admin-api-key-list = API-Schlüssel
azerp-label-menu-admin-audit-log-list = Änderungsprotokoll
azerp-label-menu-settings-user-list = Benutzer und Zugriff
azerp-label-menu-settings-role-list = Rollen und Rechte
azerp-label-menu-settings-api-key-list = API-Zugriff
azerp-label-menu-settings-ui-profile-list = Oberflächenprofile
azerp-label-menu-settings-number-sequence-list = Nummernkreise
azerp-label-menu-settings-payment-term-list = Zahlungsbedingungen
azerp-label-menu-settings-tax-rate-list = Steuersätze
azerp-label-menu-settings-dunning-level-list = Mahnstufen
azerp-label-menu-settings-custom-field-definition-list = Eigene Felder
azerp-label-menu-auth-mfa-setup-wizard = Zweistufige Anmeldung
## End of the sidebar
azerp-form-unsaved = Das Formular ist nicht gespeichert. Derselbe Schritt noch einmal verwirft es.
