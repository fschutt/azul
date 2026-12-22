# AzTasks' words in German (src/l10n.rs): Microsoft To Do's and Outlook's terms, "Sie".

## The window
aztasks-tasks = Aufgaben

## Commands, views, the ribbon and the status bar

aztasks-smart-today = Heute
aztasks-smart-upcoming = Demnächst
aztasks-smart-scheduled = Geplant
aztasks-smart-flagged = Markiert
aztasks-smart-all = Alle
aztasks-smart-completed = Erledigt
aztasks-overdue = Überfällig
aztasks-completed-count = Erledigt ({ $count })
aztasks-other-list = Andere
aztasks-column-to-do = Zu erledigen
aztasks-column-doing = In Arbeit
aztasks-column-done = Erledigt
aztasks-cmd-new-task = Neue Aufgabe
aztasks-cmd-new-list = Neue Liste
aztasks-cmd-complete = Erledigen
aztasks-cmd-flag = Markieren
aztasks-cmd-delete = Löschen
aztasks-cmd-move-up = Nach oben
aztasks-cmd-move-down = Nach unten
aztasks-cmd-show = { $view } anzeigen
aztasks-cmd-search = Suchen
aztasks-cmd-settings = Einstellungen
aztasks-cmd-shortcuts = Tastenkombinationen
aztasks-cmd-about = Info zu AzTasks
aztasks-cmd-todo-bar = Aufgabenleiste
aztasks-cmd-navigation = Navigationsbereich
aztasks-cmd-completed = Erledigte Aufgaben in Listen
aztasks-cmd-sort-manual = Manuell sortieren
aztasks-cmd-sort-due = Nach Fälligkeitsdatum sortieren
aztasks-cmd-sort-priority = Nach Priorität sortieren
aztasks-cmd-sort-title = Nach Titel sortieren
aztasks-cmd-sort-created = Nach Erstellung sortieren
aztasks-cmd-theme-flat = Design Flat
aztasks-cmd-theme-flora = Design Flora
aztasks-cmd-mode-light = Heller Modus
aztasks-cmd-mode-dark = Dunkler Modus
aztasks-cmd-mode-system = Modus des Systems
aztasks-category-task = Aufgabe
aztasks-category-go = Navigation
aztasks-category-app = App
aztasks-category-view = Ansicht
aztasks-move-to = Verschieben nach...
aztasks-move-selected-to = Die ausgewählten Aufgaben verschieben nach
aztasks-tab-home = Start
aztasks-group-new = Neu
aztasks-group-manage = Verwalten
aztasks-group-arrange = Anordnen
aztasks-tab-view = Ansicht
aztasks-group-sort-by = Sortieren nach
aztasks-group-show = Anzeigen
aztasks-group-appearance = Darstellung
aztasks-tab-file = Datei
aztasks-status-due-today = { $count } heute fällig
aztasks-status-overdue = { $count } überfällig
aztasks-status-not-saved = { $count } nicht gespeichert - erneut versuchen
aztasks-status-saving = Speichere { $count }...
aztasks-status-reading = Lese...
aztasks-status-saved = Gespeichert
aztasks-status-open = { $count } offen
aztasks-todo-new-today = Neue Aufgabe für heute
aztasks-todo-new-for = Neue Aufgabe für { $day }
aztasks-todo-no-reminders = Keine Erinnerungen an diesem Tag.
aztasks-confirm-delete-list = Die Liste „{ $name }“ und { $count ->
    [one] ihre 1 Aufgabe
   *[other] ihre { $count } Aufgaben
 } löschen? Das kann nicht rückgängig gemacht werden.
aztasks-confirm-clear-completed = { $count ->
    [one] Die 1 Aufgabe löschen, die vor mehr als 30 Tagen erledigt wurde?
   *[other] Die { $count } Aufgaben löschen, die vor mehr als 30 Tagen erledigt wurden?
 }

## The panes, the settings and the notices

aztasks-page-about = Info
aztasks-settings-general = Allgemein
aztasks-settings-reminders = Erinnerungen
aztasks-settings-data = Daten
aztasks-settings-find = Eine Einstellung suchen
aztasks-settings-default-list = Standardliste
aztasks-settings-default-list-what = wohin eine neue Aufgabe aus Heute, Alle oder einem Tag kommt
aztasks-settings-week-starts = Woche beginnt am
aztasks-settings-completed = Erledigte Aufgaben
aztasks-settings-completed-name = Erledigte Aufgaben unter einer Liste anzeigen
aztasks-settings-completed-what = sie unter den offenen Aufgaben einer Liste anzeigen (eingeklappt)
aztasks-settings-os-shows = Dieses System zeigt sie an ({ $why }).
aztasks-settings-os-none = Nicht auf diesem System: { $why }. Erinnerungen erscheinen nur im Fenster.
aztasks-settings-reminder-time = Erinnerungszeit
aztasks-settings-reminder-time-what = für Aufgaben, die an einem Tag ohne Uhrzeit fällig sind, und eine neue Fälligkeitszeit
aztasks-settings-sounds = Töne
aztasks-settings-sounds-name = Bei einer Erinnerung einen Ton abspielen
aztasks-settings-sounds-what = den Ton des Systems bei einer Erinnerung abspielen
aztasks-settings-notifications = Benachrichtigungen
aztasks-settings-notifications-name = Erinnerungen als Benachrichtigungen anzeigen
aztasks-settings-notifications-what = eine Erinnerung auch als Benachrichtigung des Systems anzeigen
aztasks-settings-contents =
    { $lists ->
    [one] 1 Liste
       *[other] { $lists } Listen
     }, { $tasks ->
    [one] 1 Aufgabe
       *[other] { $tasks } Aufgaben
     } ({ $open } offen), { $skipped ->
    [one] 1 Datei übersprungen
       *[other] { $skipped } Dateien übersprungen
     }
aztasks-settings-data-folder = Speicherordner
aztasks-settings-data-folder-what = Speichert jede Aufgabe als JSON-Datei (tasks/<Liste>/<Aufgabe>.json) samt Listen-Metadaten und Anhängen – passend für die Synchronisierung mit S3.
aztasks-settings-contents-title = Inhalt
aztasks-settings-import-export = Import und Export
aztasks-settings-sample = Beispiel
aztasks-settings-add-sample = Die Beispielaufgaben hinzufügen
aztasks-settings-sample-what = Listen und Aufgaben zum Ausprobieren von AzTasks
aztasks-settings-import-file = Zu importierende iCalendar-Datei
aztasks-settings-browse = Durchsuchen...
aztasks-settings-import = Importieren
aztasks-settings-import-what = Die Aufgaben einer iCalendar-Datei (Outlook, Apple Erinnerungen, Thunderbird) kommen in die Standardliste.
aztasks-settings-export = Exportieren
aztasks-settings-export-what = die angezeigte Liste (oder jede Aufgabe) als iCalendar-Datei in aztasks/exports
aztasks-keys-up-down = Pfeil auf / ab
aztasks-keys-up-down-what = Die Aufgabe darüber / darunter auswählen (Umschalt erweitert)
aztasks-keys-click = Klick / Umschalt+Klick / Cmd+Klick
aztasks-keys-click-what = Eine Aufgabe / einen Bereich auswählen / eine hinzufügen
aztasks-keys-drag = Eine Aufgabe ziehen
aztasks-keys-drag-what = Vor eine andere legen (auf die Aufgabe einer anderen Liste: dorthin verschieben)
aztasks-keys-enter = Eingabe (Schnelleingabe)
aztasks-keys-enter-what = Die eingegebene Aufgabe hinzufügen; ein Klick auf einen Chip behält seine Wörter
aztasks-keys-esc = Esc
aztasks-keys-esc-what = Die Backstage schließen; die Schnelleingabe leeren
aztasks-keys-lists = Cmd+7 .. Cmd+9
aztasks-keys-lists-what = Die ersten drei Listen
aztasks-keys-note = Cmd ist die Befehlstaste unter macOS und sonst Strg. Einzelne Tasten wirken, solange kein Textfeld den Fokus hat.
aztasks-about-version = Version { $version }
aztasks-about-summary = Aufgaben und Erinnerungen: intelligente Listen, Listen in Gruppen, Tags, Schnelleingabe in einfachen Wörtern (Englisch und Deutsch), wiederkehrende Aufgaben, Erinnerungen, Schritte, Notizen und Dateien.
aztasks-about-data = Speicherordner: { $folder }
aztasks-about-notifications = Benachrichtigungen: { $why }
aztasks-about-no-notifications = Benachrichtigungen: nicht auf diesem System ({ $why })
aztasks-about-built = Gebaut mit azul. MIT-Lizenz.
aztasks-import-dialog = Aufgaben aus einer iCalendar-Datei importieren
aztasks-import-give-file = Die zu importierende iCalendar-Datei angeben oder über „Durchsuchen“ wählen.
aztasks-import-reading = Lese { $path }...
aztasks-exported = { $count ->
    [one] 1 Aufgabe nach { $path } exportiert.
   *[other] { $count } Aufgaben nach { $path } exportiert.
 }
aztasks-load-failed = Die Aufgaben konnten nicht gelesen werden: { $why }
aztasks-attach-failed = „{ $name }“ konnte nicht angehängt werden: { $why }
aztasks-files-failed = Das Verschieben oder Löschen der Anhänge ist fehlgeschlagen: { $why }
aztasks-changes-not-written = { $count ->
    [one] 1 Änderung konnte nicht geschrieben werden. Das Fenster noch einmal schließen, um ohne sie zu beenden.
   *[other] { $count } Änderungen konnten nicht geschrieben werden. Das Fenster noch einmal schließen, um ohne sie zu beenden.
 }
aztasks-imported = { $count ->
    [one] 1 Aufgabe aus { $file } importiert.
   *[other] { $count } Aufgaben aus { $file } importiert.
 }
aztasks-imported-some = { $count ->
    [one] 1 Aufgabe
   *[other] { $count } Aufgaben
 } aus { $file } importiert; { $missed } nicht gelesen: { $first }
aztasks-search = Aufgaben suchen
aztasks-my-lists = Meine Listen
aztasks-tags = Tags
aztasks-lists = Listen
aztasks-layout-month = Monat
aztasks-layout-board = Board
aztasks-layout-list = Liste
aztasks-month-previous = Vorheriger Monat
aztasks-month-next = Nächster Monat
aztasks-month-this = Dieser Monat
aztasks-planned-month = Geplanter Monat
aztasks-more = +{ $count } weitere
aztasks-board-of = Board { $list }
aztasks-board-empty-to-do = Keine Aufgaben unter „Zu erledigen“.
aztasks-board-empty-doing = Eine Karte hierher ziehen, wenn die Aufgabe begonnen wird.
aztasks-board-empty-done = Eine Karte hierher ziehen, wenn sie erledigt ist.
aztasks-board-empty-doing-phone = Keine Aufgabe gestartet. Eine Aufgabe gedrückt halten und „Beginnen“ wählen.
aztasks-board-empty-done-phone = Noch keine erledigten Aufgaben.
aztasks-board-columns = Board-Spalten
aztasks-month-day-count = { $day }, { $count ->
    [one] 1 Aufgabe
   *[other] { $count } Aufgaben
 }
aztasks-count-tasks = { $count ->
    [one] 1 Aufgabe
   *[other] { $count } Aufgaben
 }
aztasks-month-day-none = { $day }, keine Aufgaben
aztasks-month-nothing-planned = Für diesen Tag sind keine Aufgaben geplant.
aztasks-month-day-list = Aufgaben des Tages
aztasks-cmd-start = Beginnen
aztasks-back-to-todo = Zurück zu „Zu erledigen“
aztasks-completed-on = Erledigt { $day }
aztasks-import-no-list = Keine Aufgabenliste für den Import vorhanden; zuerst eine Liste anlegen.
aztasks-deleted-one = „{ $title }“ gelöscht
aztasks-deleted-many = { $count } Aufgaben gelöscht
aztasks-deleted-list = Die Liste „{ $name }“ wurde gelöscht.
aztasks-both-kept = „{ $title }“ wurde auch auf einem anderen Gerät geändert. Beide Fassungen bleiben erhalten.
aztasks-deleted-is-back = Auf einem anderen Gerät geändert, daher nicht gelöscht
aztasks-kept-title = Auf zwei Geräten geändert
aztasks-kept-use = Verwenden
aztasks-kept-drop = „{ $value }“ entfernen
aztasks-removed-file = „{ $name }“ entfernt
aztasks-cleared = { $count ->
    [one] 1 erledigte Aufgabe entfernt.
   *[other] { $count } erledigte Aufgaben entfernt.
 }
aztasks-sample-added = Beispiellisten und -aufgaben wurden hinzugefügt.
aztasks-sample-not-added = Es sind bereits Aufgaben vorhanden; --sample hat keine Beispieldaten hinzugefügt.
aztasks-notification-due = { $title } (fällig { $due })
aztasks-reminder = Erinnerung
aztasks-snooze = 10 Min. schlummern
aztasks-reminder-none = Keine
aztasks-reminder-at-due = Zur Fälligkeit
aztasks-reminder-5-minutes = 5 Minuten vorher
aztasks-reminder-15-minutes = 15 Minuten vorher
aztasks-reminder-1-hour = 1 Stunde vorher
aztasks-reminder-1-day = 1 Tag vorher
aztasks-reminder-on-date = An einem Datum...
aztasks-banner-one = Erinnerung: { $title }
aztasks-banner-two = 2 Erinnerungen: { $a }, { $b }
aztasks-banner-many = { $count } Erinnerungen: { $a }, { $b } und { $more } weitere
aztasks-dismiss = Schließen
aztasks-list-settings = Listeneinstellungen
aztasks-clear-older-than-30 = Ältere als 30 Tage entfernen
aztasks-undo = Rückgängig
aztasks-add = Hinzufügen
aztasks-close-notice = Den Hinweis schließen
aztasks-add-task = Eine Aufgabe hinzufügen
aztasks-enter-add-click-part = Eingabe fügt hinzu · ein Klick auf einen Teil behält seine Wörter
aztasks-reading-your-tasks = Lese Aufgaben...
aztasks-no-tasks-yet = Noch keine Aufgaben
aztasks-type-one-above-like = Oben eine eingeben, etwa „Miete zahlen morgen 9 Uhr #zuhause !hoch“, oder die Beispiellisten ausprobieren.
aztasks-delete-list = Liste löschen...
aztasks-list-name = Listenname
aztasks-no-group-type-one = Keine Gruppe (oder eine eingeben: „Azlin-Start“)
aztasks-group = Gruppe
aztasks-new-tasks-outside-list = Neue Aufgaben außerhalb einer Liste kommen hierher
aztasks-move = Verschieben nach
aztasks-ctrl-cmd-click-adds = Strg / Cmd + Klick fügt eine Aufgabe hinzu, Umschalt + Klick einen Bereich; Leertaste erledigt, Entf löscht.
aztasks-add-time = Uhrzeit hinzufügen
aztasks-no-time = Keine Uhrzeit
aztasks-clear = Entfernen
aztasks-open = Öffnen
aztasks-attach-file = Eine Datei anhängen...
aztasks-title = Titel
aztasks-notes = Notizen
aztasks-add-step = Einen Schritt hinzufügen
aztasks-add-tag = Einen Tag hinzufügen
aztasks-due-date = Fälligkeitsdatum
aztasks-due-time = Fälligkeitszeit
aztasks-repeat = Wiederholen
aztasks-custom-repeat = Eigene Wiederholung
aztasks-reminder-date = Erinnerungsdatum
aztasks-set-due-date-reminder = Ein Fälligkeitsdatum für diese Erinnerung festlegen
aztasks-files = DATEIEN
aztasks-drop-files-window = oder Dateien auf das Fenster ziehen
aztasks-no-task-selected = Keine Aufgabe ausgewählt
aztasks-search-title = Suche: { $query }
aztasks-quick-add-to = Zu { $list } hinzufügen: „Miete zahlen morgen 9 Uhr #zuhause !hoch“
aztasks-quick-add = Eine Aufgabe hinzufügen: „Miete zahlen morgen 9 Uhr #zuhause !hoch“
aztasks-quick-add-to-phone = Zu { $list } hinzufügen
aztasks-empty-today = Heute keine Aufgaben fällig
aztasks-empty-today-what = Den Tag genießen oder oben eine Aufgabe hinzufügen.
aztasks-empty-upcoming = Keine Aufgaben in den nächsten 7 Tagen
aztasks-empty-upcoming-what = Aufgaben mit einem Fälligkeitsdatum in dieser Woche erscheinen hier.
aztasks-empty-scheduled = Keine geplanten Aufgaben
aztasks-empty-scheduled-what = Einer Aufgabe ein Fälligkeitsdatum geben, um sie hier zu sehen.
aztasks-empty-flagged = Keine markierten Aufgaben
aztasks-empty-flagged-what = Eine Aufgabe markieren („!“ in der Schnelleingabe), um sie hier zu behalten.
aztasks-empty-all = Alles erledigt
aztasks-empty-all-what = Jede Aufgabe ist erledigt.
aztasks-empty-completed = Noch keine erledigten Aufgaben
aztasks-empty-completed-what = Erledigte Aufgaben werden hier aufbewahrt.
aztasks-empty-list = Keine Aufgaben in { $list }
aztasks-empty-list-what = Oben eine hinzufügen
aztasks-empty-tag = Keine offenen Aufgaben mit #{ $tag }
aztasks-empty-tag-what = Tags sind Wörter mit einem # in der Schnelleingabe.
aztasks-empty-search = Keine Aufgaben passen zu „{ $query }“
aztasks-empty-search-what = Die Suche durchsucht Titel, Notizen, Tags und Schritte.
aztasks-complete-task = { $title } erledigen
aztasks-priority-of = Priorität { $priority }
aztasks-reminder-when = Erinnerung { $when }
aztasks-attachments = { $count ->
    [one] 1 Anhang
   *[other] { $count } Anhänge
 }
aztasks-color = Farbe
aztasks-name = Name
aztasks-default = Standard
aztasks-selected = { $count ->
    [one] 1 Aufgabe ausgewählt
   *[other] { $count } Aufgaben ausgewählt
 }
aztasks-open-again = Wieder öffnen
aztasks-unflag = Markierung entfernen
aztasks-repeat-never = Nie
aztasks-repeat-daily = Täglich
aztasks-repeat-weekdays = Werktags
aztasks-repeat-weekly = Wöchentlich
aztasks-repeat-two-weeks = Alle 2 Wochen
aztasks-repeat-monthly = Monatlich
aztasks-repeat-yearly = Jährlich
aztasks-repeat-custom = Benutzerdefiniert...
aztasks-steps-of = SCHRITTE · { $done } VON { $total }
aztasks-steps = SCHRITTE
aztasks-step-done = Erledigt: { $step }
aztasks-step-remove = Den Schritt { $step } entfernen
aztasks-due = Fällig
aztasks-next-week = Nächste Woche
aztasks-remind-me = Erinnern
aztasks-reminds = Erinnert { $when }
aztasks-remove-file = { $name } entfernen
aztasks-created-on = Erstellt { $when }
aztasks-attach-bad-name = „{ $name }“ ist kein gültiger Dateiname.
aztasks-attach-dialog = Eine Datei anhängen
aztasks-attach-select-first = Eine Aufgabe wählen, an die die gezogenen Dateien angehängt werden.

## The window on the widget family: the frame, the Preview's details, the sheets and the ribbon

aztasks-smart-lists = Intelligente Listen
aztasks-help = Hilfe
aztasks-status-save = Speicherstatus
aztasks-close = Schließen
aztasks-file-sheet = Datei
aztasks-retry = Erneut versuchen
aztasks-preview-title = Aufgabe
aztasks-cmd-preview = Vorschau
aztasks-cmd-repeat = Wiederholen: { $rule }
aztasks-due-today = Heute fällig
aztasks-due-tomorrow = Morgen fällig
aztasks-detail-schedule = Planung
aztasks-detail-steps = Schritte
aztasks-detail-notes = Notizen
aztasks-detail-organize = Eigenschaften
aztasks-detail-files = Dateien
aztasks-select-task-see-details = Eine Aufgabe wählen, um sie hier zu sehen. Planung, Schritte, Notizen, Eigenschaften und Dateien liegen hinter den Schaltflächen oben.
aztasks-group-due = Fällig
aztasks-group-repeat = Wiederholen
aztasks-group-share = Teilen
aztasks-group-layout = Layout
aztasks-select-first = Zuerst eine Aufgabe wählen
aztasks-choose-list-first = Zuerst eine Liste wählen
aztasks-choose-completed-first = „Erledigt“ wählen, um die alten Aufgaben zu löschen
aztasks-layout-board-needs-list = Das Board zeigt eine Liste: Zuerst eine Liste wählen
aztasks-layout-month-needs-scheduled = Der Monat zeigt die geplanten Aufgaben: Zuerst „Geplant“ wählen
aztasks-import-tasks = Aus iCalendar importieren...
aztasks-export-tasks = Als iCalendar exportieren
aztasks-nothing-to-export = Es gibt keine Aufgaben zum Exportieren
aztasks-more-tasks = { $count ->
    [one] 1 weitere Aufgabe wird nicht angezeigt. Die Liste mit einer Suche eingrenzen.
   *[other] { $count } weitere Aufgaben werden nicht angezeigt. Die Liste mit einer Suche eingrenzen.
 }
aztasks-share-failed = Teilen fehlgeschlagen: { $why }
aztasks-bar-repeat = Wiederholen
aztasks-bar-show = Eine Liste zeigen
aztasks-bar-layout = Ansicht
aztasks-bar-sort = Die Aufgaben sortieren
aztasks-bar-theme = Thema
aztasks-bar-mode = Modus
aztasks-bar-repeat-word = Never, daily, weekdays, weekly, monthly oder yearly sagen.
aztasks-bar-show-word = Today, upcoming, scheduled, flagged, all oder completed sagen.
aztasks-bar-layout-word = Die Ansicht ist list, board oder month.
aztasks-bar-sort-word = Nach manual, due, priority, title oder created sortieren.
aztasks-bar-theme-word = Das Thema ist flat oder flora.
aztasks-bar-mode-word = Der Modus ist light, dark oder system.
aztasks-bar-unknown = Unbekannter Befehl
aztasks-bar-needs-task = Zuerst eine Aufgabe auswählen.
