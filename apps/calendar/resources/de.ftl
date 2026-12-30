# AzCalendar's words in German (azul's Fluent; the keys are `azcalendar-<area>-<what>`).
# Every key the source names is here and in the other language's file (l10n_tests.rs).

azcalendar-tab-home = Start

## The window: the ribbon, the panes, FILE's pages

azcalendar-view-day = Tag
azcalendar-view-work-week = Arbeitswoche
azcalendar-view-week = Woche
azcalendar-view-month = Monat
azcalendar-view-schedule = Zeitachse
azcalendar-view-list = Liste
azcalendar-colour-blue = Blau
azcalendar-colour-green = Grün
azcalendar-colour-purple = Violett
azcalendar-colour-orange = Orange
azcalendar-colour-red = Rot
azcalendar-colour-teal = Petrol
azcalendar-colour-olive = Oliv
azcalendar-colour-grey = Grau
azcalendar-print-daily = Tagesformat
azcalendar-print-weekly = Wochenagendaformat
azcalendar-print-monthly = Monatsformat
azcalendar-file-info = Informationen
azcalendar-file-open = Öffnen und exportieren
azcalendar-file-print = Drucken
azcalendar-file-calendars = Kalender
azcalendar-file-options = Optionen
azcalendar-file-about = Info
azcalendar-module-calendar = Kalender
azcalendar-new-appointment = Neuer Termin
azcalendar-new-meeting = Neue Besprechung
azcalendar-today = Heute
azcalendar-next-7-days = Nächste 7 Tage
azcalendar-navigation-pane = Navigationsbereich
azcalendar-meeting-server = Besprechungsserver
azcalendar-import-icalendar-file-ics = iCalendar-Datei importieren (.ics)
azcalendar-export-calendar-as-icalendar = Kalender als iCalendar-Datei exportieren
azcalendar-new-calendar = Neuer Kalender
azcalendar-keyboard-shortcuts = Tastenkombinationen
azcalendar-press-enter-name-rename = Die Termine eines entfernten Kalenders wandern in den ersten.
azcalendar-calendar-like-outlook-s = Ein Kalender mit AzMeet-Links, für ein Gerät oder einen Server.
azcalendar-sync-meeting-links-now = Besprechungslinks synchronisieren
azcalendar-browse = Durchsuchen…
azcalendar-path-of-file = Pfad der Datei
azcalendar-choose-file = Datei auswählen
azcalendar-sync-now = Jetzt synchronisieren
azcalendar-import = Importieren
azcalendar-export = Exportieren
azcalendar-add = Hinzufügen
azcalendar-save = Speichern
azcalendar-file-import = Zu importierende Datei
azcalendar-calendar-ics-exports-folder = calendar.ics
azcalendar-file-name-export = Dateiname für den Export
azcalendar-name = Name
azcalendar-new-calendar-s-name = Name des neuen Kalenders
azcalendar-import-into = Importieren in
azcalendar-calendar-export = Zu exportierender Kalender
azcalendar-new-calendar-named-after = Neuer Kalender, benannt nach der Datei
azcalendar-all-calendars = Alle Kalender
azcalendar-show-navigation-pane = Navigationsbereich anzeigen
azcalendar-tab-view = Ansicht
azcalendar-arrange = Anordnen
azcalendar-new = Neu
azcalendar-go-to = Gehen zu
azcalendar-manage-calendars = Kalender verwalten
azcalendar-layout = Layout
azcalendar-look = Aussehen
azcalendar-tab-file = Datei
azcalendar-navigation-pane-label = Navigationsbereich
azcalendar-date-navigator = Datumsnavigator
azcalendar-my-calendars = Meine Kalender
azcalendar-into = In
azcalendar-remove = Entfernen
azcalendar-status-sending = { $count ->
    [one] 1 Besprechungslink wird gesendet…
   *[other] { $count } Besprechungslinks werden gesendet…
 }
azcalendar-status-links-unreached = { $count ->
    [one] 1 Besprechungslink wartet: Der Server ist nicht erreichbar
   *[other] { $count } Besprechungslinks warten: Der Server ist nicht erreichbar
 }
azcalendar-status-links-waiting = { $count ->
    [one] 1 Besprechungslink wartet auf den Server
   *[other] { $count } Besprechungslinks warten auf den Server
 }
azcalendar-all-day-lower = ganztägig
azcalendar-sync-sending = { $count ->
    [one] 1 Besprechungslink wird an den Besprechungsserver gesendet.
   *[other] { $count } Besprechungslinks werden an den Besprechungsserver gesendet.
 }
azcalendar-sync-waiting = { $count ->
    [one] 1 Besprechungslink wartet: { $why }
   *[other] { $count } Besprechungslinks warten: { $why }
 }
azcalendar-info-counts = { $events } Termine ({ $repeating } wiederkehrend) in { $calendars } Kalendern, { $tasks } Aufgaben.
azcalendar-info-data-folder = Speicherordner: { $folder }
azcalendar-calendar-name-of = Name von { $name }
azcalendar-calendar-colour-of = Farbe von { $name }
azcalendar-keys-new-appointment = Neuer Termin
azcalendar-keys-new-meeting = Neue Besprechung
azcalendar-keys-views = Tag, Arbeitswoche, Woche, Monat, Zeitachse, Liste
azcalendar-keys-back-forward = Zurück, vor
azcalendar-keys-pane = Nächster / vorheriger Bereich
azcalendar-keys-save-close = Speichern & schließen (Terminfenster)
azcalendar-import-dialog = iCalendar-Datei importieren
azcalendar-import-give-file = Die zu importierende Datei angeben oder über „Durchsuchen“ wählen.
azcalendar-reading = { $file } wird gelesen…
azcalendar-imported-name = Importiert
azcalendar-import-left-out = „{ $title }“ wurde übersprungen: { $why }.
azcalendar-imported = { $added } neue Termine aus { $file } importiert; { $there } waren schon vorhanden.
azcalendar-import-beside = { $count ->
    [one] 1 Termin weicht von Ihrem Termin ab: Ihrer bleibt unverändert, der aus der Datei steht daneben.
   *[other] { $count } Termine weichen von Ihren Terminen ab: Ihre bleiben unverändert, die aus der Datei stehen daneben.
 }
azcalendar-exported = { $count ->
    [one] 1 Termin nach { $path } exportiert.
   *[other] { $count } Termine nach { $path } exportiert.
 }
azcalendar-calendar-needs-name = Ein Kalender braucht einen Namen.
azcalendar-calendar-give-name = Geben Sie einen Namen für den neuen Kalender ein.
azcalendar-calendar-exists = Es gibt bereits einen Kalender namens „{ $name }“.
azcalendar-server-give-address = Die Adresse des Besprechungsservers eingeben, z. B. https://meet.example.com oder http://127.0.0.1:8787.

## Views and printing

azcalendar-more = +{ $count } weitere
azcalendar-agenda-today = Heute, { $day }
azcalendar-agenda-tomorrow = Morgen, { $day }
azcalendar-dismiss = Schließen
azcalendar-empty-calendar = Noch keine Termine. Zum Anlegen auf eine Uhrzeit klicken.
azcalendar-empty-calendar-touch = Noch keine Termine. Zum Anlegen auf eine Uhrzeit tippen.
azcalendar-import-more = Importieren…
azcalendar-back = Zurück
azcalendar-forward = Vor
azcalendar-open-day = { $day } öffnen
azcalendar-more-on = { $count } weitere am { $day }
azcalendar-agenda-empty = Keine Termine in den nächsten 7 Tagen
azcalendar-print-pages-landscape = { $pages ->
    [one] 1 Seite, A4 quer
   *[other] { $pages } Seiten, A4 quer
 }
azcalendar-print-pages-portrait = { $pages ->
    [one] 1 Seite, A4 hoch
   *[other] { $pages } Seiten, A4 hoch
 }
azcalendar-all-day = Ganztägig
azcalendar-print-week = KW { $week }
azcalendar-print-no-pdf = Das PDF konnte nicht erstellt werden.
azcalendar-print-style = Druckformat
azcalendar-print-range = Druckbereich
azcalendar-print-start = Beginn
azcalendar-print-end = Ende
azcalendar-print-date-of = { $what } des Ausdrucks
azcalendar-print-making-preview = Die Vorschau wird erstellt…
azcalendar-print-updating-preview = Die Vorschau wird aktualisiert…
azcalendar-print-page-of = Seite { $page } von { $pages }
azcalendar-print-preview-first = Die Vorschau zeigt die ersten { $shown } Seiten; „Drucken“ speichert alle { $pages }.
azcalendar-print-saved = { $name } gespeichert ({ $what })
azcalendar-print-printed = Gedruckt am { $day } - AzCalendar

## The week, meetings, files and reminders

azcalendar-meet-will-mint = Der Link wird beim Speichern erstellt.
azcalendar-event-all-day = { $title }, ganztägig
azcalendar-join-meeting = Beitreten
azcalendar-meet-link-waits = Der AzMeet-Link wartet auf den Server
azcalendar-add-title = Titel hinzufügen
azcalendar-more-options = Weitere Optionen
azcalendar-add-meet-link = AzMeet-Link hinzufügen
azcalendar-saved-with-link = „{ $title }“ mit dem AzMeet-Link { $link } gespeichert
azcalendar-both-kept = „{ $title }“ wurde auch auf einem anderen Gerät geändert. Beide Fassungen bleiben erhalten.
azcalendar-both-in-one = „{ $title }“ wurde auf zwei Geräten geändert. Entferntes kann wieder da sein.
azcalendar-both-kept-some = Ein Termin wurde auch auf einem anderen Gerät geändert. Beide Fassungen bleiben erhalten.
azcalendar-meet-unreadable = Die Antwort des Besprechungsservers konnte nicht gelesen werden ({ $why }).
azcalendar-meet-wrong-link = Der Besprechungsserver hat einen Link gesendet, der nicht zum erstellten Raum passt: { $link }
azcalendar-meet-own-room = Der Besprechungsserver unter { $server } ist zu alt für Links aus AzCalendar. Aktualisieren Sie den Server.
azcalendar-meet-unreachable = Der Besprechungsserver unter { $server } ist nicht erreichbar: { $why }
azcalendar-meet-rate-limited = Zu viele neue Besprechungen aus diesem Netzwerk. In ein paar Minuten noch einmal versuchen.
azcalendar-meet-answered-with = Der Besprechungsserver antwortete mit { $status }: { $message }
azcalendar-meet-answered = Der Besprechungsserver antwortete mit { $status }.
azcalendar-meet-timed-out = Zeitüberschreitung
azcalendar-meet-no-answer = keine Antwort
azcalendar-read-no-file = { $path } konnte nicht gelesen werden: Datei nicht gefunden.
azcalendar-read-failed-why = { $path } konnte nicht gelesen werden: { $why }
azcalendar-read-failed = { $path } konnte nicht gelesen werden.
azcalendar-write-failed = { $path } konnte nicht geschrieben werden: { $why }. Es wird gleich noch einmal versucht.
azcalendar-changes-not-written = { $count ->
    [one] 1 Änderung konnte nicht geschrieben werden. Das Fenster noch einmal schließen, um ohne sie zu beenden.
   *[other] { $count } Änderungen konnten nicht geschrieben werden. Das Fenster noch einmal schließen, um ohne sie zu beenden.
 }
azcalendar-untitled = (Kein Titel)
azcalendar-menu-open = Öffnen und Exportieren…
azcalendar-menu-print = Drucken…
azcalendar-menu-calendars = Kalender…
azcalendar-menu-view = Ansicht
azcalendar-menu-go-to-today = Zu Heute gehen
azcalendar-menu-settings = Einstellungen
azcalendar-menu-meeting-server = Besprechungsserver…
azcalendar-reminder-on = Erinnerung: { $title } ist am { $day }{ $place }.
azcalendar-reminder-at = Erinnerung: { $title } beginnt um { $time }{ $place }.
azcalendar-reminder-day-at = Erinnerung: { $title } beginnt am { $day } um { $time }{ $place }.
azcalendar-program-missing = { $path } existiert nicht
azcalendar-program-folder-unknown = der Ordner des AzCalendar-Programms ist unbekannt
azcalendar-opening-azmeet = AzMeet wird für „{ $title }“ geöffnet…
azcalendar-azmeet-not-started = AzMeet konnte nicht gestartet werden ({ $why }), daher wurde der Link der Besprechung kopiert: { $link }
azcalendar-azmeet-not-started-link = AzMeet konnte nicht gestartet werden ({ $why }). Der Link der Besprechung: { $link }
azcalendar-azmeet-no-handler = keine App auf diesem Gerät öffnet den Link
azcalendar-join-other-server = Diese Besprechung ist auf { $host }, nicht auf Ihrem Besprechungsserver. Dort beitreten?
azcalendar-join-open-server = { $host } hat keine verschlüsselte Verbindung. AzMeet tritt dort nicht bei.
azcalendar-join-unusable-server = Die Adresse des Servers dieser Besprechung ist ungültig. AzMeet tritt dort nicht bei.

## The event window

azcalendar-reminder-none = Keine
azcalendar-reminder-at-start = Zu Beginn
azcalendar-reminder-5-minutes = 5 Minuten vorher
azcalendar-reminder-10-minutes = 10 Minuten vorher
azcalendar-reminder-15-minutes = 15 Minuten vorher
azcalendar-reminder-30-minutes = 30 Minuten vorher
azcalendar-reminder-1-hour = 1 Stunde vorher
azcalendar-reminder-1-day = 1 Tag vorher
azcalendar-reminder-1-day-at-nine = 1 Tag vorher um 9:00 Uhr
azcalendar-reminder-2-days-at-nine = 2 Tage vorher um 9:00 Uhr
azcalendar-reminder-1-week-at-nine = 1 Woche vorher um 9:00 Uhr
azcalendar-keep-running = Weiterlaufen, wenn das Fenster geschlossen ist
azcalendar-kept-running = AzCalendar läuft (minimiert) weiter, damit Ihre Erinnerungen kommen. Strg+Q beendet.
azcalendar-not-an-occurrence = Dieser Termin gehört zu keiner Serie.
azcalendar-repeat-at-least-once = Geben Sie mindestens 1 Wiederholung ein.
azcalendar-repeat-ends-before = Die Wiederholung muss am ersten Tag des Termins oder danach enden.
azcalendar-times-end-that-day = Ein Termin mit Uhrzeiten endet am selben Tag. Für mehrere Tage wählen Sie „Ganztägig“.
azcalendar-untitled-window = Unbenannt
azcalendar-kind-meeting = Besprechung
azcalendar-kind-appointment = Termin
azcalendar-editor-title = { $title } - { $kind }
azcalendar-give-a-title = Titel des Termins fehlt
azcalendar-end-after-start = Der Termin muss nach seinem Beginn enden.
azcalendar-end-on-first-day = Der Termin muss an seinem ersten Tag oder danach enden.
azcalendar-cannot-save = Dieser Termin kann nicht gespeichert werden: { $why }.
azcalendar-no-random-bytes = Der Besprechungslink konnte nicht erstellt werden: Das System hat keine Zufallszahlen geliefert.
azcalendar-not-an-address = { $who } ist keine gültige E-Mail-Adresse.
azcalendar-repeat-never = Wiederholt sich nicht
azcalendar-repeat-weekdays = Jeden Werktag (Montag bis Freitag)
azcalendar-repeat-custom-rule = Benutzerdefiniert: { $rule }
azcalendar-repeat-custom = Benutzerdefiniert
azcalendar-editor-already-open = Ein Termin ist bereits in einem eigenen Fenster geöffnet. Zuerst speichern oder schließen.
azcalendar-editor-closed = Dieser Termin ist geschlossen.
azcalendar-editor-actions = Aktionen
azcalendar-save-close = Speichern & schließen
azcalendar-delete = Löschen
azcalendar-delete-occurrence = Nur diesen Termin löschen
azcalendar-delete-series = Serie löschen
azcalendar-ribbon-add-meet = AzMeet-Link hinzufügen
azcalendar-close = Schließen
azcalendar-tab-meeting = Besprechung
azcalendar-tab-appointment = Termin
azcalendar-replace = Ersetzen
azcalendar-editor-edit = Bearbeiten
azcalendar-this-occurrence = Dieser Termin ({ $day })
azcalendar-whole-series = Ganze Serie
azcalendar-editor-subject = Titel
azcalendar-editor-attendees = Teilnehmer
azcalendar-editor-location = Ort
azcalendar-start-date = Startdatum
azcalendar-start-time = Startzeit
azcalendar-editor-start = Beginn
azcalendar-end-date = Enddatum
azcalendar-end-time = Endzeit
azcalendar-editor-end = Ende
azcalendar-editor-repeat = Wiederholen
azcalendar-editor-reminder = Erinnerung
azcalendar-editor-calendar = Kalender
azcalendar-link-waits = { $link } (wartet auf den Besprechungsserver)
azcalendar-notes = Notizen
azcalendar-series-gone = Die Terminserie wurde inzwischen gelöscht.
azcalendar-occurrence-removed = Der Termin am { $day } wurde gelöscht.
azcalendar-deleted-event = „{ $title }“ gelöscht

## Import notes

azcalendar-import-not-icalendar = Das ist keine iCalendar-Datei (kein BEGIN:VCALENDAR).
azcalendar-import-too-big = { $file } überschreitet das Importlimit von { $max } MB und wurde übersprungen.
azcalendar-import-capped = Die Datei überschreitet das Importlimit: { $left } Termine wurden übersprungen.
azcalendar-open-capped = Zu viele Dateien in einer Anfrage ({ $count }): Die ersten { $max } wurden geöffnet.
azcalendar-open-failed = { $name } konnte nicht geöffnet werden: { $why }
azcalendar-share-failed = { $title } wurde unter { $path } gespeichert, aber das Teilen-Fenster ließ sich nicht öffnen: { $why }
azcalendar-import-zone-without-rules = Die Zeitzone „{ $zone }“ hat in der Datei keine Regeln; die Uhrzeiten bleiben unverändert.
azcalendar-import-no-start = „{ $title }“ hat keinen Beginn und wurde übersprungen.
azcalendar-import-past-midnight = „{ $title }“ geht über Mitternacht hinaus: Hier endet es um 23:59 an seinem ersten Tag.
azcalendar-import-first-date-only = „{ $title }“: { $why }; nur sein erster Termin wird importiert.
azcalendar-import-in-part = „{ $title }“ wurde gekürzt: { $why }.
azcalendar-limit-title-length = Der Titel ist zu lang
azcalendar-limit-location = Der Ort ist zu lang
azcalendar-limit-notes = Die Notizen sind zu lang
azcalendar-limit-guests = Zu viele Teilnehmer
azcalendar-limit-days = Der Termin dauert zu lange
azcalendar-limit-repeat = Der Termin wiederholt sich zu oft
azcalendar-limit-reminder = Die Erinnerung ist zu früh
azcalendar-import-cancelled = „{ $title }“ ist abgesagt und wird ausgelassen.
azcalendar-import-not-events =
    { $count ->
    [one] 1 Eintrag, der kein Termin ist (Aufgabe oder Journaleintrag), wurde übersprungen.
       *[other] { $count } Einträge, die keine Termine sind (Aufgaben oder Journaleinträge), wurden übersprungen.
     }

## Calendars

azcalendar-default-calendar = Kalender

## Der Rahmen: die Seitenleiste, der Ort, die Vorschau, die Blätter

azcalendar-tasks-section = Aufgaben
azcalendar-add-a-calendar = Kalender hinzufügen
azcalendar-status-links-label = Besprechungslinks
azcalendar-goto-placeholder = Datum: 24. Dez, 2026-12-24, +1w, heute
azcalendar-goto-not-a-date = Das ist kein gültiges Datum. Beispiele: 24. Dez, 2026-12-24, +1w oder heute.
azcalendar-jump-field = Zum Datum springen
azcalendar-select-event = Termin auswählen
azcalendar-preview-title = Termin
azcalendar-preview-pane = Vorschau
azcalendar-show-preview = Vorschau anzeigen
azcalendar-sheet-edit = Bearbeiten
azcalendar-sheet-join = An der Besprechung teilnehmen
azcalendar-sheet-copy-link = Besprechungslink kopieren
azcalendar-copy-link = Link kopieren
azcalendar-link-copied = Der Besprechungslink wurde in die Zwischenablage kopiert.
azcalendar-when-time = { $day }, { $time }
azcalendar-when-all-day = { $day }, ganztägig
azcalendar-when-all-day-range = { $first } - { $last }, ganztägig
azcalendar-detail-attendees = Teilnehmer
azcalendar-detail-notes = Notizen
azcalendar-detail-reminder = Erinnerung
azcalendar-detail-link = Besprechungslink
azcalendar-more-attendees = Und { $count } weitere
azcalendar-preview-link-waiting = Der Besprechungslink wartet auf den Besprechungsserver.
azcalendar-preview-link-refused = Der Besprechungsserver hat den Link nicht angenommen.
azcalendar-file-sheet-title = AzCalendar
azcalendar-undo = Rückgängig
azcalendar-restored-event = „{ $title }“ wiederhergestellt
azcalendar-print-kept = Ausdruck direkt unter { $path } gespeichert.
azcalendar-week-grid = Stunden der Woche
azcalendar-day-column = { $day }: über die Stunden ziehen, um einen Termin anzulegen
azcalendar-bar-scope = Termine suchen
azcalendar-needs-an-event = Zuerst einen Termin wählen.
azcalendar-needs-a-meeting = Der gewählte Termin hat keinen Besprechungslink.
azcalendar-cmd-new-appointment = Neuer Termin
azcalendar-cmd-new-meeting = Neue Besprechung mit AzMeet-Link
azcalendar-cmd-today = Zu heute gehen
azcalendar-cmd-next-seven-days = Nächste 7 Tage auflisten
azcalendar-cmd-day = Tag anzeigen
azcalendar-cmd-work-week = Arbeitswoche anzeigen
azcalendar-cmd-week = Woche anzeigen
azcalendar-cmd-month = Monat anzeigen
azcalendar-cmd-schedule = Zeitachse anzeigen
azcalendar-cmd-go = Zum Datum springen
azcalendar-cmd-print = Ansicht drucken
azcalendar-cmd-calendars = Kalender verwalten
azcalendar-cmd-options = Optionen öffnen
azcalendar-cmd-about = Über AzCalendar
azcalendar-cmd-join-meeting = Besprechung des gewählten Termins beitreten
azcalendar-cmd-copy-link = Besprechungslink des gewählten Termins kopieren
azcalendar-cmd-delete = Gewählten Termin löschen

## Calendars on a server (server_events.rs)

azcalendar-server-read-only = Dieser Kalender ist nur lesbar.
azcalendar-server-not-organizer = Nur wer eingeladen hat, kann diese Einladung ändern. Ihre Erinnerung können Sie ändern.
azcalendar-server-no-such-date = Dieser Termin gehört nicht mehr zur Serie.
azcalendar-server-unreadable = Dieser Termin kann hier nicht geändert werden.
azcalendar-server-both-kept = Der Termin wurde auch auf dem Server geändert. Beide Fassungen sind erhalten.
