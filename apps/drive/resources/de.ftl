# AzDrives Texte. Dieselben Schlüssel wie en.ftl (src/l10n_tests.rs).

## Die Registerkarten des Menübands
azdrive-tab-home = Start

## Die Meldungsleiste über dem Inhalt
azdrive-message-dismiss = Schließen
azdrive-list-failed = Dieser Ordner konnte nicht geöffnet werden:
azdrive-transfer-failed = { $count ->
    [one] Ein Element ist fehlgeschlagen
   *[other] { $count } Elemente sind fehlgeschlagen
    }; „{ $name }“:

azdrive-transfer-left = { $count ->
        [one] Der Ordner „{ $name }“ bleibt, weil er nicht leer ist.
       *[other] { $count } Ordner (zum Beispiel „{ $name }“) bleiben, weil sie nicht leer sind.
    }
azdrive-transfer-git-settings = Einstellungen und Hooks des Git-Repositorys bleiben auf dem Laufwerk.
azdrive-transfer-unmarked = { $count ->
        [one] „{ $name }“ öffnet sich ohne Sicherheitsabfrage, weil der Datenträger die Herkunft nicht speichern kann.
       *[other] { $count } Dateien (zum Beispiel „{ $name }“) öffnen sich ohne Sicherheitsabfrage, weil der Datenträger die Herkunft nicht speichern kann.
    }

## Menüband und Datei-Menü
azdrive-file-about = Info zu AzDrive
azdrive-file-azterm = AzTerm
azdrive-file-back-forward = Zurück und Vor
azdrive-file-delete-history = Verlauf löschen
azdrive-file-everything = Alles
azdrive-file-help = Hilfe
azdrive-file-new-window = Neues Fenster öffnen
azdrive-file-recent-places = Zuletzt besuchte Orte
azdrive-file-shortcuts = Tastenkombinationen
azdrive-file-terminal = Terminal
azdrive-file-terminal-here = Terminal hier öffnen
azdrive-group-clipboard = Zwischenablage
azdrive-group-cloud = Cloud
azdrive-group-current-view = Aktuelle Ansicht
azdrive-group-layout = Layout
azdrive-group-location = Speicherort
azdrive-group-network = Netzwerk
azdrive-group-new = Neu
azdrive-group-organize = Organisieren
azdrive-group-panes = Bereiche
azdrive-group-refine = Verfeinern
azdrive-group-saved = Gespeichert
azdrive-group-select = Auswählen
azdrive-group-send = Senden
azdrive-group-show-hide = Ein-/ausblenden
azdrive-group-sync = Synchronisieren
azdrive-group-system = System
azdrive-ribbon-add-columns = Spalten hinzufügen
azdrive-ribbon-add-drive = Laufwerk hinzufügen
azdrive-ribbon-add-folder-drive = Ordner als Laufwerk hinzufügen
azdrive-ribbon-all-subfolders = Alle Unterordner
azdrive-ribbon-close = Schließen
azdrive-ribbon-close-search = Suche schließen
azdrive-ribbon-copy = Kopieren
azdrive-ribbon-copy-link = Link kopieren
azdrive-ribbon-copy-path = Pfad kopieren
azdrive-ribbon-copy-to = Kopieren nach
azdrive-ribbon-current-folder = Aktueller Ordner
azdrive-ribbon-cut = Ausschneiden
azdrive-ribbon-date-modified = Änderungsdatum
azdrive-ribbon-delete = Löschen
azdrive-ribbon-details-pane = Detailbereich
azdrive-ribbon-download = Herunterladen
azdrive-ribbon-easy-access = Einfacher Zugriff
azdrive-ribbon-edit = Bearbeiten
azdrive-ribbon-email = E-Mail
azdrive-ribbon-extensions = Dateinamenerweiterungen
azdrive-ribbon-file-contents = Dateiinhalte
azdrive-ribbon-fit-columns = Größe aller Spalten anpassen
azdrive-ribbon-free-up-space = Speicherplatz freigeben
azdrive-ribbon-group-by = Gruppieren nach
azdrive-ribbon-hidden-items = Ausgeblendete Elemente
azdrive-ribbon-hide-selected = Ausgewählte Elemente ausblenden
azdrive-ribbon-index-cloud = Dateien in der Cloud indizieren
azdrive-ribbon-index-drive = Dieses Laufwerk indizieren
azdrive-ribbon-invert-selection = Auswahl umkehren
azdrive-ribbon-item-checkboxes = Kontrollkästchen
azdrive-ribbon-keep-on-device = Auf diesem Gerät behalten
azdrive-ribbon-kind = Art
azdrive-ribbon-move-to = Verschieben nach
azdrive-ribbon-navigation-pane = Navigationsbereich
azdrive-ribbon-new-folder = Neuer Ordner
azdrive-ribbon-new-item = Neues Element
azdrive-ribbon-open = Öffnen
azdrive-ribbon-open-file-location = Dateispeicherort öffnen
azdrive-ribbon-options = Optionen
azdrive-ribbon-paste = Einfügen
azdrive-ribbon-pause-sync = Synchronisierung anhalten
azdrive-ribbon-preview-pane = Vorschaufenster
azdrive-ribbon-print = Drucken
azdrive-ribbon-properties = Eigenschaften
azdrive-ribbon-refresh = Aktualisieren
azdrive-ribbon-remove-drive = Laufwerk entfernen
azdrive-ribbon-rename = Umbenennen
azdrive-ribbon-resume-sync = Synchronisierung fortsetzen
azdrive-ribbon-save-search = Suche speichern
azdrive-ribbon-saved-searches = Gespeicherte Suchen
azdrive-ribbon-select-all = Alles auswählen
azdrive-ribbon-select-none = Auswahl aufheben
azdrive-ribbon-size = Größe
azdrive-ribbon-skip-ignored = Ignorierte Dateien überspringen
azdrive-ribbon-sort-by = Sortieren nach
azdrive-ribbon-sync-now = Jetzt synchronisieren
azdrive-ribbon-sync-with-folder = Mit Ordner synchronisieren
azdrive-ribbon-unhide-selected = Ausgewählte Elemente einblenden
azdrive-ribbon-upload = Hochladen
azdrive-ribbon-zip = ZIP
azdrive-tab-computer = Computer
azdrive-tab-file = Datei
azdrive-tab-search = Suchen
azdrive-tab-share = Freigeben
azdrive-tab-view = Ansicht
azdrive-undo = Rückgängig
azdrive-refine-chosen = { $name }: { $chosen }

## Commands, menus and their messages

azdrive-why-read-only = Dieses Laufwerk ist schreibgeschützt: Es ist eine Datenbank oder ein Webserver.
azdrive-why-open-folder = Zuerst einen Ordner öffnen.
azdrive-why-open-and-select = Zuerst einen Ordner öffnen und Elemente auswählen.
azdrive-why-select = Zuerst ein oder mehrere Elemente auswählen.
azdrive-why-pin-folder = Einen Ordner öffnen, um ihn an den Schnellzugriff anzuheften.
azdrive-why-unpaid = Dieses Laufwerk ist schreibgeschützt, bis es bezahlt ist: Seine Dateien lassen sich weiter lesen, kopieren und löschen.
azdrive-why-frozen = Azlin Storage hat für dieses Laufwerk vorübergehend den Schreibschutz eingeschaltet; Dateien lassen sich weiter lesen, kopieren und löschen.
azdrive-why-frozen-unknown = Dieses Laufwerk ist vorübergehend schreibgeschützt; Dateien lassen sich weiter lesen und kopieren.
azdrive-why-lockdown = Solange eine Sperrung mit dem Wiederherstellungscode aussteht, lässt sich auf diesem Laufwerk nichts ändern.
azdrive-why-archived = Dieses Laufwerk ist gesperrt: Um es zurückzubekommen, den Besitz nachweisen und bezahlen.
azdrive-why-banned = Dieses Laufwerk ist gesperrt: Seine Dateien lassen sich nur noch lesen und kopieren.
azdrive-why-closing = Dieses Laufwerk wird geschlossen: Seine Dateien lassen sich noch kopieren, bis es gelöscht wird.
azdrive-why-moving = Dieses Laufwerk ist schreibgeschützt, solange es umzieht. Nach dem Umzug lassen sich seine Dateien wieder ändern und löschen.
azdrive-why-nothing-to-paste = Die Zwischenablage ist leer: Zuerst etwas kopieren oder ausschneiden.
azdrive-why-rename-one = Genau ein Element zum Umbenennen auswählen.
azdrive-why-one-folder = Einen Ordner wählen, um ihn in einem neuen Tab zu öffnen.
azdrive-why-open-result = Ein Ergebnis zum Öffnen auswählen.
azdrive-why-open-drive = Ein Laufwerk zum Öffnen auswählen.
azdrive-why-open-pin = Einen angehefteten Ordner zum Öffnen auswählen.
azdrive-why-open-item = Ein Element zum Öffnen auswählen.
azdrive-why-edit-folder = Nur Dateien lassen sich bearbeiten, keine Ordner.
azdrive-why-edit-one = Eine Datei zum Bearbeiten auswählen.
azdrive-why-built-in-drive = Der persönliche Ordner und der Azlin-Datenordner lassen sich nicht entfernen.
azdrive-why-nothing-to-undo = Nichts zum Rückgängigmachen
azdrive-why-restore-trash = Elemente im Papierkorb auswählen, um sie zurückzulegen.
azdrive-why-versions = Versionen gibt es für eine einzelne Datei auf einem verschlüsselten Laufwerk.
azdrive-why-no-trash = Dieses Laufwerk hat keinen Papierkorb.
azdrive-why-no-azterm = AzTerm ist nicht installiert oder wurde noch nie gestartet.
azdrive-why-terminal-cloud = Ein Terminal öffnet sich nur in Ordnern auf diesem Computer; dieser Ordner liegt in der Cloud.
azdrive-why-terminal-local = Zuerst einen Ordner auf diesem Computer öffnen.
azdrive-why-print-cloud = Die Datei vor dem Drucken herunterladen.
azdrive-why-print-folder = Nur Dateien lassen sich drucken, keine Ordner.
azdrive-why-search-contents-cloud = Um auf einem Cloud-Laufwerk in Dateien zu suchen, zuerst „Dieses Laufwerk indizieren“ einschalten.
azdrive-why-index-local = Nur Cloud-Laufwerke brauchen einen Index.
azdrive-why-no-search = Es ist keine Suche geöffnet.
azdrive-why-search-first = Zuerst suchen, dann den Ordner eines Ergebnisses öffnen.
azdrive-why-one-result = Ein Ergebnis auswählen
azdrive-why-save-search = Zuerst suchen, dann die Suche speichern.
azdrive-why-no-saved-searches = Noch keine gespeicherten Suchen
azdrive-why-not-saved = Diese Suche ist nicht gespeichert.
azdrive-why-index-open = Ein Laufwerk öffnen, um es zu indizieren.
azdrive-why-no-cache = Es gibt keinen Cache-Ordner für den Suchindex.
azdrive-why-select-drive = Zuerst ein Laufwerk auswählen.
azdrive-menu-pin = An Schnellzugriff anheften
azdrive-menu-add-local-drive = Ordner als Laufwerk hinzufügen…
azdrive-menu-drive-properties = Laufwerkseigenschaften
azdrive-menu-forget-saved-search = Gespeicherte Suche löschen
azdrive-menu-choose-location = Speicherort auswählen…
azdrive-menu-recycle = In den Papierkorb verschieben
azdrive-menu-delete-permanently = Endgültig löschen
azdrive-menu-confirm-delete = Löschbestätigung anzeigen
azdrive-menu-new-folder = Ordner
azdrive-menu-new-text = Textdokument
azdrive-menu-new-empty = Leere Datei
azdrive-menu-open = Öffnen
azdrive-menu-download = Herunterladen
azdrive-menu-versions = Versionen
azdrive-menu-properties = Eigenschaften
azdrive-menu-ascending = Aufsteigend
azdrive-menu-descending = Absteigend
azdrive-menu-open-file-location = Dateispeicherort öffnen
azdrive-menu-keep-on-device = Immer auf diesem Gerät behalten
azdrive-menu-free-up-space = Speicherplatz freigeben
azdrive-menu-cut = Ausschneiden
azdrive-menu-copy = Kopieren
azdrive-menu-zip = In ZIP-Datei komprimieren
azdrive-menu-copy-path = Pfad kopieren
azdrive-menu-restore = Wiederherstellen
azdrive-menu-open-trash = Papierkorb öffnen
azdrive-menu-delete = Löschen
azdrive-menu-rename = Umbenennen
azdrive-menu-view = Ansicht
azdrive-menu-sort-by = Sortieren nach
azdrive-menu-group-by = Gruppieren nach
azdrive-menu-refresh = Aktualisieren
azdrive-menu-sync-now = Jetzt synchronisieren
azdrive-menu-paste = Einfügen
azdrive-menu-undo = Rückgängig
azdrive-menu-new = Neu
azdrive-pick-move-to = Elemente verschieben nach
azdrive-pick-copy-to = Elemente kopieren nach
azdrive-pick-upload = Dateien hochladen
azdrive-pick-local-drive = Ordner als Laufwerk hinzufügen
azdrive-new-folder-name = Neuer Ordner
azdrive-new-text-document-name = Neues Textdokument.txt
azdrive-new-file-name = Neue Datei
azdrive-history-cleared-all = Die besuchten Orte, die letzten Suchen und der Verlauf von „Zurück“ und „Vor“ sind gelöscht.
azdrive-history-cleared-recent = Die besuchten Orte sind gelöscht. Angeheftete Ordner bleiben.
azdrive-history-cleared-back-forward = Der Verlauf von „Zurück“ und „Vor“ ist gelöscht.
azdrive-search-saved = Die Suche „{ $name }“ steht jetzt unter „Gespeicherte Suchen“.
azdrive-saved-search-drive-gone = Das Laufwerk der gespeicherten Suche „{ $name }“ ist nicht mehr in der Liste.
azdrive-new-window-no-program = Kein neues Fenster: AzDrive findet seine eigene Programmdatei nicht.
azdrive-new-window-opens = „{ $path }“ öffnet sich in einem neuen Fenster.
azdrive-new-window-failed = Das neue Fenster konnte nicht geöffnet werden: { $detail }
azdrive-terminal-opens = Ein Terminal öffnet sich in { $folder }.
azdrive-terminal-failed = Das Terminal konnte nicht geöffnet werden: { $detail }
azdrive-printed = { $count ->
        [one] Eine Datei wurde
       *[other] { $count } Dateien wurden
    } an den Drucker gesendet.
azdrive-print-failed = Drucken fehlgeschlagen: { $detail }
azdrive-hid-items = { $count ->
        [one] Ein Element ist
       *[other] { $count } Elemente sind
    } ausgeblendet (Ansicht > Ausgeblendete Elemente zeigt sie).
azdrive-opening = Öffne „{ $name }“…
azdrive-opening-copy = Öffne eine schreibgeschützte Kopie von „{ $name }“…
azdrive-open-edit-kept = Die Änderungen an der geöffneten Kopie von „{ $name }“ wurden lokal unter { $path } gespeichert.
azdrive-clipboard-cut = { $count ->
        [one] Ein Element ausgeschnitten
       *[other] { $count } Elemente ausgeschnitten
    }. Strg+V fügt in den geöffneten Ordner ein.
azdrive-clipboard-copied = { $count ->
        [one] Ein Element kopiert
       *[other] { $count } Elemente kopiert
    }. Strg+V fügt in den geöffneten Ordner ein.
azdrive-copied-paths = { $count ->
        [one] Der Pfad eines Elements wurde kopiert.
       *[other] Die Pfade von { $count } Elementen wurden kopiert.
    }
azdrive-transfer-label = { $kind ->
        [move] { $count ->
            [one] „{ $name }“ wird
           *[other] { $count } Elemente werden
        } nach { $target } verschoben
        [upload] { $count ->
            [one] „{ $name }“ wird
           *[other] { $count } Elemente werden
        } nach { $target } hochgeladen
        [download] { $count ->
            [one] „{ $name }“ wird
           *[other] { $count } Elemente werden
        } nach { $target } heruntergeladen
       *[copy] { $count ->
            [one] „{ $name }“ wird
           *[other] { $count } Elemente werden
        } nach { $target } kopiert
    }
azdrive-transfer-drive-gone = Das Laufwerk dieser Elemente ist nicht mehr in der Liste.
azdrive-transfer-lost = die Übertragung ging verloren
azdrive-transfer-cannot-start = Die Übertragung konnte nicht starten:
azdrive-transfer-nothing-to-do = Die Elemente liegen bereits im Zielordner.
azdrive-transfer-cancelled = Die Übertragung wurde abgebrochen.
azdrive-transfer-cancelled-after = Abgebrochen nach { $count ->
        [one] einem Element
       *[other] { $count } Elementen
    }.
azdrive-transfer-done-skipped = Fertig: { $count ->
        [one] ein Element
       *[other] { $count } Elemente
    }, { $skipped } übersprungen.
azdrive-transfer-done = Fertig: { $count ->
        [one] ein Element
       *[other] { $count } Elemente
    }.
azdrive-downloaded = { $count ->
        [one] Ein Element wurde
       *[other] { $count } Elemente wurden
    } nach { $folder } heruntergeladen.
azdrive-choose-a-folder = Einen Ordner auf einem Laufwerk wählen.
azdrive-drop-on-folder = Die Elemente auf einem Ordner ablegen.
azdrive-upload-open-folder = Zuerst den Ordner öffnen, in den hochgeladen werden soll.
azdrive-cannot-upload = „{ $name }“ kann nicht hochgeladen werden:
azdrive-moving-to-trash = { $count ->
        [one] Verschiebe ein Element
       *[other] Verschiebe { $count } Elemente
    } in den Papierkorb…
azdrive-deleting = { $count ->
        [one] Lösche ein Element…
       *[other] Lösche { $count } Elemente…
    }
azdrive-name-taken = In diesem Ordner gibt es schon ein Element namens „{ $name }“.
azdrive-properties-select-drive = Ein Laufwerk wählen, um seine Eigenschaften zu sehen.
azdrive-properties-open-pin = Einen angehefteten Ordner öffnen, um seine Eigenschaften zu sehen.
azdrive-link-local = Die Pfade wurden kopiert. Einen Link zum Teilen gibt es nur für Dateien auf einem Cloud-Laufwerk.
azdrive-link-no-keys = Zuerst einen Ordner dieses Laufwerks öffnen, damit AzDrive seine Schlüssel liest.
azdrive-link-failed = Der Freigabe-Link konnte nicht erstellt werden:
azdrive-link-failed-for = Kein Link zu „{ $name }“:
azdrive-link-folder = Für Ordner gibt es keinen Download-Link. Kopiert wurde die s3://-Adresse des Ordners.
azdrive-links-copied = { $count ->
        [one] Ein Link wurde kopiert: Wer ihn hat, kann die Datei 7 Tage lang herunterladen. Er lässt sich nicht widerrufen.
       *[other] { $count } Links wurden kopiert: Wer einen hat, kann seine Datei 7 Tage lang herunterladen. Sie lassen sich nicht widerrufen.
    }
azdrive-email-opened = Eine neue Nachricht mit den Adressen der Elemente ist geöffnet.
azdrive-email-no-app = Auf diesem Computer wurde keine E-Mail-App gefunden.
azdrive-zip-too-big = Die Auswahl ist zu groß für eine ZIP-Datei (höchstens 256 MB).
azdrive-compressing = { $count ->
        [one] Komprimiere ein Element…
       *[other] Komprimiere { $count } Elemente…
    }
azdrive-unpinned = „{ $name }“ wurde aus dem Schnellzugriff entfernt.
azdrive-pinned = „{ $name }“ ist an den Schnellzugriff angeheftet.
azdrive-drive-not-saved = Das Laufwerk konnte nicht gespeichert werden: { $detail }
azdrive-is-a-drive = „{ $name }“ wurde als Laufwerk hinzugefügt.
azdrive-is-a-drive-already = „{ $name }“ ist bereits ein Laufwerk.
azdrive-pick-not-a-drive = Dieser Ordner liegt auf keinem Laufwerk in AzDrive. Zuerst als Laufwerk hinzufügen (Computer > Ordner als Laufwerk hinzufügen) oder einen Ordner auf einem Laufwerk wählen.
azdrive-drives-file-failed = Die Liste der Laufwerke konnte nicht gespeichert werden: { $detail }
azdrive-drive-removed = „{ $name }“ wurde aus AzDrive entfernt. Seine Dateien bleiben, wo sie sind.
azdrive-pick-not-a-folder = „{ $path }“ ist kein Ordner eines Laufwerks.
azdrive-preview-folder = Ordner: Öffnen Sie ihn, um den Inhalt zu sehen
azdrive-queue-waiting = { $count } in der Warteschlange
azdrive-queue-paused = { $count } angehalten
azdrive-queue-progress = { $done } von { $total } ({ $percent } %)
azdrive-undo-rename = Umbenennen von „{ $name }“ rückgängig machen
azdrive-close-waits = { $count ->
    [one] Eine Übertragung oder Synchronisierung läuft noch. AzDrive wird danach geschlossen. Zum Abbrechen noch einmal schließen.
   *[other] { $count } Übertragungen oder Synchronisierungen laufen noch. AzDrive wird danach geschlossen. Zum Abbrechen noch einmal schließen.
 }
azdrive-undo-delete = Löschen von { $count ->
        [one] einem Element
       *[other] { $count } Elementen
    } rückgängig machen
azdrive-undo-move = Verschieben von { $count ->
        [one] einem Element
       *[other] { $count } Elementen
    } rückgängig machen
azdrive-undo-new = Erstellen von „{ $name }“ rückgängig machen
azdrive-preview-binary = Keine Vorschau: eine Binärdatei.
azdrive-preview-not-wav = Keine Vorschau: keine WAV-Datei.
azdrive-preview-wav-broken = Keine Vorschau: Die WAV-Datei ist beschädigt.
azdrive-preview-wav-no-format = Keine Vorschau: In der WAV-Datei fehlt die Angabe des Tonformats.
azdrive-preview-wav-no-channels = Keine Vorschau: In der WAV-Datei fehlen Kanäle oder Abtastrate.
azdrive-preview-wav-compressed = Keine Vorschau: Diese WAV-Datei ist komprimiert.
azdrive-preview-wav-no-samples = Keine Vorschau: Die WAV-Datei enthält keinen Ton.
azdrive-preview-audio-format = Keine Vorschau: AzDrive spielt nur unkomprimierte WAV-Dateien ab.
azdrive-preview-none = Keine Vorschau verfügbar
azdrive-preview-failed = Keine Vorschau:
azdrive-preview-pdf-unreadable = Keine Vorschau: Dieses PDF konnte nicht gelesen werden.
azdrive-preview-pdf-not-drawn = Keine Vorschau: Die erste Seite des PDFs konnte nicht angezeigt werden.
azdrive-preview-wav-too-big = Keine Vorschau: Die WAV-Datei ist zu groß.
azdrive-preview-video-too-big = Keine Vorschau: Das Video ist zu groß. Öffnen Sie es, um es anzusehen.
azdrive-preview-too-big = Keine Vorschau: Die Datei ist zu groß.
azdrive-preview-image-not-prepared = Keine Vorschau: Das Bild konnte nicht angezeigt werden.
azdrive-preview-image-undecodable = Keine Vorschau: Dieses Bild konnte nicht gelesen werden.
azdrive-preview-cloud-only = Nur in der Cloud: Die Datei öffnen, um sie herunterzuladen, oder auf diesem Gerät behalten (Freigeben > Synchronisieren).
azdrive-preview-synced = Die Kopie dieser Datei liegt im synchronisierten Ordner. Die Datei öffnen oder dort die Vorschau ansehen.

## The sync's commands

azdrive-sync-why-open-cloud = Ein Cloud-Laufwerk öffnen, um es mit einem Ordner zu synchronisieren.
azdrive-sync-why-local = Dieses Laufwerk liegt schon auf diesem Computer. Ein Cloud-Laufwerk zum Synchronisieren wählen.
azdrive-sync-why-no-conditional-writes = Mit diesem Speicheranbieter funktioniert die Ordnersynchronisierung nicht: Ohne bedingte Schreibvorgänge würden sich gleichzeitige Änderungen auf zwei Geräten gegenseitig überschreiben.
azdrive-sync-why-synced = Dieses Laufwerk wird schon mit einem Ordner synchronisiert (Optionen > Laufwerke).
azdrive-sync-why-no-cache = Es gibt keinen Cache-Ordner für den Stand der Synchronisierung.
azdrive-sync-why-open-synced = Zuerst einen synchronisierten Ordner oder ein synchronisiertes Laufwerk öffnen (Freigeben > Mit Ordner synchronisieren).
azdrive-sync-why-select = Zuerst Dateien oder Ordner eines synchronisierten Ordners auswählen.
azdrive-sync-why-only-synced = Das geht nur mit Dateien in einem synchronisierten Ordner.
azdrive-sync-menu-pair = Mit lokalem Ordner synchronisieren…
azdrive-sync-menu-open-folder = Synchronisierten Ordner öffnen
azdrive-sync-menu-now = Jetzt synchronisieren
azdrive-sync-menu-resume = Synchronisierung fortsetzen
azdrive-sync-menu-pause = Synchronisierung anhalten
azdrive-sync-menu-stop = Synchronisierung beenden…
azdrive-sync-menu-trash = Papierkorb…

## Dialogs and Options

azdrive-delete-title = Endgültig löschen
azdrive-delete-question = { $count ->
        [one] „{ $name }“
       *[other] Diese { $count } Elemente
    } endgültig aus „{ $drive }“ löschen?
azdrive-delete-cannot-undo = Das kann nicht rückgängig gemacht werden.
azdrive-delete-can-restore = Mit „Wiederherstellen auf den Stand von…“ im Menü des Laufwerks lässt sich das ganze Laufwerk auf jeden der letzten { $days } Tage zurücksetzen. Das ändert alle Dateien darauf, nicht nur diese.
azdrive-delete-folders = Ordner werden mit ihrem gesamten Inhalt gelöscht.
azdrive-delete-warning = { $count ->
        [one] Löscht ein Element
       *[other] Löscht { $count } Elemente
    } aus „{ $drive }“.
azdrive-delete-button = Löschen
azdrive-forget-title = Laufwerk „{ $name }“ entfernen?
azdrive-forget-what = AzDrive meldet diesen Computer vom Laufwerk ab, entfernt die Schlüssel des Laufwerks aus dem Schlüsselbund und löscht lokale Kopien, Indizes und Einstellungen. Die Schlüssel bleiben nur, solange ein Schlüsselwechsel offen ist oder bezahlte Monate nur hier gespeichert sind. Die Azlin-Brücke trennt sich vom Laufwerk, und andere Apps auf diesem Computer, die diese Schlüssel nutzen (etwa AzMail), verlieren den Zugriff.
azdrive-forget-what-keys-stay = AzDrive meldet diesen Computer vom Laufwerk ab und löscht lokale Kopien, Indizes und Einstellungen. Die Schlüssel und die bezahlten Monate bleiben vorerst: Der Wiederherstellungscode wurde nie geprüft, daher sind diese Schlüssel vielleicht der einzige Zugang. Sie werden entfernt, sobald der Code geprüft ist, kein Schlüsselwechsel mehr offen ist und die bezahlten Monate auf dem Laufwerk gespeichert sind. Die Azlin-Brücke trennt sich vom Laufwerk.
azdrive-forget-what-space = AzDrive löscht lokale Kopien, Indizes und Einstellungen des Laufwerks. Dieser Computer bleibt im Konto. Um das Laufwerk wieder anzuzeigen, wählen Sie „Laufwerk hinzufügen“ und dann „Anderer Speicher“.
azdrive-forget-files-stay = Seine Dateien bleiben, wo sie sind.
azdrive-forget-button = Entfernen
azdrive-location-folder = Ordner, beginnend mit dem Laufwerk (Home/docs)
azdrive-location-move-here = Hierher verschieben
azdrive-location-copy-here = Hierher kopieren
azdrive-location-move-title = Ausgewählte Elemente verschieben nach
azdrive-location-copy-title = Ausgewählte Elemente kopieren nach
azdrive-voucher-what = Der Gutschein verlängert den bezahlten Zeitraum von „{ $name }“ um seine Monate oder seinen Wert.
azdrive-voucher-code = Gutscheincode
azdrive-voucher-redeeming = Löse den Gutschein ein…
azdrive-voucher-redeem = Einlösen
azdrive-voucher-title = Gutschein für „{ $name }“ einlösen
azdrive-restore-what = Setzt „{ $name }“ auf diesen Zeitpunkt zurück: Seither geänderte oder gelöschte Dateien kommen zurück, neuere werden entfernt. AzDrive bewahrt die letzten { $days } Tage auf.
azdrive-restore-when = Wann („vor 2 Stunden“ oder eine UTC-Zeit: 2026-10-10 08:00)
azdrive-restore-default-as-of = vor 1 Stunde
azdrive-restore-restoring = Stelle das Laufwerk wieder her…
azdrive-restore-button = Wiederherstellen
azdrive-restore-title = „{ $name }“ wiederherstellen auf den Stand von…
azdrive-conflict-title = Dateien ersetzen oder überspringen
azdrive-button-close = Schließen
azdrive-conflict-transfer = { $count ->
        [one] Ein Element wird
       *[other] { $count } Elemente werden
    } nach „{ $target }“ { $kind ->
        [move] verschoben
        [upload] hochgeladen
        [download] heruntergeladen
       *[copy] kopiert
    }
azdrive-conflict-taken = Im Ziel gibt es bereits eine Datei namens „{ $name }“.
azdrive-conflict-new-one = Neue Datei: { $size }
azdrive-conflict-replace = Datei im Ziel ersetzen
azdrive-conflict-skip = Diese Datei überspringen
azdrive-conflict-keep-both = Beide Dateien behalten
azdrive-conflict-apply-all = { $count ->
        [one] Für den nächsten Konflikt übernehmen
       *[other] Für die nächsten { $count } Konflikte übernehmen
    }
azdrive-props-general = Allgemein
azdrive-props-details = Details
azdrive-props-type = Typ
azdrive-props-location = Ort
azdrive-props-used = Belegter Speicher
azdrive-props-free = Freier Speicher
azdrive-props-capacity = Speicherkapazität
azdrive-props-bucket = Bucket
azdrive-props-endpoint = Endpunkt
azdrive-props-region = Region
azdrive-props-url-style = URL-Stil
azdrive-props-keys = Schlüssel
azdrive-props-passwords = Passwörter und Token
azdrive-props-account = Kontonummer
azdrive-props-drive-id = Laufwerks-ID
azdrive-props-size = Größe
azdrive-props-contains = Inhalt
azdrive-props-modified = Geändert
azdrive-props-attributes = Attribute
azdrive-props-metadata = Metadaten
azdrive-props-size-of-files = Größe der Dateien
azdrive-props-name = Name
azdrive-props-key = Schlüssel (Key)
azdrive-props-path-style = Pfad
azdrive-props-virtual-host = virtueller Host
azdrive-props-in-keyring = im Schlüsselbund des Systems
azdrive-props-counting = Zähle…
azdrive-props-size-bytes = { $size } ({ $bytes } Bytes)
azdrive-props-files-folders = { $files ->
        [one] eine Datei
       *[other] { $files } Dateien
    }, { $folders ->
        [one] ein Ordner
       *[other] { $folders } Ordner
    }
azdrive-props-hidden = Versteckt
azdrive-props-reading = Lese…
azdrive-props-items = { $count ->
        [one] ein Element
       *[other] { $count } Elemente
    }
azdrive-props-title = Eigenschaften von { $name }
azdrive-transfers-none = Keine Übertragungen
azdrive-transfers-items = { $done } von { $total ->
        [one] einem Element
       *[other] { $total } Elementen
    }
azdrive-transfers-bytes = { $done } von { $total }
azdrive-transfers-waiting = wartet
azdrive-transfers-paused = angehalten
azdrive-transfers-done = fertig
azdrive-transfers-failed = fehlgeschlagen:
azdrive-transfers-cancelled = abgebrochen
azdrive-transfers-clear = Abgeschlossene entfernen
azdrive-transfers-title = Übertragungen
azdrive-backstage-options = Optionen
azdrive-backstage-about = Info
azdrive-category-view = Ansicht
azdrive-category-navigation = Navigation
azdrive-category-drives = Laufwerke
azdrive-options-layout = Ordneransicht
azdrive-options-show = Anzeigen
azdrive-options-hidden-items = Ausgeblendete Elemente
azdrive-options-extensions = Dateinamenerweiterungen
azdrive-options-item-checkboxes = Kontrollkästchen für Elemente
azdrive-options-deleting = Löschen
azdrive-options-confirm-delete = Vor dem endgültigen Löschen fragen
azdrive-options-delete-note = Ein lokales Laufwerk verschiebt Gelöschtes in seinen Ordner .azdrive-trash (Rückgängig holt es zurück). Ein Cloud-Laufwerk fragt vorher.
azdrive-options-open-in = AzDrive öffnen in
azdrive-quick-access = Schnellzugriff
azdrive-options-panes = Bereiche
azdrive-options-navigation-pane = Navigationsbereich
azdrive-options-preview-pane = Vorschaufenster
azdrive-options-pane-shows = Zeigt
azdrive-pane-auto = Automatisch
azdrive-pane-always = Immer
azdrive-pane-off = Aus
azdrive-preview-show = Vorschau zeigen
azdrive-preview-close = Vorschau schließen
azdrive-options-s3-at = s3://{ $bucket } bei { $endpoint }
azdrive-options-redeem-voucher = Gutschein einlösen
azdrive-options-restore = Wiederherstellen auf den Stand von…
azdrive-account-key-copy = Kontoschlüssel kopieren
azdrive-account-key-copied = Der Kontoschlüssel ist kopiert. Sie können ihn gefahrlos verschicken: Mit ihm kann niemand Ihr Laufwerk öffnen.
azdrive-account-key-failed = Der Kontoschlüssel konnte nicht gelesen werden: { $why }
azdrive-options-no-drives-file = (keine)
azdrive-options-drives = Laufwerke
azdrive-options-sync = Synchronisierung
azdrive-options-other-programs = Mit anderen Programmen verwenden
azdrive-options-add-drive = Laufwerk hinzufügen
azdrive-options-add-drive-button = Laufwerk hinzufügen…
azdrive-options-keys-note = Liste der Laufwerke: { $file }
azdrive-about-summary = Dateimanager für lokale Ordner, S3-Buckets, Azlin-Cloudspeicher, WebDAV, FTP, Google Drive, Dropbox, OneDrive, GitHub sowie Datenbanken als Tabellen.
azdrive-no-token-server = Der Azlin-Server des Laufwerks ist nicht bekannt.
azdrive-voucher-type-code = Den Code des Gutscheins eingeben.
azdrive-voucher-added = Der Gutschein hat „{ $name }“ um { $days ->
        [one] einen Tag
       *[other] { $days } Tage
    } verlängert.
azdrive-voucher-added-until = Der Gutschein hat „{ $name }“ um { $days ->
        [one] einen Tag
       *[other] { $days } Tage
    } verlängert: Es ist bis { $until } bezahlt.
azdrive-voucher-failed = Der Gutschein konnte nicht eingelöst werden:
azdrive-options-device = Gerät { $device }
azdrive-options-bridge = Azlin-Brücke von { $device }
azdrive-options-bridge-here = Azlin-Brücke dieses Computers
azdrive-options-remove-device = Entfernen
azdrive-device-removed-title = Gerät entfernt
azdrive-device-removed = { $device } wurde aus „{ $name }“ entfernt. Es kann sich nicht mehr anmelden, und die Links, die es für 30 Tage oder ein Jahr erstellt hat, sind beendet. Es hat noch den aktuellen Schlüssel des Laufwerks und bereits geladene Dateien. Ganz ausgesperrt ist es erst mit neuen Schlüsseln: Laufwerksmenü > Ich wurde gehackt: neue Schlüssel.
azdrive-device-remove-failed = Das Gerät konnte nicht entfernt werden:
azdrive-restore-type-time = Den Zeitpunkt eingeben, auf den das Laufwerk zurückgesetzt wird: „vor 2 Stunden“ oder eine UTC-Zeit wie 2026-10-10 08:00.
azdrive-restore-unknown-time = „{ $text }“ ist kein gültiger Zeitpunkt. Möglich sind „vor 2 Stunden“ oder eine UTC-Zeit wie 2026-10-10 08:00.
azdrive-restore-in-future = Dieser Zeitpunkt liegt in der Zukunft.
azdrive-restore-too-old = Das Laufwerk lässt sich höchstens { $days } Tage zurücksetzen.
azdrive-restored-files = „{ $drive }“ wurde auf den Stand von { $at } zurückgesetzt: { $count ->
        [one] Eine Datei wurde
       *[other] { $count } Dateien wurden
    } zurückgeholt oder entfernt. Der Stand vor der Wiederherstellung bleibt im Verlauf des Laufwerks.
azdrive-restored-objects = „{ $drive }“ wurde auf den Stand von { $at } zurückgesetzt: { $count ->
        [one] Ein Objekt wurde
       *[other] { $count } Objekte wurden
    } zurückgeholt oder entfernt.
azdrive-restore-queued = Die Wiederherstellung von „{ $drive }“ auf den Stand von { $at } ist beim Azlin-Server eingereiht ({ $request }) und läuft später.
azdrive-restore-open-first = Zuerst das Laufwerk öffnen.
azdrive-restore-encrypt-first = Dieses Laufwerk ist noch nicht verschlüsselt und hat darum keinen Verlauf zum Wiederherstellen: Zuerst verschlüsseln („Dieses Laufwerk verschlüsseln“).
azdrive-restore-out-of-range = Der Zeitpunkt liegt außerhalb des gültigen Bereichs.
azdrive-restore-node-failed = Der Server hat das Laufwerk nicht wiederhergestellt:
azdrive-restore-failed = Das Laufwerk konnte nicht wiederhergestellt werden:
azdrive-voucher-made-new-drive = Der Azlin-Server hat ein neues Laufwerk erstellt, statt dieses zu verlängern.

## About

azdrive-about-credits = Mitwirkende
azdrive-about-public-domain = Gemeinfrei

## The sync

azdrive-sync-status-paused = Angehalten
azdrive-sync-status-payment-due = Schreibgeschützt (Zahlung fällig)
azdrive-sync-status-newer-format = Hier schreibgeschützt: Die App aktualisieren, um dieses Laufwerk zu synchronisieren
azdrive-sync-status-burst = Hochladen angehalten: { $count ->
        [one] eine Änderung
       *[other] { $count } Änderungen
    } auf einmal
azdrive-sync-status-encrypted = Hochladen angehalten: { $count ->
        [one] eine Datei sieht
       *[other] { $count } Dateien sehen
    } verschlüsselt aus
azdrive-sync-status-mass-delete = Wartet auf Bestätigung: { $count ->
        [one] eine Datei würde
       *[other] { $count } Dateien würden
    } gelöscht
azdrive-sync-status-read-only = Schreibgeschützt
azdrive-sync-status-lockdown = Angehalten: Die Sperrung mit dem Wiederherstellungscode steht aus
azdrive-sync-status-closing = Angehalten: Das Laufwerk wird geschlossen
azdrive-sync-status-moving = Angehalten: Das Laufwerk zieht um; die Synchronisierung geht nach dem Umzug weiter
azdrive-sync-status-syncing = Synchronisiere…
azdrive-sync-status-syncing-files = { $count ->
        [one] Synchronisiere eine Datei
       *[other] Synchronisiere { $count } Dateien
    } ({ $size })
azdrive-sync-status-conflicts = Wartet auf Entscheidung: { $count ->
        [one] ein Konflikt
       *[other] { $count } Konflikte
    }
azdrive-sync-status-failed = Nicht synchronisiert: { $error }
azdrive-sync-status-never = Noch nicht synchronisiert
azdrive-sync-status-up-to-date = Auf dem neuesten Stand
azdrive-sync-status-skipped = { $count ->
        [one] Eine Datei lässt sich nicht synchronisieren
       *[other] { $count } Dateien lassen sich nicht synchronisieren
    }: { $names }
azdrive-sync-status-skipped-names = { $count ->
        [one] Eine Datei hat einen Namen, der sich nicht synchronisieren lässt
       *[other] { $count } Dateien haben Namen, die sich nicht synchronisieren lassen
    }: { $names }
azdrive-sync-status-skipped-too-large = { $count ->
        [one] Eine Datei ist zu groß
       *[other] { $count } Dateien sind zu groß
    } für das Laufwerk: { $names }
azdrive-sync-status-skipped-unreadable = { $count ->
        [one] Eine Datei ist auf diesem Computer nicht lesbar
       *[other] { $count } Dateien sind auf diesem Computer nicht lesbar
    }: { $names }
azdrive-sync-status-skipped-damaged = { $count ->
        [one] Eine Datei ist auf dem Laufwerk beschädigt
       *[other] { $count } Dateien sind auf dem Laufwerk beschädigt
    }: { $names }
azdrive-sync-status-skipped-not-files = { $count ->
        [one] Eine Verknüpfung oder ein Gerät wird nicht synchronisiert
       *[other] { $count } Verknüpfungen oder Geräte werden nicht synchronisiert
    }: { $names }
azdrive-sync-status-skipped-ignored = { $count ->
        [0] Die Ignorierliste schließt alle Dateien aus
        [one] Die Ignorierliste wurde geändert: Eine Datei wird nicht mehr synchronisiert ({ $names })
       *[other] Die Ignorierliste wurde geändert: { $count } Dateien werden nicht mehr synchronisiert ({ $names })
    }
azdrive-sync-status-others = { $count ->
        [one] Eine weitere Datei ist nicht synchronisiert
       *[other] { $count } weitere Dateien sind nicht synchronisiert
    }
azdrive-sync-status-disk-full = Der Datenträger dieses Computers ist voll: { $count ->
        [one] Eine Datei wartet
       *[other] { $count } Dateien warten
    } ({ $names })
azdrive-sync-status-drive-full = { $count ->
        [0] Das Laufwerk ist voll
        [one] Das Laufwerk ist voll: Eine Datei wartet hier ({ $names })
       *[other] Das Laufwerk ist voll: { $count } Dateien warten hier ({ $names })
    }
azdrive-sync-status-read-only-files = Schreibgeschützt: { $count ->
        [one] Eine Datei wartet
       *[other] { $count } Dateien warten
    } hier ({ $names })
azdrive-sync-status-offline = { $count ->
        [0] Offline seit { $since }
        [one] Offline seit { $since }: Eine Datei wartet hier ({ $names })
       *[other] Offline seit { $since }: { $count } Dateien warten hier ({ $names })
    }
azdrive-sync-status-sign-in = { $count ->
        [0] Nicht synchronisiert: Melden Sie sich neu an
        [one] Melden Sie sich neu an: Eine Datei wartet hier ({ $names })
       *[other] Melden Sie sich neu an: { $count } Dateien warten hier ({ $names })
    }
azdrive-sync-status-folder-gone = Nicht synchronisiert: Der Ordner ist nicht auf diesem Computer
azdrive-sync-status-drive-unreadable = Nicht synchronisiert: Die Dateiliste des Laufwerks ist nicht lesbar
azdrive-sync-status-question = { $count ->
        [0] Wartet auf Ihre Antwort
        [one] Wartet auf Ihre Antwort: Eine Datei ({ $names })
       *[other] Wartet auf Ihre Antwort: { $count } Dateien ({ $names })
    }
azdrive-sync-status-unfinished = Die letzte Synchronisierung wurde unterbrochen
azdrive-sync-status-waiting = { $count ->
        [0] Wartet auf die nächste Synchronisierung
        [one] Eine Datei wartet auf die nächste Synchronisierung ({ $names })
       *[other] { $count } Dateien warten auf die nächste Synchronisierung ({ $names })
    }
azdrive-sync-state-cloud-only = Nur in der Cloud: wird beim Öffnen heruntergeladen
azdrive-sync-state-downloading = Wird heruntergeladen
azdrive-sync-state-uploading = Wird hochgeladen
azdrive-sync-state-on-device = Auf diesem Gerät
azdrive-sync-state-on-device-encrypted = Auf diesem Gerät (verschlüsselt): wird beim Öffnen entschlüsselt
azdrive-sync-state-pinned = Bleibt immer auf diesem Gerät
azdrive-sync-state-conflict = Hier und auf dem Laufwerk geändert
azdrive-sync-state-error = Nicht synchronisiert: { $error }
azdrive-sync-in-the-cloud = In der Cloud: wird beim Öffnen heruntergeladen
azdrive-index-overlay-indexed = Im Suchindex
azdrive-index-overlay-not-indexable = Nicht indizierbar: kein Text oder zu groß
azdrive-sync-mass-delete-there = { $count } der { $of } Dateien in diesem Ordner wurden auf einem anderen Gerät gelöscht. Die Dateien hier blieben erhalten, falls das ein Versehen oder Ransomware war.
azdrive-sync-mass-delete-here = { $count } der { $of } Dateien fehlen in diesem Ordner. Wurde ein Datenträger getrennt oder der Ordner geleert? Die Dateien auf dem Laufwerk blieben erhalten.
azdrive-sync-pair-what = Hält den Ordner auf diesem Computer und den Ordner auf dem Laufwerk in beide Richtungen gleich. Neue Dateien unter 25 MB werden automatisch heruntergeladen, größere erst beim Öffnen (Optionen > Laufwerke).
azdrive-sync-pair-folder = Ordner auf diesem Computer
azdrive-sync-pair-prefix = Ordner auf dem Laufwerk (leer: das ganze Laufwerk)
azdrive-sync-pair-ok = Synchronisieren
azdrive-sync-pair-title = „{ $name }“ mit Ordner synchronisieren
azdrive-sync-conflict-what = „{ $name }“ wurde auf diesem Computer und auf dem Laufwerk geändert, seit beide zuletzt gleich waren.
azdrive-sync-another-device = einem anderen Gerät
azdrive-sync-conflict-theirs = Die Version des Laufwerks: { $size }, von { $device }.
azdrive-sync-keep-mine = Version dieses Computers behalten: Sie wird auf das Laufwerk hochgeladen
azdrive-sync-take-theirs = Version des Laufwerks übernehmen: Sie überschreibt die Datei auf diesem Computer
azdrive-sync-keep-both = Beide behalten: Die Version des Laufwerks behält den Namen, die dieses Computers wird zur Kopie
azdrive-sync-decide-later = Später entscheiden
azdrive-sync-conflict-title = Datei an zwei Orten geändert
azdrive-sync-delete-title = Vom Laufwerk löschen
azdrive-sync-delete-what = { $count ->
        [one] „{ $one }“
       *[other] Diese { $count } Elemente
    } aus „{ $drive }“ löschen? Die nächste Synchronisierung löscht sie auf dem Laufwerk, hier und auf den anderen Geräten.
azdrive-sync-burst-changed = { $count ->
        [one] Eine Datei wurde
       *[other] { $count } Dateien wurden
    } in wenigen Minuten geändert oder gelöscht.
azdrive-sync-burst-encrypted = { $count ->
        [one] Eine Datei sieht
       *[other] { $count } Dateien sehen
    } jetzt verschlüsselt aus.
azdrive-sync-burst-stopped = AzDrive lädt keine Änderungen aus „{ $name }“ mehr hoch. Änderungen auf dem Laufwerk werden weiterhin heruntergeladen.
azdrive-sync-burst-changes = Änderungen
azdrive-sync-i-was-hacked-button = Ich wurde gehackt…
azdrive-sync-changes-are-mine = Diese Änderungen sind von mir
azdrive-sync-burst-title = Viele Dateien auf einmal geändert
azdrive-sync-hacked-what = Das Laufwerk sperren (jeder andere Computer, Schlüssel und Link verliert den Zugriff) und seine Dateien auf den Stand vor den Änderungen zurücksetzen.
azdrive-sync-lock-down = Sperren…
azdrive-sync-hacked-not-azlin = AzDrive kann nur Azlin-Laufwerke sperren und wiederherstellen. Für dieses Laufwerk die Konsole seines Speicheranbieters verwenden.
azdrive-sync-hacked-title = Ich wurde gehackt
azdrive-sync-mass-files = Dateien
azdrive-sync-mass-keep = Dateien behalten
azdrive-sync-mass-delete-here-too = Auch hier löschen
azdrive-sync-mass-delete-there-too = Auch auf Laufwerk löschen
azdrive-sync-mass-title = Viele Dateien löschen?
azdrive-sync-stop-title = Synchronisierung von „{ $name }“ beenden?
azdrive-sync-stop-what = Die Dateien bleiben, wo sie sind: auf dem Laufwerk und in { $folder }. Änderungen werden nicht mehr synchronisiert.
azdrive-sync-stop-button = Synchronisierung beenden
azdrive-sync-trash-title = Papierkorb von „{ $name }“
azdrive-sync-trash-what = Dateien, die auf dem Laufwerk gelöscht und aus dem synchronisierten Ordner hierher verschoben wurden. „Wiederherstellen“ legt eine Datei an ihren Platz zurück und lädt sie wieder hoch. Trägt dort inzwischen eine andere Datei ihren Namen, bleiben beide.
azdrive-sync-trash-empty = Der Papierkorb dieses Ordners ist leer.
azdrive-sync-trash-row = { $key } - gelöscht am { $deleted }, aufbewahrt bis { $until }
azdrive-sync-trash-restore = Wiederherstellen
azdrive-sync-trash-restore-all = Alle wiederherstellen
azdrive-sync-trash-restored = { $count ->
        [one] 1 Datei ist wieder an ihrem Platz.
       *[other] { $count } Dateien sind wieder an ihrem Platz.
    }
azdrive-sync-trash-refused = { $count ->
        [one] 1 Datei bleibt im Papierkorb: { $why }
       *[other] { $count } Dateien bleiben im Papierkorb: { $why }
    }
azdrive-sync-trash-repository = git hält den Ordner für ein Repository, und dessen Einstellungen können Programme starten
azdrive-sync-trash-other-folder = dieser Datenträger hat für den Namen ihres Ordners schon einen anderen Ordner
azdrive-sync-trash-more = …und { $count } weitere
azdrive-sync-auto-everything = Alles
azdrive-sync-auto-new-under = Neue Dateien unter { $mb } MB
azdrive-sync-auto-pinned = Nur angeheftete Ordner
azdrive-sync-auto-nothing = Nur manuell
azdrive-sync-auto-download = Automatisch herunterladen
azdrive-sync-under-mb = Neue Dateien unter (MB)
azdrive-sync-keep-gb = Lokale Kopien, höchstens (GB; leer: keine Grenze)
azdrive-sync-keep-gb-note = Zuerst wird der Platz der am längsten nicht verwendeten Dateien freigegeben. Angeheftete Dateien bleiben.
azdrive-sync-file-servers = Dateiserver Ihres Teams (zum Beispiel: files, nas)
azdrive-sync-file-servers-info = Verknüpfungen anderer Mitglieder zu einem anderen Computer bleiben auf dem Laufwerk.
azdrive-sync-local-copies = Lokale Kopien
azdrive-sync-copies-decrypted = Entschlüsselt (schnell zu öffnen und zu durchsuchen)
azdrive-sync-copies-encrypted = Verschlüsselt, beim Öffnen entschlüsselt
azdrive-sync-resume = Fortsetzen
azdrive-sync-pause = Anhalten
azdrive-sync-problems = { $count ->
        [one] Eine Datei wurde nicht synchronisiert:
       *[other] { $count } Dateien wurden nicht synchronisiert:
    }
azdrive-sync-problems-more = und { $count } weitere
azdrive-legacy-copies-kept = { $files ->
        [one] Ein älteres AzDrive hat eine unverschlüsselte Kopie einer Datei auf diesem Computer hinterlassen: { $folders }. Sie kann Änderungen enthalten, die nie synchronisiert wurden. Den Ordner löschen, wenn die Kopie nicht mehr gebraucht wird.
       *[other] Ein älteres AzDrive hat { $files } unverschlüsselte Kopien von Dateien auf diesem Computer hinterlassen: { $folders }. Sie können Änderungen enthalten, die nie synchronisiert wurden. Die Ordner löschen, wenn die Kopien nicht mehr gebraucht werden.
    }
azdrive-sync-send-kept = Erneut senden
azdrive-sync-kept-unreadable = Die behaltenen Dateien konnten nicht erneut hochgeladen werden: Der Stand der Synchronisierung ist nicht lesbar ({ $why }). Die nächste Synchronisierung versucht es erneut.
azdrive-sync-sent-again = { $count ->
        [one] Die nächste Synchronisierung lädt die behaltene Datei wieder hoch.
       *[other] Die nächste Synchronisierung lädt die { $count } behaltenen Dateien wieder hoch.
    }
azdrive-sync-problem = { $code ->
        [symlink-skipped] Ein Link (Links werden nicht synchronisiert)
        [special-file] Keine normale Datei
        [bad-name] Ein Name, der nicht synchronisiert werden kann
        [bad-remote-name] Der Name auf dem Laufwerk ist auf keinem System gültig
        [invalid-here] Dieser Computer lässt den Namen nicht zu (bleibt auf dem Laufwerk)
        [portability] Manche anderen Systeme lassen den Namen nicht zu
        [display-risk] Ein irreführender Name
        [name-collision] Dieser Datenträger hält zwei Namen für denselben
        [type-conflict] Hier eine Datei, auf dem Laufwerk ein Ordner (oder umgekehrt)
        [through-link] Innerhalb eines Links: Aus Sicherheitsgründen übersprungen
        [link-refused] Ein Link oder eine Verknüpfung an einen anderen Ort (bleibt auf dem Laufwerk)
        [repository-settings] Einstellungen und Hooks dieses Repositorys bleiben auf dem Laufwerk. Sie können Programme starten.
        [repository-held] Dieses Git-Repository ist hier nicht vollständig
        [mount-point] Ein anderer Datenträger im Ordner
        [hardlink] Ein harter Link auf eine Datei außerhalb des Ordners
        [unreadable] Nicht lesbar
        [changed-during-sync] Während der Synchronisierung geändert (beim nächsten Mal)
        [settling] Gerade geändert (wird synchronisiert, sobald sich nichts mehr ändert)
        [save-in-progress] Eine App speichert sie gerade
        [locked] Von einer anderen App gesperrt
        [too-large] Zu groß
        [disk-reserve] Nicht genug freier Platz auf diesem Computer
        [disk-full] Der Datenträger dieses Computers ist voll
        [quota-exceeded] Das Laufwerk ist voll
        [transient] Fehler auf dem Laufwerk (wird erneut versucht)
        [rate-limited] Zu viele Anfragen an das Laufwerk (wird später erneut versucht)
        [remote-offline] Das Laufwerk ist nicht erreichbar
        [sign-in-needed] Erneut anmelden (Änderungen bleiben erhalten)
        [update-needed] AzDrive aktualisieren, um dieses Laufwerk zu synchronisieren
        [remote-entry-unreadable] Der Eintrag auf dem Laufwerk ist nicht lesbar (hier bleibt alles, wie es ist)
        [remote-index-unreadable] Index des Laufwerks nicht lesbar (lokal unverändert)
        [remote-rollback] Laufwerk lieferte einen älteren Stand (lokal unverändert)
        [server-restored] Das Laufwerk wurde aus seiner Sicherung wiederhergestellt
        [hash-mismatch] Die Datei auf dem Laufwerk ist beschädigt (die alte Version bleibt)
        [decompression-bomb] Eine komprimierte Datei, größer als angegeben
        [mass-delete-held] Viele Löschungen warten auf Bestätigung
        [loop-frozen] Wiederholte Änderungen angehalten: wartet auf Entscheidung
        [deleted-elsewhere-kept] Auf einem anderen Gerät gelöscht, während dieses offline war: behalten
        [root-missing] Der Ordner fehlt (Datenträger nicht verbunden?)
        [root-replaced] Das ist nicht der Ordner, der für die Synchronisierung eingerichtet wurde
        [state-reset] Synchronisierung neu eingerichtet (keine Dateien gelöscht)
        [ignore-change] Nach einer Änderung der Ignorierliste nicht mehr synchronisiert
        [renamed-to-invalid] Umbenannt in einen Namen, den ein anderes System nicht zulässt
        [busy] Andere Geräte änderten das Laufwerk ständig (wird erneut versucht)
        [io-error] Lesen oder Schreiben fehlgeschlagen
        [conflict-held] Ein Konflikt wartet auf Entscheidung
        [uploads-paused] Hochladen angehalten, bis Sie antworten
        [held-back] Wartet auf ein ungetaktetes Netzwerk
        [server-moved] Das Laufwerk hat eine neue Adresse (lokal unverändert)
        [read-only] Das Laufwerk nimmt gerade keine neuen Dateien an (hier behalten)
        [xattrs-not-synced] Attribute und Tags werden nicht synchronisiert (der Inhalt schon)
        [watch-limited] Einige Ordner werden nicht überwacht: Änderungen dort werden eine Minute später gefunden
        [unchecked] Dieser Computer konnte eine Prüfung nicht ausführen
       *[other] Nicht synchronisiert
    }
azdrive-sync-none = Noch kein Laufwerk wird mit einem Ordner synchronisiert. Einrichten im Menü eines Cloud-Laufwerks oder unter Freigeben > Mit Ordner synchronisieren.
azdrive-sync-freed = Speicherplatz von { $count ->
        [one] einer Datei
       *[other] { $count } Dateien
    } auf diesem Computer freigegeben. Auf dem Laufwerk bleibt alles.
azdrive-sync-freed-kept = „{ $name }“ bleibt: { $why }.
azdrive-sync-pinned = { $count ->
        [one] Ein Element bleibt
       *[other] { $count } Elemente bleiben
    } dauerhaft auf diesem Computer.
azdrive-sync-unpinned = { $count ->
        [one] Ein Element bleibt
       *[other] { $count } Elemente bleiben
    } nicht mehr dauerhaft auf diesem Computer.
azdrive-sync-deleted = { $count ->
        [one] Eine Datei ist
       *[other] { $count } Dateien sind
    } gelöscht; die nächste Synchronisierung löscht sie auf dem Laufwerk.
azdrive-sync-fetched = { $count ->
        [one] Eine Datei heruntergeladen.
       *[other] { $count } Dateien heruntergeladen.
    }
azdrive-sync-pair-type-folder = Den Ordner auf diesem Computer eingeben.
azdrive-sync-pair-whole-path = Den vollständigen Pfad des Ordners eingeben.
azdrive-sync-pair-synced = Dieses Laufwerk wird schon mit einem Ordner synchronisiert.
azdrive-sync-pair-taken = { $folder } wird schon mit einem anderen Laufwerk synchronisiert; einen Ordner außerhalb davon wählen.
azdrive-sync-pair-home = Der persönliche Ordner selbst lässt sich nicht synchronisieren: Eine Datei eines anderen Mitglieds könnte bei Ihrer nächsten Anmeldung ein Programm starten. Einen Ordner darin wählen.
azdrive-sync-pair-starts = Dieser Computer startet Programme aus { $place }. Einen anderen Ordner wählen.
azdrive-sync-pair-not-shown = Der Ordner muss im persönlichen Ordner oder in einem als Laufwerk hinzugefügten Ordner liegen, damit AzDrive ihn anzeigen kann.
azdrive-sync-stopped = Das Laufwerk wird nicht mehr synchronisiert; seine Dateien bleiben, wo sie sind.
azdrive-sync-downloading-first = { $count ->
        [one] Lade zuerst eine Datei vom Laufwerk herunter…
       *[other] Lade zuerst { $count } Dateien vom Laufwerk herunter…
    }
azdrive-sync-folder-not-shown = Der synchronisierte Ordner liegt in keinem Laufwerk, das dieses Fenster zeigt.
azdrive-sync-open-failed = „{ $name }“ konnte nicht geöffnet werden:
azdrive-sync-pairing-whole = { $folder } mit dem ganzen Laufwerk
azdrive-sync-pairing-folder = { $folder } mit seinem Ordner { $prefix }

## Keyboard shortcuts

azdrive-shortcut-group-open = Öffnen und wechseln
azdrive-shortcut-open-selected = Ausgewähltes Element öffnen
azdrive-shortcut-properties = Eigenschaften
azdrive-shortcut-up = Eine Ebene nach oben
azdrive-shortcut-back = Zurück
azdrive-shortcut-forward = Vor
azdrive-shortcut-refresh = Aktualisieren
azdrive-shortcut-search = Diesen Ordner durchsuchen
azdrive-shortcut-group-organize = Organisieren
azdrive-shortcut-rename = Direkt umbenennen
azdrive-shortcut-delete = Löschen (auf lokalen Laufwerken: in den Papierkorb)
azdrive-shortcut-delete-for-good = Endgültig löschen
azdrive-shortcut-copy = Kopieren
azdrive-shortcut-cut = Ausschneiden
azdrive-shortcut-paste = Einfügen
azdrive-shortcut-undo = Rückgängig
azdrive-shortcut-new-folder = Neuer Ordner
azdrive-shortcut-group-select = Auswählen
azdrive-shortcut-select-all = Alles auswählen
azdrive-shortcut-toggle-focused = Fokussiertes Element auswählen oder abwählen
azdrive-shortcut-extend = Auswahl erweitern
azdrive-shortcut-select-none = Auswahl aufheben
azdrive-shortcut-context-menu = Kontextmenü
azdrive-shortcut-group-view = Ansicht
azdrive-shortcut-large-icons = Große Symbole
azdrive-shortcut-list = Liste
azdrive-shortcut-details = Details
azdrive-shortcut-preview-pane = Vorschaufenster
azdrive-shortcut-details-pane = Detailbereich
azdrive-shortcut-group-tabs = Tabs
azdrive-shortcut-new-tab = Neuer Tab mit diesem Ordner
azdrive-shortcut-close-tab = Tab schließen
azdrive-shortcut-next-tab = Nächster Tab
azdrive-shortcut-previous-tab = Vorheriger Tab
azdrive-shortcut-jump-tab = Tab 1 bis 9 (Strg+1 bis Strg+9)
azdrive-shortcut-tab-overview = Alle offenen Tabs

## Search, status line, preview and details panes

azdrive-refine-date-any = Beliebiges Datum
azdrive-refine-date-today = Heute
azdrive-refine-date-yesterday = Gestern
azdrive-refine-date-this-week = Diese Woche
azdrive-refine-date-last-week = Letzte Woche
azdrive-refine-date-this-month = Dieser Monat
azdrive-refine-date-last-month = Letzter Monat
azdrive-refine-date-this-year = Dieses Jahr
azdrive-refine-date-last-year = Letztes Jahr
azdrive-refine-kind-any = Beliebige Art
azdrive-refine-kind-document = Dokument
azdrive-refine-kind-picture = Bild
azdrive-refine-kind-music = Musik
azdrive-refine-kind-video = Video
azdrive-refine-kind-archive = Archiv
azdrive-refine-kind-code = Code
azdrive-refine-kind-mail = E-Mail
azdrive-refine-size-any = Beliebige Größe
azdrive-refine-size-empty = Leer (0 KB)
azdrive-refine-size-tiny = Sehr klein (0–16 KB)
azdrive-refine-size-small = Klein (16 KB–1 MB)
azdrive-refine-size-medium = Mittel (1–128 MB)
azdrive-refine-size-large = Groß (128 MB–1 GB)
azdrive-refine-size-huge = Sehr groß (1–4 GB)
azdrive-refine-size-gigantic = Riesig (> 4 GB)
azdrive-refine-part-date = Änderungsdatum:
azdrive-refine-part-kind = Art:
azdrive-refine-part-size = Größe:
azdrive-find-scope = Suchen in
azdrive-find-status-contents = Durchsuche Dateiinhalte… { $n } gefunden
azdrive-find-status-drive-names = Durchsuche Dateinamen auf dem Laufwerk… { $n } gefunden
azdrive-find-status-cached = Durchsuche die gespeicherte Dateiliste, dann die Cloud… { $n } gefunden
azdrive-find-status-cloud = Durchsuche Namen in der Cloud (langsamer)… { $n } gefunden
azdrive-find-status-searching = Suche… { $n } gefunden
azdrive-find-status-stopped = Die Suche wurde abgebrochen: { $error }
azdrive-find-none = Keine Elemente entsprechen der Suche.
azdrive-find-status-found = { $count ->
        [one] { $n } Element gefunden
       *[other] { $n } Elemente gefunden
    }
azdrive-find-status-found-first = { $count ->
        [one] { $n } Element gefunden, vielleicht gibt es mehr
       *[other] { $n } Elemente gefunden, vielleicht gibt es mehr
    }
azdrive-find-note-index-contents = Dateinamen und Dateiinhalte werden in den Indizes auf diesem Computer gesucht.
azdrive-find-note-index = Dateinamen werden im Index auf diesem Computer gesucht. Um auch in Dateien zu suchen, „Dieses Laufwerk indizieren“ einschalten (Registerkarte „Suchen“).
azdrive-find-note-cloud-contents = Dateinamen werden in der Cloud gesucht, das dauert länger als auf diesem Computer. Dateiinhalte kommen aus dem Suchindex.
azdrive-find-note-cloud = Gesucht wird nur in Dateinamen, nicht in Dateiinhalten. In der Cloud dauert das länger als auf diesem Computer.
azdrive-find-empty-searching = Suche…
azdrive-find-empty-cloud = Durchsucht wurden nur die Namen in diesem Ordner und seinen Unterordnern. Auf einem Cloud-Laufwerk werden Dateiinhalte nicht durchsucht.
azdrive-find-empty-contents = Durchsucht wurden Dateinamen und Dateiinhalte in diesem Ordner und seinen Unterordnern.
azdrive-find-empty-names = Durchsucht wurden nur die Namen in diesem Ordner und seinen Unterordnern. „Dateiinhalte“ (Registerkarte „Suchen“) sucht auch in den Dateien.
azdrive-index-status-looking = Indizierung: Dateien werden aufgelistet…
azdrive-index-status-reading = Indizierung: { $read } von { $total } { $count ->
        [one] Datei
       *[other] Dateien
    } gelesen…
azdrive-index-status-failed = Der Index konnte nicht aktualisiert werden: { $error }
azdrive-index-status-indexed = Indiziert: { $n } { $count ->
        [one] Datei
       *[other] Dateien
    }
azdrive-index-status-never = Noch nicht indiziert
azdrive-sync-lookup-online-only = Nur online verfügbar
azdrive-sync-lookup-on-device = Auf diesem Gerät verfügbar
azdrive-sync-lookup-syncing = Synchronisierung läuft
azdrive-sync-lookup-problem = Synchronisierungsproblem
azdrive-find-column-name = Name
azdrive-find-column-folder = Ordner
azdrive-find-column-match = Treffer
azdrive-find-column-modified = Änderungsdatum
azdrive-find-column-size = Größe
azdrive-find-column-status = Status
azdrive-status-items = { $count ->
        [one] { $n } Element
       *[other] { $n } Elemente
    }
azdrive-status-items-so-far = { $count ->
        [one] bisher { $n } Element
       *[other] bisher { $n } Elemente
    }
azdrive-no-drive-for = Es gibt kein Laufwerk für „{ $path }“.
azdrive-status-selected = { $n } ausgewählt
azdrive-status-drives = { $count ->
        [one] ein Laufwerk
       *[other] { $count } Laufwerke
    }
azdrive-status-drive-selected = „{ $name }“ ausgewählt, { $drives }
azdrive-status-pins = { $count ->
        [one] ein angehefteter Ordner
       *[other] { $count } angeheftete Ordner
    }
azdrive-status-loading = Lade…
azdrive-server-silent = Speicherserver { $server } ({ $address }) antwortet nicht
azdrive-server-no-proof = Speicherserver { $server } ({ $address }) weist sich nicht aus
azdrive-server-back = Speicherserver { $server } ({ $address }) antwortet wieder
azdrive-servers-silent = { $count ->
        [one] ein Speicherserver antwortet nicht
       *[other] { $count } Speicherserver antworten nicht
    }
azdrive-servers-none = Kein Speicherserver antwortet diesem Computer
azdrive-servers-no-proof = Kein Speicherserver weist sich aus. Vielleicht fehlt ein Update von AzDrive
azdrive-servers-again = Der Speicher antwortet wieder
azdrive-status-selected-of = { $n } von { $shown } ausgewählt
azdrive-status-available = { $size } verfügbar
azdrive-status-clipboard = { $count } in der Zwischenablage
azdrive-status-transfers-failed = { $count ->
        [one] eine Übertragung fehlgeschlagen
       *[other] { $count } Übertragungen fehlgeschlagen
    }
azdrive-audio-no-output = keine Audioausgabe
azdrive-audio-cannot-play = Der Ton kann nicht abgespielt werden: { $why }
azdrive-preview-select = Eine Datei für die Vorschau auswählen.
azdrive-preview-loading = Vorschau von „{ $name }“ wird geladen …
azdrive-preview-mono = mono
azdrive-preview-stereo = stereo
azdrive-preview-channels = { $count } Kanäle
azdrive-preview-stop = Stopp
azdrive-preview-play = Abspielen
azdrive-preview-video-note = { $name } (H.264, ohne Ton)
azdrive-details-recovery-health = Wiederherstellung
azdrive-details-used = Belegter Speicher
azdrive-details-free = Freier Speicher
azdrive-details-total = Gesamtgröße
azdrive-details-path = Pfad
azdrive-details-file-folder = Dateiordner
azdrive-details-items = Elemente
azdrive-details-selected = { $count ->
        [one] ein Element ausgewählt
       *[other] { $count } Elemente ausgewählt
    }
azdrive-details-files = Dateien
azdrive-details-folders = Ordner

## Places, columns, kinds, layouts and groups

azdrive-column-name = Name
azdrive-column-modified = Änderungsdatum
azdrive-column-type = Typ
azdrive-column-size = Größe
azdrive-column-path = Ordnerpfad
azdrive-column-tag = ETag
azdrive-kind-folder = Dateiordner
azdrive-kind-file = Datei
azdrive-kind-other = { $ext }-Datei
azdrive-kind-text = Textdokument
azdrive-kind-markdown = Markdown-Datei
azdrive-kind-pdf = PDF-Dokument
azdrive-kind-jpeg = JPEG-Bild
azdrive-kind-png = PNG-Bild
azdrive-kind-gif = GIF-Bild
azdrive-kind-bmp = BMP-Bild
azdrive-kind-webp = WEBP-Bild
azdrive-kind-svg = SVG-Dokument
azdrive-kind-video = Video
azdrive-kind-audio = Audio
azdrive-kind-zip = ZIP-komprimierter Ordner
azdrive-kind-html = HTML-Dokument
azdrive-kind-json = JSON-Datei
azdrive-kind-csv = CSV-Datei
azdrive-kind-email = E-Mail-Nachricht
azdrive-kind-icalendar = iCalendar-Datei
azdrive-kind-word = Word-Dokument
azdrive-kind-excel = Excel-Arbeitsblatt
azdrive-kind-powerpoint = PowerPoint-Präsentation
azdrive-layout-extra-large-icons = Extra große Symbole
azdrive-layout-large-icons = Große Symbole
azdrive-layout-medium-icons = Mittelgroße Symbole
azdrive-layout-small-icons = Kleine Symbole
azdrive-layout-list = Liste
azdrive-layout-details = Details
azdrive-layout-tiles = Kacheln
azdrive-layout-content = Inhalt
azdrive-group-by-none = (Keine)
azdrive-group-by-name = Name
azdrive-group-by-type = Typ
azdrive-group-by-size = Größe
azdrive-group-by-modified = Änderungsdatum
azdrive-group-other = Andere
azdrive-group-folders = Ordner
azdrive-group-size-unspecified = Nicht angegeben
azdrive-group-date-unknown = Unbekanntes Datum
azdrive-group-date-today = Heute
azdrive-group-date-yesterday = Gestern
azdrive-group-date-earlier-this-week = Früher in dieser Woche
azdrive-group-date-last-week = Letzte Woche
azdrive-group-date-earlier-this-month = Früher in diesem Monat
azdrive-group-date-last-month = Letzter Monat
azdrive-group-date-earlier-this-year = Früher in diesem Jahr
azdrive-group-date-long-ago = Vor langer Zeit
azdrive-tile-at-root = { $kind }, { $count ->
        [one] ein Element
       *[other] { $count } Elemente
    } auf oberster Ebene
azdrive-this-pc-devices = Geräte und Laufwerke
azdrive-this-pc-network = Netzwerkadressen
azdrive-this-pc-no-cloud = Noch kein Cloud-Laufwerk
azdrive-this-pc-no-cloud-detail = Azlin-Speicher kaufen oder vorhandenen Speicher verbinden.
azdrive-this-pc-add-drive = Laufwerk hinzufügen
azdrive-quick-access-none = Noch keine Ordner angeheftet.
azdrive-quick-access-none-detail = Einen Ordner öffnen und Mehr anzeigen (...) > An Schnellzugriff anheften wählen.
azdrive-quick-access-pinned = Angeheftete Ordner
azdrive-quick-access-recent = Zuletzt verwendete Orte
azdrive-rename-field = Neuer Name
azdrive-content-items = { $count ->
        [one] ein Element
       *[other] { $count } Elemente
    }
azdrive-content-size = Größe: { $size }
azdrive-content-modified = Änderungsdatum: { $date }
# The Date modified column of the list: a day of this year, its short date and its time (7. Dez. 09:55).
azdrive-modified-day-time = { $date } { $time }
azdrive-folder-unreadable = Dieser Ordner konnte nicht gelesen werden.
azdrive-folder-unreadable-detail = Der Grund steht oben.
azdrive-folder-empty = Dieser Ordner ist leer.
azdrive-folder-empty-detail = Dateien hier ablegen oder „Hochladen“ oder „Neuer Ordner“ auf der Registerkarte „Start“ wählen.
azdrive-folder-filter-none-detail = Durchsucht wurden nur die Namen in diesem Ordner.

## The navigation pane

azdrive-side-favorites = Favoriten
azdrive-side-locations = Orte
azdrive-side-cloud = Cloud
azdrive-standard-desktop = Schreibtisch
azdrive-standard-documents = Dokumente
azdrive-standard-downloads = Downloads
azdrive-standard-pictures = Bilder
azdrive-standard-music = Musik
azdrive-standard-videos = Videos
azdrive-standard-movies = Filme
azdrive-side-add-drive = Laufwerk hinzufügen…
azdrive-side-unpin = Aus Favoriten entfernen
azdrive-side-encrypt = Dieses Laufwerk verschlüsseln…
azdrive-side-unlock = Mit Wiederherstellungscode entsperren…
azdrive-side-rotate = Ich wurde gehackt: neue Schlüssel…
azdrive-side-lockdown = Mit Wiederherstellungscode sperren…
azdrive-side-contacts-recover = Mit Vertrauenskontakten wiederherstellen…
azdrive-side-remove-drive = „{ $name }“ entfernen…
azdrive-side-unpinned = „{ $name }“ wurde aus den Favoriten entfernt
azdrive-side-drop-folders = Ordner auf den Favoriten ablegen, um sie anzuheften.
azdrive-side-pinned = { $count ->
        [one] Ein Ordner wurde
       *[other] { $count } Ordner wurden
    } an die Favoriten angeheftet.
azdrive-side-state-busy = Synchronisierung läuft
azdrive-side-state-locked = Gesperrt
azdrive-side-state-connected = Verbunden
azdrive-side-state-not-opened = Noch nicht geöffnet
azdrive-side-activity-progress = { $done } von { $total ->
        [one] einer Datei
       *[other] { $total } Dateien
    } ({ $percent } %)
azdrive-side-sources = Quellen

## Keyring, results of the file operations

azdrive-keyring-reading = Lese die Schlüssel von „{ $name }“ aus dem Schlüsselbund…
azdrive-keyring-not-found = Der Schlüsselbund hat keinen Eintrag dafür.
azdrive-keyring-denied = Der Schlüsselbund hat den Zugriff verweigert
azdrive-keyring-unavailable = Auf diesem System ist kein Schlüsselbund verfügbar.
azdrive-keyring-failed = Der Schlüsselbund hat einen Fehler gemeldet.
azdrive-keyring-unreadable = Die Schlüssel von „{ $name }“ können nicht gelesen werden: { $detail }.
azdrive-keyring-cannot-open = „{ $name }“ kann nicht geöffnet werden:
azdrive-keyring-token-gone = Das Zugangstoken dieses Laufwerks fehlt. Öffnen Sie auf einem Gerät mit dem Laufwerk Optionen > Laufwerke > Ein anderes Gerät > Hinzufügen…, und geben Sie den Beitrittscode hier unter Laufwerk hinzufügen > Code eingeben ein. Oder entfernen Sie das Laufwerk und fügen Sie es erneut hinzu.
azdrive-keys-gone = Die Schlüssel dieses Laufwerks sind nicht auf diesem Computer
azdrive-keys-gone-detail = Erstellen Sie auf einem Gerät mit dem Laufwerk einen Beitrittscode: Optionen > Laufwerke > Ein anderes Gerät
azdrive-keys-gone-enter = Beitrittscode eingeben
azdrive-keys-gone-code = Beitrittscode
azdrive-keys-gone-join = Beitreten
azdrive-keys-gone-form = Schlüssel eingeben
azdrive-keyring-enter-keys = Seine Schlüssel erneut eingeben.
azdrive-keyring-not-forgotten = Ein Schlüssel des entfernten Laufwerks konnte nicht aus dem Schlüsselbund entfernt werden:
azdrive-keyring-forget-by-hand = Er kann dort bleiben: Kein Programm verwendet ihn mehr.
azdrive-forget-keys-kept = Die Schlüssel von „{ $name }“ und die dafür bezahlten Monate bleiben auf diesem Computer, weil sie der einzige Zugang zum Laufwerk sein könnten. Sie werden entfernt, sobald der Wiederherstellungscode geprüft und dem Azlin-Server bekannt ist, kein Schlüsselwechsel mehr offen ist und die bezahlten Monate auf dem Laufwerk gespeichert sind. Dafür das Laufwerk erneut hinzufügen, Offenes abschließen, den Code prüfen und das Laufwerk dann noch einmal entfernen. Wurde ein Schlüsselwechsel nie abgeschlossen, beendet ihn nur ein neuer: „Ich wurde gehackt: neue Schlüssel“ im Menü des Laufwerks.
azdrive-forget-bridge-busy = Die Brücke arbeitet noch. Entfernen Sie das Laufwerk, wenn sie fertig ist.
azdrive-forget-busy-title = Laufwerk wird entfernt
azdrive-forget-busy = Entferne „{ $name }“ von diesem Computer: Schlüssel, Kopien, Indizes und Einstellungen.
azdrive-forget-failed = „{ $name }“ wurde nur teilweise entfernt: { $why }. Noch einmal entfernen, um auch den Rest zu löschen.
azdrive-forget-bridge-mail = { $n ->
    [one] „{ $name }“ wurde nicht entfernt: Die Azlin-Brücke hat eine nicht gesendete E-Mail. Schalten Sie die Brücke zuerst aus.
   *[other] „{ $name }“ wurde nicht entfernt: Die Azlin-Brücke hat { $n } nicht gesendete E-Mails. Schalten Sie die Brücke zuerst aus.
}
azdrive-forget-bridge-on = „{ $name }“ wurde nicht entfernt: Die Azlin-Brücke hat sich nicht beendet. { $why }
azdrive-forget-grant-kept = Ein anderes Laufwerk ist ebenfalls bei { $provider } angemeldet und nutzt vielleicht dieselbe Anmeldung, deshalb blieb sie bestehen. Um sie zu beenden, die App in Ihrem { $provider }-Konto aus den Apps mit Zugriff entfernen.
azdrive-forget-grant-in-account = AzDrive kann die Anmeldung bei { $provider } nicht beenden. Um sie zu beenden, die App in Ihrem Konto aus den Apps mit Zugriff entfernen: { $page }
azdrive-forget-grant-not-ended = Die Anmeldung bei { $provider } konnte nicht beendet werden ({ $why }). Sie bleibt gültig, bis Sie die App in Ihrem { $provider }-Konto aus den Apps mit Zugriff entfernen.
azdrive-side-sign-in-again = Erneut anmelden…
azdrive-keyring-saved = „{ $name }“ ist gespeichert; seine Schlüssel liegen im Schlüsselbund des Systems.
azdrive-keyring-not-saved = Die Schlüssel von „{ $name }“ konnten nicht gespeichert werden:
azdrive-keyring-kept-until-close = Sie bleiben erhalten, bis AzDrive geschlossen wird.
azdrive-keyring-bridge-unreadable = Das Passwort der Brücke konnte nicht gelesen werden:
azdrive-keyring-bridge-new = „Neues Passwort“ drücken
azdrive-unlock = Entsperren
azdrive-unlock-drives = Laufwerke entsperren
azdrive-unlock-bar-one = „{ $name }“ ist gesperrt. Beim Entsperren werden seine Schlüssel aus dem Schlüsselbund dieses Computers gelesen.
azdrive-unlock-bar-many = { $count } Laufwerke sind gesperrt. Beim Entsperren werden ihre Schlüssel aus dem Schlüsselbund dieses Computers gelesen.
azdrive-unlock-locked = Dieses Laufwerk ist gesperrt
azdrive-unlock-locked-detail = „Entsperren“ liest seine Schlüssel aus dem Schlüsselbund dieses Computers. Das System fragt dabei eventuell nach Ihrem Passwort oder Touch ID.

# Das Konto eines Laufwerks auf Azlin-Servern (accounts.rs), und was sein Laufwerk zu sagen hat (space_state.rs).
azdrive-account-closed = Dieses Laufwerk ist nicht geöffnet
azdrive-account-again = Erneut versuchen
azdrive-account-offline = Der Speicher antwortet nicht.
azdrive-account-not-paid = Bei diesem Speicher geht ein neues Konto nur nach einer Zahlung oder mit einer Einladung.
azdrive-account-invite-unknown = Der Speicher kennt diese Einladung nicht. Kopieren Sie die ganze Zeile noch einmal, oder bitten Sie um eine neue.
azdrive-account-invite-used = Mit dieser Einladung hat schon jemand ein Konto eröffnet. Wenn Sie das nicht waren, sagen Sie es der Person, die sie gesendet hat.
azdrive-account-invite-over = Diese Einladung gilt nicht mehr. Bitten Sie um eine neue.
azdrive-account-no-space = Dieser Computer weiß noch nicht, wo die Dateien des Kontos liegen. Öffnen Sie das Konto auf einem anderen Ihrer Computer, oder versuchen Sie es später noch einmal.
azdrive-account-in-use = Ein anderes Programm hat dieses Konto geöffnet. Schließen Sie es zuerst.
azdrive-account-later = Das Konto konnte nicht geöffnet werden: { $why }.
azdrive-account-waits = Dieser Computer wurde hinzugefügt und muss noch warten, bis er zählt.
azdrive-account-waits-until = Dieser Computer wurde hinzugefügt. Er zählt ab { $why }.
azdrive-account-signed-out = Dieser Computer ist vom Konto abgemeldet. Fügen Sie ihn auf einem anderen Ihrer Computer wieder hinzu.
azdrive-account-gone = Dieses Konto ist nicht auf diesem Computer.
azdrive-account-no-folder = Dieser Lauf von AzDrive speichert keine Konten.
azdrive-account-not-open = Das Konto konnte nicht geöffnet werden: { $why }.
azdrive-account-alarm = Der Speicher meldet etwas, das nicht stimmen kann: { $why }. AzDrive macht nicht weiter. Fragen Sie den Betreiber des Speichers.
azdrive-space-refused = Der Speicher zeigt einen Stand dieses Laufwerks, dem AzDrive nicht glaubt: { $why }. Auf diesem Computer wurde nichts geändert. Fragen Sie den Betreiber des Speichers.
azdrive-space-behind = Der Speicher zeigt Änderung { $shown } dieses Laufwerks als die neueste, es gibt aber eine Änderung { $named }. Auf diesem Computer wurde nichts geändert. Fragen Sie den Betreiber des Speichers.
azdrive-space-note-lost = Dieser Computer hat seine Notiz über den letzten Stand dieses Laufwerks verloren. Prüfen Sie auf einem anderen Computer, ob die neuesten Dateien da sind. Beginnen Sie dann neu: Ihre Dateien hier werden mit dem Laufwerk verglichen, und keine wird gelöscht.
azdrive-space-begin-anew = Neu beginnen
azdrive-space-update = Aktualisieren Sie AzDrive. Eine neuere Version hat in dieses Laufwerk geschrieben.
azdrive-space-may-not-write = Sie können dieses Laufwerk nur noch lesen. Was dieser Computer noch nicht gesendet hatte, bleibt hier.
azdrive-space-seen = OK
azdrive-keys-hers = Dieser Computer hat Ihren Schlüssel nicht, und kein anderer Ihrer Computer kann ihn weitergeben. Er steht auf Ihrem Papier.
azdrive-keys-failed = Die Schlüssel dieses Kontos konnten nicht erneuert werden: { $why }. Wer entfernt wurde, kann bis dahin noch den Schlüssel für neue Dateien haben. AzDrive versucht es erneut.
azdrive-keys-no-answer = Der Speicher antwortet nicht, daher sind die Schlüssel dieses Kontos noch nicht erneuert. Wer entfernt wurde, kann bis dahin noch den Schlüssel für neue Dateien haben. AzDrive versucht es erneut.
azdrive-keys-no-time = Der Speicher kennt die Uhrzeit gerade nicht. Die Schlüssel dieses Kontos werden später erneuert.
azdrive-keys-manager = Wer aus diesem Laufwerk entfernt wurde, hat noch den Schlüssel für neue Dateien. Der nächste Schlüssel kommt, sobald ein Computer von jemandem läuft, der das Laufwerk verwaltet.
azdrive-space-set-back = Der Speicher wurde auf eine Kopie zurückgesetzt. Eine gelöschte Datei kann wieder da sein, und eine geänderte Datei kann doppelt da sein.
azdrive-space-not-allowed = Die letzte Änderung dieses Laufwerks wurde zurückgenommen: Wer sie gemacht hat, durfte nicht mehr schreiben. Eine gelöschte Datei kann wieder da sein, und eine geänderte Datei kann doppelt da sein.
azdrive-space-not-shown = Die letzte Änderung dieses Laufwerks wurde zurückgenommen: Wer sie gemacht hat, durfte nicht mehr schreiben. Eine Änderung von jemand anderem kann fehlen. Fragen Sie die anderen, ob ihre Dateien da sind.
azdrive-space-other-history = Der Speicher hatte diesem Computer etwas anderes gezeigt als den anderen. Jetzt stimmt es wieder. Eine gelöschte Datei kann wieder da sein, und eine geänderte Datei kann doppelt da sein.

# Laufwerk hinzufügen > Anderer Speicher (ui_storage_pick.rs, ui_storage_page.rs), und die Computer eines Kontos (account_devices.rs).
azdrive-storage-title = Anderer Speicher
azdrive-storage-address = Adresse des Speichers
azdrive-storage-connect = Verbinden
azdrive-storage-yes = Diesen Speicher verwenden
azdrive-storage-connected = Verbunden
azdrive-storage-no-address = Eine Speicheradresse beginnt mit azlin:// und Zahlen.
azdrive-storage-not-whole = Die Adresse ist nicht vollständig. Kopieren Sie sie noch einmal.
azdrive-storage-other-link = Dieser Link gehört nicht zu einem Speicher.
azdrive-storage-silent = Der Speicher antwortet nicht.
azdrive-storage-again = Der Speicher antwortet nicht. Versuchen Sie es noch einmal.
azdrive-storage-in-use = Ein anderes Programm hat diesen Speicher geöffnet.
azdrive-storage-update = Aktualisieren Sie AzDrive, um diesen Speicher zu verwenden.
azdrive-storage-another = Unter dieser Adresse antwortet ein anderer Speicher. Fragen Sie den Anbieter nach einer neuen Adresse.
azdrive-storage-poses = Der Speicher nennt sich { $name }, ist aber ein anderer.
azdrive-storage-new-account = Neues Konto
azdrive-storage-have-account = Ich habe ein Konto
azdrive-storage-begun = Sie haben hier schon ein neues Konto begonnen. „Neues Konto“ macht damit weiter.
azdrive-storage-in-already = Dieser Computer hat hier schon ein Konto.
azdrive-storage-again-drives = Meine Laufwerke anzeigen
azdrive-storage-name = Ihr Name
azdrive-storage-name-empty = Geben Sie Ihren Namen ein.
azdrive-storage-name-long = Dieser Name ist zu lang.
azdrive-storage-name-hidden = Dieser Name enthält ein Zeichen, das sich nicht anzeigen lässt.
azdrive-storage-paper-why = Drucken oder speichern Sie zuerst diese Seite. Sie bringt Ihr Konto zurück, wenn kein Computer mit dem Konto mehr da ist. Wer sie hat, kann das Konto übernehmen.
azdrive-storage-paper-first = Zuerst die Seite drucken oder speichern
azdrive-storage-paper-title = Der Weg zurück zu Ihrem Konto
azdrive-storage-paper-what = Bewahren Sie diese Seite an einem sicheren Ort auf. Sie bringt Ihr Konto zurück, wenn kein Computer mit dem Konto mehr da ist. Wer sie hat, kann das Konto übernehmen.
azdrive-storage-paper-label = Code
azdrive-storage-paper-qr = Scannen Sie dieses Quadrat, oder tippen Sie die Zeilen darüber ab.
azdrive-storage-open-account = Konto eröffnen
azdrive-storage-join-how = Öffnen Sie auf einem Computer mit Ihrem Konto das Menü des Laufwerks, dann „Computer des Kontos…“ und „Computer hinzufügen“. Geben Sie dort diesen Code ein. Beide Bildschirme müssen dieselben sechs Wörter zeigen.
azdrive-storage-copy-code = Code kopieren
azdrive-storage-line = Zeile vom anderen Computer
azdrive-storage-continue = Weiter
azdrive-storage-no-line = Das ist nicht die Zeile vom anderen Computer. Kopieren Sie sie noch einmal.
azdrive-storage-other-line = Diese Zeile ist für einen anderen Speicher.
azdrive-storage-code-anew = Der Code war zu alt. Das ist ein neuer.
azdrive-storage-not-let-in = Der andere Computer hat diesen noch nicht hinzugefügt.
azdrive-camera-use = Kamera verwenden
azdrive-camera-stop = Kamera ausschalten
azdrive-camera-point = Richten Sie die Kamera auf den Code auf dem anderen Computer.
azdrive-camera-squares = { $have } von { $of }
azdrive-camera-newer = Der andere Computer hat eine neuere Version von AzDrive. Aktualisieren Sie AzDrive auf diesem Computer.
# Ein Link, den jemand gesendet hat (link_window.rs)
azdrive-openlink-title = Link öffnen
azdrive-openlink-where = Die Dateien liegen im Speicher { $storage }.
azdrive-openlink-open = Öffnen
azdrive-openlink-wait = Einen Moment …
azdrive-openlink-not-whole = Dieser Link ist unvollständig. Bitten Sie um den ganzen Link.
azdrive-openlink-no-storage = Dieser Link nennt seinen Speicher nicht. Bitten Sie um einen neuen.
azdrive-openlink-in-browser = Dieser Link öffnet sich im Browser.
azdrive-openlink-browser = Im Browser öffnen
azdrive-openlink-no-browser = Der Browser hat sich nicht geöffnet.
azdrive-openlink-named = Wer Ihnen diesen Link gesendet hat, sieht, dass Sie ihn öffnen.
azdrive-openlink-password = Passwort
azdrive-openlink-left = { $count ->
    [one] Das Passwort ist falsch. Sie haben noch einen Versuch.
   *[other] Das Passwort ist falsch. Sie haben noch { $count } Versuche.
}
azdrive-openlink-show = Anzeigen
azdrive-openlink-save = Speichern
azdrive-openlink-save-all = Alle speichern
azdrive-openlink-more = { $count ->
    [one] und 1 weitere Datei
   *[other] und { $count } weitere Dateien
}
azdrive-openlink-wants-files = Jemand bittet Sie um Dateien.
azdrive-openlink-empty = Hier sind keine Dateien.
azdrive-openlink-look-only = Diese Dateien lassen sich nicht speichern.
azdrive-openlink-unseen = Diese Datei lässt sich hier nicht anzeigen.
azdrive-openlink-mark = Link { $id } · { $day }
azdrive-openlink-send = Dateien senden
azdrive-openlink-sent = { $count ->
    [one] 1 Datei gesendet
   *[other] { $count } Dateien gesendet
}
azdrive-openlink-not-sent = { $name } wurde nicht gesendet.
azdrive-openlink-broken = Dieser Link kann keine Dateien annehmen. Bitten Sie um einen neuen.
azdrive-openlink-takes-none = Dieser Link nimmt keine Dateien an.
azdrive-openlink-full = Dieser Link hat alle Dateien, die er annimmt.
azdrive-openlink-other-sender = Dieser Link nimmt nur Dateien von jemand anderem an.
azdrive-openlink-once-more = Senden Sie sie noch einmal.
azdrive-openlink-too-long = Die Datei oder ihr Name ist zu lang.
azdrive-openlink-cancelled = Abgebrochen
azdrive-openlink-err-other = Das hat nicht funktioniert: { $why }
azdrive-openlink-ask-message = Ihre Nachricht
azdrive-openlink-ask = Senden
azdrive-openlink-ask-file = Bitte um Zugang.txt
azdrive-openlink-asked = Gesendet. Versuchen Sie es noch einmal, wenn Sie eine Antwort haben.
azdrive-openlink-again = Noch einmal
azdrive-openlink-with-account = Mit meinem Konto öffnen
azdrive-openlink-stop-gone = Dieser Link funktioniert nicht. Vielleicht ist er abgelaufen.
azdrive-openlink-stop-ended = Dieser Link ist beendet.
azdrive-openlink-stop-used = Dieser Link galt für einen Download und ist schon benutzt.
azdrive-openlink-stop-blocked = Dieser Link ist gesperrt.
azdrive-openlink-stop-paused = Dieser Link ist pausiert. Versuchen Sie es später noch einmal.
azdrive-openlink-stop-early = Dieser Link lässt sich ab { $when } öffnen.
azdrive-openlink-stop-expired = Dieser Link ist abgelaufen.
azdrive-openlink-stop-used-up = Dieser Link wurde so oft heruntergeladen, wie er darf.
azdrive-openlink-stop-devices = Dieser Link wurde auf zu vielen Geräten geöffnet.
azdrive-openlink-stop-today = Dieser Link hat seine Grenze für heute erreicht. Versuchen Sie es morgen noch einmal.
azdrive-openlink-stop-sign-in = Dieser Link ist für Personen mit einem Konto. Öffnen Sie ihn mit Ihrem.
azdrive-openlink-stop-no-account = Dieser Link ist für Personen mit einem Konto bei diesem Speicher. Fügen Sie den Speicher zuerst unter „Laufwerk hinzufügen“ hinzu.
azdrive-openlink-stop-others = Dieser Link ist für andere Personen.
azdrive-openlink-stop-ask-first = Wer diesen Link gesendet hat, entscheidet, wer ihn öffnet. Schreiben Sie, wer Sie sind.
azdrive-openlink-stop-newer = Dieser Link braucht ein neueres AzDrive. Aktualisieren Sie es.
azdrive-openlink-stop-tries = Zu viele falsche Passwörter. Versuchen Sie es ab { $when } noch einmal.
azdrive-openlink-stop-tries-of-all = Für diesen Link wurden zu viele falsche Passwörter eingegeben. Bis { $when } kann ihn niemand öffnen.
azdrive-openlink-stop-memory = Dieser Computer hat zu wenig freien Speicher für das Passwort. Schließen Sie andere Programme und versuchen Sie es noch einmal.
azdrive-openlink-stop-offline = Der Speicher antwortet nicht. Versuchen Sie es noch einmal.
azdrive-openlink-stop-busy = Der Speicher ist ausgelastet. Versuchen Sie es gleich noch einmal.
azdrive-openlink-stop-odd = Der Speicher hat eine unverständliche Antwort gegeben. Versuchen Sie es noch einmal.
azdrive-weblink-err-few = Zu wenige Server haben den Link gespeichert. Versuchen Sie es noch einmal.

azdrive-devices-menu = Computer des Kontos…
azdrive-devices-title = Computer des Kontos
azdrive-devices-loading = Wird geladen…
azdrive-devices-this = Dieser Computer
azdrive-devices-this-named = { $name } (dieser Computer)
azdrive-devices-since = Computer, hinzugefügt { $when }
azdrive-devices-waits = Computer, zählt ab { $when }
azdrive-devices-seen = { $number }, zuletzt gesehen { $when }
azdrive-devices-twice = Sein Schlüssel wurde am { $when } auf zwei Computern benutzt. Wenn Sie das nicht waren, entfernen Sie ihn.
azdrive-devices-twice-this = Sein Schlüssel wurde am { $when } auf zwei Computern benutzt. Wenn Sie das nicht waren, entfernen Sie diesen Computer an einem anderen.
azdrive-devices-add = Computer hinzufügen
azdrive-devices-remove = Entfernen
azdrive-devices-remove-others = Alle anderen entfernen
azdrive-devices-ask-remove = „{ $name }“ entfernen? Er kann die Laufwerke dieses Kontos dann nicht mehr öffnen. Dateien, die schon auf ihm sind, bleiben dort.
azdrive-devices-ask-others = Alle anderen Computer entfernen? Keiner von ihnen kann die Laufwerke dieses Kontos dann noch öffnen. Dateien, die schon auf ihnen sind, bleiben dort.
azdrive-devices-code = Code des neuen Computers
azdrive-devices-code-how = Öffnen Sie auf dem neuen Computer „Laufwerk hinzufügen“, dann „Anderer Speicher“, und wählen Sie „Ich habe ein Konto“. Kopieren Sie seinen Code in dieses Feld.
azdrive-devices-needs-passkey = Dafür wird Ihr Passkey gebraucht, und er wurde nicht abgefragt.
azdrive-devices-no-code = Das ist nicht der Code eines Computers. Kopieren Sie ihn noch einmal.
azdrive-devices-compare = Weiter
azdrive-devices-words-how = Zeigt der neue Computer dieselben sechs Wörter?
azdrive-devices-name = Name des neuen Computers
azdrive-devices-same = Die Wörter sind gleich
azdrive-devices-not-same = Sie sind verschieden
azdrive-devices-line-how = Der neue Computer ist hinzugefügt. Geben Sie diese Zeile in das Feld auf seinem Bildschirm ein.
azdrive-devices-copy-line = Zeile kopieren
azdrive-devices-done = Fertig
azdrive-locked = „{ $name }“ ist gesperrt. AzDrive hat seine Schlüssel aus dem Arbeitsspeicher entfernt.
azdrive-side-unlock-keys = Entsperren
azdrive-side-lock-keys = Sperren
azdrive-presence-forget = ein Laufwerk und seine Schlüssel entfernen
azdrive-presence-rotate = neue Schlüssel für ein Laufwerk erstellen
azdrive-presence-add-device = ein weiteres Gerät ein Laufwerk öffnen lassen
azdrive-presence-add-code = einen weiteren Wiederherstellungscode für ein Laufwerk erstellen
azdrive-presence-remove-code = einen Wiederherstellungscode eines Laufwerks entfernen
azdrive-presence-cancelled = Abgebrochen. Es wurde nichts geändert.
azdrive-presence-failed = Bestätigung fehlgeschlagen. Es wurde nichts geändert.
azdrive-presence-unavailable = Es wurde nichts geändert: Dieser Computer hat weder einen Fingerabdruckleser noch ein Sperrpasswort, und das Laufwerk wurde nicht gefunden.
azdrive-presence-name-title = Bestätigen: { $name }
azdrive-presence-name-what = Sie wollen { $action }. Da dieser Computer keinen Fingerabdruckleser und kein Sperrpasswort hat, tippen Sie zum Fortfahren den Namen des Laufwerks ein.
azdrive-presence-name-label = Name des Laufwerks eingeben: { $name }
azdrive-presence-name-wrong = Falscher Laufwerksname. Es wurde nichts geändert.
azdrive-presence-name-confirm = Bestätigen
azdrive-list-folder-failed = Der Ordner konnte nicht geöffnet werden:
azdrive-deleted-for-good = { $count ->
        [one] Ein Element wurde endgültig gelöscht.
       *[other] { $count } Elemente wurden endgültig gelöscht.
    }
azdrive-deleted-with-history = { $count ->
        [one] Ein Element wurde gelöscht.
       *[other] { $count } Elemente wurden gelöscht.
    } Mit „Wiederherstellen auf den Stand von…“ im Menü des Laufwerks { $count ->
        [one] lässt es
       *[other] lassen sie
    } sich { $days } Tage lang zurückholen.
azdrive-trashed = { $count ->
        [one] Ein Element wurde
       *[other] { $count } Elemente wurden
    } in den Papierkorb verschoben. „Rückgängig“ holt { $count ->
        [one] es
       *[other] sie
    } zurück.
azdrive-delete-failed = Löschen fehlgeschlagen:
azdrive-rename-failed = „{ $name }“ konnte nicht umbenannt werden:
azdrive-create-failed = „{ $name }“ konnte nicht erstellt werden:
azdrive-undone = Rückgängig gemacht
azdrive-restoring-from-trash = { $count ->
        [one] Lege ein Element zurück
       *[other] Lege { $count } Elemente zurück
    }…
azdrive-restored-from-trash = { $count ->
        [one] Ein Element liegt wieder an seinem Platz.
       *[other] { $count } Elemente liegen wieder an ihrem Platz.
    }
azdrive-restore-trash-failed = Wiederherstellen aus dem Papierkorb fehlgeschlagen:
azdrive-undo-failed = Rückgängigmachen fehlgeschlagen:
azdrive-zipped = In „{ $name }“ komprimiert ({ $size }).
azdrive-zip-failed = Komprimieren fehlgeschlagen:
azdrive-settings-not-saved = Die Einstellungen konnten nicht gespeichert werden:
azdrive-index-not-removed = Der Index konnte nicht entfernt werden: { $detail }
azdrive-drives-file-unreadable = Die Liste der Laufwerke konnte nicht gelesen werden: { $detail }
azdrive-name-empty = Ein Name darf nicht leer sein.
azdrive-name-reserved = „{ $name }“ ist reserviert
azdrive-name-forbidden-chars = Ein Name darf keines dieser Zeichen enthalten: \ / : * ? " < > |
azdrive-name-control-chars = Ein Name darf keine Steuerzeichen enthalten.
azdrive-name-unusable = Dieser Computer kann diesen Namen nicht verwenden: { $why }
azdrive-copy-word = Kopie

## Periods and lockdowns

azdrive-new-device = Zu „{ $drive }“ wurde ein neues Gerät hinzugefügt ({ $member }). Wenn Sie das nicht waren, sperren Sie das Laufwerk in AzDrive: „Ich wurde gehackt“ im Menü des Laufwerks.
azdrive-recovery-used = Der Wiederherstellungscode von „{ $drive }“ wurde benutzt, um es zu sperren. In { $hours ->
        [0] weniger als einer Stunde
        [one] einer Stunde
       *[other] { $hours } Stunden
    } ({ $at }) übernimmt das Gerät, das den Code benutzt hat, das Laufwerk, und jedes andere Gerät verliert den Zugriff. Wenn Sie das nicht waren, brechen Sie die Sperrung jetzt in AzDrive ab.
azdrive-lockdown-pending = Eine Sperrung mit dem Wiederherstellungscode steht bis { $until } aus. Danach verliert jedes andere Gerät den Zugriff auf dieses Laufwerk. Wenn Sie das nicht waren, brechen Sie sie jetzt mit Ihrem Wiederherstellungscode ab.
azdrive-lockdown-cancel = Sperrung abbrechen
azdrive-period-not-bought = Der Kauf des nächsten Monats für „{ $drive }“ ist { $tries } Mal hintereinander fehlgeschlagen: { $why }. AzDrive versucht es jede Stunde erneut.
azdrive-lockdown-cancelled = Die Sperrung mit dem Wiederherstellungscode wurde abgebrochen. Wenn Sie sie nicht gestartet haben, hat jemand Ihren Wiederherstellungscode: Erstellen Sie einen neuen (Laufwerksmenü > Ich wurde gehackt: neue Schlüssel).

## Use with other programs

azdrive-bridge-copy = Kopieren
azdrive-bridge-not-set-up = Die Azlin-Brücke zeigt ein Azlin-Laufwerk im Finder, im Explorer und in den Dateimanagern.
azdrive-bridge-drive = Laufwerk
azdrive-bridge-address = Ihre E-Mail-Adresse (der Benutzername in den anderen Programmen)
azdrive-bridge-set-up = Einrichten
azdrive-bridge-setting-up = Wird eingerichtet…
azdrive-bridge-needs-drive = Öffnen Sie zuerst ein verschlüsseltes Azlin-Laufwerk.
azdrive-bridge-needs-address = Geben Sie Ihre E-Mail-Adresse ein.
azdrive-bridge-device = Azlin-Brücke
azdrive-bridge-start = Starten
azdrive-bridge-computer = Das richten Sie in AzDrive auf einem Computer ein.
azdrive-bridge-what-more = Andere Programme auf diesem Computer erhalten über sie Ihre E-Mails und Kalender.
azdrive-bridge-change = Ändern
azdrive-bridge-off = Ausschalten
azdrive-bridge-remove = Entfernen
azdrive-bridge-ask-remove = Brücke entfernen? Ihre anderen Programme erreichen die Dateien, E-Mails und Kalender dieses Laufwerks dann nicht mehr.
azdrive-bridge-leave-again = Erneut versuchen
azdrive-bridge-still-in = Die Brücke ist von „{ $name }“ getrennt, ihr Zugriff ist aber noch nicht beendet.
azdrive-bridge-still-in-reason = Grund: { $why }
azdrive-bridge-drives-not-read = Die Laufwerksliste der Brücke lässt sich nicht lesen: { $why }
azdrive-bridge-device-left = Die Brücke steht noch in der Geräteliste des Laufwerks. Entfernen Sie sie dort. { $why }
azdrive-bridge-new-password = Neues Passwort
azdrive-bridge-working = Einen Moment…
azdrive-bridge-failed = Die Brücke konnte nicht geändert werden:
azdrive-bridge-no-sending = Um aus anderen Programmen E-Mails zu senden, richten Sie diese Adresse zuerst in AzMail ein. Drücken Sie danach hier „Ändern“ und „Einrichten“.
azdrive-bridge-running = Die Azlin-Brücke läuft auf diesem Computer: Mit diesen Einstellungen und dem Passwort der Brücke verbinden (Finder: Gehe zu > Mit Server verbinden; Explorer: Netzlaufwerk verbinden).
azdrive-bridge-not-running = Die Azlin-Brücke ist eingerichtet, läuft aber nicht.
azdrive-bridge-start-failed = Die Brücke ist nicht gestartet: { $why }
azdrive-bridge-port-taken = Ein anderes Programm benutzt Port { $port } dieses Computers. Die Brücke kann nicht starten und bekommt beim nächsten Start ein neues Passwort.
azdrive-bridge-renewed = Die Brücke hat ein neues Passwort. Tragen Sie es in Ihren anderen Programmen ein.
azdrive-bridge-readable = Ihre anderen Programme können den Zugang der Brücke zum Laufwerk lesen, weil der Schlüsselbund des Systems nicht geantwortet hat. Entsperren Sie den Schlüsselbund, und starten Sie die Brücke neu.
azdrive-bridge-new-port = Ein anderes Programm benutzt Port { $before }. Die Brücke hat jetzt Port { $port }: Ändern Sie ihn zuerst in Ihren anderen Programmen.
azdrive-bridge-mail-waits = { $n ->
    [one] Eine E-Mail ist noch nicht gesendet.
   *[other] { $n } E-Mails sind noch nicht gesendet.
}
azdrive-bridge-not-sent = { $n ->
    [one] Eine E-Mail konnte nicht gesendet werden. { $why }
   *[other] { $n } E-Mails konnten nicht gesendet werden. { $why }
}
azdrive-bridge-still-sending = Die Brücke sendet noch. Schalten Sie sie in einigen Minuten aus.
azdrive-bridge-mail-later = { $n ->
    [one] Eine E-Mail wartet hier. Sie wird gesendet, wenn Sie die Brücke starten.
   *[other] { $n } E-Mails warten hier. Sie werden gesendet, wenn Sie die Brücke starten.
}
azdrive-bridge-mail-not-counted = Ob noch E-Mails zu senden sind, ließ sich nicht feststellen: { $why }
azdrive-bridge-send-first = Zuerst senden
azdrive-bridge-off-keep = Ausschalten, später senden
azdrive-bridge-files = Dateien (Finder, Explorer)
azdrive-bridge-mail = E-Mail (Apple Mail, Thunderbird, Outlook)
azdrive-bridge-calendars = Kalender und Kontakte
azdrive-bridge-copy-all = Alle Einstellungen kopieren
azdrive-bridge-every-setting = alle Einstellungen
azdrive-bridge-copy-password = Passwort kopieren
azdrive-bridge-copied = Kopiert: { $what }.
azdrive-bridge-no-password = Die Brücke hat kein Passwort. Drücken Sie „Neues Passwort“.
azdrive-bridge-password-copied = Das Passwort der Brücke wurde kopiert. Fügen Sie es dort ein, wo das andere Programm danach fragt. Es wird in einer Minute aus der Zwischenablage gelöscht.

## Panes

azdrive-pane-details = Details

## Recovery health

azdrive-method-code = Wiederherstellungscode
azdrive-method-contacts = Vertrauenskontakte
azdrive-method-device = Ein anderes Gerät
azdrive-method-passkey = Passkey
azdrive-health-line = { $health ->
        [green] Gesichert
        [yellow] Teilweise gesichert
       *[red] Nicht gesichert
    }: { $methods ->
        [one] 1 Methode
       *[other] { $methods } Methoden
    }, { $checked ->
        [never] Code nie geprüft
       *[other] Code geprüft am { $checked }
    }
azdrive-health-add-method = eine zweite Methode hinzufügen
azdrive-health-check-code = den Code prüfen (Optionen > Laufwerke > Testen)
azdrive-health-new-code = einen neuen Wiederherstellungscode erstellen
azdrive-health-older-code = einen neuen Wiederherstellungscode erstellen: Der jetzige ist von der älteren, kürzeren Art (128 Bit, 26 Zeichen)
azdrive-health-not-registered = der Azlin-Server hat den Wiederherstellungscode noch nicht: AzDrive sendet ihn bei jedem Start erneut
azdrive-kit-not-active-yet = Das Notfallkit gibt es, sobald der Azlin-Server diesen Code kennt. Bis dahin kann der Code das Laufwerk weder finden noch sperren. AzDrive versucht es bei jedem Start erneut.
azdrive-enc-key-refused = Der Azlin-Server hat den Wiederherstellungscode von „{ $name }“ abgelehnt ({ $why }). Einen neuen Code erstellen (Laufwerksmenü > Ich wurde gehackt: neue Schlüssel) und sein Kit drucken.
azdrive-invite-title = Gerät hinzufügen
azdrive-invite-making = Beitrittscode wird erstellt…
azdrive-invite-what = Öffnen Sie AzDrive auf dem anderen Gerät und wählen Sie Laufwerk hinzufügen > Code eingeben. Fügen Sie dort diesen Beitrittscode für „{ $name }“ ein, scannen Sie den QR-Code oder öffnen Sie die Datei. Der Code gilt einmal und enthält den Schlüssel des Laufwerks: Schicken Sie ihn nie per E-Mail oder an andere Personen.
azdrive-invite-save = In Datei speichern…
azdrive-invite-file-name = AzDrive Beitrittscode.txt
azdrive-invite-not-made = Es wurde kein Beitrittscode erstellt: { $why }
azdrive-invite-seal-damaged = Der Beitrittscode ist beschädigt: Einen neuen Code erstellen.
azdrive-join-invite-left-title = Beitrittscode noch gültig
azdrive-join-invite-left = „{ $name }“ ist verbunden, und sein Schlüssel ist auf diesem Computer gespeichert. Der Beitrittscode ließ sich nicht vom Laufwerk löschen ({ $why }) und gilt deshalb weiter: Wer ihn hat, kann den Schlüssel öffnen. Falls ihn jemand gesehen haben könnte, neue Schlüssel erstellen: Laufwerksmenü > Ich wurde gehackt: neue Schlüssel.
azdrive-add-joining = Trete dem Laufwerk bei…
azdrive-add-not-joined = Beitritt zum Laufwerk fehlgeschlagen: { $why }
azdrive-method-code-checked = Geprüft am { $on }
azdrive-method-code-no-checks = keine weiteren Prüfungen
azdrive-method-code-next = nächste Prüfung am { $on }
azdrive-method-code-never = Nie geprüft: Einen neuen Wiederherstellungscode erstellen
azdrive-method-contacts-none = Keine
azdrive-method-contacts-handed = { $handed } von { $total } Anteilen übergeben ({ $names })
azdrive-method-contacts-too-few = { $handed } von { $total } Anteilen übergeben ({ $names }): Für den Code sind zwei nötig
azdrive-method-devices = { $count ->
        [0] Keine bekannt
        [one] 1 anderes Gerät hat den Schlüssel
       *[other] { $count } andere Geräte haben den Schlüssel
    }
azdrive-method-passkey-later = Noch nicht verfügbar
azdrive-methods-warning = Weniger als zwei Wiederherstellungsmethoden: Geht die einzige verloren, sind Sie aus dem Laufwerk ausgesperrt. Vertrauenskontakte oder ein anderes Gerät hinzufügen.

## The emergency kit and the drills

azdrive-kit-title = Azlin-Notfallkit
azdrive-kit-generic-name = das Azlin-Laufwerk
azdrive-kit-only-key = Dies ist der einzige Schlüssel zu Ihren Dateien. Azlin kann ihn nicht zurücksetzen: Ohne diesen Code und ohne Ihre Geräte kann niemand sie öffnen, auch Azlin nicht.
azdrive-kit-keep-apart = Bewahren Sie ihn getrennt von Ihren Computern und Telefonen auf: in einer Schublade zu Hause, in einem Tresor oder auf einem USB-Stick an einem sicheren Ort. Geben Sie ihn nie auf einer Website ein und schicken Sie ihn nie jemandem.
azdrive-kit-how-to-use = So verwenden Sie ihn in AzDrive: im Menü des Laufwerks „Mit Wiederherstellungscode entsperren“ auf einem Computer, auf dem das Laufwerk ist, oder „Mit Wiederherstellungscode sperren“, wenn Ihre Geräte verloren oder in fremden Händen sind.
azdrive-kit-whoever-has-it = Wer diese Seite hat, kann Ihr Laufwerk anfordern. Ihre Geräte werden sofort benachrichtigt und haben 48 Stunden Zeit, die Wiederherstellung zu stoppen.
azdrive-kit-code-label = Wiederherstellungscode
azdrive-kit-qr-label = Wiederherstellungscode als QR-Code
azdrive-kit-for-drive = Für das Laufwerk „{ $name }“, erstellt am { $made }.
azdrive-kit-for-generic = Für { $name }, erstellt am { $made }.
azdrive-kit-no-pdf = Die PDF-Datei konnte nicht erstellt werden.
azdrive-kit-print = Drucken…
azdrive-kit-save-pdf = Als PDF speichern…
azdrive-kit-usb = Auf USB-Stick speichern…
azdrive-kit-take-photo = Oder fotografieren Sie diesen QR-Code mit Ihrem Telefon und bewahren Sie das Foto offline auf.
azdrive-kit-print-open = Das Kit ist im PDF-Betrachter geöffnet. Drucken Sie es von dort. AzDrive löscht diese Kopie, wenn Sie den Dialog schließen.
azdrive-kit-print-failed = Das Kit konnte nicht zum Drucken geöffnet werden: { $why }
azdrive-kit-saved = { $name } gespeichert
azdrive-kit-not-saved = Das Kit wurde nicht gespeichert.
azdrive-kit-usb-title = Auf USB-Stick speichern
azdrive-kit-writing = Speichere in { $folder }…
azdrive-kit-written = Auf dem Stick gespeichert: { $path }
azdrive-kit-not-written = Das Kit konnte nicht gespeichert werden: { $why }
azdrive-drill-what = Tippen Sie den Wiederherstellungscode von „{ $name }“ aus Ihrem Notfallkit ab (Groß- oder Kleinschreibung, mit oder ohne Bindestriche). AzDrive prüft ihn auf diesem Computer und speichert ihn nicht.
azdrive-drill-code = Wiederherstellungscode
azdrive-drill-later = Später
azdrive-drill-stop = Prüfungen beenden
azdrive-drill-check = Prüfen
azdrive-drill-title = Haben Sie Ihr Notfallkit noch?
azdrive-drill-passed-title = Notfallkit funktioniert
azdrive-drill-passed-next = Das ist der Wiederherstellungscode von „{ $name }“. AzDrive fragt am { $day } wieder.
azdrive-drill-passed = Das ist der Wiederherstellungscode von „{ $name }“.
azdrive-drill-not-the-code = Das ist nicht der Wiederherstellungscode dieses Laufwerks. Wenn das Kit verloren ist, einen neuen Code erstellen (Laufwerksmenü > Ich wurde gehackt: neue Schlüssel) und sein Kit drucken.
azdrive-drill-not-a-code = Kein gültiger Wiederherstellungscode: Er besteht aus 52 Buchstaben und Ziffern in 13 Vierergruppen. Ein vor 2026-12 erstellter Code aus 26 Buchstaben und Ziffern in fünf Gruppen gilt ebenfalls.
azdrive-drill-not-this-drives = Das ist nicht der Wiederherstellungscode dieses Laufwerks.
azdrive-drill-wrap-of-another-key = Dieser Code gehört zu einem anderen Laufwerksschlüssel als dem auf diesem Computer und öffnet das Laufwerk hier nicht. Holen Sie einen Beitrittscode von einem Computer mit dem aktuellen Schlüssel, oder erstellen Sie über „Ich wurde gehackt: neue Schlüssel“ einen neuen Code.
azdrive-drill-not-checked = Der Code konnte nicht geprüft werden
azdrive-drill-stopped = Keine weiteren Prüfungen des Wiederherstellungscodes: Zwei gedruckte Anteile sind ein zweiter Weg zur Wiederherstellung.
azdrive-method-test = Testen
azdrive-method-add = Hinzufügen…
azdrive-method-remove = Entfernen
azdrive-method-count-again = Erneut zählen
azdrive-recovery-none = Noch kein verschlüsseltes Laufwerk. Zum Verschlüsseln im Menü eines Azlin-Laufwerks „Dieses Laufwerk verschlüsseln“ wählen.
azdrive-recovery-section = Wiederherstellung
azdrive-recovery-held-section = Für andere aufbewahrte Anteile

azdrive-devices-not-counted = Die anderen Geräte wurden nicht gezählt: { $why }

## Trusted contacts

azdrive-contacts-no-name = Person { $n } hat keinen Namen.
azdrive-contacts-old-key = Dieser Kontaktschlüssel stammt aus einem älteren AzDrive und kann nicht mehr verwendet werden. { $name } bitten, AzDrive zu aktualisieren und eine neue Kontaktschlüssel-Datei zu schicken.
azdrive-contacts-file-too-large = Die Datei für { $name } hat { $len } Byte. Eine Kontaktschlüssel-Datei hat höchstens { $cap } Byte, dies ist also keine Kontaktschlüssel-Datei.
azdrive-contacts-file-truncated = Die Datei für { $name } ist abgeschnitten: Sie hat { $have } Byte, eine Kontaktschlüssel-Datei hat { $want }. Die ganze Datei erneut kopieren.
azdrive-contacts-file-not-a-key = Die Datei für { $name } ist keine Kontaktschlüssel-Datei. Bitten Sie { $name } um die Datei, die AzDrive unter Optionen > Laufwerke > Vertrauenskontakt werden speichert.
azdrive-contacts-file-newer = Die Schlüsseldatei für { $name } hat die Version { $found }, dieses AzDrive liest bis Version { $newest }. AzDrive aktualisieren.
azdrive-contacts-file-other-suite = Der Kontaktschlüssel von { $name } hat die falsche Art (Suite { $found } statt 4). { $name } bitten, AzDrive zu aktualisieren und eine neue Kontaktschlüssel-Datei zu schicken.
azdrive-contacts-file-damaged = Die Schlüsseldatei für { $name } ist beschädigt. { $name } bitten, sie erneut zu schicken.
azdrive-contacts-file-unreadable = Die Datei für { $name } ließ sich nicht lesen: { $why }
azdrive-contacts-key-twice = { $name } hat denselben Kontaktschlüssel wie eine Person weiter oben.
azdrive-contacts-two-shares = Für den Code sind zwei Anteile nötig: Die Antworten von zwei Kontakten einfügen oder ihre gedruckten Anteile abtippen.
azdrive-contacts-shares-no-code = Diese zwei Anteile passen nicht zusammen: Einer ist vertippt oder gehört zu einem älteren Wiederherstellungscode.
azdrive-contacts-label-drive = des Laufwerks „{ $name }“
azdrive-contacts-label-generic = eines Azlin-Laufwerks
azdrive-share-title = Azlin-Wiederherstellungsanteil
azdrive-share-subtitle = Anteil { $index } von { $of }, für { $name }, erstellt am { $day }.
azdrive-share-one-of-three = Dies ist einer von drei Anteilen eines Wiederherstellungscodes für { $drive }. Ein Anteil allein genügt nicht; zwei zusammen stellen den Code wieder her.
azdrive-share-keep-safe = Bewahren Sie diesen Anteil an einem sicheren Ort auf. Der Besitzer des Laufwerks bittet Sie vielleicht eines Tages darum, wenn seine Computer und sein Kit verloren sind. Geben Sie ihn nur dem Besitzer selbst: Treffen Sie ihn oder rufen Sie ihn unter einer Nummer an, die Sie kennen – niemals wegen einer E-Mail oder Nachricht, die Sie nicht erwartet haben.
azdrive-share-how-to-use = Der Besitzer tippt den Text unten in AzDrive ein (im Menü des Laufwerks „Mit Vertrauenskontakten wiederherstellen“) oder scannt den QR-Code. Seine Geräte werden benachrichtigt, und die Wiederherstellung wartet 48 Stunden.
azdrive-share-label = Anteil
azdrive-share-qr-label = Anteil als QR-Code
azdrive-contacts-forgotten = Die Vertrauenskontakte werden nicht mehr gezählt. Zwei ihrer Anteile ergeben weiterhin den Wiederherstellungscode: Um sie nutzlos zu machen, einen neuen Code erstellen (Laufwerksmenü > Ich wurde gehackt: neue Schlüssel).
azdrive-contacts-copied = Kopiert: In eine Nachricht an diese Person einfügen.
azdrive-contacts-add-what = Drei Vertrauenskontakte bekommen je einen Anteil des Wiederherstellungscodes. Zwei Anteile zusammen ergeben den Code, einer allein ist nutzlos. Eine Wiederherstellung wartet 48 Stunden, damit Ihre Geräte sie abbrechen können.
azdrive-contacts-add-keys = Für jemanden mit AzDrive die Kontaktschlüssel-Datei wählen, die dort erstellt wurde (Optionen > Laufwerke > Vertrauenskontakt werden). Bleibt das Feld leer, wird der Anteil gedruckt.
azdrive-contacts-add-code = Wiederherstellungscode (aus dem Notfallkit)
azdrive-contacts-person = Person { $n }
azdrive-contacts-name = Name
azdrive-contacts-key-placeholder = Kontaktschlüssel-Datei (leer: drucken)
azdrive-contacts-choose = Wählen…
azdrive-contacts-choose-title = Kontaktschlüssel-Datei
azdrive-contacts-make = Anteile erstellen
azdrive-contacts-add-title = Vertrauenskontakte für „{ $name }“
azdrive-contacts-made-what = Geben Sie jeder Person ihren Anteil. Ein versiegelter Anteil öffnet sich nur in ihrem AzDrive und kann in jeder Nachricht verschickt werden. Einen gedruckten Anteil übergeben Sie persönlich.
azdrive-contacts-made-row = { $name } – Anteil { $index } von { $of }
azdrive-contacts-made-row-handed = { $name } – Anteil { $index } von { $of } (übergeben)
azdrive-contacts-done = Fertig
azdrive-contacts-made-title = Anteile von „{ $name }“
azdrive-contacts-key-title = Kontaktschlüssel
azdrive-contacts-key-what = Speichern Sie diesen öffentlichen Schlüssel als Datei, und schicken Sie die Datei der Person, die Sie als Vertrauenskontakt eintragen möchte. Den Anteil, den Sie zurückbekommen, kann nur dieser Computer öffnen: Speichern Sie ihn unter Optionen > Laufwerke > Anteil annehmen.
azdrive-contacts-key-file = { $name } ({ $size } Byte)
azdrive-contacts-key-save = Schlüsseldatei speichern…
azdrive-contacts-key-saved = { $name } gespeichert: Die Datei an diese Person schicken.
azdrive-contacts-text-cut = { $start } … ({ $total } Zeichen: „Kopieren“ übernimmt alle)
azdrive-contacts-help-title = Bei Wiederherstellung helfen
azdrive-contacts-help-what = Die Anfrage einfügen, die der Kontakt geschickt hat (sie beginnt mit azlin-recover:).
azdrive-contacts-take-title = Anteil annehmen
azdrive-contacts-take-what = Den Anteil einfügen, den jemand geschickt hat (er beginnt mit azlin-share:). Er bleibt auf diesem Computer versiegelt; nur der eigene Schlüssel öffnet ihn.
azdrive-contacts-continue = Weiter
azdrive-contacts-answer-what = Jemand bittet um Ihren Anteil an einem Wiederherstellungscode. Betrüger geben sich als Freunde aus: Treffen Sie den Besitzer oder rufen Sie ihn unter einer Nummer an, die Sie kennen. Antworten Sie nur, wenn er selbst darum gebeten hat und sein Bildschirm diese Sicherheitsnummer zeigt:
azdrive-contacts-answer-safe = Ihr Anteil allein öffnet das Laufwerk nicht. Die Geräte des Besitzers werden benachrichtigt und haben 48 Stunden Zeit, die Wiederherstellung zu stoppen.
azdrive-contacts-send-answer = Diese Antwort an den Besitzer schicken:
azdrive-contacts-numbers-match = Nummern stimmen: { $label } ({ $day })
azdrive-contacts-numbers-match-older = Älterer Anteil: { $label } ({ $day })
azdrive-contacts-answer-title = Prüfen, wer fragt
azdrive-contacts-recover-test-what = Schicken Sie diese Anfrage zum Testen an zwei Ihrer Vertrauenskontakte. Die Antworten werden auf diesem Computer geprüft, das Laufwerk wird nicht gesperrt.
azdrive-contacts-recover-what = Schicken Sie diese Anfrage an zwei Ihrer Vertrauenskontakte, und rufen Sie sie an oder treffen Sie sie: Sie antworten nur, wenn ihr Bildschirm diese Sicherheitsnummer zeigt.
azdrive-contacts-answers = Die Antworten der Kontakte (azlin-share-reply:...) oder gedruckte Anteile (S1-..., S2-...)
azdrive-contacts-recover = Wiederherstellen
azdrive-contacts-test-title = Vertrauenskontakte von „{ $name }“ testen
azdrive-contacts-recover-title = „{ $name }“ wiederherstellen
azdrive-contacts-rebuilt-what =
    Ihre Vertrauenskontakte haben den Wiederherstellungscode von „{ $name }“ zurückgeholt. Die Sperrung läuft{ $until ->
        [none] { "" }
       *[other] { " " }bis { $until }
    }: Ihre anderen Geräte werden benachrichtigt und können sie abbrechen. Danach das Laufwerk hier mit diesem Code entsperren (Laufwerksmenü > Mit Wiederherstellungscode entsperren).
azdrive-contacts-write-it-down = Schreiben Sie ihn auf, oder speichern Sie ein neues Notfallkit:
azdrive-contacts-rebuilt-title = Wiederherstellungscode zurückgeholt
azdrive-contacts-check-code-first = Dieser Computer kennt den Wiederherstellungsschlüssel des Laufwerks noch nicht. Zuerst den Wiederherstellungscode prüfen (Optionen > Laufwerke > Testen).
azdrive-contacts-no-share-held = Dieser Computer bewahrt für niemanden einen Anteil auf. Zuerst einen Anteil annehmen.
azdrive-contacts-not-a-request = Das ist keine Anfrage (azlin-recover:...).
azdrive-contacts-old-request = Diese Anfrage stammt aus einem älteren AzDrive. Den Absender bitten, AzDrive zu aktualisieren und eine neue Anfrage zu schicken.
azdrive-contacts-not-a-share = Das ist kein versiegelter Anteil (azlin-share:...).
azdrive-contacts-err-not-a-share = kein versiegelter Anteil
azdrive-contacts-err-other-key = er ist für einen anderen Schlüssel versiegelt, als dieser Computer besitzt
azdrive-contacts-err-not-a-request = keine Anfrage
azdrive-contacts-err-damaged = der aufbewahrte Anteil ist beschädigt
azdrive-contacts-err-key-gone = der Schlüssel dieses Computers für diesen Anteil fehlt
azdrive-contacts-no-key = Es wurde kein Kontaktschlüssel erstellt: { $why }
azdrive-contacts-taken = Hier aufbewahrt: Anteil { $index } von { $of } des Wiederherstellungscodes { $label }. Wenn der Besitzer je darum bittet: Optionen > Laufwerke > Bei Wiederherstellung helfen.
azdrive-contacts-not-taken = Der Anteil wurde nicht angenommen: { $why }.
azdrive-contacts-no-answer = Es wurde keine Antwort erstellt: { $why }.
azdrive-contacts-no-request = Es wurde keine Wiederherstellungsanfrage erstellt: { $why }
azdrive-contacts-old-code = Die zwei Anteile ergeben einen Code, aber nicht den aktuellen dieses Laufwerks. Die Kontakte erneut hinzufügen.
azdrive-contacts-tested-title = Vertrauenskontakte funktionieren
azdrive-contacts-tested = Zwei Anteile stellen den Wiederherstellungscode dieses Laufwerks wieder her. Das Laufwerk wurde nicht gesperrt.
azdrive-contacts-held-key-only = Kontaktschlüssel gesendet, noch kein Anteil erhalten
azdrive-contacts-held-taken = Ein Anteil { $label }, angenommen am { $day }
azdrive-contacts-held = Ein Anteil { $label }
azdrive-contacts-held-none = Keine. Wenn Sie jemand als Vertrauenskontakt eintragen möchte, erstellen Sie hier einen Schlüssel.
azdrive-contacts-be-contact = Vertrauenskontakt werden…
azdrive-contacts-take = Anteil annehmen…
azdrive-contacts-help = Bei Wiederherstellung helfen…

## Encrypted drives

azdrive-enc-err-no-key = dieser Computer hat keinen Schlüssel für das Laufwerk
azdrive-enc-err-no-index = diese Version von AzDrive kann keine verschlüsselten Laufwerke öffnen
azdrive-enc-err-device-no-key = Dieses Gerät hat keinen Schlüssel für das Laufwerk.
azdrive-enc-err-made-later = Das Laufwerk existierte zu diesem Zeitpunkt noch nicht. Einen späteren Zeitpunkt wählen.
azdrive-enc-err-code-mismatch = Dieser Wiederherstellungscode passt nicht zum Wiederherstellungsschlüssel des Laufwerks.
azdrive-enc-err-no-lockdown-pending = Es steht keine Sperrung mehr aus: Entweder wurde sie abgebrochen, oder ihre Frist ist abgelaufen und das Laufwerk wurde übergeben. Der Azlin-Server sagt nicht, was davon zutrifft. Prüfen Sie die Geräteliste des Laufwerks.
azdrive-enc-err-no-recovery-key = Der Azlin-Server hat keinen Wiederherstellungsschlüssel für dieses Laufwerk: Sein Wiederherstellungscode stammt aus einem älteren AzDrive.
azdrive-enc-groups-and = { $rest } und { $last }
azdrive-enc-confirm-title = „{ $name }“ verschlüsseln?
azdrive-enc-confirm-cannot-tell = Dieses Laufwerk enthält bereits Dateien, zeigt aber keine Schlüsseldateien, und dieser Computer hat keinen Schlüssel dafür. Ist es schon verschlüsselt, hier abbrechen und „Mit Wiederherstellungscode entsperren…“ wählen. Nur verschlüsseln, wenn es noch nie verschlüsselt war.
azdrive-enc-confirm-1 = Seine Dateien werden auf diesem Computer verschlüsselt, bevor sie hochgeladen werden. Azlin sieht weder ihren Inhalt noch ihre Namen oder Ordner.
azdrive-enc-confirm-2 = Der Schlüssel des Laufwerks liegt im Schlüsselbund dieses Computers. Andere Computer bekommen ihn mit einem Beitrittscode von einem Computer, der ihn hat.
azdrive-enc-confirm-3 = Sie bekommen einen WIEDERHERSTELLUNGSCODE: den einzigen Weg zurück, wenn jeder Computer mit dem Schlüssel verloren ist. Azlin kann ihn nicht zurücksetzen.
azdrive-enc-confirm-4 = Dann werden die vorhandenen Dateien des Laufwerks verschlüsselt. Das läuft im Hintergrund und wird fortgesetzt, falls AzDrive zwischendurch geschlossen wird.
azdrive-enc-encrypt = Verschlüsseln
azdrive-enc-hide = Ausblenden
azdrive-enc-sheet-check = Der Code ist jetzt verdeckt. Tippen Sie zur Kontrolle die Gruppen { $groups } von Ihrer Kopie ab:
azdrive-enc-sheet-next = Sichern Sie den Code zuerst. Der nächste Schritt verdeckt ihn und fragt nach den Gruppen { $groups }, abgetippt von Ihrer Kopie: dem gedruckten Kit, der gespeicherten Datei oder dem Passwort-Manager.
azdrive-enc-sheet-hide = Code verdecken und prüfen
azdrive-enc-sheet-show = Code wieder zeigen
azdrive-enc-group = Gruppe { $n }
azdrive-enc-written-down = Ich habe ihn aufgeschrieben
azdrive-enc-sheet-title = Wiederherstellungscode
azdrive-enc-unlock-what = Dieser Computer hat keinen Schlüssel für dieses Laufwerk. Den Wiederherstellungscode des Laufwerks eintippen (Groß- oder Kleinschreibung, mit oder ohne Bindestriche), um den Schlüssel hier zu speichern.
azdrive-enc-unlock = Entsperren
azdrive-enc-unlock-title = „{ $name }“ entsperren
azdrive-enc-lock-down = Sperren
azdrive-enc-lockdown-title = „{ $name }“ sperren
azdrive-enc-rotate-title = Neue Schlüssel für „{ $name }“?
azdrive-enc-rotate-when = Verwenden Sie das, wenn ein Computer, ein Telefon oder ein Schlüssel dieses Laufwerks in fremden Händen sein könnte.
azdrive-enc-rotate-1 = 1. Das Laufwerk wird gesperrt: Jeder andere Computer, jeder Schlüssel und jeder freigegebene Link verliert sofort den Zugriff.
azdrive-enc-rotate-2 = 2. Das Laufwerk bekommt einen neuen Schlüssel, und Sie bekommen einen NEUEN WIEDERHERSTELLUNGSCODE. Der alte Code funktioniert nicht mehr, ebenso wenig Ihre anderen Wiederherstellungscodes (gedruckte Kits) und die Anteile Ihrer Vertrauenskontakte.
azdrive-enc-rotate-3 = 3. Danach müssen Ihre anderen Computer mit einem neuen Beitrittscode von diesem erneut beitreten, und Links müssen neu freigegeben werden. Eingehende E-Mails bekommen einen neuen Ablageschlüssel.
azdrive-enc-rotate-then = Danach am besten jede Datei neu verschlüsseln. Dann lassen sich die aktuellen Dateien nicht mehr mit dem alten Schlüssel öffnen.
azdrive-enc-rotate-history = Ältere Versionen Ihrer Dateien und der Papierkorb bleiben nach dem Wechsel lesbar, damit sich ein früherer Tag wiederherstellen lässt. Bis sie ablaufen, bleiben sie auch für jeden lesbar, der den alten Schlüssel hatte und auf den Speicher zugreifen kann. Daran ändern neue Schlüssel nichts.
azdrive-enc-rotate-button = Sperren, Schlüssel ändern
azdrive-enc-reencrypt-title = Jede Datei neu verschlüsseln?
azdrive-enc-reencrypt-why = Empfohlen, wenn jemand anderes Zugriff hatte. „{ $name }“ hat jetzt einen neuen Schlüssel, aber jede Datei hat noch ihren eigenen alten Dateischlüssel: Wer die Daten des Laufwerks und seinen alten Schlüssel vor der Sperrung kopiert hat, könnte diese Kopien lesen. Ältere Versionen im Verlauf des Laufwerks bleiben mit dem alten Schlüssel lesbar, bis sie ablaufen.
azdrive-enc-reencrypt-how = Das Neuverschlüsseln schreibt jede Datei mit neuen Schlüsseln neu. Es läuft im Hintergrund und macht dort weiter, wo es aufgehört hat, falls AzDrive geschlossen wird.
azdrive-enc-reencrypt-button = Alles neu verschlüsseln
azdrive-enc-only-azlin = Nur ein Azlin-Laufwerk kann verschlüsselt werden.
azdrive-enc-only-azlin-lockdown = Nur ein Azlin-Laufwerk kann gesperrt werden.
azdrive-enc-rotating-title = Schlüssel werden geändert
azdrive-enc-rotating = Sperre das Laufwerk, erstelle dann seinen neuen Schlüssel und seinen Wiederherstellungscode…
azdrive-enc-reencrypting = Verschlüssele die Dateien von „{ $name }“ im Hintergrund neu.
azdrive-enc-encrypting-title = Laufwerk wird verschlüsselt
azdrive-enc-encrypting = Erstelle die Schlüssel des Laufwerks (ein paar Sekunden)…
azdrive-enc-groups-wrong = Die Gruppen { $groups } stimmen nicht alle mit dem Code überein. Prüfen Sie Ihre Kopie: Die Einrichtung ist erst fertig, wenn alle stimmen.
azdrive-enc-migrating-title = Dateien werden verschlüsselt
azdrive-enc-migrating = Verschlüssele die Dateien von „{ $name }“. Dieses Fenster lässt sich ausblenden: Es läuft im Hintergrund weiter und wird fortgesetzt, falls AzDrive zwischendurch geschlossen wird.
azdrive-enc-unlocking-title = Laufwerk wird entsperrt
azdrive-enc-unlocking = Öffne den Schlüssel des Laufwerks mit dem Wiederherstellungscode…
azdrive-enc-not-encrypted = Das Laufwerk wurde nicht verschlüsselt
azdrive-enc-unlocked = „{ $name }“ ist auf diesem Computer entsperrt.
azdrive-enc-not-unlocked = Das Laufwerk wurde nicht entsperrt
azdrive-enc-migrated = { $count ->
        [one] Eine Datei
       *[other] { $count } Dateien
    } von „{ $name }“ { $count ->
        [one] ist
       *[other] sind
    } verschlüsselt{ $skipped ->
        [0] { "" }
        [one] ; eine blieb, wie sie war (anderer Inhalt unter ihrem Namen oder ein Name, den ein verschlüsseltes Laufwerk nicht annimmt)
       *[other] ; { $skipped } blieben, wie sie waren (anderer Inhalt unter ihren Namen oder Namen, die ein verschlüsseltes Laufwerk nicht annimmt)
    }.
azdrive-enc-migrated-changed = Einige Dateien haben sich inzwischen geändert. Erneut „Verschlüsseln“ wählen, um auch sie zu verschlüsseln.
azdrive-enc-migrate-stopped = Das Verschlüsseln von „{ $name }“ wurde angehalten: { $why }. Es wird beim nächsten Mal hier fortgesetzt.
azdrive-enc-rotated = „{ $name }“ ist gesperrt und hat neue Schlüssel. Entfernt: { $members } andere Geräte und Einladungen, { $codes } Wiederherstellungscodes, { $links } Freigabelinks. Die Anteile Ihrer Vertrauenskontakte gelten nicht mehr: Kontakte erneut hinzufügen.
azdrive-enc-not-rotated = Die neuen Schlüssel sind nicht fertig
azdrive-enc-not-rotated-why = { $why }. Auf diesem Computer erneut versuchen: Der Schlüsselwechsel wird dort fortgesetzt, wo er aufgehört hat. Verlassen Sie sich bis dahin nicht auf den alten Wiederherstellungscode. Bewahren Sie den Code auf, der am Ende angezeigt wird.
azdrive-enc-rotated-left-over = Die neuen Schlüssel sind eingerichtet. Einige Reste des Wechsels konnten nicht gelöscht werden. Sie schaden nicht, und der nächste Schlüsselwechsel löscht sie: { $what }
azdrive-enc-reencrypted = { $count ->
        [one] Eine Datei
       *[other] { $count } Dateien
    } von „{ $name }“ { $count ->
        [one] hat
       *[other] haben
    } neue Schlüssel. Die aktuellen Dateien lassen sich nicht mehr mit dem alten Schlüssel öffnen. Die älteren Versionen und der Papierkorb bleiben damit lesbar, bis sie ablaufen.
azdrive-enc-reencrypt-damaged = { $count ->
        [one] Eine beschädigte Datei blieb,
       *[other] { $count } beschädigte Dateien blieben,
    } wie sie waren.
azdrive-enc-reencrypt-stopped = Das Neuverschlüsseln von „{ $name }“ wurde angehalten: { $why }. Es wird beim nächsten Mal hier fortgesetzt.
azdrive-enc-key-not-registered = Der Wiederherstellungscode von „{ $name }“ ist noch nicht registriert ({ $why }). AzDrive sendet ihn beim nächsten Start und jeden Tag erneut. Bis dahin entsperrt er die Dateien des Laufwerks, kann es aber nicht sperren.
azdrive-enc-locked-title = „{ $name }“ ist gesperrt
azdrive-enc-locked = Die Sperrung mit dem Wiederherstellungscode steht noch{ $until ->
        [none] { "" }
       *[other] { " " }bis { $until }
    } aus: So lange lässt sich nichts auf das Laufwerk schreiben, und ein Gerät des Besitzers kann sie noch abbrechen. Danach verliert jedes andere Gerät und jeder Schlüssel den Zugriff, und dieser Computer behält das Laufwerk.
azdrive-enc-not-locked = Das Laufwerk wurde nicht gesperrt
azdrive-enc-checking-title = Wiederherstellungscode wird geprüft
azdrive-enc-checking = Gleiche den Wiederherstellungsschlüssel des Laufwerks mit dem Code ab (ein paar Sekunden)…
azdrive-enc-lockdown-bad-code = Der Wiederherstellungscode ist ungültig, oder dieses Laufwerk hat keinen Azlin-Server. Ein Code besteht aus 52 Buchstaben und Ziffern in 13 Vierergruppen oder, wenn er vor 2026-12 erstellt wurde, aus 26 in fünf Gruppen.
azdrive-enc-locking-title = Laufwerk wird gesperrt
azdrive-enc-locking = Signiere die Sperrung mit dem Wiederherstellungscode…

## A user's own errors

azdrive-err-not-found = „{ $name }“ existiert nicht.
azdrive-err-link-out = „{ $name }“ wird nicht geöffnet: Eine Verknüpfung hier führt aus dem synchronisierten Ordner heraus, und jemand anderes kann sie angelegt haben.
azdrive-err-invalid-name = „{ $name }“ ist kein gültiger Name: { $reason }
azdrive-err-range = Der angeforderte Bereich liegt außerhalb von „{ $name }“.
azdrive-err-io = Dateifehler: { $detail }
azdrive-err-unsupported = Noch nicht unterstützt: { $detail }

## The sync on a metered network

azdrive-sync-status-metered = Angehalten (getaktetes Netzwerk)
azdrive-sync-status-locked = Angehalten: Das Laufwerk ist nicht entsperrt

## Encrypted drives at the purchase

azdrive-enc-your-new-drive-encrypted = Ihr neues Laufwerk ist auf diesem Computer verschlüsselt: Niemand sonst kann seine Dateien öffnen, auch Azlin nicht. Gehen alle Computer mit dem Laufwerk verloren, ist dieser Wiederherstellungscode der einzige Zugang.
azdrive-enc-write-down-print-save = Schreiben Sie ihn auf, drucken Sie ihn aus oder speichern Sie das Notfallkit, und bewahren Sie ihn getrennt von diesem Computer auf. Er wird nirgends gespeichert und nur dieses eine Mal angezeigt.
azdrive-enc-from-computer-lost-drive = Von einem Computer ohne Zugriff startet der Wiederherstellungscode eine Sperrung mit 48 Stunden Frist. So lange lässt sich nichts auf das Laufwerk schreiben, und der Wiederherstellungscode kann sie abbrechen. Danach verlieren alle anderen Geräte und Schlüssel den Zugriff, und nur dieser Computer behält das Laufwerk.
azdrive-enc-lockdown-started-recovery-code = Eine mit dem Wiederherstellungscode gestartete Sperrung lässt sich nur mit dem Wiederherstellungscode abbrechen. Tippen Sie den Code des Laufwerks aus dem Notfallkit ein.
azdrive-enc-cancel-lockdown = Sperrung abbrechen
azdrive-enc-your-current-recovery-code = Aktueller Wiederherstellungscode, falls vorhanden
azdrive-enc-token-server-takes-new = Der Azlin-Server nimmt den neuen Code nur mit der Signatur des aktuellen an. Ohne ihn bekommt das Laufwerk trotzdem neue Schlüssel, aber der alte Code kann das Laufwerk weiterhin sperren und Sperrungen abbrechen.
azdrive-enc-sheet-title-new = Wiederherstellungscode des neuen Laufwerks
azdrive-enc-code-copied = Kopiert: Jetzt in den Passwort-Manager einfügen – die Zwischenablage wird in einer Minute geleert.
azdrive-enc-cancel-title = Sperrung von „{ $name }“ abbrechen
azdrive-enc-finishing-title = Verschlüsselung wird abgeschlossen
azdrive-enc-finishing = Erstelle einen neuen Wiederherstellungscode. Der frühere wurde nie bestätigt und wird ungültig…
azdrive-enc-setting-up-title = Verschlüsselung wird eingerichtet
azdrive-enc-setting-up = Jede Datei des Laufwerks wird auf diesem Computer verschlüsselt, bevor sie ihn verlässt. Erstelle die Schlüssel des Laufwerks und seinen Wiederherstellungscode (ein paar Sekunden)…
azdrive-enc-new-drive-ready = „{ $name }“ ist bereit: auf diesem Computer verschlüsselt, sein Notfallkit eingerichtet.
azdrive-enc-err-keeps-previous-code = der Azlin-Server behält den bisherigen Wiederherstellungscode des Laufwerks. Einen neuen nimmt er nur zusammen mit dem aktuellen an: diesen unter „Ich wurde gehackt: neue Schlüssel“ eintippen
azdrive-enc-not-current-code = Das ist nicht der aktuelle Wiederherstellungscode. Ältere Codes gelten nicht mehr.
azdrive-enc-new-drive-not-encrypted = { $why }. Das Laufwerk wurde erstellt, ist aber noch nicht verschlüsselt. Im Menü „Dieses Laufwerk verschlüsseln…“ wählen, bevor Dateien hochgeladen werden.
azdrive-enc-new-drive-encrypted-elsewhere = { $name } wurde auf dem Computer verschlüsselt, auf dem es gekauft wurde. Hier lässt es sich mit einem Beitrittscode von dem anderen Computer öffnen oder mit dem Wiederherstellungscode: „Mit Wiederherstellungscode entsperren…“ im Menü des Laufwerks.
azdrive-enc-new-code-old-key = Der gespeicherte Wiederherstellungsschlüssel von „{ $name }“ gehört zu einem anderen Laufwerksschlüssel als dem auf diesem Computer. Holen Sie einen Beitrittscode von einem Gerät mit dem aktuellen Schlüssel, oder entsperren Sie mit dem Wiederherstellungscode. Es wurde nichts geändert.
azdrive-enc-new-code-wrap-moved = Der Wiederherstellungsschlüssel von „{ $name }“ wurde gleichzeitig an anderer Stelle geändert und daher nicht ersetzt. Das Laufwerk neu öffnen und erneut versuchen.
azdrive-enc-new-code-failed = Ein neuer Wiederherstellungscode für „{ $name }“ wurde nicht erstellt: { $why }. Das Laufwerk ist verschlüsselt, und Ihre Dateien sind nicht betroffen. AzDrive versucht es beim nächsten Öffnen des Laufwerks erneut.
azdrive-enc-no-token-server-here = Der Azlin-Server des Laufwerks ist hier nicht bekannt.
azdrive-enc-cancelling-title = Sperrung wird abgebrochen
azdrive-enc-cancelling = Breche die Sperrung mit dem Wiederherstellungscode ab…

## Lockdowns, the metered network, paper

azdrive-lockdown-needs-encryption = Zum Abbrechen dieser Sperrung ist der Wiederherstellungscode nötig. Dieses AzDrive wurde ohne Verschlüsselung gebaut und kann ihn nicht lesen.
azdrive-sync-metered-note = In einem getakteten Netzwerk warten Dateien über { $mb } MB auf ein ungetaktetes.
azdrive-sync-anyway = In diesem Netzwerk trotzdem synchronisieren
# Optionen > Laufwerke > Synchronisieren: der Zustand dieses Computers und das Tempo der Synchronisierung danach.
azdrive-sync-health = Dieser Computer: { $state } - { $pace }
azdrive-sync-health-mains = am Stromnetz
azdrive-sync-health-battery = im Akkubetrieb
azdrive-sync-health-battery-level = im Akkubetrieb, { $percent } %
azdrive-sync-health-low-power = Stromsparmodus
azdrive-sync-health-hot = läuft heiß
azdrive-sync-health-hotspot = am Hotspot eines Telefons
azdrive-sync-health-metered = in einem getakteten Netzwerk
azdrive-sync-health-low-data = Datensparmodus
azdrive-sync-health-offline = offline
azdrive-sync-health-full = synchronisiert mit voller Geschwindigkeit
azdrive-sync-health-gentle = synchronisiert gedrosselt
azdrive-sync-health-slow = synchronisiert langsam, große Dateien warten
azdrive-sync-health-waits = wartet auf ein Netzwerk
azdrive-paper-send-to = Senden an:

## A banned drive, a drive's space

azdrive-ban-refused = Dieses Laufwerk ist gesperrt ({ $reason }): Es nimmt keine Uploads, neuen Ordner oder Links an. Die Dateien auf diesen Computer kopieren, bevor es geschlossen wird.
azdrive-ban-sync-paused = Hochladen angehalten: Dieses Laufwerk ist gesperrt ({ $reason }) und nimmt keine neuen Dateien an.
azdrive-ban-copy-folder = Azlin-Laufwerk
azdrive-ban-copy-everything = Alles kopieren…
azdrive-ban-copy-title = Alles auf diesen Computer kopieren
azdrive-ban-copy-not-opened = Das Laufwerk konnte nicht geöffnet werden, um seine Dateien zu kopieren.
azdrive-archive-grace = „{ $drive }“ war bis { $paid } bezahlt. Es bleibt bis { $read_only } beschreibbar, danach ist es schreibgeschützt. Am { $locked } wird es gesperrt: Seine Dateien kommen in eine Offline-Kopie und erst nach Bezahlung zurück, was einige Tage dauern kann. Verlängern, damit es bleibt, wie es ist.
azdrive-archive-read-only = „{ $drive }“ ist seit { $read_only } schreibgeschützt, weil es nicht bezahlt ist: Seine Dateien lassen sich noch lesen und kopieren. Am { $locked } wird es gesperrt: Seine Dateien kommen in eine Offline-Kopie und erst nach Bezahlung zurück, was einige Tage dauern kann. Jetzt verlängern oder eine Kopie der Dateien auf diesem Computer behalten.
azdrive-archive-rescue-running = AzDrive kopiert die Dateien dieses Laufwerks nach { $folder }: bisher { $copied } von { $total }.
azdrive-archive-rescue-done = Alle Dateien dieses Laufwerks sind nach { $folder } kopiert.
azdrive-archive-rescue-missing = { $missing ->
        [one] 1 Datei ist
       *[other] { $missing } Dateien sind
    } noch nicht nach { $folder } kopiert ({ $names }). AzDrive versucht es bei der nächsten Prüfung erneut.
azdrive-archive-rescue-no-space = Auf diesem Computer ist zu wenig Platz, um das Laufwerk zu kopieren: { $needed } nötig, { $free } frei. Platz schaffen oder es mit „Alles auf diesen Computer kopieren“ an einen anderen Ort kopieren.
azdrive-archive-rescue-why-disk-space = verfügbarer Speicherplatz nicht lesbar
azdrive-archive-rescue-note-room-unknown = der freie Speicherplatz des Datenträgers war nicht lesbar, daher beginnt das Kopieren ohne diese Prüfung ({ $why })
azdrive-archive-rescue-note-unrecorded = { $count ->
        [one] 1 Datei lag
       *[other] { $count } Dateien lagen
    } im Ordner, vielleicht nicht aus dieser Kopie: unverändert behalten, nicht vom Laufwerk aktualisiert
azdrive-archive-rescue-problem-record = AzDrive hat die Dateien dieses Laufwerks nicht nach { $folder } kopiert: Der Sicherungseintrag ist nicht lesbar ({ $why }). AzDrive versucht es bei der nächsten Prüfung erneut.
azdrive-archive-rescue-problem-list = AzDrive konnte die Dateien dieses Laufwerks nicht nach { $folder } kopieren: Die Liste des Laufwerks ist nicht lesbar ({ $why }). AzDrive versucht es bei der nächsten Prüfung erneut.
azdrive-archive-open-copy = Kopie öffnen
azdrive-archive-locked = „{ $drive }“ wurde am { $locked } gesperrt, weil es seit { $paid } unbezahlt blieb: Seine Dateien wurden in eine Offline-Kopie verschoben. Um es zurückzubekommen, den Besitz nachweisen und die Zeit bezahlen, in der es aufbewahrt wurde ({ $months ->
        [one] 1 Monat
       *[other] { $months } Monate
    }). Die Wiederherstellung kann einige Tage dauern. Dateien, die auf diesen Computer kopiert wurden, bleiben, wo sie sind.
azdrive-archive-locked-proven = Der Besitz von „{ $drive }“ ist nachgewiesen. Es wurde am { $locked } gesperrt, nachdem es seit { $paid } unbezahlt war: Mindestens { $months ->
        [one] 1 Monat
       *[other] { $months } Monate
    } bezahlen, um es zurückzubekommen. Die Wiederherstellung kann einige Tage dauern.
azdrive-archive-restore-pending = Die Zahlung ist angekommen: „{ $drive }“ wird aus seiner Offline-Kopie zurückgeholt. Das kann einige Tage dauern; AzDrive öffnet es, sobald es zurück ist.
azdrive-archive-back = „{ $drive }“ ist wiederhergestellt und lässt sich wieder verwenden.
azdrive-archive-get-back = Laufwerk zurückholen
azdrive-archive-pay = Bezahlen und wiederherstellen
azdrive-archive-proving = Prüfe den Besitz von „{ $drive }“ …
azdrive-archive-proof-failed = Der Besitz von „{ $drive }“ ließ sich nicht nachweisen: { $why }
azdrive-archive-no-key-here = Dieser Computer hat keinen Schlüssel von „{ $drive }“. Den Wiederherstellungscode des Laufwerks eingeben, um den Besitz nachzuweisen.
azdrive-archive-no-key-at-all = Für „{ $drive }“ gibt es weder einen Wiederherstellungscode noch einen Geräteschlüssel, der den Besitz nachweist. Das Laufwerk kann nicht wiederhergestellt werden.
azdrive-archive-wrong-key = Dieser Schlüssel gehört nicht zu „{ $drive }“: Den Wiederherstellungscode dieses Laufwerks verwenden oder einen Computer, der es vor der Sperrung benutzt hat.
azdrive-archive-try-again = Der Nachweis für „{ $drive }“ hat zu lange gedauert. Erneut versuchen.
azdrive-archive-not-locked = „{ $drive }“ ist bereits entsperrt.
azdrive-archive-not-paid = Die Zahlung für „{ $drive }“ ist noch nicht angekommen. Sobald sie da ist, fordert AzDrive das Laufwerk erneut an.
azdrive-archive-other-tier = Diese Zahlung gilt für eine andere Größe als „{ $drive }“: Ein gesperrtes Laufwerk kommt in seiner eigenen Größe zurück; die Größe lässt sich ändern, sobald das Laufwerk zurück ist.
azdrive-archive-code-title = „{ $name }“ zurückholen
azdrive-archive-code-why = Dieses Laufwerk wurde gesperrt, weil es unbezahlt blieb. Azlin speichert weder Namen noch Adressen, daher beweist nur der Wiederherstellungscode des Laufwerks, dass es Ihnen gehört. Geben Sie ihn ein, und bezahlen Sie dann, um das Laufwerk zurückzubekommen.
azdrive-archive-sync-locked = Gesperrt seit { $locked }: Seine Dateien sind in einer Offline-Kopie, die hier bleiben
azdrive-archive-sync-restoring = Wird aus seiner Offline-Kopie wiederhergestellt
azdrive-unpaid-promise = { $grace } Tage nach dem Ende des bezahlten Zeitraums wird das Laufwerk schreibgeschützt. { $read_only } Tage danach (Tag { $lock }) wird es gesperrt und seine Dateien kommen in eine Offline-Kopie. Bezahlen holt sie zurück.
azdrive-usage-available = { $about ->
        [yes] etwa { $size } verfügbar
       *[no] { $size } verfügbar
    }
azdrive-usage-used = { $about ->
        [yes] etwa { $used } von { $quota } belegt (auf diesem Computer geschätzt)
       *[no] { $used } von { $quota } belegt
    }
azdrive-usage-original = die Dateien sind vor der Komprimierung { $size } groß
azdrive-usage-nearly-full = „{ $name }“ ist fast voll ({ $about ->
        [yes] etwa { $used } von { $quota } belegt, nach der Komprimierung gezählt, auf diesem Computer geschätzt
       *[no] { $used } von { $quota } belegt, nach der Komprimierung gezählt
    }): Speicherplatz freigeben{ $bigger ->
        [none] .
       *[other] { " " }oder auf { $bigger } umstellen (Verlängern, dann den Tarif wählen).
    }
azdrive-usage-full = „{ $name }“ ist voll ({ $about ->
        [yes] etwa { $used } von { $quota } belegt, nach der Komprimierung gezählt, auf diesem Computer geschätzt
       *[no] { $used } von { $quota } belegt, nach der Komprimierung gezählt
    }): Neue Dateien werden abgelehnt, bis Speicherplatz frei wird{ $bigger ->
        [none] .
       *[other] { " " }oder das Laufwerk auf { $bigger } umgestellt ist (Verlängern, dann den Tarif wählen).
    }

## Cash by post

azdrive-cash-waiting = Warte auf Ihren Brief. AzDrive sieht einmal am Tag nach.
azdrive-cash-bought = Azlin-Speicher{ $months ->
        [0] { "" }
        [one] { " " }für 1 Monat
       *[other] { " " }für { $months } Monate
    }
azdrive-cash-bought-tier = Azlin-Speicher, { $tier }{ $months ->
        [0] { "" }
        [one] { " " }für 1 Monat
       *[other] { " " }für { $months } Monate
    }
azdrive-cash-copy-title = Azlin-Barzahlung – Ihre Kopie
azdrive-cash-copy-subtitle = Bestellung { $checkout }, erstellt am { $made }.
azdrive-cash-copy-bought = Sie haben gekauft: { $bought }. Der Betrag: { $amount } ({ $words }).
azdrive-cash-copy-keep = Bewahren Sie diese Seite auf. AzDrive fügt Ihr Laufwerk hinzu, sobald das Geld angekommen ist.
azdrive-cash-copy-daily = Bargeld per Post braucht einige Tage. AzDrive prüft einmal am Tag und schickt keine Benachrichtigung: Sehen Sie in ein bis zwei Tagen wieder nach.
azdrive-cash-copy-lost = Falls dieser Computer verloren geht: Öffnen Sie AzDrive auf einem anderen Computer, wählen Sie Laufwerk hinzufügen > Code eingeben, und tippen Sie den Code unten ein oder scannen Sie seinen QR-Code.
azdrive-cash-copy-key = Der Abholcode ist der Schlüssel zum Laufwerk: Wer ihn hat, kann das Laufwerk hinzufügen. Bewahren Sie diese Seite wie einen Schlüssel auf, schicken Sie den Code nie jemandem und legen Sie ihn nie dem Bargeld bei.
azdrive-cash-copy-label = Abholcode
azdrive-cash-copy-qr = Derselbe Abholcode als QR-Code. Scannen Sie ihn mit der Kamera eines Telefons, und geben Sie den angezeigten Text in AzDrive ein.
azdrive-cash-slip-amount = Betrag: { $amount } – { $words }.
azdrive-cash-slip-envelope = Legen Sie diesen Zettel und genau { $amount } in bar in den Umschlag.
azdrive-cash-slip-send = Schicken Sie ihn an die Adresse oben. Azlin aktiviert die Bestellung, wenn der Brief angekommen ist; dieser Zettel enthält keinen Schlüssel zum Laufwerk.
azdrive-cash-slip-expires = Die Bestellung verfällt am { $day }, wenn bis dahin kein Brief angekommen ist.
azdrive-cash-slip-title = Azlin-Barzahlung – Zettel zum Versenden
azdrive-cash-slip-subtitle = Für die Bestellung { $checkout }, { $amount }, erstellt am { $made }.
azdrive-cash-slip-label = Aktivierungscode
azdrive-cash-slip-qr = Derselbe Aktivierungscode als QR-Code. Azlin scannt ihn, wenn Ihr Brief ankommt.
azdrive-cash-ended = Die Barzahlung ist beendet: { $why }.
azdrive-cash-no-token-server = Es ist kein Azlin-Server eingestellt, der nach dem Laufwerk gefragt werden kann: AzDrive mit --token-url starten oder AZLIN_TOKEN_URL setzen.
azdrive-cash-unreadable-code = AzDrive kann diesen Code nicht lesen ({ $detail }). Tippen Sie den Abholcode so ein, wie er auf Ihrer Kopie steht, oder scannen Sie seinen QR-Code.
azdrive-cash-print-open = Die Seite ist im PDF-Betrachter geöffnet. Drucken Sie sie von dort. AzDrive löscht diese Kopie beim nächsten Start.
azdrive-cash-both-pages = Beide Seiten speichern oder drucken. Die Kopie behalten; den Zettel mit genau { $amount } in bar an die Adresse darauf schicken.
azdrive-cash-claim-code-is = Ihr Abholcode (er steht auch auf Ihrer Kopie). Damit fügen Sie das Laufwerk auf einem anderen Computer hinzu:
azdrive-cash-save-copy = Kopie als PDF speichern…
azdrive-cash-print-copy = Kopie drucken…
azdrive-cash-save-slip = Zettel als PDF speichern…
azdrive-cash-print-slip = Zettel drucken…
azdrive-cash-your-copy = Ihre Kopie
azdrive-cash-the-slip = Zettel
azdrive-cash-orders = Barzahlungen

## Add a drive

azdrive-add-claim-code = Abholcode oder Beitrittscode
azdrive-add-loading-storage-tiers = Tarife werden geladen …
azdrive-add-loading-payment-options = Zahlungsarten werden geladen …
azdrive-add-paying-happens-payment-page = Sie bezahlen im Browser. Dieses Fenster wartet auf das Laufwerk.
azdrive-add-voucher-buys-new-drive = Ein Gutschein kauft ein neues Laufwerk mit dem Tarif, den er nennt, sonst mit dem Tarif, den Sie beim Speicherkauf gewählt haben.
azdrive-add-no-payment-method-app = Für dieses Land gibt es in dieser App keine Zahlungsart. Die Zahlungsseite öffnet sich im Browser.
azdrive-add-pay = Bezahlen mit
azdrive-add-name-card = Name auf der Karte
azdrive-add-choose-source-first = Zuerst eine Quelle wählen.
azdrive-add-azdrive-browses-source-does = Nur lesen: AzDrive kann diese Quelle nicht ändern.
azdrive-add-name = Name
azdrive-add-wait-step = Warten, bis der aktuelle Schritt fertig ist.
azdrive-add-back = Zurück
azdrive-add-title = Laufwerk hinzufügen
azdrive-add-buy-title = Speicher kaufen
azdrive-add-sources-title = Datenquelle verbinden
azdrive-add-claim-title = Code eingeben
azdrive-add-keys-again = Schlüssel von „{ $name }“ erneut eingeben
azdrive-add-connect = { $name } verbinden
azdrive-add-buy-detail = Azlin-Cloudspeicher ab 100 GB – der erste Monat ist kostenlos
azdrive-add-connect-title = Datenquelle verbinden
azdrive-add-connect-detail = S3, WebDAV, FTP, Google Drive, Dropbox, GitHub, Datenbanken …
azdrive-add-claim-button = Code eingeben
azdrive-add-claim-detail = Von einem anderen Computer oder für ein bar bezahltes Laufwerk
azdrive-add-connection-info = Passwörter, Token und Schlüssel bleiben im Schlüsselbund dieses Computers.
azdrive-add-country-info = Das Land bestimmt Währung, Preis, Steuern und Zahlungsarten. AzDrive speichert es nur auf diesem Computer.
azdrive-add-every-file-info = Dateien werden auf diesem Computer komprimiert und verschlüsselt, bevor sie hochgeladen werden. Es zählt nur die komprimierte Größe: Fotos (JPEG) brauchen etwa ein Fünftel weniger, Dokumente ein Fünftel bis zwei Fünftel weniger.
azdrive-add-drive-paid-cash-info = Der Abholcode steht auf Ihrer Kopie einer Barzahlung, einen Beitrittscode erstellt ein anderes Gerät mit dem Laufwerk. Nach einer Barzahlung prüft AzDrive einmal am Tag, ob das Geld angekommen ist. Bis zu drei Computer können einen Abholcode innerhalb von 30 Tagen nach der ersten Verwendung benutzen.
azdrive-add-pick-up = Laufwerk hinzufügen
azdrive-add-azlin-storage = Azlin-Cloudspeicher
azdrive-add-tiers-failed = Die Tarife konnten nicht geladen werden: { $why }
azdrive-add-try-again = Erneut versuchen
azdrive-add-price-on-request = Preis auf Anfrage
azdrive-add-pay-yearly = Jährlich bezahlen
azdrive-add-pay-yearly-saves = Jährlich bezahlen (spart { $percent } %)
azdrive-add-sold-by-the-year = Nur jährlich erhältlich.
azdrive-add-open-again = Seite erneut öffnen
azdrive-add-stop-waiting = Nicht mehr warten
azdrive-add-check-again = Erneut prüfen
azdrive-add-test-drive = Testlaufwerk erstellen
azdrive-add-have-voucher = Gutschein einlösen
azdrive-add-open-browser = Stattdessen im Browser öffnen
azdrive-add-test-connection = Verbindung testen
azdrive-add-tiers-not-loaded = Die Tarife sind noch nicht geladen.
azdrive-add-payment-provider = Zahlungsanbieter
azdrive-add-consent = Ich bitte Azlin, die Leistung jetzt zu beginnen. Wenn ich widerrufe, zahle ich für die bis dahin erbrachte Leistung.
azdrive-add-consent-name = Zustimmung zur Bestellung
azdrive-add-refund = Rückerstattung: { $page }
azdrive-add-pay-confirming = Bestätige die Zahlung.
azdrive-add-pay-details-first = Zuerst die Zahlungsdaten eingeben.
azdrive-add-sold-by = { $name } – verkauft von { $seller }
azdrive-add-more-sources = { $count } weitere Quellen brauchen einen Build von AzDrive mit OpenDAL oder den Datenbanktreibern.
azdrive-add-sign-in-waiting = Warte auf die Anmeldung im Browser …
azdrive-add-signing-in = Anmeldung läuft …
azdrive-add-signed-in = Bei { $provider } angemeldet. „Laufwerk hinzufügen“ speichert die Anmeldung im Schlüsselbund dieses Computers.
azdrive-add-sign-in-runs = Die Anmeldung läuft
azdrive-add-sign-in-again = Erneut bei { $provider } anmelden
azdrive-add-sign-in-to = Bei { $provider } anmelden
azdrive-add-testing = Teste die Verbindung …
azdrive-add-test-failed = Die Verbindung ist fehlgeschlagen: { $why }
azdrive-add-test-runs = Der Verbindungstest läuft.
azdrive-add-save-keys = Schlüssel speichern
azdrive-add-save-new = Hinzufügen
azdrive-add-choose-folder = Ordner auswählen
azdrive-add-choose-database = Datenbankdatei auswählen

## Add a drive: sign-in, buying, saving

azdrive-add-cannot-open-source = Diese App kann diese Quelle nicht öffnen.
azdrive-add-no-encryption = Diese Version von AzDrive kann keine Laufwerke verschlüsseln. Azlin-Laufwerke sind immer verschlüsselt, daher kann sie keine erstellen.
azdrive-add-sign-in-cancelled = Die Anmeldung wurde abgebrochen.
azdrive-add-sign-in-timed-out = Die Anmeldung hat zu lange gedauert. Erneut versuchen.
azdrive-add-sign-in-unsupported = Auf diesem Computer ist die Anmeldung nicht möglich: { $why }.
azdrive-add-sign-in-unfinished = Die Anmeldung wurde nicht abgeschlossen: { $why }.
azdrive-add-sign-in-token-failed = Die Anmeldung ist fehlgeschlagen, es kam kein Zugriffstoken: { $why }
azdrive-add-no-config-folder = Es gibt keinen Konfigurationsordner, in dem das Laufwerk gespeichert werden könnte.
azdrive-add-drive-with-session = „{ $name }“ wurde als Laufwerk hinzugefügt. Die Anmeldung ist im Schlüsselbund des Systems gespeichert.
azdrive-add-drive-ready = „{ $name }“ ist bereit. Es steht im Navigationsbereich.
azdrive-add-no-token-server = Es ist kein Azlin-Server eingestellt: AzDrive mit --token-url starten, AZLIN_TOKEN_URL setzen oder einen in den Endpunkten der gemeinsamen Azlin-Konfiguration nennen.
azdrive-add-choose-tier = Zuerst einen Tarif wählen.
azdrive-add-give-name = Dem Laufwerk einen Namen geben.
azdrive-add-creating-test-drive = Erstelle das Testlaufwerk…
azdrive-add-choose-payment = Zuerst wählen, wie bezahlt wird.
azdrive-add-picking-up = Laufwerk wird hinzugefügt…
azdrive-add-preparing-payment = Bereite die Zahlung vor…
azdrive-add-pay-page-not-shown = Die Zahlungsseite ist hier noch nicht geladen.
azdrive-add-no-server-or-tier = Azlin-Server oder Tarif fehlt
azdrive-add-open-pay-page = Diese Zahlungsseite im Browser öffnen: { $page }
azdrive-add-no-surface = der Azlin-Server hat keine Zahlungsart angeboten
azdrive-add-pay-not-prepared = Die Zahlung konnte nicht vorbereitet werden: { $why }
azdrive-add-pay-page-open = Die Zahlungsseite ist im Browser geöffnet. Das Laufwerk erscheint hier, sobald die Zahlung eingegangen ist.
azdrive-add-pay-page-open-yourself = Diese Zahlungsseite im Browser öffnen: { $page }. Das Laufwerk erscheint hier, sobald die Zahlung eingegangen ist.
azdrive-add-stopped-waiting-for = AzDrive wartet nicht mehr auf die Zahlung der Bestellung { $checkout }. Wenn Sie doch noch bezahlen, wird das Laufwerk hinzugefügt: AzDrive fragt im Hintergrund und beim nächsten Start nach.
azdrive-add-stopped-waiting = Warten beendet
azdrive-add-not-made = Das neue Laufwerk konnte nicht erstellt werden: { $why }
azdrive-add-unsaved = { $problem } Das Laufwerk funktioniert, bis AzDrive geschlossen wird; seine Sitzung liegt im Schlüsselbund.
azdrive-add-unsaved-again = { $problem } Das Laufwerk funktioniert, bis AzDrive geschlossen wird; seine Sitzung liegt im Schlüsselbund, und AzDrive fügt es beim nächsten Start erneut hinzu.
azdrive-add-checkout-dropped = AzDrive wartet nicht mehr auf die Bestellung { $checkout }: { $why }.
azdrive-add-checkout-taken-back = Bestellung { $checkout }: { $why }. Scheitert die Rückerstattung oder wird der Widerspruch gewonnen, wird das Laufwerk hier automatisch hinzugefügt. AzDrive fragt { $days } Tage lang einmal am Tag nach.
azdrive-add-picked-up = Code angenommen. AzDrive fragt jetzt nach dem Laufwerk, dann einmal am Tag, bis das Geld angekommen ist.
azdrive-add-claim-not-kept = Der Abholcode wurde nicht gespeichert: { $why }
azdrive-add-months-not-fetched = Die bezahlten Monate der Bestellung { $checkout } konnten nicht abgerufen werden: { $why }.
azdrive-add-months-stopped = Für die Bestellung { $checkout } kommen keine bezahlten Monate mehr ({ $why }). Geht die Zahlung doch noch durch oder wird ein Widerspruch gewonnen, fügt AzDrive sie automatisch hinzu. AzDrive fragt { $days } Tage lang einmal pro Woche nach.
azdrive-add-checkout-unfinished = AzDrive konnte die Bestellung { $checkout } im Schlüsselbund nicht als erledigt markieren ({ $why }). Beim nächsten Start fragt AzDrive erneut danach.
azdrive-receipt-not-kept = Der Beleg Ihrer Zahlung konnte auf diesem Computer nicht gespeichert werden: { $why }. Das Laufwerk ist bezahlt. Bewahren Sie Ihre Zahlungsbestätigung auf.
azdrive-add-options-failed = Die Zahlungsoptionen konnten nicht geladen werden: { $why }
azdrive-add-options-failed-short = Die Zahlungsoptionen sind noch nicht geladen. Erneut versuchen.
azdrive-add-options-missing = Der Azlin-Server hat keine Zahlungsoptionen geliefert. Gleich noch einmal versuchen.
azdrive-order-page-not-ours = Die Zahlungsseite gehört nicht zum Azlin-Server, deshalb wurde die Bestellung abgebrochen. Es wurde nichts abgebucht. Den Azlin-Server in den Einstellungen prüfen.
azdrive-order-price-changed = Der Preis hat sich während der Bestellung von { $shown } auf { $charged } geändert; die Bestellung wurde nicht ausgeführt. Die aktualisierten Preise prüfen und erneut bestellen.
azdrive-order-renewal-price = Diese Verlängerung kostet { $price }. Zum Zustimmen erneut bestellen.
azdrive-order-no-price = Für diese Bestellung gibt es noch keinen Preis, daher wurde nichts bestellt. Den Preis prüfen und erneut bestellen.
azdrive-order-changed = Der Bestellbetrag wich ab ({ $charged } statt { $shown }); die Bestellung wurde nicht ausgeführt. Die aktualisierten Preise prüfen und erneut bestellen.
azdrive-options-receipts = Belege
azdrive-options-receipts-show = Belege anzeigen
azdrive-receipts-title = Belege
azdrive-receipts-none = Auf diesem Computer sind noch keine Zahlungen gespeichert.
azdrive-receipts-unreadable = Die Liste der Zahlungen konnte nicht gelesen werden: { $why }
azdrive-receipts-row = { $date }: { $drive }, { $tier }, { $months ->
        [one] 1 Monat
       *[other] { $months } Monate
    } { $amount }
azdrive-receipts-save = Als PDF speichern
azdrive-receipt-title = Zahlungsbeleg
azdrive-receipt-subtitle = Azlin Storage
azdrive-receipt-note = Diese Seite nennt, was der Azlin-Server für diese Zahlung gebucht hat. Das ist keine Steuerberatung.
azdrive-receipt-no-sale = Der Azlin-Server hat für diese Zahlung keinen Verkauf gebucht, deshalb gibt es keinen Betrag.
azdrive-receipt-checkout = Bestellung
azdrive-receipt-drive = Laufwerk
azdrive-receipt-tier = Speicher
azdrive-receipt-months = Bezahlte Monate
azdrive-receipt-refund = Rückerstattung
azdrive-receipt-refund-says = Siehe { $to }
azdrive-refund-page = azlin.io/de/legal/refunds
azdrive-receipt-date = Datum
azdrive-receipt-service = Leistung
azdrive-receipt-amount = Bezahlter Betrag
azdrive-receipt-vat = Mehrwertsteuersatz
azdrive-receipt-vat-rate = { $rate } %
azdrive-receipt-country = Land
azdrive-receipt-method = Bezahlt mit
azdrive-receipt-document = Beleg
azdrive-receipt-kind-receipt = Zahlungsbeleg
azdrive-receipt-kind-small = Kleinbetragsrechnung
azdrive-receipt-eur = Betrag in Euro
azdrive-receipt-eur-rate = { $amount } zum Kurs ({ $source }) vom { $day }
azdrive-order-earlier-paid = Ihre frühere Bestellung ({ $checkout }) ist bereits bezahlt. Das Laufwerk kommt, sobald die Zahlung bestätigt ist. Eine zweite Bestellung wurde nicht aufgegeben.
azdrive-order-earlier-open = Die frühere Bestellung ({ $checkout }) ist noch offen, daher startet AzDrive keine weitere. Gleich noch einmal versuchen.
azdrive-order-no-room = { $waiting } Bestellungen sind noch offen. Zuerst bezahlen oder abbrechen.
azdrive-order-not-kept = Der Schlüsselbund hat die Bestellung nicht gespeichert ({ $why }), deshalb wurde sie nicht gesendet.
azdrive-order-lock-unread = Die Preisbindung des Laufwerks konnte nicht geprüft werden ({ $why }); es wurde keine Bestellung ausgelöst. Das Laufwerk öffnen und erneut versuchen.
azdrive-renew-lock-unread = Die Preisbindung des Laufwerks kann gerade nicht gelesen werden. Das Laufwerk öffnen und erneut versuchen.
azdrive-order-not-shown-paid = Die Bestellung { $checkout } ist bezahlt: Das Laufwerk kommt, sobald die Zahlung bestätigt ist.
azdrive-order-not-shown-open = Die Bestellung { $checkout } konnte nicht geschlossen werden. Wird sie noch bezahlt, kommt das Laufwerk trotzdem.
azdrive-grant-local-only = Die bezahlten Monate von { $drive } liegen nur auf diesem Computer: { $why }. Den Datenordner von AzDrive sichern, damit sie nicht verloren gehen.
azdrive-add-no-sign-in-waits = Keine Anmeldung wartet auf eine Antwort.
azdrive-add-buy-tier-price = { $quota } kaufen – { $price }
azdrive-add-buy-tier = { $quota } kaufen
azdrive-add-buy = Kaufen
azdrive-add-renew-tier-price = { $quota } verlängern – { $price }
azdrive-add-renew-tier = { $quota } verlängern
azdrive-add-move-tier = Auf { $quota } umstellen
azdrive-add-move-tier-price = Auf { $quota } umstellen – { $price }
azdrive-tier-wait = Benachrichtigen
azdrive-add-tier-closed = { $tier } ist zurzeit ausverkauft.
azdrive-renew = Verlängern
azdrive-renew-period-end = „{ $drive }“ ist bis { $at } bezahlt. Verlängern, um danach weiter darauf zu schreiben.
azdrive-renew-read-only = „{ $drive }“ wird am { $at } schreibgeschützt, wenn es nicht verlängert wird. Seine Dateien bleiben lesbar.
azdrive-renew-closing = „{ $drive }“ wird am { $at } gesperrt, wenn es nicht verlängert wird: Seine Dateien kommen dann in eine Offline-Kopie und erst nach Bezahlung zurück, was einige Tage dauern kann. Kopieren, was gebraucht wird, oder jetzt verlängern.
azdrive-months-renewed = { $months ->
        [one] 1 Monat wurde für „{ $drive }“ gekauft. Er wird eine Woche vor dem Ende des bezahlten Zeitraums hinzugefügt.
       *[other] { $months } Monate wurden für „{ $drive }“ gekauft. Jeder Monat wird eine Woche vor dem Ende des bezahlten Zeitraums hinzugefügt.
    }
azdrive-months-renewed-next-look = { $months ->
        [one] 1 Monat wurde für „{ $drive }“ gekauft. Er wird innerhalb weniger Stunden hinzugefügt.
       *[other] { $months } Monate wurden für „{ $drive }“ gekauft. Der erste wird innerhalb weniger Stunden hinzugefügt, jeder weitere eine Woche vor dem Ende des bezahlten Zeitraums.
    }
azdrive-tier-change-bought = Der neue Tarif für „{ $drive }“ ist bezahlt. Ein Upgrade gilt innerhalb weniger Stunden, ein Downgrade ab dem Ende des bezahlten Zeitraums.
azdrive-tier-change-waits = „{ $drive }“ wechselt am Ende des bezahlten Zeitraums in den kleineren Tarif, ab { $at }.
azdrive-tier-change-too-full = „{ $drive }“ passt noch nicht in den kleineren Tarif: Geben Sie zuerst { $free } frei. Der neue Tarif beginnt danach.
azdrive-tier-changed = „{ $drive }“ ist jetzt auf { $tier }{ $days ->
        [0] .
       *[other] ; die restliche bezahlte Zeit entspricht dort { $days } Tagen.
    }
azdrive-plan-cancel = Monatliche Zahlung kündigen
azdrive-plan-cancelled = Die monatliche Zahlung ist gekündigt: keine weiteren Zahlungen. Die bezahlten Monate bleiben.
azdrive-plan-not-cancelled = Der Monatsplan wurde nicht gekündigt: { $why }
azdrive-confirm-notice = Die Bank verlangt die Bestätigung der Monatszahlung für „{ $drive }“. Die Zahlung bestätigen, damit das Laufwerk bezahlt bleibt.
azdrive-confirm-warning = Die Monatszahlung für „{ $drive }“ ist nicht bestätigt. Die Bank verlangt die Bestätigung. Das Laufwerk wird am { $readonly } schreibgeschützt. Am { $locked } wird es gesperrt.
azdrive-confirm-alarm = „{ $drive }“ ist schreibgeschützt. Die Monatszahlung ist nicht bestätigt. Bestätigen, um wieder zu schreiben. Am { $locked } wird das Laufwerk gesperrt.
azdrive-confirm-locked = „{ $drive }“ ist gesperrt. Die Monatszahlung wurde nie bestätigt. Bestätigen, um zu bezahlen. Dann lässt sich das Laufwerk zurückholen.
azdrive-confirm-payment = Zahlung bestätigen
azdrive-confirm-opened = Die Seite der Bank ist im Browser geöffnet. Die Zahlung dort bestätigen und dann zurückkommen.
azdrive-confirm-not-opened = Die Seite konnte nicht geöffnet werden. „Zahlung bestätigen“ noch einmal versuchen.
azdrive-confirm-done = Die Zahlung für „{ $drive }“ ist bestätigt.
azdrive-confirm-notify = „{ $drive }“: Die Bank verlangt die Bestätigung der Monatszahlung.
azdrive-price-notice-new = Preishinweis von Azlin: Ab { $at } kostet Ihr Tarif { $tier } bei der nächsten Verlängerung { $price }. Vorher können Sie noch zum jetzigen Preis verlängern oder den Tarif beenden. { $note }
azdrive-price-notice-ends = Preishinweis von Azlin: Der Tarif { $tier } wird ab { $at } nicht mehr verkauft. Wählen Sie bei der nächsten Verlängerung einen anderen. { $note }
azdrive-tier-back = { $tier } ist wieder erhältlich.
azdrive-tier-waitlisted = AzDrive meldet sich, wenn { $tier } wieder erhältlich ist.
azdrive-tier-not-waitlisted = Die Benachrichtigung konnte nicht eingerichtet werden: { $why }
azdrive-notice-not-saved = Der Preishinweis konnte nicht auf dem Laufwerk gespeichert werden:
azdrive-country-ad = Andorra
azdrive-country-ae = Vereinigte Arabische Emirate
azdrive-country-af = Afghanistan
azdrive-country-ag = Antigua und Barbuda
azdrive-country-ai = Anguilla
azdrive-country-al = Albanien
azdrive-country-am = Armenien
azdrive-country-ao = Angola
azdrive-country-ar = Argentinien
azdrive-country-as = Amerikanisch-Samoa
azdrive-country-at = Österreich
azdrive-country-au = Australien
azdrive-country-aw = Aruba
azdrive-country-ax = Ålandinseln
azdrive-country-az = Aserbaidschan
azdrive-country-ba = Bosnien und Herzegowina
azdrive-country-bb = Barbados
azdrive-country-bd = Bangladesch
azdrive-country-be = Belgien
azdrive-country-bf = Burkina Faso
azdrive-country-bg = Bulgarien
azdrive-country-bh = Bahrain
azdrive-country-bi = Burundi
azdrive-country-bj = Benin
azdrive-country-bl = St. Barthélemy
azdrive-country-bm = Bermuda
azdrive-country-bn = Brunei Darussalam
azdrive-country-bo = Bolivien
azdrive-country-bq = Karibische Niederlande
azdrive-country-br = Brasilien
azdrive-country-bs = Bahamas
azdrive-country-bt = Bhutan
azdrive-country-bw = Botsuana
azdrive-country-bz = Belize
azdrive-country-ca = Kanada
azdrive-country-cc = Kokosinseln
azdrive-country-cd = Demokratische Republik Kongo
azdrive-country-cf = Zentralafrikanische Republik
azdrive-country-cg = Republik Kongo
azdrive-country-ch = Schweiz
azdrive-country-ci = Côte d'Ivoire
azdrive-country-ck = Cookinseln
azdrive-country-cl = Chile
azdrive-country-cm = Kamerun
azdrive-country-cn = China
azdrive-country-co = Kolumbien
azdrive-country-cr = Costa Rica
azdrive-country-cu = Kuba
azdrive-country-cv = Cabo Verde
azdrive-country-cw = Curaçao
azdrive-country-cx = Weihnachtsinsel
azdrive-country-cy = Zypern
azdrive-country-cz = Tschechien
azdrive-country-de = Deutschland
azdrive-country-dj = Dschibuti
azdrive-country-dk = Dänemark
azdrive-country-dm = Dominica
azdrive-country-do = Dominikanische Republik
azdrive-country-dz = Algerien
azdrive-country-ec = Ecuador
azdrive-country-ee = Estland
azdrive-country-eg = Ägypten
azdrive-country-eh = Westsahara
azdrive-country-er = Eritrea
azdrive-country-es = Spanien
azdrive-country-et = Äthiopien
azdrive-country-fi = Finnland
azdrive-country-fj = Fidschi
azdrive-country-fk = Falklandinseln
azdrive-country-fm = Mikronesien
azdrive-country-fo = Färöer
azdrive-country-fr = Frankreich
azdrive-country-ga = Gabun
azdrive-country-gb = Vereinigtes Königreich
azdrive-country-gd = Grenada
azdrive-country-ge = Georgien
azdrive-country-gf = Französisch-Guayana
azdrive-country-gg = Guernsey
azdrive-country-gh = Ghana
azdrive-country-gi = Gibraltar
azdrive-country-gl = Grönland
azdrive-country-gm = Gambia
azdrive-country-gn = Guinea
azdrive-country-gp = Guadeloupe
azdrive-country-gq = Äquatorialguinea
azdrive-country-gr = Griechenland
azdrive-country-gt = Guatemala
azdrive-country-gu = Guam
azdrive-country-gw = Guinea-Bissau
azdrive-country-gy = Guyana
azdrive-country-hk = Hongkong
azdrive-country-hn = Honduras
azdrive-country-hr = Kroatien
azdrive-country-ht = Haiti
azdrive-country-hu = Ungarn
azdrive-country-id = Indonesien
azdrive-country-ie = Irland
azdrive-country-il = Israel
azdrive-country-im = Isle of Man
azdrive-country-in = Indien
azdrive-country-io = Britisches Territorium im Indischen Ozean
azdrive-country-iq = Irak
azdrive-country-ir = Iran
azdrive-country-is = Island
azdrive-country-it = Italien
azdrive-country-je = Jersey
azdrive-country-jm = Jamaika
azdrive-country-jo = Jordanien
azdrive-country-jp = Japan
azdrive-country-ke = Kenia
azdrive-country-kg = Kirgisistan
azdrive-country-kh = Kambodscha
azdrive-country-ki = Kiribati
azdrive-country-km = Komoren
azdrive-country-kn = St. Kitts und Nevis
azdrive-country-kr = Südkorea
azdrive-country-kw = Kuwait
azdrive-country-ky = Kaimaninseln
azdrive-country-kz = Kasachstan
azdrive-country-la = Laos
azdrive-country-lb = Libanon
azdrive-country-lc = St. Lucia
azdrive-country-li = Liechtenstein
azdrive-country-lk = Sri Lanka
azdrive-country-lr = Liberia
azdrive-country-ls = Lesotho
azdrive-country-lt = Litauen
azdrive-country-lu = Luxemburg
azdrive-country-lv = Lettland
azdrive-country-ly = Libyen
azdrive-country-ma = Marokko
azdrive-country-mc = Monaco
azdrive-country-md = Republik Moldau
azdrive-country-me = Montenegro
azdrive-country-mf = St. Martin
azdrive-country-mg = Madagaskar
azdrive-country-mh = Marshallinseln
azdrive-country-mk = Nordmazedonien
azdrive-country-ml = Mali
azdrive-country-mm = Myanmar
azdrive-country-mn = Mongolei
azdrive-country-mo = Macau
azdrive-country-mp = Nördliche Marianen
azdrive-country-mq = Martinique
azdrive-country-mr = Mauretanien
azdrive-country-ms = Montserrat
azdrive-country-mt = Malta
azdrive-country-mu = Mauritius
azdrive-country-mv = Malediven
azdrive-country-mw = Malawi
azdrive-country-mx = Mexiko
azdrive-country-my = Malaysia
azdrive-country-mz = Mosambik
azdrive-country-na = Namibia
azdrive-country-nc = Neukaledonien
azdrive-country-ne = Niger
azdrive-country-nf = Norfolkinsel
azdrive-country-ng = Nigeria
azdrive-country-ni = Nicaragua
azdrive-country-nl = Niederlande
azdrive-country-no = Norwegen
azdrive-country-np = Nepal
azdrive-country-nr = Nauru
azdrive-country-nu = Niue
azdrive-country-nz = Neuseeland
azdrive-country-om = Oman
azdrive-country-pa = Panama
azdrive-country-pe = Peru
azdrive-country-pf = Französisch-Polynesien
azdrive-country-pg = Papua-Neuguinea
azdrive-country-ph = Philippinen
azdrive-country-pk = Pakistan
azdrive-country-pl = Polen
azdrive-country-pm = St. Pierre und Miquelon
azdrive-country-pn = Pitcairninseln
azdrive-country-pr = Puerto Rico
azdrive-country-ps = Palästinensische Gebiete
azdrive-country-pt = Portugal
azdrive-country-pw = Palau
azdrive-country-py = Paraguay
azdrive-country-qa = Katar
azdrive-country-re = Réunion
azdrive-country-ro = Rumänien
azdrive-country-rs = Serbien
azdrive-country-rw = Ruanda
azdrive-country-sa = Saudi-Arabien
azdrive-country-sb = Salomonen
azdrive-country-sc = Seychellen
azdrive-country-sd = Sudan
azdrive-country-se = Schweden
azdrive-country-sg = Singapur
azdrive-country-sh = St. Helena
azdrive-country-si = Slowenien
azdrive-country-sj = Spitzbergen und Jan Mayen
azdrive-country-sk = Slowakei
azdrive-country-sl = Sierra Leone
azdrive-country-sm = San Marino
azdrive-country-sn = Senegal
azdrive-country-so = Somalia
azdrive-country-sr = Suriname
azdrive-country-ss = Südsudan
azdrive-country-st = São Tomé und Príncipe
azdrive-country-sv = El Salvador
azdrive-country-sx = Sint Maarten
azdrive-country-sy = Syrien
azdrive-country-sz = Eswatini
azdrive-country-tc = Turks- und Caicosinseln
azdrive-country-td = Tschad
azdrive-country-tg = Togo
azdrive-country-th = Thailand
azdrive-country-tj = Tadschikistan
azdrive-country-tk = Tokelau
azdrive-country-tl = Timor-Leste
azdrive-country-tm = Turkmenistan
azdrive-country-tn = Tunesien
azdrive-country-to = Tonga
azdrive-country-tr = Türkei
azdrive-country-tt = Trinidad und Tobago
azdrive-country-tv = Tuvalu
azdrive-country-tw = Taiwan
azdrive-country-tz = Tansania
azdrive-country-ua = Ukraine
azdrive-country-ug = Uganda
azdrive-country-us = Vereinigte Staaten
azdrive-country-uy = Uruguay
azdrive-country-uz = Usbekistan
azdrive-country-va = Vatikanstadt
azdrive-country-vc = St. Vincent und die Grenadinen
azdrive-country-ve = Venezuela
azdrive-country-vg = Britische Jungferninseln
azdrive-country-vi = Amerikanische Jungferninseln
azdrive-country-vn = Vietnam
azdrive-country-vu = Vanuatu
azdrive-country-wf = Wallis und Futuna
azdrive-country-ws = Samoa
azdrive-country-xk = Kosovo
azdrive-country-ye = Jemen
azdrive-country-yt = Mayotte
azdrive-country-za = Südafrika
azdrive-country-zm = Sambia
azdrive-country-zw = Simbabwe
azdrive-add-no-sign-in-for = Eine Quelle vom Typ { $scheme } hat keine Anmeldung. Ihre Schlüssel im Formular eingeben.
azdrive-add-missing-client = Um sich bei { $provider } anzumelden, braucht AzDrive die dafür registrierte OAuth-Client-ID: { $variable } oder { $setting } in der gemeinsamen Azlin-Konfiguration (~/.azlin/config.json) setzen.
azdrive-add-no-refresh-token = { $provider } hat keine dauerhafte Anmeldung erlaubt, deshalb konnte das Laufwerk nicht angemeldet bleiben. Erneut anmelden und den Offlinezugriff erlauben.

## Recovery keys (the kit's lookup, a second kit, a key removed)

azdrive-keys-label-second-kit = weiterer Wiederherstellungscode
azdrive-keys-label-findable = Wiederherstellungscode (findet das Laufwerk auf einem neuen Computer)
azdrive-keys-none-known = Dieser Computer kennt die Wiederherstellungsschlüssel des Laufwerks noch nicht. Zuerst prüfen.
azdrive-keys-not-this-drives = Das ist kein Wiederherstellungscode dieses Laufwerks.
azdrive-keys-kit-what = Den Wiederherstellungscode aus dem Notfallkit des Laufwerks eingeben. AzDrive findet das Laufwerk allein anhand des Codes bei seinem Azlin-Server und sperrt es dann für diesen Computer: Die anderen Geräte des Laufwerks werden benachrichtigt und haben 48 Stunden Zeit, das zu stoppen.
azdrive-keys-find = Laufwerk suchen
azdrive-keys-kit-title = Laufwerk mit Notfallkit wiederherstellen
azdrive-keys-found-one = Der Code des Kits gehört zu diesem Laufwerk. Für diesen Computer sperren? Seine anderen Geräte werden benachrichtigt und können das innerhalb von 48 Stunden stoppen; danach gehört das Laufwerk diesem Computer.
azdrive-keys-found-several = Der Code des Kits gehört zu diesen Laufwerken. Eines für diesen Computer sperren?
azdrive-keys-found-title = Laufwerk zu diesem Kit
azdrive-keys-add-title = Weiterer Wiederherstellungscode für „{ $name }“
azdrive-keys-add-what = Ein zweites Notfallkit für einen anderen Ort: ein neuer Wiederherstellungscode, der das Laufwerk genauso öffnet wie der erste. Geben Sie einen Wiederherstellungscode ein, den das Laufwerk jetzt hat. Der neue wird dann einmal angezeigt, zum Aufschreiben.
azdrive-keys-add-button = Code erstellen
azdrive-keys-findable-title = Notfallkit von „{ $name }“ registrieren
azdrive-keys-findable-what = Auf einem neuen Computer findet das Notfallkit dieses Laufwerk nur, wenn der Code registriert ist. Geben Sie den Wiederherstellungscode ein, um ihn zu registrieren.
azdrive-keys-findable-button = Registrieren
azdrive-keys-remove-title = Wiederherstellungsschlüssel von „{ $name }“ entfernen
azdrive-keys-remove-what = „{ $label }“ kann das Laufwerk dann nicht mehr sperren. Zur Bestätigung einen Wiederherstellungscode des Laufwerks eingeben. Der letzte Schlüssel des Laufwerks lässt sich nicht entfernen.
azdrive-keys-a-code = Ein Wiederherstellungscode des Laufwerks
azdrive-keys-listed = Wiederherstellungsschlüssel beim Azlin-Server ({ $count }, abgerufen am { $day })
azdrive-keys-not-listed = Wiederherstellungsschlüssel beim Azlin-Server: noch nicht abgerufen
azdrive-keys-add-another = Weiteren Wiederherstellungscode hinzufügen…
azdrive-keys-from-before = früher hinzugefügt
azdrive-keys-added-on = hinzugefügt am { $day }
azdrive-keys-key-line = { $label } – { $added }
azdrive-keys-key-line-unverified = { $label } – { $added }, noch nicht bestätigt
azdrive-keys-remove-button = Entfernen…
azdrive-keys-findable-missing = Das Notfallkit ist nicht registriert: Ein neuer Computer findet dieses Laufwerk damit nicht.
azdrive-keys-make-findable = Notfallkit registrieren…
azdrive-keys-never-had = Laufwerk, das noch nie auf diesem Computer war:
azdrive-keys-recover-kit = Mit Notfallkit wiederherstellen…
azdrive-keys-recover-contacts = Mit Kontakten wiederherstellen…
azdrive-keys-recovering-until = { $drive } wird wiederhergestellt: Die Sperrung steht bis { $until } aus. Danach „Abschließen“ drücken, um das Laufwerk hier hinzuzufügen.
azdrive-keys-recovering = { $drive } wird wiederhergestellt: Die Sperrung steht aus. Danach „Abschließen“ drücken, um das Laufwerk hier hinzuzufügen.
azdrive-keys-finish = Abschließen
azdrive-keys-recovered-name = Wiederhergestelltes Laufwerk
azdrive-keys-no-azlin-server = In diesem AzDrive ist kein Azlin-Server eingestellt.
azdrive-keys-err-no-session = auf diesem Computer läuft keine Wiederherstellung
azdrive-keys-wrap-not-deleted = Der gespeicherte Wiederherstellungsschlüssel konnte nicht gelöscht werden ({ $why }), der Code bleibt also aktiv. Es wurde nichts geändert. Erneut versuchen.
azdrive-keys-drive-not-open = das Laufwerk ist auf diesem Computer nicht geöffnet
azdrive-keys-wrap-lost = Der Azlin-Server hat den Wiederherstellungsschlüssel nicht entfernt ({ $refused }). Die Kopie des Notfallkits in Ihrem Speicher war schon herausgenommen und ließ sich nicht zurücklegen ({ $why }). Der Code des Kits öffnet das Laufwerk nicht mehr: Erstellen Sie ein neues Kit.
azdrive-keys-left-title = Kopien von Wiederherstellungscodes noch vorhanden
azdrive-keys-left-first = Der Schlüssel ist entfernt, aber der erste Wiederherstellungscode des Laufwerks öffnet es noch: Seine Kopie im Speicher bleibt. Ein Schlüsselwechsel ersetzt sie.
azdrive-keys-left-copies = { $count ->
        [one] Eine Kopie eines Wiederherstellungscodes in Ihrem Speicher gehört
       *[other] { $count } Kopien von Wiederherstellungscodes in Ihrem Speicher gehören
    } zu keinem Schlüssel, den der Azlin-Server auflistet: aus einem alten Kit oder von einem früher entfernten Schlüssel. Wer einen solchen Code hat und auf Ihren Speicher zugreifen kann, kann das Laufwerk noch öffnen. Ein Schlüsselwechsel entfernt diese Kopien.
azdrive-keys-left-unreadable = Der Schlüssel ist entfernt. Ob im Speicher noch Kopien von Wiederherstellungscodes liegen, ließ sich nicht prüfen: { $why }
azdrive-keys-found-none = Zu diesem Code wurde kein Laufwerk gefunden. Ältere Versionen von AzDrive haben den Code eines Kits nicht registriert. Das lässt sich auf einem Computer mit dem Laufwerk nachholen: Optionen > Laufwerke > Notfallkit registrieren.
azdrive-keys-locked-down-title = Sperrung gestartet
azdrive-keys-locked-down-until = Die Sperrung mit dem Code des Kits steht bis { $until } aus. Die anderen Geräte des Laufwerks werden benachrichtigt und können sie stoppen. Danach das Laufwerk unter Optionen > Laufwerke > Abschließen hier hinzufügen und über „Mit Wiederherstellungscode entsperren“ öffnen.
azdrive-keys-locked-down-what = Die Sperrung mit dem Code des Kits steht aus. Die anderen Geräte des Laufwerks werden benachrichtigt und können sie stoppen. Danach das Laufwerk unter Optionen > Laufwerke > Abschließen hier hinzufügen und über „Mit Wiederherstellungscode entsperren“ öffnen.
azdrive-keys-finished = { $drive } gehört jetzt diesem Computer. Zum Öffnen im Menü des Laufwerks „Mit Wiederherstellungscode entsperren“ wählen und den Code des Kits eingeben.
azdrive-keys-not-finished = Die Wiederherstellung von { $drive } ist nicht abgeschlossen: { $why }
azdrive-keys-not-listed-why = Die Wiederherstellungsschlüssel konnten nicht abgerufen werden: { $why }
azdrive-keys-findable-now = Das Notfallkit findet dieses Laufwerk jetzt auf jedem Computer.
azdrive-keys-second-works = Der zweite Wiederherstellungscode funktioniert: Sein Kit getrennt vom ersten aufbewahren.
azdrive-keys-not-findable-yet = Ein Computer, der „{ $name }“ nie hatte, kann es mit dem Notfallkit noch nicht finden ({ $why }). Das Kit registrieren: Optionen > Laufwerke > Notfallkit registrieren.
azdrive-contacts-err-finds-no-drive = Der Wiederherstellungscode aus diesen Anteilen findet kein Laufwerk, weil er nie registriert wurde (das Laufwerk wurde mit einem älteren AzDrive eingerichtet). Auf einem Computer, der das Laufwerk anzeigt, über dessen Menü wiederherstellen.
azdrive-contacts-err-several-drives = Der Wiederherstellungscode aus diesen Anteilen gehört zu mehreren Laufwerken. Stattdessen über das Menü des Laufwerks wiederherstellen.
azdrive-contacts-recover-a-drive-title = Laufwerk mit Vertrauenskontakten wiederherstellen

## Buy storage: the payment's words (methods, providers, notices, prices)

azdrive-pay-method-sepa-debit = Lastschrift
azdrive-pay-method-card = Karte
azdrive-pay-method-apple-pay = Apple Pay
azdrive-pay-method-paypal = PayPal
azdrive-pay-method-wero = Wero
azdrive-pay-method-bank-transfer = Überweisung
azdrive-pay-method-voucher = Gutschein
azdrive-pay-method-cash = Bargeld per Post
azdrive-pay-method-google-pay = Google Pay
azdrive-pay-method-link = Link
azdrive-pay-method-amazon-pay = Amazon Pay
azdrive-pay-method-klarna = Klarna
azdrive-pay-method-us-bank-account = ACH-Lastschrift
azdrive-pay-method-bacs-debit = Bacs-Lastschrift
azdrive-pay-method-autogiro = Autogiro
azdrive-pay-method-betalingsservice = Betalingsservice
azdrive-pay-method-becs-debit = BECS-Lastschrift
azdrive-pay-method-becs-nz-debit = BECS-Lastschrift (Neuseeland)
azdrive-pay-method-pad-debit = Lastschrift (Kanada)
azdrive-pay-method-ideal = iDEAL
azdrive-pay-method-bancontact = Bancontact
azdrive-pay-method-eps = EPS
azdrive-pay-method-p24 = Przelewy24
azdrive-pay-method-blik = BLIK
azdrive-pay-method-twint = TWINT
azdrive-pay-method-swish = Swish
azdrive-pay-method-mobilepay = MobilePay
azdrive-pay-method-vipps = Vipps
azdrive-pay-method-mb-way = MB WAY
azdrive-pay-method-multibanco = Multibanco
azdrive-pay-method-bizum = Bizum
azdrive-pay-method-satispay = Satispay
azdrive-pay-method-revolut-pay = Revolut Pay
azdrive-pay-method-pay-by-bank = Pay by Bank
azdrive-pay-method-upi = UPI
azdrive-pay-method-pix = Pix
azdrive-pay-method-boleto = Boleto
azdrive-pay-method-alipay = Alipay
azdrive-pay-method-wechat-pay = WeChat Pay
azdrive-pay-method-kr-card = Koreanische Karte
azdrive-pay-method-kakao-pay = Kakao Pay
azdrive-pay-method-naver-pay = Naver Pay
azdrive-pay-method-payco = PAYCO
azdrive-pay-method-samsung-pay = Samsung Pay
azdrive-pay-method-konbini = Konbini
azdrive-pay-method-paypay = PayPay
azdrive-pay-method-oxxo = OXXO
azdrive-pay-method-paynow = PayNow
azdrive-pay-method-promptpay = PromptPay
azdrive-pay-method-fpx = FPX
azdrive-pay-method-grabpay = GrabPay
azdrive-pay-method-airtel-money = Airtel Money
azdrive-pay-method-au-pay = au PAY
azdrive-pay-method-capitec-pay = Capitec Pay
azdrive-pay-method-dana = DANA
azdrive-pay-method-efecty = Efecty
azdrive-pay-method-fawry = Fawry
azdrive-pay-method-gcash = GCash
azdrive-pay-method-khipu = Khipu
azdrive-pay-method-maya = Maya
azdrive-pay-method-mercado-pago = Mercado Pago
azdrive-pay-method-momo = MoMo
azdrive-pay-method-mpesa = M-PESA
azdrive-pay-method-nequi = Nequi
azdrive-pay-method-netbanking-in = Netbanking
azdrive-pay-method-ng-bank-transfer = Überweisung
azdrive-pay-method-opay = OPay
azdrive-pay-method-ovo = OVO
azdrive-pay-method-ozow = Ozow
azdrive-pay-method-pagoefectivo = PagoEfectivo
azdrive-pay-method-pay-easy = Pay-easy
azdrive-pay-method-pse = PSE
azdrive-pay-method-qris = QRIS
azdrive-pay-method-spei = SPEI
azdrive-pay-method-webpay = Webpay
azdrive-pay-method-yape = Yape
azdrive-pay-method-zalopay = ZaloPay
azdrive-pay-method-alipay-hk = AlipayHK
azdrive-pay-method-merpay = Merpay
azdrive-pay-method-paidy = Paidy
azdrive-pay-method-touch-n-go = Touch 'n Go eWallet
azdrive-pay-hint-phone-qr = Mit dem Handy scannen
azdrive-pay-hint-phone-push = In der App auf dem Handy bestätigen
azdrive-pay-hint-bank-app = Code aus der Banking-App
azdrive-pay-hint-bank-login = Öffnet die Website der Bank
azdrive-pay-hint-provider-login = Öffnet die Website von { $method }
azdrive-pay-hint-store-cash = Im Geschäft oder am Automaten bezahlen
azdrive-pay-hint-bank-transfer = Überweisung von der eigenen Bank
azdrive-pay-hint-post = Bargeld im Brief
azdrive-pay-hint-browser = Öffnet sich im Browser
azdrive-pay-note-anonymous = { $method } braucht weder Namen noch Konto noch E-Mail-Adresse.
azdrive-pay-note-identity-card = { $method }: Das Kartennetz erfährt: { $fields }.
azdrive-pay-note-identity-provider = { $method }: { $provider } fragt auf der eigenen Seite nach: { $fields }.
azdrive-pay-note-identity-app = { $method }: { $provider } braucht mit der Bestellung: { $fields }. AzDrive schickt die Angaben einmal mit und speichert sie nicht.
azdrive-pay-note-files = Die Dateien bleiben verschlüsselt und sind nicht mit der Zahlung verknüpft.
azdrive-pay-note-phone-qr = Einen QR-Code mit der App auf dem Handy scannen; die Zahlungsseite zeigt ihn.
azdrive-pay-note-phone-push = Die Zahlung in der App auf dem Handy bestätigen.
azdrive-pay-note-bank-app = Auf der Zahlungsseite einen Code aus der Banking-App eingeben.
azdrive-pay-note-bank-login = Auf der Website der Bank anmelden und dort die Zahlung bestätigen.
azdrive-pay-note-provider-login = Bei { $method } anmelden und dort die Zahlung bestätigen.
azdrive-pay-note-store-cash = Sie bekommen eine Referenz und bezahlen damit im Geschäft oder am Automaten. Das Laufwerk kommt, sobald das Geld da ist.
azdrive-pay-note-bank-transfer = Den Betrag von der eigenen Bank überweisen; das Laufwerk kommt, sobald das Geld da ist.
azdrive-pay-note-valid-minutes = Er gilt { $count } Minuten lang.
azdrive-pay-note-valid-hours = Er gilt { $count } Stunden lang.
azdrive-pay-note-valid-days = Er gilt { $count } Tage lang.
azdrive-pay-note-browser = Die Zahlung öffnet sich im Browser; das Laufwerk erscheint hier, sobald sie bestätigt ist.
azdrive-pay-note-converted = { $provider } zeigt den Preis in { $currency } und rechnet ihn um.
azdrive-pay-field-name = Name
azdrive-pay-field-email = E-Mail-Adresse
azdrive-pay-field-national-id = Ausweisnummer
azdrive-pay-field-phone = Telefonnummer
azdrive-pay-field-tax-id = Steuernummer
azdrive-pay-field-address = Postanschrift
azdrive-pay-payer-name = Name
azdrive-pay-payer-email = E-Mail-Adresse
azdrive-pay-payer-national-id = Ausweisnummer
azdrive-pay-payer-tax-id = Steuernummer
azdrive-pay-payer-phone = Telefonnummer
azdrive-pay-payer-heading = Angaben für { $provider }
azdrive-pay-notice-identity-incomplete = Diese Zahlungsart braucht zuerst: { $fields }. Die Angaben gehen einmal mit der Bestellung mit und werden nicht gespeichert.
azdrive-add-country-title = Wo wohnen Sie?
azdrive-add-country-search = Nach dem Land suchen
azdrive-add-country-none = Kein Land gefunden
azdrive-add-country-pick-first = Zuerst wählen, in welchem Land Sie wohnen.
azdrive-add-country-continue = Weiter
azdrive-add-country-line = Wohnsitz: { $country }
azdrive-add-country-change = Ändern
azdrive-add-vat-id = USt-IdNr., für Unternehmen
azdrive-add-vat-id-wrong = Das ist keine USt-IdNr. der EU
azdrive-pay-via = über { $provider }
azdrive-pay-via-sold-by = über { $provider } – verkauft von { $seller }
azdrive-pay-chip-card-fields = Kartenfelder von { $provider }
azdrive-pay-chip-debit-fields = Lastschriftfelder von { $provider }
azdrive-pay-chip-fields = Zahlungsfelder von { $provider }
azdrive-pay-chip-page = Zahlungsseite von { $provider }
azdrive-pay-notice-consent = Oben das Häkchen setzen, um zu bestellen: Der Dienst beginnt, sobald die Zahlung bestätigt ist.
azdrive-pay-notice-no-surface = Diese Zahlungsart kann auf diesem Computer nicht angezeigt werden. Eine andere wählen.
azdrive-pay-notice-blocked = Die Zahlungsseite wollte { $host } öffnen; das wurde blockiert. „Stattdessen im Browser öffnen“ verwenden, um im Browser weiterzumachen.
azdrive-pay-notice-left-for-browser = { $host } wird im Browser geöffnet: Die Zahlung dort abschließen.
azdrive-pay-notice-browser-opened = Die Zahlung im Browser abschließen ({ $host }). Das Laufwerk erscheint hier, sobald die Zahlung bestätigt ist – auch nach einem Neustart.
azdrive-pay-notice-try-another = Die Bestätigung der Zahlung ist dreimal fehlgeschlagen. Eine andere Zahlungsart versuchen.
azdrive-pay-notice-fields-incomplete = Zuerst die Zahlungsdaten ausfüllen.
azdrive-pay-notice-load-failed = Die Zahlungsseite von { $host } konnte nicht geladen werden. AzDrive versucht eine andere Methode.
azdrive-pay-notice-provider-unavailable = { $provider } ist nicht erreichbar. Eine andere Zahlungsart versuchen.
azdrive-pay-notice-cancelled = Zahlung abgebrochen; es wurde nichts abgebucht.
azdrive-pay-notice-settles-in-days = AzDrive fügt das Laufwerk hinzu, sobald Ihre Bank die Zahlung bestätigt. Bis dahin kann AzDrive geschlossen werden.
azdrive-pay-notice-stopped-waiting = Warten beendet. Geht die Zahlung doch noch durch, kommt das Laufwerk automatisch hinzu.
azdrive-pay-notice-declined = Die Zahlung ist nicht durchgegangen: { $why }
azdrive-pay-notice-no-browser = Diese Zahlung kann nicht im Browser geöffnet werden.
azdrive-pay-notice-surface-refused = Die Zahlung konnte nicht in den Browser verlegt werden: { $why }
azdrive-pay-notice-waiting-for-letter = Warte auf Ihren Brief. AzDrive prüft einmal am Tag und schickt keine Benachrichtigung: Sehen Sie in ein paar Tagen wieder nach.
azdrive-pay-notice-checking-earlier = Die letzte Bestellung wird vielleicht noch bezahlt: AzDrive fragt zuerst danach, damit Sie nicht doppelt bezahlen.
azdrive-pay-notice-earlier-paid = Die letzte Bestellung ist bezahlt: Das Laufwerk kommt, sobald die Zahlung bestätigt ist.
azdrive-pay-notice-earlier-open = Die letzte Bestellung ließ sich nicht schließen und wird vielleicht noch bezahlt. Dann kommt das Laufwerk. Versuchen Sie es gleich noch einmal mit einer neuen Bestellung.
azdrive-pay-price-incl-vat = { $amount }, inkl. { $rate } % MwSt. ({ $vat })
azdrive-pay-price-plus-vat = { $amount }, zzgl. { $rate } % MwSt. ({ $vat })
azdrive-pay-a-month = { $price } im Monat
azdrive-pay-a-year = { $price } im Jahr
azdrive-pay-for-months = { $price } für { $months ->
        [one] 1 Monat
       *[other] { $months } Monate
    }
azdrive-pay-what = { $quota }, { $months ->
    [one] 1 Monat
   *[other] { $months } Monate
 }
azdrive-pay-pay-amount = { $amount } bezahlen
azdrive-pay-no-payment = Innerhalb einer Stunde ist keine Zahlung eingegangen. Die Bestellung bleibt offen: Wenn Sie später bezahlen, wird das Laufwerk trotzdem hinzugefügt, spätestens beim nächsten Start.
azdrive-pay-no-payment-last = Innerhalb einer Stunde ist keine Zahlung eingegangen (zuletzt: { $last }). Die Bestellung bleibt offen: Wenn Sie später bezahlen, wird das Laufwerk trotzdem hinzugefügt, spätestens beim nächsten Start.
azdrive-pay-checkout-ended = Die Bestellung wurde beendet: { $why }.
azdrive-pay-taken-back = AzDrive behält die Bestellung: { $why }. Geht die Zahlung doch noch durch, wird das Laufwerk automatisch hinzugefügt. Sie können inzwischen neu bestellen.
azdrive-pay-other-window = Ein anderes AzDrive-Fenster hat diese Bestellung abgeschlossen.
azdrive-pay-checkouts-unread = Die offenen Bestellungen konnten nicht aus dem Schlüsselbund gelesen werden: { $why }
azdrive-pay-claims-no-server = Im Schlüsselbund liegen offene Bestellungen, aber es ist kein Azlin-Server eingestellt, um danach zu fragen.
azdrive-add-connection-ok-empty = Verbindung funktioniert. Die Quelle ist leer.
azdrive-add-connection-ok = Verbindung funktioniert
azdrive-add-checkout-only = Dieser Azlin-Server erstellt keine Testlaufwerke. Stattdessen „Kaufen“ verwenden.
azdrive-add-days-not-drive = Der Azlin-Server hat Verlängerungstage statt eines neuen Laufwerks geliefert.
azdrive-pay-err-no-surface = die Antwort enthält keine Zahlungsseite

## Why a name cannot be (DriveError::InvalidKey's reasons, by their English: l10n::named)

azdrive-reason-something-has-this-name-already = etwas anderes hat bereits diesen Namen
azdrive-reason-a-folder-is-copied-object-by-object = ein Ordner wird Objekt für Objekt kopiert
azdrive-reason-a-folder-has-this-name = ein Ordner hat diesen Namen
azdrive-reason-a-file-has-this-name = eine Datei hat diesen Namen
azdrive-reason-a-folder-cannot-move-into-itself = ein Ordner kann nicht in sich selbst verschoben werden
azdrive-reason-a-file-and-a-folder-cannot-trade-places = eine Datei und ein Ordner können nicht die Plätze tauschen
azdrive-reason-it-names-a-folder-not-a-file = er bezeichnet einen Ordner, keine Datei
azdrive-reason-it-is-a-folder = das ist ein Ordner
azdrive-reason-it-is-a-file = das ist eine Datei
azdrive-reason-it-has-no-usable-file-name = er ergibt keinen verwendbaren Dateinamen
azdrive-reason-it-is-not-empty-any-more-delete-it-instead = es ist nicht mehr leer; stattdessen löschen
azdrive-reason-it-is-the-drive-s-root = das ist das Stammverzeichnis des Laufwerks
azdrive-reason-it-is-the-drive-s-own-bookkeeping-azlin = das ist die eigene Verwaltung des Laufwerks (.azlin)
azdrive-reason-a-folder-name-ends-with = ein Ordnername endet auf /
azdrive-reason-two-shared-files-have-this-name = zwei freigegebene Dateien haben diesen Namen
azdrive-reason-a-grant-covers-a-folder-which-ends-with = eine Freigabe gilt für einen Ordner, der auf / endet
azdrive-reason-the-destination-folder-is-inside-the-folder-it-would-receive = der Zielordner liegt in dem Ordner, den er aufnehmen würde
azdrive-reason-the-destination-is-the-very-file-being-copied = das Ziel ist genau die Datei, die kopiert wird
azdrive-reason-it-is-empty = er ist leer
azdrive-reason-it-contains-a-nul-character = er enthält ein NUL-Zeichen
azdrive-reason-it-contains-a-backslash = er enthält einen umgekehrten Schrägstrich
azdrive-reason-it-is-an-absolute-path = das ist ein absoluter Pfad
azdrive-reason-it-has-an-empty-path-segment = er hat einen leeren Pfadabschnitt
azdrive-reason-it-has-a-segment = er hat einen Abschnitt „.“
azdrive-reason-it-climbs-out-of-its-folder = er führt aus seinem Ordner heraus („..“)

## Add a drive: the catalog's sources, fields and problems (by their English: l10n::named)

azdrive-field-folder = Ordner
azdrive-field-endpoint = Endpunkt
azdrive-field-region = Region
azdrive-field-bucket = Bucket
azdrive-field-access-key = Zugriffsschlüssel
azdrive-field-secret-key = Geheimer Schlüssel
azdrive-field-path-style-urls-self-hosted-servers = URLs im Pfadstil (selbst betriebene Server)
azdrive-field-service-account-key = Dienstkontoschlüssel
azdrive-field-public-bucket-no-credentials = Öffentlicher Bucket, ohne Anmeldung
azdrive-field-use-this-computer-s-google-login = Google-Anmeldung dieses Computers verwenden
azdrive-field-container = Container
azdrive-field-account-name = Kontoname
azdrive-field-account-key = Kontoschlüssel
azdrive-field-sas-token = SAS-Token
azdrive-field-file-system = Dateisystem
azdrive-field-share = Freigabe
azdrive-field-bucket-id = Bucket-ID
azdrive-field-key-id = Schlüssel-ID
azdrive-field-application-key = Anwendungsschlüssel
azdrive-field-token = Token
azdrive-field-access-key-id = Zugriffsschlüssel-ID
azdrive-field-access-key-secret = Geheimnis des Zugriffsschlüssels
azdrive-field-secret-id = Secret-ID
azdrive-field-secret-access-key = Geheimer Zugriffsschlüssel
azdrive-field-service = Dienst
azdrive-field-operator = Operator
azdrive-field-password = Passwort
azdrive-field-server-address = Serveradresse
azdrive-field-user-name = Benutzername
azdrive-field-bearer-token = Bearer-Token
azdrive-field-address = Adresse
azdrive-field-namenode-address = NameNode-Adresse
azdrive-field-delegation-token = Delegierungstoken
azdrive-field-refresh-token = Aktualisierungstoken
azdrive-field-oauth-client-id = OAuth-Client-ID
azdrive-field-oauth-client-secret = OAuth-Clientgeheimnis
azdrive-field-access-token = Zugriffstoken
azdrive-field-server = Server
azdrive-field-email = E-Mail
azdrive-field-application-password = Anwendungspasswort
azdrive-field-library = Bibliothek
azdrive-field-oauth-token = OAuth-Token
azdrive-field-owner = Besitzer
azdrive-field-repository = Repository
azdrive-field-branch = Branch
azdrive-field-read-write-token = Lese-/Schreibtoken
azdrive-field-workspace = Arbeitsbereich
azdrive-field-gateway = Gateway
azdrive-field-path = Pfad
azdrive-field-database-number = Datenbanknummer
azdrive-field-key-prefix = Schlüsselpräfix
azdrive-field-host = Host
azdrive-field-port = Port
azdrive-field-database = Datenbank
azdrive-field-user = Benutzer
azdrive-field-tls = TLS
azdrive-field-database-file = Datenbankdatei
azdrive-help-kept-in-the-system-keyring-only = Nur im Schlüsselbund des Systems gespeichert.
azdrive-help-the-service-account-s-json-key-base64-encoded = Der JSON-Schlüssel des Dienstkontos, Base64-codiert.
azdrive-help-instead-of-a-password = Anstelle eines Passworts.
azdrive-help-ftps-for-ftp-over-tls = ftps:// für FTP über TLS.
azdrive-help-from-the-service-s-oauth-consent-with-the-client-below = Aus der OAuth-Zustimmung des Dienstes, mit dem Client unten.
azdrive-help-instead-of-a-refresh-token-it-expires = Anstelle eines Aktualisierungstokens (es läuft ab).
azdrive-help-made-in-koofr-s-preferences-not-your-login-password = In den Einstellungen von Koofr erstellt, nicht das Anmeldepasswort.
azdrive-help-needed-for-private-repositories-and-to-write = Nötig für private Repositorys und zum Schreiben.
azdrive-help-rediss-for-tls-keys-with-in-them-show-as-folders = rediss:// für TLS. Schlüssel mit / darin erscheinen als Ordner.
azdrive-help-verify-full-checks-the-server-s-certificate-and-name-require-encrypts-without-checking-it-prefer-falls-back-to-no-encryption = verify-full prüft Zertifikat und Namen des Servers; require verschlüsselt ohne Prüfung; prefer fällt auf unverschlüsselt zurück.
azdrive-help-verify-identity-checks-the-server-s-certificate-and-name-required-encrypts-without-checking-it-preferred-falls-back-to-no-encryption = verify-identity prüft Zertifikat und Namen des Servers; required verschlüsselt ohne Prüfung; preferred fällt auf unverschlüsselt zurück.
azdrive-placeholder-the-whole-source = / (die ganze Quelle)
azdrive-summary-any-s3-compatible-storage = Jeder S3-kompatible Speicher
azdrive-summary-a-bucket-with-a-service-account-s-key = Ein Bucket mit dem Schlüssel eines Dienstkontos
azdrive-summary-a-container-of-a-storage-account = Ein Container eines Speicherkontos
azdrive-summary-a-file-system-of-a-storage-account = Ein Dateisystem eines Speicherkontos
azdrive-summary-a-file-share-of-a-storage-account = Eine Dateifreigabe eines Speicherkontos
azdrive-summary-b2-s-own-api-its-s3-api-s3-compatible-storage = Die eigene API von B2 (ihre S3-API: S3-kompatibler Speicher)
azdrive-summary-a-container-with-a-token = Ein Container, mit einem Token
azdrive-summary-object-storage-service = Object Storage Service
azdrive-summary-cloud-object-storage = Cloud Object Storage
azdrive-summary-upyun-storage = Upyun-Speicher
azdrive-summary-a-folder-a-mounted-nas-share-an-external-disk = Ein Ordner, eine eingebundene NAS-Freigabe, ein externer Datenträger
azdrive-summary-nextcloud-owncloud-synology-qnap-any-webdav-server = Nextcloud, ownCloud, Synology, QNAP, jeder WebDAV-Server
azdrive-summary-a-nas-or-a-server-over-ftp = Ein NAS oder ein Server über FTP
azdrive-summary-files-of-a-website-read-only = Dateien einer Website (schreibgeschützt)
azdrive-summary-hdfs-through-its-rest-api = HDFS über seine REST-API
azdrive-summary-my-drive-with-an-oauth-token = „Meine Ablage“, mit einem OAuth-Token
azdrive-summary-your-dropbox-with-an-oauth-token = Dropbox, mit einem OAuth-Token
azdrive-summary-your-onedrive-with-an-oauth-token = OneDrive, mit einem OAuth-Token
azdrive-summary-koofr-with-an-application-password = Koofr mit einem Anwendungspasswort
azdrive-summary-pcloud-api-pcloud-com-eapi-pcloud-com-in-europe = pCloud (api.pcloud.com, eapi.pcloud.com in Europa)
azdrive-summary-a-library-of-a-seafile-server = Eine Bibliothek eines Seafile-Servers
azdrive-summary-yandex-disk-with-an-oauth-token = Yandex Disk mit einem OAuth-Token
azdrive-summary-a-repository-s-files = Die Dateien eines Repositorys
azdrive-summary-a-branch-of-a-lakefs-repository = Ein Branch eines lakeFS-Repositorys
azdrive-summary-a-vercel-blob-store = Ein Vercel-Blob-Speicher
azdrive-summary-the-databricks-file-system = Das Databricks-Dateisystem
azdrive-summary-content-on-ipfs-through-a-gateway-read-only = Inhalte im IPFS über ein Gateway (schreibgeschützt)
azdrive-summary-its-tables-as-folders-every-row-a-file = Seine Tabellen als Ordner, jede Zeile eine Datei
azdrive-summary-its-keys-as-files = Seine Schlüssel als Dateien
azdrive-service-s3-compatible-storage = S3-kompatibler Speicher
azdrive-service-folder-on-this-computer = Ordner auf diesem Computer
azdrive-service-web-server = Webserver
azdrive-service-github-repository = GitHub-Repository
azdrive-service-sqlite-file = SQLite-Datei
azdrive-group-cloud-object-storage = Cloud-Objektspeicher
azdrive-group-network-nas = Netzwerk & NAS
azdrive-group-consumer-clouds = Cloud-Speicherdienste
azdrive-group-developer = Entwicklung
azdrive-group-databases-key-value = Datenbanken & Key-Value
azdrive-form-optional = { $field } (optional)
azdrive-form-required = „{ $field }“ ist erforderlich.
azdrive-form-not-an-address = „{ $field }“ muss eine vollständige Adresse sein, etwa { $scheme }://...
azdrive-form-not-a-number = „{ $field }“ muss eine Zahl sein.
azdrive-form-not-on-off = „{ $field }“ muss ein- oder ausgeschaltet sein.
azdrive-form-not-one-of = „{ $field }“ muss eines davon sein: { $words }.
azdrive-form-wrong-scheme = „{ $field }“ muss mit { $schemes } beginnen.
azdrive-form-address-has-login = „{ $field }“ darf keinen Benutzernamen und kein Passwort enthalten. Beides in die Felder dafür eintragen.
azdrive-form-sends-in-clear = „{ $field }“ würde das Passwort unverschlüsselt über das Internet senden: Die sichere Adresse verwenden (https://, ftps://, rediss://). Für einen Server im eigenen Netz ist auch die einfache erlaubt.
azdrive-form-no-credential = „{ $field }“ oder eine andere Anmeldung ist nötig: Sonst würde der Dienst die Anmeldedaten verwenden, die dieser Computer gerade hat.
azdrive-form-not-a-key = „{ $field }“ ist nicht der Schlüssel, den der Dienst ausgibt (sein JSON-Text oder dieser Text in Base64).
azdrive-source-row-limit = Angezeigte Zeilen je Tabelle (höchstens)
azdrive-kind-local-disk = Lokaler Datenträger
azdrive-kind-azlin = Azlin-Cloudlaufwerk
azdrive-kind-s3-bucket = S3-Bucket
azdrive-kind-database = { $engine }-Datenbank
azdrive-add-choose-path = Auswählen…

## Buy storage: cash by post beside the payment page

azdrive-add-no-cash = Dieser Azlin-Server akzeptiert kein Bargeld per Post.
azdrive-add-pay-cash = Mit Bargeld per Post bezahlen…

## The last sweep: the home folder, a session not kept, a preview's cut, a drive's metadata

azdrive-home-drive = Persönlicher Ordner
azdrive-session-not-saved = Die neue Anmeldung von „{ $name }“ konnte nicht im Schlüsselbund gespeichert werden: { $why }. Sie gilt, bis AzDrive geschlossen wird. Danach muss das Laufwerk erneut hinzugefügt werden.
azdrive-meta-location = Ort
azdrive-meta-created = Erstellt
azdrive-meta-read-only = Schreibgeschützt
azdrive-meta-storage-class = Speicherklasse
azdrive-meta-encryption = Verschlüsselung
azdrive-meta-version = Version
azdrive-meta-redirect = Weiterleitung
azdrive-meta-source = Quelle
azdrive-meta-content-type = Inhaltstyp
azdrive-meta-content-encoding = Inhaltscodierung
azdrive-meta-cache-control = Cache-Steuerung
azdrive-meta-database = Datenbank
azdrive-meta-engine = Datenbanksystem
azdrive-meta-table = Tabelle
azdrive-meta-row-limit = Zeilengrenze
azdrive-meta-yes = Ja
azdrive-meta-no = Nein

## The navigation pane's pies (no status bar) and the sync popover

azdrive-pie-no-sync = Keine Synchronisierung
azdrive-pie-space-unknown = Platz noch unbekannt
azdrive-pie-space-nearly-full = Das Laufwerk ist fast voll.
azdrive-pie-space-full = Das Laufwerk ist voll.
azdrive-pie-show-transfers = Übertragungen
azdrive-sync-detail-up-to-date = Jede Datei des Laufwerks ist hier und in der Cloud gleich.
azdrive-sync-detail-syncing = Änderungen dieses Computers werden hochgeladen.

## Location tabs (Ctrl+T, Ctrl+W, Ctrl+Tab, Ctrl+1 to Ctrl+9, the tab overview)

azdrive-loctabs-title = Tabs
azdrive-loctab-new = Neuer Tab
azdrive-loctab-close = Tab schließen
azdrive-loctab-opened = Neuer Tab: { $place }
azdrive-loctab-last = Das ist der einzige Tab.
azdrive-loctab-search = Suche: { $text }
azdrive-loctabs-hint = ⌃T neuer Tab · ⌃W schließen · ⌃Tab nächster · ⌃1-9 springen
azdrive-loctabs-count = { $count ->
        [one] Ein Tab
       *[other] { $count } Tabs
    }
azdrive-menu-open-in-new-tab = In neuem Tab öffnen

## The search view (behaviour B): its bar, its empty states, its results' folders

azdrive-scope-folder = Dieser Ordner
azdrive-scope-drive = Dieses Laufwerk
azdrive-scope-all = Alle Laufwerke
azdrive-find-type-to-search = Tippen, um Namen und Inhalte der Dateien zu durchsuchen.
azdrive-find-did-you-mean = Meinten Sie „{ $word }“?
azdrive-find-search-everywhere = Alle Laufwerke durchsuchen
azdrive-find-search-contents = Auch Dateiinhalte durchsuchen
azdrive-find-clear-filters = Filter zurücksetzen
azdrive-find-group-count = { $count ->
        [one] ein Element
       *[other] { $count } Elemente
    }

## Quick Look

azdrive-shortcut-quick-look = Übersicht

# Die Dateiauswahl anderer Apps (--pick)
azdrive-why-picking = Nicht verfügbar, solange Sie eine Datei für eine andere App wählen.
azdrive-pick-title-open = Öffnen
azdrive-pick-title-folder = Ordner auswählen
azdrive-pick-title-save = Speichern unter
azdrive-pick-file-name = Dateiname:
azdrive-pick-type = Dateityp
azdrive-pick-all-files = Alle Dateien
azdrive-pick-open = Öffnen
azdrive-pick-save = Speichern
azdrive-pick-select-folder = Ordner auswählen
azdrive-pick-cancel = Abbrechen
azdrive-pick-replace-title = Datei ersetzen?
azdrive-pick-replace-button = Ersetzen
azdrive-pick-name-needed = Einen Namen für die Datei eingeben.
azdrive-pick-local-only = Eine Datei auf diesem Computer wählen.
azdrive-pick-cloud-only = Eine Datei auf einem Cloud-Laufwerk wählen.
azdrive-pick-fetching = Lade die Datei herunter…
azdrive-pick-fetch-failed = Die Datei konnte nicht heruntergeladen werden.
azdrive-pick-drive-closed = Das Laufwerk konnte nicht geöffnet werden.

## Der git-Chip am Ende der Adresszeile und sein Schnellwechsler
azdrive-git-chip-detached = { $id } (losgelöst)
azdrive-git-chip-unreadable = git ?
azdrive-git-tip-branch = Dieser Ordner liegt in einem git-Repository, auf dem Branch { $branch }.
azdrive-git-tip-unborn = Dieser Ordner liegt in einem neuen git-Repository; sein Branch { $branch } hat noch keine Commits.
azdrive-git-tip-detached = Dieser Ordner liegt in einem git-Repository beim Commit { $id }, auf keinem Branch (ein losgelöster HEAD).
azdrive-git-tip-bare = Bare-Git-Repository auf { $branch }, ohne Arbeitsverzeichnis.
azdrive-git-tip-linked = Es ist ein verknüpfter Worktree eines anderen Repositorys.
azdrive-git-tip-clean = Alles ist committet
azdrive-git-tip-dirty = Noch nicht committet: { $changed ->
        [0] keine geänderten Dateien
        [one] eine geänderte Datei
       *[other] { $changed } geänderte Dateien
    } und { $untracked ->
        [0] keine neuen Dateien
        [one] eine neue Datei
       *[other] { $untracked } neue Dateien
    }.
azdrive-git-tip-too-big = Dieses Repository ist zu groß, um es schnell auf nicht committete Änderungen zu prüfen; AzDrive zeigt sie deshalb nicht.
azdrive-git-tip-timed-out = Die Prüfung auf nicht committete Änderungen hat zu lange gedauert; AzDrive zeigt sie deshalb nicht.
azdrive-git-tip-scan-failed = AzDrive konnte nicht auf nicht committete Änderungen prüfen: { $detail }
azdrive-git-tip-upstream = Verglichen mit { $upstream }: { $ahead } Commits voraus und { $behind } zurück.
azdrive-git-tip-upstream-capped = Verglichen mit { $upstream }: mindestens { $ahead } Commits voraus und { $behind } zurück.
azdrive-git-tip-click = Klicken, um zu einem anderen Branch zu wechseln ({ $keys }).
azdrive-git-tip-unreadable = Dieser Ordner liegt in einem git-Repository, das AzDrive nicht lesen kann: { $detail }
azdrive-git-no-repository = Dieser Ordner liegt in keinem git-Repository.
azdrive-git-none-synced = Dieser Ordner wird mit einem Laufwerk synchronisiert. Seine git-Einstellungen können deshalb von anderen stammen und ein Programm starten. AzDrive führt git hier nicht aus. /status zeigt den Branch und die Änderungen.
azdrive-git-no-hooks = git läuft hier ohne Hooks, zum Beispiel pre-commit. Mit „Im Terminal öffnen“ laufen sie mit.
azdrive-git-none-another-folder = Öffnen Sie den anderen Ordner zuerst mit /go und führen Sie git dann dort aus.
azdrive-git-none-inside = In diesem Repository liegt ein weiteres, dessen eigene git-Einstellungen ein Programm starten können. AzDrive führt getippte git-Befehle hier nicht aus.
azdrive-git-none-settings = AzDrive führt git hier nicht aus: { $why }
azdrive-git-switcher-title = Branch wechseln
azdrive-git-switcher-filter = Branches filtern
azdrive-git-switcher-info = Zuerst steht der aktuelle Branch, dann die mit den neuesten Commits. Zum Filtern tippen, mit den Pfeiltasten wählen und mit der Eingabetaste wechseln. AzDrive prüft vorher Ihre nicht committeten Änderungen und überschreibt sie nie.
azdrive-git-switcher-loading = Lese die Branches…
azdrive-git-switcher-failed = Die Branches konnten nicht gelesen werden: { $detail }
azdrive-git-switcher-none = Kein Branch passt zur Eingabe.
azdrive-git-switcher-current = aktuell
azdrive-git-switcher-keys = ↑ ↓ wählen · ↩ wechseln · esc schließen
azdrive-git-row-tip = Zu { $branch } wechseln
azdrive-git-row-current-tip = Aktueller Branch: { $branch }
azdrive-git-changes = { $changed ->
        [0] keine geänderten Dateien
        [one] eine geänderte Datei
       *[other] { $changed } geänderte Dateien
    } und { $untracked ->
        [0] keine neuen Dateien
        [one] eine neue Datei
       *[other] { $untracked } neue Dateien
    }
azdrive-git-switch-checking = Prüfe nicht committete Änderungen vor dem Wechsel zu { $branch }…
azdrive-git-switch-carry = Dieser Ordner hat nicht committete Änderungen ({ $changes }). Die geänderten Dateien sind auf { $branch } gleich, deshalb behält git Ihre Änderungen beim Wechsel.
azdrive-git-carry = Trotzdem wechseln (Änderungen mitnehmen)
azdrive-git-carry-tip = Führt git switch { $branch } aus und behält nicht committete Änderungen
azdrive-git-switch-blocked = Die nicht committeten Änderungen an { $files } sind auf { $branch } anders. Ein Wechsel würde sie überschreiben, deshalb wechselt AzDrive nicht. Zuerst committen oder stashen.
azdrive-git-switch-blocked-more = { $count ->
        [one] einer weiteren Datei
       *[other] { $count } weiteren Dateien
    }
azdrive-git-switch-unknown = AzDrive konnte die nicht committeten Änderungen nicht prüfen ({ $why }) und wechselt deshalb nicht. Wenn git entscheiden soll, git switch { $branch } selbst in der Befehlszeile ausführen.
azdrive-git-why-too-big = das Repository ist zu groß
azdrive-git-why-timed-out = es hat zu lange gedauert
azdrive-git-switch-gone = Den Branch { $branch } gibt es nicht mehr. Die Liste schließen und erneut öffnen, um sie zu aktualisieren.
azdrive-git-switch-bare = Ein Bare-Repository hat kein Arbeitsverzeichnis, daher gibt es nichts zu wechseln.
azdrive-git-switch-failed = Die Prüfung vor dem Wechsel ist fehlgeschlagen: { $detail }
azdrive-git-show-changes = Änderungen zeigen
azdrive-git-show-changes-tip = Geänderte Dateien auflisten
azdrive-git-back = Zurück
azdrive-git-back-tip = Zurück zu den Branches

## Die Befehlszeile am Fuß eines Ordners
azdrive-cli-info = Beim Tippen werden der aktuelle Ordner und seine Unterordner durchsucht. Mit / am Anfang wird die Eingabe ein Befehl (/ listet alle Befehle auf, /help erklärt sie). /go <Pfad> öffnet einen Ordner, /sh <Befehl> führt einen Befehl in der eigenen Login-Shell aus. Die Ausgabe erscheint über der Leiste. Strg+C bricht einen laufenden Befehl ab, die Pfeiltasten blättern im Verlauf, und Strg+F (Cmd+F auf dem Mac) setzt den Fokus in die Leiste. Programme wie vim oder less brauchen den ganzen Bildschirm: Dafür „Im Terminal öffnen“ verwenden.
azdrive-bar-go = Ordner öffnen
azdrive-bar-sh = Befehl in der Shell ausführen
azdrive-bar-undo = Rückgängig
azdrive-bar-exit = Fenster schließen
azdrive-bar-search-all = Alle Laufwerke durchsuchen
azdrive-bar-scope-folder = Diesen Ordner durchsuchen
azdrive-bar-scope-drive = Dieses Laufwerk durchsuchen
azdrive-bar-scope-all = Alle Laufwerke durchsuchen
azdrive-bar-path-hint = Ein Pfad oder ein Programm braucht einen Befehl davor: /go <Pfad> geht zu einem Ordner, /sh <Befehl> führt einen Befehl in der Shell aus.
azdrive-cli-stop = Abbrechen
azdrive-cli-stop-tip = Befehl abbrechen (Strg+C); erneut klicken, um Beenden zu erzwingen
azdrive-cli-show-output = Ausgabe zeigen
azdrive-cli-hide-output = Ausgabe ausblenden
azdrive-cli-output-tip = Ausgabe des letzten Befehls zeigen oder ausblenden
azdrive-cli-why-no-output = Es lief noch kein Befehl.
azdrive-cli-open-terminal = Im Terminal öffnen
azdrive-cli-open-terminal-tip = Terminal in diesem Ordner öffnen
azdrive-cli-dismiss = Schließen
azdrive-cli-dismiss-tip = Schließen
azdrive-cli-output = Ausgabe des Befehls
azdrive-cli-typing-info = Der Befehl läuft noch. Um eine Frage von ihm zu beantworten, in seine Ausgabe klicken und dort tippen. Strg+C bricht ihn ab.
azdrive-cli-running = Läuft…
azdrive-cli-done = Fertig
azdrive-cli-exit-code = Beendet mit Code { $code }
azdrive-cli-ended = Beendet
azdrive-cli-stopped = Abgebrochen
azdrive-cli-busy = Ein Befehl läuft noch. Warten, bis er fertig ist, oder ihn mit Strg+C abbrechen.
azdrive-cli-needs-terminal = { $program } braucht den ganzen Bildschirm und damit ein echtes Terminal. Mit „Im Terminal öffnen“ eins in diesem Ordner öffnen.
azdrive-cli-spawn-failed = Der Befehl konnte nicht gestartet werden: { $detail }
azdrive-cli-why-cloud = Befehle laufen in Ordnern auf diesem Computer, und dieser Ordner liegt in einem Cloud-Laufwerk.
azdrive-cli-why-no-folder = Einen Ordner auf diesem Computer öffnen, um darin Befehle auszuführen.
azdrive-cli-cd-no-home = Es gibt keinen Benutzerordner.
azdrive-cli-cd-missing = Es gibt keinen Ordner { $folder }.
azdrive-cli-cd-outside = { $folder } liegt in keinem Laufwerk dieses Computers, das AzDrive zeigt. Den Ordner als Laufwerk hinzufügen, um dorthin zu gehen.
azdrive-cli-action-status = Zeigt die Synchronisierung, den Branch und die nicht committeten Änderungen.
azdrive-cli-action-log = Zeigt die letzten 30 Commits als Graph.
azdrive-cli-action-git = Führt git mit dem aus, was dahinter getippt wird, ohne Hooks.
azdrive-cli-action-switch = Öffnet die Liste der Branches, gefiltert nach der Eingabe.
azdrive-cli-action-clear = Ausgabe leeren
azdrive-cli-action-terminal = Öffnet das Terminal des Systems in diesem Ordner.

## Der Rahmen: Seitenleiste, Ort, Vorschau, Befehlszeile (die Seitenleisten-Familie)
azdrive-pie-sync-label = Synchronisierung
azdrive-pie-space-label = Speicher
azdrive-side-help = Hilfe
azdrive-location-placeholder = Suchen oder Pfad eingeben
azdrive-group-navigate = Navigieren
azdrive-ribbon-back = Zurück
azdrive-ribbon-forward = Vor
azdrive-ribbon-up = Nach oben
azdrive-why-no-back = Kein vorheriger Ordner im Verlauf.
azdrive-why-no-forward = Kein nächster Ordner im Verlauf.
azdrive-why-no-up = Das ist die oberste Ebene: darüber liegt kein Ordner.
azdrive-preview-title = Vorschau
azdrive-preview-details = Details zum Element
azdrive-sheet-preview = Vorschau
azdrive-sheet-trash = In den Papierkorb verschieben
azdrive-sync-state-error-short = Nicht synchronisiert
azdrive-sheet-share = Teilen
azdrive-share-unavailable = Dieses Gerät kann keine Dateien an andere Apps weitergeben.
azdrive-share-not-shown = Die Datei konnte nicht geteilt werden: { $why }
azdrive-preview-cut-banner = Nur der Anfang der Datei wird gezeigt
azdrive-preview-cut-detail = Die Datei ist { $size } groß. Öffnen, um sie ganz zu lesen.

## The repository's page (the forge's views of the open folder's remote)
azdrive-forge-open = Repository
azdrive-forge-open-tip = Dateien, Commits, Issues, Pull Requests und Läufe zeigen
azdrive-forge-tab = Repository
azdrive-forge-title = { $repo } auf { $host }
azdrive-forge-accounts = Konten
azdrive-forge-back = Zurück
azdrive-forge-reload = Neu laden
azdrive-forge-close = Schließen
azdrive-forge-why-no-folder = Die Repository-Seite braucht einen Ordner auf diesem Computer. Öffnen Sie einen, der von GitHub oder GitLab geklont wurde.
azdrive-forge-why-no-repository = Dieser Ordner liegt in keinem Git-Repository.
azdrive-forge-why-no-remote = Dieses Repository hat kein Remote. Fügen Sie eins mit "git remote add origin <Adresse>" hinzu, dann sehen Sie es hier.
azdrive-forge-why-not-a-forge = Das Remote dieses Repositorys ist keine Adresse bei einem Git-Anbieter.
azdrive-forge-copied = Kopiert
azdrive-forge-checked-out = Pull Request #{ $number } ist als { $branch } ausgecheckt.
azdrive-forge-checkout-failed = Pull Request #{ $number } konnte nicht ausgecheckt werden: { $why }
azdrive-forge-checking-out = Pull Request #{ $number } wird ausgecheckt ...
azdrive-forge-checkout-no-folder = Ein Pull Request lässt sich nur in einen Ordner auf diesem Computer auschecken.
azdrive-forge-clone-copied = Die Clone-Adresse liegt in der Zwischenablage: { $address }
azdrive-forge-opened = Geöffnet: { $address }
azdrive-forge-open-failed = Die Adresse konnte nicht geöffnet werden: { $why }
azdrive-forge-no-local-file = In diesem Klon gibt es die Datei { $path } nicht.

# Neue Website, Als Website verpacken, /deploy (new_website.rs, page_deploy.rs)
azdrive-menu-new-template = Neu aus Vorlage
azdrive-menu-more-templates = Weitere Vorlagen…
azdrive-website-title-of = Neue Website mit { $name } in „{ $place }“
azdrive-website-title = Neue Website in „{ $place }“
azdrive-website-search = Suchen
azdrive-website-group-websites = Websites
azdrive-website-group-documentation = Dokumentation
azdrive-website-group-blogs = Blogs
azdrive-website-group-servers = Apps mit Server
azdrive-website-none = Keine Treffer
azdrive-website-name-label = Name
azdrive-website-name = Website
azdrive-website-create = Erstellen
azdrive-website-making = Wird erstellt…
azdrive-website-made = „{ $name }“ wurde erstellt.
azdrive-website-made-readme = „{ $name }“ wurde erstellt. Die Befehle stehen in README.md.
azdrive-website-taken = „{ $name }“ gibt es schon.
azdrive-website-local = { $name } braucht einen Ordner auf diesem Computer.
azdrive-website-no-answer = { $host } antwortet nicht. Es wurde nichts erstellt.
azdrive-website-other-file = { $host } hat eine unbekannte Datei geschickt. Sie wurde nicht verwendet.
azdrive-website-failed = Die Website konnte nicht erstellt werden:
azdrive-menu-package-page = Als Website verpacken
azdrive-menu-deploy-azpages = Auf AzPages bereitstellen
azdrive-menu-deploy-azpages-of = Auf AzPages bereitstellen ({ $name })
azdrive-azworkspace-opens = AzWorkspace wird geöffnet …
azdrive-azworkspace-failed = AzWorkspace konnte nicht geöffnet werden: { $detail }
azdrive-azworkspace-no-answer = AzWorkspace antwortet nicht.
azdrive-azworkspace-folder-gone = Der Ordner ist nicht mehr da.
azdrive-why-no-azworkspace = AzWorkspace ist nicht installiert.
azdrive-offer-website = Website gefunden
azdrive-offer-jobs = CI-Jobs gefunden
azdrive-offer-deploy = Bereitstellen
azdrive-offer-roll-out = Für 5 % ausrollen
azdrive-offer-run = Ausführen
azdrive-offer-not-now = Nicht jetzt
azdrive-ribbon-package-page = Als Website verpacken
azdrive-group-pages = Websites
azdrive-bar-deploy = Ordner als Website bereitstellen
azdrive-why-page-local = Eine Website lässt sich nur aus einem Ordner auf diesem Computer erstellen.
azdrive-why-page-gone = Dieser Ordner oder diese Datei wurde umbenannt oder gelöscht.
azdrive-why-page-root = Öffnen oder wählen Sie den Ordner der Website. Ein ganzes Laufwerk ist keine Website.
azdrive-page-packaging = „{ $name }“ wird als Website verpackt ...
azdrive-page-made = { $files ->
        [one] „{ $name }“ ist eine Website aus einer Datei ({ $size }), Version { $version }, für den Proxy { $proxy }.
       *[other] „{ $name }“ ist eine Website aus { $files } Dateien ({ $size }), Version { $version }, für den Proxy { $proxy }.
    }
azdrive-page-sent = An Besucher gehen { $after } statt { $before }.
azdrive-page-next-place = Die Website ist die Datei { $file } im Laufwerk „{ $drive }“. Der Proxy { $proxy } folgt „{ $object }“ in diesem Laufwerk und holt die Website dort ab. Er antwortet unter { $address }.
azdrive-page-next-link = Die Website ist die Datei { $file }. Veröffentlichen Sie sie unter { $link }, dort folgt ihr der Proxy { $proxy }.
azdrive-page-next-upload = Die Website wurde als { $file } verpackt und im Laufwerk „{ $drive }“ unter „{ $object }“ hochgeladen. Der Proxy { $proxy } folgt ihr dort und holt sie ab. Er antwortet unter { $address }.
azdrive-page-next-file = Die Website ist die Datei { $file }. Mit /deploy legen Sie sie dorthin, wo der Proxy { $proxy } folgt. Direkt auf den Proxy kommt sie mit: azproxy deploy "{ $file }" --proxy { $proxy }
azdrive-page-no-proxy = Von diesem Computer ist kein Proxy installiert. Installieren Sie einen mit: azproxy install --ssh USER@HOST --key DATEI --name NAME
azdrive-page-unknown-proxy = Es gibt hier keinen Proxy namens { $name }. Installiert: { $names }.
azdrive-page-many-proxies = Es sind mehrere Proxys installiert ({ $names }). Geben Sie /deploy und den Namen eines davon ein.
azdrive-page-record-bad = Der Eintrag des Proxys { $name } lässt sich nicht lesen: { $why }
azdrive-page-not-connected = Der Proxy { $name } ist noch nicht verbunden. Verbinden Sie ihn zuerst mit: azproxy connect ORTSDATEI --proxy { $name }
azdrive-page-drive-unrecorded = Der Proxy { $proxy } folgt „{ $object }“, aber sein Eintrag sagt nicht, in welchem Laufwerk. Es wurde nichts hochgeladen. Verbinden Sie ihn erneut mit: azproxy connect ORTSDATEI --proxy { $proxy }
azdrive-page-drive-unknown = Der Proxy { $proxy } folgt „{ $object }“ im Laufwerk „{ $drive }“. Dieses Laufwerk hat AzDrive auf diesem Computer nicht. Es wurde nichts hochgeladen. Verpacken Sie die Website und legen Sie sie dann auf den Proxy mit: azproxy deploy DATEI --proxy { $proxy }
azdrive-page-drive-encrypted = Der Proxy { $proxy } folgt „{ $object }“ im Laufwerk „{ $drive }“. Dieses Laufwerk ist verschlüsselt, und ein Proxy liest nur unverschlüsselte Dateien. Es wurde nichts hochgeladen.
azdrive-page-inside = Die Website würde in den Ordner geschrieben, den sie verpackt ({ $file }). Wählen Sie einen anderen Ordner.
azdrive-page-no-home = Auf diesem Computer ist kein Benutzerordner gesetzt, deshalb findet AzDrive den Ordner von azproxy nicht.
azdrive-page-args-long = Der Text nach /deploy ist länger als { $max } Zeichen.
azdrive-page-args-many = Nach /deploy darf höchstens ein Wort stehen: der Name des Proxys.
azdrive-page-no-keyring = Dieser Computer hat keinen Schlüsselbund für den Eigentümerschlüssel. Verpacken Sie die Website mit der Kommandozeile von azproxy, die den Schlüssel in einer Datei speichert.
azdrive-page-key-denied = Der Schlüsselbund hat den Eigentümerschlüssel nicht herausgegeben. Erlauben Sie AzDrive den Zugriff und versuchen Sie es erneut.
azdrive-page-key-closed = Der Schlüsselbund ist noch nicht geöffnet. Versuchen Sie es erneut.
azdrive-page-key-failed = Der Schlüsselbund meldet einen Fehler: { $why }
azdrive-page-key-damaged = Der Eigentümerschlüssel im Schlüsselbund lässt sich nicht lesen: { $why } Er wurde nicht geändert.
azdrive-page-key-not-kept = Der neue Eigentümerschlüssel konnte nicht im Schlüsselbund gespeichert werden. Es wurde keine Website erstellt.
azdrive-page-key-not-shown = Der Schlüsselbund enthält den Eigentümerschlüssel, gibt ihn aber nicht heraus. Vielleicht ist er gesperrt: Entsperren Sie ihn und versuchen Sie es erneut. Es wurden kein neuer Schlüssel und keine Website erstellt.
azdrive-page-old-key-file = Eine ältere Version von azproxy hat den Eigentümerschlüssel in der Datei { $file } gelassen. Führen Sie einmal „azproxy package ORDNER DATEI.sdt“ aus: Das verschiebt den Schlüssel in den Schlüsselbund. Versuchen Sie es dann erneut.
azdrive-page-err-too-large = Der Ordner ist zu groß für eine Website. { $detail } Die Kommandozeile von azproxy kann eine Grenze mit --limit anheben.
azdrive-page-err-secret = Der Ordner enthält eine Datei, die wie ein Geheimnis aussieht. Nehmen Sie sie aus dem Ordner, oder tragen Sie ihren Pfad in die Erlaubnisliste (allow) von azproxy.json ein. { $detail }
azdrive-page-err-link = Der Ordner enthält eine Verknüpfung, und eine Website kann keine Verknüpfungen enthalten: { $detail }
azdrive-page-err-name = Ein Name im Ordner ist in einer Website nicht erlaubt: { $detail }
azdrive-page-err-toml = Der Ordner ist noch nicht bereit zum Verpacken: { $detail } „Neue Website“ erstellt einen Ordner mit einer azproxy.json.
azdrive-page-err-io = Der Ordner ließ sich nicht lesen oder die Datei nicht schreiben: { $detail }
azdrive-page-err-upload = Die Website konnte nicht nach „{ $object }“ im Laufwerk „{ $drive }“ hochgeladen werden: { $detail }
azdrive-page-err-other = Die Website konnte nicht erstellt werden: { $detail }
azdrive-page-warning = Hinweis: { $text }
azdrive-page-file-made = Der Ordner hat jetzt eine azproxy.json, erstellt aus seiner sdt.toml. Ändern Sie die Website dort: sdt.toml wird nicht mehr gelesen.
azdrive-page-warnings-more = { $count ->
        [one] Dazu kommt ein weiterer Hinweis. Verpacken Sie den Ordner mit azproxy package, um ihn zu lesen.
       *[other] Dazu kommen { $count } weitere Hinweise. Verpacken Sie den Ordner mit azproxy package, um alle zu lesen.
    }
azdrive-page-builds-not-kept = Der Build konnte nicht in die Liste der Builds von { $host } eingetragen werden ({ $why }). azproxy deploy findet ihn nicht über seine Nummer.

# Backup-Server eines Laufwerks (sein Menü)
azdrive-side-backup-hosts = Backup-Server…
azdrive-hosts-title = Backup-Server von „{ $name }“
azdrive-hosts-name = Servername
azdrive-hosts-term = Schlüssel gültig für
azdrive-hosts-term-year = 1 Jahr
azdrive-hosts-term-quarter = 90 Tage
azdrive-hosts-term-month = 30 Tage
azdrive-hosts-policy = Richtlinie für einen neuen Schlüssel bei Ihrem Anbieter
azdrive-hosts-key-id = Zugriffsschlüssel-ID
azdrive-hosts-secret = Geheimer Zugriffsschlüssel
azdrive-hosts-save = In Ordner speichern…
azdrive-hosts-busy = Speichere…
azdrive-hosts-where = Ordner für die Dateien des Servers
azdrive-hosts-saved = Kopieren Sie die Dateien in { $folder } auf den Server, dazu backups.pub aus „azdrive keygen backups“. Führen Sie dort aus:
azdrive-hosts-until = { $name }, bis { $day }
azdrive-hosts-last = Letztes Backup: { $when } UTC
azdrive-hosts-no-backup = Noch kein Backup
azdrive-hosts-remove = Entfernen
azdrive-hosts-remove-sure = Jetzt entfernen
azdrive-hosts-remove-named = { $name } entfernen
azdrive-hosts-bad-name = Erlaubt sind Buchstaben ohne Umlaute, Ziffern, Punkt, Binde- und Unterstrich, höchstens 40 Zeichen.
azdrive-hosts-name-taken = Dieser Server hat schon einen Schlüssel. Entfernen Sie ihn zuerst, oder wählen Sie einen anderen Namen.
azdrive-hosts-key-missing = Geben Sie die Zugriffsschlüssel-ID und den geheimen Zugriffsschlüssel ein.
azdrive-hosts-folder-there = In diesem Ordner gibt es schon einen Ordner mit dem Namen des Servers. Wählen Sie einen anderen Ordner.
azdrive-hosts-not-written = Die Dateien konnten nicht geschrieben werden.
azdrive-hosts-key-left = Der neue Schlüssel steht noch in der Liste. Entfernen Sie ihn.
azdrive-hosts-failed = Backup-Server:

# "An Admin senden": eine Seite geht an den Admin, der sie freigibt
azdrive-menu-send-page = An Admin senden
azdrive-ribbon-send-page = An Admin senden
azdrive-ribbon-sent-pages = Gesendete Websites
azdrive-why-send-page = Wählen Sie einen Ordner oder eine .sdt-Datei aus.
azdrive-send-title = An Admin senden
azdrive-send-looking = Laufwerke werden geprüft…
azdrive-send-statements = Datenbankanweisungen: { $file }
azdrive-send-no-admin = Auf Ihren offenen Laufwerken nimmt kein Admin Websites an. Öffnen Sie das Laufwerk, das Sie mit Ihrem Admin teilen, und versuchen Sie es erneut.
azdrive-send-admin = Admin
azdrive-send-admin-code = Code des Admins: { $code }
azdrive-send-code-compared = Der Admin hat mir diesen Code genannt
azdrive-send-name = Ihr Name
azdrive-send-message = Notiz
azdrive-send-expires = Läuft ab nach
azdrive-send-days = { $count ->
    [one] 1 Tag
   *[other] { $count } Tagen
}
azdrive-send-go = Senden
azdrive-send-sending = Wird gesendet ...
azdrive-send-done = Die Website wurde an { $name } gesendet.
azdrive-send-err-name = Geben Sie Ihren Namen ein
azdrive-send-err-code = Fragen Sie den Admin nach dem Code. Ist es dieser, haken Sie das Kästchen an.
azdrive-send-err-other-key = Diese Website wurde auf einem anderen Computer verpackt. Verpacken Sie den Ordner auf diesem Computer und senden Sie ihn erneut.
azdrive-send-err-package = Die Website kann nicht gesendet werden: { $detail }
azdrive-send-err-statements = Die Datenbankanweisungen sind nicht lesbar: { $detail }
azdrive-send-err-answered = Die Anfrage ist bereits beantwortet.
azdrive-send-err-drive = Das Laufwerk hat nicht geantwortet: { $detail }
azdrive-send-err-drive-closed = Das Laufwerk ist nicht offen. Öffnen Sie es und versuchen Sie es erneut.
azdrive-send-err-other = Die Website wurde nicht gesendet: { $detail }
azdrive-sent-title = Gesendete Websites
azdrive-sent-none = Noch keine Websites gesendet
azdrive-sent-code = Ihr Code: { $code }
azdrive-sent-head = { $host }, Version { $version }
azdrive-sent-waiting = Wartet auf { $name }, bis { $date }
azdrive-sent-approved = Freigegeben von { $name }, { $date }
azdrive-sent-approved-later = Freigegeben von { $name }, { $date }. Spätere Versionen, die nichts Neues verlangen, gehen ebenfalls live.
azdrive-sent-refused = Abgelehnt von { $name }, { $date }: { $reason }
azdrive-sent-withdrawn = Zurückgezogen
azdrive-sent-expired = Abgelaufen
azdrive-sent-withdraw = Zurückziehen
azdrive-sent-check = Jetzt prüfen

# Links of an encrypted drive that open in a browser (links.rs)
azdrive-weblink-title = „{ $name }“ teilen
azdrive-weblink-title-many = { $count } Elemente teilen
azdrive-weblink-ends = Endet
azdrive-weblink-hour = In 1 Stunde
azdrive-weblink-day = In 1 Tag
azdrive-weblink-week = In 7 Tagen
azdrive-weblink-month = In 30 Tagen
azdrive-weblink-year = In 1 Jahr
azdrive-weblink-password = Passwort (optional)
azdrive-weblink-password-short = Das Passwort braucht mindestens { $count } Zeichen.
azdrive-weblink-make = Link erstellen
azdrive-weblink-making = Der Link wird erstellt …
azdrive-weblink-copied = Link kopiert
azdrive-weblink-made = Der Link zu { $name } steht unter „Meine Links“
azdrive-weblink-mine = Meine Links
azdrive-weblink-none = Keine Links
azdrive-weblink-files = { $count ->
        [one] 1 Datei
       *[other] { $count } Dateien
    }
azdrive-weblink-until = Bis { $date }
azdrive-weblink-with-password = Passwort
azdrive-weblink-and-more = { $name } und { $count } weitere
azdrive-weblink-downloads = { $count ->
        [one] 1 Download
       *[other] { $count } Downloads
    }
azdrive-weblink-no-name = Link { $id }
azdrive-weblink-key-later = Noch nicht lesbar. Öffnen Sie „Meine Links“ gleich noch einmal.
azdrive-weblink-no-copy = Dieser Link lässt sich nicht kopieren. Beenden Sie ihn und erstellen Sie einen neuen.
azdrive-weblink-paused = Pausiert
azdrive-weblink-paused-operator = Pausiert vom Betreiber des Speichers
azdrive-weblink-reported = Pausiert, weil er gemeldet wurde
azdrive-weblink-resume = Fortsetzen
azdrive-weblink-more = Es gibt mehr Links, als in diese Liste passen.
azdrive-weblink-renew-ask = Sollen die Links dieses Laufwerks neue Adressen bekommen? Die alten funktionieren dann nicht mehr.
azdrive-weblink-renew = Neue Adressen
azdrive-weblink-err-empty = Es ist keine Datei darin.
azdrive-weblink-err-rules = Die Regeln dieses Kontos erlauben diesen Link nicht.
azdrive-weblink-err-key-due = Das Laufwerk bekommt zuerst einen neuen Schlüssel. Versuchen Sie es gleich noch einmal.
azdrive-weblink-err-changed = Jemand hat diesen Link inzwischen geändert.
azdrive-weblink-err-over = Dieser Link ist beendet.
azdrive-weblink-err-others = Einer dieser Links gehört jemand anderem, und Sie dürfen ihn nicht beenden.
azdrive-weblink-err-old-address = Diese Links behalten ihre alte Adresse: { $names }. Beenden Sie sie und erstellen Sie neue.
azdrive-weblink-err-other = Der Link ließ sich nicht erstellen oder ändern: { $why }.
azdrive-weblink-changed = Inzwischen geändert: Der Link öffnet die alte Datei.
azdrive-weblink-gone = Verschoben oder gelöscht: Der Link öffnet die alten Dateien.
azdrive-weblink-other-page = Führt zu einer anderen Seite als Ihre Links.
azdrive-weblink-closing = Noch nicht ganz beendet: Wer den Link schon geöffnet hat, kann noch herunterladen. Drücken Sie noch einmal auf „Beenden“.
azdrive-weblink-stop = Beenden
azdrive-weblink-stop-all = Alle beenden
azdrive-weblink-stop-sure = Jetzt beenden?
azdrive-weblink-stop-named = Link zu { $name } beenden
azdrive-weblink-err-page = Die Seite für Links antwortet nicht: { $page }
azdrive-weblink-err-policy = Die Seite { $page } darf von diesem Speicher nicht lesen.
azdrive-weblink-err-read = Bei diesem Speicher kann ein Browser noch keine Links öffnen.
azdrive-weblink-err-long = Dieser Server unterstützt noch keine Links, die länger als 7 Tage gelten.
azdrive-weblink-err-files = Ein Link öffnet höchstens { $count } Dateien.
azdrive-weblink-err-many = Dieses Laufwerk hat die Höchstzahl an Links und Server-Schlüsseln erreicht. Beenden Sie zuerst einen Link oder entfernen Sie einen Backup-Server.
azdrive-versions-title = Versionen von „{ $name }“
azdrive-versions-loading = Versionen werden geladen…
azdrive-versions-none = Keine älteren Versionen
azdrive-versions-now = Aktuell
azdrive-versions-restoring = Stelle wieder her…
azdrive-versions-restore-named = Version vom { $date } wiederherstellen
azdrive-versions-back = „{ $name }“ ist wieder die Version vom { $date }.
azdrive-options-link-page = Seite, die Links öffnet

# Laufwerk hinzufügen > Speicheranbieter
azdrive-operators-title = Speicheranbieter
azdrive-operators-built-in = Eingebaut
azdrive-operators-test-name = TEST { $name }
azdrive-operators-no-card = Die Anbieterdatei fehlt. Fügen Sie sie erneut hinzu.
azdrive-operators-new-drive = Neues Laufwerk
azdrive-operators-new-drive-name = Neues Laufwerk bei { $name }
azdrive-operators-seller = { $name }: { $contact }
azdrive-operators-link = Link des Anbieters
azdrive-operators-look = Link prüfen
azdrive-operators-file = Anbieterdatei öffnen
azdrive-operators-add = Anbieter hinzufügen
azdrive-operators-remove = Entfernen
azdrive-operators-remove-name = { $name } entfernen
azdrive-operators-ask-new = Hat Ihnen der Anbieter diesen Fingerabdruck genannt?
azdrive-operators-ask-newer = Das ist eine neuere Anbieterdatei. Stimmt die Adresse?
azdrive-operators-have = Diesen Anbieter haben Sie schon.
azdrive-operators-ask-remove = { $name } entfernen?
azdrive-operators-ask-remove-drives = { $name } entfernen? Diese Laufwerke funktionieren erst wieder, wenn Sie den Anbieter erneut hinzufügen: { $drives }
azdrive-operators-no-link = Ein Link beginnt mit { $start }
azdrive-operators-not-added = Dieses Laufwerk gehört zu einem Speicheranbieter, den dieser Computer nicht kennt ({ $fingerprint }). Fügen Sie den Anbieter hinzu.
azdrive-operators-goes-to = Geht an den Speicheranbieter { $operator }.
azdrive-operators-mismatch = Die Laufwerksliste nennt einen anderen Speicheranbieter als der Schlüssel dieses Laufwerks. Es wurde nichts gesendet.
azdrive-operators-card-missing = Die Anbieterdatei von { $name } ({ $fingerprint }) fehlt oder wurde verändert. Fügen Sie den Anbieter erneut hinzu.
azdrive-operators-failed = Fehlgeschlagen: { $why }
azdrive-operators-list-unread = Erledigt, aber die Liste der Anbieter lässt sich nicht lesen: { $why }

# Bezahlen für ein Konto (pay_page.rs, ui_pay_page.rs)
azdrive-paying-menu = Tarif und Zahlungen…
azdrive-paying-title = Tarif und Zahlungen
azdrive-paying-asks = Die Preise werden geladen…
azdrive-paying-until = Bezahlt bis { $when }: { $size }
azdrive-paying-plan = Speicherplatz
azdrive-paying-not-sold-so = Für diesen Zeitraum nicht erhältlich
azdrive-paying-pick-country = Land wählen
azdrive-paying-days = Aus { $days ->
    [one] 1 Tag
   *[other] { $days } Tagen
} { $from } { $left ->
    [one] wird 1 Tag
   *[other] werden { $left } Tage
} { $size }.
azdrive-paying-repeats = { $size } werden jeden Monat bezahlt.
azdrive-paying-repeats-other = { $size } werden weiter jeden Monat bezahlt. Jeder Monat verlängert Ihren Tarif um einige Tage.
azdrive-paying-months = Nummern Ihrer Monate, für eine Rückerstattung
azdrive-paying-copy = Nummer kopieren
azdrive-paying-how = Wie möchten Sie bezahlen?
azdrive-paying-no-way = Dafür gibt es in Ihrem Land keine Zahlungsart.
azdrive-paying-details-first = Füllen Sie zuerst alle Felder aus.
azdrive-paying-consent-first = Setzen Sie zuerst das Häkchen.
azdrive-paying-price = { $size } für { $months ->
    [one] 1 Monat
   *[other] { $months } Monate
}: { $price }
azdrive-paying-monthly = Sie bezahlen das jeden Monat, bis Sie kündigen.
azdrive-paying-at = Sie bezahlen bei { $host }.
azdrive-paying-consent = Bitte beginnen Sie jetzt mit der Leistung. Wenn ich widerrufe, zahle ich für die bis dahin erbrachte Leistung.
azdrive-paying-order = Zahlungspflichtig bestellen
azdrive-paying-what = { $size }: { $price }
azdrive-paying-waits = Bezahlen Sie im Browser. Diese Seite macht danach von selbst weiter.
azdrive-paying-earlier = Sie haben das bestellt und noch nicht bezahlt. Um neu zu wählen, stornieren Sie die Bestellung.
azdrive-paying-number = Bestellung { $order }
azdrive-paying-give-up = Bestellung stornieren
azdrive-paying-given-up = Die Bestellung ist storniert. Sie haben nichts bezahlt.
azdrive-paying-is-paid = Diese Bestellung ist schon bezahlt.
azdrive-paying-on-its-way = Diese Bestellung lässt sich nicht mehr stornieren.
azdrive-paying-over = Die Bestellung ist beendet und nicht bezahlt: { $why }
azdrive-paying-taken-back = Die Zahlung wurde zurückgenommen: { $why }
azdrive-paying-needs-help = Schreiben Sie dem Betreiber des Speichers. Die Bestellung { $order } ist bezahlt, aber es hat nicht funktioniert: { $why }
azdrive-paying-stuck = Die Bestellung { $order } ist bezahlt, aber es hat nicht funktioniert. Schreiben Sie dem Betreiber des Speichers.
azdrive-paying-nobody-fetched = Kein Gerät hat den Monat 25 Tage lang abgeholt. Darum ist die monatliche Zahlung beendet, und Sie bekommen das Geld für diesen Monat zurück.
azdrive-paying-ended-taken-back = Ihre Zahlung wurde zurückgenommen. Daraus kommen keine Monate mehr.
azdrive-paying-ended-stopped = Ihre Zahlungen wurden mehrmals zurückgenommen. Darum ist die monatliche Zahlung beendet.
azdrive-paying-never = Der Speicher nimmt diese Zahlung nicht an. Schreiben Sie seinem Betreiber.
azdrive-paying-still-open = Die Bestellung { $order } ist noch offen.
azdrive-paying-no-order = Diese Bestellung ist nicht auf diesem Computer.
azdrive-paying-not-written = Dieser Computer konnte die Bestellung nicht speichern, deshalb wurde sie storniert. Sie haben nichts bezahlt.
azdrive-paying-month-later = Ihr bezahlter Monat ließ sich noch nicht hinzufügen. AzDrive versucht es wieder.
azdrive-paying-voucher-again = Der Speicher weiß noch nichts von dem Gutschein. Lösen Sie ihn in einer Minute noch einmal ein.
azdrive-paying-nothing-on-sale = Dieser Speicher verkauft nichts.
azdrive-paying-coming = Bezahlt. Der Speicher erfährt es in einer Minute.
azdrive-paying-opens = Ihr Konto wird eröffnet.
azdrive-paying-thanks = Bezahlt. AzDrive fügt die Monate von selbst hinzu.
azdrive-paying-credited = Bezahlt. Für den Rest Ihres alten Tarifs { $days ->
    [one] wurde 1 Tag des neuen hinzugefügt.
   *[other] wurden { $days } Tage des neuen hinzugefügt.
}
azdrive-paying-no-browser = Der Browser hat sich nicht geöffnet.
