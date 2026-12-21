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
azchat-you = Ich
azchat-someone = Jemand
azchat-default-name = Jemand

## Commands

azchat-new-conversation = Neue Unterhaltung
azchat-join-by-link = Per Link beitreten
azchat-call = Anrufen
azchat-mute = Stummschalten
azchat-pin = Anheften
azchat-mark-read = Als gelesen markieren
azchat-needs-conversation = Zuerst eine Unterhaltung öffnen.
azchat-back = Zurück
azchat-cancel = Abbrechen
azchat-create = Erstellen
azchat-join = Beitreten
azchat-send = Senden
azchat-attach = Datei anhängen
azchat-attach-title = Datei anhängen
azchat-attach-failed = Die Datei konnte nicht gelesen werden: { $why }
azchat-file-save = { $name } speichern
azchat-file-saved = Gespeichert als { $name }.
azchat-file-save-failed = Die Datei konnte nicht gespeichert werden: { $why }
azchat-file-not-sent = Diese Datei kam nicht mit der Nachricht an.
azchat-file-in-drive = Die Datei liegt im Team-Laufwerk: { $name }
azchat-delete = Löschen
azchat-keep = Behalten
azchat-load-earlier = Frühere Nachrichten zeigen

## The message list

azchat-message-placeholder = Nachricht schreiben
azchat-none-open = Keine Unterhaltung geöffnet
azchat-none-open-detail = Eine in der Seitenleiste wählen oder eine beginnen.
azchat-no-messages = Noch keine Nachrichten
azchat-no-messages-detail = Unten die erste Nachricht schreiben.
azchat-new-messages = { $count ->
    [one] 1 neue Nachricht
   *[other] { $count } neue Nachrichten
 }
azchat-deleted = Diese Nachricht wurde gelöscht
azchat-edited = (bearbeitet)
azchat-sending = Noch nicht gesendet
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
azchat-thread-no-answers = Noch keine Antworten

## Search

azchat-search-placeholder = Nachrichten suchen
azchat-search-count = { $count ->
    [one] 1 Nachricht gefunden
   *[other] { $count } Nachrichten gefunden
 }
azchat-search-none = Keine Nachricht passt
azchat-search-none-detail = Gesucht wird nur in den Nachrichten, die auf diesem Gerät geladen sind.

## Requests

azchat-request-from = { $name } möchte schreiben
azchat-request-note = Die Person sieht erst nach dem Annehmen, dass die Nachricht gelesen wurde.
azchat-request-accept = Annehmen
azchat-request-delete = Löschen
azchat-request-block = Blockieren

## New conversation and join

azchat-new-name = Name
azchat-new-name-placeholder = allgemein
azchat-new-channel-note = Jede Person mit dem Link kann beitreten.
azchat-new-needs-name = Ein Kanal braucht einen Namen.
azchat-new-needs-one-person = Eine Direktnachricht braucht eine Person.
azchat-new-needs-people = Eine Gruppe braucht mindestens eine Person.
azchat-pick-people = Personen
azchat-pick-search = Personen suchen
azchat-by-link = per Link
azchat-no-directory = Kein Firmenverzeichnis verbunden. Die Unterhaltung erstellen und den Link an die Personen senden.
azchat-join-link = Link
azchat-join-note = Den Link einfügen
azchat-join-placeholder = azlin://chat/...
azchat-link-invalid = Das ist kein Link zu einer Unterhaltung.
azchat-service-down = Der Meeting-Dienst antwortet nicht. Nachrichten bleiben auf diesem Gerät und werden gesendet, sobald er erreichbar ist.
azchat-service-refused = Der Meeting-Dienst hat diese Unterhaltung abgelehnt. Nachrichten bleiben auf diesem Gerät.
azchat-link-no-secret = Dieser Link enthält keinen Schlüssel. Den vollständigen Link anfordern, um teilzunehmen.
azchat-no-server = Kein Meeting-Dienst eingestellt. Die Unterhaltung bleibt auf diesem Gerät. Einen in den Azlin-Einstellungen einstellen.
azchat-joined-link = Der Unterhaltung beigetreten.
azchat-no-random = Es gibt keine Zufallszahlen, um einen Schlüssel zu erzeugen.
azchat-call-needs-connection = Ein Anruf braucht einen Meeting-Dienst. Einen in den Azlin-Einstellungen einstellen.
azchat-call-not-opened = AzMeet konnte nicht geöffnet werden. AzMeet installieren, um am Anruf teilzunehmen.

## People of a conversation

azchat-invite-link = Einladungslink
azchat-invite-note = Jede Person mit diesem Link kann beitreten.
azchat-copy-link = Link kopieren
azchat-link-copied = Link kopiert
azchat-leave = Unterhaltung verlassen
azchat-leave-ask = Diese Unterhaltung verlassen? Ihre Nachrichten werden von diesem Gerät entfernt.
azchat-leave-note = Beim Verlassen verschwindet die Unterhaltung von diesem Gerät. Kopien in der Sicherung des Team-Laufwerks bleiben.

## Report

azchat-report-title = Nachricht melden
azchat-report-why = Warum melden Sie sie?
azchat-reason-0 = Spam oder Werbung
azchat-reason-1 = Belästigung oder Beleidigung
azchat-reason-2 = Etwas Rechtswidriges
azchat-reason-3 = Etwas anderes
azchat-report-block = Diese Person auch blockieren
azchat-report-note = Die Meldung wird auf diesem Gerät gespeichert.
azchat-report-send = Melden
azchat-report-kept = Die Meldung ist gespeichert.

## Storage and backup

azchat-storage-title = Speicher und Sicherung
azchat-storage-device = Auf diesem Gerät
azchat-storage-device-note = Die Chats liegen verschlüsselt auf diesem Gerät.
azchat-storage-sample = (Beispieldaten – Änderungen werden nicht gespeichert)
azchat-storage-drive = Team-Laufwerk
azchat-drive-signed-in = Team-Laufwerk ist angemeldet.
azchat-drive-not-signed-in = Kein Team-Laufwerk angemeldet. Die Chats bleiben auf den eigenen Geräten und werden zwischen ihnen abgeglichen.
azchat-storage-no-drive-note = Mit einem Team-Laufwerk werden die Chats dort zusätzlich verschlüsselt gesichert. Ein neues Gerät kann sie wiederherstellen.
azchat-backup-choose = Eine Sicherung braucht einen Schlüssel. Eine Sicherung starten oder den Schlüssel eines anderen Geräts eingeben, um wiederherzustellen.
azchat-backup-start-new = Sicherung starten
azchat-backup-have-key = Ich habe einen Sicherungsschlüssel
azchat-backup-key-field = Sicherungsschlüssel
azchat-backup-key-placeholder = 3f9a12bc-0d4e5f60-...
azchat-backup-use-key = Diesen Schlüssel verwenden
azchat-backup-key-note = Diesen Schlüssel aufschreiben. Ein neues Gerät braucht ihn, um die Sicherung zu lesen.
azchat-backup-copy-key = Schlüssel kopieren
azchat-backup-show-key = Schlüssel anzeigen
azchat-backup-now = Jetzt sichern
azchat-backup-restore = Aus dem Laufwerk wiederherstellen
azchat-backup-key-copied = Der Schlüssel ist kopiert. Die Zwischenablage vergisst ihn nach einer Minute.
azchat-backup-started = Die Sicherung läuft. Den Schlüssel aufbewahren: Auf einem neuen Gerät wird er gebraucht.
azchat-backup-key-invalid = Ungültiger Sicherungsschlüssel. Erwartet werden 64 Hex-Zeichen (0-9, a-f).
azchat-backup-cannot = Die Sicherung kann jetzt nicht laufen. Dafür müssen Team-Laufwerk und Schlüssel bereit sein und kein anderer Lauf aktiv sein.
azchat-backup-failed = Die Sicherung ist fehlgeschlagen: { $why }
azchat-restored = { $spaces } Unterhaltungen und { $records } Nachrichten wiederhergestellt.
azchat-history-unreadable = Der Sicherungsschlüssel im Schlüsselbund ist nicht lesbar.
azchat-set-drive-dir = Ordner des Team-Laufwerks
azchat-drive-dir-placeholder = Der Ordner, den AzDrive abgleicht
azchat-backup-not-signed-in = In AzDrive beim Team-Laufwerk anmelden, um die Chats zu sichern.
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

## Settings and shortcuts

azchat-settings = Einstellungen
azchat-settings-chat = Chat
azchat-set-name = Name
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

azchat-limit-message = Eine Nachricht darf höchstens { $limit } Bytes lang sein. Diese wurde nicht gesendet.
azchat-limit-file = Eine Datei in einer Nachricht darf höchstens { $limit } groß sein. Größere Dateien über das Team-Laufwerk teilen.
azchat-limit-name = Ein Name darf höchstens { $limit } Bytes lang sein. Er wurde gekürzt.
azchat-limit-group-people = Eine Gruppe fasst höchstens { $limit } Personen.
azchat-limit-channel-people = Ein Kanal fasst höchstens { $limit } Personen.
azchat-limit-history = Dieses Gerät behält höchstens { $limit } Nachrichten einer Unterhaltung.
azchat-limit-spaces = Dieses Gerät listet höchstens { $limit } Unterhaltungen.
azchat-limit-live-rooms = Dieses Gerät hält höchstens { $limit } Unterhaltungen gleichzeitig aktuell. Zum Aktualisieren eine öffnen.
azchat-limit-peers = Dieses Gerät verbindet sich direkt mit höchstens { $limit } anderen Geräten gleichzeitig. Alle anderen erhalten die Nachrichten über den Meeting-Dienst.
azchat-no-network = Direkte Verbindungen sind nicht verfügbar ({ $why }). Nachrichten laufen über den Meeting-Dienst.
azchat-store-failed = Die Chats konnten nicht gespeichert werden: { $why }
azchat-segments-skipped = { $count ->
    [one] 1 gespeichertes Stück des Verlaufs konnte nicht gelesen werden
   *[other] { $count } gespeicherte Stücke des Verlaufs konnten nicht gelesen werden
 }
azchat-identity-file-unused = Die Identitätsdatei konnte nicht benutzt werden: { $why }
azchat-identity-session = { $why } Diese Sitzung benutzt eine vorläufige Identität.
azchat-keyring-unavailable = Der Schlüsselspeicher ist nicht verfügbar.
azchat-locked = Ihre Nachrichten sind gesperrt
azchat-locked-detail = Der Schlüssel dieses Geräts liegt im Schlüsselspeicher des Systems. Er wird gelesen, wenn Sie entsperren.
azchat-unlock = Nachrichten entsperren
azchat-keyring-unreadable = Der Schlüssel im Schlüsselspeicher konnte nicht gelesen werden: { $why }
azchat-keyring-not-kept = Der Schlüssel konnte nicht im Schlüsselspeicher gespeichert werden. Er gilt nur für diese Sitzung.
azchat-no-device-key = Es konnte kein Geräteschlüssel erstellt werden: { $why }
