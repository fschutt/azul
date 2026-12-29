# Das Importfenster der Azlin-Apps.
azimport-title = Aus einem anderen Dienst importieren
azimport-choose-file = Datei wählen
azimport-choose-folder = Ordner wählen
azimport-from-extension = Azlin Drain: { $count ->
    [one] { $count } Lauf
   *[other] { $count } Läufe
}
azimport-sources = Liest
azimport-reading = { $name } wird gelesen
azimport-step-reading = Lesen
azimport-step-comparing = Mit Vorhandenem vergleichen
azimport-step-writing = Importieren
azimport-step-undoing = Rückgängig machen
azimport-found-nothing = Nichts für { $app } in { $file }
azimport-new = neu
azimport-there = schon vorhanden
azimport-changed = seit dem letzten Import geändert
azimport-likely = mögliche Duplikate
azimport-copies = Duplikate und Geändertes als Kopien importieren
azimport-import = { $count } importieren
azimport-cancel = Abbrechen
azimport-stop = Stoppen
azimport-back = Zurück
azimport-undo = Import rückgängig machen
azimport-undo-ask = Alles entfernen, was dieser Import hinzugefügt hat? Seitdem Geändertes bleibt.
azimport-undone = { $count ->
    [one] { $count } Element entfernt
   *[other] { $count } Elemente entfernt
}
azimport-kept = { $count ->
    [one] { $count } Element behalten
   *[other] { $count } Elemente behalten
}
azimport-done = { $count ->
    [one] { $count } Element importiert
   *[other] { $count } Elemente importiert
}
azimport-stopped = Gestoppt: { $count } importiert
azimport-busy = Ein anderer Import läuft gerade
azimport-failed = Nicht importiert: { $why }
azimport-save-report = Bericht speichern
azimport-report-file = Importbericht.txt
azimport-report-saved = Bericht gespeichert
azimport-earlier = Frühere Importe
azimport-earlier-row = { $when } · { $services } · { $count }
azimport-interrupted = unterbrochen
azimport-more-lines = { $count } weitere im Bericht
azimport-left-title = Nicht übernommen: { $count }
azimport-different-title = Anders übernommen: { $count }
azimport-for-other-app = Für { $app }

## Was importiert wird
azimport-kind-notes = { $count ->
    [one] { $count } Notiz
   *[other] { $count } Notizen
}
azimport-kind-tasks = { $count ->
    [one] { $count } Aufgabe
   *[other] { $count } Aufgaben
}
azimport-kind-contacts = { $count ->
    [one] { $count } Kontakt
   *[other] { $count } Kontakte
}
azimport-kind-events = { $count ->
    [one] { $count } Termin
   *[other] { $count } Termine
}
azimport-kind-pictures = { $count ->
    [one] { $count } Bild oder Video
   *[other] { $count } Bilder und Videos
}
azimport-kind-files = { $count ->
    [one] { $count } Datei
   *[other] { $count } Dateien
}

## Der Bericht
azimport-report-title = Import vom { $when }
azimport-report-taken = Importiert
azimport-report-there = Schon vorhanden, nicht noch einmal importiert
azimport-report-copies = Als Kopien importiert
azimport-report-left = Nicht übernommen
azimport-report-different = Anders übernommen
azimport-report-others = Für andere Apps
azimport-state-same = schon vorhanden
azimport-state-changed = seit dem letzten Import geändert
azimport-state-likely = mögliches Duplikat

## Wörter in den importierten Daten
azimport-word-archive = Archiv
azimport-word-comments = Kommentare
azimport-word-start = Beginn
azimport-word-created = Erstellt
azimport-word-modified = Geändert

## Warum etwas fehlt oder anders ist
azimport-why-unsafe-name = der Name führt aus dem Archiv heraus
azimport-why-link = eine Verknüpfung, keine Datei
azimport-why-encrypted = mit einem Passwort gesperrt
azimport-why-suspicious = abgelehnt, entpackt weit größer als das Archiv selbst
azimport-why-too-large = größer als { $limit } MB
azimport-why-too-many = mehr als die Grenze von { $limit }
azimport-why-unreadable = nicht lesbar ({ $said })
azimport-why-same-name-twice = enthält zwei Dateien mit einem Namen, nur eine ist lesbar
azimport-why-not-in-export = der Export enthält nur den Namen oder den Link
azimport-why-part-missing = dieser Teil des Exports fehlt
azimport-why-trashed = beim Dienst gelöscht oder abgesagt
azimport-why-empty = ohne Text, Titel oder Datum
azimport-why-system-file = Systemdateien, nichts von Ihnen
azimport-why-no-room = nicht genug Platz auf dem Datenträger
azimport-why-twice-in-export = doppelt im Export, hier einmal
azimport-why-changed-since = nach dem Import geändert, bleibt
azimport-why-in-use = enthält weitere Elemente, bleibt
azimport-why-not-reached = der Import wurde vorher gestoppt
azimport-why-not-written = konnte nicht geschrieben werden ({ $said })
azimport-why-git-settings = eine Einstellung eines Git-Repositorys, Git könnte damit Programme starten
azimport-why-git-head = ein Git-Repository, HEAD heißt hier _HEAD, damit Git kein Programm daraus startet
azimport-why-not-recorded = { $count } Zeichen standen außerhalb des aufgenommenen Bereichs
azimport-why-better-copy = eine andere Kopie im Export hat den Text, diese wird genommen
azimport-why-same-text = ihr Text ist auch der Text einer anderen
azimport-why-still-changing = die Seite änderte den Text noch beim Lesen
azimport-why-no-text = die Seite zeigte keinen Text dafür
azimport-why-not-compared = auf der Seite war nicht zu erkennen, ob der Text dazugehört
azimport-why-not-saved = von der Erweiterung nicht gespeichert ({ $said })
azimport-why-other-format = dieses Format wird nicht gelesen, als { $wanted } exportieren
azimport-why-repeat-as-text = die Wiederholung steht als Text in den Notizen
azimport-why-date-as-text = das Datum steht als Text in den Notizen
azimport-why-repeat-unknown = wiederholt sich beim Dienst, der Export enthält nur die Termine
azimport-why-date-order = Tag und Monat sind vielleicht vertauscht, der Export sagt es nicht
azimport-why-past-midnight = geht über Mitternacht, endet hier um 23:59
azimport-why-zone-unknown = Zeitzone fehlt in der Datei, Uhrzeiten wie geschrieben
azimport-why-first-date-only = nur der erste Termin
azimport-why-too-long = dauert zu lange
azimport-why-text-cut = ein Text war zu lang, das Ende fehlt
azimport-why-guests-left = zu viele Teilnehmer, die letzten fehlen
azimport-why-no-reminder = ohne Erinnerung, sie war zu früh
azimport-why-links-kept = Links zwischen Seiten, nur ihr Text bleibt
azimport-why-trello-comments = Trello exportiert nur die letzten 1.000 Kommentare und Änderungen
azimport-why-todoist-completed = Todoist exportiert erledigte Aufgaben nicht
azimport-why-older-copy = eine ältere Fassung im Export, die neuere wird übernommen
azimport-why-empty-list = eine Liste ohne Einträge
azimport-why-fields-left = nicht behalten: { $fields }
azimport-why-other-reminders = nur eine Erinnerung bleibt
azimport-why-later-import = von einem späteren Import geschrieben, bleibt
azimport-why-unsure = der Import brach hier ab, bleibt
azimport-why-in-notes = als Text in den Notizen: { $fields }
azimport-why-shortened = Titel gekürzt, vollständig im Text
