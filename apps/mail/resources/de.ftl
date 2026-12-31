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
azmail-nothing-running = Es wird nichts gesendet oder empfangen.

## Das Hauptfenster: die Liste, der Lesebereich, die Statusleiste, die Aufgabenleiste

azmail-message-list = Nachrichtenliste
azmail-about-summary = E-Mail für IMAP, POP3, JMAP und Azlin-Laufwerke. Jede Nachricht liegt als Datei auf diesem Computer.
azmail-about-credits = Gebaut mit
azmail-category-mail = E-Mail
azmail-category-on-device-ai = KI auf diesem Gerät
azmail-newest-on-top = Neueste oben
azmail-option-plain-text = Als Nur-Text lesen
azmail-notice-outbox-first = Die E-Mails im Postausgang sind noch nicht im Laufwerk; sie werden zuerst gesendet.
azmail-notice-already-there = Die Nachrichten sind bereits in diesem Ordner.
azmail-notice-outbox-removed = { $count ->
    [one] 1 E-Mail wurde aus dem Postausgang entfernt; ihr Text bleibt in removed/outbox/ erhalten.
   *[other] { $count } E-Mails wurden aus dem Postausgang entfernt; ihre Texte bleiben in removed/outbox/ erhalten.
 }
azmail-notice-outbox-waiting = Nur Nachrichten mit dem Status „Nicht gesendet“ lassen sich aus dem Postausgang entfernen; andere werden noch gesendet.
azmail-notice-outbox-busy = Senden/Empfangen verwendet den Postausgang gerade. Versuchen Sie es gleich noch einmal.
azmail-notice-outbox-remove-failed = Eine E-Mail konnte nicht aus dem Postausgang entfernt werden: { $why }
azmail-notice-select-first = Wählen Sie zuerst eine Nachricht aus.
azmail-notice-draft-open = Dieser Entwurf ist bereits in einem Nachrichtenfenster geöffnet.
azmail-notice-recovered = { $count ->
    [one] Eine nicht gespeicherte Nachricht liegt in „Entwürfe“.
   *[other] { $count } nicht gespeicherte Nachrichten liegen in „Entwürfe“.
 }
azmail-error-download = Diese Nachricht konnte nicht heruntergeladen werden: { $why }
azmail-notice-marks-wait = Gelesen-Status und Kennzeichnungen werden beim nächsten Senden/Empfangen abgeglichen: { $why }
azmail-notice-keywords-not-set = Der Server hat die Markierung nicht angenommen: { $why }
azmail-category-primary = Allgemein
azmail-category-social = Soziale Netzwerke
azmail-category-promotions = Werbung
azmail-category-updates = Benachrichtigungen
azmail-category-forums = Foren
azmail-chip-unread = { $name } ({ $unread })
azmail-option-chips = Kategorien über dem Posteingang anzeigen (Beta)
azmail-notice-category-select = Wählen Sie zuerst Nachrichten aus.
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
azmail-notice-category-local = Kategorie nur auf diesem Computer gespeichert. Legen Sie sie nach dem Senden/Empfangen noch einmal fest, um sie auf dem Server zu speichern.
azmail-notice-category-full = Zu viele Änderungen warten. Versuchen Sie es gleich noch einmal.
azmail-notice-moved = { $count ->
    [one] 1 Nachricht nach „{ $folder }“ verschoben.
   *[other] { $count } Nachrichten nach „{ $folder }“ verschoben.
 }
azmail-notice-not-moved = Verschieben nach „{ $folder }“ fehlgeschlagen: { $why }
azmail-notice-deleted = { $count ->
    [one] 1 Nachricht endgültig gelöscht.
   *[other] { $count } Nachrichten endgültig gelöscht.
 }
azmail-notice-not-deleted = Löschen fehlgeschlagen: { $why }
azmail-progress = Senden/Empfangen: { $status } ({ $percent } %).
azmail-progress-last = Letztes Senden/Empfangen: { $text }
azmail-no-folder = Kein Ordner
azmail-folder-facts = { $folder }: { $items } Elemente, { $unread } ungelesen.
azmail-status-unread = Ungelesen: { $count }
azmail-status-syncing = { $status } ({ $percent } %)
azmail-status-keys-waiting = Nicht verbunden. Drücken Sie Senden/Empfangen.
azmail-no-account = Kein Konto
azmail-up-to-date-azlin = Alle Ordner sind aktuell · Verbunden mit Azlin-Laufwerk { $drive }
azmail-up-to-date-server = Alle Ordner sind aktuell · Verbunden mit { $server }
azmail-up-to-date = Alle Ordner sind aktuell.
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
azmail-select-item = Nachricht auswählen
azmail-field-from = Von
azmail-field-sent = Gesendet
azmail-field-to = An
azmail-field-cc = Cc
azmail-see-more-about = Mehr über: { $name }.
azmail-some-pictures = einige Bilder
azmail-pictures-held = Nicht geladen, damit der Absender nicht sieht, dass Sie diese Nachricht lesen: { $held }
azmail-download-pictures = Bilder herunterladen
azmail-more-lines = ({ $count } weitere Zeilen)
azmail-rest-not-shown = Die Nachricht ist zu lang. Der Rest wird nicht angezeigt.
azmail-html-not-shown = Der HTML-Teil konnte nicht angezeigt werden: { $why }
azmail-attachment-later = { $name } ist Teil der Nachricht. Einzelne Anhänge lassen sich noch nicht speichern.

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
azmail-keyring-password-saved = Passwort im Schlüsselbund gespeichert.
azmail-keyring-password-not-saved = Das Passwort konnte nicht im Schlüsselbund gespeichert werden ({ $outcome }). AzMail vergisst es beim Beenden.
azmail-keyring-enter-token = Geben Sie das Laufwerkstoken erneut ein. Im Schlüsselbund ist keines für dieses Konto ({ $outcome }).
azmail-keyring-enter-password = Geben Sie das Passwort erneut ein. Im Schlüsselbund ist keines für dieses Konto ({ $outcome }).
azmail-keyring-dkim-saved = DKIM-Schlüssel im Schlüsselbund gespeichert.
azmail-keyring-dkim-not-saved = Der DKIM-Schlüssel konnte nicht im Schlüsselbund gespeichert werden ({ $outcome }). AzMail vergisst ihn beim Beenden. Erstellen Sie dann einen anderen Schlüssel.
azmail-keyring-no-dkim = Im Schlüsselbund ist kein DKIM-Schlüssel für dieses Konto ({ $outcome }). Signierte E-Mails warten im Postausgang, bis Sie unter Kontoeinstellungen, Senden einen anderen Schlüssel erstellen.
azmail-reading-token = Laufwerkstoken wird aus dem Schlüsselbund gelesen…
azmail-reading-password = Passwort wird aus dem Schlüsselbund gelesen…
azmail-reading-dkim = DKIM-Schlüssel wird aus dem Schlüsselbund gelesen…
azmail-connecting-azlin = Verbinde mit dem Azlin-Laufwerk…
azmail-connecting = Verbinde mit { $server }…
azmail-token-not-saved = Das neue Token des Azlin-Laufwerks konnte nicht im Schlüsselbund gespeichert werden ({ $why }). AzMail vergisst es beim Beenden und fragt dann erneut nach einem Laufwerkstoken.
azmail-receiving-folder = Empfange { $folder } (Ordner { $index } von { $count })
azmail-receiving-messages = Empfange { $folder }: { $done } von { $total } Nachrichten
azmail-new-messages = { $count ->
    [one] 1 neue Nachricht.
   *[other] { $count } neue Nachrichten.
 }
azmail-sign-in-failed = Anmeldung fehlgeschlagen: { $why }
azmail-restore-kept = { $count ->
    [one] Das Azlin-Laufwerk wurde auf einen früheren Stand zurückgesetzt. 1 Nachricht fehlte dort und wird von diesem Computer wieder hingelegt.
   *[other] Das Azlin-Laufwerk wurde auf einen früheren Stand zurückgesetzt. { $count } Nachrichten fehlten dort und werden von diesem Computer wieder hingelegt.
}
azmail-restore-header-only = { $count ->
    [one] Das Azlin-Laufwerk wurde auf einen früheren Stand zurückgesetzt. 1 Nachricht fehlt dort und lässt sich nicht wiederherstellen, weil dieser Computer nur ihre Kopfzeilen hat.
   *[other] Das Azlin-Laufwerk wurde auf einen früheren Stand zurückgesetzt. { $count } Nachrichten fehlen dort und lassen sich nicht wiederherstellen, weil dieser Computer nur ihre Kopfzeilen hat.
}
azmail-removed-held = { $count ->
    [one] 1 Nachricht aus { $folder } wurde aus dem Laufwerk entfernt; sie bleibt { $days } Tage auf diesem Computer, in { $where }.
   *[other] { $count } Nachrichten aus { $folder } wurden aus dem Laufwerk entfernt; sie bleiben { $days } Tage auf diesem Computer, in { $where }.
 }
azmail-hold-refused = { $count ->
    [one] 1 Nachricht ist nicht mehr im Azlin-Laufwerk. Sie bleibt vorerst in ihrem Ordner, weil { $why }. Ist das behoben, behält dieser Computer sie noch { $days } Tage.
   *[other] { $count } Nachrichten sind nicht mehr im Azlin-Laufwerk. Sie bleiben vorerst in ihren Ordnern, weil { $why }. Ist das behoben, behält dieser Computer sie noch { $days } Tage.
}
azmail-removed-sweep-failed = Aus dem Laufwerk entfernte Nachrichten ließen sich nicht aufräumen ({ $why }); sie bleiben auf diesem Computer.
azmail-restore-unknown = { $count ->
    [one] 1 Nachricht fehlt im Azlin-Laufwerk. AzMail konnte nicht feststellen, ob das Laufwerk zurückgesetzt wurde ({ $why }). Die Nachricht bleibt bis zum nächsten Senden/Empfangen hier.
   *[other] { $count } Nachrichten fehlen im Azlin-Laufwerk. AzMail konnte nicht feststellen, ob das Laufwerk zurückgesetzt wurde ({ $why }). Die Nachrichten bleiben bis zum nächsten Senden/Empfangen hier.
}
azmail-drops-wait-other-key = Neue E-Mails warten im Laufwerk, weil sie mit einem anderen Laufwerksschlüssel verschlüsselt sind. AzMail empfängt sie, sobald dieser Computer den aktuellen Schlüssel hat.
azmail-drops-wait-key-change = Neue E-Mails warten im Laufwerk, bis Sie den Schlüsselwechsel in AzDrive abschließen. Es wurde nichts gelöscht.
azmail-drops-wait-damaged = Neue E-Mails können nicht empfangen werden, weil die Mailschlüssel-Datei des Laufwerks beschädigt ist. Die Datei lässt sich noch nicht ersetzen. Es wurde nichts gelöscht.
azmail-send-receive-error = Fehler beim Senden/Empfangen: { $why }
azmail-error-host-unreachable = Der Mailserver ist nicht erreichbar
azmail-send-receive-stopped = Senden/Empfangen angehalten. Bisher geladene Nachrichten bleiben erhalten.
azmail-outbox-empty-no-account = Der Postausgang ist leer. Um E-Mails zu empfangen, fügen Sie ein Konto hinzu: Datei > Informationen > Konto hinzufügen.
azmail-outbox-empty-local = Der lokale Postausgang ist leer.
azmail-sending-outbox = Sende den Postausgang…
azmail-outbox-counts = Postausgang: { $sent } gesendet, { $queued } wartend, { $failed } fehlgeschlagen.
azmail-error-azlin-sign-in-old = die Anmeldung beim Azlin-Laufwerk ist abgelaufen: Drücken Sie Senden/Empfangen (F9)
azmail-notice-send-receive-first = Drücken Sie zuerst Senden/Empfangen (F9), um sich beim Azlin-Laufwerk anzumelden.
azmail-error-azlin-only = Diese Nachricht liegt nur im Azlin-Laufwerk. Drücken Sie Senden/Empfangen (F9), um sich anzumelden und sie zu öffnen.
azmail-error-write-sending = Die Sendeeinstellungen konnten nicht geschrieben werden: { $why }
azmail-error-write-account = Die Kontodatei konnte nicht geschrieben werden: { $why }
azmail-error-read-marks = Die Lesemarkierungen konnten nicht gelesen werden ({ $why }). Sie bleiben unverändert.
azmail-error-save-marks = Die Lesemarkierungen konnten nicht gespeichert werden: { $why }
azmail-error-write = { $key } konnte nicht geschrieben werden: { $why }
azmail-bridge-no-password = Im Schlüsselbund ist kein Passwort der Brücke ({ $outcome }). Erstellen Sie in AzDrive eines: Datei > Optionen > Laufwerke.

## Account Settings: Other programs (the Azlin Bridge)

azmail-bridge-copy = Kopieren
azmail-bridge-not-set-up = Die Azlin-Brücke öffnet Ihr Azlin-Laufwerk für andere Mail-, Datei- und Kalenderprogramme auf diesem Computer. Richten Sie sie in AzDrive ein: Datei > Optionen > Laufwerke.
azmail-bridge-running = Geben Sie diese Einstellungen und das Passwort der Brücke im anderen Programm ein:
azmail-bridge-not-running = Die Azlin-Brücke ist eingerichtet, läuft aber nicht. Starten Sie sie in AzDrive: Datei > Optionen > Laufwerke.
azmail-bridge-mail = E-Mail (Apple Mail, Thunderbird, Outlook)
azmail-bridge-files = Dateien (Finder, Explorer, die Dateimanager)
azmail-bridge-calendars = Kalender und Kontakte
azmail-bridge-copy-all = Alle Einstellungen kopieren
azmail-bridge-every-setting = alle Einstellungen
azmail-bridge-copy-password = Passwort kopieren
azmail-bridge-copied = Kopiert: { $what }.
azmail-bridge-no-file-password = Die Brücke hat kein Passwort. Erstellen Sie in AzDrive eines: Datei > Optionen > Laufwerke.
azmail-bridge-asking-keyring = Passwort der Brücke wird aus dem Schlüsselbund gelesen…
azmail-bridge-password-copied = Passwort der Brücke kopiert. Nach einer Minute wird es aus der Zwischenablage gelöscht.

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
azmail-acct-jmap-server = JMAP-Server und Port:
azmail-acct-pop3-delete = Nachrichten nach dem Herunterladen vom Server löschen
azmail-acct-pop3-delete-note = Wenn aus, bleiben die Nachrichten auf dem Server und AzMail lädt jede einmal herunter.
azmail-acct-jmap-url = Sitzungs-URL (nur wenn sie nicht https://<Server>/.well-known/jmap ist):
azmail-acct-jmap-url-example = https://mail.example.org/jmap/session
azmail-acct-azlin-note = E-Mails liegen in Ihrem Azlin-Laufwerk, mit einer Kopie auf diesem Computer.
azmail-acct-azlin-sending-note = Das Azlin-Laufwerk speichert E-Mails. Dieser Computer sendet sie.
# Modus B: Das Laufwerk nennt den Mailserver, die E-Mails werden aus dem Laufwerk gelesen und über den Server gesendet.
azmail-acct-server-note = Postausgangsserver: { $host }
azmail-acct-server-password = Postfach-Passwort
azmail-acct-server-password-note = Das Passwort dieses Postfachs auf dem Mailserver. AzMail bewahrt es im Schlüsselbund auf.
azmail-server-mode-on = Dieses Konto sendet jetzt über { $host }.
azmail-server-mode-password = Dieses Konto sendet jetzt über { $host }. Geben Sie das Postfach-Passwort unter Kontoeinstellungen, Senden ein.
azmail-server-login-differs = Der Mailserver verwendet für dieses Postfach den Login „{ $login }“. AzMail kann sich nur mit der Adresse anmelden. Dieses Konto sendet deshalb weiter von diesem Computer.
azmail-server-elsewhere = Das Laufwerk Ihres Teams nennt den Mailserver { $server }. Er gehört nicht zu Ihrer Domain. Dieses Konto sendet weiter wie bisher.
azmail-server-not-saved = Der Mailserver des Teams konnte nicht in das Konto übernommen werden: { $why }
azmail-server-file-problem = Die Einstellungen des Mailservers im Laufwerk sind nicht verwendbar: { $why }. Das Konto sendet wie bisher.
azmail-reading-server-password = Postfach-Passwort wird aus dem Schlüsselbund gelesen…
azmail-keyring-no-server-password = Im Schlüsselbund ist kein Postfach-Passwort für dieses Konto ({ $outcome }). E-Mails warten im Postausgang, bis Sie es unter Kontoeinstellungen, Senden eingeben.
azmail-acct-saved = Kontoeinstellungen gespeichert
azmail-acct-added = { $address } wurde hinzugefügt
azmail-acct-exists = { $address } ist in AzMail bereits vorhanden. Ändern Sie das Konto in den Kontoeinstellungen.
azmail-acct-enter-address = Geben Sie Ihre E-Mail-Adresse ein.
azmail-acct-enter-token = Geben Sie das Laufwerkstoken ein oder erstellen Sie ein Laufwerk.
azmail-acct-paste-token = Fügen Sie Ihr OAuth-Zugriffstoken ein.
azmail-acct-enter-password = Geben Sie Ihr Passwort oder App-Passwort ein.
azmail-space-way = Postfach
azmail-space-way-token = Laufwerkstoken
azmail-space-way-account = Azlin-Konto
azmail-space-connect = Dieses Gerät verbinden
azmail-space-connect-again = Erneut verbinden
azmail-space-connecting = Verbindung wird hergestellt…
azmail-space-connected = Dieses Gerät gehört zum Konto.
azmail-space-counts-from = Dieses Gerät wurde hinzugefügt. Es zählt ab { $when }.
azmail-space-counts-later = Dieses Gerät wurde hinzugefügt und muss noch warten, bis es zählt.
azmail-space-how = Öffnen Sie auf einem Computer mit Ihrem Konto AzDrive und das Menü des Laufwerks, dann „Computer des Kontos…“ und „Computer hinzufügen“. Geben Sie dort diesen Code ein. Beide Bildschirme müssen dieselben sechs Wörter zeigen.
azmail-space-copy-code = Code kopieren
azmail-space-new-code = Neuer Code
azmail-space-line = Zeile vom anderen Computer
azmail-space-continue = Weiter
azmail-space-no-line = Das ist nicht die Zeile vom anderen Computer. Kopieren Sie sie noch einmal.
azmail-space-not-let-in = Der andere Computer hat diesen noch nicht hinzugefügt.
azmail-space-not-connected = Dieses Gerät ist nicht in das Konto gekommen: { $why }
azmail-space-closed = Der Speicher meldet, dass dieses Konto geschlossen ist. Wenn Sie es von diesem Gerät entfernen und es wieder geöffnet wird, muss ein anderer Computer dieses Gerät neu hinzufügen.
azmail-space-remove = Von diesem Gerät entfernen
azmail-space-connect-first = Verbinden Sie zuerst dieses Gerät.
azmail-space-offline = Der Speicher antwortet nicht.
azmail-space-in-use = Ein anderes AzMail hat dieses Konto geöffnet. Schließen Sie es zuerst.
azmail-space-signed-out = Dieses Gerät ist vom Konto abgemeldet. Verbinden Sie es erneut.
azmail-space-no-files = Dieses Gerät weiß noch nicht, wo die Dateien des Kontos liegen. Öffnen Sie das Konto auf einem anderen Ihrer Computer, oder versuchen Sie es später noch einmal.
azmail-space-is-closed = Der Speicher sagt, dass dieses Konto geschlossen ist.
azmail-space-update = AzMail ist für dieses Konto zu alt. Aktualisieren Sie es.
azmail-space-company = Melden Sie sich zuerst bei Ihrem Unternehmen an.
azmail-space-alarm = Der Speicher sagt etwas, das nicht stimmen kann: { $why }. Fragen Sie den Betreiber des Speichers.
azmail-space-not-open = Das Konto konnte nicht geöffnet werden: { $why }.
azmail-space-summary = Ihr Azlin-Konto
azmail-space-still-sends = { $count ->
    [one] 1 Datei dieses Geräts ist noch auf dem Weg zum Server. Senden und empfangen Sie zuerst.
   *[other] { $count } Dateien dieses Geräts sind noch auf dem Weg zum Server. Senden und empfangen Sie zuerst.
}
azmail-keys-hers = Dieser Computer hat Ihren Schlüssel nicht, und kein anderer Ihrer Computer kann ihn weitergeben. Er steht auf Ihrem Papier.
azmail-keys-failed = Die Schlüssel dieses Kontos konnten nicht erneuert werden: { $why }. Wer entfernt wurde, kann bis dahin noch den Schlüssel für neue E-Mails haben. AzMail versucht es erneut.
azmail-keys-no-time = Der Speicher kennt die Uhrzeit gerade nicht. Die Schlüssel dieses Kontos werden später erneuert.
azmail-keys-manager = Wer aus diesem Laufwerk entfernt wurde, hat noch den Schlüssel für neue E-Mails. Der nächste Schlüssel kommt, sobald ein Computer von jemandem läuft, der das Laufwerk verwaltet.
azmail-space-false-key = { $count ->
    [one] 1 neue E-Mail ist mit einem Schlüssel verschlossen, der nicht aus Ihrem Konto stammt. Vielleicht liest jemand Ihre neuen E-Mails mit. Prüfen Sie den Mailserver.
   *[other] { $count } neue E-Mails sind mit einem Schlüssel verschlossen, der nicht aus Ihrem Konto stammt. Vielleicht liest jemand Ihre neuen E-Mails mit. Prüfen Sie den Mailserver.
}
azmail-space-waits-manager = { $count ->
    [one] 1 neue Datei kommt nicht von Ihrem Mailserver. Wer das Laufwerk verwaltet, entscheidet darüber.
   *[other] { $count } neue Dateien kommen nicht von Ihrem Mailserver. Wer das Laufwerk verwaltet, entscheidet darüber.
}
azmail-space-waits-key = { $count ->
    [one] 1 neue E-Mail wartet, weil dieses Gerät keinen Schlüssel dafür hat.
   *[other] { $count } neue E-Mails warten, weil dieses Gerät keinen Schlüssel dafür hat.
}
azmail-space-waits-update = { $count ->
    [one] 1 neue E-Mail braucht ein neueres AzMail. Bitte aktualisieren Sie es.
   *[other] { $count } neue E-Mails brauchen ein neueres AzMail. Bitte aktualisieren Sie es.
}
azmail-space-waits-damaged = { $count ->
    [one] 1 neue E-Mail ist beschädigt und bleibt auf dem Server.
   *[other] { $count } neue E-Mails sind beschädigt und bleiben auf dem Server.
}
azmail-space-waits-pieces = { $count ->
    [one] Von 1 neuen E-Mail fehlt ein Teil. AzMail zeigt sie, sobald der Rest da ist.
   *[other] Von { $count } neuen E-Mails fehlen Teile. AzMail zeigt sie, sobald der Rest da ist.
}
azmail-form-bad-email = Geben Sie Ihre E-Mail-Adresse ein (name@example.org).
azmail-form-no-imap-host = Geben Sie den IMAP-Server ein.
azmail-form-no-incoming-host = Geben Sie den { $protocol }-Server ein.
azmail-form-bad-port = Der Port für { $field } muss eine Zahl von 1 bis 65535 sein, nicht „{ $value }“.
azmail-form-plain-not-local = Eine unverschlüsselte Verbindung ist nur zu einem Testserver auf diesem Computer erlaubt, nicht zu { $host }. Jeder im Netzwerk könnte Ihr Passwort mitlesen.
azmail-form-other-hosts = Beantworten Sie zuerst die Frage zu { $hosts }.
azmail-form-no-token-server = Geben Sie den Azlin-Server ein (https://...).
azmail-form-no-drive = Geben Sie die Laufwerks-ID ein (d_...) oder erstellen Sie ein Laufwerk.
azmail-acct-saving = Konto wird gespeichert und verbunden…
azmail-acct-add-title = Konto hinzufügen
azmail-acct-back = < Zurück
azmail-acct-next = Weiter >
azmail-acct-save = Speichern
azmail-acct-oauth-token = OAuth-Zugriffstoken (XOAUTH2):
azmail-acct-password = Passwort:
azmail-acct-keep-saved = Leer lassen, um das gespeicherte zu behalten
azmail-acct-type = Kontotyp:
azmail-acct-imap-note = Bewahrt eine Kopie jedes Ordners auf diesem Computer auf.
azmail-acct-your-name = Name:
azmail-acct-name-example = Beispiel: Ada Lovelace
azmail-acct-address = E-Mail-Adresse:
azmail-acct-address-example = Beispiel: ada@example.org
azmail-acct-app-password-note = Gmail und iCloud brauchen ein App-Passwort.
azmail-acct-oauth-grant-note = Dieses Token läuft nach etwa einer Stunde ab. Damit AzMail es erneuern kann, fügen Sie das JSON aus dem Werkzeug Ihres Anbieters ein, mit „access_token“, „refresh_token“, „expires_at“, „token_url“ und „client_id“.
azmail-acct-use-oauth = Mit OAuth-Zugriffstoken (XOAUTH2) anmelden
azmail-acct-token-server-example = https://...
azmail-acct-keep-token = Leer lassen, um das gespeicherte zu behalten
azmail-acct-token-server = Azlin-Server:
azmail-acct-drive-id = Laufwerks-ID:
azmail-acct-drive-token = Laufwerkstoken:
azmail-acct-drive-token-note = Verwenden Sie ein Laufwerkstoken von Ihrem Azlin-Anbieter, das keine andere App verwendet. Jede Anmeldung ersetzt es. Ein Gerät, das ein altes verwendet, meldet der Server ab.
azmail-acct-create-drive = Laufwerk erstellen
azmail-acct-code-saved = Code notiert
azmail-acct-asking-drive = Laufwerk wird erstellt…
azmail-acct-new-drive-test-only = Geht nur mit einem Testserver. Ein echtes Laufwerk bekommen Sie von Ihrem Azlin-Anbieter.
azmail-acct-local-folder = Lokaler E-Mail-Ordner:
azmail-acct-imap-server = Posteingangsserver (IMAP) und Port:
# Only DNS names these servers, and they lie outside of the domain of the address.
azmail-acct-other-hosts = Laut dem Namensserver dieses Netzwerks liegen die E-Mails von { $domain } bei { $hosts }. Passwort dorthin senden?
azmail-acct-other-hosts-send = Dorthin senden
azmail-acct-other-hosts-keep = Nicht senden
azmail-acct-server-not-found = Der Server wurde nicht gefunden. Geben Sie ihn ein.
azmail-acct-user-name = Benutzername:
azmail-acct-unencrypted = Unverschlüsselte Verbindung (nur für einen Testserver auf diesem Computer)
azmail-acct-send-mail = E-Mails senden:
azmail-acct-smtp-server = Postausgangsserver (SMTP) und Port:
azmail-acct-tls-implicit = TLS
azmail-acct-tls-starttls = STARTTLS
azmail-acct-submission-note = Postausgangsserver: { $host }, Port { $port }, { $protection }
azmail-acct-direct-note = AzMail stellt direkt an die Mailserver der Empfänger zu. Manche Anbieter lehnen E-Mails von Heimanschlüssen ab. Sie warten dann im Postausgang.
azmail-acct-starttls = STARTTLS verwenden, wenn der Server es anbietet
azmail-acct-dkim = E-Mails mit DKIM signieren (braucht eine eigene Domain)
azmail-acct-domain-selector = Domain und Selektor:
azmail-acct-create-key = Schlüssel erstellen
azmail-acct-create-new-key = Neuer Schlüssel
azmail-acct-check-dns = DNS prüfen
azmail-acct-working = In Arbeit…
azmail-acct-dkim-what = AzMail erstellt den Schlüssel auf diesem Computer und bewahrt den privaten Schlüssel im Schlüsselbund auf. Den öffentlichen Schlüssel tragen Sie im DNS Ihrer Domain ein.
azmail-acct-publish-txt = Fügen Sie im DNS Ihrer Domain diesen TXT-Eintrag hinzu:
azmail-acct-zone-line = Für eine Zonendatei:
azmail-acct-new-key-note = Speichern Sie, um den neuen Schlüssel zu behalten. Empfänger können die Signatur erst prüfen, wenn Sie seinen DNS-Eintrag hinzugefügt haben.
azmail-dkim-note-dmarc = Fügen Sie auch diesen DMARC-Eintrag hinzu: TXT { $name } mit dem Wert { $value }
azmail-dkim-note-spf = SPF: Die Adresse eines Heimanschlusses ändert sich. Der SPF-Eintrag muss deshalb auf ~all enden, nicht auf -all.
azmail-dkim-note-ptr = Reverse DNS: Manche Empfänger lehnen E-Mails von Heimanschlüssen ab. Senden Sie dann über einen SMTP-Server.
azmail-dkim-note-port = Port 25: Viele Internetanbieter sperren ihn. AzMail prüft das, wenn es keinen Mailserver erreicht.
azmail-dkim-published = DKIM-Eintrag: gefunden, mit diesem Schlüssel.
azmail-dkim-revoked = DKIM-Eintrag: widerrufen (p= ist leer). Fügen Sie den Eintrag oben hinzu.
azmail-dkim-other-key = DKIM-Eintrag: Ein anderer Schlüssel wurde gefunden (p={ $key }). Ersetzen Sie ihn durch den Eintrag oben.
azmail-dkim-missing = DKIM-Eintrag: noch nicht gefunden. Das kann bis zu einer Stunde dauern.
azmail-dkim-unknown = DKIM-Eintrag: Die DNS-Abfrage ist fehlgeschlagen ({ $why }).
azmail-dkim-dmarc = DMARC: { $record }
azmail-dkim-no-dmarc = DMARC: noch kein Eintrag. Fügen Sie den Eintrag unten hinzu.
azmail-dkim-spf-hard = SPF ({ $record }) endet auf -all. Manche Anbieter lehnen dann E-Mails von diesem Computer ab. Ändern Sie es in ~all.
azmail-dkim-spf = SPF: { $record }
azmail-dkim-no-spf = SPF: kein Eintrag. Wenn dieser Computer direkt sendet, fügen Sie einen TXT-Eintrag mit v=spf1 ~all hinzu.
azmail-dkim-asked = DNS-Server: { $servers }
azmail-acct-azlin-drive-at = das Azlin-Laufwerk { $drive } bei { $server }
azmail-acct-summary-account = Konto: { $address }
azmail-acct-summary-incoming = Eingehend: { $server }
azmail-acct-summary-sending = Senden: { $how }
azmail-acct-new-drive-encrypted = Das neue Laufwerk { $drive } ist bereit und verschlüsselt. Schreiben Sie den Wiederherstellungscode auf und bewahren Sie ihn getrennt von diesem Computer auf. Er wird nur einmal angezeigt, und Azlin kann ihn nicht zurücksetzen. WIEDERHERSTELLUNGSCODE: { $code }
azmail-acct-new-drive = Das neue Laufwerk { $drive } ist bereit. Es wird hinzugefügt, wenn Sie die Einrichtung abschließen.
azmail-pending-code = Der Wiederherstellungscode des neuen Laufwerks { $drive } wurde nie angezeigt, weil AzMail beendet wurde. Das Laufwerk ist leer. Erstellen Sie für dieses Konto ein anderes Laufwerk.
azmail-pending-code-shown = Der Wiederherstellungscode des Azlin-Laufwerks { $drive } wurde angezeigt, aber nicht als gespeichert bestätigt. Wenn Sie ihn nicht notiert haben, erstellen Sie in AzDrive einen anderen.
azmail-pending-code-unreadable = Die Notiz zum Wiederherstellungscode eines Laufwerks ist nicht lesbar ({ $why }). Das Laufwerk ist vielleicht mit einem Code verschlüsselt, den niemand gesehen hat. Erstellen Sie für dieses Konto ein anderes Laufwerk.
azmail-acct-no-drive = Das Laufwerk konnte nicht erstellt werden: { $why }
azmail-route-direct = Direkt
azmail-route-smtp = Über einen SMTP-Server
azmail-route-provider-sign-in = Über den Server meines Anbieters (anmelden)
azmail-route-direct-delivery = Direkte Zustellung
azmail-route-provider-signed-in = Über den Server meines Anbieters, angemeldet
azmail-route-tls-required = { ", " }STARTTLS erforderlich
azmail-route-dkim-signed = { $route }, DKIM-signiert ({ $domain })
azmail-dkim-bad-selector = Der Selektor „{ $selector }“ ist nicht erlaubt. Verwenden Sie höchstens 63 Buchstaben, Ziffern und Bindestriche.
azmail-dkim-create-key-first = Erstellen Sie zuerst einen Schlüssel.
azmail-smtp-enter-server = Geben Sie den SMTP-Server ein, zum Beispiel smtp.example.org.
azmail-smtp-bad-port = Der Port muss eine Zahl von 1 bis 65535 sein.

## File: Info, Help, Print

azmail-file-info = Informationen
azmail-file-print = Drucken
azmail-file-help = Hilfe
azmail-file-options = Optionen
azmail-file-exit = Beenden
azmail-info-no-account = Fügen Sie ein E-Mail-Konto hinzu, um E-Mails zu senden und zu empfangen.
azmail-info-azlin = Azlin-Laufwerk { $drive } ({ $server }) – { $folders } Ordner, { $unread } ungelesen
azmail-info-run-server = der Azlin-Server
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
azmail-print-attachments = Anhänge:
azmail-print-no-pdf = PDF-Export ist in dieser Version nicht verfügbar.
azmail-print-select-first = Wählen Sie eine Nachricht zum Drucken aus.
azmail-printed-to = Gedruckt nach { $path }
azmail-print-not-drawn = Die Vorschau konnte nicht erstellt werden.
azmail-print-into = Nach { $folder }
azmail-print-printer = Drucker
azmail-print-pdf-file = PDF-Datei
azmail-print-settings = Einstellungen
azmail-print-memo = Memoformat
azmail-print-preview = Vorschau
azmail-print-nothing-open = Wählen Sie eine Nachricht zum Drucken aus.
azmail-print-pages = { $pages ->
    [one] 1 Seite
   *[other] Seite 1 von { $pages }
 }
azmail-print-drawing = Vorschau wird erstellt…
azmail-print-not-read = Das PDF ist nicht lesbar: { $why }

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
azmail-compose-no-recipient = Fügen Sie mindestens einen Empfänger hinzu.
azmail-compose-bad-address = „{ $address }“ ist keine gültige E-Mail-Adresse.
azmail-compose-no-sender = Geben Sie vor dem Senden Ihre E-Mail-Adresse bei „Von“ ein.
azmail-compose-from-placeholder = Name <adresse@example.org>
azmail-compose-closed = Diese Nachricht wurde geschlossen.
azmail-compose-tab-message = Nachricht
azmail-compose-group-include = Einfügen
azmail-compose-attach = Datei anhängen
azmail-compose-link = Link
azmail-compose-group-save = Speichern
azmail-compose-save-draft = Entwurf speichern
azmail-compose-discard = Verwerfen
azmail-compose-local-queued = Im Postausgang. { $reason } AzMail versucht es bei jedem Senden/Empfangen (F9) erneut. Um über Ihren Anbieter zu senden, fügen Sie ein Konto hinzu: Datei > Informationen > Konto hinzufügen.
azmail-compose-local-note = Kein Konto. Dieser Computer sendet direkt an die Mailserver der Empfänger.
azmail-compose-azlin-queued = Im Postausgang. { $reason } AzMail versucht es bei jedem Senden/Empfangen (F9) erneut.
azmail-compose-sending = Wird gesendet…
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
azmail-compose-attached = Angehängt:
azmail-compose-remove = Entfernen
azmail-compose-body = Nachrichtentext
azmail-compose-draft = Entwurf
azmail-compose-new = Neue Nachricht
azmail-compose-saving = Entwurf wird gespeichert…
azmail-compose-saved = Entwurf um { $time } gespeichert.
azmail-compose-status-queued = Im Postausgang, wird beim nächsten Senden/Empfangen gesendet: { $reason }
azmail-compose-not-sent = Nicht gesendet: { $reason }
azmail-compose-attachments = { $count ->
    [one] 1 Anhang
   *[other] { $count } Anhänge
}
azmail-compose-link-first = Geben Sie zuerst eine Adresse ein.
azmail-compose-not-an-address = { $entry } ist keine gültige E-Mail-Adresse.
azmail-outbox-next-try = Nächster Versuch { $when } ({ $attempts ->
        [one] 1 Versuch
       *[other] { $attempts } Versuche
    })
azmail-outbox-failed = Nicht gesendet ({ $attempts ->
        [one] 1 Versuch
       *[other] { $attempts } Versuche
    })
azmail-outbox-next-sync = Wird beim nächsten Senden/Empfangen gesendet
azmail-compose-account-gone = Dieses Konto gibt es nicht mehr.
azmail-compose-refused = Nicht zugestellt an { $who }.
azmail-compose-refused-waiting = AzMail versucht weiter, an { $who } zuzustellen.
azmail-compose-refused-others = Alle anderen Empfänger haben die Nachricht erhalten.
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
azmail-ban-sends-nothing = Dieses Konto kann nicht senden. Ihre Nachrichten bleiben im Postausgang.

## Options, a mail's web content, the shortcuts

azmail-options-title = AzMail-Optionen
azmail-remote-pictures = { $count ->
    [one] 1 Bild
   *[other] { $count } Bilder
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
azmail-shortcut-leave-file = Menü „Datei“ schließen
azmail-shortcut-save-draft = Entwurf speichern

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
    [one] 1 E-Mail konnte nicht vom Server geladen werden. Das nächste Senden/Empfangen versucht es erneut.
   *[other] { $count } E-Mails konnten nicht vom Server geladen werden. Das nächste Senden/Empfangen versucht es erneut.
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
azmail-command-canceled = Der Befehl wurde unerwartet abgebrochen. Drücken Sie Senden/Empfangen, um den Stand des Servers zu sehen.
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
azmail-share-refused = Das System hat das Teilen nicht erlaubt: { $reason }
azmail-share-too-big = Diese Datei ist zu groß zum Teilen ({ $size }).
azmail-share-nothing = Zuerst ein Element zum Teilen auswählen.
azmail-open-not-mail = Dieser Link ist keine E-Mail-Adresse. AzMail öffnet mailto:-Links.
azmail-open-file = AzMail kann die Datei { $name } noch nicht öffnen.
azmail-open-text = AzMail öffnet nur mailto:-Links.
azmail-mailto-cut = Der Link enthielt zu viel Text. Der Rest wurde weggelassen.
azmail-more-attachments = ({ $count } weitere Anhänge)
azmail-sidebar-up-to-date = Aktuell
azmail-sidebar-failed = Fehlgeschlagen
azmail-sidebar-partly = Unvollständig

azmail-notice-sync-running = Senden/Empfangen läuft gerade. Versuchen Sie es danach noch einmal.
azmail-notice-no-such-folder = Der Server hat diesen Ordner nicht.
azmail-notice-imap-send-receive-first = Drücken Sie zuerst Senden/Empfangen (F9), um sich am Mailserver anzumelden.
azmail-imap-removed-held = { $count ->
    [one] 1 Nachricht aus { $folder } ist auf dem Server nicht mehr da; sie bleibt { $days } Tage auf diesem Computer, in { $where }.
   *[other] { $count } Nachrichten aus { $folder } sind auf dem Server nicht mehr da; sie bleiben { $days } Tage auf diesem Computer, in { $where }.
 }
azmail-imap-hold-refused = { $count ->
    [one] 1 Nachricht ist nicht mehr auf dem Server. Sie bleibt vorerst in ihrem Ordner, weil { $why }.
   *[other] { $count } Nachrichten sind nicht mehr auf dem Server. Sie bleiben vorerst in ihren Ordnern, weil { $why }.
}
azmail-imap-problem = Der Server hat eine Änderung in { $folder } nicht angenommen: { $why }
azmail-imap-sweep-failed = Alte entfernte E-Mails ließen sich auf diesem Computer nicht aufräumen: { $why }
azmail-cmd-save-attachment = Speichern unter...
azmail-option-recent-only = Zuerst nur neuere E-Mails laden (ein Jahr, 5000 Nachrichten je Ordner)
azmail-option-notify = Benachrichtigungen bei neuen E-Mails
azmail-option-notify-content = Absender und Betreff anzeigen
azmail-notify-count = { $count ->
    [one] 1 neue Nachricht
   *[other] { $count } neue Nachrichten
}
azmail-cmd-load-older = Ältere E-Mails laden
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
azmail-notice-not-loaded-older = Ältere E-Mails konnten nicht geladen werden: { $why }
azmail-ask-delete-folder = Ordner „{ $folder }“ löschen?
azmail-ask-delete-folder-detail = Der Ordner und seine Nachrichten werden auch auf dem Server gelöscht.
azmail-ask-delete-all = { $count ->
    [one] Die eine Nachricht in „{ $folder }“ löschen?
   *[other] Alle { $count } Nachrichten in „{ $folder }“ löschen?
 }
azmail-ask-delete-all-to-trash = Die Nachrichten werden nach „Gelöschte Elemente“ verschoben.
azmail-ask-delete-all-for-good = Die Nachrichten werden endgültig gelöscht.
azmail-ask-delete-chosen = { $count ->
    [one] Diese Nachricht endgültig löschen?
   *[other] Diese { $count } Nachrichten endgültig löschen?
 }
azmail-ask-delete-chosen-detail = Dies kann nicht rückgängig gemacht werden.
azmail-ask-button-delete = Löschen
azmail-ask-folder-name = Name (Arbeit/2027 legt 2027 in Arbeit an):
azmail-ask-new-folder = Neuer Ordner
azmail-ask-rename-folder = Ordner umbenennen
azmail-cmd-copy-to = Kopieren nach
azmail-notice-select-folder-first = Öffnen Sie zuerst einen Ordner.
azmail-notice-folder-has-a-task = Integrierte Ordner können nicht umbenannt oder gelöscht werden.
azmail-notice-folder-is-empty = Der Ordner ist leer.
azmail-notice-folder-made = Ordner erstellt
azmail-notice-folder-not-made = Der Ordner konnte nicht erstellt werden: { $why }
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
azmail-option-isp-database = Unbekannte Mailserver in Mozillas Datenbank nachschlagen (sendet den Domainnamen)

## Senden über einen Relay-Dienst (Beta)
azmail-route-relay = Über einen Relay-Dienst (Beta)
azmail-route-relay-described = Über { $service } (Relay-Dienst)
azmail-relay-service = Dienst:
azmail-relay-region = Region (zum Beispiel eu-west-1):
azmail-relay-region-example = eu-west-1
azmail-relay-login = SMTP-Login:
azmail-relay-key = Schlüssel oder Token:
azmail-relay-note = Server: { $host }, Port { $port }. Bestätigen Sie zuerst Ihre Domain bei { $service }. Hilfe: { $docs }
azmail-relay-secret-cloudflare = Ein Cloudflare-API-Token mit der Berechtigung Email Sending: Edit
azmail-relay-secret-resend = Ein API-Schlüssel von Resend
azmail-relay-secret-ses = Das SMTP-Passwort, das für den SMTP-Benutzer erzeugt wurde (nicht der IAM-Geheimschlüssel selbst)
azmail-relay-secret-brevo = Ein SMTP-Schlüssel von Brevo (kein API-Schlüssel)
azmail-relay-secret-postmark = Das Server-Token (es ist Benutzername und Passwort)
azmail-relay-secret-mailgun = Das SMTP-Passwort der Absender-Domain
azmail-relay-secret-sendgrid = Ein SendGrid-API-Schlüssel mit der Berechtigung Mail Send
azmail-relay-secret-mandrill = Ein aktiver API-Schlüssel von Mailchimp Transactional
azmail-relay-choose-service = Wählen Sie einen Relay-Dienst.
azmail-relay-enter-key = Geben Sie den Schlüssel oder das Token des Relay-Dienstes ein.
azmail-relay-enter-region = Geben Sie eine Region ein, zum Beispiel eu-west-1.
azmail-relay-bad-region = { $region } ist kein gültiger Regionsname (nur Buchstaben, Ziffern und Bindestriche).
azmail-relay-enter-login = Geben Sie den SMTP-Login ein.
azmail-keyring-relay-saved = Schlüssel des Relay-Dienstes im Schlüsselbund gespeichert.
azmail-keyring-relay-not-saved = Der Schlüssel des Relay-Dienstes konnte nicht im Schlüsselbund gespeichert werden ({ $outcome }). AzMail vergisst ihn beim Beenden. Geben Sie ihn dann erneut ein.
azmail-keyring-no-relay = Im Schlüsselbund ist kein Schlüssel des Relay-Dienstes für dieses Konto ({ $outcome }). E-Mails warten im Postausgang, bis Sie ihn unter Kontoeinstellungen, Senden eingeben.
azmail-reading-relay = Schlüssel des Relay-Dienstes wird aus dem Schlüsselbund gelesen…

## Postfach von einem alten Konto umziehen (Beta)
azmail-info-move-mail = E-Mails umziehen (Beta)
azmail-option-migration-method = E-Mails umziehen mit (Beta)
azmail-migrate-title = E-Mails umziehen (Beta)
azmail-migrate-intro = Kopiert E-Mails in ein anderes Konto. Das alte Konto behält seine E-Mails.
azmail-migrate-need-two = Fügen Sie zuerst das alte und das neue Konto hinzu (Datei > Informationen > Konto hinzufügen). Das neue Konto muss ein IMAP- oder JMAP-Konto sein.
azmail-migrate-from = Von:
azmail-migrate-to = Nach:
azmail-migrate-method = Verfahren: { $method } (Datei > Optionen > E-Mail)
azmail-migrate-choice-pull = Abholen (Beta)
azmail-migrate-choice-imap-copy = IMAP-Kopie (Beta)
azmail-migrate-choice-gmail-forwarding = Weiterleitungsregel bei Gmail (Beta)
azmail-migrate-choice-graph-forwarding = Weiterleitungsregel bei Outlook und Microsoft 365 (Beta)
azmail-migrate-choice-manual-forwarding = Weiterleitung von Hand eingerichtet (Beta)
azmail-migrate-pull-what = AzMail lädt Nachrichten aus dem alten Konto und legt sie im neuen ab, mit Gelesen-Status und Datum. Ein gestoppter Lauf geht dort weiter, wo er endete.
azmail-migrate-unfinished = Dieses Verfahren gibt es noch nicht. Wählen Sie „Abholen“ unter Datei > Optionen > E-Mail.
azmail-app-id-is = App-ID für { $provider }: { $id }
azmail-app-id-missing = Noch keine App-ID für { $provider }.
azmail-app-id-problem = Die App-ID des Teams ist nicht verwendbar: { $why }
azmail-app-id-share = Für das ganze Team verwenden
azmail-app-id-share-of = Für das Team von { $account } verwenden
azmail-app-id-replace = App-ID des Teams ersetzen
azmail-app-id-other = Das Team hat eine andere App-ID für { $provider }: { $id }
azmail-app-id-waits = Das Team erhält sie beim nächsten Senden/Empfangen.
azmail-app-id-shared = Das Team hat die App-ID für { $provider }.
azmail-app-id-not-shared = Die App-ID konnte nicht geteilt werden: { $why }
azmail-app-id-own = Eigene App-ID
azmail-migrate-start = Umzug starten
azmail-migrate-stop = Anhalten
azmail-migrate-waiting-key = Passwörter werden aus dem Schlüsselbund gelesen…
azmail-migrate-connecting = Verbinde mit den beiden Konten…
azmail-migrate-running = Kopiere { $folder }: bisher { $done } Nachrichten.
azmail-migrate-stopping = Wird angehalten…
azmail-migrate-done = { $copied ->
    [one] 1 Nachricht umgezogen.
   *[other] { $copied } Nachrichten umgezogen.
 } { $skipped } waren schon da, { $failed } ließen sich nicht umziehen.
azmail-migrate-done-stopped = Angehalten. { $copied ->
    [one] 1 Nachricht umgezogen.
   *[other] { $copied } Nachrichten umgezogen.
} Zum Fortsetzen „Umzug starten“ drücken.
azmail-migrate-folders-made = Im neuen Konto angelegte Ordner: { $folders }
azmail-migrate-same = Zwei verschiedene Konten wählen.
azmail-migrate-wait-for-sync = Senden/Empfangen läuft. Warten, bis es fertig ist.
azmail-migrate-busy = Senden/Empfangen wartet, bis der Umzug fertig ist.
azmail-migrate-no-key = Im Schlüsselbund ist kein Passwort für { $account } ({ $outcome }). Geben Sie es zuerst unter Kontoeinstellungen ein.
azmail-migrate-old-failed = Das alte Konto { $account } ließ sich nicht öffnen: { $why }
azmail-migrate-new-failed = Das neue Konto { $account } ließ sich nicht öffnen: { $why }
azmail-migrate-copy-failed = Das Kopieren wurde abgebrochen: { $why }
azmail-migrate-crashed = Das Kopieren wurde unerwartet abgebrochen. Zum Fortsetzen „Umzug starten“ drücken.

# ---- Datei > Informationen > Regeln (Beta) ----
azmail-info-rules = Regeln (Beta)
azmail-rules-title = Regeln (Beta)
azmail-rules-intro = Regeln verschieben, markieren oder löschen neue E-Mails im Posteingang nach jedem Senden/Empfangen.
azmail-rules-no-server = Regeln brauchen ein Konto mit Ordnern auf einem Server (IMAP oder JMAP).
azmail-rules-of = Regeln von { $account }
azmail-rules-unreadable = Die Regeldatei ist nicht lesbar: { $why }. Bis sie repariert ist, läuft keine Regel.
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
azmail-ai-sort-intro = Neue E-Mails im Posteingang werden auf diesem Gerät sortiert. Das Modell entscheidet nur, was Wörter und Kopfzeilen nicht entscheiden können.
azmail-ai-sort-no-model = Ohne Modell entscheiden nur Wörter und Kopfzeilen.
azmail-ai-sort-no-account = Fügen Sie ein Konto hinzu, um dessen E-Mails zu sortieren.
azmail-ai-sort-unreadable = Die Sortierregeln konnten nicht gelesen werden: { $why } Bis zur Behebung werden keine Änderungen gespeichert.
azmail-ai-sensitivity = Empfindlichkeit (0 bis 100)
azmail-ai-rule-invoice = Rechnungen und Belege
azmail-ai-rule-newsletter = Newsletter und Werbung
azmail-ai-rule-needs-reply = E-Mails, die eine Antwort brauchen
azmail-ai-rule-meeting = Einladungen zu Besprechungen
azmail-ai-rule-personal = Persönliche E-Mails
azmail-ai-rule-fraud = Möglicher Betrug
azmail-ai-then-label = Setzt Label „{ $name }“
azmail-ai-then-category = Sortiert sie in { $name } ein
azmail-ai-then-folder = Schlägt vor, sie in „{ $name }“ abzulegen
azmail-ai-then-archive = Schlägt vor zu archivieren
azmail-ai-then-read = Schlägt vor, als gelesen zu markieren
azmail-ai-then-suspect = Zählt als Zeichen für Betrug
azmail-ai-error-write = Die Sortierregeln konnten nicht geschrieben werden: { $why }
azmail-sieve-uploaded = Der Server führt Ihre Regeln jetzt selbst aus und sortiert neue E-Mails.
azmail-sieve-declined = Auf dem Server läuft bereits ein eigenes Filter-Skript ({ $name }). AzMail lässt es unverändert und führt Ihre Regeln auf diesem Computer aus.
azmail-sieve-problem = Der Server hat Ihre Regeln nicht angenommen: { $why }

# ---- Datei > Informationen > Spam-Prüfung (Beta) ----
azmail-spam-reason-sender-allowed = Sie haben E-Mails dieses Absenders als erwünscht markiert.
azmail-spam-reason-sender-blocked = Sie haben E-Mails dieses Absenders als Spam markiert.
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
azmail-spam-reason-too-much = Sie hat ungewöhnlich viele Links.
azmail-spam-reason-unreadable = Ein Teil ihres Textes ist nicht lesbar.
azmail-spam-reason-reply-elsewhere = Antworten gehen an eine andere Adresse.
azmail-spam-reason-link = Ein Link verbirgt sein Ziel.
azmail-spam-reason-wants = Sie fragt nach Daten oder Geld.
azmail-spam-reason-blackmail = Sie fordert Geld für Stillschweigen.
azmail-spam-reason-asks-password = Sie fragt nach einem Passwort.
azmail-spam-reason-program = Ein Programm ist angehängt.
azmail-spam-reason-letters = Eine Adresse mischt zwei Alphabete.
azmail-spam-reason-only-code = Sie ist nur ein Bild mit einem QR-Code.
azmail-spam-reason-model = Das Modell auf diesem Computer hält sie für Betrug.
azmail-info-spam = Spam-Prüfung (Beta)
azmail-spam-title = Spam-Prüfung (Beta)
azmail-spam-intro = AzMail prüft neuere E-Mails in Posteingang und Junk und schlägt Verschiebungen vor. Ohne Ihre Zustimmung wird nichts verschoben.
azmail-spam-no-server = Die Spam-Prüfung braucht ein Konto mit Ordnern auf einem Server (IMAP oder JMAP).
azmail-spam-of = Spam-Prüfung von { $account }
azmail-spam-looking = E-Mails werden geprüft…
azmail-spam-nothing = Nichts zu verschieben
azmail-spam-unreadable = Ihre früheren Spam-Entscheidungen sind nicht lesbar: { $why } Bis das behoben ist, macht AzMail keine Vorschläge.
azmail-spam-failed = Die E-Mails konnten nicht geprüft werden: { $why }
azmail-spam-to-junk = In den Junk-Ordner verschieben
azmail-spam-to-inbox = In den Posteingang verschieben
azmail-spam-keep = Behalten
azmail-spam-row-inbox = { $from }: { $subject } (Posteingang)
azmail-spam-row-junk = { $from }: { $subject } (Junk-Ordner)
azmail-spam-send-receive-first = Drücken Sie zuerst Senden/Empfangen, um sich anzumelden.
azmail-spam-error-write = Die Entscheidung ließ sich nicht speichern: { $why }
azmail-spam-again = Erneut prüfen
azmail-spam-left-older = Nur die neuesten { $most } E-Mails jedes Ordners wurden geprüft.
azmail-spam-left-not-here =
    { $count ->
        [one] 1 E-Mail ist nicht auf diesem Computer und wurde nicht geprüft.
       *[other] { $count } E-Mails sind nicht auf diesem Computer und wurden nicht geprüft.
    }
azmail-spam-left-full = Die Liste endet bei { $most }. Prüfen Sie danach erneut.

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
azmail-crypt-no-keyring = Der Schlüsselbund hat nicht geantwortet.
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
azmail-fraud-honest = Kein Betrug
azmail-fraud-account-right = Bankverbindung stimmt
azmail-fraud-file-unreadable = AzMail kann seine Datei { $file } nicht lesen. Manche Betrugswarnungen fehlen.
azmail-fraud-file-newer = { $file } stammt von einem neueren AzMail. Bis Sie aktualisieren, fehlen manche Betrugswarnungen.
azmail-fraud-account-not-yet = Die Bankverbindung in dieser E-Mail ist noch nicht geprüft.
azmail-fraud-account-keyring = Die Bankverbindung in dieser E-Mail ist nicht geprüft, weil der Schlüsselbund den Schlüssel nicht herausgegeben hat ({ $why }).
azmail-fraud-account-key-lost = Die Bankverbindung in dieser E-Mail ist nicht geprüft, weil der Schlüssel der bekannten Konten im Schlüsselbund fehlt.
azmail-fraud-account-failed = Die Bankverbindung in dieser E-Mail ist nicht geprüft: { $why }
azmail-fraud-account-encrypted = Die Bankverbindung im verschlüsselten Teil dieser E-Mail ist nicht geprüft.
azmail-fraud-account-one = Eine Bankverbindung in dieser E-Mail ist nicht geprüft.
azmail-fraud-account-no-sender = Die Bankverbindung in dieser E-Mail ist nicht geprüft, weil der Absender nicht eindeutig ist.
azmail-fraud-account-other-folder = In diesem Ordner werden Bankverbindungen nicht geprüft.
azmail-fraud-account-beside = Diese E-Mail nennt auch eine Bankverbindung, die bei diesem Absender neu ist.
azmail-fraud-new-list-failed = AzMail kann keine neue Liste beginnen: { $why }
azmail-fraud-text-not-read = AzMail kann diese E-Mail nicht vollständig lesen und hat sie nicht geprüft.
azmail-fraud-attached-mail = Die angehängte E-Mail ist nicht geprüft.
azmail-fraud-stopped = Die Prüfung wurde unerwartet beendet
azmail-fraud-new-list = Neue Liste beginnen
azmail-ask-link = { $target } öffnen?
azmail-ask-link-other = Der Link zeigt { $shown } an.
azmail-ask-link-suspicious = Diese E-Mail könnte Betrug sein.
azmail-ask-file = { $file } öffnen?
azmail-ask-file-save = { $file } speichern?
azmail-ask-file-page = Dieser Anhang ist eine Webseite, die nach einem Passwort fragt.
azmail-ask-file-program = Dieser Anhang ist ein Programm.
azmail-ask-button-save = Speichern
azmail-ask-button-open = Öffnen
