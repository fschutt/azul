# AzChat's words in German (src/l10n.rs). Every key the source names is here and in the other language's file.


## Names and places

azchat-app-name = AzChat
azchat-chat = Chat
azchat-conversations = Unterhaltungen
azchat-section-requests = Anfragen
azchat-section-channels = Kanäle
azchat-section-direct = Direktnachrichten
azchat-kind-channel = Kanal
azchat-kind-direct = Direktnachricht
azchat-kind-group = Gruppe
azchat-kind-request = Nachrichtenanfrage
azchat-people = Personen
azchat-people-count = { $count ->
    [one] 1 Person
   *[other] { $count } Personen
 }
azchat-help = Tastenkürzel
azchat-tab-file = Datei
azchat-tab-home = Start
azchat-tab-view = Ansicht
azchat-group-new = Neu
azchat-group-conversation = Unterhaltung
azchat-group-messages = Nachrichten
azchat-group-data = Speicher
azchat-group-layout = Anordnung
azchat-cmd-sidebar = Seitenleiste
azchat-cmd-thread-pane = Thread
azchat-today = Heute
azchat-yesterday = Gestern
azchat-you = Sie
azchat-someone = Jemand
azchat-default-name = Jemand

## Commands

azchat-new-conversation = Neue Unterhaltung
azchat-join-by-link = Per Link beitreten
azchat-call = Anrufen
azchat-mute = Stummschalten
azchat-pin = Anheften
azchat-mark-read = Als gelesen markieren
azchat-needs-conversation = Öffnen Sie zuerst eine Unterhaltung.
azchat-back = Zurück
azchat-cancel = Abbrechen
azchat-create = Erstellen
azchat-join = Beitreten
azchat-send = Senden
azchat-attach = Datei anhängen
azchat-attach-title = Datei anhängen
azchat-attach-failed = Die Datei konnte nicht gelesen werden: { $why }
azchat-delete = Löschen
azchat-keep = Behalten
azchat-load-earlier = Frühere Nachrichten zeigen

## The message list

azchat-message-placeholder = Schreiben Sie eine Nachricht
azchat-none-open = Keine Unterhaltung geöffnet
azchat-none-open-detail = Wählen Sie eine in der Seitenleiste oder beginnen Sie eine neue.
azchat-no-messages = Noch keine Nachrichten
azchat-no-messages-detail = Schreiben Sie unten die erste Nachricht.
azchat-new-messages = { $count ->
    [one] 1 neue Nachricht
   *[other] { $count } neue Nachrichten
 }
azchat-deleted = Diese Nachricht wurde gelöscht
azchat-edited = (bearbeitet)
azchat-editing = Nachricht wird bearbeitet
azchat-edit-cancel = Bearbeiten abbrechen
azchat-replies = { $count ->
    [one] 1 Antwort
   *[other] { $count } Antworten
 }
azchat-last-reply = letzte Antwort { $time }
azchat-call-started = { $name } hat einen Anruf gestartet
azchat-join-call = Beitreten
azchat-reaction-chip = { $reaction }: { $count }
azchat-react-thumb = Daumen hoch
azchat-react-heart = Herz
azchat-react-smile = Lächeln
azchat-react-party = Feier
azchat-react-eyes = Ich schaue es an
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
azchat-thread-close = Thread schließen
azchat-thread-placeholder = Im Thread antworten
azchat-thread-no-answers = Noch keine Antworten.

## Search

azchat-search-placeholder = Nachrichten suchen
azchat-search-count = { $count ->
    [one] 1 Nachricht gefunden
   *[other] { $count } Nachrichten gefunden
 }
azchat-search-none = Keine Nachricht passt
azchat-search-none-detail = Gesucht wird nur in den Nachrichten, die auf diesem Gerät geladen sind.

## Requests

azchat-request-from = { $name } möchte Ihnen schreiben
azchat-request-note = Sie kennen diese Person noch nicht. Diese Person sieht erst, dass Sie ihre Nachricht gelesen haben, wenn Sie annehmen.
azchat-request-accept = Annehmen
azchat-request-delete = Löschen
azchat-request-block = Blockieren

## New conversation and join

azchat-new-name = Name
azchat-new-name-placeholder = allgemein
azchat-new-channel-note = Ein Kanal ist ein Raum für ein Thema. Jede Person mit seinem Link kann beitreten.
azchat-new-needs-name = Ein Kanal braucht einen Namen.
azchat-new-needs-one-person = Eine Direktnachricht braucht eine Person.
azchat-new-needs-people = Eine Gruppe braucht mindestens eine Person.
azchat-pick-people = Personen
azchat-pick-search = Personen suchen
azchat-by-link = per Link
azchat-no-directory = Es ist kein Firmenverzeichnis verbunden. Erstellen Sie die Unterhaltung und senden Sie den Link an die Personen.
azchat-join-link = Link
azchat-join-note = Fügen Sie den Link ein, den Ihnen jemand geschickt hat.
azchat-join-placeholder = azlin://chat/...
azchat-link-invalid = Das ist kein Link zu einer Unterhaltung.
azchat-service-down = Der Meeting-Dienst antwortet nicht. Nachrichten bleiben auf diesem Gerät und werden gesendet, sobald er erreichbar ist.
azchat-service-refused = Der Meeting-Dienst hat diese Unterhaltung abgelehnt. Nachrichten bleiben auf diesem Gerät.
azchat-link-no-secret = Dieser Link enthält keinen Schlüssel. Bitten Sie um den vollständigen Link, um teilzunehmen.
azchat-no-server = Kein Meeting-Dienst eingestellt. Die Unterhaltung bleibt auf diesem Gerät. Stellen Sie einen in den Azlin-Einstellungen ein.
azchat-joined-link = Sie sind der Unterhaltung beigetreten.
azchat-no-random = Es gibt keine Zufallszahlen, um einen Schlüssel zu erzeugen.
azchat-call-needs-connection = Ein Anruf braucht einen Meeting-Dienst. Stellen Sie einen in den Azlin-Einstellungen ein.

## People of a conversation

azchat-invite-link = Einladungslink
azchat-invite-note = Jede Person mit diesem Link kann beitreten. Senden Sie ihn nur an die, die dabei sein sollen.
azchat-copy-link = Link kopieren
azchat-link-copied = Link kopiert
azchat-leave = Unterhaltung verlassen
azchat-leave-note = Wenn Sie gehen, verschwindet die Unterhaltung von diesem Gerät. Kopien in der Sicherung Ihres Team-Laufwerks bleiben dort.

## Report

azchat-report-title = Nachricht melden
azchat-report-why = Warum melden Sie sie?
azchat-reason-0 = Spam oder Werbung
azchat-reason-1 = Belästigung oder Beleidigung
azchat-reason-2 = Etwas Rechtswidriges
azchat-reason-3 = Etwas anderes
azchat-report-block = Diese Person auch blockieren
azchat-report-note = Die Meldung wird auf diesem Gerät gespeichert. Niemand sonst sieht sie, wenn Sie sie nicht weitergeben.
azchat-report-send = Melden
azchat-report-kept = Die Meldung ist gespeichert.

## Storage and backup

azchat-storage-title = Speicher und Sicherung
azchat-storage-device = Auf diesem Gerät
azchat-storage-device-note = Ihre Chats liegen verschlüsselt auf diesem Gerät. Nur Ihre Geräte können sie lesen.
azchat-storage-sample = (Beispieldaten – Änderungen werden nicht gespeichert)
azchat-storage-drive = Team-Laufwerk
azchat-drive-signed-in = Ihr Team-Laufwerk ist angemeldet.
azchat-drive-not-signed-in = Es ist kein Team-Laufwerk angemeldet. Ihre Chats bleiben auf Ihren Geräten und werden zwischen ihnen abgeglichen.
azchat-storage-no-drive-note = Mit einem Team-Laufwerk werden Ihre Chats dort zusätzlich verschlüsselt gesichert, und ein neues Gerät kann sie wiederherstellen.
azchat-backup-choose = Für die Sicherung ist ein eigener Schlüssel nötig. Starten Sie eine neue Sicherung oder geben Sie den Schlüssel eines anderen Geräts ein, um wiederherzustellen.
azchat-backup-start-new = Neue Sicherung starten
azchat-backup-have-key = Ich habe einen Sicherungsschlüssel
azchat-backup-key-field = Sicherungsschlüssel
azchat-backup-key-placeholder = 3f9a12bc-0d4e5f60-...
azchat-backup-use-key = Diesen Schlüssel verwenden
azchat-backup-key-note = Schreiben Sie diesen Schlüssel auf. Ein neues Gerät braucht ihn, um die Sicherung zu lesen.
azchat-backup-copy-key = Schlüssel kopieren
azchat-backup-show-key = Schlüssel anzeigen
azchat-backup-now = Jetzt sichern
azchat-backup-restore = Aus dem Laufwerk wiederherstellen
azchat-backup-key-copied = Der Schlüssel ist kopiert. Die Zwischenablage vergisst ihn nach einer Minute.
azchat-backup-started = Die Sicherung läuft. Bewahren Sie den Schlüssel auf: Sie brauchen ihn auf einem neuen Gerät.
azchat-backup-key-invalid = Ungültiger Sicherungsschlüssel. Erwartet werden 64 Hex-Zeichen (0-9, a-f).
azchat-backup-cannot = Die Sicherung kann jetzt nicht laufen. Dafür müssen Team-Laufwerk und Schlüssel bereit sein und kein anderer Lauf aktiv sein.
azchat-backup-failed = Die Sicherung ist fehlgeschlagen: { $why }
azchat-restored = { $spaces } Unterhaltungen und { $records } Nachrichten wiederhergestellt.
azchat-history-unreadable = Der Sicherungsschlüssel im Schlüsselbund ist nicht lesbar.
azchat-set-drive-dir = Ordner des Team-Laufwerks
azchat-drive-dir-placeholder = Der Ordner, den AzDrive abgleicht
azchat-backup-not-signed-in = Melden Sie sich in AzDrive bei Ihrem Team-Laufwerk an, um Ihre Chats zu sichern.
azchat-backup-up-to-date = Alles ist gesichert.
azchat-backup-waiting = { $count ->
    [one] 1 Teil wartet auf das Team-Laufwerk
   *[other] { $count } Teile warten auf das Team-Laufwerk
 }
azchat-backup-last = Letzte Kopie um { $time }
azchat-backup-never = Noch nicht kopiert
azchat-status-local = Nur auf diesem Gerät
azchat-status-backup-label = Sicherung
azchat-status-backup-off = Sicherung ist aus
azchat-status-backup-ok = OK
azchat-status-backup-ok-words = Gesichert
azchat-status-unread-label = Ungelesen
azchat-status-unread = { $count ->
    [one] 1 ungelesene Nachricht
   *[other] { $count } ungelesene Nachrichten
 }
azchat-status-direct = { $count ->
    [one] Direkt mit 1 Gerät verbunden
   *[other] Direkt mit { $count } Geräten verbunden
 }

## Settings and shortcuts

azchat-settings = Einstellungen
azchat-settings-chat = Chat
azchat-set-name = Ihr Name
azchat-name-placeholder = Der Name, den andere sehen
azchat-set-notifications = Benachrichtigungen
azchat-set-backup = Auf dem Team-Laufwerk sichern
azchat-shortcut-send = Nachricht senden
azchat-shortcut-cancel = Dialog, Thread oder Ansicht schließen
azchat-shortcut-next-conversation = Nächste oder vorige Unterhaltung
azchat-shortcut-mute = Unterhaltung stummschalten
azchat-shortcut-panes = Bereiche
azchat-shortcut-panes-next = Nächster oder voriger Bereich

## Limits and problems

azchat-limit-message = Eine Nachricht darf höchstens { $limit } Bytes lang sein. Der Text wurde gekürzt.
azchat-limit-file = Eine Datei in einer Nachricht darf höchstens { $limit } groß sein. Teilen Sie eine größere Datei über Ihr Team-Laufwerk.
azchat-limit-name = Ein Name darf höchstens { $limit } Bytes lang sein. Er wurde gekürzt.
azchat-limit-group-people = Eine Gruppe fasst höchstens { $limit } Personen.
azchat-limit-channel-people = Ein Kanal fasst höchstens { $limit } Personen.
azchat-limit-history = Dieses Gerät behält höchstens { $limit } Nachrichten einer Unterhaltung.
azchat-limit-spaces = Dieses Gerät listet höchstens { $limit } Unterhaltungen.
azchat-limit-live-rooms = Dieses Gerät hält höchstens { $limit } Unterhaltungen gleichzeitig aktuell. Öffnen Sie eine, um sie zu aktualisieren.
azchat-limit-peers = Dieses Gerät verbindet sich direkt mit höchstens { $limit } anderen Geräten gleichzeitig. Alle anderen erhalten Ihre Nachrichten über den Meeting-Dienst.
azchat-no-network = Direkte Verbindungen sind nicht verfügbar ({ $why }). Nachrichten laufen über den Meeting-Dienst.
azchat-store-failed = Die Chats konnten nicht gespeichert werden: { $why }
azchat-segments-skipped = { $count ->
    [one] 1 gespeichertes Stück des Verlaufs konnte nicht gelesen werden
   *[other] { $count } gespeicherte Stücke des Verlaufs konnten nicht gelesen werden
 }
azchat-identity-file-unused = Die Identitätsdatei konnte nicht benutzt werden: { $why }
azchat-identity-session = { $why } Diese Sitzung benutzt eine vorläufige Identität.
azchat-keyring-unavailable = Der Schlüsselspeicher ist nicht verfügbar.
azchat-keyring-unreadable = Der Schlüssel im Schlüsselspeicher konnte nicht gelesen werden: { $why }
azchat-keyring-not-kept = Der Schlüssel konnte nicht im Schlüsselspeicher gespeichert werden. Er gilt nur für diese Sitzung.
azchat-no-device-key = Es konnte kein Geräteschlüssel erstellt werden: { $why }
