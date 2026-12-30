# AzReview's words in German (src/l10n.rs), "Sie".

## AzReview

azreview-about-summary = Code-Review mit dem Stift: Ordnerdateien seitenweise durchgehen, mit Tinte und Sprachnotizen markieren und Sitzungen lokal speichern.
azreview-shortcuts-review = Review
azreview-shortcut-save = Die Sitzung jetzt speichern
azreview-shortcut-meaning = Stift nehmen (dieselbe Taste noch einmal: nächste Feder)
azreview-shortcut-previous-nib = Vorherige Feder
azreview-voice-note = { $count ->
    [one] { $count } Sample gesprochener Begründung
   *[other] { $count } Samples gesprochener Begründung
 }
azreview-no-files = Keine prüfbaren Dateien unter { $folder }
azreview-save-failed = Die Sitzung wurde nicht gespeichert: { $why }
azreview-close-not-saved = Nicht gespeichert: { $why }. Schließen Sie das Fenster noch einmal, um ohne Speichern zu beenden.
azreview-menu-ink = Tinte
azreview-cycle-nib = Feder wechseln
azreview-toggle-recording = Aufnahme starten / beenden
azreview-menu-session = Sitzung
azreview-save-now = Jetzt speichern
azreview-reveal-archive = Archivordner zeigen
azreview-files = Dateien
azreview-stop-recording = Aufnahme beenden
azreview-record = Aufnehmen
azreview-save = Speichern
azreview-settings = Einstellungen
azreview-files-switch = Dateien ein- oder ausblenden
azreview-page = Seite { $n }
azreview-dismiss = Schließen
azreview-open-file = Zum Beginnen eine Datei öffnen
azreview-meaning-scope = Bereich
azreview-meaning-issue = Problem
azreview-meaning-question = Frage
azreview-meaning-duplicate = Duplikat
azreview-meaning-praise = Lob
azreview-nib-marker = Marker
azreview-nib-pen = Stift
azreview-nib-audio-pen = Audiostift

## Aufnahme (das Feld des Recorders, src/recorder_panel.rs)

azreview-rec-status-idle = Keine Aufnahme
azreview-rec-status-recording = Aufnahme läuft
azreview-rec-status-paused-user = Pausiert: von Hand
azreview-rec-status-paused-idle = Pausiert: länger ist nichts passiert
azreview-rec-status-paused-quota = Pausiert: der Datenträger ist fast voll
azreview-rec-status-paused-locked = Pausiert: der Bildschirm ist gesperrt
azreview-rec-described-idle = Keine Aufnahme
azreview-rec-described-recording = Aufnahme läuft, { $time } aufgenommen
azreview-rec-described-paused = Aufnahme pausiert, { $time } aufgenommen. { $why }
azreview-rec-start = Aufnahme starten
azreview-rec-stop = Aufnahme beenden
azreview-rec-pause = Pause
azreview-rec-resume = Fortsetzen
azreview-rec-pause-described = Aufnahme pausieren (Tastenkürzel { $hotkey })
azreview-rec-resume-described = Aufnahme fortsetzen (Tastenkürzel { $hotkey })
azreview-rec-track-screen = Bildschirm
azreview-rec-track-camera = Kamera
azreview-rec-track-audio = Mikrofon
azreview-rec-problem = { $track }: { $why }
azreview-rec-disk-free = { $free } frei auf dem Datenträger.
azreview-rec-disk-low = Der Datenträger wird voll: { $free } frei.
azreview-rec-disk-full = Der Datenträger ist voll ({ $free } frei): die Aufnahme bleibt pausiert, bis wieder Platz da ist.
azreview-rec-disk-unknown = Freier Speicherplatz lässt sich nicht lesen; automatische Pause ist deaktiviert.
azreview-rec-minutes-left = { $minutes ->
    [one] Noch etwa { $minutes } Minute.
   *[other] Noch etwa { $minutes } Minuten.
 }
azreview-rec-hours-left = { $hours ->
    [one] Noch etwa { $hours } Stunde.
   *[other] Noch etwa { $hours } Stunden.
 }
azreview-rec-dropped = { $count ->
    [one] { $count } Bild wurde verworfen: der Encoder kam nicht nach.
   *[other] { $count } Bilder wurden verworfen: der Encoder kam nicht nach.
 }
azreview-rec-will-display = Zeichnet alles auf dem Bildschirm auf, solange es läuft: jede App, jedes Fenster und den Mauszeiger.
azreview-rec-will-window = Zeichnet nur das AzReview-Fenster auf.
azreview-rec-will-own = Zeichnet nur die Inhalte von AzReview auf.
azreview-rec-will-camera = Zeichnet die Kamera auf
azreview-rec-will-voice = Zeichnet das Mikrofon auf
azreview-rec-will-events = Führt ein Protokoll über den Stift, die geöffneten Dateien und das Gesagte.
azreview-rec-denied = { $track } wird nicht aufgezeichnet: das System hat { $who } nicht erlaubt ({ $why })
azreview-rec-access-allowed = { $track }: erlaubt.
azreview-rec-access-not-asked = { $track }: das System fragt, wenn die Aufnahme beginnt.
azreview-rec-access-denied = { $track }: für { $who } ausgeschaltet. In den Datenschutz-Einstellungen des Systems einschalten und dann erneut starten.
azreview-rec-access-restricted = { $track }: auf diesem Rechner eingeschränkt (ein Profil oder die Kindersicherung).
azreview-rec-notice-disk-low = Der Datenträger wird voll: { $free } frei, und die Aufnahme pausiert unter { $min }.
azreview-rec-notice-resumed = Die Aufnahme läuft weiter
azreview-rec-notice-ending = Die Aufnahme erreicht die maximale Dauer in { $time }.
azreview-rec-notice-length-reached = Die Aufnahme hat die maximale Dauer erreicht und wurde beendet.
azreview-rec-notice-screen-gap = Der Bildschirm war eine Weile weg ({ $why }): das Video hat dort eine Lücke.
azreview-rec-notice-manifest-error = Die Notizen der Aufnahme konnten nicht geschrieben werden: { $why }
azreview-rec-error-busy = Es läuft schon eine Aufnahme.
azreview-rec-error-nothing = Bildschirm, Kamera und Mikrofon sind in den Einstellungen alle aus; es gibt nichts aufzunehmen.
azreview-rec-error-disk-full = Auf dem Datenträger sind { $free } frei, weniger als die { $min }, die der Recorder frei hält. Platz schaffen oder diese Grenze in den Einstellungen senken.
azreview-rec-error-io = Die Aufnahme konnte nicht gestartet werden: { $why }
azreview-rec-error-window-source = Für die Fensteraufnahme fehlt noch die System-Fenster-ID. Stattdessen in den Einstellungen einen Bildschirm oder AzReview-Frames wählen.
azreview-rec-notice-saved = Gespeichert: { $name } ({ $length }, { $size })
azreview-rec-notice-recovered =
    { $count ->
    [one] { $count } abgebrochene Aufnahme wiederhergestellt.
       *[other] { $count } abgebrochene Aufnahmen wiederhergestellt.
     }
azreview-rec-error-delete = { $name } wurde nicht gelöscht: { $why }
azreview-rec-error-recover = { $name } konnte nicht wiederhergestellt werden: { $why }
azreview-rec-window-title = Aufnahme
azreview-rec-hotkey-description = Aufnahme pausieren oder fortsetzen
azreview-rec-hotkey-unavailable = Die Pausentaste ist nicht verfügbar: ein anderes Programm hat sie.
azreview-rec-preview-on = Kamera zeigen
azreview-rec-preview-off = Kamera ausblenden
azreview-rec-preview = Kameravorschau
azreview-rec-list-title = Aufnahmen
azreview-rec-reveal = Ordner zeigen
azreview-rec-delete = Löschen
azreview-rec-delete-sure = Endgültig löschen?
azreview-rec-notice-display-missing = Der konfigurierte Bildschirm { $id } fehlt; es wird stattdessen der Bildschirm dieses Fensters aufgenommen.
azreview-menu-recorder = Aufnahme...
azreview-rec-who-unknown = das Programm, das AzReview gestartet hat
azreview-rec-state-complete = Vollständig
azreview-rec-state-recovered = Nach dem Ende der App wiederhergestellt
azreview-rec-state-unfinished = Nicht abgeschlossen
azreview-rec-state-damaged = Nicht lesbar
azreview-rec-row-problem = { $why }
azreview-rec-export = Video exportieren
azreview-rec-export-cancel = Export abbrechen
azreview-rec-export-open = Video öffnen
azreview-rec-export-running = Video wird erstellt: { $percent } %
azreview-rec-export-done = Video: { $name } ({ $size })
azreview-rec-export-failed = Das Video konnte nicht exportiert werden: { $why }
azreview-rec-export-cancelled = Der Export wurde abgebrochen.
azreview-rec-export-note = Hinweis: { $note }
azreview-rec-error-export = { $name } wurde nicht exportiert: { $why }

## Whiteboard

azreview-whiteboard-notice-too-many-items = Das Whiteboard ist voll ({ $limit } Elemente). Zuerst ein Element entfernen.
azreview-whiteboard-notice-pictures-too-big = Die Bilder auf dem Whiteboard belegen so viel Speicher wie erlaubt ({ $limit } Pixel). Zuerst einen Ausschnitt wegnehmen.
azreview-whiteboard-notice-picture-too-big = Das Bild dieses Ausschnitts hat { $px } Pixel, mehr als die { $limit }, die ein Ausschnitt haben darf. Weniger Code einkreisen.
azreview-whiteboard-notice-picture-invalid = Das Bild des Ausschnitts ließ sich nicht verwenden: seine Bytes passen nicht zu seiner Größe.
azreview-whiteboard-notice-scale-lowered = Dieser Ausschnitt ist groß: sein Bild wird mit { $used } % Maßstab statt { $wanted } % gezeichnet, damit es in den Speicher passt, und ist deshalb etwas weniger scharf.
azreview-whiteboard-notice-label-shortened = Beschriftungen dürfen höchstens { $limit } Zeichen haben; überzähliger Text wurde abgeschnitten.
azreview-whiteboard-notice-no-such-item = Element { $id } auf dem Whiteboard nicht gefunden.
azreview-whiteboard-notice-arrow-to-itself = Ein Pfeil braucht zwei verschiedene Ausschnitte: er kann nicht am selben beginnen und enden.
azreview-whiteboard-notice-arrow-needs-a-cutout = Ein Pfeil muss an einem Ausschnitt beginnen oder enden.
azreview-whiteboard-notice-arrow-repeated = Es gibt schon einen solchen Pfeil.
azreview-whiteboard-notice-board-repaired = { $dropped } ungültige Elemente im gespeicherten Whiteboard wurden übersprungen.
azreview-whiteboard-jump-file-changed = Die Datei hat sich seit dem Einkreisen geändert; diese Zeilen sind unverändert.
azreview-whiteboard-jump-lines-moved = Diese Zeilen sind verschoben: sie stehen jetzt in den Zeilen { $first } bis { $last }.
azreview-whiteboard-jump-lines-changed = Diese Zeilen haben sich seit dem Einkreisen geändert.
azreview-whiteboard-jump-file-missing = Die Datei existiert nicht mehr
azreview-whiteboard-store-not-a-board = Kein gültiges AzReview-Whiteboard ({ $why }). Die Datei bleibt unverändert, und das Whiteboard startet leer.
azreview-whiteboard-store-not-read = Die Datei dieses Whiteboards konnte nicht gelesen werden ({ $why }). Sie bleibt unverändert. Was Sie jetzt zeichnen, wird nicht gespeichert.
azreview-whiteboard-store-too-new = Dieses Whiteboard wurde von einem neueren AzReview gespeichert (Format { $found }). Es bleibt, wie es ist, und das Whiteboard beginnt leer.
azreview-whiteboard-store-too-large = Diese Whiteboard-Datei ist unerwartet groß ({ $bytes } Bytes). Die Datei bleibt unverändert, und das Whiteboard startet leer.
azreview-whiteboard-surface = Whiteboard
azreview-whiteboard-empty = Code mit dem Stift einkreisen, dann den eingekreisten Teil in diese Leiste ziehen oder darunter "An das Whiteboard senden" drücken, um ihn hier zu behalten. Pfeile zwischen den Stücken zeichnen, um zu zeigen, wie sie zusammengehören.
azreview-whiteboard-drawing = Zeichne das Bild ...
azreview-whiteboard-picture-missing = Das Bild ist nicht verfügbar. Das sind die Zeilen, die es zeigt:
azreview-whiteboard-cutout-name = { $file }, Zeilen { $first } bis { $last }
azreview-whiteboard-label-placeholder = Beschriftung hinzufügen
azreview-whiteboard-label-name = Beschriftung von { $file }, Zeilen { $first } bis { $last }
azreview-whiteboard-arrow-label-name = Beschriftung des Pfeils
azreview-whiteboard-grip = Auf das Whiteboard ziehen
azreview-whiteboard-send = An das Whiteboard senden
azreview-whiteboard-send-name = Zeilen { $first } bis { $last } von { $file } an das Whiteboard senden
azreview-whiteboard-armed-name = Eingekreiste Zeilen { $first } bis { $last }: noch { $seconds } Sekunden, um sie auf das Whiteboard zu bringen
azreview-whiteboard-tip = Code einkreisen, dann in die rechte Leiste ziehen
azreview-whiteboard-help-title = Hilfe zum Whiteboard
azreview-whiteboard-help-circle = Einige Codezeilen mit dem Stift einkreisen. Der Kreis bleibt ein paar Sekunden bereit; der Ring um seinen Griff zeigt, wie viele noch übrig sind.
azreview-whiteboard-help-lift = Den eingekreisten Teil am Griff nehmen (dem kleinen Quadrat an seiner oberen rechten Ecke), oder innerhalb des Kreises drücken und halten.
azreview-whiteboard-help-drop = Ihn auf der Leiste rechts fallen lassen (dazu an den Fensterrand gehen, um sie zu öffnen), oder "An das Whiteboard senden" drücken, dann geht er von selbst dorthin.
azreview-whiteboard-help-jump = Doppelklick auf einen Ausschnitt springt zurück zu seinen Zeilen im Code.
azreview-whiteboard-help-boards = Ein Ordner kann mehrere Whiteboards enthalten (Auswahl oben in der Leiste). Schnappschüsse halten das aktuelle Board samt Begründung fest.
azreview-whiteboard-notice-too-many-boards = Dieser Ordner hat { $limit } Whiteboards, so viele wie Platz ist. Zuerst eines löschen.
azreview-whiteboard-notice-board-name-cut = Whiteboard-Namen dürfen höchstens { $limit } Zeichen haben; überzähliger Text wurde abgeschnitten.
azreview-whiteboard-notice-board-name-empty = Ein Whiteboard braucht einen Namen.
azreview-whiteboard-notice-no-such-board = Dieses Whiteboard gibt es in diesem Ordner nicht.
azreview-whiteboard-notice-board-busy = Speichern oder Öffnen des Whiteboards läuft: einen Moment.
azreview-whiteboard-notice-board-list-locked = Die Whiteboard-Liste dieses Ordners wurde nicht gelesen und lässt sich jetzt nicht ändern.
azreview-whiteboard-notice-history-full = Die Whiteboard-Historie ist voll (Limit: { $snapshots } Schnappschüsse, { $items } Elemente oder { $megabytes } MB Text); bestehender Verlauf bleibt erhalten.
azreview-whiteboard-notice-no-such-snapshot = Schnappschuss auf diesem Whiteboard nicht gefunden.
azreview-whiteboard-notice-pictures-pending = Ein Bild wird noch gezeichnet: einen Moment, dann den Schnappschuss machen.
azreview-whiteboard-boards-not-an-index = Die Whiteboard-Liste dieses Ordners ließ sich nicht lesen ({ $why }). Die Datei bleibt unverändert; es wird eine neue Liste begonnen.
azreview-whiteboard-boards-not-read = Die Whiteboard-Liste dieses Ordners konnte nicht gelesen werden ({ $why }). Sie bleibt unverändert. Was Sie jetzt zeichnen, wird nicht gespeichert.
azreview-whiteboard-boards-too-new = Die Whiteboard-Liste stammt aus einer neueren AzReview-Version (Format { $found }) und blieb unverändert.
azreview-whiteboard-boards-too-large = Die Whiteboard-Liste dieses Ordners ist unerwartet groß ({ $bytes } Bytes). Die Liste bleibt unverändert; es wird eine neue Liste begonnen.
azreview-whiteboard-board-default = Board { $n }
azreview-whiteboard-board-copy = { $name } Kopie
azreview-whiteboard-boards-switcher = Whiteboards, geöffnet: { $name }
azreview-whiteboard-board-new = Neues Whiteboard
azreview-whiteboard-board-rename = Umbenennen
azreview-whiteboard-board-duplicate = Duplizieren
azreview-whiteboard-board-delete = Löschen
azreview-whiteboard-board-up = Nach oben
azreview-whiteboard-board-down = Nach unten
azreview-whiteboard-board-undo = Rückgängig
azreview-whiteboard-board-deleted = Whiteboard "{ $name }" gelöscht
azreview-whiteboard-board-rename-name = Name des Whiteboards { $name }
azreview-whiteboard-board-loading = Öffne das Whiteboard ...
azreview-whiteboard-board-imported = Importiertes Whiteboard
azreview-whiteboard-export = Exportieren ...
azreview-whiteboard-export-name = Geöffnetes Whiteboard als JSON-Datei exportieren
azreview-whiteboard-import = Importieren ...
azreview-whiteboard-import-name = Whiteboard-Datei als neues Whiteboard öffnen
azreview-whiteboard-export-title = „{ $name }“ als JSON-Datei exportieren
azreview-whiteboard-export-what = Eine Datei mit den Ausschnitten und Pfeilen und zu jedem Ausschnitt dem Code, den er zeigt, einem Link auf diese Zeilen in der Revision, in der sie eingekreist wurden, und dem Bild. Ein Web-Viewer kann sie öffnen.
azreview-whiteboard-export-author = Die Datei nennt ihren Autor: { $author } (der Name, mit dem git eingerichtet ist; die Einstellung whiteboard-author ändert ihn oder lässt ihn weg).
azreview-whiteboard-export-author-none = Die Datei nennt keinen Autor (die Einstellung whiteboard-author steht auf off, oder git hat keinen Namen).
azreview-whiteboard-export-pictures-inside = Bilder in der Datei
azreview-whiteboard-export-pictures-beside = Bilder in einem Ordner neben der Datei
azreview-whiteboard-export-scope-history = Whiteboard und Verlauf ({ $n } Schnappschüsse)
azreview-whiteboard-export-scope-board = Whiteboard ohne Verlauf
azreview-whiteboard-export-scope-snapshot = Nur Schnappschuss { $id }
azreview-whiteboard-snapshot = Schnappschuss ...
azreview-whiteboard-snapshot-name = Schnappschuss des Whiteboards machen
azreview-whiteboard-history = Verlauf ({ $n })
azreview-whiteboard-history-name = Schnappschüsse dieses Whiteboards
azreview-whiteboard-restore-why = Das Board von Schnappschuss { $id } wiederhergestellt.
azreview-whiteboard-summary-first = Der erste Schnappschuss dieses Whiteboards: alles darauf ist neu.
azreview-whiteboard-summary-none = Keine Änderungen seit { $parent }.
azreview-whiteboard-summary-counts = Seit { $parent }: { $added } hinzugekommen, { $removed } entfernt, { $moved } verschoben, { $changed } geändert.
azreview-whiteboard-sheet-title = Schnappschuss machen
azreview-whiteboard-sheet-restore-title = Schnappschuss { $id } wiederherstellen
azreview-whiteboard-sheet-code = Der Code steht auf { $rev } in { $branch }.
azreview-whiteboard-sheet-code-none = Dieser Ordner ist kein Git-Repository; der Schnappschuss nennt keine Revision.
azreview-whiteboard-sheet-dirty = Der Arbeitsbaum hat Änderungen, die nicht committet sind: die Revision sagt nicht alles.
azreview-whiteboard-sheet-pending = { $n } Bilder werden noch gezeichnet: der Schnappschuss wartet darauf.
azreview-whiteboard-sheet-why-placeholder = Grund für diese Architektur und Änderungen seit dem letzten Schnappschuss
azreview-whiteboard-sheet-why-name = Grund für den Schnappschuss
azreview-whiteboard-sheet-why = Grund
azreview-whiteboard-sheet-tags-name = Schlagwörter des Schnappschusses
azreview-whiteboard-sheet-tags = Schlagwörter: Entscheidungsnummern, Links auf Issues und Pull Requests, durch Kommas getrennt
azreview-whiteboard-sheet-save = Schnappschuss speichern
azreview-whiteboard-sheet-cancel = Abbrechen
azreview-whiteboard-history-empty = Noch keine Schnappschüsse. Einen machen, um das Board festzuhalten, wie es ist, mit dem Grund dafür.
azreview-whiteboard-snapshot-open-name = Schnappschuss { $id } anzeigen
azreview-whiteboard-snapshot-no-why = (kein Grund angegeben)
azreview-whiteboard-snapshot-unverified = Dieser Schnappschuss wurde nach dem Schreiben geändert: er passt nicht zu seinem Hash.
azreview-whiteboard-viewing = Schnappschuss { $id } bei { $rev }, { $date } UTC: schreibgeschützt
azreview-whiteboard-compare-legend = Gegen { $parent }: grüner Rahmen, { $added } hinzugekommen; roter Geist, { $removed } entfernt; oranger Pfeil, { $moved } verschoben; { $changed } geändert.
azreview-whiteboard-compare-first = Der erste Schnappschuss: alles darin ist neu.
azreview-whiteboard-compare-on = Vergleichen
azreview-whiteboard-compare-name = Mit vorigem Schnappschuss vergleichen
azreview-whiteboard-compare-off = Vergleich beenden
azreview-whiteboard-restore = Wiederherstellen ...
azreview-whiteboard-back = Zurück
azreview-whiteboard-back-name = Zurück zum Whiteboard
azreview-whiteboard-head-moved = Der Code ist von { $from } nach { $to } weitergezogen. Einen neuen Schnappschuss machen, um zu sagen, warum sich die Architektur geändert hat.
azreview-whiteboard-head-material = { $n } Dinge, die seit dem letzten Schnappschuss getan wurden (erledigte Gespräche, angewendete Patches), beginnen den Grund.
azreview-whiteboard-head-take = Schnappschuss machen ...
azreview-whiteboard-head-dismiss = Jetzt nicht
azreview-whiteboard-material-intro = Seit dem letzten Schnappschuss:
azreview-whiteboard-material-more = ... und { $n } weitere
azreview-whiteboard-summary-references = Der Code, auf den die Ausschnitte zeigen: { $moved } verschoben, { $changed } geändert, { $vanished } verschwunden.
azreview-whiteboard-flag-moved = verschoben
azreview-whiteboard-flag-changed = geändert
azreview-whiteboard-flag-vanished = weg
azreview-whiteboard-flag-moved-name = Der Code, auf den dieser Ausschnitt zeigt, ist verschoben: er steht jetzt in den Zeilen { $first } bis { $last }
azreview-whiteboard-flag-changed-name = Der Code, auf den dieser Ausschnitt zeigt, hat sich geändert: er steht jetzt in den Zeilen { $first } bis { $last }, nicht wie das Bild ihn zeigt
azreview-whiteboard-flag-vanished-name = Der Code, auf den dieser Ausschnitt zeigt, ist verschwunden
azreview-whiteboard-export-go = Datei wählen ...
azreview-whiteboard-export-cancel = Abbrechen
azreview-whiteboard-exported = Exportiert nach { $path }: { $pictures } Bilder, { $links } Links auf Code.
azreview-whiteboard-export-failed = Der Export ist fehlgeschlagen: { $why }
azreview-whiteboard-imported = "{ $name }" aus { $file } geöffnet.
azreview-whiteboard-import-failed = Diese Datei konnte nicht geöffnet werden: { $why }

## Diktieren und die Seitenspalte der Notizen

azreview-shortcut-dictate = Während eine Review-Sitzung aufnimmt: den Stift auf dem Code ruhen lassen, um eine Notiz zu diktieren; erneutes Ruhen, Wegbewegen oder Zeichnen beendet es
azreview-notes = Notizen
azreview-notes-switch = Notizen ein- oder ausblenden
azreview-notes-hint-pen = Zuerst oben rechts auf „Review starten“ klicken, dann den Stift { $seconds } s auf den Code halten und sprechen. Falls nichts startet, unter Einstellungen > Diktieren „Stift oder Maus“ wählen.
azreview-notes-hint-any = Zuerst oben rechts "Review starten" drücken. Dann Stift oder Maus { $seconds } s auf dem Code ruhen lassen und sprechen. Die Worte werden hier zur Notiz.
azreview-notes-off = Diktieren ist aus. Einschalten unter Einstellungen > Diktieren.
azreview-listening = Hört zu
azreview-finishing = Schließt ab
azreview-dictation-stop = Stopp
azreview-note-place = Seite { $page }, Zeile { $line }
azreview-note-waiting = Warte auf Worte ...
azreview-note-placeholder = Notiz tippen oder diktieren
azreview-note-name = Notiz { $n }
azreview-note-delete = Notiz { $n } löschen
azreview-conv-chip-name = Gespräch { $n }: { $words }: { $state }
azreview-conv-empty = (noch keine Worte)
azreview-conv-more = { $n } weitere in der Leiste unten
azreview-conv-you = Sie
azreview-conv-agent = Agent
azreview-conv-working = Der Agent arbeitet ...
azreview-conv-suggestions =
    { $n ->
        [one] Ein Vorschlag wartet
       *[other] { $n } Vorschläge warten
    }
azreview-conv-done = Erledigt
azreview-conv-title = { $n }: { $where }
azreview-conv-close = Das Gespräch schließen
azreview-conv-reply-placeholder = Antwort an Agenten
azreview-conv-reply-name = Antwort an Agenten
azreview-conv-reopen = Das Gespräch wieder öffnen
azreview-conv-resolve = Gespräch als erledigt markieren
azreview-conv-send = An den Agenten senden
azreview-conv-ask-again = Agenten noch einmal fragen
azreview-conv-heard-as = Verstanden als: { $words }
azreview-sugg-insert =
    { $n ->
        [one] Eine Zeile nach Zeile { $line } einfügen
       *[other] { $n } Zeilen nach Zeile { $line } einfügen
    }
azreview-sugg-replace = { $old } durch die Wörter darunter ersetzen (Zeile { $line })
azreview-sugg-remove = { $old } entfernen (Zeile { $line })
azreview-sugg-accept = Vorschlag übernehmen
azreview-sugg-reject = Vorschlag ablehnen
azreview-sugg-undo = Neu entscheiden
azreview-sugg-accept-all = Alle übernehmen
azreview-sugg-reject-all = Alle ablehnen
azreview-sugg-taken = Übernommen
azreview-sugg-refused = Abgelehnt
azreview-conv-understood = Verstanden (nach den Namen des Ordners) als: { $words }
azreview-conv-earlier =
    { $n ->
        [one] Ein früherer Beitrag wird nicht gezeigt
       *[other] { $n } frühere Beiträge werden nicht gezeigt
    }
azreview-dictation-denied = Diktieren braucht Spracherkennung, die für AzReview nicht erlaubt ist ({ $why }). Die Spracherkennung in den Systemeinstellungen unter Datenschutz & Sicherheit erlauben.
azreview-dictation-unavailable = Diktieren ist hier nicht verfügbar: { $why }
azreview-dictation-failed = Diktieren ist fehlgeschlagen: { $why }
azreview-load-failed = Die gespeicherte Sitzung konnte nicht gelesen werden: { $why }
azreview-category-dictation = Diktieren
azreview-menu-whiteboard-help = Hilfe zum Whiteboard...
azreview-whiteboard-material-accepted = Gespräch { $n }: Vorschläge übernommen. { $said }
azreview-whiteboard-material-rejected = Gespräch { $n }: Vorschläge abgelehnt. { $said }
azreview-whiteboard-material-answered = Gespräch { $n }: in Worten beantwortet. { $said }
azreview-whiteboard-material-closed = Gespräch { $n }: geschlossen. { $said }
azreview-category-whiteboard = Whiteboard
azreview-whiteboard-armed-when = Kreise behalten für
azreview-armed-8 = 8 s
azreview-armed-15 = 15 s
azreview-armed-30 = 30 s
azreview-armed-60 = 60 s
azreview-dictation-when = Start
azreview-dictation-off = Aus
azreview-dictation-pen = Stift
azreview-dictation-any = Stift oder Maus
azreview-dictation-rest = Ruhezeit
azreview-dictation-quiet = Stopp nach Stille
azreview-dictation-note = Hört nur zu, während eine Review-Sitzung aufnimmt.
azreview-rest-0-8 = 0,8 s
azreview-rest-1-2 = 1,2 s
azreview-rest-2-0 = 2 s
azreview-rest-3-0 = 3 s
azreview-quiet-5 = 5 s
azreview-quiet-10 = 10 s
azreview-quiet-20 = 20 s
azreview-quiet-40 = 40 s

## Ordner öffnen, Rückgängig, die Seiten

azreview-open-folder = Ordner öffnen ...
azreview-choose-folder = Ordner zum Prüfen wählen
azreview-undo = Rückgängig
azreview-redo = Wiederholen
azreview-pages = Seiten der Datei
azreview-shortcut-open-folder = Anderen Ordner zum Prüfen öffnen
azreview-shortcut-undo = Letzten Strich oder letztes Radieren zurücknehmen (Mod+Umschalt+Z: wiederholen)
azreview-ink-surface = Zeichenfläche der Seite { $n }
azreview-recording-level = Aufnahmepegel
azreview-no-folder = Wählen Sie einen Ordner zum Prüfen.
azreview-save-pointer-log = Zeigerprotokoll speichern
azreview-no-folder-hint = Öffnen Sie einen Ordner, um seine Dateien zu prüfen.

## Agenten (die Backends, die antworten: claude -p, Gemini, die APIs; die Fehler in Worten)

azreview-agent-task-exploration = Erkunden
azreview-agent-task-editing = Bearbeiten
azreview-agent-task-export = Export
azreview-agent-backend-claude-print = Claude Code (claude -p)
azreview-agent-backend-anthropic-api = Anthropic-API
azreview-agent-backend-gemini-cli = Gemini-CLI
azreview-agent-backend-gemini-api = Gemini-API
azreview-agent-backend-mock = Mock (Skript)
azreview-agent-error-not-installed = { $program } ist nicht installiert (gesucht in { $where })
azreview-agent-error-not-logged-in = { $program } ist nicht angemeldet: Terminal öffnen, { $program } starten und anmelden, dann erneut versuchen
azreview-agent-error-key-missing = Der Schlüssel { $reference } ist nicht gesetzt. Ihn in diese Umgebungsvariable oder dieses Schlüsselbund-Objekt legen (niemals in die Einstellungen)
azreview-agent-error-key-denied = Der Schlüssel { $reference } konnte nicht gelesen werden: { $why }
azreview-agent-error-timeout = Zeitüberschreitung nach { $secs } s
azreview-agent-error-cancelled = Abgebrochen
azreview-agent-error-busy = { $running } Agenten arbeiten bereits (höchstens { $cap } gleichzeitig). Warten, bis einer fertig ist
azreview-agent-error-spawn = { $program } konnte nicht gestartet werden: { $why }
azreview-agent-error-exit = { $program } wurde mit Exit-Code { $code } beendet: { $detail }
azreview-agent-error-http = Der Dienst antwortete { $status } { $kind }: { $detail }
azreview-agent-error-rate-limited = Der Dienst ist ausgelastet oder sein Limit ist erreicht: { $detail }
azreview-agent-error-network = Der Dienst ist nicht erreichbar: { $why }
azreview-agent-no-reply = Der Agent hat keine gültige Review-Antwort geliefert.
azreview-agent-no-answer = Der Agent hat nicht rechtzeitig geantwortet.
azreview-agent-error-budget = Der Aufruf würde mehr kosten als das Limit von { $limit }. Das Limit in den Einstellungen erhöhen
azreview-agent-error-max-turns = Der Agent hat alle { $turns } Runden verbraucht, ohne zu antworten. Das Limit in den Einstellungen erhöhen oder enger fragen
azreview-agent-error-refused = Der Agent hat abgelehnt: { $detail }
azreview-agent-error-bad-output = Die Antwort konnte nicht gelesen werden ({ $why }): { $excerpt }
azreview-agent-error-too-large = { $what } ist zu groß ({ $size } von { $limit }). Kürzen oder das Limit in den Einstellungen erhöhen
azreview-agent-error-settings = Die Agenten-Einstellungen sind nicht brauchbar: { $why }
azreview-agent-error-unsupported = Hier nicht unterstützt: { $why }
azreview-agent-field-backend = Backend
azreview-agent-hint-backend = Wer antwortet: Claude Code (claude -p, eigene Anmeldung), die Anthropic-API, die Gemini-CLI, die Gemini-API oder ein Mock mit Skript.
azreview-agent-field-model = Modell
azreview-agent-hint-model = Ein Modellname (ein Alias wie haiku, sonnet oder opus folgt dem neuesten Modell seiner Familie). Leer: das Standardmodell des Backends.
azreview-agent-field-timeout = Zeitlimit (Sekunden)
azreview-agent-hint-timeout = Wie lange ein Aufruf dauern darf, bevor er abgebrochen wird.
azreview-agent-field-max-tokens = Längste Antwort (Tokens)
azreview-agent-hint-max-tokens = Das Meiste, was der Dienst in einer Antwort schreiben darf.
azreview-agent-field-budget = Kostenlimit pro Aufruf (US-Cent, 0 = keins)
azreview-agent-hint-budget = Claude Code bricht einen Aufruf ab, der mehr kosten würde.
azreview-agent-field-max-turns = Höchstens Runden (0 = unbegrenzt)
azreview-agent-hint-max-turns = Wie viele Schritte Claude Code machen darf (eine Datei zu lesen ist ein Schritt).
azreview-agent-field-key = Schlüssel (env:NAME oder keychain:EINTRAG)
azreview-agent-hint-key = Der Name einer Umgebungsvariable oder eines Schlüsselbund-Eintrags, der den Schlüssel enthält. Der Schlüssel selbst steht nie in den Einstellungen. Leer: die eigene Anmeldung des Programms.
azreview-agent-field-program = Programm
azreview-agent-hint-program = Der Pfad des Programms. Leer: im PATH und an den üblichen Orten suchen.
azreview-agent-field-base-url = Adresse des Dienstes
azreview-agent-hint-base-url = Leer: die übliche Adresse. Nur für einen Proxy oder einen Testserver.
azreview-agent-field-args = Zusätzliche Argumente
azreview-agent-hint-args = Zusätzliche Befehlszeilenargumente. Argumente, die die Berechtigungen des Agenten ausweiten würden, werden abgelehnt.
azreview-agent-field-max-concurrent = Agenten, die gleichzeitig arbeiten
azreview-agent-hint-max-concurrent = 1 bis 8. Mehr als zwei können viel vom Kontingent verbrauchen.
azreview-agent-field-limit-scale = Größe der Grenzen
azreview-agent-hint-limit-scale = 1 bis 8 mal die üblichen Grenzen für das, was gesendet und gelesen wird. Nur für eine große Aufgabe erhöhen.
azreview-agent-problem-unknown-backend = { $field }: „{ $word }“ ist kein Backend. Stattdessen claude-print, anthropic-api, gemini-cli, gemini-api oder mock verwenden
azreview-agent-problem-not-a-number = { $field }: „{ $word }“ ist keine Zahl
azreview-agent-problem-out-of-range = { $field }: { $value } liegt außerhalb von { $min } bis { $max }, verwendet wird { $used }
azreview-agent-problem-key-invalid = { $field }: den Schlüssel als env:NAME (eine Umgebungsvariable) oder keychain:EINTRAG schreiben
azreview-agent-problem-key-secret = { $field }: das sieht nach einem Schlüssel selbst aus. Niemals einen Schlüssel in die Einstellungen legen. Ihn in einer Umgebungsvariable oder im Schlüsselbund halten und hier nur deren Namen schreiben
azreview-agent-problem-arg-forbidden = { $field }: { $arg } ist hier nicht erlaubt, da es die Agenten-Rechte ausweiten würde
azreview-agent-problem-model-required = { $field }: ein Modell nennen
azreview-agent-problem-url-invalid = { $field }: { $text } ist keine gültige https://-Adresse (http:// geht nur für diesen Rechner)
azreview-agent-problem-unknown-field = { $field }: keine solche Einstellung ({ $word })

## Das Layout: der Dateibaum, die rechte Leiste, die untere Leiste

azreview-right-bar = Whiteboard ein- oder ausblenden
azreview-agents-none = Kein Agent arbeitet.
azreview-resize-tree = Breite des Dateibaums ändern
azreview-resize-panel = Breite des Whiteboards ändern
azreview-menu-view = Ansicht
azreview-speech-chain = Spracherkenner in der Reihenfolge der Verwendung
azreview-speech-making = Spracherkennung wird vorbereitet
azreview-speech-failed = Die Sprachsitzung konnte nicht gestartet werden ({ $why }): Ein Diktat nutzt den eigenen Erkenner der Engine ohne das Vokabular der Seite.
azreview-page-skip = Weiter zu Seite { $n }
azreview-reviewed-line = { $reviewed } von { $total } Zeilen geprüft ({ $percent } %), { $seen } gesehen
azreview-reviewed-counting = Zähle den Ordner ...
azreview-shortcut-not-reviewed = Datei als ungeprüft/geprüft markieren (auch per Rechtsklick im Dateibaum)
azreview-shortcut-continue = Weiter prüfen: zurück dorthin, wo der Sprung zu einem Gespräch begann
azreview-back-label = Zurück zu { $place }
azreview-not-shown = { $file } wird nicht angezeigt: { $why }
azreview-not-shown-binary = keine reine Textdatei.
azreview-not-shown-large = Dateigröße ({ $size }) überschreitet das Seitenlimit von { $limit }.
azreview-not-shown-unreadable = Es konnte nicht gelesen werden ({ $why }).
azreview-tree-loading = Lese den Ordner ...
azreview-dictation-opening = Öffne das Mikrofon ...
azreview-mic-line = Mikrofon: { $state }
azreview-mic-cold = geschlossen
azreview-mic-warm = geschlossen, der Spracherkenner ist geladen
azreview-mic-armed = offen und wartet (die Mikrofonanzeige des Systems ist an)
azreview-mic-listening = offen, hört zu
azreview-standby-when = Mikrofon bereithalten
azreview-standby-off = Aus
azreview-standby-near = Solange der Stift nah ist
azreview-standby-always = Immer
azreview-standby-idle = Schließen, wenn der Stift weg ist
azreview-idle-15 = 15 s
azreview-idle-30 = 30 s
azreview-idle-120 = 2 Min.
azreview-idle-600 = 10 Min.
azreview-chip-working = Agent arbeitet
azreview-chip-suggested = Vorschlag wartet
azreview-chip-done = erledigt
azreview-chip-failed = Agent konnte nicht antworten
azreview-chip-draft = noch nicht gefragt
azreview-chip-more-done = { $n } weitere erledigte anzeigen
azreview-chip-fewer-done = Erledigte ausblenden
azreview-shortcut-files = Dateien ein- oder ausblenden
azreview-shortcut-whiteboard = Whiteboard ein- oder ausblenden
azreview-agent-field-effort = Aufwand
azreview-agent-hint-effort = Wie gründlich das Modell nachdenkt: low ist schnell und billig, max gründlich. Leer: der Standard des Modells. Ein Modell, das Aufwand nicht kennt, lehnt ihn ab. Die Zeile dann leeren.
azreview-agent-problem-not-a-choice = { $field }: „{ $word }“ muss einer der folgenden Werte sein: { $choices }

## Der Symbolindex: was der Prüfer sagt, dem Code zugeordnet (symbols*.rs)
azreview-symbols-status-walking = Suche Code-Dateien: { $found } gefunden, { $done } gelesen
azreview-symbols-status-indexing = Indiziere Code: { $done } von { $found } Dateien
azreview-symbols-status-ready = { $found } Code-Dateien indiziert
azreview-symbols-note-file-capped = { $file } hat mehr Definitionen, als der Index behält ({ $cap }): die ersten wurden indiziert.
azreview-symbols-note-index-full = Der Index hat sein Limit erreicht ({ $cap } Definitionen); der Rest des Arbeitsbereichs wurde übersprungen.
azreview-symbols-note-memory-full = Der Index hat den Speicher erreicht, den er belegen darf ({ $mb } MB): der Rest des Arbeitsbereichs ist nicht indiziert.
azreview-symbols-note-too-many-files = Der Arbeitsbereich hat mehr Dateien, als der Index behält ({ $cap }): der Rest ist nicht indiziert.
azreview-symbols-skip-unknown-type = keine Dateiart, die der Index liest
azreview-symbols-skip-too-large = größer, als der Index liest
azreview-symbols-skip-binary = kein Text
azreview-symbols-skip-generated = von einem Werkzeug erzeugt
azreview-symbols-skip-minified = Zeilen, die niemand von Hand geschrieben hat
azreview-symbols-skip-unreadable = konnte nicht gelesen werden

# the phone companion (off until the user turns it on)
azreview-category-phone = Telefon-Begleiter
azreview-companion-when = Telefonen die Verbindung erlauben
azreview-companion-off = Aus
azreview-companion-on = An
azreview-companion-status-off = Aus. Netzwerk deaktiviert.
azreview-companion-status-starting = Starte ...
azreview-companion-status-on = An. { $paired } von { $max } Telefonen sind gekoppelt, { $here } verbunden.
azreview-companion-status-failed = Der Begleiter konnte nicht starten: { $why }
azreview-companion-first-run = Telefon verbinden
azreview-companion-pair = Telefon koppeln
azreview-companion-phones = Telefone
azreview-companion-no-phones = Noch kein Telefon ist gekoppelt.
azreview-companion-no-address = Warte auf die Netzwerkadresse dieses Computers...
azreview-companion-full = Vier Telefone sind gekoppelt. Ein Telefon vergessen, um ein weiteres zu koppeln.
azreview-companion-here = verbunden
azreview-companion-away = nicht verbunden
azreview-companion-forget = Telefon vergessen
azreview-companion-forget-name = { $name } vergessen
azreview-companion-offer-title = Kopplungscode
azreview-companion-offer-help = Kopieren Sie den Code und fügen Sie ihn auf dem Telefon ein („Kopplungscode einfügen“), oder scannen Sie das Bild mit dem Telefon. Vergleichen Sie dann die sechs Ziffern auf beiden Bildschirmen. Der Code gilt einmal und fünf Minuten lang.
azreview-companion-offer-text-name = Der Kopplungscode als Text
azreview-companion-copy = Kopplungscode kopieren
azreview-companion-copied = Kopiert. Er verschwindet nach einer Minute aus der Zwischenablage.
azreview-companion-close = Schließen
azreview-companion-asks = Telefon möchte gekoppelt werden: { $name }
azreview-companion-code-name = { $name } möchte gekoppelt werden. Der Code ist { $code }.
azreview-companion-same = Derselbe Code auf dem Telefon?
azreview-companion-accept = Koppeln
azreview-companion-decline = Ablehnen
azreview-companion-pref-reverse = Wischrichtung des Telefons umkehren
azreview-companion-pref-snap = Nach dem Ziehen an den Seitenanfang springen
azreview-companion-pref-buzz-done = Vibrieren, wenn ein Agent fertig ist
azreview-companion-pref-buzz-suggestion = Vibrieren, wenn ein Agent einen Vorschlag hat
azreview-companion-pref-buzz-failed = Vibrieren, wenn ein Agent nicht antworten konnte
azreview-companion-buttons-title = Schnelltasten
azreview-companion-buttons-note = Ein Tippen auf dem Telefon schickt den Text an einen Agenten, mit dem Zusammenhang am Stift: der markierte Bereich, sonst die Zeile, sonst die Seite.
azreview-companion-button-label-name = Beschriftung der Taste { $n }
azreview-companion-button-text-name = Anweisung der Taste { $n }

# die Review-Sitzung: nichts hört zu, bevor sie gestartet ist
azreview-review-start = Review starten
azreview-review-start-name = Review-Sitzung starten – Mikrofon bleibt vorher aus ({ $keys })
azreview-review-recording = Aufnahme { $time }
azreview-review-recording-name = Review-Sitzung nimmt auf, { $time }. Klicken zum Pausieren ({ $keys })
azreview-review-paused = Pausiert { $time }
azreview-review-paused-name = Review-Sitzung pausiert, { $time }. Klicken zum Fortsetzen ({ $keys })
azreview-review-stop = Beenden
azreview-review-stop-name = Die Review-Sitzung beenden und das Mikrofon schließen ({ $keys })
azreview-shortcut-review-toggle = Review-Sitzung starten oder beenden (Mikrofon bleibt vorher aus)
azreview-shortcut-review-pause = Review-Sitzung pausieren oder fortsetzen

# Einstellungen > Agenten
azreview-category-agents = Agenten
azreview-agent-all = Alle Agenten
azreview-agent-more = Weitere Einstellungen
azreview-agent-less = Weniger Einstellungen
azreview-agent-model-default = Standard
azreview-agent-effort-default = Standard
azreview-agent-test = Testen
azreview-agent-test-name = Testen: { $task }
azreview-agent-test-asked = Wird gefragt...
azreview-agent-test-ok = { $who } hat nach { $seconds } s geantwortet: { $words }
azreview-whiteboard-sheet-words = Das in der Aufnahme Gesagte mit aufheben (es wird mit dem Board weitergegeben)

# Einstellungen > Gemeinsames Review, die Leisten und die Zeile eines Reviews mit anderen
azreview-category-session = Gemeinsames Review
azreview-peers-when = Andere dürfen diesen Rechner finden und beitreten
azreview-peers-name = Name dieses Rechners
azreview-peers-note = Alle im lokalen Netz sehen den Namen dieses Computers und Ihren Git-Namen. Beide Seiten bestätigen einen Beitritt.
azreview-peers-status-starting = Wartet auf einen Ordner und das Netzwerk...
azreview-peers-status-alone = An. Niemand ist beigetreten.
azreview-peers-status-on = { $count ->
    [one] 1 anderer Rechner
   *[other] { $count } andere Rechner
}
azreview-peers-status-failed = Der Start ist fehlgeschlagen: { $why }
azreview-peers-mine = mein Rechner
azreview-peers-person = andere Person
azreview-peers-forget = Entfernen
azreview-peers-somebody = Ein Rechner
azreview-peers-nearby = { $who } reviewt dieses Projekt auch.
azreview-peers-join = Beitreten
azreview-peers-not-now = Nicht jetzt
azreview-peers-asks = { $who } möchte mit Ihnen reviewen.
azreview-peers-let-in = Annehmen
azreview-peers-decline = Ablehnen
azreview-peers-same-code = Zeigt { $who } denselben Code?
azreview-peers-same-mine = Ja, mein Rechner
azreview-peers-same-person = Ja, andere Person
azreview-peers-waiting = Wartet auf { $who }
azreview-peers-cancel = Abbrechen
azreview-peers-claims = { $who } möchte diesen Bildschirm steuern.
azreview-peers-allow = Erlauben
azreview-peers-driven = { $who } steuert diesen Bildschirm
azreview-peers-take-back = Steuerung zurücknehmen
azreview-peers-place = { $file }, Seite { $page }
azreview-peers-no-place = keine Datei offen
azreview-peers-go = Dorthin
azreview-peers-follow = Folgen
azreview-peers-unfollow = Nicht mehr folgen
azreview-peers-show = Diese Seite dort zeigen
azreview-peers-drive = Steuern
azreview-peers-you-drive = Sie steuern { $who }
azreview-peers-release = Steuerung beenden
azreview-peers-leave = Verlassen
azreview-peers-joined = { $who } ist beigetreten
azreview-peers-left = { $who } ist gegangen
azreview-peers-lost = Die Verbindung zu { $who } ist abgebrochen
azreview-peers-lead-ended = { $who } steuert den Bildschirm wieder selbst
azreview-peers-no-file = { $file } liegt nicht in diesem Ordner
azreview-peers-declined = { $who } hat abgelehnt
azreview-peers-no-answer = { $who } hat nicht geantwortet
azreview-peers-busy = { $who } ist beschäftigt
azreview-peers-other-project = { $who } reviewt ein anderes Projekt
azreview-peers-version = { $who } hat eine andere Version von AzReview
azreview-peers-tampered = Der Code von { $who } stimmt nicht. Jemand könnte dazwischen sein.
azreview-peers-board-send = Board senden
azreview-peers-board-offer = { $who } sendet das Board „{ $name }“ ({ $size }).
azreview-peers-board-open = Kopie öffnen
azreview-peers-board-of = { $name } ({ $who })
azreview-peers-board-offered = Wartet auf ein Ja zum Board
azreview-peers-board-going = Board wird gesendet, { $percent } %
azreview-peers-board-coming = Board wird empfangen, { $percent } %
azreview-peers-board-taken = { $who } hat das Board
azreview-peers-board-refused = { $who } hat das Board abgelehnt
azreview-peers-board-lost = Das Board von oder für { $who } ist nicht angekommen
azreview-peers-board-not-sent = Das Board konnte nicht gesendet werden

# Die Markierungen einer früheren Version
azreview-earlier-marks = { $count ->
    [one] 1 Markierung
   *[other] { $count } Markierungen
}
azreview-earlier-boards = { $count ->
    [one] 1 Whiteboard
   *[other] { $count } Whiteboards
}
azreview-earlier-read = { $count ->
    [one] die gelesenen Seiten von 1 Datei
   *[other] die gelesenen Seiten von { $count } Dateien
}
azreview-earlier-both = { $one } und { $two }
azreview-earlier-ask = Aus einer früheren Version: { $what }. Sind sie in „{ $folder }“ entstanden?
azreview-earlier-ask-files = Aus einer früheren Version: { $what } ({ $files }). Sind sie in „{ $folder }“ entstanden?
azreview-earlier-yes = Ja
azreview-earlier-no = Nein
azreview-earlier-here = { $count ->
    [one] { $what } aus der früheren Version ist hier.
   *[other] { $what } aus der früheren Version sind hier.
}
azreview-earlier-here-read = Aus der früheren Version sind hier: { $what }.
azreview-earlier-failed = { $count ->
    [one] 1 Datei konnte nicht übernommen werden.
   *[other] { $count } Dateien konnten nicht übernommen werden.
}
