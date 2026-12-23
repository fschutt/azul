# AzDrives Texte. Dieselben Schlüssel wie en.ftl (src/l10n_tests.rs).

## Die Registerkarten des Menübands
azdrive-tab-home = Start

## Die Meldungsleiste über dem Inhalt
azdrive-message-dismiss = Schließen
azdrive-list-failed = Dieser Ordner konnte nicht aufgelistet werden:
azdrive-transfer-failed = { $count ->
    [one] Ein Element ist fehlgeschlagen
   *[other] { $count } Elemente sind fehlgeschlagen
    }; „{ $name }“:

azdrive-transfer-left = { $count ->
        [one] Der Ordner „{ $name }“ bleibt: Es ist noch etwas darin.
       *[other] { $count } Ordner bleiben (zum Beispiel „{ $name }“): Es ist noch etwas darin.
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
azdrive-ribbon-item-checkboxes = Elementkontrollkästchen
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
azdrive-ribbon-sync-with-folder = Mit einem Ordner synchronisieren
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

azdrive-why-read-only = Dieses Laufwerk wird nur durchsucht, nicht beschrieben (eine Datenbank, ein Webserver).
azdrive-why-open-folder = Zuerst einen Ordner eines Laufwerks öffnen.
azdrive-why-open-and-select = Zuerst einen Ordner öffnen und Elemente auswählen.
azdrive-why-select = Zuerst ein oder mehrere Elemente auswählen.
azdrive-why-pin-folder = Einen Ordner öffnen, um ihn an den Schnellzugriff anzuheften.
azdrive-why-unpaid = Dieses Laufwerk ist schreibgeschützt, bis es bezahlt ist: Seine Dateien lassen sich weiter lesen, kopieren und löschen.
azdrive-why-frozen = Azlin Storage hat dieses Laufwerk vorübergehend schreibgeschützt; Dateien lassen sich weiter lesen, kopieren und löschen.
azdrive-why-frozen-unknown = Dieses Laufwerk ist vorübergehend schreibgeschützt; Dateien lassen sich weiter lesen und kopieren.
azdrive-why-lockdown = Dieses Laufwerk nimmt keine Änderungen an, solange die Sperrung mit seinem Wiederherstellungscode aussteht.
azdrive-why-archived = Dieses Laufwerk ist gesperrt: Um es zurückzubekommen, den Besitz nachweisen und bezahlen.
azdrive-why-banned = Dieses Laufwerk ist gesperrt: Seine Dateien lassen sich nur noch lesen und kopieren.
azdrive-why-closing = Dieses Laufwerk wird geschlossen: Seine Dateien lassen sich noch kopieren, bis es gelöscht wird.
azdrive-why-moving = Dieses Laufwerk ist schreibgeschützt, solange es umzieht: Seine Dateien bleiben lesbar, Ändern und Löschen geht nach dem Umzug weiter.
azdrive-why-nothing-to-paste = Die Zwischenablage ist leer: Zuerst etwas kopieren oder ausschneiden.
azdrive-why-rename-one = Genau ein Element zum Umbenennen auswählen.
azdrive-why-one-folder = Einen Ordner wählen, um ihn in einem neuen Tab zu öffnen.
azdrive-why-open-result = Ein Ergebnis zum Öffnen auswählen.
azdrive-why-open-drive = Ein Laufwerk zum Öffnen auswählen.
azdrive-why-open-pin = Einen angehefteten Ordner zum Öffnen auswählen.
azdrive-why-open-item = Ein Element zum Öffnen auswählen.
azdrive-why-edit-folder = Bearbeiten öffnet eine Datei; dies ist ein Ordner.
azdrive-why-edit-one = Eine Datei zum Bearbeiten auswählen.
azdrive-why-built-in-drive = Der Startordner und der Azlin-Datenordner bleiben.
azdrive-why-nothing-to-undo = Keine Aktion zum Rückgängigmachen.
azdrive-why-restore-trash = Elemente im Papierkorb auswählen, um sie zurückzulegen.
azdrive-why-versions = Versionen gibt es für eine einzelne Datei auf einem verschlüsselten Laufwerk.
azdrive-why-no-trash = Von hier aus lässt sich kein Papierkorb öffnen.
azdrive-why-no-azterm = AzTerm ist nicht neben AzDrive installiert.
azdrive-why-terminal-cloud = Ein Terminal öffnet sich nur in lokalen Ordnern; dieser Ordner liegt in einem S3-Bucket.
azdrive-why-terminal-local = Zuerst einen Ordner eines lokalen Laufwerks öffnen.
azdrive-why-print-cloud = Die Datei vor dem Drucken herunterladen.
azdrive-why-print-folder = Dateien zum Drucken auswählen; ein Ordner lässt sich nicht drucken.
azdrive-why-search-contents-cloud = Die Dateien eines Cloud-Laufwerks werden über seinen Index durchsucht: Zuerst „Dieses Laufwerk indizieren“ einschalten.
azdrive-why-index-local = Die Dateien eines Laufwerks auf diesem Computer werden dort gelesen, wo sie liegen.
azdrive-why-no-search = Es ist keine Suche geöffnet.
azdrive-why-search-first = Zuerst suchen: Dies öffnet den Ordner, in dem ein Ergebnis liegt.
azdrive-why-one-result = Ein Ergebnis auswählen
azdrive-why-save-search = Zuerst suchen: „Suche speichern“ behält den Text des Suchfelds und seine Auswahl.
azdrive-why-no-saved-searches = Noch keine gespeicherten Suchen: „Suche speichern“ behält die geöffnete.
azdrive-why-not-saved = Die geöffnete Suche ist keine gespeicherte.
azdrive-why-index-open = Ein Laufwerk öffnen, um es zu indizieren.
azdrive-why-no-cache = Kein Cache-Ordner zum Speichern des Suchindex vorhanden.
azdrive-why-select-drive = Zuerst ein Laufwerk auswählen.
azdrive-menu-pin = An Schnellzugriff anheften
azdrive-menu-add-local-drive = Ordner als Laufwerk hinzufügen…
azdrive-menu-drive-properties = Laufwerkseigenschaften
azdrive-menu-forget-saved-search = Diese gespeicherte Suche vergessen
azdrive-menu-choose-location = Speicherort auswählen…
azdrive-menu-recycle = In Papierkorb verschieben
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
azdrive-history-cleared-recent = Die besuchten Orte sind gelöscht (die angehefteten bleiben).
azdrive-history-cleared-back-forward = „Zurück“ und „Vor“ beginnen ab hier.
azdrive-search-saved = Die Suche „{ $name }“ ist gespeichert: „Gespeicherte Suchen“ führt sie wieder aus.
azdrive-saved-search-drive-gone = Das Laufwerk, das die gespeicherte Suche „{ $name }“ durchsucht hat, ist nicht mehr in der Liste.
azdrive-new-window-no-program = AzDrive findet seine eigene Programmdatei nicht, um ein weiteres Fenster zu öffnen.
azdrive-new-window-opens = Ein weiteres Fenster öffnet sich bei „{ $path }“.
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
    }: Strg+V fügt sie in den geöffneten Ordner ein.
azdrive-clipboard-copied = { $count ->
        [one] Ein Element kopiert
       *[other] { $count } Elemente kopiert
    }: Strg+V fügt sie in den geöffneten Ordner ein.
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
azdrive-transfer-drive-gone = Das Laufwerk der Elemente ist nicht mehr da.
azdrive-transfer-lost = die Übertragung ging verloren
azdrive-transfer-cannot-start = Die Übertragung kann nicht beginnen:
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
azdrive-choose-a-folder = Einen Ordner eines Laufwerks wählen.
azdrive-drop-on-folder = Die Elemente auf einem Ordner eines Laufwerks ablegen.
azdrive-upload-open-folder = Einen Ordner eines Laufwerks zum Hochladen öffnen.
azdrive-cannot-upload = „{ $name }“ kann nicht hochgeladen werden:
azdrive-moving-to-trash = { $count ->
        [one] Verschiebe ein Element
       *[other] Verschiebe { $count } Elemente
    } in den Papierkorbordner…
azdrive-deleting = { $count ->
        [one] Lösche ein Element…
       *[other] Lösche { $count } Elemente…
    }
azdrive-name-taken = In diesem Ordner gibt es schon ein Element namens „{ $name }“.
azdrive-properties-select-drive = Ein Laufwerk wählen, um seine Eigenschaften zu sehen.
azdrive-properties-open-pin = Einen angehefteten Ordner öffnen, um seine Eigenschaften zu sehen.
azdrive-link-local = Die Pfade der Elemente wurden kopiert (einen Link zum Teilen hat nur ein Cloud-Laufwerk).
azdrive-link-no-keys = Die Schlüssel des Laufwerks sind noch nicht gelesen: Zuerst einen seiner Ordner öffnen.
azdrive-link-failed = Es konnte kein Freigabe-Link erstellt werden:
azdrive-link-failed-for = Kein Link zu „{ $name }“:
azdrive-link-folder = Ein Ordner hat keinen Download-Link: Seine s3://-Adresse wurde kopiert.
azdrive-links-copied = { $count ->
        [one] Ein Link wurde kopiert: Wer ihn hat, kann die Datei 7 Tage lang herunterladen. Er lässt sich nicht beenden.
       *[other] { $count } Links wurden kopiert: Wer einen hat, kann seine Datei 7 Tage lang herunterladen. Sie lassen sich nicht beenden.
    }
azdrive-email-opened = Eine neue Nachricht mit den Adressen der Elemente ist geöffnet.
azdrive-email-no-app = Das System hat keine E-Mail-App, die sich öffnen ließe.
azdrive-zip-too-big = Die Auswahl ist zu groß, um im Speicher komprimiert zu werden (mehr als 256 MB).
azdrive-compressing = { $count ->
        [one] Komprimiere ein Element…
       *[other] Komprimiere { $count } Elemente…
    }
azdrive-unpinned = „{ $name }“ wurde vom Schnellzugriff gelöst.
azdrive-pinned = „{ $name }“ ist an den Schnellzugriff angeheftet.
azdrive-drive-not-saved = Das Laufwerk konnte nicht gespeichert werden: { $detail }
azdrive-is-a-drive = „{ $name }“ ist jetzt ein Laufwerk.
azdrive-is-a-drive-already = „{ $name }“ ist schon ein Laufwerk.
azdrive-pick-not-a-drive = Dieser Ordner liegt auf keinem Laufwerk von AzDrive. Fügen Sie ihn zuerst als Laufwerk hinzu (Computer > Ordner als Laufwerk hinzufügen), oder geben Sie den Ordner eines Laufwerks ein.
azdrive-drives-file-failed = Die Laufwerksdatei konnte nicht aktualisiert werden: { $detail }
azdrive-drive-removed = „{ $name }“ wurde aus AzDrive entfernt. Seine Dateien bleiben, wo sie sind.
azdrive-pick-not-a-folder = „{ $path }“ ist kein Ordner eines Laufwerks.
azdrive-preview-folder = Ordner: Zum Ansehen des Inhalts öffnen
azdrive-queue-waiting = { $count } in der Warteschlange
azdrive-queue-paused = { $count } angehalten
azdrive-queue-progress = { $done } von { $total } ({ $percent } %)
azdrive-undo-rename = Umbenennen von „{ $name }“ rückgängig machen
azdrive-close-waits = { $count ->
    [one] Eine Übertragung oder Synchronisierung läuft noch: AzDrive schließt, wenn sie endet. Noch einmal schließen, um sie anzuhalten.
   *[other] { $count } Übertragungen oder Synchronisierungen laufen noch: AzDrive schließt, wenn sie enden. Noch einmal schließen, um sie anzuhalten.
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
azdrive-preview-wav-broken = Keine Vorschau: ein beschädigter Formatblock.
azdrive-preview-wav-no-format = Keine Vorschau: kein Formatblock vor den Samples.
azdrive-preview-wav-no-channels = Keine Vorschau: keine Kanäle oder keine Abtastrate.
azdrive-preview-wav-compressed = Keine Vorschau: Die Samples sind komprimiert, nicht PCM oder Gleitkomma.
azdrive-preview-wav-no-samples = Keine Vorschau: keine Samples in der Datei.
azdrive-preview-audio-format = Keine Vorschau: azul spielt rohe Samples ab und hat keinen Decoder für dieses Audioformat (eine WAV-Datei wird abgespielt).
azdrive-preview-none = Keine Vorschau verfügbar
azdrive-preview-failed = Keine Vorschau:
azdrive-preview-pdf-unreadable = Keine Vorschau: azul konnte dieses PDF nicht lesen.
azdrive-preview-pdf-not-drawn = Keine Vorschau: Die erste Seite des PDFs konnte nicht gezeichnet werden.
azdrive-preview-wav-too-big = Keine Vorschau: Die WAV-Datei ist zu groß, um sie für eine Vorschau abzurufen.
azdrive-preview-video-too-big = Keine Vorschau: Das Video ist zu groß, um es für eine Vorschau abzurufen; stattdessen öffnen.
azdrive-preview-too-big = Keine Vorschau: Die Datei ist zu groß, um sie für eine Vorschau abzurufen.
azdrive-preview-image-not-prepared = Keine Vorschau: Das Bild konnte nicht vorbereitet werden.
azdrive-preview-image-undecodable = Keine Vorschau: azul kann dieses Bild nicht dekodieren.
azdrive-preview-cloud-only = Nur in der Cloud: Die Datei öffnen, um sie herunterzuladen, oder auf diesem Gerät behalten (Freigeben > Synchronisieren).
azdrive-preview-synced = Synchronisiert: Die Kopie liegt im synchronisierten Ordner – sie öffnen oder dort die Vorschau anzeigen.

## The sync's commands

azdrive-sync-why-open-cloud = Ein Cloud-Laufwerk öffnen, um es mit einem Ordner zu synchronisieren.
azdrive-sync-why-local = Dieses Laufwerk liegt schon lokal auf diesem Computer. Ein Cloud-Laufwerk zum Synchronisieren wählen.
azdrive-sync-why-no-conditional-writes = Der Dienst dieses Laufwerks unterstützt keine Ordnersynchronisierung, da er keine bedingten Schreibvorgänge zum Erkennen gleichzeitiger Änderungen auf anderen Geräten bietet.
azdrive-sync-why-synced = Dieses Laufwerk wird schon mit einem Ordner synchronisiert (Optionen > Laufwerke).
azdrive-sync-why-no-cache = Kein Cache-Ordner zum Speichern des Synchronisierungsstands vorhanden.
azdrive-sync-why-open-synced = Zuerst einen synchronisierten Ordner oder ein synchronisiertes Laufwerk öffnen (Freigeben > Mit einem Ordner synchronisieren).
azdrive-sync-why-select = Zuerst Dateien oder Ordner eines synchronisierten Ordners auswählen.
azdrive-sync-why-only-synced = Nur die Dateien eines synchronisierten Ordners werden auf diesem Gerät behalten oder freigegeben.
azdrive-sync-menu-pair = Mit einem Ordner auf diesem Computer synchronisieren…
azdrive-sync-menu-open-folder = Synchronisierten Ordner öffnen
azdrive-sync-menu-now = Jetzt synchronisieren
azdrive-sync-menu-resume = Synchronisierung fortsetzen
azdrive-sync-menu-pause = Synchronisierung anhalten
azdrive-sync-menu-stop = Synchronisierung beenden…
azdrive-sync-menu-trash = Papierkorb…

## Dialogs and Options

azdrive-delete-title = Endgültig löschen
azdrive-delete-question = Möchten Sie { $count ->
        [one] „{ $name }“
       *[other] diese { $count } Elemente
    } endgültig aus „{ $drive }“ löschen?
azdrive-delete-cannot-undo = Das kann nicht rückgängig gemacht werden.
azdrive-delete-can-restore = Das Laufwerk behält die letzten { $days } Tage: „Wiederherstellen auf den Stand von…“ in seinem Menü holt das ganze Laufwerk auf den Stand eines Tages zurück (alles darauf, nicht nur diese Dateien).
azdrive-delete-folders = Ein Ordner geht mit allem darin.
azdrive-delete-warning = { $count ->
        [one] Löscht ein Element
       *[other] Löscht { $count } Elemente
    } aus „{ $drive }“.
azdrive-delete-button = Löschen
azdrive-forget-title = Laufwerk „{ $name }“ entfernen?
azdrive-forget-what = AzDrive meldet diesen Computer vom Laufwerk ab, entfernt dessen Schlüssel aus dem Schlüsselbund sowie lokale Kopien, Indizes und Einstellungen. Schlüssel bleiben nur erhalten, wenn ein Schlüsselwechsel noch offen ist oder bezahlte Monate nur lokal vorliegen. Die Azlin-Brücke verlässt das Laufwerk, und andere Apps, die diese Schlüssel nutzen (AzMail), verlieren den Zugriff.
azdrive-forget-what-keys-stay = AzDrive meldet diesen Computer vom Laufwerk ab und entfernt lokale Kopien, Indizes und Einstellungen. Schlüssel und bezahlte Monate bleiben vorerst, da der Wiederherstellungscode nie geprüft wurde und der einzige Zugang sein könnte. Sobald der Code geprüft ist, kein Schlüsselwechsel offen ist und die Monate im Laufwerk liegen, werden sie entfernt. Die Azlin-Brücke verlässt das Laufwerk.
azdrive-forget-files-stay = Seine Dateien bleiben, wo sie sind.
azdrive-forget-button = Entfernen
azdrive-location-folder = Ordner (zuerst der Name des Laufwerks: Home/docs)
azdrive-location-move-here = Hierher verschieben
azdrive-location-copy-here = Hierher kopieren
azdrive-location-move-title = Ausgewählte Elemente verschieben nach
azdrive-location-copy-title = Ausgewählte Elemente kopieren nach
azdrive-voucher-what = Ein Gutschein verlängert den bezahlten Zeitraum von „{ $name }“ um seine Monate (oder seinen Wert).
azdrive-voucher-code = Gutscheincode
azdrive-voucher-redeeming = Löse den Gutschein ein…
azdrive-voucher-redeem = Einlösen
azdrive-voucher-title = Gutschein für „{ $name }“ einlösen
azdrive-restore-what = Setzt „{ $name }“ auf diesen Zeitpunkt zurück: Seither geänderte oder gelöschte Dateien kommen zurück, neuere verschwinden. AzDrive bewahrt die letzten { $days } Tage auf.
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
azdrive-props-in-keyring = im Schlüsselbund des Systems (nie in einer Datei)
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
azdrive-options-details-pane = Detailbereich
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
azdrive-device-removed = { $device } wurde aus „{ $name }“ entfernt und kann sich nicht mehr anmelden; die Links, die es für 30 Tage oder ein Jahr erstellt hat, sind beendet. Da es noch den aktuellen Schlüssel und bereits geladene Dateien hat, lässt es sich nur mit neuen Schlüsseln komplett aussperren (Laufwerksmenü > Ich wurde gehackt: neue Schlüssel).
azdrive-device-remove-failed = Das Gerät konnte nicht entfernt werden:
azdrive-restore-type-time = Den Zeitpunkt eingeben, auf den das Laufwerk zurückgesetzt wird: „vor 2 Stunden“ oder eine UTC-Zeit wie 2026-10-10 08:00.
azdrive-restore-unknown-time = „{ $text }“ ist kein gültiger Zeitpunkt. Z. B. „vor 2 Stunden“ oder eine UTC-Zeit wie 2026-10-10 08:00 eingeben.
azdrive-restore-in-future = Dieser Zeitpunkt liegt in der Zukunft.
azdrive-restore-too-old = AzDrive kann die letzten { $days } Tage wiederherstellen (so lange bewahrt das Laufwerk sie auf).
azdrive-restored-files = „{ $drive }“ ist so, wie es um { $at } war: { $count ->
        [one] Eine Datei ist
       *[other] { $count } Dateien sind
    } zurückgekommen oder verschwunden. Das Laufwerk, wie es vor der Wiederherstellung war, bleibt in seinem Verlauf.
azdrive-restored-objects = „{ $drive }“ ist so, wie es um { $at } war: { $count ->
        [one] Ein Objekt ist
       *[other] { $count } Objekte sind
    } zurückgekommen oder verschwunden.
azdrive-restore-queued = Die Wiederherstellung von „{ $drive }“ auf den Stand von { $at } wartet beim Azlin-Server ({ $request }): Der Knoten des Laufwerks erledigt sie später.
azdrive-restore-open-first = Zuerst das Laufwerk öffnen: Seine Sitzung wird aus dem Schlüsselbund gelesen.
azdrive-restore-encrypt-first = Dieses Laufwerk ist noch nicht verschlüsselt und hat darum keinen Verlauf zum Wiederherstellen: Zuerst verschlüsseln („Dieses Laufwerk verschlüsseln“).
azdrive-restore-out-of-range = Der Zeitpunkt liegt außerhalb des gültigen Bereichs.
azdrive-restore-node-failed = Der Knoten des Laufwerks hat es nicht wiederhergestellt:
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
azdrive-sync-status-lockdown = Pausiert: Die Sperrung mit dem Wiederherstellungscode steht aus
azdrive-sync-status-closing = Pausiert: Das Laufwerk wird geschlossen
azdrive-sync-status-moving = Pausiert: Das Laufwerk zieht um; die Synchronisierung geht nach dem Umzug weiter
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
        [0] Die Ignorierliste lässt keine Datei zum Synchronisieren übrig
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
azdrive-sync-state-downloading = Herunterladen läuft
azdrive-sync-state-uploading = Hochladen läuft
azdrive-sync-state-on-device = Auf diesem Gerät
azdrive-sync-state-on-device-encrypted = Auf diesem Gerät (verschlüsselt): wird beim Öffnen entschlüsselt
azdrive-sync-state-pinned = Immer auf diesem Gerät behalten
azdrive-sync-state-conflict = Hier und auf dem Laufwerk geändert
azdrive-sync-state-error = Nicht synchronisiert: { $error }
azdrive-sync-in-the-cloud = In der Cloud: wird beim Öffnen heruntergeladen
azdrive-index-overlay-indexed = Im Suchindex
azdrive-index-overlay-not-indexable = Nicht indizierbar: kein Text oder zu groß
azdrive-sync-mass-delete-there = Auf dem Laufwerk wurden { $count } der { $of } Dateien dieses Ordners von einem anderen Gerät gelöscht. Lokale Dateien blieben wegen möglicher Fehlbedienung oder Ransomware unverändert.
azdrive-sync-mass-delete-here = { $count } der { $of } Dateien fehlen in diesem lokalen Ordner (wurde ein Datenträger getrennt oder der Ordner geleert?). Auf dem Laufwerk blieben alle Dateien erhalten.
azdrive-sync-pair-what = Die Dateien des Ordners auf diesem Computer und des Ordners des Laufwerks werden in beide Richtungen gleich gehalten. Neue Dateien unter 25 MB werden von selbst heruntergeladen; größere bleiben in der Cloud, bis sie geöffnet werden (Optionen > Laufwerke).
azdrive-sync-pair-folder = Ordner auf diesem Computer
azdrive-sync-pair-prefix = Ordner des Laufwerks (leer: das ganze Laufwerk)
azdrive-sync-pair-ok = Synchronisieren
azdrive-sync-pair-title = „{ $name }“ mit einem Ordner synchronisieren
azdrive-sync-conflict-what = „{ $name }“ wurde auf diesem Computer und auf dem Laufwerk geändert, seit beide zuletzt gleich waren.
azdrive-sync-another-device = einem anderen Gerät
azdrive-sync-conflict-theirs = Die Version des Laufwerks: { $size }, von { $device }.
azdrive-sync-keep-mine = Meine behalten: Version dieses Computers ins Laufwerk hochladen
azdrive-sync-take-theirs = Server-Version übernehmen: Datei auf diesem Computer überschreiben
azdrive-sync-keep-both = Beide behalten: Laufwerksversion behält den Namen, lokale Datei wird als Kopie gesichert
azdrive-sync-decide-later = Später entscheiden
azdrive-sync-conflict-title = Jemand hat diese Datei geändert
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
        [one] Eine Datei wurde
       *[other] { $count } Dateien wurden
    } zu etwas, das wie verschlüsselte Daten aussieht.
azdrive-sync-burst-stopped = AzDrive sendet keine Änderungen von „{ $name }“ mehr an das Laufwerk – was sich auf dem Laufwerk ändert, kommt weiterhin hierher.
azdrive-sync-burst-changes = Änderungen
azdrive-sync-i-was-hacked-button = Ich wurde gehackt…
azdrive-sync-changes-are-mine = Diese Änderungen sind von mir
azdrive-sync-burst-title = Viele Dateien auf einmal geändert
azdrive-sync-hacked-what = Das Laufwerk sperren (jeder andere Computer, Schlüssel und Link verliert den Zugriff) und seine Dateien so zurücksetzen, wie sie vor den Änderungen waren.
azdrive-sync-lock-down = Sperren…
azdrive-sync-hacked-not-azlin = Nur ein Azlin-Laufwerk kann von AzDrive gesperrt und wiederhergestellt werden: Das in der Konsole des Speicherdienstes erledigen.
azdrive-sync-hacked-title = Ich wurde gehackt
azdrive-sync-mass-files = Dateien
azdrive-sync-mass-keep = Dateien behalten
azdrive-sync-mass-delete-here-too = Auch hier löschen
azdrive-sync-mass-delete-there-too = Auch auf Laufwerk löschen
azdrive-sync-mass-title = Viele Dateien löschen?
azdrive-sync-stop-title = Synchronisierung von „{ $name }“ beenden?
azdrive-sync-stop-what = Die Dateien bleiben, wo sie sind: auf dem Laufwerk und in { $folder }. Änderungen werden nicht mehr zwischen ihnen übertragen.
azdrive-sync-stop-button = Synchronisierung beenden
azdrive-sync-trash-title = Papierkorb von „{ $name }“
azdrive-sync-trash-what = Dateien, die auf dem Laufwerk gelöscht wurden, kamen aus dem synchronisierten Ordner hierher. Wiederherstellen legt eine Datei zurück an ihren Platz - neben die Datei, die jetzt ihren Namen trägt, falls es eine gibt -, und sie wird wieder hochgeladen.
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
azdrive-sync-trash-more = …und { $count } weitere
azdrive-sync-auto-everything = Alles
azdrive-sync-auto-new-under = Neue Dateien unter { $mb } MB
azdrive-sync-auto-pinned = Nur angeheftete Ordner
azdrive-sync-auto-nothing = Nur manuell
azdrive-sync-auto-download = Von selbst herunterladen
azdrive-sync-under-mb = Neue Dateien unter (MB)
azdrive-sync-keep-gb = Lokale Kopien höchstens behalten (GB; leer: keine Grenze)
azdrive-sync-keep-gb-note = Die am längsten nicht verwendeten Dateien werden zuerst freigegeben. Angeheftete Dateien bleiben.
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
        [one] Eine unverschlüsselte Kopie einer von einem älteren AzDrive geöffneten Datei bleibt lokal erhalten, da sie noch nicht synchronisierte Änderungen enthalten kann: { $folders }. Den Ordner löschen, wenn die Kopie nicht mehr gebraucht wird.
       *[other] { $files } unverschlüsselte Kopien von Dateien eines älteren AzDrive bleiben lokal erhalten, da sie noch nicht synchronisierte Änderungen enthalten können: { $folders }. Die Ordner löschen, wenn die Kopien nicht mehr gebraucht werden.
    }
azdrive-sync-send-kept = Erneut senden
azdrive-sync-kept-unreadable = Die behaltenen Dateien konnten nicht erneut hochgeladen werden, da der Synchronisierungsstand nicht lesbar ist ({ $why }). Der nächste Lauf liefert Details.
azdrive-sync-sent-again = { $count ->
        [one] Die behaltene Datei geht mit der nächsten Synchronisierung wieder auf das Laufwerk.
       *[other] Die { $count } behaltenen Dateien gehen mit der nächsten Synchronisierung wieder auf das Laufwerk.
    }
azdrive-sync-problem = { $code ->
        [symlink-skipped] Ein Link (wird nie verfolgt)
        [special-file] Keine normale Datei
        [bad-name] Ein Name, der nicht synchronisiert werden kann
        [bad-remote-name] Ein Name auf dem Laufwerk, den kein System führen kann
        [invalid-here] Ein Name, den dieser Computer nicht führen kann (bleibt auf dem Laufwerk)
        [portability] Ein Name, den ein anderes System nicht führen kann
        [display-risk] Ein irreführender Name
        [name-collision] Zwei Namen, die dieser Datenträger für einen hält
        [type-conflict] Hier eine Datei, auf dem Laufwerk ein Ordner (oder umgekehrt)
        [through-link] Innerhalb eines Links: Aus Sicherheitsgründen übersprungen
        [link-refused] Ein Link von einem anderen Gerät (nicht angelegt)
        [mount-point] Ein anderer Datenträger im Ordner
        [hardlink] Ein harter Link auf eine Datei außerhalb des Ordners
        [unreadable] Nicht lesbar
        [changed-during-sync] Während der Synchronisierung geändert (beim nächsten Mal)
        [settling] Gerade geändert (wird synchronisiert, sobald Ruhe ist)
        [save-in-progress] Eine App speichert sie gerade
        [locked] Von einer anderen App gesperrt
        [too-large] Zu groß
        [disk-reserve] Nicht genug freier Platz auf diesem Computer
        [disk-full] Der Datenträger dieses Computers ist voll
        [quota-exceeded] Das Laufwerk ist voll
        [transient] Das Laufwerk hat dafür versagt (wird erneut versucht)
        [rate-limited] Das Laufwerk bat zu warten
        [remote-offline] Das Laufwerk ist nicht erreichbar
        [sign-in-needed] Erneut anmelden (Änderungen bleiben erhalten)
        [update-needed] AzDrive aktualisieren, um dieses Laufwerk zu synchronisieren
        [remote-entry-unreadable] Der Eintrag auf dem Laufwerk ist nicht lesbar (hier bleibt alles, wie es ist)
        [remote-index-unreadable] Index des Laufwerks nicht lesbar (lokal unverändert)
        [remote-rollback] Laufwerk lieferte einen älteren Stand (lokal unverändert)
        [server-restored] Das Laufwerk wurde aus seiner Sicherung wiederhergestellt
        [hash-mismatch] Die Daten des Laufwerks sind beschädigt (die alte Version bleibt)
        [decompression-bomb] Eine komprimierte Datei, größer als angegeben
        [mass-delete-held] Viele Löschungen warten auf Bestätigung
        [loop-frozen] Wiederholte Änderungen angehalten: wartet auf Entscheidung
        [deleted-elsewhere-kept] Auf einem anderen Gerät gelöscht, während dieses fort war: behalten
        [root-missing] Der Ordner fehlt (ein Datenträger nicht verbunden?)
        [root-replaced] Der Ordner ist nicht der verbundene
        [state-reset] Neu verbunden (keine Dateien gelöscht)
        [ignore-change] Nach einer Änderung der Ignorier-Datei nicht mehr synchronisiert
        [renamed-to-invalid] Umbenannt in einen Namen, den ein anderes System nicht führen kann
        [busy] Andere Geräte änderten das Laufwerk ständig (wird erneut versucht)
        [io-error] Ein Lese- oder Schreibvorgang schlug fehl
        [conflict-held] Ein Konflikt wartet auf Entscheidung
        [uploads-paused] Hochladen pausiert, bis zur Antwort
        [held-back] Wartet auf ein freies Netz
        [server-moved] Das Laufwerk hat eine neue Adresse (lokal unverändert)
        [read-only] Das Laufwerk nimmt gerade keine neuen Dateien an (hier behalten)
        [xattrs-not-synced] Attribute und Tags werden nicht synchronisiert (der Inhalt schon)
        [watch-limited] Einige Ordner werden nicht überwacht: Änderungen dort werden eine Minute später gefunden
        [unchecked] Eine Prüfung entfiel: Dieser Computer konnte sie nicht beantworten
       *[other] Nicht synchronisiert
    }
azdrive-sync-none = Noch kein Laufwerk wird mit einem Ordner synchronisiert: Das Menü eines Cloud-Laufwerks in der Navigationsleiste (oder Freigeben > Mit einem Ordner synchronisieren) verbindet es mit einem.
azdrive-sync-freed = { $count ->
        [one] Eine Datei wurde
       *[other] { $count } Dateien wurden
    } auf diesem Computer freigegeben; das Laufwerk behält sie.
azdrive-sync-freed-kept = „{ $name }“ bleibt: { $why }.
azdrive-sync-pinned = { $count ->
        [one] Ein Element wird
       *[other] { $count } Elemente werden
    } immer auf diesem Computer behalten.
azdrive-sync-unpinned = { $count ->
        [one] Ein Element wird
       *[other] { $count } Elemente werden
    } nicht mehr immer auf diesem Computer behalten.
azdrive-sync-deleted = { $count ->
        [one] Eine Datei ist
       *[other] { $count } Dateien sind
    } gelöscht; die nächste Synchronisierung löscht sie auf dem Laufwerk.
azdrive-sync-fetched = { $count ->
        [one] Eine Datei heruntergeladen.
       *[other] { $count } Dateien heruntergeladen.
    }
azdrive-sync-pair-type-folder = Den Ordner auf diesem Computer eingeben.
azdrive-sync-pair-whole-path = Den ganzen Pfad des Ordners eingeben (er beginnt oben auf dem Datenträger).
azdrive-sync-pair-synced = Dieses Laufwerk wird schon mit einem Ordner synchronisiert.
azdrive-sync-pair-taken = { $folder } wird schon mit einem anderen Laufwerk synchronisiert; einen Ordner außerhalb davon wählen.
azdrive-sync-pair-not-shown = Der Ordner muss im Startordner oder in einem als Laufwerk hinzugefügten Ordner liegen, damit AzDrive ihn anzeigen kann.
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
azdrive-shortcut-delete = Löschen (ein lokales Laufwerk behält es in seinem Papierkorbordner)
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
azdrive-find-status-contents = Durchsuche Dateiinhalte… { $n } gefunden
azdrive-find-status-drive-names = Durchsuche die Namen des Laufwerks… { $n } gefunden
azdrive-find-status-cached = Durchsuche die letzte Auflistung, dann die Cloud… { $n } gefunden
azdrive-find-status-cloud = Durchsuche Namen in der Cloud (langsamer)… { $n } gefunden
azdrive-find-status-searching = Suche… { $n } gefunden
azdrive-find-status-stopped = Die Suche wurde beendet: { $error }
azdrive-find-none = Keine Elemente entsprechen der Suche.
azdrive-find-status-found = { $count ->
        [one] { $n } Element gefunden
       *[other] { $n } Elemente gefunden
    }
azdrive-find-status-found-first = { $count ->
        [one] { $n } Element gefunden (die ersten)
       *[other] { $n } Elemente gefunden (die ersten)
    }
azdrive-find-note-index-contents = Die Namen des Laufwerks kommen aus seinem Index auf diesem Computer, die Dateiinhalte aus seinem Suchindex („Dieses Laufwerk indizieren“).
azdrive-find-note-index = Die Namen des Laufwerks kommen aus seinem Index auf diesem Computer; „Dieses Laufwerk indizieren“ (Registerkarte „Suche“) durchsucht auch die Inhalte seiner Dateien.
azdrive-find-note-cloud-contents = Ein Cloud-Laufwerk wird über eine Auflistung aller Dateien unter diesem Ordner nach Namen durchsucht (langsamer als ein Ordner auf diesem Computer), die Dateiinhalte über seinen Suchindex.
azdrive-find-note-cloud = Ein Cloud-Laufwerk wird über eine Auflistung aller Dateien unter diesem Ordner nach Namen durchsucht: langsamer als ein Ordner auf diesem Computer, und Dateiinhalte werden nicht durchsucht.
azdrive-find-empty-searching = Suche…
azdrive-find-empty-cloud = Die Suche hat die Namen in diesem Ordner und allen Ordnern darunter angesehen; die Dateien eines Cloud-Laufwerks werden nicht gelesen.
azdrive-find-empty-contents = Die Suche hat die Namen und die Inhalte der Dateien in diesem Ordner und allen Ordnern darunter angesehen.
azdrive-find-empty-names = Die Suche hat die Namen in diesem Ordner und allen Ordnern darunter angesehen; „Dateiinhalte“ (Registerkarte „Suche“) liest auch die Dateien.
azdrive-index-status-looking = Indizierung: Sichte die Dateien…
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
azdrive-sync-lookup-online-only = Verfügbar, wenn online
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
azdrive-preview-play = Wiedergabe
azdrive-preview-video-note = { $name } (H.264, nur Bild)
azdrive-details-recovery-health = Zustand der Wiederherstellung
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
    } im Stammverzeichnis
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
azdrive-folder-unreadable-detail = Siehe Fehlermeldung oben; Aktualisieren (F5) versucht es erneut.
azdrive-folder-empty = Dieser Ordner ist leer.
azdrive-folder-empty-detail = Dateien vom eigenen Computer hier ablegen oder „Neuer Ordner“ (oder „Hochladen“) auf der Registerkarte „Start“ verwenden.
azdrive-folder-filter-none-detail = Die Suche betrachtet die Namen in diesem Ordner.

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
azdrive-side-unlock = Mit dem Wiederherstellungscode entsperren…
azdrive-side-rotate = Ich wurde gehackt: neue Schlüssel…
azdrive-side-lockdown = Mit dem Wiederherstellungscode sperren…
azdrive-side-contacts-recover = Mit Vertrauenskontakten wiederherstellen…
azdrive-side-remove-drive = „{ $name }“ entfernen…
azdrive-side-unpinned = „{ $name }“ wurde aus den Favoriten entfernt
azdrive-side-drop-folders = Ordner auf den Favoriten ablegen, um sie anzuheften.
azdrive-side-pinned = { $count ->
        [one] Ein Ordner wurde
       *[other] { $count } Ordner wurden
    } an die Favoriten angeheftet.
azdrive-side-state-busy = Synchronisierung läuft
azdrive-side-state-locked = Seine Schlüssel liegen im Schlüsselbund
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
azdrive-keyring-denied = Der Schlüsselbund hat abgelehnt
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
azdrive-keyring-not-forgotten = Ein Schlüssel des entfernten Laufwerks konnte nicht aus dem Schlüsselbund genommen werden:
azdrive-keyring-forget-by-hand = Er kann dort bleiben: Kein Programm verwendet ihn mehr.
azdrive-forget-keys-kept = Die Schlüssel von „{ $name }“ und die dafür bezahlten Monate bleiben auf diesem Computer: Diese könnten der einzige Weg ins Laufwerk sein. Diese gehen erst, wenn sein Wiederherstellungscode geprüft und dem Azlin-Server bekannt ist, keine Schlüsseländerung offen ist und die bezahlten Monate auch im Laufwerk liegen. Das Laufwerk erneut hinzufügen, abschließen, was offen ist, den Code prüfen und das Laufwerk dann noch einmal entfernen. Wenn eine nie abgeschlossene Schlüsseländerung sie festhält, beendet nur eine neue Schlüsseländerung das: im Menü des Laufwerks „Ich wurde gehackt: neue Schlüssel“.
azdrive-forget-bridge-busy = Die Brücke arbeitet noch. Entfernen Sie das Laufwerk, wenn sie fertig ist.
azdrive-forget-busy-title = Laufwerk wird entfernt
azdrive-forget-busy = Entferne „{ $name }“ von diesem Computer: Schlüssel, Kopien, Indizes und Einstellungen.
azdrive-forget-failed = „{ $name }“ steht noch in der Liste: { $why }. Noch einmal entfernen, um den Rest zu versuchen.
azdrive-forget-bridge-mail = { $n ->
    [one] „{ $name }“ bleibt: Die Azlin-Brücke hat eine nicht gesendete E-Mail. Schalten Sie die Brücke zuerst aus.
   *[other] „{ $name }“ bleibt: Die Azlin-Brücke hat { $n } nicht gesendete E-Mails. Schalten Sie die Brücke zuerst aus.
}
azdrive-forget-bridge-on = „{ $name }“ bleibt: Die Azlin-Brücke hat sich nicht beendet. { $why }
azdrive-forget-grant-kept = Ein anderes Laufwerk ist bei { $provider } angemeldet, deshalb blieb die Anmeldung dieses Laufwerks bestehen: Es kann dieselbe sein. Um sie zu beenden, die App unter den Apps mit Zugriff im eigenen { $provider }-Konto entfernen.
azdrive-forget-grant-in-account = { $provider } kann eine Anmeldung nicht von hier aus beenden. Um die dieses Laufwerks zu beenden, die App unter den Apps mit Zugriff im eigenen Konto entfernen: { $page }
azdrive-forget-grant-not-ended = Die Anmeldung bei { $provider } konnte nicht beendet werden ({ $why }): Die Anmeldung bleibt gültig, bis die App unter den Apps mit Zugriff im eigenen { $provider }-Konto entfernt wird.
azdrive-side-sign-in-again = Erneut anmelden…
azdrive-keyring-saved = „{ $name }“ ist gespeichert; seine Schlüssel liegen im Schlüsselbund des Systems.
azdrive-keyring-not-saved = Die Schlüssel von „{ $name }“ konnten nicht gespeichert werden:
azdrive-keyring-kept-until-close = Diese bleiben erhalten, bis AzDrive geschlossen wird.
azdrive-keyring-bridge-unreadable = Das Passwort der Brücke konnte nicht gelesen werden:
azdrive-keyring-bridge-new = „Neues Passwort“ drücken
azdrive-unlock = Entsperren
azdrive-unlock-drives = Laufwerke entsperren
azdrive-unlock-bar-one = „{ $name }“ ist gesperrt: Seine Schlüssel liegen im Schlüsselbund dieses Computers und werden beim Entsperren gelesen.
azdrive-unlock-bar-many = { $count } Laufwerke sind gesperrt: Deren Schlüssel liegen im Schlüsselbund dieses Computers und werden beim Entsperren gelesen.
azdrive-unlock-locked = Dieses Laufwerk ist gesperrt
azdrive-unlock-locked-detail = Seine Schlüssel liegen im Schlüsselbund dieses Computers. „Entsperren“ liest sie aus; das System fragt dabei eventuell nach dem Passwort oder Touch ID.
azdrive-locked = „{ $name }“ ist gesperrt: Seine Schlüssel sind nicht mehr im Speicher von AzDrive.
azdrive-side-unlock-keys = Entsperren
azdrive-side-lock-keys = Sperren
azdrive-presence-forget = ein Laufwerk und seine Schlüssel entfernen
azdrive-presence-rotate = neue Schlüssel für ein Laufwerk erstellen
azdrive-presence-add-device = ein weiteres Gerät ein Laufwerk öffnen lassen
azdrive-presence-add-code = einen weiteren Wiederherstellungscode für ein Laufwerk erstellen
azdrive-presence-remove-code = einen Wiederherstellungscode eines Laufwerks entfernen
azdrive-presence-cancelled = Abgebrochen: keine Änderungen vorgenommen.
azdrive-presence-failed = Bestätigung fehlgeschlagen: keine Änderungen vorgenommen.
azdrive-presence-unavailable = Keine Änderungen vorgenommen: Dieser Computer kann die Identität nicht prüfen (kein Fingerabdruckleser, kein Sperrpasswort), und das Laufwerk wurde nicht gefunden.
azdrive-presence-name-title = Bestätigen: { $name }
azdrive-presence-name-what = Sie wollen { $action }. Da dieser Computer keinen Fingerabdruckleser und kein Sperrpasswort hat, tippen Sie zum Fortfahren den Namen des Laufwerks ein.
azdrive-presence-name-label = Name des Laufwerks eingeben: { $name }
azdrive-presence-name-wrong = Falscher Laufwerksname. Keine Änderungen vorgenommen.
azdrive-presence-name-confirm = Bestätigen
azdrive-os-cannot-open = Das System konnte { $path } nicht öffnen.
azdrive-os-not-a-url = { $url } ist keine URL: { $detail }
azdrive-list-folder-failed = Der Ordner konnte nicht aufgelistet werden:
azdrive-deleted-for-good = { $count ->
        [one] Ein Element wurde endgültig gelöscht.
       *[other] { $count } Elemente wurden endgültig gelöscht.
    }
azdrive-deleted-with-history = { $count ->
        [one] Ein Element wurde gelöscht.
       *[other] { $count } Elemente wurden gelöscht.
    } „Wiederherstellen auf den Stand von…“ im Menü des Laufwerks holt { $count ->
        [one] es
       *[other] sie
    } { $days } Tage lang zurück.
azdrive-trashed = { $count ->
        [one] Ein Element wurde
       *[other] { $count } Elemente wurden
    } in den Papierkorbordner verschoben. Rückgängig holt { $count ->
        [one] es
       *[other] sie
    } zurück.
azdrive-delete-failed = Konnte nicht gelöscht werden:
azdrive-rename-failed = „{ $name }“ konnte nicht umbenannt werden:
azdrive-create-failed = „{ $name }“ konnte nicht erstellt werden:
azdrive-undone = Rückgängig gemacht
azdrive-restoring-from-trash = { $count ->
        [one] Lege ein Element zurück
       *[other] Lege { $count } Elemente zurück
    }…
azdrive-restored-from-trash = { $count ->
        [one] Ein Element wurde dorthin zurückgelegt, wo es war.
       *[other] { $count } Elemente wurden dorthin zurückgelegt, wo sie waren.
    }
azdrive-restore-trash-failed = Konnte nicht zurückgelegt werden:
azdrive-undo-failed = Konnte nicht rückgängig gemacht werden:
azdrive-zipped = In „{ $name }“ komprimiert ({ $size }).
azdrive-zip-failed = Konnte nicht komprimiert werden:
azdrive-settings-not-saved = Die Einstellungen konnten nicht gespeichert werden:
azdrive-index-not-removed = Der Index konnte nicht entfernt werden: { $detail }
azdrive-drives-file-unreadable = Die Laufwerksdatei konnte nicht gelesen werden: { $detail }
azdrive-name-empty = Ein Name darf nicht leer sein.
azdrive-name-reserved = „{ $name }“ ist reserviert
azdrive-name-forbidden-chars = Ein Name darf keines dieser Zeichen enthalten: \ / : * ? " < > |
azdrive-name-control-chars = Ein Name darf keine Steuerzeichen enthalten.
azdrive-name-unusable = Dieser Computer kann diesen Namen nicht verwenden: { $why }
azdrive-copy-word = Kopie

## Periods and lockdowns

azdrive-new-device = Zu „{ $drive }“ wurde ein neues Gerät hinzugefügt ({ $member }). Nicht Sie? Sperren Sie das Laufwerk in AzDrive: im Menü des Laufwerks, „Ich wurde gehackt“.
azdrive-recovery-used = Der Wiederherstellungscode von „{ $drive }“ wurde benutzt, um es zu sperren. In { $hours ->
        [0] weniger als einer Stunde
        [one] einer Stunde
       *[other] { $hours } Stunden
    } ({ $at }) übernimmt dieses Gerät das Laufwerk, und jedes andere Gerät verliert es. Wenn Sie das nicht waren, brechen Sie es jetzt in AzDrive ab.
azdrive-lockdown-pending = Eine Sperrung mit dem Wiederherstellungscode steht bis { $until } an: Dann verliert jedes andere Gerät dieses Laufwerk. Wenn Sie das nicht waren, brechen Sie sie jetzt mit Ihrem Wiederherstellungscode ab.
azdrive-lockdown-cancel = Sperrung abbrechen
azdrive-period-not-bought = Der nächste Monat von „{ $drive }“ konnte { $tries } Mal hintereinander nicht gekauft werden: { $why }. AzDrive versucht es jede Stunde wieder.
azdrive-lockdown-cancelled = Die Sperrung mit dem Wiederherstellungscode wurde abgebrochen. Wenn Sie sie nicht gestartet haben, hat jemand Ihren Wiederherstellungscode: Erstellen Sie einen neuen (im Menü des Laufwerks: Ich wurde gehackt: neue Schlüssel).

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
azdrive-bridge-leave-again = Erneut versuchen
azdrive-bridge-still-in = Die Brücke hat „{ $name }“ verlassen, ihr Zugriff ist aber noch nicht beendet.
azdrive-bridge-still-in-reason = Grund: { $why }
azdrive-bridge-drives-not-read = Die Laufwerksliste der Brücke lässt sich nicht lesen: { $why }
azdrive-bridge-device-left = Die Brücke steht noch in der Geräteliste des Laufwerks. Entfernen Sie sie dort. { $why }
azdrive-bridge-new-password = Neues Passwort
azdrive-bridge-working = Einen Moment…
azdrive-bridge-failed = Das hat nicht geklappt:
azdrive-bridge-no-sending = Um aus anderen Programmen E-Mails zu senden, richten Sie diese Adresse zuerst in AzMail ein. Drücken Sie danach hier „Ändern“ und „Einrichten“.
azdrive-bridge-running = Die Azlin-Brücke läuft auf diesem Computer: Mit diesen Einstellungen und dem Passwort der Brücke verbinden (Finder: Gehe zu > Mit Server verbinden; Explorer: Netzlaufwerk verbinden).
azdrive-bridge-not-running = Die Azlin-Brücke ist eingerichtet, läuft aber nicht.
azdrive-bridge-start-failed = Die Brücke ist nicht gestartet: { $why }
azdrive-bridge-port-taken = Ein anderes Programm benutzt Port { $port } dieses Computers. Die Brücke kann nicht starten und bekommt beim nächsten Start ein neues Passwort.
azdrive-bridge-renewed = Die Brücke hat ein neues Passwort. Tragen Sie es in Ihren anderen Programmen ein.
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
azdrive-bridge-mail-not-counted = Ob E-Mails auf das Senden warten, ist nicht bekannt: { $why }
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
azdrive-bridge-password-copied = Das Passwort der Brücke wurde kopiert: Dort einfügen, wo das andere Programm nach dem Passwort fragt. Es verschwindet in einer Minute wieder aus der Zwischenablage.

## Panes

azdrive-pane-details = Details

## Recovery health

azdrive-method-code = Wiederherstellungscode
azdrive-method-contacts = Vertrauenskontakte
azdrive-method-device = Ein anderes Gerät
azdrive-method-passkey = Passkey
azdrive-health-line = { $health ->
        [green] Grün
        [yellow] Gelb
       *[red] Rot
    }: { $methods ->
        [one] 1 Methode
       *[other] { $methods } Methoden
    }, { $checked ->
        [never] der Code nie geprüft
       *[other] der Code geprüft am { $checked }
    }
azdrive-health-add-method = eine zweite Methode hinzufügen
azdrive-health-check-code = den Code prüfen (Optionen > Laufwerke > Testen)
azdrive-health-new-code = einen neuen Wiederherstellungscode erstellen
azdrive-health-older-code = einen neuen Wiederherstellungscode erstellen: der jetzige ist von der älteren, kürzeren Art (128 Bit, 26 Zeichen)
azdrive-health-not-registered = der Azlin-Server hat den Wiederherstellungscode noch nicht: AzDrive sendet ihn bei jedem Start erneut
azdrive-kit-not-active-yet = Das Notfallkit kommt, sobald der Azlin-Server diesen Code hat (AzDrive registriert ihn und versucht es bei jedem Start erneut): Bis dahin kann der Code das Laufwerk weder sperren noch finden.
azdrive-enc-key-refused = Der Azlin-Server hat den Wiederherstellungscode von „{ $name }“ abgelehnt ({ $why }): Einen neuen Code erstellen (das Menü des Laufwerks: Ich wurde gehackt: neue Schlüssel) und sein Kit drucken.
azdrive-invite-title = Gerät hinzufügen
azdrive-invite-making = Beitrittscode wird erstellt…
azdrive-invite-what = Öffnen Sie auf dem anderen Gerät AzDrive > Laufwerk hinzufügen > Code eingeben, und fügen Sie diesen Beitrittscode für „{ $name }“ ein, scannen Sie den QR-Code oder öffnen Sie die Datei. Der Code gilt einmal und enthält den Schlüssel des Laufwerks: Schicken Sie ihn nie per E-Mail oder an andere Personen.
azdrive-invite-save = In eine Datei speichern…
azdrive-invite-file-name = AzDrive Beitrittscode.txt
azdrive-invite-not-made = Es wurde kein Beitrittscode erstellt: { $why }
azdrive-invite-seal-damaged = Der Beitrittscode ist beschädigt: Einen neuen Code erstellen.
azdrive-join-invite-left-title = Beitrittscode noch gültig
azdrive-join-invite-left = „{ $name }“ wurde verbunden und der Schlüssel lokal gespeichert. Die Einladungsdatei ließ sich jedoch nicht vom Laufwerk löschen ({ $why }), sodass der Code weiterhin funktioniert. Wenn ihn jemand gesehen haben könnte, neue Schlüssel erstellen (Laufwerksmenü > Ich wurde gehackt: neue Schlüssel).
azdrive-add-joining = Trete dem Laufwerk bei…
azdrive-add-not-joined = Dem Laufwerk wurde nicht beigetreten: { $why }
azdrive-method-code-checked = Geprüft am { $on }
azdrive-method-code-no-checks = keine weiteren Prüfungen
azdrive-method-code-next = nächste Prüfung am { $on }
azdrive-method-code-never = Nie zurückgetippt: Einen neuen Wiederherstellungscode erstellen
azdrive-method-contacts-none = Keine
azdrive-method-contacts-handed = { $handed } von { $total } Anteilen übergeben ({ $names })
azdrive-method-contacts-too-few = { $handed } von { $total } Anteilen übergeben ({ $names }): zwei öffnen den Code
azdrive-method-devices = { $count ->
        [0] Keine gezählt
        [one] 1 anderes Gerät hat den Schlüssel
       *[other] { $count } andere Geräte haben den Schlüssel
    }
azdrive-method-passkey-later = Noch nicht: Ein Passkey kommt mit einem späteren AzDrive
azdrive-methods-warning = Weniger als zwei Wege zurück: Mit nur einem führt sein Verlust zur Aussperrung aus dem Laufwerk. Vertrauenskontakte oder ein anderes Gerät hinzufügen.

## The emergency kit and the drills

azdrive-kit-title = Azlin-Notfallkit
azdrive-kit-generic-name = das Azlin-Laufwerk
azdrive-kit-only-key = Dies ist der einzige Schlüssel zu Ihren Dateien. Azlin kann ihn nicht zurücksetzen: Ohne diesen Code und ohne Ihre Geräte kann niemand sie öffnen, auch Azlin nicht.
azdrive-kit-keep-apart = Bewahren Sie ihn getrennt von Ihren Computern und Telefonen auf: in einer Schublade zu Hause, in einem Tresor oder auf einem USB-Stick an einem sicheren Ort. Geben Sie ihn nie auf einer Website ein und schicken Sie ihn nie jemandem.
azdrive-kit-how-to-use = So verwenden Sie ihn in AzDrive: im Menü des Laufwerks „Mit dem Wiederherstellungscode entsperren“ auf einem Computer, auf dem das Laufwerk ist, oder „Mit dem Wiederherstellungscode sperren“, wenn Ihre Geräte verloren oder in fremden Händen sind.
azdrive-kit-whoever-has-it = Wer diese Seite hat, kann Ihr Laufwerk anfordern. Ihre Geräte erfahren es sofort, und eine Wiederherstellung damit wartet 48 Stunden, damit sie sie stoppen können.
azdrive-kit-code-label = Wiederherstellungscode
azdrive-kit-qr-label = Wiederherstellungscode als QR-Code
azdrive-kit-for-drive = Für das Laufwerk „{ $name }“, erstellt am { $made }.
azdrive-kit-for-generic = Für { $name }, erstellt am { $made }.
azdrive-kit-no-pdf = Der PDF-Writer von azul hat keine Datei erstellt (ein Build ohne sein `pdf`-Feature?).
azdrive-kit-print = Drucken…
azdrive-kit-save-pdf = Als PDF speichern…
azdrive-kit-usb = Auf USB-Stick speichern…
azdrive-kit-take-photo = Oder fotografieren Sie diesen QR-Code mit Ihrem Telefon und bewahren Sie das Foto offline auf.
azdrive-kit-print-open = Es ist im PDF-Betrachter geöffnet: Von dort drucken. AzDrive löscht diese Kopie, wenn der Dialog geschlossen wird.
azdrive-kit-print-failed = Es konnte nicht zum Drucken geöffnet werden: { $why }
azdrive-kit-saved = { $name } gespeichert
azdrive-kit-not-saved = Es wurde nicht gespeichert.
azdrive-kit-usb-title = Auf USB-Stick speichern
azdrive-kit-writing = Speichere in { $folder }…
azdrive-kit-written = Auf dem Stick gespeichert: { $path }
azdrive-kit-not-written = Konnte nicht gespeichert werden: { $why }
azdrive-drill-what = Eine kurze Prüfung, ob der Wiederherstellungscode von „{ $name }“ noch funktioniert: Tippen Sie ihn aus Ihrem Notfallkit ab (Groß- oder Kleinschreibung, mit oder ohne Bindestriche). Er wird auf diesem Computer geprüft und nirgends gespeichert.
azdrive-drill-code = Wiederherstellungscode
azdrive-drill-later = Später
azdrive-drill-stop = Prüfungen beenden
azdrive-drill-check = Prüfen
azdrive-drill-title = Haben Sie Ihr Notfallkit noch?
azdrive-drill-passed-title = Notfallkit funktioniert
azdrive-drill-passed-next = Das ist der Wiederherstellungscode von „{ $name }“. AzDrive fragt am { $day } wieder.
azdrive-drill-passed = Das ist der Wiederherstellungscode von „{ $name }“.
azdrive-drill-not-the-code = Das ist nicht der Wiederherstellungscode dieses Laufwerks. Wenn das Kit verloren ist, einen neuen Code erstellen (im Menü des Laufwerks: Ich wurde gehackt: neue Schlüssel) und sein Kit drucken.
azdrive-drill-not-a-code = Kein gültiger Wiederherstellungscode: erwartet 52 Buchstaben und Ziffern in 13 Gruppen zu je vier. Ein Code aus 26 Buchstaben und Ziffern in fünf Gruppen, vor 2026-12 erstellt, gilt ebenfalls.
azdrive-drill-not-this-drives = Das ist nicht der Wiederherstellungscode dieses Laufwerks.
azdrive-drill-wrap-of-another-key = Der gespeicherte Wiederherstellungsschlüssel gehört zu einem anderen Laufwerksschlüssel als dem auf diesem Computer, sodass dieser Code hier das Laufwerk nicht öffnet. Von einem aktuellen Gerät erneut beitreten oder über „Ich wurde gehackt: neue Schlüssel“ einen neuen Code erstellen.
azdrive-drill-not-checked = Der Code konnte nicht geprüft werden
azdrive-drill-stopped = Keine weiteren Prüfungen des Wiederherstellungscodes: Zwei gedruckte Anteile sind ein zweiter Weg zur Wiederherstellung.
azdrive-method-test = Testen
azdrive-method-add = Hinzufügen…
azdrive-method-remove = Entfernen
azdrive-method-count-again = Erneut zählen
azdrive-recovery-none = Noch kein verschlüsseltes Laufwerk: Das Menü eines Azlin-Laufwerks in der Navigationsleiste bietet „Dieses Laufwerk verschlüsseln“.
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
azdrive-contacts-file-other-suite = Der Schlüssel für { $name } gehört zur Suite { $found }, Anteile werden aber für Schlüssel der Suite 4 versiegelt. { $name } bitten, AzDrive zu aktualisieren und eine neue Kontaktschlüssel-Datei zu schicken.
azdrive-contacts-file-damaged = Die Schlüsseldatei für { $name } ist beschädigt. { $name } bitten, sie erneut zu schicken.
azdrive-contacts-file-unreadable = Die Datei für { $name } ließ sich nicht lesen: { $why }
azdrive-contacts-key-twice = { $name } hat den Kontaktschlüssel einer Person darüber.
azdrive-contacts-two-shares = Zwei Anteile geben den Code zurück: Die Antworten von zwei Kontakten einfügen (oder ihre gedruckten Anteile abtippen).
azdrive-contacts-shares-no-code = Diese zwei Anteile geben keinen Code zurück: Einer ist vertippt oder gehört zu einem Code, der vor dem letzten erstellt wurde.
azdrive-contacts-label-drive = des Laufwerks „{ $name }“
azdrive-contacts-label-generic = eines Azlin-Laufwerks
azdrive-share-title = Azlin-Wiederherstellungsanteil
azdrive-share-subtitle = Anteil { $index } von { $of }, für { $name }, erstellt am { $day }.
azdrive-share-one-of-three = Dies ist einer von drei Teilen eines Wiederherstellungscodes für { $drive }. Ein Teil allein genügt nicht; zwei zusammen stellen den Code wieder her.
azdrive-share-keep-safe = Bewahren Sie es an einem sicheren Ort auf. Der Besitzer des Laufwerks bittet Sie vielleicht eines Tages darum, wenn seine Computer und sein Kit verloren sind. Geben Sie es nur ihm: Treffen Sie ihn oder rufen Sie ihn unter einer Nummer an, die Sie kennen – niemals wegen einer E-Mail oder Nachricht, die Sie nicht erwartet haben.
azdrive-share-how-to-use = Er tippt den Text unten in AzDrive ein (im Menü des Laufwerks „Mit Vertrauenskontakten wiederherstellen“) oder scannt den QR-Code. Seine Geräte werden benachrichtigt, und die Wiederherstellung wartet 48 Stunden.
azdrive-share-label = Anteil
azdrive-share-qr-label = Anteil als QR-Code
azdrive-contacts-forgotten = Die Vertrauenskontakte werden nicht mehr gezählt. Deren Anteile geben den Wiederherstellungscode weiterhin zurück: Um sie nutzlos zu machen, einen neuen Code erstellen (im Menü des Laufwerks: Ich wurde gehackt: neue Schlüssel).
azdrive-contacts-copied = Kopiert: In eine Nachricht an diese Person einfügen.
azdrive-contacts-add-what = Drei Vertrauenskontakte bekommen je einen Anteil des Wiederherstellungscodes. Zwei Anteile zusammen ergeben den Code, einer allein ist nutzlos. Eine Wiederherstellung wartet 48 Stunden, damit Ihre Geräte sie abbrechen können.
azdrive-contacts-add-keys = Für jemanden mit AzDrive die Kontaktschlüssel-Datei wählen, die sein AzDrive erstellt hat (Optionen > Laufwerke > Vertrauenskontakt werden). Das Feld leer lassen, um seinen Teil stattdessen zu drucken.
azdrive-contacts-add-code = Wiederherstellungscode (aus dem Notfallkit)
azdrive-contacts-person = Person { $n }
azdrive-contacts-name = Name
azdrive-contacts-key-placeholder = Kontaktschlüssel-Datei (leer: drucken)
azdrive-contacts-choose = Wählen…
azdrive-contacts-choose-title = Kontaktschlüssel-Datei
azdrive-contacts-make = Anteile erstellen
azdrive-contacts-add-title = Vertrauenskontakte für „{ $name }“
azdrive-contacts-made-what = Jedes Teil seiner Person geben. Ein versiegeltes öffnet sich nur in ihrem AzDrive: Es mit einer beliebigen Nachricht schicken. Ein gedrucktes ist Papier: Es ihr selbst geben.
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
azdrive-contacts-answer-what = Jemand bittet um Ihr Teil eines Wiederherstellungscodes. Betrüger geben sich als Freunde aus: Antworten Sie nur, wenn der Besitzer Sie selbst gefragt hat – treffen Sie ihn oder rufen Sie ihn unter einer Nummer an, die Sie kennen – und sein Bildschirm diese Sicherheitsnummer zeigt:
azdrive-contacts-answer-safe = Der Anteil allein öffnet das Laufwerk nicht; die anderen Geräte werden benachrichtigt und können die Wiederherstellung 48 Stunden lang stoppen.
azdrive-contacts-send-answer = Diese Antwort an sie schicken:
azdrive-contacts-numbers-match = Nummern stimmen: { $label } ({ $day })
azdrive-contacts-numbers-match-older = Älterer Anteil: { $label } ({ $day })
azdrive-contacts-answer-title = Prüfen, wer fragt
azdrive-contacts-recover-test-what = Schicken Sie diese Anfrage zum Testen an zwei Ihrer Vertrauenskontakte. Die Antworten werden auf diesem Computer geprüft, das Laufwerk wird nicht gesperrt.
azdrive-contacts-recover-what = Diese Anfrage an zwei der Vertrauenskontakte schicken und sie anrufen oder treffen: Die Kontakte antworten nur, wenn die Sicherheitsnummer auf ihrem Bildschirm diese ist.
azdrive-contacts-answers = Die Antworten der Kontakte (azlin-share-reply:...) oder gedruckte Anteile (S1-..., S2-...)
azdrive-contacts-recover = Wiederherstellen
azdrive-contacts-test-title = Vertrauenskontakte von „{ $name }“ testen
azdrive-contacts-recover-title = „{ $name }“ wiederherstellen
azdrive-contacts-rebuilt-what =
    Die Vertrauenskontakte haben den Wiederherstellungscode von „{ $name }“ wiederhergestellt. Die Sperre läuft{ $until ->
        [none] { "" }
       *[other] { " " }bis { $until }
    }: Die anderen Geräte werden benachrichtigt und können sie abbrechen. Danach das Laufwerk hier mit diesem Code öffnen (Laufwerksmenü > Mit dem Wiederherstellungscode entsperren).
azdrive-contacts-write-it-down = Schreiben Sie ihn auf, oder speichern Sie ein neues Notfallkit:
azdrive-contacts-rebuilt-title = Wiederherstellungscode wiederhergestellt
azdrive-contacts-check-code-first = Dieser Computer kennt den Wiederherstellungsschlüssel des Laufwerks noch nicht: Zuerst einmal den Code prüfen (Optionen > Laufwerke > Testen).
azdrive-contacts-no-share-held = Dieser Computer bewahrt für niemanden einen Anteil auf (zuerst einen Anteil annehmen).
azdrive-contacts-not-a-request = Das ist keine Anfrage (azlin-recover:...).
azdrive-contacts-old-request = Diese Anfrage stammt aus einem älteren AzDrive. Die Person, die wiederherstellt, bitten, AzDrive zu aktualisieren und eine neue Anfrage zu schicken.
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
azdrive-contacts-old-code = Die zwei Anteile ergeben einen Code, aber nicht den dieses Laufwerks: Diese gehören zu einem Code, der vor dem letzten erstellt wurde. Die Kontakte erneut hinzufügen.
azdrive-contacts-tested-title = Vertrauenskontakte funktionieren
azdrive-contacts-tested = Erfolgreich geprüft: Zwei Anteile stellen den Code wieder her. Es erfolgte keine Sperrung.
azdrive-contacts-held-key-only = Ein Kontaktschlüssel gesendet, noch kein Anteil angenommen
azdrive-contacts-held-taken = Ein Anteil { $label }, angenommen am { $day }
azdrive-contacts-held = Ein Anteil { $label }
azdrive-contacts-held-none = Keine. Wenn Sie jemand als Vertrauenskontakt eintragen möchte, erstellen Sie hier einen Schlüssel.
azdrive-contacts-be-contact = Vertrauenskontakt werden…
azdrive-contacts-take = Anteil annehmen…
azdrive-contacts-help = Bei Wiederherstellung helfen…

## Encrypted drives

azdrive-enc-err-no-key = dieser Computer hat keinen Schlüssel für das Laufwerk
azdrive-enc-err-no-index = dieser Build von AzDrive hat keinen Laufwerksindex, um verschlüsselte Laufwerke zu öffnen
azdrive-enc-err-device-no-key = Dieses Gerät hat keinen Schlüssel für das Laufwerk.
azdrive-enc-err-made-later = Das Laufwerk existierte zu diesem Zeitpunkt noch nicht. Einen späteren Zeitpunkt wählen.
azdrive-enc-err-code-mismatch = Dieser Wiederherstellungscode passt nicht zum Wiederherstellungsschlüssel des Laufwerks.
azdrive-enc-err-no-lockdown-pending = Es wartet keine Sperrung mehr. Entweder wurde sie zurückgenommen, oder ihre Frist ist abgelaufen und das Laufwerk wurde übergeben – der Azlin-Server sagt nicht, was von beidem. Die Geräte des Laufwerks ansehen, bevor auf eines von beiden vertraut wird.
azdrive-enc-err-no-recovery-key = Das Laufwerk hat keinen Wiederherstellungsschlüssel bei seinem Azlin-Server (sein Wiederherstellungsblatt wurde erstellt, bevor AzDrive einen registriert hat).
azdrive-enc-groups-and = { $rest } und { $last }
azdrive-enc-confirm-title = „{ $name }“ verschlüsseln?
azdrive-enc-confirm-cannot-tell = Dieses Laufwerk enthält bereits Dateien, zeigt aber keine Schlüsseldateien, und dieser Computer hat keinen Schlüssel dafür. Ist es schon verschlüsselt, hier abbrechen und „Mit dem Wiederherstellungscode entsperren…“ wählen. Nur verschlüsseln, wenn es noch nie verschlüsselt war.
azdrive-enc-confirm-1 = Seine Dateien werden auf diesem Computer verschlüsselt, bevor sie ihn verlassen: Azlin speichert Chiffretext unter zufälligen Namen, ohne die Namen oder Ordner der Dateien.
azdrive-enc-confirm-2 = Dieser Computer bewahrt den Schlüssel des Laufwerks in seinem Schlüsselbund auf. Andere Computer bekommen ihn mit einem Beitrittscode von einem, der ihn hat.
azdrive-enc-confirm-3 = Sie bekommen einen WIEDERHERSTELLUNGSCODE: den einzigen Weg zurück, wenn jeder Computer mit dem Schlüssel verloren ist. Azlin kann ihn nicht zurücksetzen.
azdrive-enc-confirm-4 = Dann werden die Dateien des Laufwerks in die Verschlüsselung verschoben. Das läuft im Hintergrund und macht dort weiter, wo es aufgehört hat, falls AzDrive geschlossen wird.
azdrive-enc-encrypt = Verschlüsseln
azdrive-enc-hide = Ausblenden
azdrive-enc-sheet-check = Der Code ist jetzt verdeckt. Zur Prüfung, dass er vorliegt, die Gruppen { $groups } des Codes von der eigenen Kopie eintippen:
azdrive-enc-sheet-next = Wenn er sicher aufbewahrt ist, verdeckt der nächste Schritt den Code und fragt nach den Gruppen { $groups }, getippt von der eigenen Kopie – dem gedruckten Kit, der gespeicherten Datei, dem Passwort-Manager. Ihn von diesem Bildschirm einzufügen zeigt nur, dass die Felder funktionieren.
azdrive-enc-sheet-hide = Code verdecken und prüfen
azdrive-enc-sheet-show = Code wieder zeigen
azdrive-enc-group = Gruppe { $n }
azdrive-enc-written-down = Ich habe ihn aufgeschrieben
azdrive-enc-sheet-title = Wiederherstellungscode
azdrive-enc-unlock-what = Dieser Computer hat keinen Schlüssel für dieses Laufwerk. Seinen Wiederherstellungscode eintippen (Groß- oder Kleinschreibung, mit oder ohne Bindestriche), um den Schlüssel hier zu behalten.
azdrive-enc-unlock = Entsperren
azdrive-enc-unlock-title = „{ $name }“ entsperren
azdrive-enc-lock-down = Sperren
azdrive-enc-lockdown-title = „{ $name }“ sperren
azdrive-enc-rotate-title = Neue Schlüssel für „{ $name }“?
azdrive-enc-rotate-when = Das verwenden, wenn ein Computer, ein Telefon oder ein Schlüssel dieses Laufwerks in fremden Händen sein könnte.
azdrive-enc-rotate-1 = 1. Das Laufwerk wird gesperrt: Jeder andere Computer, jeder Schlüssel und jeder freigegebene Link verliert sofort den Zugriff.
azdrive-enc-rotate-2 = 2. Das Laufwerk bekommt einen neuen Schlüssel und einen NEUEN WIEDERHERSTELLUNGSCODE. Der alte Code funktioniert nicht mehr, ebenso wenig die weiteren erstellten Wiederherstellungscodes (gedruckte Sätze) und die Anteile, die vertraute Kontakte vom alten Code halten.
azdrive-enc-rotate-3 = 3. Die anderen Computer treten mit einem neuen Beitrittscode von diesem erneut bei; Links werden erneut freigegeben; eingehende E-Mails bekommen einen neuen Ablageschlüssel.
azdrive-enc-rotate-then = Danach wird empfohlen, jede Datei neu zu verschlüsseln: Dann öffnen sich die Dateien, wie sie jetzt sind, nicht mehr mit dem alten Schlüssel.
azdrive-enc-rotate-history = Ältere Versionen der Dateien und der Papierkorb bleiben nach dem Wechsel lesbar, damit eine Wiederherstellung auf einen Zeitpunkt davor funktioniert. Diese bleiben auch für jeden lesbar, der den alten Schlüssel hatte und den Speicher erreichen kann, bis sie ablaufen: Neue Schlüssel können das nicht zurücknehmen.
azdrive-enc-rotate-button = Sperren, Schlüssel ändern
azdrive-enc-reencrypt-title = Jede Datei neu verschlüsseln?
azdrive-enc-reencrypt-why = Empfohlen nach einer Kompromittierung. Die Dateien von „{ $name }“ liegen jetzt unter dem neuen Schlüssel, aber jede Datei hat noch ihren eigenen alten Dateischlüssel: Wer die Daten des Laufwerks und seinen alten Schlüssel vor der Sperrung kopiert hat, könnte diese Kopien lesen. Ältere Versionen im Verlauf des Laufwerks bleiben mit dem alten Schlüssel lesbar, bis sie ablaufen.
azdrive-enc-reencrypt-how = Das Neuverschlüsseln schreibt jede Datei mit neuen Schlüsseln neu. Es läuft im Hintergrund und macht dort weiter, wo es aufgehört hat, falls AzDrive geschlossen wird.
azdrive-enc-reencrypt-button = Alles neu verschlüsseln
azdrive-enc-only-azlin = Nur ein Azlin-Laufwerk kann verschlüsselt werden.
azdrive-enc-only-azlin-lockdown = Nur ein Azlin-Laufwerk kann gesperrt werden.
azdrive-enc-rotating-title = Schlüssel werden geändert
azdrive-enc-rotating = Sperre das Laufwerk, erstelle dann seinen neuen Schlüssel und seinen Wiederherstellungscode…
azdrive-enc-reencrypting = Verschlüssele die Dateien von „{ $name }“ im Hintergrund neu.
azdrive-enc-encrypting-title = Laufwerk wird verschlüsselt
azdrive-enc-encrypting = Erstelle die Schlüssel des Laufwerks (der Schutz des Wiederherstellungscodes dauert ein paar Sekunden)…
azdrive-enc-groups-wrong = Die Gruppen { $groups } stimmen nicht alle mit dem Code überein. Nachsehen, was aufgeschrieben wurde: Die Einrichtung ist fertig, wenn sie stimmen.
azdrive-enc-migrating-title = Dateien werden verschlüsselt
azdrive-enc-migrating = Verschlüssele die Dateien von „{ $name }“. Das lässt sich ausblenden: Es läuft im Hintergrund weiter und macht dort weiter, wo es aufgehört hat, falls AzDrive geschlossen wird.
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
azdrive-enc-migrated-changed = Einige haben sich inzwischen geändert: „Verschlüsseln“ verschiebt sie erneut.
azdrive-enc-migrate-stopped = Das Verschlüsseln von „{ $name }“ wurde angehalten: { $why }. Es setzt beim nächsten Mal hier fort.
azdrive-enc-rotated = „{ $name }“ ist gesperrt und hat neue Schlüssel: { $members } andere Geräte/Einladungen entfernt, { $codes } weitere Wiederherstellungscodes entfernt, { $links } Freigabelinks widerrufen. Alte Anteile vertrauter Kontakte sind ungültig; neu einrichten.
azdrive-enc-rotated-mail = Eingehende E-Mails haben einen neuen Ablageschlüssel: Ihn dem Mail-Worker (AzMail oder azdrive cloud mail-drop) geben.
azdrive-enc-not-rotated = Die neuen Schlüssel sind nicht fertig
azdrive-enc-not-rotated-why = { $why }. Auf diesem Computer erneut versuchen: Eine angehaltene Schlüsseländerung macht dort weiter, wo sie aufgehört hat. Bis sie fertig ist, sich nicht auf den alten Wiederherstellungscode verlassen; der am Ende gezeigte Code ist der aufzubewahrende.
azdrive-enc-rotated-left-over = Die neuen Schlüssel sind eingerichtet. Diese Reste der Änderung konnten nicht entfernt werden (sie schaden nicht; die nächste Schlüsseländerung räumt sie auf): { $what }
azdrive-enc-reencrypted = { $count ->
        [one] Eine Datei
       *[other] { $count } Dateien
    } von „{ $name }“ { $count ->
        [one] hat
       *[other] haben
    } neue Schlüssel: Die Dateien, wie sie jetzt sind, öffnen sich nicht mehr mit dem alten Schlüssel. Die älteren Versionen und der Papierkorb tun es noch, bis sie ablaufen.
azdrive-enc-reencrypt-damaged = { $count ->
        [one] Eine beschädigte Datei blieb,
       *[other] { $count } beschädigte Dateien blieben,
    } wie sie waren.
azdrive-enc-reencrypt-stopped = Das Neuverschlüsseln von „{ $name }“ wurde angehalten: { $why }. Es setzt beim nächsten Mal hier fort.
azdrive-enc-key-not-registered = Der Wiederherstellungscode von „{ $name }“ ist noch nicht registriert ({ $why }): AzDrive sendet ihn beim nächsten Start und jeden Tag erneut. Bis dahin entsperrt er die Dateien des Laufwerks, kann es aber nicht sperren, und der Zustand des Laufwerks ist rot.
azdrive-enc-locked-title = „{ $name }“ ist gesperrt
azdrive-enc-locked = Die Sperrung mit dem Wiederherstellungscode ist{ $until ->
        [none] { "" }
       *[other] { " " }bis { $until }
    } ausstehend: Das Laufwerk nimmt keine Schreibvorgänge an, und ein Gerät des Besitzers kann sie noch abbrechen. Dann verliert jedes andere Gerät und jeder Schlüssel das Laufwerk, und dieser Computer behält es.
azdrive-enc-not-locked = Das Laufwerk wurde nicht gesperrt
azdrive-enc-checking-title = Wiederherstellungscode wird geprüft
azdrive-enc-checking = Gleiche den Wiederherstellungsschlüssel des Laufwerks mit dem Code ab (ein paar Sekunden)…
azdrive-enc-lockdown-bad-code = Ungültiger Wiederherstellungscode (52 Buchstaben und Ziffern in 13 Gruppen zu je vier, oder 26 in fünf Gruppen bei einem Code von vor 2026-12) oder der Azlin-Server des Laufwerks fehlt.
azdrive-enc-locking-title = Laufwerk wird gesperrt
azdrive-enc-locking = Signiere die Sperrung mit dem Wiederherstellungscode…

## A user's own errors

azdrive-err-not-found = „{ $name }“ existiert nicht.
azdrive-err-invalid-name = „{ $name }“ ist kein gültiger Name: { $reason }
azdrive-err-range = Der angeforderte Bereich liegt außerhalb von „{ $name }“.
azdrive-err-io = Dateifehler: { $detail }
azdrive-err-unsupported = Noch nicht unterstützt: { $detail }

## The sync on a metered network

azdrive-sync-status-metered = Angehalten (getaktetes Netzwerk)
azdrive-sync-status-locked = Gesperrt (wartet auf „Entsperren“)

## Encrypted drives at the purchase

azdrive-enc-your-new-drive-encrypted = Das neue Laufwerk ist auf diesem Computer verschlüsselt: Niemand sonst – auch Azlin nicht – kann seine Dateien öffnen. Dieser Wiederherstellungscode ist der einzige Weg zurück, wenn jeder Computer mit dem Laufwerk verloren ist.
azdrive-enc-write-down-print-save = Ihn aufschreiben, ausdrucken oder das Notfallkit speichern und getrennt von diesem Computer aufbewahren (ein Tresor ist ein guter Ort). Er wird nirgends gespeichert: Dies ist das einzige Mal, dass er angezeigt wird.
azdrive-enc-from-computer-lost-drive = Von einem Computer ohne Zugriff startet der Wiederherstellungscode eine 48-stündige Sperre (keine Schreibvorgänge, mit demselben Code abbrechbar). Danach verlieren alle anderen Geräte und Schlüssel den Zugriff und nur dieser Computer behält das Laufwerk.
azdrive-enc-lockdown-started-recovery-code = Eine mit dem Wiederherstellungscode gestartete Sperrung wird nur mit dem Wiederherstellungscode abgebrochen: Wer ihn hat, gewinnt. Den Code des Laufwerks aus seinem Notfallkit eintippen.
azdrive-enc-cancel-lockdown = Sperrung abbrechen
azdrive-enc-your-current-recovery-code = Aktueller Wiederherstellungscode, falls vorhanden
azdrive-enc-token-server-takes-new = Der Azlin-Server nimmt den neuen Code nur mit der Signatur des aktuellen an. Ohne ihn bekommt das Laufwerk trotzdem neue Schlüssel, aber der alte Code kann das Laufwerk weiterhin sperren und Sperrungen abbrechen.
azdrive-enc-sheet-title-new = Wiederherstellungscode des neuen Laufwerks
azdrive-enc-code-copied = Kopiert: Jetzt in den Passwort-Manager einfügen – die Zwischenablage wird in einer Minute geleert.
azdrive-enc-cancel-title = Sperrung von „{ $name }“ abbrechen
azdrive-enc-finishing-title = Verschlüsselung wird abgeschlossen
azdrive-enc-finishing = Erstelle einen neuen bestätigten Wiederherstellungscode (der frühere unbestätigte Code wird ungültig)…
azdrive-enc-setting-up-title = Verschlüsselung wird eingerichtet
azdrive-enc-setting-up = Jede Datei des Laufwerks wird auf diesem Computer verschlüsselt, bevor sie ihn verlässt. Erstelle die Schlüssel des Laufwerks und seinen Wiederherstellungscode (ein paar Sekunden)…
azdrive-enc-new-drive-ready = „{ $name }“ ist bereit: auf diesem Computer verschlüsselt, sein Notfallkit eingerichtet.
azdrive-enc-err-keeps-previous-code = der Azlin-Server behält den bisherigen Wiederherstellungscode des Laufwerks: Er nimmt einen neuen nur mit der Signatur des aktuellen an (ihn unter „Ich wurde gehackt: neue Schlüssel“ eintippen)
azdrive-enc-not-current-code = Das ist nicht der aktuelle Wiederherstellungscode; ältere rotierte Codes sind ungültig.
azdrive-enc-new-drive-not-encrypted = { $why }. Das Laufwerk wurde erstellt, ist aber noch nicht verschlüsselt. Im Menü „Dieses Laufwerk verschlüsseln…“ wählen, bevor Dateien hochgeladen werden.
azdrive-enc-new-drive-encrypted-elsewhere = { $name } wurde auf dem Computer verschlüsselt, auf dem es gekauft wurde. Es hier mit einer Einladung von diesem Computer öffnen oder über „Mit dem Wiederherstellungscode entsperren…“ im Menü.
azdrive-enc-new-code-old-key = Der Wiederherstellungsschlüssel von „{ $name }“ gehört zu einem anderen Laufwerksschlüssel als dem auf diesem Computer. Von einem aktuellen Gerät erneut beitreten oder mit dem Wiederherstellungscode entsperren; es wurde keine Änderung vorgenommen.
azdrive-enc-new-code-wrap-moved = Der Wiederherstellungsschlüssel von „{ $name }“ wurde gleichzeitig geändert, daher wurde nichts überschrieben. Das Laufwerk erneut öffnen und noch einmal versuchen.
azdrive-enc-new-code-failed = Ein neuer Wiederherstellungscode für „{ $name }“ wurde nicht erstellt: { $why }. Das Laufwerk ist verschlüsselt und die Dateien sind nicht betroffen; AzDrive erstellt den Code beim nächsten Öffnen des Laufwerks erneut.
azdrive-enc-no-token-server-here = Der Azlin-Server des Laufwerks ist hier nicht bekannt.
azdrive-enc-cancelling-title = Sperrung wird abgebrochen
azdrive-enc-cancelling = Signiere den Abbruch mit dem Wiederherstellungscode…

## Lockdowns, the metered network, paper

azdrive-lockdown-needs-encryption = Eine Sperrung mit dem Wiederherstellungscode wird mit dem Code abgebrochen, den dieses AzDrive (ohne Verschlüsselung gebaut) nicht lesen kann.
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
azdrive-sync-health-low-data = Modus „Wenig Daten“
azdrive-sync-health-offline = offline
azdrive-sync-health-full = synchronisiert mit voller Geschwindigkeit
azdrive-sync-health-gentle = synchronisiert schonend
azdrive-sync-health-slow = synchronisiert langsam, große Dateien warten
azdrive-sync-health-waits = wartet auf ein Netzwerk
azdrive-paper-send-to = Senden an:

## A banned drive, a drive's space

azdrive-ban-refused = Dieses Laufwerk ist gesperrt ({ $reason }): Es nimmt keine Uploads, neuen Ordner oder Links an. Die Dateien auf diesen Computer kopieren, bevor es geschlossen wird.
azdrive-ban-sync-paused = Hochladen pausiert: Dieses Laufwerk ist gesperrt ({ $reason }) und nimmt keine neuen Dateien an.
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
    } noch nicht nach { $folder } kopiert ({ $names }). AzDrive versucht es beim nächsten Blick wieder.
azdrive-archive-rescue-no-space = Auf diesem Computer ist zu wenig Platz, um das Laufwerk zu kopieren: { $needed } nötig, { $free } frei. Platz schaffen oder es mit „Alles auf diesen Computer kopieren“ an einen anderen Ort kopieren.
azdrive-archive-rescue-why-disk-space = verfügbarer Speicherplatz nicht lesbar
azdrive-archive-rescue-note-room-unknown = freier Speicherplatz des Datenträgers nicht lesbar: Kopieren beginnt ohne Prüfung des Platzbedarfs ({ $why })
azdrive-archive-rescue-note-unrecorded = { $count ->
        [one] 1 Datei lag
       *[other] { $count } Dateien lagen
    } im Ordner, ohne dass ein Eintrag belegt, dass diese Kopie sie geschrieben hat: Die Kopie lässt sie unverändert, und eine Änderung auf dem Laufwerk erreicht sie nicht
azdrive-archive-rescue-problem-record = Kopieren der Dateien dieses Laufwerks nach { $folder } übersprungen: Sicherungseintrag nicht lesbar ({ $why }). Nächster Versuch beim nächsten Blick.
azdrive-archive-rescue-problem-list = Kopieren der Dateien dieses Laufwerks nach { $folder } fehlgeschlagen: Liste des Laufwerks nicht lesbar ({ $why }). Nächster Versuch beim nächsten Blick.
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
azdrive-archive-back = „{ $drive }“ ist zurück. Seine Dateien sind dort, wo sie zuletzt lagen.
azdrive-archive-get-back = Mein Laufwerk zurückholen
azdrive-archive-pay = Bezahlen und wiederherstellen
azdrive-archive-proving = Prüfe den Besitz von „{ $drive }“ …
azdrive-archive-proof-failed = Der Besitz von „{ $drive }“ ließ sich nicht nachweisen: { $why }
azdrive-archive-no-key-here = Dieser Computer hat keinen Schlüssel von „{ $drive }“. Den Wiederherstellungscode des Laufwerks eingeben, um den Besitz nachzuweisen.
azdrive-archive-no-key-at-all = „{ $drive }“ hat weder Wiederherstellungscode noch Geräteschlüssel zur Eigentumsprüfung und kann nicht wiederhergestellt werden.
azdrive-archive-wrong-key = Dieser Schlüssel gehört nicht zu „{ $drive }“: Den Wiederherstellungscode dieses Laufwerks oder einen Computer nehmen, der es vor der Sperre benutzt hat.
azdrive-archive-try-again = Der Nachweis für „{ $drive }“ hat zu lange gedauert. Noch einmal versuchen.
azdrive-archive-not-locked = „{ $drive }“ ist bereits entsperrt.
azdrive-archive-not-paid = Die Zahlung für „{ $drive }“ ist noch nicht angekommen: Sobald sie bezahlt ist, nennt AzDrive sie im Nachweis erneut.
azdrive-archive-other-tier = Diese Zahlung gilt für eine andere Größe als „{ $drive }“: Ein gesperrtes Laufwerk kommt in seiner eigenen Größe zurück; die Größe lässt sich ändern, sobald das Laufwerk zurück ist.
azdrive-archive-code-title = „{ $name }“ zurückholen
azdrive-archive-code-why = Dieses Laufwerk wurde gesperrt, weil es unbezahlt blieb. Azlin speichert von niemandem Namen oder Adresse, daher weist nur der Wiederherstellungscode des Laufwerks nach, dass es dem Besitzer gehört. Ihn eingeben und dann bezahlen, um das Laufwerk zurückzubekommen.
azdrive-archive-sync-locked = Gesperrt seit { $locked }: Seine Dateien sind in einer Offline-Kopie, die hier bleiben
azdrive-archive-sync-restoring = Kommt aus seiner Offline-Kopie zurück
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
azdrive-usage-nearly-full = „{ $name }“: Das Laufwerk ist fast voll ({ $about ->
        [yes] etwa { $used } von { $quota } belegt, nach der Komprimierung gezählt, auf diesem Computer geschätzt
       *[no] { $used } von { $quota } belegt, nach der Komprimierung gezählt
    }): Speicherplatz freigeben{ $bigger ->
        [none] .
       *[other] { " " }oder auf { $bigger } umstellen (Verlängern, dann den Tarif wählen).
    }
azdrive-usage-full = „{ $name }“: Das Laufwerk ist voll ({ $about ->
        [yes] etwa { $used } von { $quota } belegt, nach der Komprimierung gezählt, auf diesem Computer geschätzt
       *[no] { $used } von { $quota } belegt, nach der Komprimierung gezählt
    }): Neue Dateien werden abgelehnt, bis Speicherplatz frei wird{ $bigger ->
        [none] .
       *[other] { " " }oder das Laufwerk auf { $bigger } umgestellt ist (Verlängern, dann den Tarif wählen).
    }

## Cash by post

azdrive-cash-waiting = Warte auf den Brief: Bargeld per Post braucht eine Weile, AzDrive sieht einmal am Tag nach.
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
azdrive-cash-copy-keep = Bewahren Sie das auf; AzDrive fügt Ihr Laufwerk hinzu, sobald das Geld angekommen ist.
azdrive-cash-copy-daily = Bargeld per Post dauert einige Tage. AzDrive prüft einmal täglich ohne gesonderte Benachrichtigung; schauen Sie alle ein bis zwei Tage wieder rein.
azdrive-cash-copy-lost = Falls dieser Computer verloren geht: Öffnen Sie AzDrive auf einem anderen Computer, wählen Sie Laufwerk hinzufügen > Code eingeben, und tippen Sie den Code unten ein oder scannen Sie seinen QR-Code.
azdrive-cash-copy-key = Der Abholcode ist der Schlüssel zum Laufwerk: Wer ihn hat, kann das Laufwerk hinzufügen. Bewahren Sie diese Seite wie einen Schlüssel auf, schicken Sie den Code nie jemandem und legen Sie ihn nie dem Bargeld bei.
azdrive-cash-copy-label = Abholcode
azdrive-cash-copy-qr = Derselbe Abholcode als QR-Code: Die Kamera eines Telefons liest ihn, und AzDrive übernimmt den angezeigten Text, wie er ist.
azdrive-cash-slip-amount = Betrag: { $amount } – { $words }.
azdrive-cash-slip-envelope = Legen Sie diesen Zettel und genau { $amount } in bar in den Umschlag.
azdrive-cash-slip-send = Schicken Sie ihn an die Adresse oben. Azlin aktiviert die Bestellung, wenn der Brief angekommen ist; dieser Zettel enthält keinen Schlüssel zum Laufwerk.
azdrive-cash-slip-expires = Die Bestellung endet unbezahlt am { $day }, wenn bis dahin kein Brief angekommen ist.
azdrive-cash-slip-title = Azlin-Barzahlung – Zettel zum Versenden
azdrive-cash-slip-subtitle = Für die Bestellung { $checkout }, { $amount }, erstellt am { $made }.
azdrive-cash-slip-label = Aktivierungscode
azdrive-cash-slip-qr = Derselbe Aktivierungscode als QR-Code, damit Azlin den Zettel zurücklesen kann.
azdrive-cash-ended = Die Barzahlung ist beendet: { $why }.
azdrive-cash-no-token-server = Es ist kein Azlin-Server eingestellt, der nach dem Laufwerk gefragt werden kann: AzDrive mit --token-url starten oder AZLIN_TOKEN_URL setzen.
azdrive-cash-unreadable-code = AzDrive kann das nicht lesen ({ $detail }): Den Abholcode so eintippen, wie die Kopie ihn druckt, oder seinen QR-Code scannen.
azdrive-cash-print-open = Es ist im PDF-Betrachter geöffnet: Von dort drucken. AzDrive löscht diese Kopie beim nächsten Start.
azdrive-cash-both-pages = Beide Seiten speichern oder drucken. Die Kopie behalten; den Zettel mit genau { $amount } in bar an die Adresse darauf schicken.
azdrive-cash-claim-code-is = Der Abholcode (er steht auch auf der Kopie) – ein anderer Computer fügt das Laufwerk damit hinzu:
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
azdrive-add-no-payment-method-app = Für dieses Land wird keine Zahlungsart dieser App angeboten: Die Zahlungsseite öffnet sich im Browser.
azdrive-add-pay = Bezahlen mit
azdrive-add-name-card = Name auf der Karte
azdrive-add-choose-source-first = Zuerst eine Quelle wählen.
azdrive-add-azdrive-browses-source-does = Nur lesen: AzDrive kann diese Quelle nicht ändern.
azdrive-add-name = Name
azdrive-add-wait-step = Auf den laufenden Schritt warten.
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
azdrive-add-refund = Nicht zufrieden? Schreiben Sie uns eine E-Mail: { $page }
azdrive-add-pay-confirming = Bestätige die Zahlung.
azdrive-add-pay-details-first = Zuerst die Zahlungsdaten eingeben.
azdrive-add-sold-by = { $name } – verkauft von { $seller }
azdrive-add-more-sources = { $count } weitere Quellen brauchen einen Build von AzDrive mit OpenDAL oder den Datenbanktreibern.
azdrive-add-sign-in-waiting = Warte auf die Anmeldung im Browser …
azdrive-add-signing-in = Anmeldung läuft …
azdrive-add-signed-in = Bei { $provider } angemeldet. „Laufwerk hinzufügen“ bewahrt das Aktualisierungstoken im Schlüsselbund dieses Computers auf.
azdrive-add-sign-in-runs = Die Anmeldung läuft
azdrive-add-sign-in-again = Erneut bei { $provider } anmelden
azdrive-add-sign-in-to = Bei { $provider } anmelden
azdrive-add-testing = Teste die Verbindung …
azdrive-add-test-failed = Die Verbindung ist fehlgeschlagen: { $why }
azdrive-add-test-runs = Der Verbindungstest läuft.
azdrive-add-save-keys = Schlüssel speichern
azdrive-add-choose-folder = Ordner auswählen
azdrive-add-choose-database = Datenbankdatei auswählen

## Add a drive: sign-in, buying, saving

azdrive-add-cannot-open-source = Diese App kann diese Quelle nicht öffnen.
azdrive-add-no-encryption = Dieser Build von AzDrive kann keine Laufwerke verschlüsseln, und jedes Azlin-Laufwerk wird beim Anlegen verschlüsselt: Er legt keines an.
azdrive-add-sign-in-cancelled = Die Anmeldung wurde abgebrochen.
azdrive-add-sign-in-timed-out = Die Anmeldung kam nicht rechtzeitig zurück. Erneut versuchen.
azdrive-add-sign-in-unsupported = Dieser Computer kann die Anmeldung nicht ausführen: { $why }.
azdrive-add-sign-in-unfinished = Die Anmeldung wurde nicht abgeschlossen: { $why }.
azdrive-add-sign-in-token-failed = Die Tokenanfrage der Anmeldung ist fehlgeschlagen: { $why }
azdrive-add-no-config-folder = Es gibt keinen Konfigurationsordner, in dem das Laufwerk gespeichert werden könnte.
azdrive-add-drive-with-session = „{ $name }“ ist jetzt ein Laufwerk; seine Sitzung liegt im Schlüsselbund des Systems.
azdrive-add-drive-ready = „{ $name }“ ist bereit: Es steht in der Navigationsleiste.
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
azdrive-add-pay-page-open = Die Zahlungsseite ist im Browser geöffnet. Das Laufwerk erscheint hier, sobald die Zahlung durch ist.
azdrive-add-pay-page-open-yourself = Diese Zahlungsseite im Browser öffnen: { $page }. Das Laufwerk erscheint hier, sobald die Zahlung durch ist.
azdrive-add-stopped-waiting-for = Das Warten auf die Zahlung der Bestellung { $checkout } wurde beendet. Eine jetzt geleistete Zahlung bringt das Laufwerk trotzdem: AzDrive fragt im Hintergrund nach und erneut beim nächsten Start.
azdrive-add-stopped-waiting = Warten beendet
azdrive-add-not-made = Das neue Laufwerk konnte nicht erstellt werden: { $why }
azdrive-add-unsaved = { $problem } Das Laufwerk funktioniert, bis AzDrive geschlossen wird; seine Sitzung liegt im Schlüsselbund.
azdrive-add-unsaved-again = { $problem } Das Laufwerk funktioniert, bis AzDrive geschlossen wird; seine Sitzung liegt im Schlüsselbund, und AzDrive fügt es beim nächsten Start erneut hinzu.
azdrive-add-checkout-dropped = Auf die Bestellung { $checkout } wird nicht mehr gewartet: { $why }.
azdrive-add-checkout-taken-back = Die Bestellung { $checkout }: { $why }. Die Bestellung kann zurückkommen - eine Rückerstattung kann scheitern, ein Widerspruch kann gewonnen werden - und dann trifft ihr Laufwerk von selbst hier ein. AzDrive behält die Bestellung und fragt { $days } Tage lang einmal am Tag danach.
azdrive-add-picked-up = Code angenommen. AzDrive fragt jetzt nach dem Laufwerk, dann einmal am Tag, bis das Geld angekommen ist: Bargeld per Post braucht eine Weile.
azdrive-add-claim-not-kept = Der Abholcode wurde nicht gespeichert: { $why }
azdrive-add-months-not-fetched = Die bezahlten Monate der Bestellung { $checkout } konnten nicht abgerufen werden: { $why }.
azdrive-add-months-stopped = Die bezahlten Monate der Bestellung { $checkout } kommen nicht mehr ({ $why }). Wird eine Rückerstattung abgelehnt oder ein Widerspruch gewonnen, liefert AzDrive sie automatisch nach (wöchentliche Prüfung für { $days } Tage).
azdrive-add-checkout-unfinished = Die Bestellung { $checkout } konnte in der Liste des Schlüsselbunds nicht abgeschlossen werden ({ $why }); AzDrive fragt beim nächsten Start erneut danach.
azdrive-receipt-not-kept = Der Beleg der Zahlung konnte auf diesem Computer nicht gespeichert werden: { $why }. Das Laufwerk ist trotzdem bezahlt. Die Zahlungsbestätigung aufbewahren.
azdrive-add-options-failed = Die Zahlungsoptionen konnten nicht geladen werden: { $why }
azdrive-add-options-failed-short = Die Zahlungsoptionen sind noch nicht da. Erneut versuchen.
azdrive-add-options-missing = Der Azlin-Server hat keine Zahlungsoptionen geliefert. Gleich noch einmal versuchen.
azdrive-order-page-not-ours = Die genannte Zahlungsseite gehört nicht zum Azlin-Server; die Bestellung wurde abgebrochen und es wurde nichts abgebucht. Den Azlin-Server in den Einstellungen prüfen.
azdrive-order-price-changed = Der Preis hat sich während der Bestellung von { $shown } auf { $charged } geändert; die Bestellung wurde nicht ausgeführt. Die aktualisierten Preise prüfen und erneut bestellen.
azdrive-order-changed = Der Bestellbetrag wich ab ({ $charged } statt { $shown }); die Bestellung wurde nicht ausgeführt. Die aktualisierten Preise prüfen und erneut bestellen.
azdrive-options-receipts = Belege
azdrive-options-receipts-show = Belege anzeigen
azdrive-receipts-title = Belege
azdrive-receipts-none = Auf diesem Computer liegen noch keine Zahlungen vor.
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
azdrive-receipt-refund = Nicht zufrieden?
azdrive-receipt-refund-says = Schreiben Sie uns eine E-Mail: { $to }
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
azdrive-order-earlier-paid = Die frühere Bestellung ({ $checkout }) ist bereits bezahlt: Das Laufwerk erscheint nach Zahlungsbestätigung; es wurde keine neue Bestellung angelegt.
azdrive-order-earlier-open = Die frühere Bestellung ({ $checkout }) ist noch offen, daher startet AzDrive keine weitere. Gleich noch einmal versuchen.
azdrive-order-no-room = { $waiting } offene Bestellungen warten noch. Diese zuerst bezahlen oder abschließen.
azdrive-order-not-kept = Der Schlüsselbund hat die Bestellung nicht gespeichert ({ $why }), deshalb wurde sie nicht gesendet.
azdrive-order-lock-unread = Die Preisbindung des Laufwerks konnte nicht geprüft werden ({ $why }); es wurde keine Bestellung ausgelöst. Das Laufwerk öffnen und erneut versuchen.
azdrive-renew-lock-unread = Die Preisbindung des Laufwerks kann gerade nicht gelesen werden. Das Laufwerk öffnen und erneut versuchen.
azdrive-order-not-shown-paid = Die Bestellung { $checkout } ist bezahlt: Das Laufwerk kommt, sobald die Zahlung bestätigt ist.
azdrive-order-not-shown-open = Die Bestellung { $checkout } konnte nicht geschlossen werden und kann noch bezahlt werden: Das Laufwerk kommt, wenn sie bezahlt wird.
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
        [one] 1 Monat wurde für „{ $drive }“ gekauft. Er wird beim nächsten Blick auf das Laufwerk hinzugefügt, innerhalb weniger Stunden.
       *[other] { $months } Monate wurden für „{ $drive }“ gekauft. Der erste wird beim nächsten Blick auf das Laufwerk hinzugefügt, innerhalb weniger Stunden, jeder weitere eine Woche vor dem Ende des bezahlten Zeitraums.
    }
azdrive-tier-change-bought = Der neue Tarif für „{ $drive }“ ist bezahlt. Ein Upgrade gilt innerhalb weniger Stunden, ein Downgrade ab dem Ende des bezahlten Zeitraums.
azdrive-tier-change-waits = „{ $drive }“ wechselt am Ende des bezahlten Zeitraums in den kleineren Tarif, ab { $at }.
azdrive-tier-change-too-full = „{ $drive }“ passt noch nicht in den kleineren Tarif: Geben Sie zuerst { $free } frei. Der neue Tarif beginnt danach.
azdrive-tier-changed = „{ $drive }“ ist jetzt auf { $tier }{ $days ->
        [0] .
       *[other] ; seine restliche bezahlte Zeit zählt { $days } Tage davon.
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
azdrive-notice-not-saved = Der Preishinweis konnte nicht im Laufwerk gespeichert werden:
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
azdrive-add-no-sign-in-for = Eine Quelle vom Typ { $scheme } meldet sich nicht an; ihr Formular nimmt ihre Schlüssel.
azdrive-add-missing-client = Um sich bei { $provider } anzumelden, braucht AzDrive die dafür registrierte OAuth-Client-ID: { $variable } oder { $setting } in der gemeinsamen Azlin-Konfiguration (~/.azlin/config.json) setzen.
azdrive-add-no-refresh-token = { $provider } hat kein Aktualisierungstoken geliefert, deshalb konnte das Laufwerk nicht angemeldet bleiben. Erneut anmelden und den Offlinezugriff erlauben.

## Recovery keys (the kit's lookup, a second kit, a key removed)

azdrive-keys-label-second-kit = weiterer Wiederherstellungscode
azdrive-keys-label-findable = Wiederherstellungscode (findet das Laufwerk auf einem neuen Computer)
azdrive-keys-none-known = Dieser Computer kennt keine Wiederherstellungsschlüssel des Laufwerks: Zuerst die Wiederherstellungsschlüssel prüfen.
azdrive-keys-not-this-drives = Das ist kein Wiederherstellungscode dieses Laufwerks (keiner seiner Schlüssel beim Azlin-Server).
azdrive-keys-kit-what = Den Wiederherstellungscode aus dem Notfallkit des Laufwerks eingeben. AzDrive findet das Laufwerk allein anhand des Codes bei seinem Azlin-Server und sperrt es dann für diesen Computer: Die anderen Geräte des Laufwerks werden benachrichtigt und haben 48 Stunden Zeit, das zu stoppen.
azdrive-keys-find = Laufwerk suchen
azdrive-keys-kit-title = Laufwerk mit Notfallkit wiederherstellen
azdrive-keys-found-one = Der Code des Kits gehört zu diesem Laufwerk. Für diesen Computer sperren? Seine anderen Geräte werden benachrichtigt und können das innerhalb von 48 Stunden stoppen; danach gehört das Laufwerk diesem Computer.
azdrive-keys-found-several = Der Code des Kits gehört zu diesen Laufwerken. Eines für diesen Computer sperren?
azdrive-keys-found-title = Laufwerk zu diesem Kit
azdrive-keys-add-title = Weiterer Wiederherstellungscode für „{ $name }“
azdrive-keys-add-what = Ein zweites Notfallkit: ein neuer Wiederherstellungscode, der das Laufwerk öffnet wie der erste – für ein Kit, das an einem anderen Ort liegt. Einen Wiederherstellungscode eingeben, den das Laufwerk jetzt hat; dann wird der neue einmal angezeigt, zum Aufschreiben.
azdrive-keys-add-button = Code erstellen
azdrive-keys-findable-title = Notfallkit von „{ $name }“ registrieren
azdrive-keys-findable-what = Auf einem neuen Computer findet das Notfallkit dieses Laufwerk nur, wenn der Code registriert ist. Geben Sie den Wiederherstellungscode ein, um ihn zu registrieren.
azdrive-keys-findable-button = Registrieren
azdrive-keys-remove-title = Wiederherstellungsschlüssel von „{ $name }“ entfernen
azdrive-keys-remove-what = „{ $label }“ kann das Laufwerk dann nicht mehr sperren. Zur Bestätigung einen Wiederherstellungscode des Laufwerks eingeben. Der letzte Schlüssel des Laufwerks bleibt immer.
azdrive-keys-a-code = Ein Wiederherstellungscode des Laufwerks
azdrive-keys-listed = Wiederherstellungsschlüssel beim Azlin-Server ({ $count }, abgerufen am { $day })
azdrive-keys-not-listed = Wiederherstellungsschlüssel beim Azlin-Server: noch nicht abgerufen
azdrive-keys-add-another = Weiteren Wiederherstellungscode hinzufügen…
azdrive-keys-from-before = von früher
azdrive-keys-added-on = hinzugefügt am { $day }
azdrive-keys-key-line = { $label } – { $added }
azdrive-keys-key-line-unverified = { $label } – { $added }, noch nicht bestätigt
azdrive-keys-remove-button = Entfernen…
azdrive-keys-findable-missing = Das Notfallkit ist nicht registriert: Ein neuer Computer findet dieses Laufwerk damit nicht.
azdrive-keys-make-findable = Notfallkit registrieren…
azdrive-keys-never-had = Ein Laufwerk, das dieser Computer nie hatte:
azdrive-keys-recover-kit = Mit Notfallkit wiederherstellen…
azdrive-keys-recover-contacts = Mit Kontakten wiederherstellen…
azdrive-keys-recovering-until = { $drive } wird wiederhergestellt: Seine Sperre steht bis { $until } aus. Danach fügt „Abschließen“ das Laufwerk hier hinzu.
azdrive-keys-recovering = { $drive } wird wiederhergestellt: Seine Sperre steht aus. Danach fügt „Abschließen“ das Laufwerk hier hinzu.
azdrive-keys-finish = Abschließen
azdrive-keys-recovered-name = Wiederhergestelltes Laufwerk
azdrive-keys-no-azlin-server = Dieses AzDrive kennt keinen Azlin-Server.
azdrive-keys-err-no-session = keine aktive Wiederherstellungssitzung auf diesem Computer
azdrive-keys-wrap-not-deleted = Der gespeicherte Wiederherstellungsschlüssel konnte nicht gelöscht werden ({ $why }), der Code bleibt also aktiv. Keine Änderungen vorgenommen; erneut versuchen.
azdrive-keys-drive-not-open = das Laufwerk ist auf diesem Computer nicht geöffnet
azdrive-keys-wrap-lost = Der Azlin-Server hat den Wiederherstellungsschlüssel nicht entfernt ({ $refused }), und die zuvor aus dem Speicher genommene Kopie des Notfallkits ließ sich nicht zurücklegen ({ $why }). Der Code des Kits öffnet das Laufwerk nicht mehr: Erstellen Sie ein neues Kit.
azdrive-keys-left-title = Kopien von Wiederherstellungscodes bleiben
azdrive-keys-left-first = Der Schlüssel ist entfernt, aber der erste Wiederherstellungscode des Laufwerks öffnet es noch: Seine Kopie im Speicher bleibt. Ein Schlüsselwechsel ersetzt sie.
azdrive-keys-left-copies = { $count ->
        [one] Eine Kopie eines Wiederherstellungscodes im Speicher gehört
       *[other] { $count } Kopien von Wiederherstellungscodes im Speicher gehören
    } zu keinem Schlüssel, den der Azlin-Server auflistet (Kits aus der Zeit, bevor Kopien nach ihrem Schlüssel benannt wurden, oder mit früher entferntem Schlüssel). Jede öffnet das Laufwerk noch für alle, die ihren Code haben und den Speicher erreichen. Ein Schlüsselwechsel entfernt sie.
azdrive-keys-left-unreadable = Der Schlüssel ist entfernt. Ob im Speicher noch Kopien von Wiederherstellungscodes liegen, ließ sich nicht prüfen: { $why }
azdrive-keys-found-none = Kein Laufwerk hat diesen Code als Suchschlüssel. Ein Kit, das erstellt wurde, bevor AzDrive Suchschlüssel registrierte, findet sein Laufwerk erst, wenn ein Computer mit dem Laufwerk es erlaubt (Optionen > Laufwerke > Notfallkit registrieren).
azdrive-keys-locked-down-title = Sperrung gestartet
azdrive-keys-locked-down-until = Die Sperre mit dem Code des Kits steht bis { $until } aus: Die anderen Geräte des Laufwerks werden benachrichtigt und können sie stoppen. Danach fügt Optionen > Laufwerke > Abschließen das Laufwerk hier hinzu, und „Mit dem Wiederherstellungscode entsperren“ öffnet es.
azdrive-keys-locked-down-what = Die Sperre mit dem Code des Kits steht aus: Die anderen Geräte des Laufwerks werden benachrichtigt und können sie stoppen. Danach fügt Optionen > Laufwerke > Abschließen das Laufwerk hier hinzu, und „Mit dem Wiederherstellungscode entsperren“ öffnet es.
azdrive-keys-finished = { $drive } gehört jetzt diesem Computer. Es mit dem Code des Kits öffnen: sein Menü > Mit dem Wiederherstellungscode entsperren.
azdrive-keys-not-finished = Die Wiederherstellung von { $drive } ist nicht abgeschlossen: { $why }
azdrive-keys-not-listed-why = Die Wiederherstellungsschlüssel wurden nicht abgerufen: { $why }
azdrive-keys-findable-now = Sein Kit findet das Laufwerk jetzt auf jedem Computer.
azdrive-keys-second-works = Der zweite Wiederherstellungscode funktioniert: Sein Kit getrennt vom ersten aufbewahren.
azdrive-keys-not-findable-yet = Ein Computer, der „{ $name }“ nie hatte, kann es noch nicht über sein Kit finden ({ $why }): Optionen > Laufwerke > Notfallkit registrieren.
azdrive-contacts-err-finds-no-drive = Der Code, den die Anteile zurückgeben, findet kein Laufwerk: Sein Suchschlüssel ist nicht registriert (ein Laufwerk, das vor den Suchschlüsseln eingerichtet wurde). Es über das Menü des Laufwerks auf einem Computer wiederherstellen, der es anzeigt.
azdrive-contacts-err-several-drives = Der Code, den die Anteile zurückgeben, gehört zu mehreren Laufwerken: Stattdessen über das Menü des Laufwerks wiederherstellen.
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
azdrive-pay-note-anonymous = { $method } benötigt keine persönlichen Angaben: keinen Namen, kein Konto, keine E-Mail-Adresse.
azdrive-pay-note-identity-card = { $method }: Das Kartennetz erfährt: { $fields }.
azdrive-pay-note-identity-provider = { $method }: { $provider } fragt auf der eigenen Seite nach: { $fields }.
azdrive-pay-note-identity-app = { $method }: { $provider } braucht mit der Bestellung: { $fields }. AzDrive schickt die Angaben einmal mit und speichert sie nicht.
azdrive-pay-note-files = Die Dateien bleiben verschlüsselt und sind nicht mit der Zahlung verknüpft.
azdrive-pay-note-phone-qr = Einen QR-Code mit der App auf dem Handy scannen; die Zahlungsseite zeigt ihn.
azdrive-pay-note-phone-push = Die Zahlung in der App auf dem Handy bestätigen.
azdrive-pay-note-bank-app = Auf der Zahlungsseite einen Code aus der Banking-App eingeben.
azdrive-pay-note-bank-login = Auf der Website der Bank anmelden und dort die Zahlung bestätigen.
azdrive-pay-note-provider-login = Bei { $method } anmelden und dort die Zahlung bestätigen.
azdrive-pay-note-store-cash = Eine Referenz bekommen und damit im Geschäft oder am Automaten bezahlen; das Laufwerk kommt, sobald das Geld da ist.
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
azdrive-add-country-none = Kein Land heißt so.
azdrive-add-country-pick-first = Zuerst das Wohnsitzland wählen.
azdrive-add-country-continue = Weiter
azdrive-add-country-line = Wohnsitzland: { $country }.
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
azdrive-pay-notice-try-another = Die Zahlung wurde dreimal nicht bestätigt. Eine andere Zahlungsart versuchen.
azdrive-pay-notice-fields-incomplete = Zuerst die Zahlungsdaten ausfüllen.
azdrive-pay-notice-load-failed = Zahlungsseite von { $host } nicht geladen; andere Methode folgt.
azdrive-pay-notice-provider-unavailable = { $provider } ist nicht erreichbar. Eine andere Zahlungsart versuchen.
azdrive-pay-notice-cancelled = Zahlung abgebrochen; es wurde kein Betrag belastet.
azdrive-pay-notice-settles-in-days = Wir fügen das Laufwerk hinzu, sobald die Bank bestätigt. AzDrive kann geschlossen werden.
azdrive-pay-notice-stopped-waiting = Warten beendet. Geht die Zahlung doch noch durch, kommt das Laufwerk automatisch hinzu.
azdrive-pay-notice-declined = Die Zahlung ist nicht durchgegangen: { $why }
azdrive-pay-notice-no-browser = Diese Zahlung kann nicht im Browser geöffnet werden.
azdrive-pay-notice-surface-refused = Die Zahlung konnte nicht in den Browser verlegt werden: { $why }
azdrive-pay-notice-waiting-for-letter = Warte auf den Brief: Bargeld per Post dauert etwas; AzDrive prüft einmal täglich ohne Meldung, in ein paar Tagen wieder nachschauen.
azdrive-pay-notice-checking-earlier = Die letzte Bestellung wird vielleicht noch bezahlt: AzDrive fragt zuerst danach, damit nie doppelt bezahlt wird.
azdrive-pay-notice-earlier-paid = Die letzte Bestellung ist bezahlt: Das Laufwerk kommt, sobald die Zahlung bestätigt ist.
azdrive-pay-notice-earlier-open = Die letzte Bestellung ließ sich nicht schließen und wird vielleicht noch bezahlt. Das Laufwerk kommt, wenn sie bezahlt wird; gleich noch einmal eine neue Bestellung versuchen.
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
azdrive-pay-no-payment = Innerhalb einer Stunde ist keine Zahlung eingegangen. Die Bestellung bleibt erhalten: Eine spätere Zahlung bringt das Laufwerk trotzdem, spätestens beim nächsten Start.
azdrive-pay-no-payment-last = Innerhalb einer Stunde ist keine Zahlung eingegangen (zuletzt: { $last }). Die Bestellung bleibt erhalten: Eine spätere Zahlung bringt das Laufwerk trotzdem, spätestens beim nächsten Start.
azdrive-pay-checkout-ended = Die Bestellung wurde beendet: { $why }.
azdrive-pay-taken-back = Die Bestellung bleibt erhalten: { $why }. Die Bestellung kann zurückkommen, dann trifft ihr Laufwerk von selbst hier ein - inzwischen lässt sich neu bestellen.
azdrive-pay-other-window = Ein anderes AzDrive-Fenster hat diese Bestellung abgeschlossen.
azdrive-pay-checkouts-unread = Die offenen Bestellungen konnten nicht aus dem Schlüsselbund gelesen werden: { $why }
azdrive-pay-claims-no-server = Im Schlüsselbund warten offene Bestellungen, aber es ist kein Azlin-Server eingestellt, um danach zu fragen.
azdrive-add-connection-ok-empty = Verbindung OK: Die Quelle hat geantwortet; sie ist leer.
azdrive-add-connection-ok = Verbindung OK: Die Quelle hat geantwortet und listet ihre Dateien auf.
azdrive-add-checkout-only = Dieser Azlin-Server verkauft Laufwerke nur über eine Bestellung: Er erstellt keine Testlaufwerke. „Kaufen“ verwenden.
azdrive-add-days-not-drive = Der Azlin-Server hat Verlängerungstage statt eines neuen Laufwerks geliefert.
azdrive-pay-err-no-surface = die Antwort enthält keine Zahlungsoberfläche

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
azdrive-form-not-an-address = „{ $field }“ muss eine Adresse mit ihrem Schema sein, etwa { $scheme }://...
azdrive-form-not-a-number = „{ $field }“ muss eine Zahl sein.
azdrive-form-not-on-off = „{ $field }“ muss ein- oder ausgeschaltet sein.
azdrive-form-not-one-of = „{ $field }“ muss eines davon sein: { $words }.
azdrive-form-wrong-scheme = „{ $field }“ muss mit { $schemes } beginnen.
azdrive-form-address-has-login = „{ $field }“ darf keinen Benutzernamen und kein Passwort enthalten: Beides in die eigenen Felder eintragen.
azdrive-form-sends-in-clear = „{ $field }“ würde das Passwort unverschlüsselt über das Internet senden: Die sichere Adresse nehmen (https://, ftps://, rediss://). Ein Server im eigenen Netz darf die einfache nehmen.
azdrive-form-no-credential = „{ $field }“ oder eine andere Anmeldung ist nötig: Ohne eine würde der Dienst die Anmeldedaten nehmen, die dieser Computer gerade hat.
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
azdrive-session-not-saved = Die neue Sitzung von „{ $name }“ konnte nicht im Schlüsselbund gespeichert werden: { $why }. AzDrive behält sie, bis es geschlossen wird; danach muss das Laufwerk erneut hinzugefügt werden.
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

azdrive-pie-no-sync = Synchronisierung inaktiv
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
azdrive-why-picking = Nicht während der Auswahl einer Datei für eine andere App.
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
azdrive-pick-cloud-only = Eine Datei aus einem Cloud-Laufwerk wählen.
azdrive-pick-fetching = Hole die Datei...
azdrive-pick-fetch-failed = Die Datei konnte nicht geholt werden.
azdrive-pick-drive-closed = Das Laufwerk konnte nicht geöffnet werden.

## Der git-Chip am Ende der Adresszeile und sein Schnellwechsler
azdrive-git-chip-detached = { $id } (losgelöst)
azdrive-git-chip-unreadable = git ?
azdrive-git-tip-branch = Dieser Ordner liegt in einem git-Repository, auf dem Branch { $branch }.
azdrive-git-tip-unborn = Dieser Ordner liegt in einem neuen git-Repository; sein Branch { $branch } hat noch keine Commits.
azdrive-git-tip-detached = Dieser Ordner liegt in einem git-Repository beim Commit { $id }, auf keinem Branch (ein losgelöster HEAD).
azdrive-git-tip-bare = Bare-Git-Repository auf { $branch } ohne Arbeitsverzeichnis zum Wechseln.
azdrive-git-tip-linked = Es ist ein verknüpfter Arbeitsbaum eines anderen Repositorys.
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
azdrive-git-no-repository = Dieser Ordner liegt in keinem git-Repository, es gibt also keine Branches zum Wechseln.
azdrive-git-switcher-title = Branch wechseln
azdrive-git-switcher-filter = Branches filtern
azdrive-git-switcher-info = Das sind die Branches dieses Repositorys: zuerst der aktuelle, dann die mit den neuesten Commits. Zum Filtern tippen, mit den Pfeiltasten einen wählen und zum Wechseln die Eingabetaste drücken. AzDrive prüft vorher die nicht committeten Änderungen und wechselt nie über sie hinweg.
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
azdrive-git-switch-carry = Dieser Ordner hat nicht committete Änderungen ({ $changes }). Keine ihrer Dateien ist auf { $branch } anders, deshalb behält git sie beim Wechseln, wie sie sind.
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
azdrive-git-switch-gone = Den Branch { $branch } gibt es nicht mehr. Die Liste schließen und erneut öffnen, um die Branches zu sehen, wie sie jetzt sind.
azdrive-git-switch-bare = Ein Bare-Repository hat keine Arbeitsdateien zum Wechseln.
azdrive-git-switch-failed = AzDrive konnte den Wechsel nicht prüfen: { $detail }
azdrive-git-show-changes = Änderungen zeigen
azdrive-git-show-changes-tip = Führt git status aus
azdrive-git-back = Zurück
azdrive-git-back-tip = Zurück zu den Branches

## Die Befehlszeile am Fuß eines Ordners
azdrive-cli-info = Die Leiste am Fuß des Fensters durchsucht den offenen Ordner und alles darunter, während getippt wird. Eine Zeile, die mit / beginnt, ist ein Befehl: / tippen, um sie aufzulisten. /go <Pfad> geht zu einem Ort oder Ordner (Home/Documents, ~/Pictures, /usr/share, ..). /sh <Befehl> führt einen Befehl in der eigenen Shell aus, im gezeigten Ordner: der Login-Shell, mit den eigenen Rechten und Einstellungen, nicht mehr. Die Befehle des Fensters (/options, /new window, /about, /add drive, /exit) und die Befehle für Objekte (/copy, /paste, /new folder) gibt es auch, und /help listet sie auf. Die Ausgabe erscheint über der Zeile, Strg+C hält einen Befehl an, und die Pfeiltasten holen frühere Zeilen zurück. Strg+F (Cmd+F auf dem Mac) setzt den Fokus in die Leiste. Programme, die den ganzen Bildschirm brauchen, etwa vim oder less, brauchen ein echtes Terminal: Dafür mit „Im Terminal öffnen“ eins öffnen.
azdrive-bar-go = Ordner öffnen
azdrive-bar-sh = Befehl in der Shell ausführen
azdrive-bar-undo = Rückgängig
azdrive-bar-exit = Fenster schließen
azdrive-bar-search-all = Alle Laufwerke durchsuchen
azdrive-bar-scope-folder = Diesen Ordner durchsuchen
azdrive-bar-scope-drive = Dieses Laufwerk durchsuchen
azdrive-bar-scope-all = Alle Laufwerke durchsuchen
azdrive-bar-path-hint = Ein Pfad oder ein Programm braucht einen Befehl davor: /go <Pfad> geht zu einem Ordner, /sh <Befehl> führt einen Befehl in der Shell aus.
azdrive-cli-stop = Anhalten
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
azdrive-cli-typing-info = Der Befehl läuft noch. Um eine Frage von ihm zu beantworten, in seine Ausgabe klicken und dort tippen. Strg+C hält ihn an.
azdrive-cli-running = Läuft…
azdrive-cli-done = Fertig
azdrive-cli-exit-code = Beendet mit Code { $code }
azdrive-cli-ended = Beendet
azdrive-cli-stopped = Angehalten
azdrive-cli-busy = Ein Befehl läuft noch. Warten, bis er fertig ist, oder ihn mit Strg+C anhalten.
azdrive-cli-needs-terminal = { $program } braucht den ganzen Bildschirm und damit ein echtes Terminal. Mit „Im Terminal öffnen“ eins in diesem Ordner öffnen.
azdrive-cli-spawn-failed = Der Befehl konnte nicht gestartet werden: { $detail }
azdrive-cli-why-cloud = Befehle laufen in Ordnern auf diesem Computer, und dieser Ordner liegt in einem Cloud-Laufwerk.
azdrive-cli-why-no-folder = Einen Ordner auf diesem Computer öffnen, um darin Befehle auszuführen.
azdrive-cli-cd-no-home = Es gibt keinen Benutzerordner, zu dem gewechselt werden kann.
azdrive-cli-cd-missing = Es gibt keinen Ordner { $folder }.
azdrive-cli-cd-outside = { $folder } liegt in keinem Laufwerk dieses Computers, das AzDrive zeigt. Den Ordner als Laufwerk hinzufügen, um dorthin zu gehen.
azdrive-cli-action-status = Zeigt den Branch und die nicht committeten Änderungen (git status, kurz).
azdrive-cli-action-log = Zeigt die letzten 30 Commits als Graph.
azdrive-cli-action-git = Führt git mit dem aus, was dahinter getippt wird.
azdrive-cli-action-switch = Öffnet den Schnellwechsler, gefiltert nach dem, was getippt wird.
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
azdrive-preview-details = Über dieses Element
azdrive-sheet-preview = Vorschau
azdrive-sheet-trash = In den Papierkorb verschieben
azdrive-sync-state-error-short = Nicht synchronisiert
azdrive-sheet-share = Teilen
azdrive-share-unavailable = Dieses Gerät hat keine Teilen-Ansicht, der die Datei übergeben werden könnte.
azdrive-share-not-shown = Die Datei konnte nicht geteilt werden: { $why }
azdrive-preview-cut-banner = Nur der Anfang der Datei wird gezeigt
azdrive-preview-cut-detail = Diese Datei ist { $size } groß: die Vorschau zeigt ihren Anfang. Die Datei öffnen, um sie ganz zu lesen.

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
azdrive-forge-open-failed = Konnte nicht geöffnet werden: { $why }
azdrive-forge-no-local-file = In diesem Klon gibt es die Datei { $path } nicht.

# Neuer Ordner aus Vorlage, Als Website verpacken, /deploy (page_deploy.rs, page_templates.rs)
azdrive-menu-new-from-template = Neuer Ordner aus Vorlage
azdrive-menu-package-page = Als Website verpacken
azdrive-ribbon-package-page = Als Website verpacken
azdrive-group-pages = Websites
azdrive-bar-deploy = Ordner als Website bereitstellen
azdrive-template-static = Statische Website
azdrive-template-static-folder = Meine Website
azdrive-template-spa = Single-Page-App (Vite, React, Vue)
azdrive-template-spa-folder = Meine App
azdrive-template-astro = Astro-Website
azdrive-template-astro-folder = Meine Astro-Website
azdrive-template-svelte = SvelteKit-Website
azdrive-template-svelte-folder = Meine SvelteKit-Website
azdrive-template-next = Next.js-Export
azdrive-template-next-folder = Meine Next.js-Website
azdrive-template-remix = Remix-Export
azdrive-template-remix-folder = Meine Remix-Website
azdrive-template-gatsby = Gatsby-Website
azdrive-template-gatsby-folder = Meine Gatsby-Website
azdrive-template-angular = Angular-App
azdrive-template-angular-folder = Meine Angular-App
azdrive-template-docusaurus = Docusaurus-Website
azdrive-template-docusaurus-folder = Meine Docusaurus-Website
azdrive-template-eleventy = Eleventy-Website
azdrive-template-eleventy-folder = Meine Eleventy-Website
azdrive-template-hexo = Hexo-Website
azdrive-template-hexo-folder = Meine Hexo-Website
azdrive-template-hugo = Hugo-Website
azdrive-template-hugo-folder = Meine Hugo-Website
azdrive-template-jekyll = Jekyll-Website
azdrive-template-jekyll-folder = Meine Jekyll-Website
azdrive-template-mkdocs = MkDocs-Website
azdrive-template-mkdocs-folder = Meine MkDocs-Website
azdrive-template-pelican = Pelican-Website
azdrive-template-pelican-folder = Meine Pelican-Website
azdrive-template-sphinx = Sphinx-Website
azdrive-template-sphinx-folder = Meine Sphinx-Website
azdrive-template-vitepress = VitePress-Website
azdrive-template-vitepress-folder = Meine VitePress-Website
azdrive-template-zola = Zola-Website
azdrive-template-zola-folder = Meine Zola-Website
azdrive-template-az-app = Azul-App im Browser
azdrive-template-az-app-folder = Meine Azul-App
azdrive-why-page-local = Eine Website wird aus einem Ordner auf diesem Computer gemacht.
azdrive-why-page-root = Öffnen oder wählen Sie den Ordner der Website. Ein ganzes Laufwerk ist keine Website.
azdrive-page-template-made = Der Ordner „{ $name }“ ist angelegt. Öffnen Sie azproxy.json, tragen Sie dort den Host Ihrer Website ein und verpacken Sie den Ordner dann als Website.
azdrive-page-template-failed = Der Ordner konnte nicht erstellt werden:
azdrive-page-packaging = „{ $name }“ wird als Website verpackt ...
azdrive-page-made = { $files ->
        [one] „{ $name }“ ist eine Website aus einer Datei ({ $size }), Version { $version }, für den Proxy { $proxy }.
       *[other] „{ $name }“ ist eine Website aus { $files } Dateien ({ $size }), Version { $version }, für den Proxy { $proxy }.
    }
azdrive-page-sent = An Besucher gehen { $after } statt { $before }.
azdrive-page-next-place = Die Website ist die Datei { $file } im Laufwerk „{ $drive }“. Der Proxy { $proxy } folgt „{ $object }“ in diesem Laufwerk und holt die Website dort ab. Er antwortet unter { $address }.
azdrive-page-next-link = Die Website ist die Datei { $file }. Veröffentlichen Sie sie unter { $link }, dort folgt ihr der Proxy { $proxy }.
azdrive-page-next-upload = Die Website wurde als { $file } gemacht und im Laufwerk „{ $drive }“ unter „{ $object }“ hochgeladen. Der Proxy { $proxy } folgt ihr dort und holt sie ab. Er antwortet unter { $address }.
azdrive-page-next-file = Die Website ist die Datei { $file }. Mit /deploy legen Sie sie dorthin, wo der Proxy { $proxy } folgt. Direkt auf den Proxy kommt sie mit: azproxy deploy "{ $file }" --proxy { $proxy }
azdrive-page-no-proxy = Von diesem Computer ist kein Proxy installiert. Installieren Sie einen mit: azproxy install --ssh USER@HOST --key DATEI --name NAME
azdrive-page-unknown-proxy = Es gibt hier keinen Proxy namens { $name }. Installiert: { $names }.
azdrive-page-many-proxies = Es sind mehrere Proxys installiert ({ $names }). Geben Sie /deploy und den Namen eines davon ein.
azdrive-page-record-bad = Der Eintrag des Proxys { $name } lässt sich nicht lesen: { $why }
azdrive-page-not-connected = Der Proxy { $name } folgt noch nichts. Verbinden Sie ihn zuerst mit: azproxy connect ORTSDATEI --proxy { $name }
azdrive-page-drive-unrecorded = Der Proxy { $proxy } folgt „{ $object }“, aber sein Eintrag sagt nicht, in welchem Laufwerk. Es wurde nichts abgelegt. Verbinden Sie ihn erneut mit: azproxy connect ORTSDATEI --proxy { $proxy }
azdrive-page-drive-unknown = Der Proxy { $proxy } folgt „{ $object }“ im Laufwerk „{ $drive }“. AzDrive hat auf diesem Computer kein solches Laufwerk. Es wurde nichts abgelegt. Verpacken Sie die Website und legen Sie sie dann auf den Proxy mit: azproxy deploy DATEI --proxy { $proxy }
azdrive-page-drive-encrypted = Der Proxy { $proxy } folgt „{ $object }“ im Laufwerk „{ $drive }“. Dieses Laufwerk ist verschlüsselt, und ein Proxy liest nur unverschlüsselte Dateien. Es wurde nichts dort abgelegt.
azdrive-page-inside = Die Website würde in den Ordner geschrieben, den sie verpackt ({ $file }). Wählen Sie einen anderen Ordner.
azdrive-page-no-home = Der Ordner von azproxy auf diesem Computer ist nicht bekannt: Es ist kein Home-Ordner gesetzt.
azdrive-page-args-long = Der Text nach /deploy ist länger als { $max } Zeichen.
azdrive-page-args-many = /deploy nimmt höchstens ein Wort: den Namen des Proxys.
azdrive-page-no-keyring = Dieser Computer hat keinen Schlüsselbund für den Eigentümerschlüssel. Verpacken Sie die Website mit der Kommandozeile von azproxy, die den Schlüssel in einer Datei hält.
azdrive-page-key-denied = Der Schlüsselbund hat den Eigentümerschlüssel nicht herausgegeben. Erlauben Sie AzDrive den Zugriff und versuchen Sie es erneut.
azdrive-page-key-closed = Der Schlüsselbund wurde noch nicht gefragt. Versuchen Sie es erneut.
azdrive-page-key-failed = Der Schlüsselbund ist fehlgeschlagen: { $why }
azdrive-page-key-damaged = Der Eigentümerschlüssel im Schlüsselbund lässt sich nicht lesen: { $why } Er bleibt, wie er ist.
azdrive-page-key-not-kept = Der neue Eigentümerschlüssel ließ sich nicht im Schlüsselbund behalten. Es wurde keine Website gemacht.
azdrive-page-key-not-shown = Der Schlüsselbund dieses Computers enthält den Eigentümerschlüssel und zeigt ihn gerade nicht. Vielleicht ist er gesperrt. Es wurden kein neuer Schlüssel und keine Website gemacht.
azdrive-page-old-key-file = Ein früheres azproxy hält den Eigentümerschlüssel in der Datei { $file }. Führen Sie dort einmal "azproxy package ORDNER DATEI.sdt" aus: Es verschiebt den Schlüssel in den Schlüsselbund. Versuchen Sie es dann erneut.
azdrive-page-err-too-large = Der Ordner ist zu groß für eine Website. { $detail } Die Kommandozeile von azproxy kann eine Grenze mit --limit anheben.
azdrive-page-err-secret = Der Ordner enthält eine Datei, die wie ein Geheimnis aussieht. Nehmen Sie sie aus dem Ordner, oder tragen Sie ihren Pfad in die Erlaubnisliste (allow) von azproxy.json ein. { $detail }
azdrive-page-err-link = Der Ordner enthält einen Link, den eine Website nicht aufnehmen kann: { $detail }
azdrive-page-err-name = Ein Name im Ordner kann nicht in einer Website stehen: { $detail }
azdrive-page-err-toml = Der Ordner ist noch nicht bereit zum Verpacken: { $detail } „Neuer Ordner aus Vorlage“ legt einen Ordner mit einer azproxy.json an.
azdrive-page-err-io = Der Ordner ließ sich nicht lesen oder die Datei nicht schreiben: { $detail }
azdrive-page-err-upload = Die Website ließ sich nicht im Laufwerk „{ $drive }“ unter „{ $object }“ ablegen: { $detail }
azdrive-page-err-other = Die Website konnte nicht erstellt werden: { $detail }
azdrive-page-warning = Hinweis: { $text }
azdrive-page-file-made = Der Ordner hat jetzt eine azproxy.json, erstellt aus seiner sdt.toml. Ändern Sie die Website dort: sdt.toml wird nicht mehr gelesen.
azdrive-page-warnings-more = { $count ->
        [one] Dazu kommt ein weiterer Hinweis. Verpacken Sie den Ordner mit azproxy package, um ihn zu lesen.
       *[other] Dazu kommen { $count } weitere Hinweise. Verpacken Sie den Ordner mit azproxy package, um alle zu lesen.
    }
azdrive-page-builds-not-kept = Der Build steht nicht in der Liste der Builds von { $host } ({ $why }): azproxy deploy kann ihn nicht mit seiner Nummer nennen.

# Backup-Server eines Laufwerks (sein Menü)
azdrive-side-backup-hosts = Backup-Server…
azdrive-hosts-title = Backup-Server von „{ $name }“
azdrive-hosts-name = Name des Servers
azdrive-hosts-term = Der Schlüssel gilt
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
azdrive-hosts-folder-there = In diesem Ordner gibt es schon einen Ordner mit dem Namen des Servers.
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
azdrive-send-statements = Texte der Datenbankanweisungen: { $file }
azdrive-send-no-admin = Auf Ihren offenen Laufwerken nimmt kein Admin Websites an. Öffnen Sie das Laufwerk, das Sie mit Ihrem Admin teilen, und versuchen Sie es erneut.
azdrive-send-admin = Admin
azdrive-send-admin-code = Code des Admins: { $code }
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
azdrive-send-err-name = Geben Sie Ihren Namen ein.
azdrive-send-err-other-key = Diese Website wurde auf einem anderen Computer verpackt. Verpacken Sie den Ordner auf diesem Computer und senden Sie ihn erneut.
azdrive-send-err-package = Die Website kann nicht gesendet werden: { $detail }
azdrive-send-err-statements = Die Datenbankanweisungen sind nicht lesbar: { $detail }
azdrive-send-err-answered = Die Anfrage ist bereits beantwortet.
azdrive-send-err-drive = Das Laufwerk hat nicht geantwortet: { $detail }
azdrive-send-err-drive-closed = Das Laufwerk ist nicht offen. Öffnen Sie es und versuchen Sie es erneut.
azdrive-send-err-other = Die Website wurde nicht gesendet: { $detail }
azdrive-sent-title = Gesendete Websites
azdrive-sent-none = Es wurde noch keine Website gesendet.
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
azdrive-weblink-password-short = Ein Passwort hat mindestens { $count } Zeichen.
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
azdrive-weblink-changed = Inzwischen geändert: Der Link öffnet die alte Datei.
azdrive-weblink-gone = Verschoben oder gelöscht: Der Link öffnet die alten Dateien.
azdrive-weblink-closing = Noch nicht ganz beendet: Wer ihn schon geöffnet hat, kann noch herunterladen. Drücken Sie noch einmal auf Beenden.
azdrive-weblink-stop = Beenden
azdrive-weblink-stop-all = Alle beenden
azdrive-weblink-stop-sure = Jetzt beenden?
azdrive-weblink-stop-named = Link zu { $name } beenden
azdrive-weblink-err-page = Die Seite für Links antwortet nicht: { $page }
azdrive-weblink-err-policy = Die Seite { $page } darf von diesem Speicher nicht lesen.
azdrive-weblink-err-read = Bei diesem Speicher kann ein Browser noch keine Links öffnen.
azdrive-weblink-err-long = Dieser Server unterstützt noch keine Links, die länger als 7 Tage gelten.
azdrive-weblink-err-files = Ein Link öffnet höchstens { $count } Dateien.
azdrive-weblink-err-many = Dieses Laufwerk hat alle Links und Server-Schlüssel, die es haben kann. Beenden Sie zuerst einen.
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
azdrive-operators-ask-remove-drives = { $name } entfernen? Diese Laufwerke stehen still, bis Sie den Anbieter erneut hinzufügen: { $drives }
azdrive-operators-no-link = Ein Link beginnt mit { $start }
azdrive-operators-not-added = Dieses Laufwerk gehört zu einem Speicheranbieter, den dieser Computer nicht kennt ({ $fingerprint }). Fügen Sie den Anbieter hinzu.
azdrive-operators-goes-to = Geht an den Speicheranbieter { $operator }.
azdrive-operators-mismatch = Die Laufwerksliste nennt einen anderen Speicheranbieter als der Schlüssel dieses Laufwerks. Es wurde nichts gesendet.
azdrive-operators-card-missing = Die Anbieterdatei von { $name } ({ $fingerprint }) fehlt oder wurde verändert. Fügen Sie den Anbieter erneut hinzu.
azdrive-operators-failed = Das hat nicht geklappt: { $why }
azdrive-operators-list-unread = Erledigt, aber die Liste der Anbieter lässt sich nicht lesen: { $why }
