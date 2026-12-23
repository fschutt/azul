# AzMail's words in German (azul's Fluent; the keys are `azmail-<area>-<what>`).
# Every key the source names is here and in the other language's file (l10n_tests.rs).

azmail-tab-home = Start

## The main window: the ribbon, its menus and notices

azmail-tab-send-receive = Senden/Empfangen
azmail-tab-folder = Ordner
azmail-tab-view = Ansicht
azmail-tab-file = Datei
azmail-group-new = Neu
azmail-group-delete = Löschen
azmail-group-respond = Antworten
azmail-group-move = Verschieben
azmail-group-tags = Kategorien
azmail-group-find = Suchen
azmail-group-send-receive = Senden und Empfangen
azmail-group-download = Herunterladen
azmail-group-actions = Aktionen
azmail-group-clean-up = Aufräumen
azmail-group-properties = Eigenschaften
azmail-group-arrangement = Anordnung
azmail-group-layout = Layout
azmail-group-message = Nachricht
azmail-group-zoom = Zoom
azmail-cmd-new-mail = Neue E-Mail
azmail-cmd-junk = Junk-E-Mail
azmail-cmd-delete = Löschen
azmail-cmd-archive = Archivieren
azmail-cmd-reply = Antworten
azmail-cmd-reply-all = Allen antworten
azmail-cmd-forward = Weiterleiten
azmail-cmd-move = Verschieben
azmail-cmd-rules = Regeln
azmail-cmd-unread-read = Ungelesen/ Gelesen
azmail-cmd-categorize = Kategorisieren
azmail-cmd-follow-up = Zur Nachverfolgung
azmail-cmd-address-book = Adressbuch
azmail-cmd-filter = E-Mail filtern
azmail-cmd-cancel-all = Alle abbrechen
azmail-cmd-send-receive-all = Alle Ordner senden/empfangen
azmail-cmd-send-receive-groups = Senden-Empfangen-Gruppen
azmail-cmd-show-progress = Status anzeigen
azmail-cmd-new-folder = Neuer Ordner
azmail-cmd-rename-folder = Ordner umbenennen
azmail-cmd-delete-folder = Ordner löschen
azmail-cmd-mark-all-read = Alle als gelesen markieren
azmail-cmd-delete-all = Alle löschen
azmail-cmd-folder-properties = Ordnereigenschaften
azmail-cmd-reverse-sort = Sortierung umkehren
azmail-cmd-unread-only = Nur ungelesene
azmail-cmd-navigation-pane = Navigationsbereich
azmail-cmd-reading-pane = Lesebereich
azmail-cmd-todo-bar = Aufgabenleiste
azmail-cmd-plain-text = Nur-Text
azmail-cmd-zoom-in = Vergrößern
azmail-cmd-zoom-out = Verkleinern
azmail-menu-flag = Kennzeichnung setzen/löschen
azmail-menu-all-mail = Alle E-Mails
azmail-menu-unread = Ungelesen
azmail-menu-all-accounts = Alle Konten
azmail-menu-normal = Normal
azmail-menu-minimized = Minimiert
azmail-menu-right = Rechts
azmail-menu-off = Aus
azmail-find-contact = Kontakt suchen
azmail-notice-read-only = Dieser Befehl ist in AzMail noch nicht enthalten.
azmail-nothing-running = Aktuell läuft kein Senden oder Empfangen.

## Das Hauptfenster: die Liste, der Lesebereich, die Statusleiste, die Aufgabenleiste

azmail-message-list = Nachrichtenliste
azmail-about-summary = Synchronisiert IMAP-Ordner lokal als .eml-Dateien, erstellt Rich-Text-E-Mails und sendet direkt oder über SMTP. Teil der Azlin-Apps auf Basis von Azul.
azmail-about-credits = Gebaut mit
azmail-category-mail = E-Mail
azmail-category-on-device-ai = KI auf diesem Gerät
azmail-newest-on-top = Neueste oben
azmail-option-plain-text = Als Nur-Text lesen
azmail-option-note = Die Konten stehen unter Datei > Informationen.
azmail-notice-outbox-first = Die E-Mails im Postausgang sind noch nicht im Laufwerk; sie werden zuerst gesendet.
azmail-notice-already-there = Die Nachrichten sind bereits in diesem Ordner.
azmail-notice-outbox-removed = { $count ->
    [one] 1 E-Mail wurde aus dem Postausgang entfernt; ihr Text bleibt in removed/outbox/ erhalten.
   *[other] { $count } E-Mails wurden aus dem Postausgang entfernt; ihre Texte bleiben in removed/outbox/ erhalten.
 }
azmail-notice-outbox-waiting = Nur Nachrichten mit dem Status „Nicht gesendet“ lassen sich aus dem Postausgang entfernen; andere werden noch gesendet.
azmail-notice-outbox-busy = Senden/Empfangen benutzt den Postausgang gerade. Gleich noch einmal versuchen.
azmail-notice-outbox-remove-failed = Eine E-Mail konnte nicht aus dem Postausgang entfernt werden: { $why }
azmail-notice-select-first = Zuerst eine Nachricht auswählen.
azmail-notice-draft-open = Dieser Entwurf ist bereits in einem Nachrichtenfenster geöffnet.
azmail-notice-recovered = { $count ->
    [one] Eine nicht gespeicherte Nachricht liegt in „Entwürfe“.
   *[other] { $count } nicht gespeicherte Nachrichten liegen in „Entwürfe“.
 }
azmail-error-download = Diese Nachricht konnte nicht heruntergeladen werden: { $why }
azmail-notice-marks-wait = Die Lese- und Kennzeichnungsmarkierungen warten auf das nächste Senden/Empfangen: { $why }
azmail-notice-keywords-not-set = Der Server hat die Markierung nicht angenommen: { $why }
azmail-category-primary = Allgemein
azmail-category-social = Soziale Netzwerke
azmail-category-promotions = Werbung
azmail-category-updates = Benachrichtigungen
azmail-category-forums = Foren
azmail-chip-unread = { $name } ({ $unread })
azmail-option-chips = Die Kategorien über dem Posteingang zeigen (Beta)
azmail-notice-category-select = Zuerst die Nachrichten auswählen, die in eine Kategorie sollen.
azmail-notice-category-done = { $count ->
    [one] 1 Nachricht in „{ $category }“ gelegt.
   *[other] { $count } Nachrichten in „{ $category }“ gelegt.
 }
azmail-notice-category-left-out =
    { $count ->
    [one] 1 Nachricht wurde übersprungen: Es können höchstens { $most } auf einmal geändert werden.
       *[other] { $count } Nachrichten wurden übersprungen: Es können höchstens { $most } auf einmal geändert werden.
     }
azmail-notice-category-failed = Die Kategorie ließ sich nicht ändern: { $why }
azmail-notice-category-some-failed = { $count ->
    [one] 1 Nachricht ließ sich nicht ändern: { $why }
   *[other] { $count } Nachrichten ließen sich nicht ändern: { $why }
 }
azmail-notice-category-local = Kategorie lokal gespeichert; sie wird beim nächsten Aktualisieren außerhalb von Senden/Empfangen an den Server gesendet.
azmail-notice-category-full = Zu viele Korrekturen warten. Gleich noch einmal versuchen.
azmail-notice-moved = { $count ->
    [one] 1 Nachricht nach „{ $folder }“ verschoben.
   *[other] { $count } Nachrichten nach „{ $folder }“ verschoben.
 }
azmail-notice-not-moved = Konnte nicht nach „{ $folder }“ verschieben: { $why }
azmail-notice-deleted = { $count ->
    [one] 1 Nachricht endgültig gelöscht.
   *[other] { $count } Nachrichten endgültig gelöscht.
 }
azmail-notice-not-deleted = Konnte nicht löschen: { $why }
azmail-progress = Senden/Empfangen: { $status } ({ $percent } %).
azmail-progress-last = Letztes Senden/Empfangen: { $text }
azmail-no-folder = Kein Ordner
azmail-folder-facts = { $folder }: { $items } Elemente, { $unread } ungelesen.
azmail-status-unread = Ungelesen: { $count }
azmail-status-syncing = { $status } ({ $percent } %)
azmail-status-keys-waiting = Passwörter noch nicht abgerufen. Drücken Sie Senden/Empfangen.
azmail-no-account = Kein Konto
azmail-up-to-date-azlin = Alle Ordner sind aktuell · Verbunden mit Azlin-Laufwerk { $drive }
azmail-up-to-date-server = Alle Ordner sind auf dem neuesten Stand.   Verbunden mit { $server }
azmail-up-to-date = Alle Ordner sind auf dem neuesten Stand.
azmail-todo-no-appointments = Keine bevorstehenden Termine
azmail-todo-new-task = Neue Aufgabe eingeben
azmail-task-not-saved = Die Aufgabe konnte nicht gespeichert werden: { $why }
azmail-modules = Wechseln zu
azmail-module-mail = E-Mail
azmail-module-contacts = Kontakte
azmail-favorites-hint = Favoritenordner hierher ziehen
azmail-no-account-yet = Noch kein Konto
azmail-add-account = Konto hinzufügen…
azmail-list-to = An: { $name }
azmail-no-subject = (kein Betreff)
azmail-unclear-sender = (Absender unklar)
# Above a message whose header can be read in two ways: the mail server may have checked another sender than the one named.
azmail-doubt-sender = Der Absender ist möglicherweise gefälscht.
azmail-doubt-sender-named = Der Absender ist möglicherweise gefälscht. Die Nachricht nennt: { $names }
azmail-doubt-header = Empfänger, Betreff oder Datum sind möglicherweise gefälscht.
# Der Name einer Listenzeile für den Screenreader und der Tooltip ihres Datums.
azmail-row-name-unread = ungelesen, { $who }, { $subject }, { $date }
azmail-row-name-read = { $who }, { $subject }, { $date }
azmail-row-name-flagged = { $name }, markiert
# Whether the domain of the sender's address stands behind a message.
azmail-vouch-sent = Wirklich von { $domain } gesendet
azmail-vouch-denied = Nicht von { $domain } gesendet
azmail-vouch-other-address = Nicht die Adresse, die Sie kennen
azmail-row-stamp = { $date }, { $time } Uhr
azmail-bar-scope = Diesen Ordner durchsuchen
azmail-contacts-search = Kontakte suchen
azmail-contacts-none = Noch keine Kontakte
azmail-contacts-none-found = Kein Kontakt gefunden
azmail-contacts-write = E-Mail schreiben
azmail-contacts-open = In der Kontakte-App öffnen
azmail-contacts-not-opened = Der Kontakt konnte nicht geöffnet werden: { $why }
azmail-contacts-not-read = { $count ->
    [one] 1 Kontaktdatei konnte nicht gelesen werden.
   *[other] { $count } Kontaktdateien konnten nicht gelesen werden.
}
azmail-contacts-more = { $count ->
    [one] 1 weiterer Kontakt
   *[other] { $count } weitere Kontakte
}
azmail-held-title = E-Mails wiederherstellen
azmail-held-none = Keine entfernten E-Mails
azmail-held-pull = { $folder }, { $date } ({ $count })
azmail-held-restore = Wiederherstellen
azmail-held-restore-all = Alle wiederherstellen
azmail-held-more = { $count } weitere
azmail-held-back = { $count ->
    [one] 1 Nachricht ist wieder in { $folder }.
   *[other] { $count } Nachrichten sind wieder in { $folder }.
}
azmail-held-there = { $count ->
    [one] 1 war bereits vorhanden.
   *[other] { $count } waren bereits vorhanden.
}
azmail-held-missing = { $count ->
    [one] 1 wurde nie vollständig heruntergeladen.
   *[other] { $count } wurden nie vollständig heruntergeladen.
}
azmail-held-failed = Die entfernten E-Mails konnten nicht gelesen oder wiederhergestellt werden: { $why }
azmail-select-item = Ein Element zum Lesen auswählen
azmail-field-from = Von
azmail-field-sent = Gesendet
azmail-field-to = An
azmail-field-cc = Cc
azmail-see-more-about = Mehr über: { $name }.
azmail-some-pictures = einige Bilder
azmail-pictures-held = Hier klicken, um Bilder herunterzuladen. Zum Schutz der Privatsphäre hat AzMail das automatische Herunterladen von { $held } in dieser Nachricht verhindert.
azmail-download-pictures = Bilder herunterladen
azmail-more-lines = ({ $count } weitere Zeilen)
azmail-html-not-shown = Der HTML-Teil konnte nicht angezeigt werden: { $why }
azmail-attachment-later = { $name } ist in die Nachricht eingebettet; das einzelne Speichern von Anhängen ist geplant.

## The folders

azmail-folder-inbox = Posteingang
azmail-folder-drafts = Entwürfe
azmail-folder-sent = Gesendete Elemente
azmail-folder-trash = Gelöschte Elemente
azmail-folder-junk = Junk-E-Mail
azmail-folder-archive = Archiv
azmail-folder-all = Alle E-Mails
azmail-folder-flagged = Gekennzeichnet
azmail-folder-outbox = Postausgang
azmail-local-folders = Lokale Ordner

## Send/Receive, the keyring, the Outbox, writing files

azmail-error-no-account = kein Konto
azmail-error-not-mail = Diese Datei ist keine E-Mail-Nachricht.
azmail-downloading = Lade diese Nachricht ({ $size }) aus dem Azlin-Laufwerk herunter…
azmail-error-read = { $path } konnte nicht gelesen werden: { $why }
azmail-keyring-stored = gespeichert
azmail-keyring-retrieved = gelesen
azmail-keyring-deleted = gelöscht
azmail-keyring-not-found = nicht gefunden
azmail-keyring-denied = verweigert
azmail-keyring-unavailable = nicht verfügbar
azmail-keyring-error = Fehler
azmail-keyring-password-saved = Das Kennwort ist im Schlüsselbund des Systems gespeichert.
azmail-keyring-password-not-saved = Das Kennwort konnte nicht im Schlüsselbund des Systems gespeichert werden ({ $outcome }): AzMail behält es nur, bis es geschlossen wird.
azmail-keyring-enter-token = Das Laufwerkstoken erneut eingeben: Der Schlüsselbund des Systems hat keines für dieses Konto ({ $outcome }).
azmail-keyring-enter-password = Das Kennwort erneut eingeben: Der Schlüsselbund des Systems hat keines für dieses Konto ({ $outcome }).
azmail-keyring-dkim-saved = Der DKIM-Schlüssel ist im Schlüsselbund des Systems gespeichert.
azmail-keyring-dkim-not-saved = Der DKIM-Schlüssel konnte nicht im Schlüsselbund des Systems gespeichert werden ({ $outcome }): AzMail behält ihn nur, bis es geschlossen wird. Dann einen neuen Schlüssel erstellen.
azmail-keyring-no-dkim = Der Schlüsselbund des Systems hat keinen DKIM-Schlüssel für dieses Konto ({ $outcome }): Signierte E-Mails warten im Postausgang, bis ein neuer Schlüssel erstellt ist (Kontoeinstellungen, Senden).
azmail-reading-token = Lese das Laufwerkstoken aus dem Schlüsselbund des Systems…
azmail-reading-password = Lese das Kennwort aus dem Schlüsselbund des Systems…
azmail-reading-dkim = Lese den DKIM-Schlüssel aus dem Schlüsselbund des Systems…
azmail-connecting-azlin = Verbinde mit dem Azlin-Laufwerk…
azmail-connecting = Verbinde mit { $server }…
azmail-token-not-saved = Das neue Token des Azlin-Laufwerks konnte nicht im Schlüsselbund des Systems gespeichert werden ({ $why }): AzMail behält es nur, bis es geschlossen wird, und fragt dann erneut nach einem Laufwerkstoken.
azmail-receiving-folder = Empfange { $folder } (Ordner { $index } von { $count })
azmail-receiving-messages = Empfange { $folder }: { $done } von { $total } Nachrichten
azmail-new-messages = { $count ->
    [one] 1 neue Nachricht.
   *[other] { $count } neue Nachrichten.
 }
azmail-sign-in-failed = Anmeldung fehlgeschlagen: { $why }
azmail-restore-kept = { $count ->
    [one] Das Azlin-Laufwerk wurde auf einen früheren Stand zurückgesetzt und hat 1 Nachricht nicht, die hier vorhanden ist; sie bleibt hier und kommt wieder ins Laufwerk.
   *[other] Das Azlin-Laufwerk wurde auf einen früheren Stand zurückgesetzt und hat { $count } Nachrichten nicht, die hier vorhanden sind; sie bleiben hier und kommen wieder ins Laufwerk.
 }
azmail-restore-header-only = { $count ->
    [one] Das Azlin-Laufwerk wurde auf einen früheren Stand zurückgesetzt und hat 1 weitere Nachricht nicht, die hier nur als Kopf vorliegt; sie kann nicht ins Laufwerk zurück.
   *[other] Das Azlin-Laufwerk wurde auf einen früheren Stand zurückgesetzt und hat { $count } weitere Nachrichten nicht, die hier nur als Kopf vorliegen; sie können nicht ins Laufwerk zurück.
 }
azmail-removed-held = { $count ->
    [one] 1 Nachricht aus { $folder } wurde aus dem Laufwerk entfernt; sie bleibt { $days } Tage auf diesem Computer, in { $where }.
   *[other] { $count } Nachrichten aus { $folder } wurden aus dem Laufwerk entfernt; sie bleiben { $days } Tage auf diesem Computer, in { $where }.
 }
azmail-hold-refused = { $count ->
    [one] Das Azlin-Laufwerk listet 1 Nachricht, die hier vorhanden ist, nicht mehr, und sie blieb in ihrem Ordner, weil { $why }. Ein späteres Senden/Empfangen, das sie datieren kann, nimmt sie aus dem Ordner, und sie bleibt { $days } Tage auf diesem Computer.
   *[other] Das Azlin-Laufwerk listet { $count } Nachrichten, die hier vorhanden sind, nicht mehr, und sie blieben in ihren Ordnern, weil { $why }. Ein späteres Senden/Empfangen, das sie datieren kann, nimmt sie aus den Ordnern, und sie bleiben { $days } Tage auf diesem Computer.
 }
azmail-removed-sweep-failed = Aus dem Laufwerk entfernte Nachrichten ließen sich nicht aufräumen ({ $why }); sie bleiben auf diesem Computer.
azmail-restore-unknown = { $count ->
    [one] Das Azlin-Laufwerk listet 1 Nachricht, die hier vorhanden ist, nicht mehr, und der Token-Server ließ sich nicht fragen, ob das Laufwerk zurückgesetzt wurde ({ $why }); sie bleibt hier bis zum nächsten Senden/Empfangen.
   *[other] Das Azlin-Laufwerk listet { $count } Nachrichten, die hier vorhanden sind, nicht mehr, und der Token-Server ließ sich nicht fragen, ob das Laufwerk zurückgesetzt wurde ({ $why }); sie bleiben hier bis zum nächsten Senden/Empfangen.
 }
azmail-drops-wait-other-key = Eingehende E-Mails warten im Laufwerk: Der Mailschlüssel des Laufwerks gehört zu einem anderen Laufwerksschlüssel, als dieser Computer ihn hat; sie werden einsortiert, sobald dieser Computer den aktuellen Schlüssel des Laufwerks hat.
azmail-drops-wait-key-change = Eingehende E-Mails warten im Laufwerk, bis der laufende Schlüsselwechsel in AzDrive abgeschlossen ist. Den Schlüsselwechsel dort abschließen, damit die E-Mails einsortiert werden; keine Nachrichten wurden gelöscht.
azmail-drops-wait-damaged = Eingehende E-Mails können nicht einsortiert werden, weil die Schlüsseldatei des Laufwerks beschädigt ist. Nachrichten an diesen Schlüssel lassen sich erst nach Ersatz öffnen (wird noch nicht unterstützt). Keine Nachrichten wurden gelöscht.
azmail-send-receive-error = Fehler beim Senden/Empfangen: { $why }
azmail-error-host-unreachable = Fehler: Server nicht erreichbar
azmail-send-receive-stopped = Senden/Empfangen angehalten. Bisher geladene Nachrichten bleiben erhalten.
azmail-outbox-empty-no-account = Der Postausgang ist leer. Ein Konto hinzufügen (Datei > Informationen > Konto hinzufügen), um E-Mails zu empfangen.
azmail-outbox-empty-local = Der lokale Postausgang ist leer.
azmail-sending-outbox = Sende den Postausgang…
azmail-outbox-counts = Postausgang: { $sent } gesendet, { $queued } wartend, { $failed } fehlgeschlagen.
azmail-error-azlin-sign-in-old = die Anmeldung des Azlin-Laufwerks ist veraltet: Senden/Empfangen (F9) meldet erneut an
azmail-notice-send-receive-first = Zuerst Senden/Empfangen (F9): AzMail meldet sich dann beim Azlin-Laufwerk an.
azmail-error-azlin-only = Diese Nachricht ist nur im Azlin-Laufwerk: Senden/Empfangen (F9) meldet an, dann öffnet sie sich.
azmail-error-write-sending = Die Sendeeinstellungen konnten nicht geschrieben werden: { $why }
azmail-error-write-account = Die Kontodatei konnte nicht geschrieben werden: { $why }
azmail-error-read-marks = Lesemarkierungen dieses Ordners konnten nicht geladen werden ({ $why }). Bestehende Markierungen bleiben unverändert erhalten.
azmail-error-save-marks = Die Lesemarkierungen konnten nicht gespeichert werden: { $why }
azmail-error-write = { $key } konnte nicht geschrieben werden: { $why }
azmail-bridge-no-password = Der Schlüsselbund des Systems hat kein Kennwort der Brücke ({ $outcome }). Machen Sie in AzDrive ein neues: Datei > Optionen > Laufwerke.

## Account Settings: Other programs (the Azlin Bridge)

azmail-bridge-copy = Kopieren
azmail-bridge-not-set-up = Die Azlin-Brücke lässt Apple Mail, Thunderbird oder Outlook, den Finder oder Explorer und Kalender- und Kontaktprogramme auf diesem Computer auf das Azlin-Laufwerk zugreifen. Richten Sie sie in AzDrive ein: Datei > Optionen > Laufwerke.
azmail-bridge-running = Die Azlin-Brücke läuft auf diesem Computer. Das andere Programm mit diesen Einstellungen und dem Kennwort der Brücke einrichten:
azmail-bridge-not-running = Die Azlin-Brücke ist eingerichtet, läuft aber nicht. Starten Sie sie in AzDrive: Datei > Optionen > Laufwerke.
azmail-bridge-mail = E-Mail (Apple Mail, Thunderbird, Outlook)
azmail-bridge-files = Dateien (Finder, Explorer, die Dateimanager)
azmail-bridge-calendars = Kalender und Kontakte
azmail-bridge-copy-all = Alle Einstellungen kopieren
azmail-bridge-every-setting = alle Einstellungen
azmail-bridge-copy-password = Kennwort kopieren
azmail-bridge-copied = Kopiert: { $what }.
azmail-bridge-no-file-password = Die Geheimnisdatei der Brücke hat kein Kennwort. Machen Sie in AzDrive ein neues: Datei > Optionen > Laufwerke.
azmail-bridge-asking-keyring = Frage den Schlüsselbund des Systems nach dem Kennwort der Brücke …
azmail-bridge-password-copied = Das Kennwort der Brücke wurde kopiert. Es dort einfügen, wo das andere Programm nach dem Kennwort fragt. Es verschwindet in einer Minute wieder aus der Zwischenablage.

## The account wizard and Account Settings

azmail-acct-step-account = Konto
azmail-acct-step-incoming = Posteingang
azmail-acct-step-sending = Senden
azmail-acct-step-finish = Fertig stellen
azmail-acct-category-account = Konto
azmail-acct-category-other = Andere Programme
azmail-acct-kind-imap = IMAP-Server
azmail-acct-kind-azlin = Azlin-Laufwerk
azmail-acct-kind-pop3 = POP3-Server
azmail-acct-kind-jmap = JMAP-Server
azmail-acct-pop3-note = Lädt den Posteingang auf diesen Computer. Alle anderen Ordner gibt es nur auf diesem Computer.
azmail-acct-jmap-note = Bewahrt eine Kopie jedes Postfachs auf diesem Computer auf.
azmail-acct-pop3-server = Posteingangsserver (POP3) und Port:
azmail-acct-jmap-server = JMAP-Server (der Host des Mail-Anbieters) und Port:
azmail-acct-pop3-delete = Nachrichten nach dem Herunterladen vom Server löschen
azmail-acct-pop3-delete-note = Aus: die Nachrichten bleiben auf dem Server, und AzMail lädt jede nur einmal herunter.
azmail-acct-jmap-url = Sitzungs-URL (nur wenn sie nicht https://<Server>/.well-known/jmap ist):
azmail-acct-jmap-url-example = https://mail.example.org/jmap/session
azmail-acct-azlin-note = E-Mails liegen als Dateien im Azlin-Laufwerk (eine pro Nachricht, unter mail/) und als Kopie auf diesem Computer.
azmail-acct-azlin-sending-note = Das Azlin-Laufwerk speichert die E-Mails. AzMail sendet von diesem Computer, wie hier gewählt; das nächste Senden/Empfangen legt die gesendete Kopie ins Laufwerk.
# Modus B: Das Laufwerk nennt den Mailserver, die E-Mails werden aus dem Laufwerk gelesen und über den Server gesendet.
azmail-acct-server-note = E-Mails werden aus dem Azlin-Laufwerk gelesen und über den Mailserver { $host } gesendet.
azmail-acct-server-password = Postfach-Passwort
azmail-acct-server-password-note = Das Passwort dieses Postfachs auf dem Mailserver. Es liegt im Schlüsselbund des Systems.
azmail-server-mode-on = Versand dieses Kontos jetzt über { $host }.
azmail-server-mode-password = Versand dieses Kontos jetzt über { $host }. Postfach-Passwort unter Kontoeinstellungen, Senden eingeben.
azmail-server-login-differs = Der Mailserver nennt für dieses Postfach den Login „{ $login }“. AzMail meldet sich nur mit der Adresse an. Dieses Konto sendet weiter von diesem Computer.
azmail-server-elsewhere = Das Laufwerk Ihres Teams nennt den Mailserver { $server }. Er gehört nicht zu Ihrer Domain. Dieses Konto sendet weiter wie bisher.
azmail-server-not-saved = Der Mailserver Ihres Teams konnte nicht in das Konto übernommen werden: { $why }
azmail-server-file-problem = Datei über den Mailserver im Laufwerk nicht verwendbar: { $why }. Das Konto sendet wie bisher.
azmail-reading-server-password = Lese Postfach-Passwort aus dem Schlüsselbund des Systems…
azmail-keyring-no-server-password = Kein Postfach-Passwort für dieses Konto im Schlüsselbund des Systems ({ $outcome }). E-Mails warten im Postausgang. Passwort unter Kontoeinstellungen, Senden eingeben.
azmail-acct-saved = Die Kontoeinstellungen sind gespeichert.
azmail-acct-added = { $address } wurde hinzugefügt
azmail-acct-exists = { $address } ist in AzMail bereits vorhanden. Ändern Sie das Konto in den Kontoeinstellungen.
azmail-acct-enter-address = E-Mail-Adresse eingeben.
azmail-acct-enter-token = Laufwerkstoken eingeben oder ein Laufwerk erstellen.
azmail-acct-paste-token = OAuth-Zugriffstoken einfügen.
azmail-acct-enter-password = Kennwort oder App-Kennwort eingeben.
azmail-form-bad-email = E-Mail-Adresse eingeben (name@example.org).
azmail-form-no-imap-host = IMAP-Server eingeben.
azmail-form-no-incoming-host = { $protocol }-Server eingeben.
azmail-form-bad-port = Der { $field }-Port „{ $value }“ ist kein Port (1 – 65535).
azmail-form-plain-not-local = Eine unverschlüsselte Verbindung ist nur zu einem Testserver auf diesem Computer erlaubt, nicht zu { $host }: das Kennwort ginge im Klartext durchs Netz.
azmail-form-no-token-server = Azlin-Tokenserver eingeben (https://...) oder in den Endpunkten von ~/.azlin/config.json, in AZLIN_TOKEN_URL oder mit --azlin-token-url nennen.
azmail-form-no-drive = Laufwerks-ID eingeben (d_...) oder ein Laufwerk erstellen.
azmail-acct-saving = Speichere und verbinde das Konto…
azmail-acct-add-title = Konto hinzufügen
azmail-acct-back = < Zurück
azmail-acct-next = Weiter >
azmail-acct-save = Speichern
azmail-acct-oauth-token = OAuth-Zugriffstoken (XOAUTH2):
azmail-acct-password = Kennwort:
azmail-acct-keep-saved = Leer lassen, um das gespeicherte zu behalten
azmail-acct-type = Kontotyp:
azmail-acct-imap-note = Bewahrt eine Kopie jedes Ordners auf diesem Computer auf.
azmail-acct-your-name = Name:
azmail-acct-name-example = Beispiel: Ada Lovelace
azmail-acct-address = E-Mail-Adresse:
azmail-acct-address-example = Beispiel: ada@example.org
azmail-acct-app-password-note = Gmail und iCloud brauchen ein App-Kennwort.
azmail-acct-oauth-grant-note = Ein Zugriffstoken läuft nach etwa einer Stunde ab. Damit AzMail es erneuert, stattdessen die Berechtigung einfügen, die das Werkzeug des Anbieters ausgibt, als JSON mit "access_token", "refresh_token", "expires_at", "token_url" und "client_id".
azmail-acct-use-oauth = Mit einem OAuth-Zugriffstoken (XOAUTH2) statt eines Kennworts anmelden
azmail-acct-token-server-example = https://... (der Tokenserver des Azlin-Anbieters)
azmail-acct-keep-token = Leer lassen, um das zu behalten, das AzMail hat
azmail-acct-token-server = Azlin-Tokenserver:
azmail-acct-drive-id = Laufwerks-ID:
azmail-acct-drive-token = Laufwerkstoken:
azmail-acct-drive-token-note = Ein Laufwerkstoken für diesen Computer, vom Azlin-Anbieter oder aus den Geräten von AzDrive. Jede Anmeldung ersetzt es durch ein neues. Für AzMail ein eigenes Token verwenden, nicht eines, das AzDrive verwendet.
azmail-acct-create-drive = Laufwerk erstellen
azmail-acct-code-saved = Ich habe den Code gespeichert
azmail-acct-asking-drive = Frage den Tokenserver nach einem neuen Laufwerk…
azmail-acct-new-drive-what = Ein neues, leeres Laufwerk bei diesem Tokenserver (dem eines Entwicklungs-Tokenservers: ein echtes kommt vom Azlin-Anbieter).
azmail-acct-local-folder = Lokaler E-Mail-Ordner:
azmail-acct-imap-server = Posteingangsserver (IMAP) und Port:
azmail-acct-server-not-found = Der Server wurde nicht gefunden. Geben Sie ihn ein.
azmail-acct-user-name = Benutzername:
azmail-acct-unencrypted = Unverschlüsselte Verbindung (nur für einen Testserver auf diesem Computer)
azmail-acct-send-mail = E-Mails senden:
azmail-acct-smtp-server = Postausgangsserver (SMTP) und Port:
azmail-acct-tls-implicit = verschlüsselt ab dem ersten Byte
azmail-acct-tls-starttls = vor der Anmeldung mit STARTTLS verschlüsselt
azmail-acct-submission-note = AzMail meldet sich bei { $host } Port { $port } an (dem Postausgangsserver der Seite „Server“), mit dem Kennwort oder Token dieses Kontos, { $protection }, und übergibt ihm jede E-Mail. Gmail, iCloud und Fastmail wollen ein App-Kennwort. Für eine Verbindung, die nicht direkt zustellen kann; DKIM unten signiert trotzdem als die eigene Domain.
azmail-acct-direct-note = AzMail übergibt jede E-Mail den eigenen Mailservern der Empfänger. Manche Anbieter nehmen E-Mails nur von einem vertrauenswürdigen Server an; AzMail merkt sich diese und behält solche E-Mails im Postausgang.
azmail-acct-starttls = STARTTLS verwenden, wenn der Server es anbietet
azmail-acct-dkim = Meine E-Mails mit DKIM signieren (braucht eine eigene Domain mit bearbeitbarem DNS)
azmail-acct-domain-selector = Domain und Selektor:
azmail-acct-create-key = Schlüssel erstellen
azmail-acct-create-new-key = Neuer Schlüssel
azmail-acct-check-dns = DNS prüfen
azmail-acct-working = In Arbeit…
azmail-acct-dkim-what = AzMail erstellt den Schlüssel auf diesem Computer und bewahrt seine private Hälfte im Schlüsselbund des Systems auf. Die öffentliche Hälfte gehört ins DNS der Domain.
azmail-acct-publish-txt = Diesen TXT-Eintrag im DNS der Domain veröffentlichen:
azmail-acct-zone-line = Als Zeile einer Zonendatei:
azmail-acct-new-key-note = Ein neuer Schlüssel: „Speichern“ legt ihn in den Schlüsselbund des Systems. Bis sein Eintrag veröffentlicht ist, können Empfänger die Signatur nicht prüfen.
azmail-dkim-note-dmarc = DMARC: Einen TXT-Eintrag { $name } mit „{ $value }“ veröffentlichen. DMARC besteht allein mit DKIM, weil die Signatur { $domain } nennt, die eigene Domain der Absenderadresse. Empfänger schicken ihre Berichte an { $address }; sobald sie sauber aussehen, bittet p=quarantine sie, durchfallende E-Mails als Spam abzulegen.
azmail-dkim-note-spf = SPF listet die Computer, die für { $domain } senden dürfen. Die Adresse eines Heimanschlusses gehört dem Internetanbieter und ändert sich, deshalb kann SPF sie nicht aufführen. Den SPF-Eintrag der Domain auf ~all enden lassen, nicht auf -all (oder „v=spf1 ~all“ veröffentlichen, wenn sie keinen hat). DKIM bringt die E-Mail durch DMARC; ein hartes -all lässt Empfänger, die nur SPF prüfen, sie ablehnen.
azmail-dkim-note-ptr = Reverse DNS (PTR): Empfänger schlagen den Namen der Adresse nach, von der eine E-Mail kommt. Ein Heimanschluss hat den allgemeinen Namen des Anbieters, und manche Empfänger lehnen solche Adressen ab (Gmail: 5.7.25 ohne PTR; Outlook und andere: Listen von Heimadressen wie Spamhaus PBL, 5.7.1). AzMail merkt sich jede Domain, die ablehnt, und behält diese E-Mails im Postausgang für ein Relay.
azmail-dkim-note-port = Die direkte Zustellung spricht mit dem Mailserver jedes Empfängers über Port 25. Viele Internetanbieter für Privatkunden sperren ausgehenden Port 25; wenn gar kein Mailserver erreichbar ist, prüft AzMail den Port und sagt es.
azmail-dkim-published = DKIM-Eintrag: veröffentlicht, mit diesem Schlüssel.
azmail-dkim-revoked = DKIM-Eintrag: Der Schlüssel unter diesem Namen ist widerrufen (p= ist leer). Den Eintrag oben veröffentlichen.
azmail-dkim-other-key = DKIM-Eintrag: Unter diesem Namen ist ein anderer Schlüssel veröffentlicht (p={ $key }). Stattdessen den Eintrag oben veröffentlichen.
azmail-dkim-missing = DKIM-Eintrag: noch nicht gefunden (ein neuer Eintrag kann bis zu einer Stunde brauchen, bis er sichtbar ist).
azmail-dkim-unknown = DKIM-Eintrag: DNS konnte nicht gefragt werden ({ $why }).
azmail-dkim-dmarc = DMARC: { $record }
azmail-dkim-no-dmarc = DMARC: noch kein Eintrag (siehe den Hinweis unten).
azmail-dkim-spf-hard = SPF ({ $record }) endet auf -all. Empfänger, die streng nach SPF prüfen, lehnen E-Mails von diesem Computer ab; ~all ist sicherer.
azmail-dkim-spf = SPF: { $record }
azmail-dkim-no-spf = SPF: kein Eintrag (siehe den Hinweis unten).
azmail-dkim-asked = Gefragte DNS-Server: { $servers }
azmail-acct-azlin-drive-at = das Azlin-Laufwerk { $drive } bei { $server }
azmail-acct-finish-what = „Fertig stellen“ fügt das Konto hinzu und empfängt seine E-Mails.
azmail-acct-summary-account = Konto: { $address }
azmail-acct-summary-incoming = Eingehend: { $server }
azmail-acct-summary-sending = Senden: { $how }
azmail-acct-new-drive-encrypted = Das neue Laufwerk { $drive } ist bereit und verschlüsselt: „Fertig stellen“ fügt es als dieses Konto hinzu. Sein WIEDERHERSTELLUNGSCODE wird nur dieses eine Mal angezeigt und nirgends gespeichert. Ihn aufschreiben und getrennt von diesem Computer aufbewahren (Azlin kann ihn nicht zurücksetzen): { $code }
azmail-acct-new-drive = Das neue Laufwerk { $drive } ist bereit: „Fertig stellen“ fügt es als dieses Konto hinzu.
azmail-pending-code = Das neue Laufwerk { $drive } wurde angelegt und verschlüsselt, aber sein Wiederherstellungscode wurde nie angezeigt: AzMail wurde beendet, bevor die Seite ihn zeigen konnte. Das Laufwerk ist leer, seine Schlüssel liegen auf diesem Computer. Für dieses Konto ein neues Laufwerk anlegen.
azmail-pending-code-shown = Der Wiederherstellungscode des Azlin-Laufwerks { $drive } wurde beim Anlegen angezeigt, aber nicht bestätigt. Ist er aufgeschrieben, ist alles bereit; ansonsten in AzDrive einen neuen Wiederherstellungscode erstellen.
azmail-pending-code-unreadable = Eine Notiz zum Wiederherstellungscode eines neuen Laufwerks konnte nicht gelesen werden ({ $why }): das Laufwerk, das sie nennt, ist vielleicht mit einem Code verschlüsselt, den niemand gesehen hat. Für dieses Konto ein neues Laufwerk anlegen.
azmail-acct-no-drive = Es wurde kein Laufwerk erstellt: { $why }
azmail-route-direct = Direkt
azmail-route-smtp = Über einen SMTP-Server
azmail-route-provider-sign-in = Über den Server meines Anbieters (anmelden)
azmail-route-direct-delivery = Direkte Zustellung
azmail-route-provider-signed-in = Über den Server meines Anbieters, angemeldet
azmail-route-tls-required = { ", " }STARTTLS erforderlich
azmail-route-dkim-signed = { $route }, DKIM-signiert ({ $domain })
azmail-dkim-bad-selector = Der Selektor „{ $selector }“ kann kein DNS-Name sein: Buchstaben, Ziffern und -, höchstens 63.
azmail-dkim-create-key-first = Zuerst einen Schlüssel erstellen: AzMail signiert mit einem eigenen Schlüssel, dessen öffentliche Hälfte ins DNS der Domain kommt.
azmail-smtp-enter-server = Den Namen des SMTP-Servers eingeben, z. B. smtp.example.org.
azmail-smtp-bad-port = Der Port ist eine Zahl von 1 bis 65535.

## File: Info, Help, Print

azmail-file-info = Informationen
azmail-file-print = Drucken
azmail-file-help = Hilfe
azmail-file-options = Optionen
azmail-file-exit = Beenden
azmail-info-no-account = Ein E-Mail-Konto hinzufügen, um E-Mails zu empfangen und zu senden. AzMail speichert jeden Ordner als Dateien auf diesem Computer.
azmail-info-azlin = Azlin-Laufwerk { $drive } ({ $server }) – { $folders } Ordner, { $unread } ungelesen
azmail-info-run-server = der Tokenserver dieses Laufs
azmail-info-imap = IMAP { $server } – { $folders } Ordner, { $unread } ungelesen
azmail-info-add-account = Konto hinzufügen
azmail-info-account-settings = Kontoeinstellungen
azmail-info-now = Jetzt: { $status } ({ $percent } %).
azmail-info-send-receive = Senden/Empfangen
azmail-info-title = Kontoinformationen
azmail-info-mail-folder = E-Mails liegen in { $folder }
azmail-help-shortcuts = Tastenkombinationen
azmail-help-mail-folder = E-Mail-Ordner
azmail-help-accounts = Konten
azmail-print-from = Von:
azmail-print-sent = Gesendet:
azmail-print-to = An:
azmail-print-cc = Cc:
azmail-print-subject = Betreff:
azmail-print-attachments = Anlagen:
azmail-print-no-pdf = PDF-Export ist in dieser Version nicht aktiviert.
azmail-print-select-first = Zuerst eine Nachricht zum Drucken auswählen.
azmail-printed-to = Gedruckt nach { $path }
azmail-print-not-drawn = Die erste Seite konnte nicht gezeichnet werden.
azmail-print-into = Nach { $folder }
azmail-print-printer = Drucker
azmail-print-pdf-file = PDF-Datei
azmail-print-settings = Einstellungen
azmail-print-memo = Memoformat
azmail-print-memo-what = Der eigene Name über den Kopfzeilen der Nachricht, dann ihr Text.
azmail-print-preview = Vorschau
azmail-print-nothing-open = Keine Nachricht ausgewählt. Eine Nachricht in der Liste auswählen und zu Datei > Drucken zurückkehren.
azmail-print-pages = { $pages ->
    [one] 1 Seite
   *[other] Seite 1 von { $pages }
 }
azmail-print-drawing = Zeichne die Vorschau…
azmail-print-not-read = Die PDF-Datei konnte nicht zurückgelesen werden: { $why }

## The message window

azmail-compose-untitled = Unbenannt - Nachricht (HTML)
azmail-compose-title = { $subject } - Nachricht (HTML)
azmail-forward-separator = ---------- Weitergeleitete Nachricht ----------
azmail-forward-from = Von: { $value }
azmail-forward-date = Datum: { $value }
azmail-forward-subject = Betreff: { $value }
azmail-forward-to = An: { $value }
azmail-forward-cc = Cc: { $value }
azmail-quote-wrote = { $from } schrieb:
azmail-quote-on-wrote = Am { $date } schrieb { $from }:
azmail-quote-date = { $weekday }., { $day }. { $month } { $year } um { $time }
azmail-compose-no-recipient = Mindestens einen Empfänger hinzufügen.
azmail-compose-bad-address = „{ $address }“ ist keine gültige E-Mail-Adresse.
azmail-compose-no-sender = Vor dem Senden die E-Mail-Adresse bei „Von“ eingeben.
azmail-compose-from-placeholder = Name <adresse@example.org>
azmail-compose-closed = Diese Nachricht wurde geschlossen.
azmail-compose-tab-message = Nachricht
azmail-compose-group-include = Einfügen
azmail-compose-attach = Datei anfügen
azmail-compose-link = Link
azmail-compose-group-save = Speichern
azmail-compose-save-draft = Entwurf speichern
azmail-compose-discard = Verwerfen
azmail-compose-local-queued = Im Postausgang der lokalen Ordner. { $reason } AzMail versucht es bei jedem Senden/Empfangen (F9) erneut; mit einem Konto (Datei > Informationen > Konto hinzufügen) kann es stattdessen über den Anbieter senden.
azmail-compose-local-note = Kein Konto: AzMail sendet von diesem Computer direkt an die Mailserver der Empfänger.
azmail-compose-azlin-queued = Im Postausgang. { $reason } AzMail versucht es bei jedem Senden/Empfangen (F9) erneut.
azmail-compose-azlin-note = Azlin-Konto: Entwürfe und gesendete Kopien liegen im Laufwerk (abgeglichen beim Senden/Empfangen). Ausgehende Mails werden wie unter Kontoeinstellungen > Senden festgelegt verschickt.
azmail-compose-sending = Sende…
azmail-compose-queued = Wartet
azmail-compose-send = Senden
azmail-compose-from = Von
azmail-compose-to = An...
azmail-compose-cc = Cc...
azmail-compose-bcc = Bcc...
azmail-compose-subject = Betreff:
azmail-compose-label-to = An
azmail-compose-label-cc = Cc
azmail-compose-label-bcc = Bcc
azmail-compose-label-subject = Betreff
azmail-compose-close = Schließen
azmail-compose-tools = Nachrichtenwerkzeuge
azmail-compose-more-recipients = Cc und Bcc
azmail-compose-link-address = Adresse:
azmail-compose-insert-link = Link einfügen
azmail-compose-save-question = Möchten Sie die Änderungen an dieser Nachricht speichern?
azmail-compose-save-question-detail = Eine gespeicherte Nachricht wird in „Entwürfe“ aufbewahrt.
azmail-compose-dont-save = Nicht speichern
azmail-compose-ask-no-subject = Ohne Betreff senden?
azmail-compose-ask-no-subject-detail = Die Betreffzeile ist leer.
azmail-compose-ask-no-attachment = Ohne Anhang senden?
azmail-compose-ask-no-attachment-detail = Im Text ist von einem Anhang die Rede, es ist aber keiner angehängt.
azmail-compose-send-anyway = Trotzdem senden
azmail-compose-attached = Angefügt:
azmail-compose-remove = Entfernen
azmail-compose-body = Nachrichtentext
azmail-compose-draft = Entwurf
azmail-compose-new = Neue Nachricht
azmail-compose-saving = Speichere den Entwurf…
azmail-compose-saved = Entwurf um { $time } gespeichert.
azmail-compose-status-queued = Im Postausgang, wird beim nächsten Senden/Empfangen gesendet: { $reason }
azmail-compose-not-sent = Nicht gesendet: { $reason }
azmail-compose-attachments = { $count ->
    [one] 1 Anlage
   *[other] { $count } Anlagen
 }
azmail-compose-link-first = Zuerst die Adresse des Links eingeben.
azmail-compose-not-an-address = { $entry } ist keine gültige E-Mail-Adresse.
azmail-outbox-next-try = Nächster Versuch { $when } ({ $attempts ->
        [one] 1 Versuch
       *[other] { $attempts } Versuche
    })
azmail-outbox-failed = Nicht gesendet ({ $attempts ->
        [one] 1 Versuch
       *[other] { $attempts } Versuche
    })
azmail-outbox-next-sync = Geht mit dem nächsten Senden/Empfangen
azmail-compose-account-gone = Das Konto gibt es nicht mehr.
azmail-compose-refused = Nicht zugestellt an { $who }.
azmail-compose-refused-waiting = Weitere Versuche an { $who }.
azmail-compose-refused-others = Alle anderen haben die Nachricht erhalten.
azmail-compose-send-again = Erneut senden
azmail-compose-ask-discard = Diesen Entwurf löschen?
azmail-compose-ask-discard-detail = Das kann nicht rückgängig gemacht werden.
azmail-compose-delete-draft = Entwurf löschen
azmail-compose-draft-not-deleted = Der Entwurf konnte nicht gelöscht werden: { $why }
azmail-compose-not-attached = Nicht angehängt, die Datei ist nicht lesbar: { $files }
azmail-sent-unfiled-notice = Gesendet, die Kopie fehlt in „Gesendete Elemente“: { $subject } ({ $why })
azmail-outbox-unfiled = Gesendet, Kopie fehlt
azmail-outbox-refused = Nicht zugestellt an { $count ->
        [one] { $who }
       *[other] { $count } Empfänger
    }
azmail-compose-draft-not-saved = Der Entwurf konnte nicht gespeichert werden: { $why }
azmail-compose-in-outbox = Im Postausgang: { $subject }
azmail-compose-draft-later = Der Entwurf ist hier gespeichert; das nächste Senden/Empfangen legt ihn ins Azlin-Laufwerk ({ $why }).
azmail-ban-sends-nothing = Das Senden ist für dieses Konto deaktiviert; ausgehende E-Mails bleiben im Postausgang.

## Options, a mail's web content, the shortcuts

azmail-options-title = AzMail-Optionen
azmail-remote-pictures = { $count ->
    [one] 1 Bild
   *[other] { $count } Bildern
 }
azmail-remote-fonts = { $count ->
    [one] 1 Schriftart
   *[other] { $count } Schriftarten
 }
azmail-remote-style-sheets = { $count ->
    [one] 1 Stylesheet
   *[other] { $count } Stylesheets
 }
azmail-remote-and = { $first } und { $last }
azmail-shortcut-leave-file = Die Registerkarte „Datei“ verlassen
azmail-shortcut-save-draft = Den Entwurf speichern

## Send/Receive's errors

azmail-sync-connect = keine Verbindung möglich: { $detail }
azmail-sync-auth = der Server hat die Anmeldung abgelehnt: { $detail }
azmail-sync-protocol = unerwartete Serverantwort: { $detail }
azmail-sync-storage = der E-Mail-Ordner konnte nicht geschrieben werden: { $detail }
azmail-sync-stopped = angehalten
azmail-sync-drafts-not-filed = Die Entwürfe sind nicht auf dem Server: { $why }
azmail-sync-old-drafts-stay = Alte Fassungen der Entwürfe sind noch auf dem Server: { $why }
azmail-sync-sent-not-filed = Gesendete E-Mails fehlen im Ordner für Gesendetes auf dem Server: { $why }
azmail-sync-sent-twice = Einige gesendete E-Mails sind doppelt aufgeführt: { $why }
azmail-sync-no-folders = Die Ordner auf diesem Computer konnten nicht angelegt werden: { $why }
azmail-sync-not-given = { $count ->
    [one] Der Server hat 1 E-Mail nicht herausgegeben. Beim nächsten Senden/Empfangen wird sie wieder angefragt.
   *[other] Der Server hat { $count } E-Mails nicht herausgegeben. Beim nächsten Senden/Empfangen werden sie wieder angefragt.
 }
azmail-sync-too-large = { $count ->
    [one] 1 E-Mail ist zu groß für AzMail und bleibt auf dem Server.
   *[other] { $count } E-Mails sind zu groß für AzMail und bleiben auf dem Server.
 }
azmail-sent-notice = Gesendet: { $subject }

## Eigene Ablehnungen von AzMail: ein Ordnerbefehl, den es nicht ausführt, und ein Befehl, der abgebrochen wurde (SyncError::Refused)

azmail-refuse-rename-built-in = integrierte Ordner (Posteingang, Gesendete Elemente, Entwürfe, Gelöschte Elemente, Junk-E-Mail, Archiv) können nicht umbenannt werden
azmail-refuse-delete-built-in = integrierte Ordner (Posteingang, Gesendete Elemente, Entwürfe, Gelöschte Elemente, Junk-E-Mail, Archiv) können nicht gelöscht werden
azmail-refuse-no-trash = der Server hat keinen Ordner „Gelöschte Elemente“; Nachrichten auf dem Server endgültig löschen
azmail-command-canceled = Befehl von AzMail unerwartet abgebrochen. Senden/Empfangen ausführen, um den Ordnerstatus zu aktualisieren.
azmail-refuse-name-empty = der Ordner braucht einen Namen: { $name }
azmail-refuse-name-chars = Ordnernamen dürfen keine Steuerzeichen, `*` oder `%` enthalten: { $name }
azmail-refuse-name-delimiter = Ordnernamen dürfen `{ $delimiter }` nicht enthalten (`{ $delimiter }` nur zwischen Unterordnern verwenden): { $name }
azmail-refuse-name-long = der Ordnername ist länger als 200 Zeichen: { $name }
azmail-refuse-folder-needs-name = ein Ordner braucht einen Namen
azmail-refuse-folder-taken = ein Ordner mit diesem Namen ist schon vorhanden
azmail-refuse-name-reserved = dieser Name ist für einen integrierten E-Mail-Ordner reserviert

# Die eigenen Wörter der Seitenleiste (der Statusplatz) und der Vorschau
azmail-sidebar-unread = Ungelesen
azmail-preview-title = Nachricht
azmail-preview-details = Nachrichtendetails
azmail-preview-attachments = Anhänge
azmail-preview-people = Personen
azmail-preview-pictures-held = Bilder zurückgehalten: { $held }
azmail-cmd-share = Teilen
azmail-cmd-open-with = Öffnen mit...
azmail-share-unsupported = Teilen ist hier nicht möglich: { $reason }
azmail-share-failed = Teilen ist fehlgeschlagen: { $reason }
azmail-share-refused = Das System hat das Teilen abgelehnt: { $reason }
azmail-share-too-big = Diese Datei ist zu groß zum Teilen ({ $size }).
azmail-share-nothing = Zuerst ein Element zum Teilen auswählen.
azmail-open-not-mail = Dieser Link ist keine Mailadresse: AzMail öffnet mailto:-Links.
azmail-open-file = AzMail kann die Datei { $name } noch nicht öffnen.
azmail-open-text = AzMail öffnet nur mailto:-Links.
azmail-mailto-cut = Der Link enthielt mehr Inhalt, als eine Nachricht zulässt; der Rest wurde weggelassen.
azmail-more-attachments = ({ $count } weitere Anhänge)
azmail-sidebar-up-to-date = Aktuell
azmail-sidebar-failed = Fehlgeschlagen
azmail-sidebar-partly = Unvollständig

azmail-notice-sync-running = Senden/Empfangen läuft gerade. Nach Abschluss noch einmal versuchen.
azmail-notice-no-such-folder = Der Server hat diesen Ordner nicht.
azmail-notice-imap-send-receive-first = Zuerst Senden/Empfangen (F9): AzMail meldet sich dann am Mailserver an.
azmail-imap-removed-held = { $count ->
    [one] 1 Nachricht aus { $folder } ist auf dem Server nicht mehr da; sie bleibt { $days } Tage auf diesem Computer, in { $where }.
   *[other] { $count } Nachrichten aus { $folder } sind auf dem Server nicht mehr da; sie bleiben { $days } Tage auf diesem Computer, in { $where }.
 }
azmail-imap-hold-refused = { $count ->
    [one] Der Server hat 1 Nachricht nicht mehr, die hier vorhanden ist; sie blieb in ihrem Ordner, weil { $why }. Ein späteres Senden/Empfangen, das sie datieren kann, entfernt sie aus dem Ordner.
   *[other] Der Server hat { $count } Nachrichten nicht mehr, die hier vorhanden sind; sie blieben in ihren Ordnern, weil { $why }. Ein späteres Senden/Empfangen, das sie datieren kann, entfernt sie aus den Ordnern.
 }
azmail-imap-problem = Der Server hat eine Änderung in { $folder } nicht angenommen: { $why }
azmail-imap-sweep-failed = Alte entfernte E-Mails ließen sich auf diesem Computer nicht aufräumen: { $why }
azmail-cmd-save-attachment = Speichern unter...
azmail-option-recent-only = Zuerst nur neuere Post laden (ein Jahr, 5000 Nachrichten je Ordner)
azmail-option-notify = Benachrichtigungen bei neuer Post
azmail-option-notify-content = Absender und Betreff anzeigen
azmail-notify-count = { $count ->
    [one] 1 neue Nachricht
   *[other] { $count } neue Nachrichten
}
azmail-cmd-load-older = Ältere Post laden
azmail-notice-nothing-older = Alle Nachrichten dieses Ordners sind bereits heruntergeladen.
azmail-notice-loaded-older = { $count ->
    [one] 1 ältere Nachricht geladen; { $left } liegen noch auf dem Server.
   *[other] { $count } ältere Nachrichten geladen; { $left } liegen noch auf dem Server.
 }
azmail-notice-loaded-older-all =
    { $count ->
    [one] 1 ältere Nachricht geladen; alle E-Mails dieses Ordners sind jetzt da.
       *[other] { $count } ältere Nachrichten geladen; alle E-Mails dieses Ordners sind jetzt da.
     }
azmail-notice-not-loaded-older = Ältere Post konnte nicht geladen werden: { $why }
azmail-ask-delete-folder = Den Ordner „{ $folder }“ löschen?
azmail-ask-delete-folder-detail = Der Ordner und die Post darin werden auch auf dem Server gelöscht.
azmail-ask-delete-all = { $count ->
    [one] Die eine Nachricht in „{ $folder }“ löschen?
   *[other] Alle { $count } Nachrichten in „{ $folder }“ löschen?
 }
azmail-ask-delete-all-to-trash = Die Nachrichten wandern in den Papierkorb.
azmail-ask-delete-all-for-good = Die Nachrichten werden endgültig gelöscht.
azmail-ask-delete-chosen = { $count ->
    [one] Diese Nachricht endgültig löschen?
   *[other] Diese { $count } Nachrichten endgültig löschen?
 }
azmail-ask-delete-chosen-detail = Dies kann nicht rückgängig gemacht werden.
azmail-ask-button-delete = Löschen
azmail-ask-folder-name = Name (Work/2027 schreiben für einen Ordner in Work):
azmail-ask-new-folder = Neuer Ordner
azmail-ask-rename-folder = Ordner umbenennen
azmail-cmd-copy-to = Kopieren nach
azmail-notice-select-folder-first = Zuerst einen Ordner öffnen.
azmail-notice-folder-has-a-task = Posteingang, Gesendet, Entwürfe, Papierkorb, Spam und Archiv behalten ihren Namen und bleiben.
azmail-notice-folder-is-empty = Der Ordner ist leer.
azmail-notice-folder-made = Ordner angelegt
azmail-notice-folder-not-made = Der Ordner konnte nicht angelegt werden: { $why }
azmail-notice-folder-renamed = Ordner umbenannt
azmail-notice-folder-not-renamed = Der Ordner konnte nicht umbenannt werden: { $why }
azmail-notice-folder-deleted = Ordner gelöscht
azmail-notice-folder-not-deleted = Der Ordner konnte nicht gelöscht werden: { $why }
azmail-notice-copied = { $count ->
    [one] 1 Nachricht nach { $folder } kopiert.
   *[other] { $count } Nachrichten nach { $folder } kopiert.
 }
azmail-notice-not-copied = Kopieren nach { $folder } ist fehlgeschlagen: { $why }
azmail-option-threads = Nachrichten nach Unterhaltung gruppieren
azmail-cmd-conversation = Unterhaltung öffnen
azmail-list-conversation = { $who } ({ $count })
azmail-acct-signature = Signatur
azmail-acct-signature-hint = Unter jeder neuen Nachricht, Antwort und Weiterleitung (reiner Text)
azmail-option-isp-database = Unbekannte Domains in Mozillas Anbieter-Datenbank nachschlagen (sendet den Domainnamen)

## Senden über einen Relay-Dienst (Beta)
azmail-route-relay = Über einen Relay-Dienst (Beta)
azmail-route-relay-described = Über { $service } (Relay-Dienst)
azmail-relay-service = Dienst:
azmail-relay-region = Region des Dienstes (zum Beispiel eu-west-1):
azmail-relay-region-example = eu-west-1
azmail-relay-login = SMTP-Login des Dienstes:
azmail-relay-key = Schlüssel oder Token des Dienstes:
azmail-relay-key-note = Leer lassen, um den gespeicherten Schlüssel zu behalten.
azmail-relay-note = E-Mails gehen an { $service } ({ $host }, Port { $port }), angemeldet mit dem Schlüssel oben. Die Absender-Domain muss beim Dienst bestätigt sein. Die Hilfe des Dienstes: { $docs }
azmail-relay-secret-cloudflare = Ein Cloudflare-API-Token mit der Berechtigung Email Sending: Edit
azmail-relay-secret-resend = Ein API-Schlüssel von Resend
azmail-relay-secret-ses = Das SMTP-Passwort, das für den SMTP-Benutzer erzeugt wurde (nicht der IAM-Geheimschlüssel selbst)
azmail-relay-secret-brevo = Ein SMTP-Schlüssel von Brevo (kein API-Schlüssel)
azmail-relay-secret-postmark = Das Server-Token (es ist Benutzername und Passwort)
azmail-relay-secret-mailgun = Das SMTP-Passwort der Absender-Domain
azmail-relay-secret-sendgrid = Ein SendGrid-API-Schlüssel mit der Berechtigung Mail Send
azmail-relay-secret-mandrill = Ein aktiver API-Schlüssel von Mailchimp Transactional
azmail-relay-choose-service = Den Relay-Dienst wählen.
azmail-relay-enter-key = Schlüssel oder Token des Relay-Dienstes eingeben.
azmail-relay-enter-region = Region des Dienstes eingeben, zum Beispiel eu-west-1.
azmail-relay-bad-region = { $region } ist kein gültiger Regionsname (nur Buchstaben, Ziffern und Bindestriche).
azmail-relay-enter-login = SMTP-Login des Dienstes eingeben.
azmail-keyring-relay-saved = Der Schlüssel des Relay-Dienstes ist im Schlüsselbund des Systems gespeichert.
azmail-keyring-relay-not-saved = Der Schlüssel des Relay-Dienstes konnte nicht im Schlüsselbund des Systems gespeichert werden ({ $outcome }): AzMail behält ihn nur, bis es geschlossen wird. Ihn dann erneut eingeben.
azmail-keyring-no-relay = Der Schlüsselbund des Systems hat keinen Schlüssel des Relay-Dienstes für dieses Konto ({ $outcome }): E-Mails warten im Postausgang, bis der Schlüssel unter Kontoeinstellungen, Senden eingegeben ist.
azmail-reading-relay = Lese den Schlüssel des Relay-Dienstes aus dem Schlüsselbund des Systems…

## Postfach von einem alten Konto umziehen (Beta)
azmail-info-move-mail = E-Mails umziehen (Beta)
azmail-option-migration-method = E-Mails umziehen mit (Beta)
azmail-migrate-title = E-Mails umziehen (Beta)
azmail-migrate-intro = Kopiert die E-Mails eines alten Kontos in ein neues, Ordner für Ordner, mit Gelesen-Markierungen und Datum. Das alte Konto behält seine E-Mails. Ein angehaltener Lauf geht dort weiter, wo er endete.
azmail-migrate-need-two = Zuerst das alte und das neue Konto hinzufügen (Datei > Informationen > Konto hinzufügen). Das neue Konto muss ein IMAP- oder ein JMAP-Konto sein. Azlin-Laufwerke werden von hier aus nicht umgezogen.
azmail-migrate-from = E-Mails von:
azmail-migrate-to = umziehen nach:
azmail-migrate-method = Verfahren: { $method }. Änderbar unter Datei > Optionen > E-Mail.
azmail-migrate-choice-pull = Abholen (Beta)
azmail-migrate-choice-imap-copy = IMAP-Kopie (Beta)
azmail-migrate-choice-gmail-forwarding = Weiterleitungsregel bei Gmail (Beta)
azmail-migrate-choice-graph-forwarding = Weiterleitungsregel bei Outlook und Microsoft 365 (Beta)
azmail-migrate-choice-manual-forwarding = Weiterleitung von Hand eingerichtet (Beta)
azmail-migrate-pull-what = Abholen: Lädt Nachrichten aus dem alten Konto in das neue, ohne Einstellungen beim alten Anbieter zu ändern.
azmail-migrate-unfinished = Dieses Verfahren gibt es noch nicht: Es braucht eine App von uns, die beim Anbieter angemeldet ist. Abholen unter Datei > Optionen > E-Mail wählen.
azmail-app-id-is = App-ID für { $provider }: { $id }
azmail-app-id-missing = Noch keine App-ID für { $provider }.
azmail-app-id-problem = Die App-ID des Teams ist nicht verwendbar: { $why }
azmail-app-id-share = Für das ganze Team verwenden
azmail-app-id-share-of = Für das Team von { $account } verwenden
azmail-app-id-replace = App-ID des Teams ersetzen
azmail-app-id-other = Im Laufwerk des Teams liegt eine andere App-ID für { $provider }: { $id }
azmail-app-id-waits = Sie kommt beim nächsten Senden/Empfangen in das Laufwerk des Teams.
azmail-app-id-shared = Die App-ID für { $provider } liegt im Laufwerk des Teams.
azmail-app-id-not-shared = Die App-ID konnte nicht geteilt werden: { $why }
azmail-app-id-own = Eigene App-ID
azmail-migrate-start = Umzug starten
azmail-migrate-stop = Anhalten
azmail-migrate-waiting-key = Lese die Kennwörter aus dem Schlüsselbund des Systems…
azmail-migrate-connecting = Verbinde mit den beiden Konten…
azmail-migrate-running = Kopiere { $folder }: bisher { $done } Nachrichten.
azmail-migrate-stopping = Halte nach dem laufenden Stapel an…
azmail-migrate-done = { $copied ->
    [one] 1 Nachricht umgezogen.
   *[other] { $copied } Nachrichten umgezogen.
 } { $skipped } waren schon da, { $failed } ließen sich nicht umziehen.
azmail-migrate-done-stopped = Angehalten. { $copied ->
    [one] 1 Nachricht umgezogen.
   *[other] { $copied } Nachrichten umgezogen.
 } „Umzug starten“ macht dort weiter, wo dieser endete.
azmail-migrate-folders-made = Im neuen Konto angelegte Ordner: { $folders }
azmail-migrate-same = Zwei verschiedene Konten wählen.
azmail-migrate-wait-for-sync = Senden/Empfangen läuft. Warten, bis es fertig ist.
azmail-migrate-busy = Senden/Empfangen wartet, bis der Umzug fertig ist.
azmail-migrate-no-key = Der Schlüsselbund des Systems hat kein Kennwort für { $account } ({ $outcome }). Es zuerst unter Kontoeinstellungen eingeben.
azmail-migrate-old-failed = Das alte Konto { $account } ließ sich nicht öffnen: { $why }
azmail-migrate-new-failed = Das neue Konto { $account } ließ sich nicht öffnen: { $why }
azmail-migrate-copy-failed = Das Kopieren wurde abgebrochen: { $why }
azmail-migrate-crashed = Das Kopieren wurde unerwartet abgebrochen. „Umzug starten“ macht dort weiter, wo es endete.

# ---- Datei > Informationen > Regeln (Beta) ----
azmail-info-rules = Regeln (Beta)
azmail-rules-title = Regeln (Beta)
azmail-rules-intro = Regeln verschieben, markieren oder löschen neue E-Mails im Posteingang nach jedem Senden/Empfangen.
azmail-rules-no-server = Regeln brauchen ein Konto mit Ordnern auf einem Server (IMAP oder JMAP).
azmail-rules-of = Regeln von { $account }
azmail-rules-unreadable = Die Regeldatei ließ sich nicht laden: { $why }. AzMail lässt sie unverändert und wendet bis zur Behebung keine Regeln an.
azmail-rules-none = Noch keine Regel
azmail-rules-new = Neue Regel
azmail-rules-from = Die Nachricht kommt von (eine Adresse oder ein Teil davon)
azmail-rules-subject = Der Betreff enthält das Wort
azmail-rules-do = Dann
azmail-rules-folder = In diesen Ordner ablegen
azmail-rules-act-move = In einen Ordner verschieben
azmail-rules-act-read = Als gelesen markieren
azmail-rules-act-star = Mit Stern markieren
azmail-rules-act-delete = Löschen
azmail-rules-add = Regel hinzufügen
azmail-rules-delete = Löschen
azmail-rules-need-condition = Eine Adresse oder ein Wort aus dem Betreff eingeben.
azmail-rules-need-folder = Das Konto hat noch keinen Ordner zum Ablegen. Zuerst Senden/Empfangen ausführen.
azmail-rules-cannot-run = Diese Regel lässt sich nicht verwenden: Ein Text ist zu lang, oder es gibt zu viele Regeln.
azmail-rules-error-write = Die Regeln ließen sich nicht speichern: { $why }
azmail-rules-if-from = von { $value } kommt
azmail-rules-if-to = an { $value } gerichtet ist
azmail-rules-if-subject = { $value } im Betreff hat
azmail-rules-and = und
azmail-rules-or = oder
azmail-rules-then-move = in den Ordner { $folder } verschieben
azmail-rules-then-read = als gelesen markieren
azmail-rules-then-star = mit einem Stern markieren
azmail-rules-then-tag = mit dem Stichwort { $tag } versehen
azmail-rules-then-delete = löschen
azmail-rules-then-forward = an { $address } weiterleiten
azmail-rules-summary = Wenn die Nachricht { $when }: { $then }.
azmail-rules-done = Regeln: { $moved } abgelegt, { $marked } markiert, { $deleted } gelöscht.
azmail-rules-server-only = { $count ->
    [one] 1 E-Mail wurde nicht weitergeleitet oder mit einem Stichwort versehen: Das kann nur der Mailserver.
   *[other] { $count } E-Mails wurden nicht weitergeleitet oder mit einem Stichwort versehen: Das kann nur der Mailserver.
 }
azmail-rules-problem = Die Regeln liefen nicht: { $why }
azmail-rules-folder-gone = Eine Regel verschiebt nach „{ $folder }“, aber den Ordner gibt es nicht. Die E-Mails bleiben im Posteingang.
azmail-ai-done = Sortierung auf diesem Gerät: { $labelled } beschriftet, { $categorised } in eine Kategorie sortiert, { $suggested } vorgeschlagen.
azmail-ai-problem = Die Sortierung auf diesem Gerät lief nicht: { $why }
azmail-ai-remote-problem = Die Sortierung mit { $provider } lief nicht: { $why }
azmail-ai-sort-title = Sortierregeln
azmail-ai-sort-intro = Neue Mails im Posteingang werden auf diesem Gerät sortiert. Zuerst entscheiden Wörter und Kopfzeilen. Ein Modell entscheidet nur, was sie nicht können.
azmail-ai-sort-no-model = Ohne installiertes Modell entscheiden nur die Wörter.
azmail-ai-sort-no-account = Ein Konto hinzufügen, um seine Mails zu sortieren.
azmail-ai-sort-unreadable = Die Sortierregeln konnten nicht gelesen werden: { $why } Bis zur Behebung werden keine Änderungen gespeichert.
azmail-ai-sensitivity = Empfindlichkeit (0 bis 100)
azmail-ai-rule-invoice = Rechnungen und Belege
azmail-ai-rule-newsletter = Newsletter und Werbung
azmail-ai-rule-needs-reply = Mails, die eine Antwort brauchen
azmail-ai-rule-meeting = Einladungen zu Besprechungen
azmail-ai-rule-personal = Persönliche Mails
azmail-ai-rule-fraud = Möglicher Betrug
azmail-ai-then-label = Setzt das Label „{ $name }“
azmail-ai-then-category = Sortiert sie in { $name } ein
azmail-ai-then-folder = Schlägt vor, sie in „{ $name }“ abzulegen
azmail-ai-then-archive = Schlägt vor, sie zu archivieren
azmail-ai-then-read = Schlägt vor, sie als gelesen zu markieren
azmail-ai-then-suspect = Zählt als Zeichen für Betrug
azmail-ai-error-write = Die Sortierregeln konnten nicht geschrieben werden: { $why }
azmail-sieve-uploaded = Der Server führt die Regeln jetzt selbst aus: Er sortiert neue Post von sich aus.
azmail-sieve-declined = Auf dem Server läuft bereits ein eigenes Filter-Skript ({ $name }). AzMail lässt es unverändert und führt die Regeln lokal auf diesem Computer aus.
azmail-sieve-problem = Der Server hat die Regeln nicht angenommen: { $why }

# ---- Datei > Informationen > Spam-Prüfung (Beta) ----
azmail-spam-reason-sender-allowed = Absender als erwünscht markiert.
azmail-spam-reason-sender-blocked = Absender als Spam markiert.
azmail-spam-reason-server-marked = Der Server hat die E-Mail als Spam markiert.
azmail-spam-reason-score-very-high = Der Spam-Wert des Servers ist sehr hoch.
azmail-spam-reason-score-high = Der Spam-Wert des Servers ist hoch.
azmail-spam-reason-score-low = Der Spam-Wert des Servers ist niedrig.
azmail-spam-reason-dmarc-fail = DMARC fehlgeschlagen: Diese E-Mail ist nicht von der Absender-Domain autorisiert.
azmail-spam-reason-spf-fail = Der sendende Server darf für die Domain nicht senden (SPF fehlgeschlagen).
azmail-spam-reason-dkim-fail = Die DKIM-Signatur der E-Mail ist ungültig.
azmail-spam-reason-pretends = Absender oder Link geben sich als jemand anderes aus.
azmail-spam-reason-resembles = Eine Adresse ähnelt einer, die Sie kennen.
azmail-spam-reason-company = Sie nennt eine Firma, kommt aber nicht von deren Adresse.
azmail-spam-reason-new-address = Diese Adresse des Absenders kennen Sie nicht.
azmail-spam-reason-own-name = Sie verwendet Ihren eigenen Namen oder Ihre Adresse.
azmail-spam-reason-mailbox = Es geht um Ihr Postfach, aber sie kommt nicht von Ihrem Anbieter.
azmail-spam-reason-private-mailbox = Geschäftliche E-Mail aus einem privaten Postfach.
azmail-spam-reason-unclear-sender = Sie sagt nicht eindeutig, wer sie gesendet hat.
azmail-spam-reason-too-much = Sie hat mehr Links als eine ehrliche E-Mail.
azmail-spam-reason-unreadable = Ein Teil ihres Textes ist nicht lesbar.
azmail-spam-reason-reply-elsewhere = Antworten gehen an eine andere Adresse.
azmail-spam-reason-link = Ein Link verbirgt sein Ziel.
azmail-spam-reason-wants = Sie fragt nach Daten oder Geld.
azmail-spam-reason-blackmail = Sie fordert Geld für Stillschweigen.
azmail-spam-reason-asks-password = Sie fragt nach einem Kennwort.
azmail-spam-reason-program = Ein Programm ist angehängt.
azmail-spam-reason-letters = Eine Adresse mischt zwei Alphabete.
azmail-spam-reason-only-code = Sie ist nur ein Bild mit einem QR-Code.
azmail-spam-reason-model = Das Modell auf diesem Computer hält sie für Betrug.
azmail-info-spam = Spam-Prüfung (Beta)
azmail-spam-title = Spam-Prüfung (Beta)
azmail-spam-intro = Prüft neue E-Mails in Posteingang und Junk und schlägt Verschiebungen vor. Verschoben wird nach der Bestätigung.
azmail-spam-no-server = Die Spam-Prüfung braucht ein Konto mit Ordnern auf einem Server (IMAP oder JMAP).
azmail-spam-of = Spam-Prüfung von { $account }
azmail-spam-looking = Prüfe die E-Mails…
azmail-spam-nothing = Keine Änderungen nötig: Alle E-Mails liegen passend sortiert.
azmail-spam-unreadable = Die gespeicherten Spam-Entscheidungen konnten nicht gelesen werden: { $why } AzMail lässt sie unverändert und pausiert Vorschläge bis zur Behebung.
azmail-spam-failed = Die E-Mails ließen sich nicht ansehen: { $why }
azmail-spam-to-junk = In den Junk-Ordner verschieben
azmail-spam-to-inbox = In den Posteingang verschieben
azmail-spam-keep = Lassen, wo sie ist
azmail-spam-row-inbox = { $from }: { $subject } (im Posteingang)
azmail-spam-row-junk = { $from }: { $subject } (im Junk-Ordner)
azmail-spam-send-receive-first = Zuerst Senden/Empfangen ausführen: Das Verschieben braucht ein angemeldetes Konto.
azmail-spam-error-write = Die Entscheidung ließ sich nicht speichern: { $why }
azmail-spam-again = Noch einmal ansehen

# Ende-zu-Ende-Verschlüsselung
azmail-crypt-title = Verschlüsselung
azmail-crypt-group = Sicherheit
azmail-crypt-sign = Signieren
azmail-crypt-encrypt = Verschlüsseln
azmail-crypt-encrypted = Verschlüsselt
azmail-crypt-partly-encrypted = Teilweise verschlüsselt
azmail-crypt-opening = Wird geöffnet…
azmail-crypt-signed = Signiert. Schlüssel von { $name } nicht geprüft
azmail-crypt-signed-verified = Signiert von { $name }, geprüft
azmail-crypt-signed-by-other = Signiert von { $name }, nicht vom Absender
azmail-crypt-key-changed = Schlüssel geändert: signiert mit einem anderen Schlüssel von { $name }
azmail-crypt-not-valid = Signatur ungültig
azmail-crypt-unknown-key = Unbekannter Schlüssel
azmail-crypt-signer-expired = Signiert von { $name }, Schlüssel abgelaufen
azmail-crypt-signer-revoked = Signiert von { $name }, Schlüssel widerrufen
azmail-crypt-weak = Signatur zu schwach
azmail-crypt-partly-signed = Teilweise signiert
azmail-crypt-other-sender = Der verschlüsselte Text nennt einen anderen Absender.
azmail-crypt-part-both = Verschlüsselt und signiert
azmail-crypt-part-signed = Signiert
azmail-crypt-part-plain = Nicht signiert, nicht verschlüsselt
azmail-crypt-key-missing = Schlüssel fehlt
azmail-crypt-damaged = Die verschlüsselte Nachricht ist beschädigt oder wurde verändert.
azmail-crypt-not-safe = Die Verschlüsselung dieser Nachricht ist nicht sicher.
azmail-crypt-key-not-usable = Dieser Schlüssel ist nicht verwendbar.
azmail-crypt-key-other-address = Der Schlüssel gehört zu einer anderen Adresse.
azmail-crypt-own-incomplete = Dieser Kopie fehlt ein Teil Ihres Schlüssels. Es wurde nichts geändert.
azmail-crypt-newer-files = Diese Schlüssel stammen von einem neueren AzMail.
azmail-crypt-wrong-passphrase = Falsche Passphrase
azmail-crypt-no-keyring = Der Schlüsselbund des Systems hat nicht geantwortet.
azmail-crypt-error = Nachricht oder Schlüssel nicht lesbar ({ $why }).
azmail-crypt-no-print = Verschlüsselte Nachrichten werden nicht als PDF gespeichert.
azmail-crypt-own-keys = Eigene Schlüssel
azmail-crypt-contacts = Schlüssel der Kontakte
azmail-crypt-no-contacts = Keine Schlüssel von Kontakten
azmail-crypt-create = Schlüssel erstellen
azmail-crypt-import = Schlüssel importieren
azmail-crypt-make-recovery = Wiederherstellungsdatei
azmail-crypt-save-public = Öffentlichen Schlüssel speichern
azmail-crypt-expire = In zwei Jahren ablaufen lassen
azmail-crypt-never-expire = Nie ablaufen lassen
azmail-crypt-revoke = Widerrufen
azmail-crypt-delete = Löschen
azmail-crypt-verify = Prüfen
azmail-crypt-unverify = Prüfung zurücknehmen
azmail-crypt-take = Geänderten Schlüssel verwenden
azmail-crypt-keep = Alten Schlüssel behalten
azmail-crypt-save-file = Datei speichern
azmail-crypt-code-noted = Code notiert
azmail-crypt-code-title = Wiederherstellungscode
azmail-crypt-code-once = Er wird einmal angezeigt. Datei und Code zusammen öffnen den Schlüssel.
azmail-crypt-passphrase = Passphrase der Schlüsseldatei
azmail-crypt-no-recovery = Keine Wiederherstellungsdatei
azmail-crypt-changed-key = Geänderter Schlüssel
azmail-crypt-state-valid = Gültig
azmail-crypt-state-until = Gültig bis { $date }
azmail-crypt-state-expired = Abgelaufen am { $date }
azmail-crypt-state-revoked = Widerrufen
azmail-crypt-state-verified = Geprüft
azmail-crypt-state-first = Nicht geprüft
azmail-crypt-imported-own = Ihr Schlüssel wurde importiert
azmail-crypt-imported = Schlüssel importiert: { $who }
azmail-crypt-choose = Die Datei nennt mehrere Adressen. Für wen ist der Schlüssel?
azmail-crypt-add = Für diese Adresse hinzufügen
azmail-crypt-import-mine = Als meinen Schlüssel importieren
azmail-crypt-ask-mine = Ist das Ihr eigener Schlüssel? Die Datei enthält den privaten Schlüssel für { $who }. Wer die Datei sonst noch hat, kann Ihre E-Mails lesen.
azmail-crypt-left-out = Nicht übernommen, weil der verschlüsselte Text sie nicht nennt: { $who }
azmail-crypt-add-all = Alle hinzufügen
azmail-crypt-unverified-for = Schlüssel nicht geprüft: { $who }
azmail-crypt-found = Schlüssel für { $found } von { $asked } Empfängern gefunden
azmail-crypt-ask-revoke = Schlüssel endgültig widerrufen? Kontakte verwenden ihn nicht mehr, sobald sie den widerrufenen Schlüssel erhalten.
azmail-crypt-ask-delete = Schlüssel löschen? Damit verschlüsselte Nachrichten öffnet nur noch die Wiederherstellungsdatei.
azmail-crypt-ask-verify = Hat der Kontakt diesen Fingerabdruck bestätigt, am Telefon oder persönlich?
azmail-crypt-no-own-key = Dieses Konto hat keinen Schlüssel. Erstellen Sie einen unter Datei > Informationen > Verschlüsselung.
azmail-crypt-no-key-for = Kein Schlüssel für { $who }
azmail-crypt-changed-for = Schlüssel geändert: { $who }
azmail-crypt-find-keys = Schlüssel suchen
azmail-crypt-ask-no-own-key = Unverschlüsselt und unsigniert senden?
azmail-crypt-ask-no-own-key-detail = Dieses Konto hat keinen Schlüssel.
azmail-crypt-ask-no-key = Unverschlüsselt senden?
azmail-crypt-ask-no-key-detail = Mindestens ein Empfänger hat keinen Schlüssel.
azmail-crypt-ask-key-changed = Geänderten Schlüssel verwenden?
azmail-crypt-ask-key-changed-detail = Der Schlüssel eines Empfängers wurde geändert. Fragen Sie den Empfänger, wenn das unerwartet ist.
azmail-crypt-ask-in-clear = Unverschlüsselt senden?
azmail-crypt-ask-in-clear-detail = Die Nachricht antwortet auf eine verschlüsselte.
azmail-crypt-send-clear = Unverschlüsselt senden
azmail-crypt-take-and-send = Schlüssel verwenden und senden
azmail-crypt-draft-no-key = Der Entwurf wurde nicht gespeichert: Dieses Konto hat keinen Schlüssel, um ihn zu verschlüsseln.
azmail-crypt-not-sealed = Die Nachricht wurde nicht gesendet: { $why }

# Above a mail that is a fraud for certain: one sentence that says what is wrong and what is real.
azmail-fraud-looks-like = { $name } sieht nur aus wie { $real }.
azmail-fraud-not-of = { $name } gehört nicht zu { $company }.
azmail-fraud-claims = Diese E-Mail nennt als Absender { $company }, kommt aber von { $name }.
azmail-fraud-other-address = Diese E-Mail kommt nicht von { $shown }, sondern von { $name }.
azmail-fraud-stranger = { $address } ist nicht die Adresse, die Sie von { $person } kennen.
azmail-fraud-reply-looks-like = Ihre Antwort ginge an { $name }. Das sieht nur aus wie { $real }.
azmail-fraud-link-looks-like = Ein Link führt zu { $name }. Das sieht nur aus wie { $real }.
azmail-fraud-link-hides = Ein Link zeigt { $shown } an, führt aber zu { $name }.
azmail-fraud-program = Der Anhang { $file } ist ein Programm.
azmail-fraud-new-account = Diese Bankverbindung ist bei diesem Absender neu. Rufen Sie unter einer Nummer an, die Sie schon haben.
azmail-fraud-honest = Das ist kein Betrug
azmail-fraud-account-right = Das Konto stimmt
azmail-fraud-file-unreadable = AzMail kann seine Datei { $file } nicht lesen. Manche Betrugswarnungen fehlen.
azmail-fraud-file-newer = { $file } stammt von einem neueren AzMail. Bis Sie aktualisieren, fehlen manche Betrugswarnungen.
azmail-fraud-account-not-yet = Die Bankverbindung in dieser E-Mail ist noch nicht geprüft.
azmail-fraud-account-keyring = Die Bankverbindung in dieser E-Mail ist nicht geprüft, weil der Schlüsselbund geschlossen ist ({ $why }).
azmail-fraud-account-key-lost = Die Bankverbindung in dieser E-Mail ist nicht geprüft, weil der Schlüssel der bekannten Konten im Schlüsselbund fehlt.
azmail-fraud-account-failed = Die Bankverbindung in dieser E-Mail ist nicht geprüft: { $why }
azmail-fraud-account-encrypted = Die Bankverbindung im verschlüsselten Teil dieser E-Mail ist nicht geprüft.
azmail-fraud-account-one = Eine Bankverbindung in dieser E-Mail ist nicht geprüft.
azmail-fraud-account-no-sender = Die Bankverbindung in dieser E-Mail ist nicht geprüft, weil der Absender nicht eindeutig ist.
azmail-fraud-account-other-folder = In diesem Ordner werden Bankverbindungen nicht geprüft.
azmail-fraud-account-beside = Diese E-Mail nennt auch eine Bankverbindung, die bei diesem Absender neu ist.
azmail-fraud-new-list-failed = AzMail kann keine neue Liste beginnen: { $why }
azmail-fraud-text-not-read = AzMail kann diese E-Mail nicht vollständig lesen und hat sie nicht geprüft.
azmail-fraud-stopped = Die Prüfung wurde unerwartet beendet
azmail-fraud-new-list = Neue Liste beginnen
azmail-ask-link = { $target } öffnen?
azmail-ask-link-other = Der Link zeigt { $shown } an.
azmail-ask-link-suspicious = Diese E-Mail könnte Betrug sein.
azmail-ask-file = { $file } öffnen?
azmail-ask-file-save = { $file } speichern?
azmail-ask-file-page = Dieser Anhang ist eine Webseite, die nach einem Kennwort fragt.
azmail-ask-file-program = Dieser Anhang ist ein Programm.
azmail-ask-button-save = Speichern
azmail-ask-button-open = Öffnen
