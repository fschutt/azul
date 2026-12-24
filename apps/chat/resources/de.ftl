# AzChat's words in German (src/l10n.rs). Every key the source names is here and in the other language's file.

## Names and places

azchat-chat = Chat
azchat-conversations = Unterhaltungen
azchat-section-requests = Anfragen
azchat-section-channels = Kanäle
azchat-section-direct = Direktnachrichten
azchat-kind-request = Nachrichtenanfrage
azchat-people = Personen
azchat-help = Tastenkürzel
azchat-today = Heute
azchat-yesterday = Gestern
azchat-you = Sie
azchat-someone = Jemand
azchat-default-name = Jemand

## Commands

azchat-join-by-link = Per Link beitreten
azchat-call = Anrufen
azchat-mute = Stummschalten
azchat-mark-read = Als gelesen markieren
azchat-back = Zurück
azchat-cancel = Abbrechen
azchat-create = Erstellen
azchat-join = Beitreten
azchat-send = Senden
azchat-attach = Datei anhängen
azchat-attach-title = Datei anhängen
azchat-attach-failed = Die Datei konnte nicht gelesen werden: { $why }
azchat-file-save = { $name } speichern
azchat-file-not-sent = Diese Datei kam nicht mit der Nachricht an.
azchat-file-in-drive = Die Datei liegt im Team-Laufwerk: { $name }
azchat-delete = Löschen

## The message list

azchat-none-open = Keine Unterhaltung geöffnet
azchat-new-messages = { $count ->
    [one] 1 neue Nachricht
   *[other] { $count } neue Nachrichten
 }
azchat-deleted = Diese Nachricht wurde gelöscht
azchat-edited = (bearbeitet)
azchat-sending = Noch nicht gesendet
azchat-editing = Nachricht wird bearbeitet
azchat-replies = { $count ->
    [one] 1 Antwort
   *[other] { $count } Antworten
 }
azchat-join-call = Beitreten
azchat-reaction-chip = { $reaction }: { $count }
azchat-react-thumb = Daumen hoch
azchat-react-heart = Herz
azchat-react-smile = Lächeln
azchat-react-party = Feier
azchat-react-eyes = Augen
azchat-react-check = Erledigt
azchat-react-question = Frage
azchat-react-fire = Feuer
azchat-react-other = Reaktion
azchat-tool-reply = Im Thread antworten
azchat-tool-react = Reagieren
azchat-tool-edit = Bearbeiten
azchat-tool-delete = Löschen
azchat-tool-copy = Text kopieren
azchat-tool-report = Melden
azchat-delete-ask = Diese Nachricht für alle löschen?
azchat-thread-title = Thread
azchat-thread-placeholder = Im Thread antworten

## Search

azchat-search-placeholder = Suchen
azchat-search-count = { $count ->
    [one] 1 Nachricht gefunden
   *[other] { $count } Nachrichten gefunden
 }
azchat-search-none = Nichts gefunden

## Requests

azchat-request-from = { $name } möchte Ihnen schreiben
azchat-request-accept = Annehmen
azchat-request-delete = Löschen
azchat-request-block = Blockieren

## New conversation and join

azchat-new-name = Name
azchat-new-needs-name = Geben Sie einen Namen für die Unterhaltung ein.
azchat-my-name = Ihr Name
azchat-new-needs-people = Mindestens eine Person auswählen.
azchat-pick-search = Personen suchen
azchat-by-link = per Link
azchat-no-directory = Kein Firmenverzeichnis verbunden. Erstellen Sie die Unterhaltung, und senden Sie den Personen den Link.
azchat-join-link = Link
azchat-join-placeholder = azlin://chat/...
azchat-link-invalid = Das ist kein Link zu einer Unterhaltung.
azchat-service-down = Der Besprechungsdienst antwortet nicht. Nachrichten bleiben auf diesem Gerät und werden gesendet, sobald er erreichbar ist.
azchat-service-refused = Der Besprechungsdienst hat diese Unterhaltung abgelehnt. Nachrichten bleiben auf diesem Gerät.
azchat-link-no-secret = Der Link ist unvollständig. Bitten Sie um den ganzen Link.
azchat-no-server = Kein Besprechungsdienst eingestellt. Die Unterhaltung bleibt auf diesem Gerät. Den Dienst stellen Sie in den Azlin-Einstellungen ein.
azchat-joined-link = Der Unterhaltung beigetreten.
azchat-no-random = Es konnte kein Schlüssel erstellt werden: Das System hat keine Zufallszahlen geliefert.
azchat-call-needs-connection = Ein Anruf braucht einen Besprechungsdienst. Den Dienst stellen Sie in den Azlin-Einstellungen ein.
azchat-call-not-opened = AzMeet konnte nicht geöffnet werden. Installieren Sie AzMeet, um am Anruf teilzunehmen.

## People of a conversation

azchat-invite-note = Jede Person mit diesem Link kann beitreten.
azchat-invite-send = Senden Sie diesen Link an { $name }.
azchat-alone = Noch ist niemand sonst beigetreten.
azchat-copy-link = Link kopieren
azchat-link-copied = Link kopiert
azchat-leave = Unterhaltung verlassen
azchat-leave-ask = Verlassen? Die Nachrichten werden von diesem Gerät entfernt.

## Report

azchat-report-title = Nachricht melden
azchat-reason-0 = Spam oder Werbung
azchat-reason-1 = Belästigung oder Beleidigung
azchat-reason-2 = Etwas Rechtswidriges
azchat-reason-3 = Etwas anderes
azchat-report-block = Diese Person auch blockieren
azchat-report-note = Geht per E-Mail an abuse@azlin.io, mit dieser Nachricht.
azchat-report-send = Melden

## Storage and backup

azchat-storage-title = Speicher und Sicherung
azchat-storage-device = Auf diesem Gerät
azchat-storage-device-note = Chats sind auf diesem Gerät verschlüsselt.
azchat-storage-sample = (Beispieldaten – Änderungen werden nicht gespeichert)
azchat-storage-drive = Team-Laufwerk
azchat-drive-signed-in = Team-Laufwerk ist angemeldet.
azchat-drive-not-signed-in = Kein Team-Laufwerk angemeldet. Ihre Chats bleiben auf diesem Gerät.
azchat-storage-no-drive-note = Mit einem Team-Laufwerk werden alle Chats dort verschlüsselt gesichert. Ein neues Gerät kann sie mit dem Sicherungsschlüssel wiederherstellen.
azchat-backup-choose = Eine Sicherung braucht einen Schlüssel. Starten Sie eine Sicherung, oder geben Sie den Schlüssel eines anderen Geräts ein, um sie wiederherzustellen.
azchat-backup-start-new = Sicherung starten
azchat-backup-have-key = Sicherungsschlüssel eingeben
azchat-backup-key-field = Sicherungsschlüssel
azchat-backup-use-key = Diesen Schlüssel verwenden
azchat-backup-key-note = Schreiben Sie diesen Schlüssel auf. Ein neues Gerät braucht ihn, um die Sicherung zu lesen.
azchat-backup-copy-key = Schlüssel kopieren
azchat-backup-show-key = Schlüssel anzeigen
azchat-backup-now = Jetzt sichern
azchat-backup-restore = Aus dem Laufwerk wiederherstellen
azchat-backup-key-copied = Schlüssel kopiert. Nach einer Minute wird er aus der Zwischenablage gelöscht.
azchat-backup-started = Die Sicherung ist eingeschaltet. Bewahren Sie den Schlüssel auf: Ein neues Gerät braucht ihn.
azchat-backup-key-invalid = Das ist kein Sicherungsschlüssel. Er hat 64 Zeichen: 0 bis 9 und a bis f.
azchat-backup-cannot = Die Sicherung kann jetzt nicht starten. Sie braucht das Team-Laufwerk und einen Schlüssel, und es darf keine andere laufen.
azchat-backup-failed = Die Sicherung ist fehlgeschlagen: { $why }
azchat-restored = { $spaces } Unterhaltungen und { $records } Nachrichten wiederhergestellt.
azchat-restore-pieces = { $count ->
    [one] 1 Teil war nicht lesbar.
   *[other] { $count } Teile waren nicht lesbar.
 }
azchat-restore-others = { $count ->
    [one] 1 Gerät hat einen anderen Schlüssel.
   *[other] { $count } Geräte haben einen anderen Schlüssel.
 }
azchat-restore-wrong-key = Dieser Schlüssel öffnet die Sicherung auf dem Team-Laufwerk nicht.
azchat-restore-nothing = Auf dem Team-Laufwerk ist keine Sicherung.
azchat-restore-newer = Diese Sicherung stammt aus einer neueren Version von AzChat. Aktualisieren Sie AzChat, um sie wiederherzustellen.
azchat-restore-newer-pieces = { $count ->
    [one] 1 Teil stammt aus einer neueren Version von AzChat.
   *[other] { $count } Teile stammen aus einer neueren Version von AzChat.
}
azchat-restore-unnamed = { $count ->
    [one] 1 Unterhaltung steht in keiner Liste und wurde ausgelassen.
   *[other] { $count } Unterhaltungen stehen in keiner Liste und wurden ausgelassen.
 }
azchat-restore-no-store = Die Chats werden auf diesem Gerät nicht gespeichert.
azchat-backup-why-drive = der Ordner des Team-Laufwerks: { $detail }
azchat-backup-why-no-folder = der Ordner des Team-Laufwerks fehlt
azchat-backup-why-store = die Chats auf diesem Gerät: { $detail }
azchat-backup-unread = { $count ->
    [one] In den Ordner des Team-Laufwerks kopiert, bis auf 1 Teil, der auf diesem Gerät nicht lesbar ist
   *[other] In den Ordner des Team-Laufwerks kopiert, bis auf { $count } Teile, die auf diesem Gerät nicht lesbar sind
 }
azchat-backup-unkept = Nicht alle Chats sind auf diesem Gerät gespeichert
azchat-close-without = Noch einmal schließen, um trotzdem zu beenden.
azchat-backup-why-key = der Schlüssel passt nicht
azchat-history-unreadable = Der Sicherungsschlüssel im Schlüsselbund ist nicht lesbar.
azchat-set-drive-dir = Ordner des Team-Laufwerks
azchat-drive-dir-placeholder = Ordner von AzDrive
azchat-backup-not-signed-in = Melden Sie sich in AzDrive beim Team-Laufwerk an, um die Chats zu sichern.
azchat-backup-up-to-date = Alles ist in den Ordner des Team-Laufwerks kopiert.
azchat-backup-waiting = { $count ->
    [one] 1 Teil wartet auf das Team-Laufwerk
   *[other] { $count } Teile warten auf das Team-Laufwerk
 }
azchat-backup-last = Letzte Sicherung um { $time }
azchat-backup-not-looked = Noch nicht geprüft
azchat-backup-no-key = Der Sicherung fehlt der Schlüssel
azchat-status-local = Nur auf diesem Gerät
azchat-status-backup-off = Sicherung ist ausgeschaltet
azchat-status-backup-ok-words = In den Ordner des Team-Laufwerks kopiert
azchat-status-unread = { $count ->
    [one] 1 ungelesene Nachricht
   *[other] { $count } ungelesene Nachrichten
 }

## Settings and shortcuts

azchat-settings = Einstellungen
azchat-settings-chat = Chat
azchat-set-name = Name
azchat-name-placeholder = Name, den andere sehen
azchat-set-notifications = Benachrichtigungen
azchat-set-backup = Auf Team-Laufwerk sichern
azchat-shortcut-send = Nachricht senden
azchat-shortcut-cancel = Schließen oder zu den neuesten
azchat-shortcut-next-conversation = Nächste oder vorige Unterhaltung
azchat-shortcut-mute = Unterhaltung stummschalten
azchat-shortcut-panes = Bereiche
azchat-shortcut-panes-next = Nächster oder voriger Bereich

## Limits and problems

azchat-limit-message = Diese Nachricht ist zu lang. Sie wurde nicht gesendet.
azchat-limit-file = Eine Datei in einer Nachricht darf höchstens { $limit } groß sein. Größere Dateien über das Team-Laufwerk teilen.
azchat-limit-name = Der Name war zu lang. Er wurde gekürzt.
azchat-limit-group-people = Eine Gruppe fasst höchstens { $limit } Personen.
azchat-limit-channel-people = Ein Kanal fasst höchstens { $limit } Personen.
azchat-limit-history = Dieses Gerät behält höchstens { $limit } Nachrichten einer Unterhaltung.
azchat-limit-spaces = Dieses Gerät zeigt höchstens { $limit } Unterhaltungen.
azchat-limit-live-rooms = Dieses Gerät hält höchstens { $limit } Unterhaltungen gleichzeitig aktuell. Zum Aktualisieren eine öffnen.
azchat-limit-peers = Dieses Gerät verbindet sich direkt mit höchstens { $limit } anderen Geräten gleichzeitig. Alle anderen erhalten die Nachrichten über den Besprechungsdienst.
azchat-no-network = Direkte Verbindungen sind nicht verfügbar ({ $why }). Nachrichten laufen über den Besprechungsdienst.
azchat-store-failed = Die Chats konnten nicht gespeichert werden: { $why }
azchat-segments-skipped = { $count ->
    [one] 1 gespeichertes Stück des Verlaufs konnte nicht gelesen werden
   *[other] { $count } gespeicherte Stücke des Verlaufs konnten nicht gelesen werden
 }
azchat-identity-file-unused = Die Identitätsdatei konnte nicht benutzt werden: { $why }
azchat-identity-session = { $why } Diese Sitzung benutzt eine vorläufige Identität.
azchat-keyring-unavailable = Der Schlüsselbund ist nicht verfügbar.
azchat-locked = Ihre Nachrichten sind gesperrt
azchat-unlock = Nachrichten entsperren
azchat-keyring-unreadable = Der Schlüssel im Schlüsselbund konnte nicht gelesen werden: { $why }
azchat-keyring-not-kept = Der Schlüssel konnte nicht im Schlüsselbund gespeichert werden. Er gilt nur für diese Sitzung.
azchat-no-device-key = Es konnte kein Geräteschlüssel erstellt werden: { $why }

## Teams, voice, pictures, signs

azchat-close = Schließen
azchat-add = Hinzufügen
azchat-more = Mehr
azchat-open = Öffnen
azchat-new = Neu
azchat-jump = Springen zu …
azchat-jump-none = Nichts gefunden
azchat-text-channels = Textkanäle
azchat-voice-channels = Sprachkanäle
azchat-kind-text = Text
azchat-kind-voice = Sprache
azchat-no-name = ohne Namen
azchat-first-channel = allgemein
azchat-new-team = Team erstellen
azchat-new-channel = Kanal erstellen
azchat-new-voice = Sprachkanal erstellen
azchat-new-message = Neue Nachricht
azchat-invite = Personen einladen
azchat-invite-none = Diese Unterhaltung hat keinen Einladungslink.
azchat-leave-team = Team verlassen
azchat-remove-channel = Kanal löschen
azchat-remove-channel-ask = Diesen Kanal für das Team und Ihre Kopie davon löschen?
azchat-channel-out = { $name } gehört nicht mehr zum Team. Die Nachrichten behalten Sie.
azchat-call-video = Videoanruf
azchat-pins = Angeheftete Nachrichten
azchat-pins-none = Nichts ist angeheftet
azchat-pin-row = Oben anheften
azchat-unpin-row = Nicht mehr anheften
azchat-unmute = Stummschaltung aufheben
azchat-online = Online
azchat-mic-on = Mikrofon einschalten
azchat-mic-off = Mikrofon ausschalten
azchat-sound-on = Ton einschalten
azchat-sound-off = Ton ausschalten
azchat-search-close = Suche schließen
azchat-messages = Nachrichten
azchat-latest = Zu den neuesten
azchat-to-new = Zur ersten neuen Nachricht
azchat-message-to = Nachricht an { $name }
azchat-answering = Antwort an
azchat-quote-gone = Die Nachricht ist nicht hier
azchat-signs = Zeichen
azchat-tool-quote = Antworten
azchat-tool-pin = Anheften
azchat-tool-unpin = Nicht mehr anheften
azchat-here = Online
azchat-away = Offline
azchat-people-more = { $count } weitere
azchat-write-to = Nachricht schreiben
azchat-block = Blockieren
azchat-unblock = Nicht mehr blockieren
azchat-blocked = Blockiert
azchat-types-one = { $name } schreibt …
azchat-types-two = { $name } und { $other } schreiben …
azchat-types-many = Mehrere Personen schreiben …
azchat-voice-message = Sprachnachricht
azchat-voice-record = Sprachnachricht aufnehmen
azchat-voice-drop = Aufnahme verwerfen
azchat-voice-play = Abspielen
azchat-voice-stop = Anhalten
azchat-voice-refused = Das Mikrofon ist nicht erlaubt. Erlauben Sie es in den Systemeinstellungen.
azchat-voice-longest = Eine Sprachnachricht dauert höchstens eine Minute.
azchat-set-face = Bild
azchat-face-pick = Auswählen
azchat-face-drop = Entfernen
azchat-face-unreadable = Diese Datei ist kein verwendbares Bild.
azchat-limit-teams = Dieses Gerät zeigt höchstens { $limit } Teams.
azchat-limit-team-channels = Ein Team kann höchstens { $limit } Kanäle haben.
azchat-shortcut-line = Neue Zeile
azchat-shortcut-edit-last = Letzte Nachricht bearbeiten
azchat-shortcut-next-unread = Nächste oder vorige ungelesene
azchat-react-laugh = Lachen
azchat-react-sad = Traurig
azchat-react-wave = Winken
azchat-react-down = Daumen runter
azchat-react-star = Stern
azchat-react-rocket = Rakete
azchat-react-trophy = Pokal
azchat-react-idea = Idee
azchat-react-bolt = Blitz
azchat-react-coffee = Kaffee
azchat-react-cake = Kuchen
azchat-react-music = Musik
azchat-react-game = Spiel
azchat-react-sun = Sonne
azchat-react-leaf = Blatt
azchat-react-paw = Pfote
