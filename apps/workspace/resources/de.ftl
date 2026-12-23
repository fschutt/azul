# Die Wörter von AzWorkspace auf Deutsch (src/l10n.rs). Jeder Schlüssel des Quelltexts steht hier und in en.ftl.

## Das Fenster
azworkspace-title = Azlin Workspace
azworkspace-wizard-title = Azlin-Workspace-Setup
azworkspace-about-title = Über Azlin Workspace
azworkspace-about-summary = Installiert die Azlin-Apps und hält sie aktuell.
azworkspace-version = Version
azworkspace-yes = Ja
azworkspace-no = Nein
azworkspace-exit-title = Installation abbrechen?
azworkspace-exit-text = Es ist noch keine App installiert.
azworkspace-shortcuts = Azlin Workspace
azworkspace-shortcut-about = Über Azlin Workspace
azworkspace-shortcut-check = Nach Updates suchen
azworkspace-shortcut-escape = Das offene Fenster schließen

## Die Schritte des Assistenten
azworkspace-step-welcome = Willkommen
azworkspace-step-package-manager = Paketverwaltung
azworkspace-step-destination = Zielordner
azworkspace-step-components = Apps
azworkspace-step-channel = Updates
azworkspace-step-ready = Bereit zur Installation
azworkspace-step-installing = Installation
azworkspace-step-finish = Fertig
azworkspace-button-back = Zurück
azworkspace-button-next = Weiter
azworkspace-button-install = Installieren
azworkspace-button-finish = Fertigstellen
azworkspace-button-cancel = Abbrechen

## Die Seiten des Assistenten
azworkspace-welcome-title = Azlin-Apps installieren
azworkspace-welcome-text = Installiert die gewählten Apps in einen eigenen Ordner.
azworkspace-welcome-signed = Jede App wird anhand ihrer Signatur geprüft.
azworkspace-welcome-unsigned = Testbuild: Apps werden nur anhand ihrer Prüfsumme geprüft.
azworkspace-welcome-unavailable = Dieser Build hat keinen Update-Signaturschlüssel. Er kann keine Apps laden oder installieren.
azworkspace-pm-found = { $manager } kann die Azlin-Apps installieren und aktuell halten.
azworkspace-pm-root = { $manager } erfordert Administratorrechte. Das Setup installiert stattdessen in den Benutzerordner. Für { $manager } den Befehl unten ausführen.
azworkspace-pm-how = Zur Installation über { $manager } dies in einem Terminal ausführen:
azworkspace-copy = Kopieren
azworkspace-copied = Der Befehl ist in der Zwischenablage.
azworkspace-pm-choose-manager = Mit { $manager } installieren (empfohlen)
azworkspace-pm-choose-azlin = In den Benutzerordner installieren
azworkspace-pm-runs = Führt diesen Befehl aus und zeigt die Ausgabe. { $manager } fragt eventuell nach dem Passwort.
azworkspace-ready-command = Befehl
azworkspace-ready-no-apps = Mindestens eine App auswählen.
azworkspace-installing-through = Installation über { $manager }...
azworkspace-component-runtime = Azlin-Laufzeitumgebung
azworkspace-group-office = Büro
azworkspace-group-communication = E-Mail, Kalender und Kontakte
azworkspace-group-media = Bilder, Musik und Video
azworkspace-group-tools = Werkzeuge
azworkspace-channel-stable = Stabil
azworkspace-channel-stable-help = Geprüfte Versionen, einige Tage nach Veröffentlichung.
azworkspace-channel-beta = Beta
azworkspace-channel-beta-help = Jede Version bei Veröffentlichung.
azworkspace-autoupdate = Die Apps automatisch aktuell halten
azworkspace-autoupdate-help = Eine App fragt, bevor sie ein Update installiert.
azworkspace-ready-folder = Zielordner
azworkspace-ready-apps = Apps
azworkspace-ready-channel = Kanal
azworkspace-installing-status = Installiere die Azlin-Apps …
azworkspace-installing-app = Installiere { $app } …
azworkspace-installing-wait = Installiere die Apps …
azworkspace-installed-status = { $count ->
    [one] Eine App installiert
   *[other] { $count } Apps installiert
}{ $failed ->
    [0] .
   *[other] , { $failed } konnten nicht installiert werden. Das Protokoll sagt, warum.
}
azworkspace-log-installed = { $app } { $version } installiert
azworkspace-log-failed = { $app } wurde nicht installiert: { $reason }
azworkspace-finish-title = Die Azlin-Apps sind installiert
azworkspace-finish-text = Die Azlin-Apps sind installiert.
azworkspace-finish-show-apps = Die installierten Apps anzeigen

## Die Apps
azworkspace-app-runtime = Die Bibliothek, auf der jede Azlin-App läuft.
azworkspace-app-azwriter = Dokumente auf A4-Seiten, als Markdown-Dateien gespeichert
azworkspace-app-azsheets = Tabellen mit Formeln und Diagrammen
azworkspace-app-azshow = Präsentationen und die Referentenansicht
azworkspace-app-aznotes = Notizen in Notizbüchern, mit Schlagwörtern
azworkspace-app-azpdf = PDF-Dateien lesen und durchsuchen
azworkspace-app-azreader = E-Books lesen
azworkspace-app-azreview = Code mit dem Stift begutachten
azworkspace-app-azcompanion = Das Telefon als Touchpad für AzReview
azworkspace-app-azbuilder = Azul-Oberflächen entwerfen
azworkspace-app-azmail = E-Mails der Konten, als Dateien gespeichert
azworkspace-app-azcalendar = Kalender und Termine
azworkspace-app-azcontacts = Adressbuch
azworkspace-app-aztasks = Aufgaben und Erinnerungen
azworkspace-app-azmeet = Videokonferenzen
azworkspace-app-azchat = Mit dem Team chatten
azworkspace-app-aznews = Nachrichten aus den abonnierten Feeds
azworkspace-app-azphoto = Fotos bearbeiten
azworkspace-app-azpaint = Malen und zeichnen
azworkspace-app-azmusic = Musiksammlung
azworkspace-app-azplayer = Videos ansehen
azworkspace-app-azvideocut = Videos schneiden
azworkspace-app-azdrive = Dateien, hier und in der Cloud
azworkspace-app-azpasswordmanager = Passwörter, verschlüsselt
azworkspace-app-azmaps = Karten und Routen
azworkspace-app-azclock = Wecker, Timer und Weltuhr
azworkspace-app-azcalculator = Rechnen, Datumsrechnung und Einheiten
azworkspace-app-azcode = Code bearbeiten
azworkspace-app-azterm = Terminal
azworkspace-app-azmonitor = Was der Computer gerade tut
azworkspace-app-azdashboard = Bestellungen und Zahlen in Tabellen und Diagrammen
azworkspace-app-azerp = Anlagen und Akten eines Unternehmens

## Die installierten Apps
azworkspace-install-title = Apps installieren
azworkspace-install-none = Noch keine Apps installiert
azworkspace-install-start = Apps installieren
azworkspace-install-step = Schritt { $step } von { $steps }
azworkspace-app-checking = { $installed }, wird geprüft
azworkspace-app-working = { $installed }, in Arbeit
azworkspace-app-up-to-date = { $installed }, aktuell
azworkspace-app-available = { $installed } → { $available }
azworkspace-app-staged = { $installed } → { $available }, bereit
azworkspace-app-skipped = { $installed }, { $available } übersprungen
azworkspace-app-failed = { $installed }, Prüfung fehlgeschlagen
azworkspace-app-retired = { $installed }, wird nicht mehr aktualisiert
azworkspace-check = Nach Updates suchen
azworkspace-update-all = { $count ->
    [0] Alle aktualisieren
   *[other] Alle aktualisieren ({ $count })
}
azworkspace-busy = Warten, bis die laufende Arbeit erledigt ist.
azworkspace-nothing-to-update = Alle installierten Apps sind auf dem neuesten Stand.
azworkspace-no-apps = Keine Apps installiert
azworkspace-column-app = App
azworkspace-column-installed = Installiert
azworkspace-column-available = Verfügbar
azworkspace-column-channel = Kanal
azworkspace-column-size = Größe
azworkspace-column-updated = Zuletzt aktualisiert
azworkspace-column-actions = Aktionen
azworkspace-status-checking = Wird geprüft
azworkspace-status-working = In Arbeit …
azworkspace-status-up-to-date = Aktuell
azworkspace-status-available = verfügbar
azworkspace-status-staged = bereit zur Installation
azworkspace-status-skipped = übersprungen
azworkspace-status-failed = Prüfung fehlgeschlagen
azworkspace-update = Aktualisieren
azworkspace-revert-to = Zurück zu { $version }
azworkspace-uninstall = Deinstallieren
azworkspace-uninstall-title = { $app } deinstallieren?
azworkspace-uninstall-text = Entfernt die App und ihre frühere Version von diesem Computer. Dokumente und Einstellungen bleiben.
azworkspace-owner-elsewhere = Nicht von Azlin Workspace installiert
azworkspace-owner-readonly = Für alle Benutzer dieses Computers installiert
azworkspace-update-through = Über { $manager } aktualisieren
azworkspace-uninstall-through = Über { $manager } deinstallieren
azworkspace-copied-command = Kopiert: { $command }
azworkspace-updated = { $app } ist jetzt { $version }.
azworkspace-update-failed = { $app } wurde nicht aktualisiert: { $reason }
azworkspace-reverted = { $app } ist zurück auf { $version }. Version { $skipped } wird ab jetzt übersprungen; eine neuere wird wieder angeboten.
azworkspace-uninstalled = { $app } wurde deinstalliert
azworkspace-all-up-to-date = Alle Apps sind aktuell.
azworkspace-updates-found = { $count ->
    [one] Ein Update ist verfügbar.
   *[other] { $count } Updates sind verfügbar.
}
azworkspace-check-failed = Eine Prüfung ist fehlgeschlagen: { $reason }

## Die Update-Einstellungen
azworkspace-settings = Update-Einstellungen
azworkspace-back-to-apps = Zurück zu den Apps
azworkspace-settings-every-app = Alle Apps
azworkspace-settings-each-app = Jede App
azworkspace-settings-channel = Kanal
azworkspace-settings-this-computer = Dieser Computer
azworkspace-settings-folder = Installationsordner
azworkspace-settings-source = Update-Quelle
azworkspace-source-placeholder = https://.../{"{app}"}/{"{channel}"}.json
azworkspace-source-help = Die Apps und ihre Updates kommen von dieser Adresse: {"{app}"} steht für die App (azwriter), {"{channel}"} für ihren Kanal (stable oder beta). Die Eingabetaste übernimmt eine neue. Apps, die ein Paketmanager installiert hat, aktualisiert er selbst; diese Adresse gilt für die Apps, die Azlin Workspace selbst installiert.
azworkspace-source-none = Noch keine Update-Quelle eingerichtet. Hier die URL zum Update-Manifest der Azlin-Apps eintragen.
azworkspace-source-not-web = Eine Update-Quelle ist eine Webadresse, die mit https:// (oder http://) beginnt.
azworkspace-source-unset = keine
azworkspace-source-unset-reason = Zuerst in den Einstellungen eine Update-Quelle einrichten.
azworkspace-ready-no-source = Zuerst auf der Seite „Updates“ eine Update-Quelle einrichten: Die Apps werden von dort geladen.
azworkspace-ready-no-key = Updates sind in diesem Build nicht verfügbar: Er enthält keinen Update-Signaturschlüssel, daher kann keine App geladen werden.
azworkspace-settings-signatures = Signaturprüfung
azworkspace-settings-signed = Jede Version muss mit dem Update-Schlüssel von Azlin signiert sein.
azworkspace-settings-digest-only = Testbuild: Versionen sind nicht signiert, nur die Prüfsumme eines Downloads wird geprüft.
azworkspace-settings-unavailable = Updates sind in diesem Build nicht verfügbar: Er enthält keinen Update-Signaturschlüssel, daher kann keine App installiert oder aktualisiert werden.
azworkspace-settings-window = Updates im Hintergrund
azworkspace-settings-any-time = Jederzeit
azworkspace-settings-saved = Gespeichert

## Die eigenen Wörter der Assistentenseiten
azworkspace-destination-field = Zielordner
azworkspace-browse = Durchsuchen …
azworkspace-eye-show = Anzeigen
azworkspace-eye-hide = Verbergen
azworkspace-destination-dialog = Den Ordner für die Azlin-Apps wählen
azworkspace-space-required = Benötigter Speicherplatz:
azworkspace-space-available = Verfügbarer Speicherplatz:
azworkspace-destination-empty = Einen Ordner für die Installation wählen.
azworkspace-destination-short = Auf dem Laufwerk ist nicht genug Platz frei.
azworkspace-show-details = Details anzeigen
azworkspace-hide-details = Details ausblenden

## Die Speicherfrage der ersten Seite
azworkspace-storage-title = Wo liegt der Speicher?
azworkspace-storage-intro = Leere Felder nutzen den Azlin-Speicher unter storage.azlin.io.
azworkspace-storage-server = Speicherserver
azworkspace-storage-server-placeholder = storage.azlin.io
azworkspace-storage-drive = Team-Laufwerk-ID
azworkspace-storage-drive-placeholder = Optional
azworkspace-storage-server-invalid = Der Speicherserver ist eine Webadresse, zum Beispiel speicher.example.com.
azworkspace-storage-drive-invalid = Eine Team-Laufwerk-ID hat Buchstaben, Ziffern, Bindestriche und Unterstriche, höchstens 64.

## Probleme des Verwaltungskerns (libs/workspace-core): Namen nachschlagen
azworkspace-dns-name-invalid = "{ $name }" ist kein gültiger Name. Ein Name hat Buchstaben, Ziffern und Bindestriche, in Teilen mit Punkten dazwischen.
azworkspace-dns-asked = Gefragte öffentliche DNS-Server: { $servers }
azworkspace-dns-unreachable = Keine Antwort vom Namensserver { $server }.
azworkspace-dns-server-error = Der Namensserver antwortete mit dem Fehlercode { $code }.
azworkspace-dns-truncated = Die Antwort für { $name } war zu groß zum Lesen.
azworkspace-dns-answer-malformed = Die Antwort des Namensservers ließ sich nicht lesen.

## Probleme des Verwaltungskerns: die Verbindung zu Ihrem Namensanbieter
azworkspace-dc-no-zone = { $name } ist nur eine Domain-Endung. Die vollständige Domain angeben, zum Beispiel example.org.
azworkspace-dc-endpoint-invalid = Der Anbieter nannte eine Adresse, die sich nicht verwenden lässt.
azworkspace-dc-url-not-https = Die Seite des Anbieters ist keine https-Adresse. Die Seite wurde nicht geöffnet.
azworkspace-dc-settings-unreadable = Die Antwort des Anbieters ließ sich nicht lesen.
azworkspace-dc-settings-status = Der Anbieter antwortete mit dem Status { $status }.
azworkspace-dc-settings-unreachable = { $host } antwortete nicht.
azworkspace-dc-probe-status = Der Anbieter antwortete auf die Frage nach unseren Einträgen mit dem Status { $status }.
azworkspace-dc-no-sync = Dieser Anbieter kann die Einträge nicht automatisch anlegen.
azworkspace-dc-no-signer = Die Signatur für den Link ist nicht verfügbar. Die Einträge stattdessen von Hand anlegen.
azworkspace-secret-missing = Das Administrator-Geheimnis konnte nicht vom Server gelesen werden.
azworkspace-dc-signature-algorithm = Die Signatur für den Link nutzt ein Verfahren, das kein Anbieter prüft ({ $algorithm }). Die Einträge stattdessen von Hand anlegen.
azworkspace-conflict-dmarc = { $name } hat schon einen DMARC-Eintrag: { $found }. Wird unserer hinzugefügt, sind es zwei, und ein Empfänger liest dann keinen von beiden. Zuerst den alten entfernen.
azworkspace-conflict-tls-report = { $name } hat schon einen Eintrag für TLS-Berichte: { $found }. Wird unserer hinzugefügt, sind es zwei. Zuerst den alten entfernen.
azworkspace-conflict-mail-exchanger = { $name } leitet Mail schon an { $found }. Unserer käme dazu.
azworkspace-conflict-address = { $name } zeigt schon auf { $found }. Unserer käme dazu.
azworkspace-conflict-dkim = { $name } hat schon einen anderen Schlüssel: { $found }. Unserer ist { $wanted }.
azworkspace-conflict-spf = { $name } hat schon einen SPF-Eintrag: { $found }. Der Anbieter fügt unseren dort ein.
azworkspace-conflict-alias = { $name } zeigt schon auf { $found }. Mailprogramme suchen dort ihre Einstellungen, und unserer würde ihn ersetzen.
azworkspace-conflict-service = { $name } hat schon einen Diensteintrag: { $found }. Unserer ist { $wanted }.
azworkspace-dc-variables-missing = Für die Einträge fehlt etwas: { $what }.
azworkspace-dc-why-no-provider = Wir konnten nicht feststellen, wer die Namen dieser Domain verwaltet.
azworkspace-dc-why-unreadable = Der Anbieter hat uns nicht gesagt, wie Einträge anzulegen sind.
azworkspace-dc-why-no-sync = Dieser Anbieter legt Einträge nicht per Klick an.
azworkspace-dc-why-no-template = Dieser Anbieter kennt unsere Einträge noch nicht.
azworkspace-dc-why-unchecked = Wir konnten nicht prüfen, ob dieser Anbieter unsere Einträge kennt.
azworkspace-dc-why-no-signer = Die Signatur für den Link ist noch nicht verfügbar.

## Probleme des Verwaltungskerns: Schlüssel und die Verbindung zu einem Server
azworkspace-ssh-key-invalid = Kein gültiger privater Schlüssel.
azworkspace-ssh-key-is-public = Das ist die öffentliche Hälfte eines Schlüssels. Den privaten wählen.
azworkspace-ssh-key-passphrase = Dieser Schlüssel hat eine Passphrase. Einen unverschlüsselten Schlüssel verwenden oder die App ein Schlüsselpaar erzeugen lassen.
azworkspace-ssh-key-putty = Das ist ein PuTTY-Schlüssel. Erst als OpenSSH-Schlüssel speichern.
azworkspace-ssh-key-too-big = Der Schlüssel ist länger als { $max } Bytes. Ein Schlüssel ist viel kürzer.
azworkspace-ssh-key-unreadable = Die Schlüsseldatei { $path } ließ sich nicht lesen.
azworkspace-ssh-key-write-failed = Der Schlüssel ließ sich nicht in { $folder } speichern.
azworkspace-ssh-host-rotate-failed = Der Server hat den Host-Schlüssel der Bestellung behalten. Azlin versucht es bei der nächsten Verbindung erneut.
azworkspace-ssh-random-failed = Dieses System konnte keine Zufallszahlen für einen Schlüssel erzeugen.
azworkspace-ssh-host-invalid = Das ist keine gültige Serveradresse.
azworkspace-ssh-user-invalid = Das ist kein gültiger Benutzername.
azworkspace-ssh-port-invalid = Der Port muss eine Zahl von 1 bis 65535 sein.
azworkspace-ssh-no-client = Auf diesem Computer ist kein ssh-Programm installiert. Den OpenSSH-Client installieren.
azworkspace-ssh-auth-failed = { $host } hat den Schlüssel für { $user } nicht angenommen. Liegt der öffentliche Schlüssel auf dem Server?
azworkspace-ssh-host-key-changed = Der Host-Schlüssel von { $host } hat sich geändert. Erst fortfahren, wenn der Grund bekannt ist.
azworkspace-ssh-refused = { $host } hat die Verbindung abgelehnt. Läuft der ssh-Dienst?
azworkspace-ssh-unreachable = { $host } antwortete nicht.
azworkspace-ssh-no-such-host = { $host } gibt es nicht. Die Adresse prüfen.
azworkspace-ssh-key-unusable = Die Schlüsseldatei lässt sich mit ssh nicht verwenden.
azworkspace-ssh-timeout = { $host } brauchte zu lange für eine Antwort. Der Befehl wurde abgebrochen.
azworkspace-ssh-failed = Die Verbindung zu { $host } ist fehlgeschlagen.

## Prüfungen und Schritte des Verwaltungskerns: einen Server ansehen
azworkspace-check-system = { $os } auf einem { $cpu }-Rechner.
azworkspace-check-not-linux = Auf diesem Server läuft { $system }. Der Mailserver braucht Linux.
azworkspace-check-no-privilege = Dieser Benutzer darf nicht als Administrator handeln. root oder einen Benutzer nehmen, der sudo ohne Passwort ausführen darf.
azworkspace-check-no-systemd = Dieser Server nutzt kein systemd. Der Mailserver braucht es, um von selbst zu starten.
azworkspace-check-disk-small = Nur { $free } MB Platz sind frei. Der Mailserver braucht mindestens 2 GB.
azworkspace-check-disk = { $free } GB Platz sind frei.
azworkspace-check-memory-small = Dieser Server hat { $ram } MB Arbeitsspeicher. Mail läuft, aber 1 GB oder mehr ist besser.
azworkspace-check-tools-missing = Diese Programme fehlen, und die App kann sie nicht installieren: { $tools }.
azworkspace-check-port-taken = Port { $port } wird von { $program } benutzt. Der Mailserver braucht ihn.
azworkspace-check-installed = Der Mailserver ist installiert: { $version }.
azworkspace-install-cpu = Dieser Server hat einen { $cpu }-Prozessor. Der Mailserver läuft auf x86_64 und aarch64.
azworkspace-install-script-unsafe = Ein Text der Einrichtung lässt sich nicht sicher senden.
azworkspace-install-version = { $version } ist keine Versionsnummer wie v1.3.2.

## Prüfungen des Verwaltungskerns: ein Server, der läuft
azworkspace-check-service-running = Der Mailserver läuft ({ $version }).
azworkspace-check-service-stopped = Der Mailserver läuft nicht ({ $state }).
azworkspace-check-ready = Der Mailserver antwortet.
azworkspace-check-not-ready = Der Mailserver läuft, antwortet aber noch nicht (Code { $code }).
azworkspace-check-port-open = Port { $port } ({ $name }) ist offen.
azworkspace-check-port-closed = Port { $port } ({ $name }) ist geschlossen.
azworkspace-check-certificate-ok = Das Zertifikat ist gültig.
azworkspace-check-certificate-temporary = Es wird noch ein selbstsigniertes Zertifikat verwendet. Mailprogramme warnen, bis ein echtes Zertifikat ausgestellt ist.
azworkspace-check-certificate-expiring = Das Zertifikat läuft in weniger als zwei Wochen ab.
azworkspace-check-certificate-none = Der Server zeigt noch kein Zertifikat.
azworkspace-check-disk-full = Die Festplatte ist zu { $used } Prozent voll. Jetzt Platz schaffen.
azworkspace-check-disk-filling = Die Festplatte ist zu { $used } Prozent voll.
azworkspace-check-disk-fine = Die Festplatte ist zu { $used } Prozent voll.

## Die sieben Schritte der Installation
azworkspace-install-step-connect = Beim Server anmelden
azworkspace-install-step-host-check = Den Server ansehen
azworkspace-install-step-download = Den Mailserver holen und prüfen
azworkspace-install-step-service = Als Dienst einrichten
azworkspace-install-step-configure = Domain und Mail-Ports einrichten
azworkspace-install-step-firewall = Die Mail-Ports öffnen
azworkspace-install-step-verify = Prüfen, ob alles läuft

## Der gespeicherte Arbeitsbereich
azworkspace-limit-name = Der Name wurde auf { $max } Zeichen gekürzt.
azworkspace-limit-servers = Ein Arbeitsbereich hält höchstens { $max } Server.
azworkspace-limit-domains = Ein Arbeitsbereich hält höchstens { $max } Domains.
azworkspace-limit-people = Ein Arbeitsbereich hält höchstens { $max } Personen.
azworkspace-model-server-exists = { $host } steht schon in der Liste.
azworkspace-model-domain-exists = { $name } steht schon in der Liste.
azworkspace-model-person-exists = { $address } gibt es schon.
azworkspace-model-last-owner = Ein Arbeitsbereich braucht mindestens eine Inhaberin oder einen Inhaber.
azworkspace-model-last-owner-account = Keine andere Inhaberin und kein anderer Inhaber hat bisher ein Konto: Niemand könnte diesen Arbeitsbereich öffnen.
azworkspace-model-local-part = Der Teil vor dem @ hat nur Buchstaben, Ziffern und . _ - +, höchstens { $max } Zeichen.
azworkspace-model-unknown = { $what } gibt es in diesem Arbeitsbereich nicht.
azworkspace-model-newer = Die Datei { $path } wurde von einer neueren Version dieser App gespeichert. Die Datei wurde nicht geöffnet.
azworkspace-model-not-read = { $path } ließ sich nicht lesen. Bis dahin wird nichts gespeichert. Starten Sie AzWorkspace dann neu.
azworkspace-model-unreadable = Der gespeicherte Arbeitsbereich ließ sich nicht lesen. Es wurde nichts gelöscht. Die Datei ist { $path }.
azworkspace-model-too-big = Der gespeicherte Arbeitsbereich in { $path } ist zu groß.
azworkspace-model-save-failed = Der Arbeitsbereich ließ sich nicht in { $path } speichern.

## Personen und Gruppen
azworkspace-groups-kind-team = Team
azworkspace-groups-kind-department = Abteilung
azworkspace-groups-kind-project = Projekt
azworkspace-groups-kind-everyone = Alle
azworkspace-groups-role-member = Mitglied
azworkspace-groups-role-admin = Admin
azworkspace-groups-role-owner = Inhaber
azworkspace-groups-state-active = Aktiv
azworkspace-groups-state-archived = Archiviert
azworkspace-groups-act-create = Eine Gruppe darin anlegen
azworkspace-groups-act-rename = Eine Gruppe umbenennen
azworkspace-groups-act-move = Eine Gruppe verschieben
azworkspace-groups-act-archive = Eine Gruppe archivieren oder zurückholen
azworkspace-groups-act-delete = Eine leere Gruppe löschen
azworkspace-groups-act-add = Eine Person hinzufügen
azworkspace-groups-act-remove = Eine Person entfernen
azworkspace-groups-act-role = Admins und Inhaber bestimmen
azworkspace-groups-act-policy = Die Regeln strenger machen
azworkspace-groups-rule-devices = Geräte pro Person
azworkspace-groups-rule-signin = Dauer einer Anmeldung
azworkspace-groups-rule-approval = Wer ein neues Gerät freigibt
azworkspace-groups-rule-sso = Anmeldung über die Firma
azworkspace-groups-rule-passkey = Wiederherstellung mit Passkey
azworkspace-groups-rule-audit = Was die Prüfung aufzeichnet
azworkspace-groups-rule-browser = Geräte im Browser
azworkspace-groups-rule-sharing = Teilen außerhalb des Arbeitsbereichs
azworkspace-groups-value-on = An
azworkspace-groups-value-off = Aus
azworkspace-groups-value-devices = { $count ->
    [one] Ein Gerät
   *[other] { $count } Geräte
}
azworkspace-groups-value-hours = { $count ->
    [one] Eine Stunde
   *[other] { $count } Stunden
}
azworkspace-groups-value-approval-quorum = Das eigene Gerät der Person oder zwei Admins
azworkspace-groups-value-approval-self = Nur das eigene Gerät der Person
azworkspace-groups-value-audit-none = Nur das signierte Protokoll der Admin-Änderungen
azworkspace-groups-value-audit-admin = Aktionen der Admins
azworkspace-groups-value-audit-summary = Eine Zusammenfassung der Zugriffe
azworkspace-groups-value-audit-full = Jeder Zugriff
azworkspace-groups-value-sharing-allowed = Erlaubt
azworkspace-groups-value-sharing-inside = Nur innerhalb des Arbeitsbereichs
azworkspace-groups-not-allowed = Die Rolle erlaubt das hier nicht.
azworkspace-groups-everyone-fixed = Die Gruppe Alle lässt sich nicht ändern.
azworkspace-groups-everyone-implied = In Alle sind alle Personen, die keine Gäste sind. Niemand wird hinzugefügt.
azworkspace-groups-archived = Die Gruppe ist archiviert. Zuerst zurückholen.
azworkspace-groups-parent-kind = Eine Gruppe dieser Art gehört nicht dorthin.
azworkspace-groups-limit-groups = Ein Arbeitsbereich hält höchstens { $max } Gruppen.
azworkspace-groups-limit-depth = Gruppen gehen höchstens { $max } Ebenen tief.
azworkspace-groups-limit-members = Eine Gruppe hält höchstens { $max } Personen.
azworkspace-groups-limit-person = Eine Person ist in höchstens { $max } Gruppen.
azworkspace-groups-limit-total = Ein Arbeitsbereich hält höchstens { $max } Mitgliedschaften.
azworkspace-groups-limit-admins = Eine Gruppe hat höchstens { $max } Admins und Inhaber.
azworkspace-groups-name-empty = Der Gruppe einen Namen geben.
azworkspace-groups-name-taken = Eine andere Gruppe hier heißt { $name }.
azworkspace-groups-cycle = Eine Gruppe kann nicht in sich selbst und nicht in eine Gruppe in ihr.
azworkspace-groups-move-loosens = Der Umzug würde die Regeln einer Gruppe darin lockern. Das muss ein Admin des Arbeitsbereichs tun.
azworkspace-groups-move-loosened = Verschoben. { $count } Regeln sind jetzt lockerer.
azworkspace-groups-not-empty = In der Gruppe sind noch Personen oder Gruppen.
azworkspace-groups-project-only = Nur ein Projekt hat einen Endtag.
azworkspace-groups-date-past = Der Tag muss in der Zukunft liegen.
azworkspace-groups-date-far = Der Tag ist zu weit weg. Die Grenze ist { $days } Tage.
azworkspace-groups-guest-only-projects = Ein Gast kann nur in einem Projekt sein.
azworkspace-groups-other-part = Diese Person gehört zu einem anderen Teil der Firma. Einen Admin des Arbeitsbereichs fragen.
azworkspace-groups-not-member = Diese Person ist nicht in der Gruppe.
azworkspace-groups-policy-loosens = Eine Gruppe kann eine Regel strenger machen, nie lockerer.
azworkspace-groups-policy-held = Die Regeln von { $name } sind lockerer, als diese Gruppe erlaubt. Es gelten die strengeren.
azworkspace-groups-policy-range = Der Wert für { $rule } liegt zwischen { $min } und { $max }.
azworkspace-groups-heal-everyone = Die Gruppe Alle war doppelt da. Eine ist geblieben.
azworkspace-groups-heal-duplicate = Zwei Gruppen hatten dieselbe Kennung. Eine wurde entfernt.
azworkspace-groups-heal-cap = { $count } Gruppen über der Grenze von { $max } wurden entfernt.
azworkspace-groups-heal-parent = { $count } Gruppen hatten keine gültige übergeordnete Gruppe. Die Gruppen liegen jetzt auf der obersten Ebene.
azworkspace-groups-heal-members = { $count } Mitgliedschaften von Personen oder Gruppen, die es nicht mehr gibt, wurden entfernt.
azworkspace-groups-heal-cap-members = { $count } Mitgliedschaften über der Grenze von { $max } wurden entfernt.

## Probleme der Installation und der Postfächer
azworkspace-install-blocked = Die Installation kann nicht beginnen. Zuerst die Zeile "{ $why }" ansehen.
azworkspace-install-failed = Der Schritt "{ $step }" endete mit Code { $code }. { $detail }
azworkspace-install-checksum = Die Datei { $file } passt nicht zu ihrer Prüfsumme. Die Datei wurde nicht verwendet.
azworkspace-install-download = Die Datei { $file } ließ sich nicht herunterladen. Später erneut versuchen.
azworkspace-install-not-checked = Azlin hat die Version { $version } noch nicht geprüft und installiert sie nicht.
azworkspace-install-program-newer = Auf dem Server ist azdrive { $version }. Das ist neuer als das dieses AzWorkspace. Aktualisieren Sie zuerst AzWorkspace.
azworkspace-install-other-release = Die Dateien von Version { $version } auf dem Server wurden verändert. Azlin hat nichts darüber installiert.
azworkspace-install-tools-missing = Diese Programme fehlen auf dem Server und ließen sich nicht installieren: { $tools }.
azworkspace-install-recovery = Der Mailserver ist für seine Einrichtung nicht gestartet. Ins Protokoll des Servers sehen.
azworkspace-install-archive = Die heruntergeladene Datei enthielt den Mailserver nicht.
azworkspace-install-not-running = Der Mailserver läuft nach der Installation nicht ({ $state }).
azworkspace-install-no-keys = Der Server hat seine Signaturschlüssel noch nicht erzeugt. In einer Minute erneut versuchen.
azworkspace-mail-no-domain = Der Server kennt die Domain { $domain } nicht.
azworkspace-mail-failed = Die Adresse { $address } ließ sich nicht anlegen. { $detail }
azworkspace-check-reachable = Port { $port } ({ $name }) antwortet von diesem Computer aus.
azworkspace-check-unreachable = Port { $port } ({ $name }) antwortet von diesem Computer aus nicht. Ein Netz kann ihn sperren. Das heißt nicht, dass der Server ausgefallen ist.

## Der Kopf jedes Eintrags, die Regel für einen schwächeren Schlüsselaustausch
azworkspace-record-magic = Dieser Eintrag ist von einer Art, die diese App nicht kennt: { $magic }.
azworkspace-record-kind = Dies ist ein Eintrag der Art { $found }, erwartet wurde die Art { $wanted }.
azworkspace-record-unknown-suite = Dieser Eintrag ist durch das Verfahren Nummer { $suite } geschützt, das diese App nicht kennt. Er wurde nicht geöffnet.
azworkspace-record-too-new = Dieser Eintrag wurde von einer neueren Version der App geschrieben (Version { $version }, diese liest bis { $newest }). Er wurde nicht geöffnet.
azworkspace-record-key-id = Die Schlüsselnummer in diesem Eintrag ist nicht gültig.
azworkspace-record-short = Dieser Eintrag ist zu kurz, um gelesen zu werden.
azworkspace-record-flags = Dieser Eintrag hat eine Markierung ({ $flags }), die diese App nicht kennt. Er wurde nicht geöffnet.
azworkspace-rule-reason = Den Grund nennen, warum für diesen Server ein schwächerer Austausch erlaubt ist.
azworkspace-rule-name = { $name } ist nicht der Name eines Schlüsselaustauschs.
azworkspace-ssh-weaker-kex-used = { $host } wurde mit dem schwächeren Schlüsselaustausch { $kex } erreicht, erlaubt von { $set_by }: { $reason }
azworkspace-ssh-kex-refused = { $host } bietet keinen post-quanten-sicheren Schlüsselaustausch an (angeboten: { $offer }). Es wurde nichts gesendet. Aktualisieren Sie OpenSSH auf dem Server auf Version 9.0 oder neuer.
azworkspace-ssh-local-no-pq-kex = Das ssh-Programm auf diesem Computer kennt keinen post-quanten-sicheren Schlüsselaustausch. Aktualisieren Sie OpenSSH auf Version 9.0 oder neuer.
azworkspace-check-kex-strong = Die Verbindung zum Server nutzt { $kex }, das Quantencomputern standhält.
azworkspace-check-kex-weak = Die Verbindung zu diesem Server nutzt { $kex } (nicht post-quanten-sicher) aufgrund einer eigenen Ausnahme.

# Prüfmodus der Installationsschritte: was ein Blick auf den Server ergeben hat
azworkspace-check-no-answer = Der Server hat nicht gesagt, ob der Schritt „{ $step }“ erledigt ist.
azworkspace-install-step-has-no-script = Der Schritt „{ $step }“ hat auf dem Server kein Skript dieser Art.
azworkspace-drift-file = Die Datei { $what } weicht von dem ab, was Azlin schreiben würde.
azworkspace-drift-dir = Der Ordner { $what } hat andere Rechte oder einen anderen Besitzer, als Azlin setzt.
azworkspace-drift-binary = Das Programm { $what } ist nicht das, das Azlin installiert hat.
azworkspace-drift-unit = Die Dienstdatei { $what } weicht von dem ab, was Azlin schreiben würde.
azworkspace-drift-version = Es ist eine andere Version installiert: { $what }.
azworkspace-drift-checksum = Die Datei { $what } wurde nach der Installation geändert.
azworkspace-drift-listener = Der Mailserver lauscht nicht mehr auf „{ $what }“.
azworkspace-drift-domain = Die Domain { $what } ist nicht mehr auf dem Mailserver.
azworkspace-drift-dkim = Der Mailserver hat keine DKIM-Schlüssel.
azworkspace-drift-account = Der Mailserver hat keine Adresse { $what }@. Berichte über die Mails kommen zurück.
azworkspace-drift-register = Jedes Programm kann sich selbst für die Anmeldung am Mailserver registrieren.
azworkspace-drift-drive = Die Verbindung zum Laufwerk weicht ab: { $what }.
azworkspace-drift-rules = Die Sync-Regeln weichen ab: { $what }.
azworkspace-drift-credentials = Die Zugangsdaten des Laufwerks brauchen Aufmerksamkeit: { $what }.
azworkspace-drift-other = Server-Konfiguration weicht von den erwarteten Einstellungen ab: { $code }.
azworkspace-missing-file = Die Datei { $what } fehlt.
azworkspace-missing-dir = Der Ordner { $what } fehlt.
azworkspace-missing-user = Der Benutzer { $what } existiert nicht.
azworkspace-missing-port = Port { $what } ist in der Firewall nicht offen.
azworkspace-missing-binary = Das Programm { $what } ist nicht installiert.
azworkspace-missing-unit = Der Dienst { $what } ist nicht installiert.
azworkspace-missing-running = Der Dienst { $what } läuft nicht.
azworkspace-missing-other = Etwas fehlt: { $code }.
azworkspace-drift-action-apply = Diesen Schritt ausführen
azworkspace-drift-action-put-back = Zurücksetzen
azworkspace-drift-action-keep = So lassen
azworkspace-drift-action-check-again = Erneut prüfen
# Die vier Schritte nach dem Mailserver; jeder sagt im letzten Satz, wie er rückgängig gemacht wird
azworkspace-install-step-deliver = Die Programme installieren, die E-Mails ins Laufwerk bringen. Die Programme werden nur installiert, nicht gestartet. Rückgängig: beide Dienste stoppen, beide Programme entfernen. Mail, die in ihrem Ordner wartet, bleibt.
azworkspace-install-step-names = Die Einträge der Domain in die Zone schreiben. Rückgängig: die Einträge entfernen, die Azlin geschrieben hat. Die App listet sie mit ihren Werten auf.
azworkspace-install-step-drive = Den Server mit dem Laufwerk verbinden. Die beiden Dienste starten, sobald er seinen Hochladeschlüssel hat. Rückgängig: die Dienste stoppen und die Verbindung entfernen. Mail, die schon im Laufwerk ist, bleibt dort.
azworkspace-install-step-sync-rule = Die Regeln für den Mail-Sync schreiben: was gelöscht wird, nachdem es im Laufwerk ist, und wann. Rückgängig: die alten Regeln zurückschreiben.
azworkspace-deliver-binaries = Die Programmliste hat keine Datei von azlin-deliver und azdrive für die CPU { $target }.
azworkspace-deliver-binary-bad = Das Programm { $name } kann nicht installiert werden: Das Feld { $field } ist nicht gültig.
azworkspace-drive-link-bad = Die Verbindung zum Laufwerk kann nicht geschrieben werden: Das Feld { $field } ist nicht gültig.
azworkspace-rules-bad = Die Sync-Regeln können nicht geschrieben werden: Das Feld { $field } ist nicht gültig.
azworkspace-rules-delete-without-rule = Alte Mail kann nicht kopiert und dann gelöscht werden, wenn das Postfach nach dem Sync nicht löscht.
# Cloudflare
azworkspace-cf-url-refused = Die Adresse des Cloudflare-Dienstes ist nicht erlaubt. Erlaubt ist nur https.
azworkspace-cf-unreachable = Cloudflare ist nicht erreichbar.
azworkspace-cf-token-denied = Cloudflare hat den Token nicht angenommen (Code { $code }). Er braucht die Rechte „Zone: Read“ und „DNS: Edit“ für diese Domain.
azworkspace-cf-token-inactive = Der Token ist nicht aktiv. Cloudflare sagt: { $status }.
azworkspace-cf-error = Cloudflare hat mit einem Fehler geantwortet ({ $code }): { $message }
azworkspace-cf-rate-limited = Cloudflare bittet, { $seconds } Sekunden bis zum nächsten Aufruf zu warten.
azworkspace-cf-answer-unreadable = Die Antwort von Cloudflare konnte nicht gelesen werden (Status { $status }).
azworkspace-cf-too-many = Die Zone hat mehr als { $max } Einträge. So viele liest die App nicht.
azworkspace-cf-no-zone = Die Domain { $domain } ist nicht im Cloudflare-Konto dieses Tokens.
azworkspace-cf-zone-pending = Die Domain { $domain } ist bei Cloudflare noch nicht aktiv ({ $status }). Zuerst ihre Nameserver ändern.


## The window of the workspace: sections and views
azworkspace-section-overview = Übersicht
azworkspace-section-servers = Server
azworkspace-section-domains = Domains
azworkspace-section-mail = Mail
azworkspace-section-updates = Updates
azworkspace-section-settings = Einstellungen
azworkspace-sections = Bereiche
azworkspace-view-overview = Übersicht
azworkspace-view-servers = Server
azworkspace-view-keys = Schlüssel
azworkspace-view-activity = Verlauf
azworkspace-view-domains = Domains
azworkspace-view-names = Einträge
azworkspace-view-mailboxes = Postfächer
azworkspace-view-setup = Einrichten
azworkspace-view-health = Zustand
azworkspace-view-apps = Apps
azworkspace-view-channel = Kanal
azworkspace-view-storage = Speicher
azworkspace-view-services = Dienste
azworkspace-view-language = Sprache
azworkspace-sheet = Blatt
azworkspace-sheet-grip = Ziehen, um die Größe des Blatts zu ändern
azworkspace-dismiss = Ausblenden
azworkspace-keys-waiting = Die gespeicherten Schlüssel sind noch nicht gelesen. Sie werden gelesen, wenn Sie es möchten.
azworkspace-keys-read = Gespeicherte Schlüssel lesen
azworkspace-close = Schließen
azworkspace-cancel = Abbrechen
azworkspace-look = Ansehen
azworkspace-check-now = Jetzt prüfen
azworkspace-level-ok = In Ordnung
azworkspace-level-warn = Braucht einen Blick
azworkspace-level-fail = Braucht eine Änderung
azworkspace-busy-who = Verwalter der Namen wird gesucht
azworkspace-busy-names = Einträge werden aus dem Internet gelesen
azworkspace-busy-link = Link zum Anbieter wird erstellt
azworkspace-busy-key = Schlüssel wird vorbereitet
azworkspace-busy-server = Server wird geprüft
azworkspace-busy-pin = Code des Servers wird gespeichert
azworkspace-ago-now = gerade eben
azworkspace-ago-seconds = { $count ->
    [one] vor einer Sekunde
   *[other] vor { $count } Sekunden
}
azworkspace-ago-minutes = { $count ->
    [one] vor einer Minute
   *[other] vor { $count } Minuten
}
azworkspace-ago-hours = { $count ->
    [one] vor einer Stunde
   *[other] vor { $count } Stunden
}

## The status line and the Overview
azworkspace-status-label = Zum Ansehen
azworkspace-status-fine = Alles in Ordnung
azworkspace-status-look = { $count ->
    [one] Eine Sache braucht einen Blick
   *[other] { $count } Sachen brauchen einen Blick
}
azworkspace-overview-fine = Alles in Ordnung
azworkspace-overview-look = { $count ->
    [one] Eine Sache braucht einen Blick.
   *[other] { $count } Sachen brauchen einen Blick.
}
azworkspace-overview-checked = Die Server wurden angesehen. Mit „Jetzt prüfen“ lässt sich noch einmal nachsehen.
azworkspace-overview-not-checked = Noch nicht geprüft. Auf „Jetzt prüfen“ klicken, um die Einrichtung anzusehen.
azworkspace-overview-things = Handlungsbedarf
azworkspace-overview-nothing = Alles in Ordnung
azworkspace-tile-servers = { $count ->
    [0] Noch kein Server
    [one] Ein Server
   *[other] { $count } Server
}
azworkspace-tile-domains = { $count ->
    [0] Noch keine Domain
    [one] Eine Domain
   *[other] { $count } Domains
}
azworkspace-tile-mail-not-set = Noch nicht eingerichtet
azworkspace-tile-mail-setting-up = Wird eingerichtet
azworkspace-tile-mail-works = { $count ->
    [one] Funktioniert, eine Person
   *[other] Funktioniert, { $count } Personen
}
azworkspace-tile-mail-trouble = Braucht eine Änderung
azworkspace-tile-updates = { $count ->
    [one] Ein Update
   *[other] { $count } Updates
}
azworkspace-tile-updates-none = Auf dem neuesten Stand
azworkspace-mail-state-not-set = Mail ist noch nicht eingerichtet.
azworkspace-mail-state-setting-up = Mail wird eingerichtet
azworkspace-mail-state-works = Mail funktioniert
azworkspace-mail-state-trouble = Mail braucht eine Änderung.
azworkspace-line-no-mail-server = Die Einträge haben noch keinen Mailserver, auf den sie zeigen.
azworkspace-line-install-open = Das Mailprogramm ist noch nicht auf dem Server.
azworkspace-line-dns-missing = { $count ->
    [one] Ein Eintrag fehlt oder ist falsch.
   *[other] { $count } Einträge fehlen oder sind falsch.
}
azworkspace-line-dns-waiting = { $count ->
    [one] Ein Eintrag ist noch nicht zu sehen. Das Internet braucht ein paar Minuten.
   *[other] { $count } Einträge sind noch nicht zu sehen. Das Internet braucht ein paar Minuten.
}
azworkspace-line-dns-advised = { $count ->
    [one] Ein weiterer Eintrag wird empfohlen.
   *[other] { $count } weitere Einträge werden empfohlen.
}
azworkspace-line-mailbox-open = Das Postfach von { $address } ist noch nicht angelegt.
azworkspace-line-updates = { $count ->
    [one] Eine App hat ein Update.
   *[other] { $count } Apps haben ein Update.
}
azworkspace-fix-restart = Neu starten
azworkspace-fix-open-ports = Zugänge öffnen
azworkspace-fix-add-lines = Einträge hinzufügen
azworkspace-fix-certificate = Zertifikat holen
azworkspace-fix-install-again = Noch einmal einrichten

## Domains and their names
azworkspace-domains-none = Noch keine Domain
azworkspace-domain-add-title = Domain hinzufügen
azworkspace-domain-field = Webadresse
azworkspace-domain-placeholder = beispiel.de
azworkspace-domain-add = Hinzufügen
azworkspace-domain-at = Namen liegen bei { $provider }
azworkspace-domain-no-provider = Noch nicht gefragt, wer die Namen verwaltet
azworkspace-domain-fine = Alle Einträge sind da
azworkspace-domain-look = { $count ->
    [one] Ein Eintrag zum Ansehen
   *[other] { $count } Einträge zum Ansehen
}
azworkspace-names-back = Zurück zu den Domains
azworkspace-names-no-lines = Die Einträge kommen, sobald ein Mailserver gewählt ist. Zuerst einen Server hinzufügen.
azworkspace-names-add-server = Server hinzufügen
azworkspace-who-title = Domain verwaltet bei { $provider }
azworkspace-who-found = { $provider } kann die Einträge anlegen. Dort anmelden und auf „Genehmigen“ klicken.
azworkspace-who-at = Das DNS wird bei { $provider } verwaltet.
azworkspace-who-again = Noch einmal fragen
azworkspace-connect-button = Weiter zu { $provider }
azworkspace-connect-title = { $provider }
azworkspace-connect-done = Ich habe sie hinzugefügt
azworkspace-connect-browser = Im Browser öffnen
azworkspace-checklist-title = Diese Einträge beim Anbieter hinzufügen
azworkspace-col-name = Name
azworkspace-col-type = Art
azworkspace-col-should = Soll sein
azworkspace-col-state = Zustand
azworkspace-row-ok = Gefunden
azworkspace-row-waiting = Wartet
azworkspace-row-missing = Fehlt
azworkspace-row-optional = Optional
azworkspace-row-change = Braucht eine Änderung
azworkspace-row-could-not-ask = Keine Antwort
azworkspace-row-found = Gefunden: { $value }
azworkspace-wrong-title = { $name } braucht eine Änderung
azworkspace-wrong-text = Der Eintrag beim Anbieter ist nicht der, den wir brauchen.
azworkspace-wrong-now = Jetzt
azworkspace-wrong-after = Nach der Änderung
azworkspace-wrong-copy = Neuen Eintrag kopieren
azworkspace-dc-signer-unreachable = Der Signaturdienst hat nicht geantwortet.

## The page for a domain you manage yourself
azworkspace-adv-title = Diese Einträge dort hinzufügen, wo das DNS verwaltet wird
azworkspace-adv-enter = Ich verwalte mein DNS selbst
azworkspace-adv-back = Zurück zum Anbieter
azworkspace-adv-servers = Namensserver: { $servers }
azworkspace-adv-table = Tabelle
azworkspace-adv-zone = Zonendatei
azworkspace-adv-ask = Fragen
azworkspace-adv-ask-zone = Die eigenen Namensserver der Zone
azworkspace-adv-ask-public = Einen öffentlichen Resolver
azworkspace-adv-ask-one = Einen, den ich nenne
azworkspace-adv-one-label = Namensserver
azworkspace-adv-one-placeholder = ns1.beispiel.de
azworkspace-adv-copy-all = Alle kopieren
azworkspace-adv-copy-zone = Zonendatei kopieren
azworkspace-adv-copy-again = Noch einmal kopieren
azworkspace-adv-save = Als Datei speichern
azworkspace-adv-saved = Gespeichert in { $path }
azworkspace-save-failed = Die Datei ließ sich nicht nach { $path } schreiben.
azworkspace-save-no-dialog = Der Dialog zum Speichern hat sich nicht geöffnet: { $why }
azworkspace-save-elsewhere = Die Datei lässt sich nur auf diesem Computer speichern. Wählen Sie einen anderen Ort.
azworkspace-adv-check = Jetzt prüfen
azworkspace-adv-copied = In die Zwischenablage kopiert.
azworkspace-adv-sheet-lines = Die Einträge
azworkspace-adv-sheet-zone = Die Zonendatei
azworkspace-adv-last-look = Letzter Blick { $ago }
azworkspace-adv-answered = { $server } hat geantwortet
azworkspace-adv-silent = { $server } hat nicht geantwortet

## Servers, keys and the code of a server
azworkspace-servers-none = Noch kein Server
azworkspace-server-add = Server hinzufügen
azworkspace-server-add-title = Server hinzufügen
azworkspace-server-name = Name
azworkspace-server-name-placeholder = Mein Mailserver
azworkspace-server-find = In diesem Netzwerk suchen
azworkspace-server-find-none = Kein Server hat geantwortet. Ein Server antwortet, wenn azci darauf läuft und seine Firewall den UDP-Port 47317 durchlässt.
azworkspace-server-find-take = Übernehmen
azworkspace-busy-server-find = Netzwerk wird durchsucht
azworkspace-server-host = Seine Adresse
azworkspace-server-host-placeholder = 203.0.113.10
azworkspace-server-user = Benutzername
azworkspace-server-user-placeholder = root
azworkspace-server-port = Port
azworkspace-server-port-placeholder = 22
azworkspace-server-connect = Verbinden
azworkspace-server-remove = Aus der Liste nehmen
azworkspace-server-installed = Was eingerichtet ist
azworkspace-server-health = Wie es steht
azworkspace-server-works = Funktioniert
azworkspace-server-look = { $count ->
    [one] Eine Sache zum Ansehen
   *[other] { $count } Sachen zum Ansehen
}
azworkspace-server-trouble = Braucht eine Änderung
azworkspace-server-not-looked = Noch nicht angesehen
azworkspace-server-needs-key = Zuerst einen Schlüssel erstellen oder einen einfügen.
azworkspace-server-key-title = Ein Schlüssel, damit diese App hinein darf
azworkspace-server-key-choose = Die App einen Schlüssel erstellen lassen oder den eigenen verwenden.
azworkspace-server-key-ready = Der Schlüssel ist bereit
azworkspace-server-key-share = Dem Server diese öffentliche Hälfte geben.
azworkspace-server-key-put = Diese Hälfte dort eintragen, wo die Server-Firma nach einem Schlüssel fragt.
azworkspace-server-key-kept = Der Schlüssel ist gespeichert. Sein Code ist { $fingerprint }.
azworkspace-server-key-empty = Zuerst den Schlüssel einfügen.
azworkspace-key-make = Schlüssel für mich machen
azworkspace-key-paste = Meinen eigenen Schlüssel nehmen
azworkspace-key-title = Eigener Schlüssel
azworkspace-key-paste-label = Privater Schlüssel
azworkspace-key-paste-placeholder = -----BEGIN OPENSSH PRIVATE KEY-----
azworkspace-key-use = Diesen Schlüssel nehmen
azworkspace-key-copy = Schlüssel kopieren
azworkspace-key-line = { $label } ({ $algorithm })
azworkspace-keys-none = Noch kein Schlüssel
azworkspace-hostkey-title = Ist das der richtige Server?
azworkspace-hostkey-ask = { $host } zeigt diesen Code. Mit dem Code auf der Seite der Server-Firma vergleichen.
azworkspace-hostkey-note = Wenn sie sich unterscheiden, aufhören.
azworkspace-hostkey-yes = Ja, das ist meiner
azworkspace-hostkey-no = Nein, abbrechen
azworkspace-hostkey-changed = Der Fingerabdruck von { $host } hat sich geändert. Erst fortfahren, wenn der Grund bekannt ist.
azworkspace-password-title = Ein Passwort für das Postfach
azworkspace-password-for = Das Passwort von { $address }:
azworkspace-password-once = Es wird nur einmal gezeigt. Es der Person jetzt geben.
azworkspace-password-copy = Passwort kopieren
azworkspace-password-new-ask = Neues Passwort für { $address }? Jede Anmeldung mit dem alten endet.
azworkspace-password-new-all = Auch App-Passwörter, API-Schlüssel und Passkeys beenden
azworkspace-password-new-go = Neues Passwort anlegen
azworkspace-password-made-log = { $address } hat ein neues Passwort.
azworkspace-password-no-mailbox = Auf dem Server gibt es kein Postfach { $address }.
azworkspace-password-ended-sessions = Anmeldungen mit dem alten Passwort: beendet
azworkspace-password-ended-apps = { $count ->
    [one] Ein App-Passwort: beendet
   *[other] { $count } App-Passwörter: beendet
}
azworkspace-password-ended-keys = { $count ->
    [one] Ein API-Schlüssel: beendet
   *[other] { $count } API-Schlüssel: beendet
}
azworkspace-password-ended-passkeys = { $count ->
    [one] Ein Passkey: beendet
   *[other] { $count } Passkeys: beendet
}
azworkspace-password-ended-programs = { $count ->
    [one] Ein angemeldetes Programm: beendet
   *[other] { $count } angemeldete Programme: beendet
}
azworkspace-password-ended-notices = { $count ->
    [one] Hinweise auf neue Mail an ein Gerät: beendet
   *[other] { $count } Geräte mit Hinweisen auf neue Mail: beendet
}
azworkspace-password-kept = { $count ->
    [one] Ein App-Passwort, API-Schlüssel oder Passkey gilt weiter
   *[other] { $count } App-Passwörter, API-Schlüssel und Passkeys gelten weiter
}
azworkspace-password-not-stored = Die Kopie der Mail von { $address } in das Laufwerk hat noch das alte Passwort. Noch einmal ein neues Passwort anlegen.
azworkspace-password-notices-open = Hinweise auf neue Mail an { $address } gehen vielleicht noch an alte Geräte. Noch einmal ein neues Passwort anlegen.
azworkspace-password-programs-open = Als { $address } angemeldete Programme sind vielleicht noch offen. Noch einmal ein neues Passwort anlegen.
azworkspace-password-keys-open = Das alte Passwort, App-Passwörter oder Schlüssel von { $address } gelten vielleicht noch. Noch einmal ein neues Passwort anlegen.
azworkspace-password-rules-on = { $count ->
    [one] Eine Regel von { $address } ist noch an. Sie kann Mail woandershin senden.
   *[other] { $count } Regeln von { $address } sind noch an. Sie können Mail woandershin senden.
}
azworkspace-password-rules-unknown = Die Regeln von { $address } ließen sich nicht lesen. Sie können Mail woandershin senden.
azworkspace-password-unsure = Der Mailserver hat nicht geantwortet. Das alte Passwort von { $address } gilt vielleicht schon nicht mehr. Noch einmal ein neues Passwort anlegen.
azworkspace-password-not-a-mailbox = { $address } ist auf dem Server eine Gruppe, kein Postfach.
azworkspace-password-wait = Es wird gerade ein anderes Passwort angelegt. Danach noch einmal versuchen.
azworkspace-activity-none = Noch ist nichts passiert
azworkspace-role-mail = Mail
azworkspace-role-pages = Webseiten
azworkspace-role-runner = Runner
azworkspace-role-owner = Inhaber
azworkspace-role-admin = Administrator
azworkspace-role-member = Mitglied
azworkspace-role-guest = Gast
azworkspace-step-done = Fertig
azworkspace-step-failed = Angehalten
azworkspace-step-next = Als Nächstes
azworkspace-step-later = Später
azworkspace-step-go = Machen
azworkspace-step-running = Läuft
azworkspace-step-pending = Wartet

## Mail
azworkspace-people-none = Noch niemand. Unten die erste Person hinzufügen.
azworkspace-person-add-title = Person hinzufügen
azworkspace-person-not-open-yet = Die Person bekommt ein Postfach. Diesen Arbeitsbereich können vorerst nur Sie öffnen.
azworkspace-person-needs-domain = Zuerst eine Domain hinzufügen. Die Adresse braucht eine.
azworkspace-person-name = Name
azworkspace-person-name-placeholder = Anna Meyer
azworkspace-person-local = Adresse vor dem @
azworkspace-person-local-placeholder = anna
azworkspace-person-add = Hinzufügen
azworkspace-mailbox-yes = Postfach angelegt
azworkspace-mailbox-no = Postfach noch nicht angelegt
azworkspace-setup-install = Das Mailprogramm auf den Server legen
azworkspace-setup-names = Die Einträge zur Webadresse hinzufügen
azworkspace-setup-certificate = Ein Zertifikat holen
azworkspace-setup-address = Die erste Adresse anlegen

## Settings
azworkspace-services-servers = Server
azworkspace-services-domains = Domains

## Graphs and alerts (the metrics of the administration core)
azworkspace-part-servers = Server
azworkspace-part-mail = Mail
azworkspace-part-drive = Mail in den Speicher
azworkspace-part-domains = Domains
azworkspace-part-pages = Seiten
azworkspace-part-runners = Runner
azworkspace-part-storage = Speicher
azworkspace-part-workspace = Workspace
azworkspace-dash-overview = Übersicht
azworkspace-dash-servers = Server
azworkspace-dash-mail = Mail
azworkspace-dash-drive = Mail in den Speicher
azworkspace-dash-domains = Domains
azworkspace-dash-pages = Seiten
azworkspace-dash-runners = Runner
azworkspace-dash-storage = Speicher
azworkspace-panel-kind-line = Linie
azworkspace-panel-kind-area = Fläche
azworkspace-panel-kind-bar = Balken
azworkspace-panel-kind-gauge = Anzeige
azworkspace-panel-kind-stat = Zahl
azworkspace-panel-kind-state = Statusband
azworkspace-panel-net-in = Empfangen pro Sekunde
azworkspace-panel-net-out = Gesendet pro Sekunde
azworkspace-metric-server-cpu-pct = Prozessorauslastung
azworkspace-metric-server-load-1m = Last, 1 Minute
azworkspace-metric-server-load-5m = Last, 5 Minuten
azworkspace-metric-server-load-15m = Last, 15 Minuten
azworkspace-metric-server-mem-used-pct = Speicher belegt
azworkspace-metric-server-mem-avail-bytes = Speicher verfügbar
azworkspace-metric-server-swap-used-pct = Auslagerung belegt
azworkspace-metric-server-disk-used-pct = Platte belegt
azworkspace-metric-server-disk-inodes-pct = Dateieinträge belegt
azworkspace-metric-server-net-rx-bytes = Netzwerk empfangen
azworkspace-metric-server-net-tx-bytes = Netzwerk gesendet
azworkspace-metric-server-uptime-seconds = Zeit seit dem letzten Start
azworkspace-metric-server-reboot-needed = Neustart nötig
azworkspace-metric-server-units-failed = Ausgefallene Dienste
azworkspace-metric-server-unit-failed = Dienstprobleme
azworkspace-metric-server-journal-errors = Fehler im Protokoll
azworkspace-metric-server-reach-ms = Antwortzeit
azworkspace-metric-server-reach-down = Erreichbarkeit
azworkspace-metric-mail-queue-length = Mail-Warteschlange
azworkspace-metric-mail-port-closed = Geschlossene Mail-Ports
azworkspace-metric-mail-cert-days = Zertifikat: Tage übrig
azworkspace-metric-mail-dns-drift = Abweichende Namenszeilen
azworkspace-metric-mail-delivered-count = Mail in den Speicher geliefert
azworkspace-metric-mail-failed-count = Fehlgeschlagene Mail
azworkspace-metric-mail-rep-rdns-failed = Reverse-Name nicht bestätigt
azworkspace-metric-mail-rep-listed-count = Sperrlisten, die den Server nennen
azworkspace-metric-mail-rep-bounce-percent = Endgültig abgelehnte E-Mails
azworkspace-metric-mail-rep-dmarc-pass-percent = E-Mails, die DMARC bestehen
azworkspace-metric-drive-spool-bytes = Wartende Mail, Größe
azworkspace-metric-drive-spool-files = Wartende Mail, Dateien
azworkspace-metric-drive-unsynced-oldest-seconds = Alter der ältesten wartenden Datei
azworkspace-metric-drive-ack-age-seconds = Zeit seit der letzten Antwort des Speichers
azworkspace-metric-drive-storage-down = Verbindung zum Speicher
azworkspace-metric-drive-failed-files = Fehlgeschlagene Dateien
azworkspace-metric-domain-records-drift = Namenszeilen
azworkspace-metric-domain-records-missing = Fehlende Namenszeilen
azworkspace-metric-domain-expiry-days = Domain: Tage übrig
azworkspace-metric-domain-dns-ms = Dauer der Namensabfrage
azworkspace-metric-pages-down = Erreichbarkeit der Seiten
azworkspace-metric-pages-cert-days = Seitenzertifikat: Tage übrig
azworkspace-metric-pages-requests-minute = Anfragen je Minute
azworkspace-metric-pages-response-ms = Antwortzeit der Seiten
azworkspace-metric-runner-offline = Runner offline
azworkspace-metric-runner-queue-length = Runner-Warteschlange
azworkspace-metric-runner-job-seconds = Dauer der Jobs
azworkspace-metric-runner-job-failed-day = Fehlgeschlagene Jobs in 24 Stunden
azworkspace-metric-storage-used-bytes = Speicher belegt
azworkspace-metric-storage-plan-bytes = Speicher im Tarif
azworkspace-metric-storage-used-pct = Speicher belegt, Anteil
azworkspace-metric-storage-bill-days = Tage bis zur nächsten Rechnung
azworkspace-metric-workspace-members-count = Personen
azworkspace-metric-workspace-servers-count = Server
azworkspace-metric-workspace-domains-count = Domains
azworkspace-alert-server-down = { $server } antwortet nicht.
azworkspace-alert-server-down-name = Server antwortet nicht
azworkspace-alert-disk-85 = Die Platte { $mount } auf { $server } ist zu { $value } voll.
azworkspace-alert-disk-85-name = Platte zu mehr als 85 % voll
azworkspace-alert-disk-95 = Die Platte { $mount } auf { $server } ist fast voll: { $value }.
azworkspace-alert-disk-95-name = Platte zu mehr als 95 % voll
azworkspace-alert-inodes-90 = { $mount } auf { $server } hat { $value } seiner Dateieinträge belegt.
azworkspace-alert-inodes-90-name = Mehr als 90 % der Dateieinträge belegt
azworkspace-alert-mem-90 = { $server } nutzt { $value } seines Speichers.
azworkspace-alert-mem-90-name = Speicher zu mehr als 90 % belegt
azworkspace-alert-cpu-90 = { $server } ist seit einiger Zeit ausgelastet: { $value } des Prozessors.
azworkspace-alert-cpu-90-name = Prozessor längere Zeit über 90 %
azworkspace-alert-unit-failed = Der Dienst { $unit } auf { $server } ist ausgefallen.
azworkspace-alert-unit-failed-name = Ein Dienst ist ausgefallen
azworkspace-alert-reboot-needed = { $server } braucht einen Neustart, um ein Update abzuschließen.
azworkspace-alert-reboot-needed-name = Ein Neustart ist nötig
azworkspace-alert-cert-14 = Das Zertifikat von { $server } läuft in { $value } ab.
azworkspace-alert-cert-14-name = Zertifikat läuft in unter 14 Tagen ab
azworkspace-alert-cert-3 = Das Zertifikat von { $server } läuft sehr bald ab, in { $value }.
azworkspace-alert-cert-3-name = Zertifikat läuft in unter 3 Tagen ab
azworkspace-alert-queue-growing = Die Mail-Warteschlange von { $server } wächst weiter. Jetzt warten { $value } Nachrichten.
azworkspace-alert-queue-growing-name = Die Mail-Warteschlange wächst
azworkspace-alert-port-closed-server = Auf Port { $port } von { $server } lauscht kein Dienst.
azworkspace-alert-port-closed-server-name = Ein Mail-Port ist auf dem Server geschlossen
azworkspace-alert-port-closed-app = Port { $port } von { $server } ist von diesem Computer aus nicht erreichbar.
azworkspace-alert-port-closed-app-name = Ein Mail-Port ist von hier nicht erreichbar
azworkspace-alert-sync-lag-1h = Mail auf { $server } wartet seit { $value } darauf, in den Speicher zu kommen.
azworkspace-alert-sync-lag-1h-name = Mail wartet über eine Stunde auf den Speicher
azworkspace-alert-sync-lag-1d = Mail auf { $server } erreicht den Speicher nicht. Die älteste wartet seit { $value }.
azworkspace-alert-sync-lag-1d-name = Mail wartet über einen Tag auf den Speicher
azworkspace-alert-storage-waiting = { $server } wartet auf den Speicher.
azworkspace-alert-storage-waiting-name = Der Server wartet auf den Speicher
azworkspace-alert-storage-down = { $server } erreicht den Speicher nicht.
azworkspace-alert-storage-down-name = Der Server erreicht den Speicher nicht
azworkspace-alert-failed-files = Einige Dateien auf { $server } konnten nicht im Speicher gesichert werden: { $value }.
azworkspace-alert-failed-files-name = Dateien konnten nicht im Speicher gesichert werden
azworkspace-alert-drift = Die Zeile { $check } von { $domain } ist nicht, wie sie sein soll.
azworkspace-alert-drift-name = Eine Namenszeile weicht ab
azworkspace-alert-drift-required = Die Zeile { $check } von { $domain } fehlt oder ist falsch.
azworkspace-alert-drift-required-name = Eine nötige Namenszeile fehlt oder ist falsch
azworkspace-alert-domain-expiry-30 = { $domain } läuft in { $value } ab. Bald verlängern.
azworkspace-alert-domain-expiry-30-name = Domain läuft in unter 30 Tagen ab
azworkspace-alert-domain-expiry-7 = { $domain } läuft sehr bald ab, in { $value }. Jetzt verlängern.
azworkspace-alert-domain-expiry-7-name = Domain läuft in unter 7 Tagen ab
azworkspace-alert-pages-down = Die Seite { $page } antwortet nicht.
azworkspace-alert-pages-down-name = Eine Seite antwortet nicht
azworkspace-alert-runner-offline = Der Runner { $runner } ist offline.
azworkspace-alert-runner-offline-name = Ein Runner ist offline
azworkspace-alert-custom = { $name }: { $value }. Die Grenze ist { $limit }.
azworkspace-gap-app-only-queue = Die Mail-Warteschlange wird nur gelesen, solange diese App geöffnet ist.
azworkspace-gap-app-only-certificate = Das Zertifikat wird nur gelesen, solange diese App geöffnet ist.
azworkspace-gap-app-only-ports-outside = Die Mail-Ports werden von diesem Computer aus nur geprüft, solange diese App geöffnet ist.
azworkspace-gap-app-only-storage = Die Verbindung zum Speicher wird nur angesehen, solange diese App geöffnet ist.
azworkspace-gap-dns = Die Namen von { $domain } konnten nicht abgefragt werden.
azworkspace-gap-domain-expiry = Das Ablaufdatum von { $domain } ist nicht bekannt.
azworkspace-gap-drive-deliver = Die Zustellung der Mail in den Speicher konnte nicht gelesen werden.
azworkspace-gap-drive-missing = Das Programm für Mail in den Speicher ist nicht auf diesem Server.
azworkspace-gap-drive-upload = Das Hochladen in den Speicher konnte nicht gelesen werden.
azworkspace-gap-mail-cert = Das Ende des Zertifikats konnte nicht gelesen werden.
azworkspace-gap-mail-host = Auf diesem Server ist kein Mail-Server eingerichtet.
azworkspace-gap-mail-queue = Die Mail-Warteschlange konnte nicht gelesen werden.
azworkspace-gap-pages-none = Es sind noch keine Seiten eingerichtet.
azworkspace-gap-runners-none = Es sind noch keine Runner eingerichtet.
azworkspace-gap-storage-none = Diese App kann das Speicherkonto noch nicht lesen.
azworkspace-gap-sampler-missing = Das Verlaufsprogramm ist nicht auf diesem Server. Der Verlauf wird nur gespeichert, solange diese App geöffnet ist.
azworkspace-gap-sampler-old = Das Verlaufsprogramm auf diesem Server ist zu alt. Der Verlauf wird nur gespeichert, solange diese App geöffnet ist.
azworkspace-gap-sampler-none = Der Verlaufs-Timer hat noch nichts geschrieben. Der Verlauf wird nur gespeichert, solange diese App geöffnet ist.
azworkspace-gap-sampler-stale = Der Verlaufs-Timer auf diesem Server ist stehen geblieben. Der Verlauf wird nur gespeichert, solange diese App geöffnet ist.
azworkspace-gap-script-unreadable = Der Server hat geantwortet, aber die Antwort war nicht lesbar (Code { $code }).
azworkspace-gap-source-failed = Beim Lesen ist etwas schiefgegangen.
azworkspace-monitor-name-invalid = Der Name einer Messgröße ist leer, zu lang oder hat ein Zeichen, das nicht erlaubt ist.
azworkspace-monitor-label-key-invalid = Der Name eines Labels ist nicht erlaubt.
azworkspace-monitor-label-too-long = Der Wert eines Labels ist zu lang oder hat ein Steuerzeichen. Die Grenze ist { $max } Bytes.
azworkspace-monitor-too-many-labels = Eine Reihe hat mehr als { $max } Labels.
azworkspace-monitor-too-many-series = Der Verlauf hat das Limit von { $max } Reihen erreicht; neue wurden übersprungen.
azworkspace-monitor-not-finite = Ein ungültiger Zahlenwert wurde übersprungen.
azworkspace-monitor-too-many-lines = Die Antwort wurde auf { $max } Linien gekürzt.
azworkspace-monitor-too-many-points = Der Schritt wurde erhöht, damit eine Linie höchstens { $max } Punkte hat.
azworkspace-monitor-file-too-big = Die Verlaufsdatei ist größer als { $max } Bytes und wurde nicht gelesen.
azworkspace-monitor-file-broken = Die Verlaufsdatei ist beschädigt. Die Datei wurde beiseitegelegt und eine neue begonnen.
azworkspace-monitor-file-tail = Das Ende der Verlaufsdatei war beschädigt und wurde abgeschnitten.
azworkspace-monitor-file-newer = Die Verlaufsdatei stammt aus einer neueren Version dieser App. Die Datei blieb unberührt.
azworkspace-monitor-line-skipped = Eine unlesbare Zeile im Verlauf wurde übersprungen.
azworkspace-monitor-io = Die Verlaufsdatei konnte nicht gelesen oder geschrieben werden.
azworkspace-monitor-import-invalid = Diese Datei ist kein Dashboard dieser App.
azworkspace-monitor-import-newer = Dieses Dashboard stammt aus einer neueren Version dieser App.
azworkspace-monitor-import-too-big = Diese Datei ist größer als { $max } KiB und wurde nicht gelesen.
azworkspace-monitor-limit-dashboards = Höchstens { $max } eigene Dashboards möglich.
azworkspace-monitor-limit-filters = Ein Panel kann höchstens { $max } Filter haben.
azworkspace-monitor-limit-panels-row = Eine Zeile kann höchstens { $max } Panels enthalten.
azworkspace-monitor-limit-panels = Ein Dashboard kann höchstens { $max } Panels enthalten.
azworkspace-monitor-limit-rows = Ein Dashboard kann höchstens { $max } Zeilen enthalten.
azworkspace-monitor-limit-silences = Höchstens { $max } Stummschaltungen gleichzeitig möglich.
azworkspace-monitor-limit-thresholds = Ein Panel kann höchstens { $max } Schwellen haben.
azworkspace-monitor-limit-title = Ein Titel kann höchstens { $max } Zeichen haben.
azworkspace-monitor-metric-invalid = Das ist nicht der Name einer Messgröße.
azworkspace-monitor-no-dashboard = Dieses Dashboard gibt es nicht.
azworkspace-monitor-no-panel = Dieses Panel gibt es nicht.
azworkspace-monitor-shipped = Ein Dashboard, das mit der App kommt, lässt sich nicht ändern. Zuerst duplizieren.
azworkspace-monitor-title-empty = Einen Titel eingeben
azworkspace-monitor-limit-rules = Höchstens { $max } eigene Regeln möglich.
azworkspace-monitor-no-rule = Diese Regel gibt es nicht, oder sie gehört zur App.
azworkspace-monitor-rule-counter = Dieser Wert wächst nur. Eine Regel kann fragen, um wie viel er steigt.
azworkspace-monitor-rule-filter = Der Filter nennt ein Merkmal, das kein Messwert haben kann.
azworkspace-monitor-rule-long = Die Minutenwerte werden nicht so lange behalten. Höchstens { $hours } Stunden.
azworkspace-monitor-rule-state = „Ansehen“ oder „defekt“ wählen.
azworkspace-monitor-rule-value = Diesen Wert hat dieser Messwert nie.
azworkspace-monitor-rule-window = Die Minuten fehlen, in denen der Wert steigt.

## Die Tabs Diagramme und Warnungen
azworkspace-view-graphs = Diagramme
azworkspace-view-alerts = Warnungen
azworkspace-range-1h = 1 Stunde
azworkspace-range-6h = 6 Stunden
azworkspace-range-24h = 24 Stunden
azworkspace-range-7d = 7 Tage
azworkspace-range-30d = 30 Tage
azworkspace-range-1y = 1 Jahr
azworkspace-agg-avg = Mittelwert
azworkspace-agg-min = Niedrigster
azworkspace-agg-max = Höchster
azworkspace-agg-sum = Summe
azworkspace-agg-rate = Rate pro Sekunde
azworkspace-agg-last = Letzter Wert
azworkspace-graphs-new = Neues Dashboard
azworkspace-graphs-new-title = Dashboard { $number }
azworkspace-graphs-copy-title = Kopie von { $name }
azworkspace-graphs-import = Dashboard importieren
azworkspace-graphs-import-apply = Importieren
azworkspace-graphs-import-placeholder = JSON hier einfügen
azworkspace-graphs-imported = Das Dashboard wurde importiert.
azworkspace-graphs-refresh = Jetzt ansehen
azworkspace-graphs-auto = Aktualisieren alle
azworkspace-graphs-auto-off = Aus
azworkspace-graphs-auto-seconds = { $count } s
azworkspace-graphs-auto-minutes = { $count } Min.
azworkspace-graphs-add-panel = Panel hinzufügen
azworkspace-graphs-edit = Bearbeiten
azworkspace-graphs-duplicate = Duplizieren
azworkspace-graphs-delete = Löschen
azworkspace-graphs-rename = Umbenennen
azworkspace-graphs-save = Speichern
azworkspace-graphs-cancel = Abbrechen
azworkspace-graphs-copied = Kopiert
azworkspace-graphs-export = Als JSON exportieren
azworkspace-graphs-export-dashboard = Dashboard als JSON
azworkspace-graphs-export-csv = Werte als CSV
azworkspace-graphs-csv = Werte als CSV
azworkspace-graphs-csv-cut = Die Datei wurde auf { $rows } Zeilen gekürzt.
azworkspace-graphs-move-left = Nach links
azworkspace-graphs-move-right = Nach rechts
azworkspace-graphs-move-up = Nach oben
azworkspace-graphs-move-down = Nach unten
azworkspace-graphs-editor-add = Ein Panel hinzufügen
azworkspace-graphs-editor-edit = Das Panel ändern
azworkspace-graphs-field-title = Titel
azworkspace-graphs-field-metric = Anzuzeigender Wert
azworkspace-graphs-field-kind = Art des Diagramms
azworkspace-graphs-field-agg = Wie Werte zusammengefasst werden
azworkspace-graphs-field-by = Linien
azworkspace-graphs-field-warn = Braucht einen Blick bei
azworkspace-graphs-field-fail = Braucht eine Änderung bei
azworkspace-graphs-field-direction = Ein Grenzwert ist überschritten, wenn der Wert
azworkspace-graphs-limit-above = über dem Grenzwert liegt
azworkspace-graphs-limit-below = unter dem Grenzwert liegt
azworkspace-graphs-limit-above-name = { $level }: über { $value }
azworkspace-graphs-limit-below-name = { $level }: unter { $value }
azworkspace-graphs-by-every = Eine Linie je Reihe
azworkspace-graphs-by-one = Eine Linie für alle
azworkspace-graphs-by-label = Eine Linie je { $label }
azworkspace-graphs-gaps = Was fehlt
azworkspace-graphs-no-data = Noch keine Daten
azworkspace-graphs-no-data-invented = Beispieldaten (kein aktiver Server verbunden).
azworkspace-graphs-no-panels = Dieses Dashboard hat noch keine Panels. Eines hinzufügen.
azworkspace-graphs-picked = { $name }: { $value } um { $time }
azworkspace-graphs-as-of = Gemessen { $ago }
azworkspace-graphs-more-series = { $count ->
    [one] Eine weitere Linie wird nicht gezeichnet.
   *[other] { $count } weitere Linien werden nicht gezeichnet.
}
azworkspace-graphs-history-note = Zeiten sind in UTC.
azworkspace-monitor-install = Verlaufs-Timer installieren
azworkspace-monitor-installing = Installiere den Timer ...
azworkspace-monitor-installed = Der Verlaufs-Timer läuft. Er schreibt jede Minute einen Wert, auch wenn diese App geschlossen ist.
azworkspace-monitor-install-needs-key = Zuerst einen Schlüssel hinzufügen und den Fingerabdruck des Servers bestätigen.
azworkspace-monitor-install-no-program = Das Programm für die Post in den Speicher ist noch nicht auf diesem Server. Zuerst die Post einrichten.
azworkspace-monitor-install-old-program = Das Programm auf diesem Server ist für den Verlauf zu alt. Zuerst aktualisieren.
azworkspace-monitor-install-failed = Der Verlaufs-Timer konnte nicht auf den Server gelegt werden (Code { $code }).
azworkspace-monitor-threshold-invalid = Ein Grenzwert muss eine Zahl sein.
azworkspace-monitor-rule-when = { $metric } { $op } { $value }
azworkspace-monitor-rule-rises = { $metric } steigt um { $value } innerhalb von { $minutes } Minuten
azworkspace-monitor-rule-for = { $minutes ->
    [one] eine Minute lang
   *[other] { $minutes } Minuten lang
}
azworkspace-alerts-none = Im Moment meldet sich nichts
azworkspace-alerts-count = { $count ->
    [one] Eine Warnung ist aktiv.
   *[other] { $count } Warnungen sind aktiv.
}
azworkspace-alerts-firing = Jetzt aktiv
azworkspace-alerts-quiet = Alle Regeln sind ruhig.
azworkspace-alerts-since = Begann { $ago }.
azworkspace-alerts-seen = Als gesehen markiert.
azworkspace-alerts-silenced = Es ist stumm geschaltet.
azworkspace-alerts-ack = Gesehen
azworkspace-alerts-silence-hour = Eine Stunde stumm
azworkspace-alerts-silence-day = Einen Tag stumm
azworkspace-alerts-silences = Stumm geschaltet
azworkspace-alerts-silence-line = { $rule } ist stumm geschaltet bis { $until }.
azworkspace-alerts-every-rule = Jede Regel
azworkspace-alerts-unsilence = Stummschaltung beenden
azworkspace-alerts-rules = Regeln
azworkspace-alerts-turn-off = Ausschalten
azworkspace-alerts-turn-on = Einschalten
azworkspace-alerts-look = Braucht einen Blick
azworkspace-alerts-broken = Braucht eine Änderung
azworkspace-alerts-history = Verlauf
azworkspace-alerts-history-none = Es hat sich noch nichts gemeldet.
azworkspace-alerts-did-fire = hat sich gemeldet
azworkspace-alerts-did-resolve = behoben
azworkspace-alerts-did-ack = wurde als gesehen markiert
azworkspace-alerts-did-silence = wurde stumm geschaltet

## The first setup
azworkspace-ob-step = Schritt { $n } von { $of }
azworkspace-ob-back = Zurück
azworkspace-ob-next = Weiter
azworkspace-ob-begin = Los geht's
azworkspace-ob-finish = Übersicht öffnen
azworkspace-busy-install = Mailprogramm wird eingerichtet
azworkspace-busy-health = Mailprogramm auf dem Server wird geprüft
azworkspace-ob-install-needed = Zuerst einrichten.
azworkspace-ob-install-needs-server = Der Server braucht zuerst seinen Schlüssel und seinen Code. Zu den Schritten davor zurückgehen.
azworkspace-health-not-looked = Noch nicht angesehen.
azworkspace-health-looked = Letzter Blick { $ago }
azworkspace-health-state-done = Wie gewünscht
azworkspace-health-state-kept = Anders, und so behalten
azworkspace-health-state-needed = Noch nicht gemacht
azworkspace-health-state-differs = Anders, als Azlin es schreibt
azworkspace-ob-skip-storage = Speicher überspringen
azworkspace-ob-stop = Jetzt pausieren
azworkspace-ob-continue = Weitermachen
azworkspace-ob-again = Neu beginnen
azworkspace-ob-back-title = Einrichtung fortsetzen
azworkspace-ob-back-lead = Bei Schritt { $page } pausiert
azworkspace-ob-chapter-start = Start
azworkspace-ob-chapter-storage = Speicher
azworkspace-ob-chapter-address = Adresse
azworkspace-ob-chapter-server = Server
azworkspace-ob-chapter-setup = Einrichten
azworkspace-ob-chapter-connect = Verbinden
azworkspace-ob-chapter-first = Erste Mail
azworkspace-ob-welcome-title = Mail auf der eigenen Adresse
azworkspace-ob-welcome-lead = Mail auf der eigenen Adresse betreiben. Etwa 20 Minuten.
azworkspace-ob-goal-title = Was möchten Sie tun?
azworkspace-ob-goal-mail = Mail auf meiner eigenen Adresse
azworkspace-ob-goal-look = Nur umsehen
azworkspace-ob-goal-needed = Eines wählen, um weiterzumachen.
azworkspace-ob-storage-title = Mail-Sicherung
azworkspace-ob-storage-lead = Eine verschlüsselte Kopie der Mail im Azlin-Speicher halten.
azworkspace-ob-address-title = Wer kümmert sich um die Domain?
azworkspace-ob-quick-address = Nachsehen
azworkspace-ob-quick-running = Schaue nach ...
azworkspace-ob-quick-address-empty = Zuerst die Webadresse eingeben.
azworkspace-ob-quick-address-found = Gefunden
azworkspace-ob-quick-address-provider = Gefunden. Das DNS liegt bei { $provider }.
azworkspace-ob-question-label = Kurze Frage
azworkspace-ob-question-storage = Wenn Sie das überspringen, wo liegen Ihre Mails?
azworkspace-ob-question-storage-a1 = Nur auf meinem Server
azworkspace-ob-question-storage-a2 = Nirgends
azworkspace-ob-question-storage-right = Richtig
azworkspace-ob-question-storage-wrong = Nicht ganz. Ohne Speicher liegt die Mail nur auf dem Server.
azworkspace-ob-question-address = Welcher Teil von ben@shop.example ist die Webadresse?
azworkspace-ob-question-address-a1 = shop.example
azworkspace-ob-question-address-a2 = ben
azworkspace-ob-question-address-right = Richtig
azworkspace-ob-question-address-wrong = Nicht ganz. Die Webadresse ist der Teil nach dem @, hier shop.example.
azworkspace-ob-question-key = Ist die öffentliche Hälfte ein Geheimnis?
azworkspace-ob-question-key-a1 = Nein, man darf sie weitergeben
azworkspace-ob-question-key-a2 = Ja, sie bleibt versteckt
azworkspace-ob-question-key-right = Richtig. Nur die andere Hälfte ist geheim.
azworkspace-ob-question-key-wrong = Nicht ganz. Die öffentliche Hälfte darf man weitergeben. Nur die andere Hälfte ist geheim.
azworkspace-ob-server-title = Server hinzufügen
azworkspace-ob-key-title = Diese App mit einem Schlüssel hineinlassen
azworkspace-ob-key-lead = Dem Server die öffentliche Hälfte des Schlüssels geben.
azworkspace-ob-fingerprint-title = Ist das der richtige Server?
azworkspace-ob-fingerprint-lead = Den Code mit dem auf der Seite der Server-Firma vergleichen.
azworkspace-ob-fingerprint-wait = Code des Servers wird gelesen
azworkspace-ob-hostcheck-title = Server wird geprüft
azworkspace-ob-hostcheck-wait = Server wird gefragt
azworkspace-ob-install-title = Mailprogramm wird eingerichtet
azworkspace-ob-install-lead = Dieses Fenster offen lassen.
azworkspace-ob-install-go = Jetzt einrichten
azworkspace-ob-dns-title = Die Einträge zur Webadresse hinzufügen
azworkspace-ob-dns-lead = Diese Einträge beim DNS-Anbieter anlegen.
azworkspace-ob-dns-none = Zuerst bei Schritt 4 die Webadresse eingeben.
azworkspace-ob-waiting-title = Warten auf das Internet
azworkspace-ob-waiting-lead = DNS braucht ein paar Minuten.
azworkspace-ob-waiting-tally = { $found } von { $all } Einträgen sind da.
azworkspace-ob-first-title = Erste Adresse anlegen
azworkspace-ob-first-label = Adresse
azworkspace-ob-first-placeholder = anna
azworkspace-ob-done-title = Einrichtung abgeschlossen
azworkspace-ob-done-text = Mail für { $domain } ist auf dem Server eingerichtet.
# Wer verwaltet Ihre Domain (Voreinstellungen)
azworkspace-choice-title = Wer verwaltet die Domain?
azworkspace-choice-native-reason = Alles bleibt direkt in dieser App.
azworkspace-choice-no-domain = Ich habe noch keine Domain
azworkspace-choice-do-not-know = Ich weiß es nicht
azworkspace-choice-manage-myself = Ich verwalte mein DNS selbst
azworkspace-preset-cloudflare-where = DNS, Einträge, Eintrag hinzufügen.
azworkspace-preset-cloudflare-trap = Mail-Einträge müssen „Nur DNS“ sein. Für sie nie die orange Wolke einschalten.
azworkspace-preset-godaddy-where = Domain Portfolio, die Domain, DNS, Add New Record.
azworkspace-preset-godaddy-trap = Eine Domain mit Domain Protection verlangt weitere Identitätsprüfungen, bevor sie sich ändern lässt.
azworkspace-preset-namecheap-where = Domain List, Manage, Advanced DNS.
azworkspace-preset-namecheap-trap = Der Mail-Eintrag steht unter „Mail Settings“ und braucht „Custom MX“. Email Forwarding sperrt den Mail-Eintrag.
azworkspace-preset-porkbun-where = Domain Management, Details, DNS Records.
azworkspace-preset-porkbun-trap = Ein ALIAS-Eintrag zum Parken und ein „*“-Eintrag auf pixie.porkbun.com verhindern neue Einträge. Zuerst löschen.
azworkspace-preset-gandi-where = Die Domain, DNS Records, Add.
azworkspace-preset-gandi-trap = Die kürzeste Lebensdauer (TTL) ist 300 Sekunden.
azworkspace-preset-ionos-where = Domains & SSL, das Zahnrad, DNS, Eintrag hinzufügen.
azworkspace-preset-ionos-trap = IONOS kann auf einem virtuellen Server den Mail-Port 25 sperren.
azworkspace-preset-hetzner-where = Console, das Projekt, DNS, die Zone, Hinzufügen.
azworkspace-preset-hetzner-trap = Bei neuen Konten sind auf Cloud-Servern die Mail-Ports 25 und 465 geschlossen. Ein Mail-Ziel mit einem Punkt beenden.
azworkspace-preset-ovh-where = Web Cloud, Domainnamen, die DNS-Zone, Eintrag hinzufügen.
azworkspace-preset-ovh-trap = Auf Servern der Public Cloud kann der Mail-Port 25 geschlossen sein.
azworkspace-preset-squarespace-where = Domains, die Domain, DNS, der Stift. Das gilt auch für Domains, die von Google Domains kamen.
azworkspace-preset-squarespace-trap = Änderungen brauchen 24 bis 48 Stunden. Den alten Mail-Eintrag erst löschen, wenn die Login-E-Mail geändert ist.
azworkspace-preset-strato-where = Kunden-Login, Domains, Domainverwaltung, das Zahnrad, DNS.
azworkspace-preset-strato-trap = Der Mail-Eintrag braucht „Eigener Mailserver“. Sein Ziel braucht einen Punkt am Ende und einen eigenen Adress-Eintrag.
azworkspace-preset-inwx-where = Bei INWX die DNS-Seite der Domain öffnen und die Einträge dort anlegen.
azworkspace-preset-hostinger-where = Domain portfolio, Manage, DNS.
azworkspace-preset-hostinger-trap = Der Zonen-Editor funktioniert nur, wenn die Domain die Name-Server von Hostinger nutzt.
azworkspace-preset-epik-where = Die Domain, Manage, DNS-Einträge, Eintrag hinzufügen.
# Was die App über eine Domain herausfindet
azworkspace-facts-same = Die Domain liegt bei { $host }.
azworkspace-facts-both = Die Domain wurde bei { $seller } gekauft. Das DNS liegt bei { $host }.
azworkspace-facts-host-only = Das DNS der Domain liegt bei { $host }.
azworkspace-facts-unknown-with-seller = Die Domain wurde bei { $seller } gekauft. Nameserver: { $servers } (unbekannter DNS-Anbieter).
azworkspace-facts-unknown = Nameserver dieser Domain: { $servers } (unbekannter DNS-Anbieter).
azworkspace-facts-seller-only = Die Domain wurde bei { $seller } gekauft. Wir konnten nicht feststellen, wer ihr DNS verwaltet.
azworkspace-facts-nothing = Für { $domain } haben wir keine Name-Server gefunden. Ist der Name richtig geschrieben?
azworkspace-avail-taken = { $name } ist vergeben
azworkspace-avail-free = { $name } scheint frei zu sein. Verfügbarkeit und Preis bestätigt der Anbieter.
azworkspace-avail-cannot-tell = Verfügbarkeit von { $name } nicht prüfbar. Direkt beim Anbieter nachsehen.
azworkspace-avail-leaving = Die Registry meldet, dass dieser Name gesperrt ist oder bald gelöscht wird.
azworkspace-avail-no-service = Für diese Endung gibt es keine öffentliche Abfrage. Die Seite des Verkäufers kann es sagen.
azworkspace-wait-ask-yours = { $domain } wurde { $year } registriert. Gehört diese Domain Ihnen?
azworkspace-wait-ask-yours-no-year = { $domain } wurde bereits früher registriert. Gehört diese Domain Ihnen?
azworkspace-wait-registered-no-dns = { $domain } ist registriert. Die Name-Server sind noch nicht da.
azworkspace-wait-not-yet = { $domain } ist noch nicht registriert. Wir schauen bald wieder nach.
azworkspace-wait-appeared-at = Die Domain liegt jetzt bei { $host }. Mit { $host } weitermachen?
azworkspace-wait-appeared-unknown = Die Domain hat jetzt Name-Server: { $servers }. Wir kennen diesen Anbieter nicht. Die Einträge lassen sich selbst kopieren.
azworkspace-rdap-url-refused = Die Adresse des Registry-Dienstes ist nicht erlaubt. Erlaubt ist nur https.
azworkspace-rdap-unreachable = Der Registry-Dienst ist nicht erreichbar.
azworkspace-rdap-rate-limited = Der Registry-Dienst bittet, { $seconds } Sekunden zu warten.
azworkspace-rdap-status = Der Registry-Dienst hat mit dem Status { $status } geantwortet.
azworkspace-rdap-answer-unreadable = Die Antwort des Registry-Dienstes konnte nicht gelesen werden.
azworkspace-rdap-bootstrap-unreadable = Die Liste der Registry-Dienste konnte nicht gelesen werden.
# Erweitert: Ich verwalte mein DNS selbst
azworkspace-adv-state-waiting = Noch nicht geprüft
azworkspace-adv-state-found = Vorhanden
azworkspace-adv-state-missing = Noch nicht vorhanden
azworkspace-adv-state-wrong = Es gibt einen anderen Eintrag: { $found }
azworkspace-adv-state-could-not-ask = Nicht abfragbar
azworkspace-adv-state-needs-change = Braucht eine Änderung
azworkspace-adv-ptr-set-at-server-company = Wird bei der Server-Firma gesetzt
azworkspace-adv-ptr-wrong = Die Server-Firma hat einen anderen Namen: { $found }
azworkspace-adv-summary = { $found } von { $total } Einträgen sind vorhanden
azworkspace-adv-zone-hint = Die Seriennummer der Zone erhöhen und sie neu laden.
azworkspace-adv-servers-capped = Es werden höchstens { $max } Server benutzt.
azworkspace-adv-server-invalid = „{ $text }“ ist nicht die Adresse eines Name-Servers.
azworkspace-zone-no-servers = Die Zone { $zone } hat keinen Name-Server, den wir abfragen können.
azworkspace-zone-not-delegated = Die Zone { $zone } ist noch nicht delegiert. Einen Server mit seiner Adresse nennen.
azworkspace-zone-server-no-address = Der Name-Server { $host } hat keine Adresse.
azworkspace-zone-ask-failed = Die Abfrage dieses Servers ist fehlgeschlagen.
# Die Upgrade-Karte (nur lesen)
azworkspace-upgrade-url-refused = Die Adresse der Liste neuer Versionen ist nicht erlaubt. Erlaubt ist nur https.
azworkspace-upgrade-offline = Die Liste neuer Versionen ist nicht erreichbar. Gezeigt wird die letzte Antwort.
azworkspace-upgrade-unreadable = Die Liste neuer Versionen konnte nicht gelesen werden.
azworkspace-upgrade-rate-limited = Die Liste neuer Versionen bittet uns zu warten. Gezeigt wird die letzte Antwort.
azworkspace-upgrade-status = Die Liste neuer Versionen hat mit dem Status { $status } geantwortet.
azworkspace-upgrade-available = Stalwart { $installed } ist installiert. { $newest } ist verfügbar.
azworkspace-upgrade-current = Stalwart { $installed } ist installiert. Das ist die Version, die Azlin installiert.
azworkspace-upgrade-ahead = Stalwart { $installed } ist installiert. Das ist neuer als die Version, die Azlin installiert.
azworkspace-upgrade-newest-unknown = Stalwart { $installed } ist installiert. Die neueste Version haben wir noch nicht abgefragt.
azworkspace-upgrade-installed-unknown = Wir konnten die installierte Version von Stalwart nicht lesen.
azworkspace-upgrade-untested = Azlin hat Versionen bis { $tested } getestet. Die neueste ist noch nicht getestet.
azworkspace-upgrade-security = Sicherheitsupdate: { $newest } schließt { $count ->
    [one] eine bekannte Lücke
   *[other] { $count } bekannte Lücken
} in { $installed }.
azworkspace-upgrade-list-bad = Die Liste der geprüften Versionen ist nicht lesbar (Zeile { $line }).
azworkspace-upgrade-list-old = Die Liste der geprüften Versionen ist zu alt, oder die Uhr dieses Computers geht falsch.
azworkspace-upgrade-program = { $name } { $version } ist installiert.
azworkspace-upgrade-program-missing = { $name } ist nicht installiert.
azworkspace-upgrade-updates-none = Das System ist auf dem neuesten Stand.
azworkspace-upgrade-updates = Wartende Updates: { $total }. Davon für die Sicherheit: { $security }.
azworkspace-upgrade-updates-unknown = Wir können nicht sagen, welche System-Updates warten.
azworkspace-upgrade-restart-needed = Ein Neustart ist nötig.
azworkspace-upgrade-cert-days = Das Zertifikat ist noch { $days } Tage gültig.
azworkspace-upgrade-cert-expired = Das Zertifikat ist abgelaufen.
azworkspace-upgrade-cert-renews = Erneuert sich automatisch
# Auf welchem Weg die DNS-Einträge geschrieben werden
azworkspace-path-why-own-servers = Die Domain nutzt eigene Name-Server.
azworkspace-path-own = { $count } Einträge in die Zone kopieren. Azlin prüft jeden an den eigenen Namensservern.
azworkspace-path-native = Azlin ändert die DNS-Einträge bei { $provider } mit dem Schlüssel.
azworkspace-path-one-click = { $provider } öffnet eine Seite, die die Einträge zeigt und die Freigabe verlangt.
azworkspace-path-calm = { $count } Einträge zu { $provider } kopieren. Azlin prüft jeden.
azworkspace-path-calm-unknown = { $count } Einträge zum DNS-Anbieter kopieren. Azlin prüft jeden.
azworkspace-copy-name = Namen kopieren
azworkspace-copy-value = Wert kopieren
azworkspace-adv-copy-line = Den Eintrag kopieren
azworkspace-adv-check-title = Jetzt prüfen
azworkspace-adv-server-found = { $server } hat geantwortet: { $found } von { $total } Einträgen stimmen
azworkspace-adv-not-green = Noch nicht grün
azworkspace-adv-silent-note = Azlin fragt alle 30 Sekunden erneut.
azworkspace-adv-check-again = Noch einmal prüfen
azworkspace-adv-back-to-lines = Zurück zu den Einträgen
# Seite 4: wer sich um Ihre Domain kümmert, ein gewünschter Name, das Warten darauf
azworkspace-pick-picked = Azlin hat { $host } gewählt
azworkspace-pick-continue-with = Weiter mit { $host }
azworkspace-pick-native-next = Weiter: das Konto bei { $host } verbinden.
azworkspace-pick-rows-next = Weiter: die Einträge bei { $host } anlegen. Azlin prüft jeden.
azworkspace-pick-advanced-next = Weiter: die Einträge selbst anlegen. Azlin prüft jeden.
azworkspace-pick-show-lines = Die Einträge zeigen
azworkspace-pick-need-name = Zuerst einen Namen kaufen. Azlin wartet hier darauf.
azworkspace-pick-need-wait = Azlin wartet auf den Namen.
azworkspace-name-title = Möchten Sie eine neue Domain?
azworkspace-name-field = Ein Wunschname
azworkspace-name-placeholder = meine-post.org
azworkspace-name-check = Prüfen
azworkspace-name-empty = Zuerst einen Namen eingeben.
azworkspace-name-looks-free = Sieht frei aus
azworkspace-name-taken = Vergeben
azworkspace-name-cannot-tell = Unklar
azworkspace-name-buy-title = Woanders kaufen
azworkspace-name-copy = Namen kopieren
azworkspace-name-bought = Ich habe ihn gekauft
azworkspace-name-back = Zurück zur Liste
azworkspace-wait-title = Warten auf { $name }
azworkspace-wait-lead = Azlin prüft alle 30 Sekunden auf die Domain.
azworkspace-wait-look = Jetzt nachsehen
azworkspace-wait-yes = Ja, er gehört mir
azworkspace-wait-no = Nein, er gehört mir nicht
# Die Einträge bei Cloudflare, geschrieben mit einem Schlüssel, den der Benutzer einfügt
azworkspace-cf-title = Einträge bei { $host } hinzufügen
azworkspace-cf-lead = Ein Cloudflare-Token einfügen, das das DNS dieser Domain ändern darf.
azworkspace-cf-where = Bei Cloudflare: My Profile, API Tokens, Create token, die Vorlage "Edit zone DNS", nur diese Domain. Den Schlüssel kopieren und hier einfügen.
azworkspace-cf-key = Schlüssel von Cloudflare
azworkspace-cf-key-placeholder = Schlüssel hier einfügen
azworkspace-cf-token-shape = Das sieht nicht nach einem Schlüssel aus. Ihn noch einmal von Cloudflare kopieren, ohne Leerzeichen.
azworkspace-cf-check = Schlüssel prüfen
azworkspace-cf-write = Einträge hinzufügen
azworkspace-cf-no-company = Es ist nicht bekannt, welche Firma die Namen von { $domain } führt.
azworkspace-cf-need-check = Zuerst den Schlüssel prüfen.
azworkspace-cf-forget = Schlüssel wegnehmen
azworkspace-cf-parts = In dieser Reihenfolge, mit einem Leerzeichen dazwischen: { $names }
azworkspace-cf-ready = Der Schlüssel funktioniert. { $domain } liegt bei Cloudflare, im Konto { $account }. { $count } Einträge werden hinzugefügt.
azworkspace-cf-ready-plain = Der Schlüssel funktioniert. { $domain } liegt bei { $host }. { $count } Einträge werden hinzugefügt.
azworkspace-cf-done = { $created } Einträge hinzugefügt, { $kept } waren schon richtig.
azworkspace-cf-replaced = { $count } eigene Einträge wurden ersetzt: { $names }
azworkspace-cf-conflicts = { $count ->
    [one] Ein eigener Eintrag ist im Weg und wurde nicht angefasst: { $names }
   *[other] { $count } eigene Einträge sind im Weg und wurden nicht angefasst: { $names }
}
azworkspace-cf-replace = Ersetzen
azworkspace-cf-replace-note = Ersetzen entfernt den vorhandenen Eintrag.
azworkspace-busy-cf = Cloudflare wird gefragt
azworkspace-busy-company = { $host } wird gefragt

## Der Reiter Versionen der Server (nur lesen)
azworkspace-view-versions = Versionen
azworkspace-ago-days = { $count ->
    [one] vor einem Tag
   *[other] vor { $count } Tagen
}
azworkspace-versions-mail = Mail-Programm (Stalwart)
azworkspace-versions-sync = Abgleich-Programm (azdrive)
azworkspace-versions-system = Betriebssystem
azworkspace-versions-cert = Zertifikat
azworkspace-versions-released = Erschienen { $date }
azworkspace-versions-changed = Was sich geändert hat
azworkspace-versions-read-first = Zuerst die Hinweise lesen: Diese Version braucht vielleicht eine Migration.
azworkspace-versions-last-checked = Zuletzt geprüft { $ago }
azworkspace-versions-never = Nach der neuesten Version wurde noch nicht gesucht.
azworkspace-versions-not-looked = Noch nicht angesehen. „Jetzt prüfen“ drücken.
azworkspace-versions-facts-failed = Wir konnten die Versionen auf dem Server nicht lesen.
azworkspace-versions-command = Um das System manuell zu aktualisieren, auf dem Server Folgendes ausführen:
azworkspace-versions-no-key = Dieser Server hat noch keinen Schlüssel. Wir können ihn nicht ansehen.
azworkspace-busy-versions = Versionen werden gelesen

## Postfächer, Korrekturen und das Zertifikat
azworkspace-busy-mailbox = Postfach wird auf dem Server angelegt
azworkspace-busy-password = Neues Passwort wird auf dem Server angelegt
azworkspace-busy-fix = Wird auf dem Server korrigiert
azworkspace-fix-not-here = Diese Korrektur wird nicht von hier aus gemacht.
azworkspace-fix-needs-key = Der Server braucht zuerst seinen Schlüssel und seinen Code. Beides auf der Seite Server hinzufügen.
azworkspace-fix-done-restart = Das Mail-Programm wurde neu gestartet.
azworkspace-fix-done-open-ports = Die benötigten Server-Ports sind offen.
azworkspace-fix-done-certificate = Zertifikat angefordert. Das dauert ein bis zwei Minuten.
azworkspace-mailbox-needs-server = Es gibt noch keinen Server, auf dem das Postfach angelegt werden kann. Zuerst den Server einrichten.
azworkspace-mailbox-no-password = Der Server hat das Postfach von { $address } angelegt, aber das Passwort nicht genannt. Das Postfach noch einmal anlegen, um ein neues zu bekommen.
azworkspace-mailbox-made-log = Das Postfach von { $address } wurde angelegt.
azworkspace-mailbox-make = Postfach anlegen
azworkspace-mailbox-new-password = Neues Passwort
azworkspace-cert-title = Das Zertifikat
azworkspace-cert-lead = Der Server fordert ein Zertifikat an, sobald die Einträge da sind.
azworkspace-cert-wait-lines = Die Einträge sind noch nicht alle da. Das Zertifikat kommt danach, weil die Stelle zuerst die Namen nachschlägt.
azworkspace-cert-asked = Der Server fragt gerade nach dem Zertifikat. Das dauert ein bis zwei Minuten. Danach noch einmal nachsehen.
azworkspace-cert-get = Zertifikat holen
azworkspace-cert-look = Noch einmal ansehen
azworkspace-ob-waiting-needed = Die ersten Einträge sind noch nicht da.
azworkspace-ob-first-empty = Zuerst den Teil der Adresse vor dem @ tippen.
azworkspace-ob-first-preview = Die Adresse wird { $address } sein.
azworkspace-ob-first-password = Der Server legt das Passwort fest. Es wird einmal gezeigt. Es der Person sofort weitergeben.
azworkspace-ob-signin-title = Mit einer Mail-App anmelden
azworkspace-ob-signin-lead = Diese Angaben in eine Mail-App eintragen.
azworkspace-ob-signin-user = Benutzername
azworkspace-ob-signin-server = Mail-Server
azworkspace-ob-signin-imap = Port für eingehende Mails (IMAP)
azworkspace-ob-signin-smtp = Port für ausgehende Mails (SMTP)
azworkspace-ob-signin-password = Das Passwort ist das, das einmal gezeigt wurde. Ist es verloren, unter Mail ein neues anlegen.

## Mail im Speicher sichern (der Reiter Abgleich unter Mail)
azworkspace-view-sync = Abgleich
azworkspace-busy-sync = Kopie der E-Mails wird geprüft
azworkspace-busy-sync-write = Server wird informiert
azworkspace-sync-saved = Der Server hat die neue Regel.
azworkspace-sync-held-now = Das Löschen ist angehalten
azworkspace-sync-released-now = Das Löschen geht weiter
azworkspace-sync-needs-server = Es gibt noch keinen Server, dem das mitgeteilt werden kann. Zuerst den Server einrichten.
azworkspace-sync-log-empty = Im Protokoll steht noch nichts.
azworkspace-sync-exported = Das Protokoll wurde kopiert.
azworkspace-sync-write-failed = Der Server hat die Regel nicht angenommen. Es wurde nichts geändert.
azworkspace-sync-read-failed = Der Server hat nicht geantwortet.
azworkspace-sync-nothing = Es gibt noch kein Postfach, das kopiert werden kann.
azworkspace-sync-nothing-note = Zuerst unter Postfächer ein Postfach anlegen.
azworkspace-sync-none-title = Noch nicht eingerichtet
azworkspace-sync-none-lead = Die E-Mails liegen nur auf dem Server. Speicher hinzufügen, um eine Kopie zu behalten.
azworkspace-sync-add-storage = Speicher hinzufügen
azworkspace-sync-not-looked = Der Server wurde noch nicht gefragt. Jetzt prüfen drücken.
azworkspace-sync-missing-title = Das Kopierprogramm ist nicht auf dem Server
azworkspace-sync-idle-title = Wartet auf den Hochladeschlüssel
azworkspace-sync-idle = Das Kopierprogramm ist installiert und noch nicht gestartet. Es startet, sobald der Server seinen Hochladeschlüssel hat.
azworkspace-sync-setting-title = Mail vom Server löschen, sobald sie im Speicher liegt
azworkspace-sync-setting-lead = Der Server löscht eine Nachricht, sobald sie im Speicher liegt und geprüft ist. Mail-Apps (IMAP) sehen, was auf dem Server bleibt.
azworkspace-sync-on = An
azworkspace-sync-off = Aus
azworkspace-sync-wait-label = Vor dem Löschen warten
azworkspace-sync-delay-none = Nicht warten
azworkspace-sync-delay-hour = 1 Stunde
azworkspace-sync-delay-day = 24 Stunden
azworkspace-sync-delay-week = 7 Tage
azworkspace-sync-delay-month = 30 Tage
azworkspace-sync-held = Löschen ist pausiert
azworkspace-sync-go-on = Mit dem Löschen fortfahren
azworkspace-sync-stop = Löschen anhalten
azworkspace-sync-old-title = Alte E-Mails auf dem Server
azworkspace-sync-old-lead = { $count ->
    [one] Eine Nachricht lag schon auf dem Server, bevor die Kopie begann. Was soll damit geschehen?
   *[other] { $count } Nachrichten lagen schon auf dem Server, bevor die Kopie begann. Was soll damit geschehen?
}
azworkspace-sync-old-keep = Kopieren und behalten
azworkspace-sync-old-delete = Kopieren, dann löschen
azworkspace-sync-old-needs-delete = Zuerst das Löschen einschalten.
azworkspace-sync-old-kept = { $count ->
    [one] Eine alte Nachricht wird kopiert und bleibt auf dem Server.
   *[other] { $count } alte Nachrichten werden kopiert und bleiben auf dem Server.
}
azworkspace-sync-old-deleted = { $count ->
    [one] Eine alte Nachricht wird kopiert und danach vom Server gelöscht, sobald sie geprüft ist.
   *[other] { $count } alte Nachrichten werden kopiert und danach vom Server gelöscht, sobald sie geprüft sind.
}
azworkspace-sync-progress-title = Abgleich mit dem Speicher
azworkspace-sync-last-copy = Letzte Kopie { $ago }
azworkspace-sync-no-copy = Noch nichts kopiert
azworkspace-sync-not-yet = Noch nicht kopiert
azworkspace-sync-count-copying = Werden kopiert
azworkspace-sync-count-waiting = Geprüft, wartet
azworkspace-sync-count-deleted = Vom Server gelöscht
azworkspace-sync-count-kept = Auf dem Server behalten
azworkspace-sync-problems = { $count ->
    [one] Eine Nachricht blieb auf dem Server oder konnte nicht kopiert werden. Im Protokoll nachsehen.
   *[other] { $count } Nachrichten blieben auf dem Server oder konnten nicht kopiert werden. Im Protokoll nachsehen.
}
azworkspace-sync-log-title = Protokoll auf dem Server
azworkspace-sync-export = Protokoll kopieren
azworkspace-sync-step-seen = bemerkt
azworkspace-sync-step-sealed = für den Speicher versiegelt
azworkspace-sync-step-verified = im Speicher geprüft
azworkspace-sync-step-deleted = vom Server gelöscht
azworkspace-sync-step-kept = geprüft, auf dem Server behalten
azworkspace-sync-step-skipped = auf dem Server gelassen
azworkspace-sync-step-failed = konnte nicht kopiert werden
azworkspace-sync-code-storage-down = Speicher nicht erreichbar. Die Kopie läuft weiter, sobald er zurück ist.
azworkspace-sync-code-storage-denied = Der Speicher hat die Anmeldung des Servers abgelehnt.
azworkspace-sync-code-storage-full = Der Speicher ist voll oder kann nicht beschrieben werden.
azworkspace-sync-code-clock = Die Uhr des Servers geht falsch. Die Uhr richtig stellen, damit der Speicher ihn annimmt.
azworkspace-sync-code-credentials = Der Hochladeschlüssel fehlt oder ist abgelaufen. Ändern Sie ihn unter „Abgleich“.
azworkspace-sync-code-update = Azlin auf dem Server aktualisieren.
azworkspace-sync-code-disk = Die Platte des Servers ist fast voll. Die Kopie wartet.
azworkspace-sync-code-jmap-down = Das Mailprogramm hat dem Kopierprogramm nicht geantwortet.
azworkspace-sync-code-jmap-denied = Das Mailprogramm hat das Passwort eines Postfachs nicht angenommen. Unter Postfächer ein neues Passwort erzeugen.
azworkspace-sync-code-waiting = Das Kopierprogramm wartet auf seine Regeln oder auf die Verbindung zum Speicher.
azworkspace-sync-code-large = Eine Nachricht ist für den Speicher zu groß. Die Nachricht bleibt auf dem Server.
azworkspace-sync-code-unproven = Der Speicher weist nicht nach, was er gespeichert hat. Stellen Sie den Bucket auf die Verschlüsselung SSE-S3 um.
azworkspace-sync-code-unsupported = Dieser Speicher kann eine Kopie nicht vor dem Überschreiben schützen. Verwenden Sie einen anderen Speicher.
azworkspace-sync-code-stopped = Das Kopierprogramm läuft nicht.
azworkspace-sync-code-other = Das Kopierprogramm meldet { $code }.
# Der Signaturdienst für Domain-Connect-Links
azworkspace-dc-signer-url-refused = Die Adresse des Signaturdienstes ist nicht erlaubt. Erlaubt ist nur https.
azworkspace-dc-signer-unreadable = Der Signaturdienst hat in einer Form geantwortet, die wir nicht lesen können.
azworkspace-dc-signer-status = Der Signaturdienst hat mit dem Status { $status } geantwortet.
azworkspace-dc-signer-refused = Der Signaturdienst hat diese Anfrage nicht signiert ({ $reason }).
azworkspace-dc-signer-busy = Der Signaturdienst bittet uns, { $seconds } Sekunden zu warten.
azworkspace-dc-signer-failed = Der Signaturdienst konnte jetzt nicht signieren.

# Local files for the programs on the server
azworkspace-ssh-copy-unsupported = Diese Verbindung kann keine Dateien auf den Server kopieren.
azworkspace-ssh-copy-failed = Die Datei konnte nicht nach { $host } kopiert werden.
azworkspace-deliver-stage-failed = Auf { $host } konnte kein Ordner für die Programme angelegt werden.

# Die Mail-Einstellungen im Team-Laufwerk (für AzMail)
azworkspace-mail-settings-bad = Die Mail-Einstellungen für das Team-Laufwerk können nicht geschrieben werden: Das Feld { $field } ist nicht gültig.

# Die Ausnahme für einen Server (die Regel von azul-crypto)
azworkspace-rule-peer = Den Server nennen, für den der schwächere Austausch erlaubt ist.
azworkspace-rule-refused = Die Ausnahme konnte nicht angelegt werden ({ $code }).


# Follow-up lane: the Cloudflare Registrar (WS-22)
azworkspace-reg-account-invalid = Diese Cloudflare-Kontonummer sieht nicht richtig aus.
azworkspace-reg-already = { $name } ist schon gekauft.
azworkspace-reg-answer-unreadable = Cloudflare hat eine Antwort geschickt, die Azlin nicht lesen kann.
azworkspace-reg-buy-button = { $name } für { $price } { $currency } kaufen
azworkspace-reg-cap-changed = Die Grenze war { $was }. Jetzt ist sie { $now }.
azworkspace-reg-cap-currency = „{ $currency }“ ist keine Währung. Die Grenzen gelten in USD.
azworkspace-reg-confirm-mismatch = Was auf dem Bildschirm steht, ist nicht das, was gekauft würde. Kein Kauf durchgeführt. { $name } noch einmal ansehen.
azworkspace-reg-confirm = Das belastet Ihr Cloudflare-Konto mit { $price } { $currency } für ein Jahr. Sie können es nicht rückgängig machen. Cloudflare erstattet nichts zurück.
azworkspace-reg-confirm-premium = { $name } ist ein Premium-Name. Das belastet Ihr Cloudflare-Konto mit { $price } { $currency } für ein Jahr. Der Preis ist hoch. Sie können es nicht rückgängig machen. Cloudflare erstattet nichts zurück.
azworkspace-reg-currency = Cloudflare nennt den Preis in { $currency }. Die Grenze gilt in { $cap_currency }. Kein Kauf durchgeführt.
azworkspace-reg-expired = { $name } ist am { $date } abgelaufen. Den Namen jetzt bei Cloudflare verlängern.
azworkspace-reg-expires-red = { $name } läuft am { $date } ab, in { $days } Tagen. Den Namen bei Cloudflare verlängern.
azworkspace-reg-expires-yellow = { $name } läuft am { $date } ab. Den Namen bei Cloudflare verlängern.
azworkspace-reg-journal-unreadable = Die Liste der Käufe lässt sich nicht lesen. Käufe bleiben gesperrt, bis das Cloudflare-Konto angesehen wurde.
azworkspace-reg-journal-write = Die Liste der Käufe lässt sich nicht speichern. Kein Kauf durchgeführt.
azworkspace-reg-name-invalid = „{ $name }“ ist kein gültiger Domainname.
azworkspace-reg-no-agreement = Cloudflare möchte zuerst, dass die Bedingungen angenommen werden. Das im Cloudflare-Konto tun. Kein Kauf durchgeführt.
azworkspace-reg-no-contact = Das Cloudflare-Konto hat keinen Kontakt für den Inhaber des Namens. Bei Cloudflare einen eintragen. Kein Kauf durchgeführt.
azworkspace-reg-no-funds = Das Cloudflare-Konto kann das nicht bezahlen. Kein Kauf durchgeführt.
azworkspace-reg-no-payment = Das Cloudflare-Konto hat keine Zahlungsart. Bei Cloudflare eine eintragen. Kein Kauf durchgeführt.
azworkspace-reg-no-price = Cloudflare hat keinen Preis für { $name } genannt. Kein Kauf durchgeführt.
azworkspace-reg-over-cap = { $price } { $currency } sind mehr als die Grenze von { $cap } { $currency } für einen Namen. Kein Kauf durchgeführt. Die Grenze lässt sich unter Domains in der Karte Ausgabengrenzen erhöhen.
azworkspace-reg-over-day = Nach den { $spent } { $currency } des letzten Tages sind { $price } { $currency } mehr als die Grenze von { $cap } { $currency } für einen Tag. Kein Kauf durchgeführt.
azworkspace-reg-pending = Ein Kauf von { $name } ist noch offen. Zuerst im Cloudflare-Konto nachsehen.
azworkspace-reg-poll-timeout = Cloudflare arbeitet noch an { $name }. Azlin sieht wieder nach, beim Öffnen.
azworkspace-reg-premium-off = { $name } ist ein Premium-Name. Azlin verkauft solche Namen nicht. Die Seite von Cloudflare öffnen.
azworkspace-reg-state-action = Cloudflare braucht etwas für { $name }. Das Cloudflare-Konto öffnen.
azworkspace-reg-state-blocked = Cloudflare hat den Kauf von { $name } angehalten. Das Cloudflare-Konto öffnen.
azworkspace-reg-state-done = { $name } ist gekauft
azworkspace-reg-state-failed = Cloudflare konnte { $name } nicht eintragen ({ $code }): { $message }
azworkspace-reg-state-progress = Cloudflare trägt { $name } ein.
azworkspace-reg-state-unknown = Cloudflare hat keine Antwort für { $name }.
azworkspace-reg-too-many = Höchstens { $max } Domains auf einmal prüfen.
azworkspace-reg-unknown = Wir wissen noch nicht, ob der Kauf von { $name } geklappt hat. Im Cloudflare-Konto nachsehen.
azworkspace-reg-verdict-buy = Verfügbar
azworkspace-reg-verdict-not-allowed = Nicht erlaubt
azworkspace-reg-verdict-not-api = Cloudflare kann diese Endung nicht über seine Schnittstelle verkaufen. Die Seite von Cloudflare öffnen.
azworkspace-reg-verdict-not-supported = Cloudflare verkauft diese Endung nicht.
azworkspace-reg-verdict-premium = Premium: ein hoher Preis.
azworkspace-reg-verdict-taken = Vergeben
azworkspace-reg-verdict-unknown = Unklar

# Follow-up lane: the Cloudflare Registrar (WS-22), the key
azworkspace-reg-token-denied = Cloudflare hat diesen Schlüssel zum Kaufen eines Namens nicht angenommen (Code { $code }). Der Schlüssel braucht das Recht, die Registrierstelle zu benutzen. Ein Schlüssel, der nur DNS ändert, kann nicht kaufen.

# Follow-up lane: move the DNS to Cloudflare (WS-24)
azworkspace-move-already-cloudflare = { $domain } nutzt Cloudflare bereits als DNS-Anbieter – kein Umzug nötig.
azworkspace-move-zone-elsewhere = { $domain } ist bei Cloudflare schon in einem anderen Konto. In diesem Konto anmelden, oder den Namen dort zuerst entfernen.
azworkspace-move-scan-after-switch = Die Namensserver von { $domain } sind schon die von Cloudflare. Die alten Zeilen lassen sich dort nicht mehr lesen. Stattdessen die alte Zonendatei einfügen.
azworkspace-move-scan-failed = Kein Server von { $domain } hat geantwortet. Die Verbindung prüfen und es noch einmal versuchen, oder die alte Zonendatei einfügen.
azworkspace-move-file-capped = Die Datei war zu lang. Die App hat bis zu { $records } Zeilen und { $kilobytes } KB gelesen. In zwei Teile teilen und den Rest einfügen.
azworkspace-move-new-servers-unreachable = Die neuen Namensserver sind noch nicht zu finden. Ein wenig warten und es noch einmal versuchen.
azworkspace-move-not-copied = { $count } Zeilen sind noch nicht bei Cloudflare. Zuerst kopieren.
azworkspace-move-session-write = Der Stand dieses Umzugs konnte nicht gespeichert werden.
azworkspace-move-session-unreadable = Der gespeicherte Stand dieses Umzugs lässt sich nicht lesen. Den Umzug neu beginnen. Bei Cloudflare geht nichts verloren.
azworkspace-move-cannot-redirect = Eine Weiterleitung des alten Anbieters. Bei Cloudflare ist das eine Weiterleitungsregel. Dort von Hand anlegen.
azworkspace-move-cannot-dnssec = DNSSEC-Eintrag übersprungen (Cloudflare erzeugt seinen eigenen).
azworkspace-move-cannot-type = Eine Zeile vom Typ { $type }. Die App kopiert diesen Typ nicht. Bei Cloudflare von Hand hinzufügen.
azworkspace-move-cannot-directive = In der Datei steht { $name }. Das befolgt die App nie. Die Zeilen selbst einfügen.
azworkspace-move-cannot-class = Eine Zeile mit einer anderen Klasse als IN. Cloudflare nimmt sie nicht.
azworkspace-move-cannot-outside = Dieser Name gehört nicht zur Domain und wurde übersprungen.
azworkspace-move-cannot-badline = Diese Zeile ließ sich nicht lesen. In der alten Zonendatei prüfen.
azworkspace-move-cannot-unreadable = Die alten Server haben hier eine Dienstzeile, und die App kann ihren Wert nicht lesen. Die alte Zonendatei einfügen, oder die Zeile bei Cloudflare von Hand anlegen.
azworkspace-move-cannot-refused = Cloudflare hat diese Zeile nicht genommen. Bei Cloudflare von Hand hinzufügen.
azworkspace-move-state-copied = Kopiert
azworkspace-move-state-to-copy = Noch zu kopieren
azworkspace-move-state-different = Bei Cloudflare anders
azworkspace-move-state-cannot = Lässt sich nicht kopieren
azworkspace-move-state-only-cloudflare = Nur bei Cloudflare
azworkspace-move-dnssec-off = DNSSEC ist aus. Es kann weitergehen.
azworkspace-move-dnssec-on = DNSSEC ist an ({ $count } Schlüsselzeilen bei der Registry). Zuerst beim Registrar ausschalten. Warten, bis die alte Zeile weg ist, etwa einen Tag. Sonst funktioniert die Domain für viele Menschen nicht mehr.
azworkspace-move-dnssec-unknown = Die App konnte DNSSEC nicht prüfen. Sicherstellen, dass es beim Registrar aus ist, bevor die Namensserver geändert werden.
azworkspace-move-wait-old = Die Registry zeigt noch die alten Namensserver: { $servers }. Das kann Minuten dauern, oder ein bis zwei Tage.
azworkspace-move-wait-mixed = Die Registry zeigt alte und neue Namensserver: { $servers }. Die Änderung ist unterwegs.
azworkspace-move-wait-other = Die Registry zeigt andere Namensserver als die alten und die von Cloudflare: { $servers }. Prüfen, was eingegeben wurde.
azworkspace-move-wait-new = Die Registry zeigt die Namensserver von Cloudflare. Wir warten, bis Cloudflare „aktiv“ meldet.
azworkspace-move-wait-new-asked = Die Registry zeigt die Namensserver von Cloudflare. Cloudflare wurde um eine Prüfung gebeten. Wir warten, bis es „aktiv“ meldet.
azworkspace-move-wait-active = Cloudflare kümmert sich jetzt um das DNS.

# Follow-up lane: the upgrade of the mail server (WS-21)
azworkspace-upgrade-step-preflight = Den Mailserver ansehen
azworkspace-upgrade-step-hold = Eingehende Mail anhalten. Absender versuchen es später noch einmal.
azworkspace-upgrade-step-stop = Den Mailserver stoppen
azworkspace-upgrade-step-backup = Die Mail und die Einstellungen kopieren
azworkspace-upgrade-step-replace = Die neue Version holen und prüfen
azworkspace-upgrade-step-start = Die neue Version starten
azworkspace-upgrade-step-health = Prüfen, ob alles wie vorher läuft
azworkspace-upgrade-step-open = Mail wieder hereinlassen
azworkspace-upgrade-step-rollback = Zur alten Version zurückgehen
azworkspace-upgrade-differs-service = Der Mailserver läuft nicht. Er meldet: { $state }.
azworkspace-upgrade-differs-ready = Der Mailserver läuft, ist aber nicht bereit. Er antwortete { $code }.
azworkspace-upgrade-differs-port = Der Mailserver antwortet nicht mehr auf Port { $port }.
azworkspace-upgrade-differs-domain = Die Domain { $domain } fehlt auf dem Mailserver.
azworkspace-upgrade-differs-key = Der Signaturschlüssel { $selector } fehlt oder hat sich geändert.
azworkspace-upgrade-differs-version = Der Mailserver läuft mit { $have }. Es sollte { $want } sein.
azworkspace-upgrade-differs-disk = Die Platte ist zu { $percent } Prozent voll.
azworkspace-upgrade-space = Auf dem Server ist nicht genug Platz. Es werden { $need_mb } MB frei gebraucht, frei sind { $free_mb } MB.
azworkspace-upgrade-stop = Der Mailserver ist nicht stehen geblieben.
azworkspace-upgrade-not-held = Der Mailserver wurde während des Upgrades wieder gestartet. Es wurde nichts ersetzt.
azworkspace-upgrade-busy-server = Der Server arbeitet noch am vorigen Schritt. In einigen Minuten erneut versuchen.
azworkspace-upgrade-place = Der Mailserver hat seine Daten in { $what }, hinter einem Verweis, auf einer eigenen Platte oder an einem anderen Ort. Azlin kann sie nicht sicher kopieren und ändert nichts.
azworkspace-upgrade-lock = Der Server konnte den Schritt nicht beginnen. Es wurde nichts geändert. Ist sein Arbeitsspeicher voll?
azworkspace-upgrade-no-copy = Die Kopie von vorher liegt nicht mehr in { $backup }. Es wurde nichts geändert.
azworkspace-upgrade-backup-count = Die Kopie der Mail ist nicht vollständig.
azworkspace-upgrade-no-old-program = Die alte Version ist nicht mehr auf dem Server. Sie muss von Hand dorthin gebracht werden. Die Kopie bleibt erhalten.
azworkspace-upgrade-step-failed = Der Schritt { $step } ist mit dem Code { $code } fehlgeschlagen. { $detail }
azworkspace-upgrade-unfinished = Ein früheres Upgrade wurde nicht beendet. Es fortsetzen oder zuerst zurückgehen.
azworkspace-upgrade-no-install = Die laufende Version des Mailservers ließ sich nicht ermitteln.
azworkspace-upgrade-same = Der Mailserver läuft schon mit { $version }.
azworkspace-upgrade-unhealthy = Der Mailserver arbeitet gerade nicht richtig. Das vor dem Upgrade beheben.
azworkspace-upgrade-nothing-to-continue = Es wartet kein Upgrade.
azworkspace-upgrade-meanwhile = Inzwischen hat jemand dieses Upgrade fortgesetzt oder ist zurückgegangen. Sehen Sie sich den Server noch einmal an.
azworkspace-upgrade-marker-unreadable = Die Notiz über das unfertige Upgrade kann nicht gelesen werden.
azworkspace-upgrade-interrupted = Der Weg zurück wurde unterbrochen.
azworkspace-upgrade-by-user = Von Hand zurückgegangen
azworkspace-upgrade-done = Der Mailserver läuft jetzt mit { $release }.
azworkspace-upgrade-backup-kept = Die Kopie von vorher liegt in { $backup }.
azworkspace-upgrade-rolled-back = Das Upgrade hat nicht funktioniert. Die alte Version { $version } läuft wieder, mit der Mail wie vorher.
azworkspace-upgrade-kept-data = Die Daten des gescheiterten Versuchs liegen in { $kept }.
azworkspace-upgrade-rollback-failed = Die alte Version konnte nicht zurückgespielt werden. Nichts auf dem Server löschen.
azworkspace-upgrade-rollback-refused = Die alte Version ist noch nicht zurückgespielt, und jetzt wurde nichts geändert. Beheben Sie das und gehen Sie dann noch einmal zurück.
azworkspace-upgrade-paused = Eingehende Mail bleibt angehalten.
azworkspace-upgrade-undecided = Die neue Version lief schon und läuft jetzt nicht. Azlin hat nichts zurückgespielt, weil seitdem Mail angekommen sein kann. Fortsetzen oder zur Kopie zurückgehen.
azworkspace-key-store-failed = Der Schlüssel { $name } ließ sich nicht lesen oder speichern. Versuchen Sie es erneut.
azworkspace-key-store-missing = Der Schlüssel { $name } ist nicht mehr auf diesem Computer. Fügen Sie ihn erneut hinzu.
azworkspace-ssh-agent-unavailable = Auf diesem Computer ist kein ssh-agent verfügbar; die App nutzt ihre eigene SSH-Verbindung.
azworkspace-ssh-key-paste-needs-store = Ein eingefügter Schlüssel wird im Schlüsselspeicher dieses Computers abgelegt. Das Einfügefeld der Schlüsselseite nutzen.
azworkspace-test-mail-ok = Eine Testmail an { $address } ist angekommen und wurde gelesen ({ $seconds } Sekunden).
azworkspace-test-mail-late = Der Server hat die Testmail an { $address } angenommen, sie kam aber innerhalb von { $seconds } Sekunden nicht an. In einer Minute erneut versuchen.
azworkspace-test-mail-not-sent = Der Server hat die Testmail an { $address } nicht angenommen.
azworkspace-test-mail-address-bad = { $address } lässt sich nicht für eine Testmail verwenden.
azworkspace-test-mail-running = Testmail wird gesendet. Das Ergebnis erscheint hier.

# Follow-up lane: other providers' DNS with a pasted key (WS-27)
azworkspace-prov-field-api-key = API-Schlüssel
azworkspace-prov-field-secret-key = Geheimer Schlüssel
azworkspace-prov-field-token = Zugriffstoken
azworkspace-prov-field-app-key = Anwendungsschlüssel
azworkspace-prov-field-app-secret = Anwendungsgeheimnis
azworkspace-prov-field-consumer-key = Consumer-Schlüssel
azworkspace-prov-field-region = Region (eu, ca oder us)
azworkspace-prov-help-porkbun = Im { $provider }-Konto „API Access“ öffnen und einen Schlüssel erstellen. Dann den API-Zugriff für diese Domain einschalten.
azworkspace-prov-help-gandi = Im { $provider }-Konto ein Personal Access Token erstellen. Es muss DNS-Einträge sehen und ändern dürfen.
azworkspace-prov-help-hetzner = In der { $provider }-Console das Projekt öffnen, das die Domain enthält, und ein API-Token mit Lese- und Schreibrecht erstellen.
azworkspace-prov-help-godaddy = Im { $provider }-Entwicklerbereich ein Personal Access Token erstellen, das DNS-Einträge ändern darf.
azworkspace-prov-help-epik = Im { $provider }-Konto die API-Einstellungen öffnen und einen Schlüssel erstellen. Wenn { $provider } erlaubte Adressen verlangt, die Adresse dieses Computers eintragen.
azworkspace-prov-help-hostinger = Im { $provider }-Konto die API-Einstellungen öffnen und ein Token erstellen.
azworkspace-prov-help-ovh = Im { $provider }-Konto eine Anwendung und einen Consumer-Schlüssel erstellen, der das DNS dieser Domain ändern darf.
azworkspace-prov-help-ionos = Im { $provider }-Entwicklerportal einen API-Schlüssel für den DNS-Dienst erstellen. Ihn unverändert einfügen, mit dem Punkt in der Mitte.
azworkspace-prov-hint-porkbun = Beide Schlüssel prüfen und ob der API-Zugriff für diese Domain bei { $provider } aktiviert ist.
azworkspace-prov-hint-gandi = Prüfen, ob das Token Lese- und Schreibrechte für DNS-Einträge hat.
azworkspace-prov-hint-hetzner = Prüfen, ob das Token zum Projekt dieser Domain gehört und Schreibrechte hat.
azworkspace-prov-hint-godaddy = Prüfen, ob das Token DNS-Einträge dieser Domain ändern darf.
azworkspace-prov-hint-epik = Den Schlüssel prüfen und ob die IP dieses Computers in den API-Einstellungen freigegeben ist.
azworkspace-prov-hint-hostinger = Prüfen, ob das Token noch gültig ist.
azworkspace-prov-hint-ovh = Alle Angaben prüfen und ob der Consumer-Schlüssel das DNS dieser Domain ändern darf.
azworkspace-prov-hint-ionos = Den Schlüssel prüfen. Prüfen, ob der DNS-Dienst für das Konto eingeschaltet ist.
azworkspace-prov-key-denied = { $provider } hat den Schlüssel nicht angenommen.
azworkspace-prov-rate-limited = { $provider } bittet uns, { $seconds } Sekunden zu warten. Dann noch einmal versuchen.
azworkspace-prov-error = { $provider } hat abgelehnt: { $message }
azworkspace-prov-unreachable = { $provider } ist nicht erreichbar. Die Verbindung prüfen.
azworkspace-prov-url-refused = Die Adresse von { $provider } ist nicht erlaubt. Erlaubt ist nur https.
azworkspace-prov-no-zone = { $provider } führt { $domain } in diesem Konto nicht auf.
azworkspace-prov-too-many = { $provider } bräuchte { $count } Änderungen. Die App macht höchstens { $max } auf einmal.
azworkspace-prov-partial = { $done } von { $total } Einträgen angelegt, bevor { $provider } abbrach ({ $why }). Erneut ausführen, um fortzufahren (ohne Duplikate).
azworkspace-prov-key-missing = Das Feld { $field } ist leer.
azworkspace-prov-key-invalid = Das Feld { $field } ist kein Schlüssel. Ihn noch einmal einfügen.
azworkspace-prov-keyring = Der Schlüssel konnte nicht im Schlüsselspeicher dieses Computers aufbewahrt werden.
azworkspace-prov-key-unreadable = Der gespeicherte Schlüssel für { $provider } kann nicht gelesen werden. Ihn noch einmal einfügen.
azworkspace-prov-name-refused = Ein Name in dieser Domain hat ein Zeichen, das nicht in die Adresse des Aufrufs gehört.
azworkspace-prov-delegated = Die Nameserver von { $domain } sind nicht die von { $provider }. Die Einträge wurden dort gespeichert, aber es ändert sich nichts, bis die Domain die Nameserver von { $provider } verwendet.

## Personen und Gruppen: der Bereich Personen
azworkspace-section-people = Personen
azworkspace-view-people = Personen
azworkspace-view-groups = Gruppen
azworkspace-view-permissions = Berechtigungen
azworkspace-date = { $day }. { $month }
azworkspace-month-1 = Jan
azworkspace-month-2 = Feb
azworkspace-month-3 = Mär
azworkspace-month-4 = Apr
azworkspace-month-5 = Mai
azworkspace-month-6 = Jun
azworkspace-month-7 = Jul
azworkspace-month-8 = Aug
azworkspace-month-9 = Sep
azworkspace-month-10 = Okt
azworkspace-month-11 = Nov
azworkspace-month-12 = Dez
azworkspace-people-empty = Noch niemand
azworkspace-people-no-groups = Keine Gruppe
azworkspace-people-role = Rolle
azworkspace-people-groups = Gruppen
azworkspace-people-none-open = Eine Person wählen
azworkspace-people-may-do = Was die Rolle { $role } erlaubt
azworkspace-people-role-ask = Die Rolle von { $name } auf { $role } ändern?
azworkspace-people-role-gains = Die Person darf dann: { $list }.
azworkspace-people-role-loses = Die Person darf dann nicht mehr: { $list }.
azworkspace-people-role-same = An dem, was die Person darf, ändert sich nichts
azworkspace-people-role-confirm = Ja, ändern
azworkspace-people-role-cancel = Nein
azworkspace-people-remove = Diese Person entfernen
azworkspace-people-removed = { $name } wurde entfernt
azworkspace-people-act-read = Die gemeinsamen Dateien und die Mail lesen
azworkspace-people-act-write = Gemeinsame Dateien schreiben
azworkspace-people-act-people = Personen hinzufügen und entfernen
azworkspace-people-act-servers = Server und Domains ändern
azworkspace-people-act-owners = Inhaber bestimmen
azworkspace-permissions-workspace = Im Arbeitsbereich
azworkspace-permissions-group = In einer Gruppe
azworkspace-permissions-read-only = nur lesen
azworkspace-permissions-group-admin = Gruppen-Admin
azworkspace-permissions-group-owner = Gruppen-Inhaber
azworkspace-permissions-workspace-admin = Admin des Arbeitsbereichs
azworkspace-permissions-note-1 = Ein Gruppen-Admin handelt in der Gruppe und in jeder Gruppe darin.
azworkspace-permissions-note-2 = Ein Gast handelt nie.
azworkspace-permissions-note-3 = Ein Team oder ein Projekt nimmt jede Person auf.
azworkspace-permissions-note-4 = Eine Abteilung nimmt Personen auf, die noch in keiner Gruppe sind oder zu ihrem eigenen Teil der Firma gehören.
azworkspace-groups-everyone-name = Alle
azworkspace-groups-everyone-note = alle, die keine Gäste sind
azworkspace-groups-count = { $count ->
    [one] Eine Gruppe
   *[other] { $count } Gruppen
}
azworkspace-groups-counts-once = eine Person zählt einmal
azworkspace-groups-fold = Die Gruppe einklappen
azworkspace-groups-unfold = Die Gruppe öffnen
azworkspace-groups-ends = Endet am { $date }
azworkspace-groups-end-none = Kein Endtag
azworkspace-groups-end-30 = In 30 Tagen
azworkspace-groups-end-90 = In 90 Tagen
azworkspace-groups-end-365 = In einem Jahr
azworkspace-groups-end-clear = Kein Endtag
azworkspace-groups-new = Neue Gruppe
azworkspace-groups-none-yet = Noch keine Gruppe
azworkspace-groups-none-open = Eine Gruppe wählen
azworkspace-groups-add-person = Person hinzufügen
azworkspace-groups-add-group = Gruppe darin anlegen
azworkspace-groups-rename = Umbenennen
azworkspace-groups-move = Verschieben
azworkspace-groups-archive = Archivieren
azworkspace-groups-restore = Zurückholen
azworkspace-groups-members = Mitglieder ({ $count })
azworkspace-groups-inside = Gruppen darin
azworkspace-groups-no-members = In dieser Gruppe ist noch niemand.
azworkspace-groups-via = über { $group }
azworkspace-groups-added = hinzugefügt von { $by }, { $date }
azworkspace-groups-until-date = bis { $date }
azworkspace-groups-change = Ändern
azworkspace-groups-remove = Entfernen
azworkspace-groups-rules-title = Regeln, die hier gelten
azworkspace-groups-rules-rule = Regel
azworkspace-groups-rules-holds = Gilt jetzt
azworkspace-groups-rules-from = Kommt von
azworkspace-groups-source-workspace = Arbeitsbereich
azworkspace-groups-held-back = zurückgehalten
azworkspace-groups-stricter = strenger
azworkspace-groups-held-count = { $count } zurückgehalten
azworkspace-groups-held-note = Eine Regel hier ist lockerer, als die Gruppe darüber erlaubt. Sie wird zurückgehalten.
azworkspace-groups-rules-edit = Regeln ändern
azworkspace-groups-rules-in = Regeln in { $group }
azworkspace-groups-rules-edit-lead = „Nicht gesetzt“: Die Gruppe darüber entscheidet.
azworkspace-groups-rules-above = Darüber gilt: { $value }
azworkspace-groups-rule-unset = Nicht gesetzt
azworkspace-groups-rule-looser = Lockerer, als die Gruppe darüber erlaubt. Das lässt sich nicht speichern.
azworkspace-groups-rules-clear = Alle löschen
azworkspace-groups-rules-save = Die Regeln speichern
azworkspace-groups-back = Zurück
azworkspace-groups-cancel = Abbrechen
azworkspace-groups-sheet-group = Gruppe
azworkspace-groups-sheet-person = Person
azworkspace-groups-sheet-add = Eine Person hinzufügen
azworkspace-groups-sheet-new = Neue Gruppe
azworkspace-groups-sheet-rename = Die Gruppe umbenennen
azworkspace-groups-sheet-move = Die Gruppe verschieben
azworkspace-groups-sheet-rules = Regeln der Gruppe
azworkspace-groups-sheet-offboard = Eine Person entfernen
azworkspace-groups-add-title = Eine Person zu { $group } hinzufügen
azworkspace-groups-add-search = Person
azworkspace-groups-add-search-placeholder = Name oder Adresse, dann Eingabe
azworkspace-groups-add-already = schon hier: unten die Rolle ändern
azworkspace-groups-add-in = in { $groups }
azworkspace-groups-add-none = Niemand passt
azworkspace-groups-add-more = { $count } weitere. Tippen, um die Liste einzugrenzen.
azworkspace-groups-add-role = Rolle in der Gruppe
azworkspace-groups-add-role-note = Um einen Admin oder Inhaber zu bestimmen, braucht es einen Inhaber der Gruppe.
azworkspace-groups-until = Bis
azworkspace-groups-until-none = Kein Endtag
azworkspace-groups-until-7 = 7 Tage
azworkspace-groups-until-30 = 30 Tage
azworkspace-groups-until-90 = 90 Tage
azworkspace-groups-until-365 = Ein Jahr
azworkspace-groups-until-on = Die Person verlässt die Gruppe am { $date }.
azworkspace-groups-add-go = Person hinzufügen
azworkspace-groups-pick-person = Zuerst eine Person wählen.
azworkspace-groups-new-top = Neue Gruppe auf der obersten Ebene
azworkspace-groups-new-in = Neue Gruppe in { $group }
azworkspace-groups-rename-title = { $group } umbenennen
azworkspace-groups-name = Name
azworkspace-groups-name-placeholder = Doku-Team
azworkspace-groups-kind = Art
azworkspace-groups-new-go = Gruppe anlegen
azworkspace-groups-rename-go = Umbenennen
azworkspace-groups-move-title = { $group } verschieben
azworkspace-groups-move-takes = Die Gruppen darin und die Personen in ihnen ziehen mit um.
azworkspace-groups-move-into = Verschieben nach
azworkspace-groups-move-preview = { $count ->
    [one] Dieser Umzug lockert eine Regel in der Gruppe.
   *[other] Dieser Umzug lockert { $count } Regeln in der Gruppe.
}
azworkspace-groups-move-preview-line = { $group }: { $rule }
azworkspace-groups-move-preview-more = und { $count } weitere
azworkspace-groups-place-top = Oberste Ebene
azworkspace-groups-place-top-note = nur Admins des Arbeitsbereichs
azworkspace-groups-place-here = liegt jetzt hier
azworkspace-groups-place-itself = eine Gruppe kann nicht in sich selbst
azworkspace-groups-place-kind = nimmt diese Art nicht auf
azworkspace-groups-place-project = ein Projekt enthält keine Gruppe
azworkspace-groups-move-go = Verschieben
azworkspace-groups-pick-place = Zuerst den Ort wählen.
azworkspace-groups-offboard-title = { $name } entfernen
azworkspace-groups-offboard-go = Person entfernen
azworkspace-groups-handover-to = { $group }: { $person } übernimmt.

## The runners (the settings of the company's runner machines)
azworkspace-limit-runners = Ein Arbeitsbereich hält höchstens { $max } Runner.
azworkspace-runners-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen die Runner ändern.
azworkspace-runners-not-a-runner = Dieser Server ist kein Runner.
azworkspace-runners-looks-like-value = Das sieht nach einem Geheimnis aus, nicht nach einem Namen. Einen Namen eingeben, etwa „PAGES_DEPLOY_KEY“.
azworkspace-runners-secret-name-empty = Dem Geheimnis einen Namen geben.
azworkspace-runners-secret-exists = Ein Geheimnis namens { $name } steht schon in der Liste.
azworkspace-runners-limit-secrets = Höchstens { $max } Geheimnisse erlaubt.
azworkspace-runners-limit-secrets-runner = Ein Runner darf höchstens { $max } Geheimnisse sehen.
azworkspace-runners-unknown-secret = Dieses Geheimnis steht nicht in der Liste.
azworkspace-runners-secret-removed = { $count ->
    [one] Das Geheimnis wurde einem Runner entzogen.
   *[other] Das Geheimnis wurde { $count } Runnern entzogen.
}
azworkspace-runners-agent-name-empty = Dem Agenten einen Namen geben.
azworkspace-runners-agent-exists = Ein Agent namens { $name } steht schon in der Liste.
azworkspace-runners-limit-agents = Höchstens { $max } Agenten erlaubt.
azworkspace-runners-unknown-agent = Dieser Agent steht nicht in der Liste.
azworkspace-runners-agent-unconfirmed = Den Agenten zuerst bestätigen. Er darf erst Läufe an einen Runner senden, wenn ein Admin ihn geprüft hat.
azworkspace-runners-compute-confirm = Zuerst bestätigen, dass klar ist, was das bewirkt.
azworkspace-runners-compute-check-failed = Die letzte Prüfung dieses Runners hat ein Problem gefunden. Zuerst beheben, dann einschalten.
azworkspace-runners-heal = { $count ->
    [one] Ein Eintrag der Runner-Einstellungen passte nicht mehr und wurde entfernt.
   *[other] { $count } Einträge der Runner-Einstellungen passten nicht mehr und wurden entfernt.
}
azworkspace-runners-state-ok = In Ordnung
azworkspace-runners-state-unknown = Noch nicht geprüft
azworkspace-runners-duty-build = Baut die Programme
azworkspace-runners-duty-test = Führt die Tests aus
azworkspace-runners-sign-failed = Die Einstellungen konnten nicht signiert werden. Grund: { $why }.
azworkspace-runners-settings-bad = Diese Einstellungsdatei ließ sich nicht lesen.
azworkspace-runners-settings-too-big = Die Einstellungsdatei ist größer als { $max } Byte.
azworkspace-runners-settings-too-new = Diese Einstellungsdatei hat das Format { $version }. Diese App liest bis Format { $newest }.
azworkspace-runners-settings-unverified = Die Signatur der Einstellungen konnte nicht bestätigt werden. Grund: { $why }.
azworkspace-runners-settings-changed = Die Einstellungen haben sich nach dem Signieren geändert. Erneut signieren.
azworkspace-runners-job-unknown-runner = Dieser Runner steht nicht in den signierten Einstellungen.
azworkspace-runners-job-no-build = Dieser Runner darf nicht bauen.
azworkspace-runners-job-no-test = Dieser Runner darf keine Tests ausführen.
azworkspace-runners-job-compute-off = Dieser Runner nimmt nicht am vertraulichen Rechnen teil.
azworkspace-runners-job-compute-secret = Ein Auftrag für vertrauliches Rechnen darf keine Geheimnisse anfordern.
azworkspace-runners-job-offload = Dieser Runner übernimmt keine ausgelagerten Team-Läufe.
azworkspace-runners-job-agent = Der Agent { $name } darf keine Läufe an diesen Runner senden.
azworkspace-runners-job-secret = Dieser Runner darf das Geheimnis { $name } nicht sehen.

## The Runners section (the runners, the secret names, the agents, and the compute choice)
azworkspace-section-runners = Runner
azworkspace-view-runners = Runner
azworkspace-view-runs = Läufe
azworkspace-view-secrets = Geheimnisse
azworkspace-view-agents = Agenten
azworkspace-view-compute = Rechnen
azworkspace-view-times = Zeit
azworkspace-view-ci-jobs = CI-Jobs
azworkspace-server-role = Wofür ist er da?
azworkspace-runners-add = Runner hinzufügen
azworkspace-runners-empty = Noch kein Runner
azworkspace-runners-tag-build = Baut
azworkspace-runners-tag-test = Testet
azworkspace-runners-tag-compute = Rechnen an
azworkspace-runners-count-secrets = { $count ->
    [one] 1 Geheimnis
   *[other] { $count } Geheimnisse
}
azworkspace-runners-count-agents = { $count ->
    [one] 1 Agent
   *[other] { $count } Agenten
}
azworkspace-runners-none-open = Kein Runner ist geöffnet.
azworkspace-runners-sheet-runner = Runner
azworkspace-runners-detail-may = Berechtigungen
azworkspace-runners-offload = Schwere Läufe von Rechnern des Teams übernehmen
azworkspace-runners-secrets-title = Geheimnisse, die er sehen darf
azworkspace-runners-secrets-none = Noch keine Geheimnisnamen.
azworkspace-runners-agents-title = Agenten, die hierher Läufe senden dürfen
azworkspace-runners-agents-none = Noch keine Agenten
azworkspace-runners-agent-waiting = Noch nicht bestätigt
azworkspace-runners-compute-line-off = Vertrauliches Rechnen ist für diesen Runner aus.
azworkspace-runners-compute-line-idle = Vertrauliches Rechnen ist für diesen Runner an, nur wenn er nichts zu tun hat.
azworkspace-runners-compute-line-always = Vertrauliches Rechnen ist für diesen Runner an, auch während er arbeitet.
azworkspace-secrets-add = Geheimnisnamen hinzufügen
azworkspace-secrets-empty = Noch keine Geheimnisnamen.
azworkspace-secrets-seen-by = Gesehen von: { $runners }
azworkspace-secrets-seen-by-none = Kein Runner sieht es.
azworkspace-secrets-rename = Umbenennen
azworkspace-secrets-remove = Entfernen
azworkspace-secrets-sheet-new = Neuer Geheimnisname
azworkspace-secrets-sheet-rename = Geheimnis umbenennen
azworkspace-secrets-sheet-remove = Geheimnisnamen entfernen
azworkspace-secrets-name = Name
azworkspace-secrets-name-placeholder = PAGES_DEPLOY_KEY
azworkspace-secrets-name-note = Nur den Namen eingeben.
azworkspace-secrets-add-go = Namen hinzufügen
azworkspace-secrets-rename-go = Umbenennen
azworkspace-secrets-remove-title = { $name } entfernen?
azworkspace-secrets-remove-lead = Entfernt den Namen aus der Liste und von jedem Runner.
azworkspace-secrets-remove-go = Namen entfernen
azworkspace-agents-add = Agenten hinzufügen
azworkspace-agents-empty = Noch keine Agenten
azworkspace-agents-confirmed = Bestätigt
azworkspace-agents-waiting = Wartet auf Bestätigung
azworkspace-agents-sends-to = Sendet Läufe an: { $runners }
azworkspace-agents-sends-to-none = Sendet Läufe an keinen Runner.
azworkspace-agents-confirm = Bestätigen
azworkspace-agents-remove = Entfernen
azworkspace-agents-sheet-new = Neuer Agent
azworkspace-agents-sheet-remove = Agenten entfernen
azworkspace-agents-name = Name
azworkspace-agents-name-placeholder = Doku-Agent
azworkspace-agents-add-go = Agenten hinzufügen
azworkspace-agents-remove-title = { $name } entfernen?
azworkspace-agents-remove-lead = Entfernt den Agenten aus der Liste und von jedem Runner.
azworkspace-agents-remove-go = Agenten entfernen
azworkspace-compute-title = Vertrauliches Rechnen
azworkspace-compute-what-1 = Ein Runner, der teilnimmt, kann versiegelte Aufträge anderer Teams bekommen, solange er nichts zu tun hat.
azworkspace-compute-what-2 = Was ein solcher Auftrag enthält, lässt sich nicht lesen. Der Auftrag kann die Dateien und die Geheimnisse nicht lesen.
azworkspace-compute-what-3 = Es nutzt Prozessor und Arbeitsspeicher des Runners.
azworkspace-compute-note = Die App merkt sich nur die Wahl. Noch nimmt kein Runner einen versiegelten Auftrag an.
azworkspace-compute-empty = Noch kein Runner. Einen auf dem Reiter „Runner“ hinzufügen.
azworkspace-compute-off = Aus
azworkspace-compute-on = An
azworkspace-compute-on-since = An seit { $date }
azworkspace-compute-idle-only = Nur, wenn der Runner nichts zu tun hat
azworkspace-compute-turn-on = Einschalten
azworkspace-compute-turn-off = Ausschalten
azworkspace-compute-sheet-title = Vertrauliches Rechnen einschalten
azworkspace-compute-sheet-lead = { $runner } kann dann versiegelte Aufträge anderer Teams bekommen.
azworkspace-compute-understand = Ich verstehe, was das bedeutet.
azworkspace-compute-go = Einschalten
azworkspace-groups-unnamed = Eine Gruppe ohne Namen

# Follow-up lane: Epik as a registrar (WS-27)
azworkspace-epik-confirm = Das bucht { $price } { $currency } vom Guthaben Ihres Epik-Kontos ab, für ein Jahr. Sie können das nicht rückgängig machen. Epik erstattet es nicht.
azworkspace-epik-balance-low = Das Guthaben des Epik-Kontos beträgt { $balance } { $currency }, und { $name } kostet { $price } { $currency }. Kein Kauf durchgeführt. Zuerst im Epik-Konto Guthaben aufladen. Azlin nimmt keine Zahlungen an.
azworkspace-epik-balance-unreadable = Azlin kann das Guthaben des Epik-Kontos nicht lesen. Kein Kauf durchgeführt.
azworkspace-epik-premium-api = { $name } ist ein Premium-Name. Epik verkauft Premium-Namen nicht über seine Schnittstelle. Die Seite von Epik öffnen.
azworkspace-epik-currency = Epik nennt den Preis in { $currency }, das Limit gilt aber in { $cap_currency }. Kein Kauf durchgeführt.
azworkspace-epik-pending = Ein Kauf von { $name } läuft noch. Zuerst im Epik-Konto nachsehen.
azworkspace-epik-unknown = Wir wissen noch nicht, ob der Kauf von { $name } geklappt hat. Im Epik-Konto nachsehen.
azworkspace-epik-refused = Epik hat die Bestellung für { $name } nicht angenommen: { $message } Kein Kauf durchgeführt.
azworkspace-epik-state-progress = Epik registriert { $name }.
azworkspace-epik-state-failed = Epik konnte { $name } nicht registrieren: { $message }
azworkspace-epik-state-unknown = Epik hat keine Antwort für { $name }.
azworkspace-epik-answer-unreadable = Epik hat eine Antwort geschickt, die Azlin nicht lesen kann.
azworkspace-epik-poll-timeout = Epik arbeitet noch an { $name }. Azlin schaut wieder nach, beim Öffnen.
azworkspace-epik-verdict-no = Epik verkauft diese Endung nicht.

# Follow-up lane: the slips of the checklist path, named under a row (WS-27)
azworkspace-adv-hint-doubled-name = Eine Zeile dieses Typs steht bei { $found }. Der Anbieter hat die Domain selbst an den Namen angehängt. Im Feld Name nur { $name } eintragen.
azworkspace-adv-hint-alias-in-the-way = { $name } ist ein Alias für { $target }. Ein Alias teilt seinen Namen mit keiner anderen Zeile. Den Alias entfernen oder einen anderen Namen wählen.
azworkspace-adv-hint-proxied = Cloudflare antwortet für { $name }, nicht der Server. Die Wolke dieser Zeile auf grau (nur DNS) stellen.
azworkspace-adv-hint-quotes = Der Wert von { $name } enthält Anführungszeichen. Der Anbieter setzt sie selbst. Die eingetippten Anführungszeichen entfernen.
azworkspace-adv-hint-missing-dot = Der Host dieser Zeile braucht einen Punkt am Ende: { $host } Ohne ihn wird die Domain ein zweites Mal angehängt.

# Follow-up lane: "Continue with Cloudflare" (WS-25)
azworkspace-cfsign-not-set-up = Die Anmeldung mit Cloudflare ist noch nicht eingerichtet. Stattdessen einen Schlüssel verwenden.
azworkspace-cfsign-setup-invalid = Die Einstellungen der Anmeldung sind nicht gültig: { $field }.
azworkspace-cfsign-random-failed = Azlin konnte keine sichere Zufallszahl erzeugen. Vorgang nicht gestartet.
azworkspace-cfsign-redirect = Die Antwort kam nicht zu Azlin zurück. Anmeldung fehlgeschlagen.
azworkspace-cfsign-denied = Anmeldung bei Cloudflare abgelehnt.
azworkspace-cfsign-error = Cloudflare hat die Anmeldung gestoppt: { $reason }
azworkspace-cfsign-state = Die Antwort gehört nicht zu dieser Anmeldung. Anmeldung fehlgeschlagen. Noch einmal versuchen.
azworkspace-cfsign-no-code = Cloudflare hat keinen Code geschickt. Anmeldung fehlgeschlagen.
azworkspace-cfsign-code-refused = Cloudflare hat die Anmeldung nicht angenommen. Noch einmal versuchen.
azworkspace-cfsign-unreachable = Azlin erreicht Cloudflare nicht. Die Verbindung prüfen und es noch einmal versuchen.
azworkspace-cfsign-answer-unreadable = Cloudflare hat eine Antwort geschickt, die Azlin nicht lesen kann.
azworkspace-cfsign-not-signed-in = Nicht bei Cloudflare angemeldet.
azworkspace-cfsign-expired = Die Anmeldung bei Cloudflare ist abgelaufen. Neu anmelden.
azworkspace-cfsign-no-refresh = Cloudflare bietet keine dauerhafte Sitzung an; die Anmeldung gilt nur bis zum Schließen der App.
azworkspace-cfsign-keyring = Azlin kann die Anmeldung nicht im Schlüsselspeicher halten.
azworkspace-cfsign-stored-unreadable = Die gespeicherte Anmeldung bei Cloudflare ist nicht lesbar. Neu anmelden.
azworkspace-cfsign-revoke-failed = Azlin konnte Cloudflare nicht bitten, die Anmeldung zu beenden. Noch einmal versuchen oder Azlin im Cloudflare-Konto entfernen.

# Getting a server at the user's own provider account: the order, the guided path, the facts before the order
azworkspace-vm-account-buyvm = BuyVM will eine Wohnadresse und eine Bestellung vom eigenen Heimanschluss. Mitarbeiter richten den Server von Hand ein. Ein neues Konto kann bis zu 24 Stunden warten.
azworkspace-vm-account-digitalocean = { $provider } nimmt Karten und PayPal. Prepaid- und virtuelle Karten werden nicht angenommen. Ein neues Konto kann für eine Prüfung angehalten werden.
azworkspace-vm-account-hetzner = { $provider } kann vor der ersten Bestellung eine Kopie eines Ausweises oder eine Zahlung per Karte verlangen.
azworkspace-vm-account-linode = { $provider } braucht eine Telefonnummer für einen Code per SMS und eine Karte oder PayPal. Wenige neue Konten werden von Hand geprüft.
azworkspace-vm-account-vultr = { $provider } nimmt Karten, PayPal und einige andere Zahlwege. Ein neues Konto kann bis zu einen Tag für eine Prüfung angehalten werden.
azworkspace-vm-answer-unreadable = { $provider } hat eine Antwort geschickt, die Azlin nicht lesen kann (Status { $status }).
azworkspace-vm-broken = { $provider } meldet für den Server { $name } den Zustand „{ $why }“. Dort im Konto nachsehen. Der Server lässt sich in Azlin löschen.
azworkspace-vm-cap-changed = Die Grenze war { $was } { $currency }. Jetzt sind es { $now } { $currency }.
azworkspace-vm-cap-currency-bad = „{ $currency }“ ist keine Währung.
azworkspace-vm-cap-none = Für { $currency } ist noch keine Ausgabengrenze gesetzt. Zuerst in den Einstellungen festlegen. Keine Bestellung aufgegeben.
azworkspace-vm-cap-too-many = Azlin merkt sich Grenzen für höchstens { $max } Währungen.
azworkspace-vm-confirm = Hiermit starten Sie einen kostenpflichtigen Server bei { $provider }: { $size }, { $system }, { $place } für { $price } { $currency } im Monat (laufende Kosten bis zum Löschen des Servers; abgerechnet durch { $provider }).
azworkspace-vm-confirm-mismatch = Die angezeigten Daten stimmen nicht mit der ausgewählten Bestellung überein. Es wurde nichts bei { $provider } bestellt. Das Angebot erneut prüfen.
azworkspace-vm-confirm-tax = Hiermit starten Sie einen kostenpflichtigen Server bei { $provider }: { $size }, { $system }, { $place } für { $price } { $currency } im Monat zzgl. Steuern (laufende Kosten bis zum Löschen des Servers; abgerechnet durch { $provider }).
azworkspace-vm-delete-confirm = Das löscht den Server { $name } ({ $address }) bei { $provider }. Alles darauf geht verloren. Sie können es nicht rückgängig machen.
azworkspace-vm-delete-no-server = Azlin hat für { $name } keinen Server zum Löschen.
azworkspace-vm-delete-not-ours = { $name } ist kein Server, den Azlin gemacht hat. Azlin löscht ihn nicht.
azworkspace-vm-err-account-step = { $provider } verlangt zuerst etwas vom Konto, zum Beispiel einen Zahlweg oder eine Prüfung. Dort das Konto öffnen.
azworkspace-vm-err-duplicate = { $provider } sagt, dass dieser Name oder Schlüssel schon da ist: { $message }
azworkspace-vm-err-invalid = { $provider } hat die Anfrage nicht angenommen (Status { $status }): { $message }
azworkspace-vm-err-not-found = { $provider } kennt nicht, wonach wir gefragt haben.
azworkspace-vm-err-other = { $provider } hat mit Status { $status } geantwortet: { $message }
azworkspace-vm-err-permission = Das Token ist gut, aber { $provider } erlaubt ihm das nicht. Ein neues Token mit Schreibrechten erstellen.
azworkspace-vm-err-quota = Das Konto bei { $provider } hat das Serverlimit erreicht. Bei { $provider } eine Erhöhung beantragen oder einen nicht mehr benötigten Server löschen.
azworkspace-vm-err-rate = { $provider } bittet uns, { $seconds } Sekunden zu warten. Dann noch einmal versuchen.
azworkspace-vm-err-server = { $provider } hatte ein Problem auf seiner Seite (Status { $status }). Es kann sein, dass es getan hat, was wir verlangt haben, oder auch nicht.
azworkspace-vm-err-token = { $provider } hat das Token nicht angenommen. Es noch einmal einfügen oder ein neues machen.
azworkspace-vm-err-unavailable = { $provider } kann diesen Server jetzt nicht machen: { $message } Eine andere Größe oder einen anderen Ort wählen.
azworkspace-vm-gone = { $provider } kennt den Server { $name } nicht mehr.
azworkspace-vm-id-bad = Ungültige Server-ID; wurde nicht verwendet.
azworkspace-vm-image-missing = { $provider } führt { $image } jetzt nicht. Ein anderes System oder einen anderen Anbieter wählen.
azworkspace-vm-ip-not-address = „{ $text }“ ist keine IP-Adresse. Nur die Zahlen einfügen, zum Beispiel 203.0.113.10.
azworkspace-vm-ip-private = { $address } kann kein Server im Internet sein ({ $kind }). Die öffentliche Adresse vom Anbieter einfügen.
azworkspace-vm-ip-too-long = Das ist zu lang für eine Adresse. Erlaubt sind höchstens { $max } Zeichen.
azworkspace-vm-ipv4-extra = { $provider } berechnet die IPv4-Adresse extra.
azworkspace-vm-ipv4-included = Die IPv4-Adresse ist im Preis enthalten.
azworkspace-vm-journal-unreadable = Die Liste der Server lässt sich nicht lesen. Bestellungen bleiben gesperrt, bis im Anbieterkonto nachgesehen wurde.
azworkspace-vm-journal-write = Die Liste der Server lässt sich nicht speichern. Keine Bestellung aufgegeben.
azworkspace-vm-key-bad = Der SSH-Schlüssel ist kein gültiger öffentlicher Schlüssel. Keine Bestellung aufgegeben.
azworkspace-vm-order-button = Für { $price } { $currency } im Monat bestellen
azworkspace-vm-order-gone = { $provider } bietet diese Größe in { $place } nicht mehr an. Keine Bestellung aufgegeben.
azworkspace-vm-order-no-price = { $provider } hat keinen Preis genannt. Keine Bestellung aufgegeben.
azworkspace-vm-order-open = Die Bestellung von { $name } bei { $provider } ist noch offen. Zuerst ansehen. Keine doppelte Bestellung aufgegeben.
azworkspace-vm-order-out-of-stock = { $provider } hat in { $place } gerade nichts auf Lager. Keine Bestellung aufgegeben.
azworkspace-vm-over-cap = { $price } { $currency } sind mehr als die Grenze von { $cap } { $currency } für einen Server. Keine Bestellung aufgegeben. Die Grenze lässt sich in den Einstellungen erhöhen.
azworkspace-vm-over-total = Die Server kosten bereits { $committed } { $currency } pro Monat. Weitere { $price } { $currency } würden das Limit von { $cap } { $currency } überschreiten; es wurde nichts bestellt. Das Limit lässt sich in den Einstellungen anpassen.
azworkspace-vm-poll-timeout = Der Server wird nach { $minutes } Minuten noch erstellt. Azlin prüft erneut, beim Öffnen.
azworkspace-vm-port25-ask-form = Den Support von { $provider } bitten, den ausgehenden Port 25 zu öffnen. Sagen, wofür: ein Mailserver für die eigene Domain. Sagen, dass SPF, DKIM und DMARC gesetzt sind.
azworkspace-vm-port25-ask-month = { $provider } nach einem Monat und der ersten bezahlten Rechnung bitten, die Ports 25 und 465 zu öffnen. In der Konsole die Grenzen öffnen und um die Änderung bitten.
azworkspace-vm-port25-ask-never = { $provider } bietet keinen Weg, Port 25 zu öffnen. Die Mail über ein Relay auf Port 587 senden oder einen anderen Anbieter nehmen.
azworkspace-vm-port25-ask-ticket = Ein Ticket bei { $provider } öffnen und sagen, wofür die Mail ist: die eigene Domain, mit SPF und DKIM, und ein kleines Volumen. Dort wird jeder Fall einzeln entschieden.
azworkspace-vm-port25-form = { $provider } kann Port 25 bei einem neuen Konto schließen. Der Support öffnet ihn nach einem kurzen Formular. Bis dahin kann der Server Mail empfangen, aber nicht senden.
azworkspace-vm-port25-month = { $provider } sperrt Port 25 bei neuen Servern. Nach einem Monat Betrieb und einer bezahlten ersten Rechnung wird er auf Anfrage geöffnet; bis dahin kann der Server Mails empfangen, aber nicht senden.
azworkspace-vm-port25-never = { $provider } sperrt die Mail-Ports 25, 465 und 587 dauerhaft auf allen Servern. Dieser Server eignet sich für Seiten und Runner, aber nicht für direkten Mailversand.
azworkspace-vm-port25-ticket = { $provider } sperrt Port 25 bei neuen Servern. Die Anfrage geht per Support-Ticket, und dort wird im Einzelfall entschieden; bis dahin kann der Server Mails empfangen, aber nicht senden.
azworkspace-vm-ptr-app = Azlin setzt den Reverse-Namen der Adresse.
azworkspace-vm-ptr-fix-app = Azlin setzt ihn, wenn der Server bereit ist. Zeigt sich ein Problem, den Reverse-Namen im Panel von { $provider } auf den Mail-Namen setzen.
azworkspace-vm-ptr-fix-panel = Ihn im Panel von { $provider } setzen. Den Server öffnen, seine Netzwerk-Einstellungen öffnen und den Mail-Namen als Reverse-Namen eintragen.
azworkspace-vm-ptr-fix-record = Zuerst den Adress-Eintrag des Mail-Namens anlegen. Dann setzt Azlin den Reverse-Namen. { $provider } will den Eintrag, bevor es den Reverse-Namen annimmt.
azworkspace-vm-ptr-fix-rename = Den Server im Panel von { $provider } genau wie den Mail-Namen nennen. { $provider } nimmt den Namen des Servers als Reverse-Namen.
azworkspace-vm-ptr-panel = Der Reverse-Name wird im Panel von { $provider } gesetzt. Die Prüfliste zeigt, wo.
azworkspace-vm-ptr-record = Azlin setzt den Reverse-Namen, wenn der Adress-Eintrag des Mail-Namens da ist. { $provider } will ihn zuerst.
azworkspace-vm-ptr-rename = Azlin nennt den Server nach dem Mail-Namen. { $provider } nimmt das als Reverse-Namen.
azworkspace-vm-random-failed = Das System hat keine Zufallszahlen für den Namen des Servers gegeben. Keine Bestellung aufgegeben.
azworkspace-vm-rdns-name-bad = Das ist kein gültiger Hostname für Reverse-DNS.
azworkspace-vm-rdns-no-server = Der Server hat noch keine Adresse. Der Reverse-Name wird gesetzt, wenn er eine hat.
azworkspace-vm-scope-digitalocean = Im Konto bei { $provider } ein Token mit eigenen Berechtigungen erstellen. Ihm diese geben: Droplets anlegen, lesen und löschen, SSH-Schlüssel lesen und anlegen, Images lesen, Regionen lesen und Größen lesen.
azworkspace-vm-scope-hetzner = In der Konsole von { $provider } ein Projekt öffnen und ein API-Token mit Lesen und Schreiben machen. Das Token gehört nur zu diesem Projekt.
azworkspace-vm-scope-linode = Im Cloud Manager ein persönliches Zugriffstoken erstellen. Ihm Lesen und Schreiben für Linodes und für IPs geben und sonst nichts.
azworkspace-vm-scope-none = Dieser Anbieter hat kein Token. Die Bestellung läuft auf seiner eigenen Seite.
azworkspace-vm-scope-vultr = Im Konto bei { $provider } den Bereich API öffnen und einen Schlüssel machen. Ein Schlüssel von { $provider } hat die Rechte des ganzen Kontos, also gut aufbewahren. Azlin hält ihn im Schlüsselspeicher dieses Computers.
azworkspace-vm-tax-excluded = Der Preis ist ohne Steuer. Die Steuer kommt auf die Rechnung dazu.
azworkspace-vm-tax-included = Die Steuer ist im Preis enthalten.
azworkspace-vm-tax-unknown = Der Shop sagt nicht, ob der Preis die Steuer enthält.
azworkspace-vm-token-keyring = Das Token für { $provider } konnte nicht im Schlüsselspeicher dieses Computers gehalten werden. Beim nächsten Mal noch einmal einfügen.
azworkspace-vm-token-shape = Ungültiges Token: Keine Leerzeichen erlaubt, höchstens { $max } Zeichen.
azworkspace-vm-unknown = Wir wissen noch nicht, ob die Bestellung von { $name } bei { $provider } geklappt hat. Dort im Konto nachsehen.
azworkspace-vm-unreachable = { $provider } ist nicht erreichbar. Die Verbindung prüfen.
azworkspace-vm-url-refused = Die Adresse von { $provider } ist nicht erlaubt. Erlaubt ist nur https.
azworkspace-vm-watch-blocked = Der Shop hat unseren Blick abgelehnt (Status { $status }). Azlin wartet länger, bevor es wieder nachsieht.
azworkspace-vm-watch-challenge = Der Shop hat eine Prüfung verlangt, ob ein Mensch da ist. Azlin hört auf nachzusehen. Den Shop im Browser öffnen.
azworkspace-vm-watch-in-stock = { $name } in { $city } ist für { $price } USD im Monat auf Lager. Jetzt die Bestellseite öffnen.
azworkspace-vm-watch-interval = Azlin sieht höchstens einmal in { $min } Minuten nach.
azworkspace-vm-watch-layout = Die Bestellseite des Shops sieht jetzt anders aus. Azlin kann sie nicht lesen. Den Shop im Browser öffnen.
azworkspace-vm-watch-status = Der Shop hat mit Status { $status } geantwortet. Azlin wartet und sieht wieder nach.
azworkspace-vm-watch-unreachable = Der Shop ist nicht erreichbar. Azlin sieht später wieder nach.

# Port 25 facts of the providers, the ticket text, the lights and the provider list of "Get a server"
azworkspace-vm-ask-account-age = Zuerst ein Monat Laufzeit.
azworkspace-vm-ask-domains = Die Domainnamen, von denen die Mail gesendet wird.
azworkspace-vm-ask-identity = Ein Identitätsnachweis.
azworkspace-vm-ask-name = Vor- und Nachname.
azworkspace-vm-ask-paid-invoice = Die erste Rechnung, bezahlt.
azworkspace-vm-ask-payment = Ein Nachweis des Zahlwegs.
azworkspace-vm-ask-reverse-dns = Ein Reverse-Name, der zum Mail-Namen passt.
azworkspace-vm-ask-spf-dkim-dmarc = SPF, DKIM und DMARC sind für die Domain eingerichtet.
azworkspace-vm-ask-use-case = Verwendungszweck des Mailservers
azworkspace-vm-ask-volume = Geschätztes E-Mail-Aufkommen.
azworkspace-vm-chan-in-smtp = Mail hinein (Port 25)
azworkspace-vm-chan-in-ssh = SSH hinein (Port 22)
azworkspace-vm-chan-in-web = Web hinein (Ports 80 und 443)
azworkspace-vm-chan-out-465 = Mail an ein Relay (Port 465)
azworkspace-vm-chan-out-587 = Mail an ein Relay (Port 587)
azworkspace-vm-chan-out-https = HTTPS hinaus (Port 443)
azworkspace-vm-chan-out-smtp = Mail hinaus (Port 25)
azworkspace-vm-light-closed = Geschlossen
azworkspace-vm-light-closed-at-first = Zuerst geschlossen
azworkspace-vm-light-covers-mail-in = Port 25 hinein und die Web-Ports für den Mail-Namen.
azworkspace-vm-light-covers-mail-out = Port 25 hinaus. Die Ports 587 und 465 sind der Weg über ein Relay.
azworkspace-vm-light-covers-pages-in = Die Web-Ports 80 und 443 hinein.
azworkspace-vm-light-covers-pages-out = HTTPS hinaus
azworkspace-vm-light-covers-runner-in = SSH hinein
azworkspace-vm-light-covers-runner-out = HTTPS hinaus, zum Code-Host und zu den Registries.
azworkspace-vm-light-inbound = Eingehend
azworkspace-vm-light-not-known = Unbekannt
azworkspace-vm-light-open = Offen
azworkspace-vm-light-outbound = Ausgehend
azworkspace-vm-light-source-both = Einige Wege wurden am { $day } mit einem Ihrer Server geprüft. Für den Rest gilt das Wort von { $provider }.
azworkspace-vm-light-source-measured = Am { $day } mit einem Ihrer Server geprüft.
azworkspace-vm-light-source-provider = Das Wort von { $provider }, am { $day } auf seinen Seiten gelesen.
azworkspace-vm-light-unverified = Nicht jede Angabe hier wurde auf einer Seite von { $provider } gelesen. Die Angabe kann falsch sein.
azworkspace-vm-light-why-closed = { $provider } hält diesen Port dauerhaft geschlossen.
azworkspace-vm-light-why-closed-at-first = { $provider } hat das auf einem neuen Server geschlossen. Die Öffnung lässt sich beantragen.
azworkspace-vm-light-why-not-known = Wir konnten nicht herausfinden, wie { $provider } das handhabt.
azworkspace-vm-light-why-open = { $provider } hat das auf einem neuen Server offen.
azworkspace-vm-reach-blocked = Geschlossen, und der Anbieter öffnet es nicht
azworkspace-vm-reach-capped = Offen, aber für einen Mail-Server zu stark begrenzt
azworkspace-vm-reach-closed-at-first = Zuerst geschlossen, kann aber geöffnet werden
azworkspace-vm-reach-disputed = Die Seiten des Anbieters widersprechen sich
azworkspace-vm-reach-open = Offen
azworkspace-vm-reach-relay-only = Nur offen für ein Relay mit Anmeldung
azworkspace-vm-reach-unknown = Unbekannt
azworkspace-vm-role-mail = Mail-Server
azworkspace-vm-role-pages = Pages-Server
azworkspace-vm-role-runner = Build-Runner
azworkspace-vm-ticket-domain-bad = Kein gültiger Domainname für den Mailversand.
azworkspace-vm-ticket-name-cut = Der Name wurde auf { $max } Zeichen gekürzt.
azworkspace-vm-ticket-need-name = { $provider } will den Vor- und Nachnamen in der Anfrage. Zuerst eintragen.
azworkspace-vm-ticket-none = { $provider } hat dafür keine schriftliche Anfrage. Die Seite nutzen, die genannt wird.
azworkspace-vm-ticket-purpose-cut = Der Text wurde auf { $max } Zeichen gekürzt.
azworkspace-vm-ticket-purpose-empty = Kurz beschreiben, wofür der Server genutzt wird.
azworkspace-vm-ticket-volume-cut = Nachrichtenanzahl auf { $max } pro Tag gesenkt, damit es als kleines Volumen gilt.
azworkspace-vm-wait-days = Bis zu { $days } Tage.
azworkspace-vm-wait-hours = Bis zu { $hours } Stunden.
azworkspace-vm-wait-instant = Sofort
azworkspace-vm-wait-month = Nach einem Monat Laufzeit und einer bezahlten ersten Rechnung.
azworkspace-vm-wait-unstated = Der Anbieter sagt nicht, wie lange es dauert.
azworkspace-vm-way-checkbox = Nach der Identitätsprüfung selbst im Panel von { $provider } einschalten.
azworkspace-vm-way-not-at-all = { $provider } öffnet diesen Port nicht.
azworkspace-vm-way-not-needed = Port 25 ist bereits offen.
azworkspace-vm-way-panel-rule = Die Regel, die ihn sperrt, aus der Firewall im Panel von { $provider } entfernen.
azworkspace-vm-way-phone = Den Kundendienst von { $provider } anrufen.
azworkspace-vm-way-ticket = Eine Anfrage an den Support von { $provider } senden.
azworkspace-vm-way-unknown = Wir wissen noch nicht, wie { $provider } ihn öffnet. Den Support fragen.
azworkspace-vm-way-wait-then-request = { $provider } öffnet ihn nach einem Monat Laufzeit und einer bezahlten ersten Rechnung. Dann eine Anfrage senden.
azworkspace-vm-orderway-api = Azlin bestellt den Server nach Ihrer Bestätigung.
azworkspace-vm-orderway-facts = Azlin bestellt hier nicht. Zum Vergleichen steht hier, was das Netz erlaubt.
azworkspace-vm-orderway-guided = Die Bestellung läuft auf der Seite des Anbieters. Azlin wartet, bis der Server erscheint.
azworkspace-vm-stock-in = Auf Lager
azworkspace-vm-stock-none = Nicht über Azlin bestellbar
azworkspace-vm-stock-out = Nicht auf Lager
azworkspace-vm-stock-unknown = Lagerstand unbekannt
azworkspace-vm-ask-spf = Ein SPF-Eintrag für die Domain.
# Ausgehende E-Mails über ein Relay (WS-29)
azworkspace-relay-plain-truth = Ein Relay versendet die E-Mails. Es sieht jede Nachricht, die gesendet wird, solange sie durchläuft. Es kostet Geld. Es hat eine eigene Anmeldung und eigene Regeln für neue Absender. Ohne Relay sendet der Server die E-Mails direkt.
azworkspace-relay-setup-invalid = Die Einstellungen für das Relay sind nicht gültig: { $field }.
azworkspace-relay-too-many = Höchstens { $max } Relays lassen sich einrichten.
azworkspace-relay-settings-unreadable = Relay-Einstellungen konnten nicht gelesen werden; keine Änderungen vorgenommen.
azworkspace-relay-secret-invalid = Der Schlüssel oder das Passwort für das Relay ist leer, zu lang oder enthält einen Zeilenumbruch. Es noch einmal einfügen.
azworkspace-relay-keyring = Azlin kann den Schlüssel für das Relay nicht im Schlüsselspeicher dieses Computers aufbewahren.
azworkspace-relay-secret-unreadable = Der gespeicherte Schlüssel für das Relay lässt sich nicht lesen. Ihn noch einmal einfügen.
azworkspace-relay-check-rdns-not-needed = Der Reverse-DNS-Name des Servers spielt hier keine Rolle: { $host } sendet die Mails über eigene Adressen.
azworkspace-relay-check-spf-ok = Der SPF-Eintrag nennt { $name }: { $include }.
azworkspace-relay-check-spf-missing = Der SPF-Eintrag nennt { $name } noch nicht. { $include } hinzufügen. Ohne diesen Eintrag zweifeln manche Mailserver an den E-Mails.
azworkspace-relay-check-spf-none = { $name } verlangt keine Änderung am SPF-Eintrag.
azworkspace-relay-check-spf-own = Die Betreiber des Relays ({ $name }) fragen, ob der SPF-Eintrag dafür einen Zusatz braucht.
azworkspace-relay-get-ses = In der Amazon-SES-Konsole die SMTP-Einstellungen öffnen und SMTP-Zugangsdaten erstellen. Das sind nicht die AWS-Zugriffsschlüssel. Jede Region hat eigene.
azworkspace-relay-get-mailgun = Bei Mailgun Sending öffnen, dann Domain settings, dann SMTP credentials. Jede Absender-Domain hat eigene Zugangsdaten.
azworkspace-relay-get-postmark = Bei Postmark den Server und seine Einstellungen öffnen und SMTP einschalten. Das Server-Token ist Benutzername und Passwort zugleich.
azworkspace-relay-get-sendgrid = Bei SendGrid einen API-Schlüssel erstellen, der E-Mails senden darf. Der Benutzername ist immer apikey. Der Schlüssel ist das Passwort.
azworkspace-relay-get-brevo = Bei Brevo SMTP und API öffnen, dann SMTP. Den dort gezeigten Login nehmen und einen SMTP-Schlüssel erstellen. Ein API-Schlüssel funktioniert hier nicht.
azworkspace-relay-get-mailjet = Bei Mailjet die SMTP-Einstellungen des Kontos öffnen. Der API-Schlüssel ist der Benutzername. Der geheime Schlüssel ist das Passwort.
azworkspace-relay-get-smtp2go = Bei SMTP2GO im Konto einen SMTP-Benutzer erstellen. Hier seinen Namen und sein Passwort eintragen.
azworkspace-relay-get-resend = Bei Resend einen API-Schlüssel erstellen. Der Benutzername ist immer resend. Der Schlüssel ist das Passwort.
azworkspace-relay-probe-ready = { $host } hat auf Port { $port } geantwortet, schützt die Verbindung und hat die Anmeldung angenommen.
azworkspace-relay-probe-blocked = Der Server erreicht { $host } auf Port { $port } nicht. Der Hosting-Anbieter hält diesen Port vielleicht geschlossen. Port 2525 oder 465 versuchen, oder das Relay nach einem anderen Port fragen.
azworkspace-relay-probe-not-smtp = Bei { $host } auf Port { $port } antwortet etwas, aber es ist kein Mailserver. Host und Port prüfen.
azworkspace-relay-probe-no-tls = { $host } bietet auf Port { $port } keine geschützte Verbindung an. Azlin sendet nie unverschlüsselt. Einen anderen Port versuchen.
azworkspace-relay-probe-tls-failed = Die geschützte Verbindung zu { $host } auf Port { $port } hat nicht funktioniert, oder das Zertifikat ist nicht in Ordnung. Azlin verweigert dann das Senden.
azworkspace-relay-probe-wrong-password = { $host } hat die Anmeldung abgelehnt. Den Benutzernamen prüfen und den Schlüssel oder das Passwort noch einmal einfügen.
azworkspace-relay-probe-try-later = { $host } ist gerade ausgelastet. In einigen Minuten noch einmal versuchen.
azworkspace-relay-probe-no-login = { $host } bietet auf Port { $port } keine Anmeldung an. Den Port prüfen.
azworkspace-relay-probe-unclear = Azlin konnte die Antwort von { $host } nicht lesen. Noch einmal versuchen.
azworkspace-relay-reply-delay = Das Relay verzögert die E-Mail (Code { $code }). Es versucht es von selbst noch einmal. Neue Absender werden anfangs oft gebremst.
azworkspace-relay-reply-login = Das Relay nimmt die Anmeldung nicht an (Code { $code }). Den Schlüssel oder das Passwort noch einmal einfügen.
azworkspace-relay-reply-sender = Das Relay akzeptiert diesen Absender noch nicht (Code { $code }). Zuerst die Domain oder Adresse beim Relay bestätigen.
azworkspace-relay-reply-refused = Das Relay hat eine Nachricht abgelehnt (Code { $code }). Auf der Seite des Relays zu diesem Code nachsehen.
azworkspace-relay-reply-unknown = Das Relay hat mit Code { $code } geantwortet. Azlin kennt diese Antwort nicht.
azworkspace-rep-dnsbl-terms = Die kostenlosen Sperrlisten sind für geringe Nutzung gedacht. Ein Unternehmen, das viele E-Mails sendet, braucht womöglich den bezahlten Dienst einer Liste.
azworkspace-rep-dnsbl-listed = { $list } listet { $subject } (Antwort { $code }). Manche Mailserver lehnen E-Mails deshalb ab. Die Ursache auf der Seite der Liste prüfen, das Problem beheben und danach die Austragung beantragen.
azworkspace-rep-dnsbl-refused = { $list } hat die Frage nicht beantwortet. Die Liste lehnt Fragen ab, die über große öffentliche Resolver kommen oder zu häufig sind. Das ist kein Eintrag auf der Liste.
azworkspace-rep-dnsbl-clear = Keine der { $count } Sperrlisten listet den Server.
azworkspace-rep-dnsbl-clear-some = { $count } geprüfte Sperrlisten listen den Server nicht.
azworkspace-rep-dnsbl-unclear = { $lists } konnte nicht abgefragt werden (dies bedeutet keine Listung). Später erneut versuchen.
azworkspace-rep-dmarc-unreadable = Dieser DMARC-Bericht konnte nicht gelesen werden.
azworkspace-rep-dmarc-none-yet = Noch keine DMARC-Berichte vorhanden. Große Anbieter senden täglich Berichte, sobald E-Mails an sie gehen.
azworkspace-rep-dmarc-good = { $percent } % von { $messages } E-Mails haben DMARC bestanden, in { $reports } Berichten.
azworkspace-rep-dmarc-some-fail = Nur { $percent } % von { $messages } E-Mails haben DMARC bestanden, in { $reports } Berichten. Die Absender, die durchfallen, stehen unten.
azworkspace-rep-dmarc-own-fails = { $failed } von { $messages } E-Mails des Servers { $ip } haben DMARC nicht bestanden. Prüfen, ob DKIM die E-Mails signiert und ob SPF den Server nennt.
azworkspace-rep-dmarc-other-fails = { $failed } von { $messages } E-Mails von { $ip } haben DMARC nicht bestanden. Diese Adresse ist nicht der Server. Es kann eine Weiterleitung sein oder jemand, der im Domainnamen sendet.
azworkspace-rep-dmarc-ok = DMARC ist bei { $name } gesetzt. Die Richtlinie ist { $policy }.
azworkspace-rep-dmarc-ok-none = DMARC ist für { $name } auf p=none (nur Beobachtung) gesetzt. Nach einigen Wochen sauberer Berichte lässt sich auf p=quarantine umstellen.
azworkspace-rep-dmarc-missing = Bei { $name } gibt es keinen DMARC-Eintrag. Große Anbieter vertrauen einer Domain mehr, wenn sie einen hat. Die Einträge des DNS-Schritts hinzufügen.
azworkspace-rep-dmarc-wrong = Der DMARC-Eintrag bei { $name } ist nicht der, den Azlin erstellt hat. Er lautet: { $found }
azworkspace-rep-rdns-relay = Nicht nötig: Die E-Mails laufen über das Relay, daher spielt der Reverse-DNS-Name dieses Servers keine Rolle.
azworkspace-rep-rdns-ok = Die Adresse { $ip } nennt { $host }, und { $host } gibt { $ip } zurück.
azworkspace-rep-rdns-other-name = Die Adresse { $ip } zeigt auf { $host }, der Mailserver heißt jedoch { $wanted }. Den Hoster bitten, Reverse-DNS auf { $wanted } zu ändern.
azworkspace-rep-rdns-not-confirmed = Die Adresse { $ip } zeigt auf { $names }, dieser Name löst jedoch nicht wieder auf { $ip } auf. Den Hoster bitten, Reverse-DNS auf { $wanted } zu setzen.
azworkspace-rep-rdns-missing = Die Adresse { $ip } hat keinen Reverse-DNS-Eintrag. Viele Anbieter lehnen E-Mails eines solchen Servers ab. Den Hoster bitten, Reverse-DNS auf { $wanted } zu setzen.
azworkspace-rep-rdns-unknown = Azlin konnte den Rückwärtsnamen von { $ip } nicht abfragen. Später noch einmal versuchen.
azworkspace-rep-dns-unknown = Azlin konnte DNS nicht nach { $name } fragen. Später noch einmal versuchen.
azworkspace-rep-spf-ok = SPF ist bei { $name } gesetzt.
azworkspace-rep-spf-missing = Bei { $name } gibt es keinen SPF-Eintrag. Ohne ihn sortieren viele Anbieter die E-Mails als Spam aus. Die Einträge des DNS-Schritts hinzufügen.
azworkspace-rep-spf-wrong = Der SPF-Eintrag bei { $name } lautet anders: { $found } E-Mails des Servers bestehen die Prüfung womöglich nicht. Der DNS-Schritt zeigt den Eintrag, den Azlin möchte.
azworkspace-rep-dkim-ok = DKIM ist bei { $name } gesetzt.
azworkspace-rep-dkim-missing = Der DKIM-Schlüssel steht bei { $name } nicht in DNS. Die E-Mails sind signiert, aber ein Anbieter kann die Signatur nicht prüfen. Die Einträge des DNS-Schritts hinzufügen.
azworkspace-rep-dkim-wrong = Der DKIM-Schlüssel bei { $name } ist nicht der, den der Server erstellt hat: { $found } E-Mails bestehen die Prüfung womöglich nicht.
azworkspace-rep-tls-relay = Die Verbindung zum Relay ist geschützt.
azworkspace-rep-tls-plain = { $percent } % der letzten { $mails } E-Mails gingen ohne geschützte Verbindung hinaus. Der andere Server bot keinen Schutz an.
azworkspace-rep-tls-ok = { $percent } % der letzten { $mails } E-Mails wurden über eine geschützte Verbindung gesendet.
azworkspace-rep-delivery-early = Bisher { $mails } E-Mails mit einem Ergebnis. Für eine Quote braucht es mindestens { $needed }. Es ist zu früh, um zu sagen, wie die Zustellung läuft.
azworkspace-rep-delivery-ok = Die Zustellung sieht gesund aus: { $bounced } % von { $mails } E-Mails kamen zurück und { $deferred } % wurden verzögert.
azworkspace-rep-delivery-bounces = Zu viele E-Mails kommen zurück: { $bounced } % von { $mails }. Die anderen Server lehnen sie endgültig ab. Die Adressen, an die gesendet wird, und die Prüfungen oben prüfen.
azworkspace-rep-delivery-some-bounces = Einige E-Mails kommen zurück: { $bounced } % von { $mails }. Ein paar falsche Adressen sind normal. Wenn es mehr wird, die Prüfungen oben ansehen.
azworkspace-rep-delivery-deferred = Empfängerserver verzögern { $deferred } % der Zustellversuche vorübergehend. Neue Server werden anfangs oft gedrosselt. Einige Tage lang weniger senden.
azworkspace-rep-warmup-relay = Das Aufwärmen ist Sache des Relays. Dessen Regeln für neue Absender befolgen.
azworkspace-rep-warmup-new = Der Server ist { $days } Tage alt. Langsam beginnen, mit einigen Dutzend E-Mails pro Tag an bekannte Kontakte, und das Volumen über Wochen hinweg steigern.
azworkspace-rep-warmup-growing = Der Server ist { $days } Tage alt. Das Versandvolumen weiterhin schrittweise steigern und Massenmails an neue Adressen vermeiden.
azworkspace-rep-card-gmail-title = Gmail Postmaster Tools
azworkspace-rep-card-gmail-body = Google zeigt Absendern in den Postmaster Tools Spam-Rate und Domain-Ruf. Nötig sind ein kostenloses Konto und ein DNS-Eintrag als Nachweis der Domain.
azworkspace-rep-card-snds-title = Microsoft Smart Network Data Services
azworkspace-rep-card-snds-body = Microsoft zeigt Server-Inhabern über SNDS, wie Outlook und Hotmail ihre Mails bewerten. Nötig sind ein kostenloses Konto und eine Adressbestätigung.
azworkspace-port25-open = Der Server kann E-Mails senden. Der ausgehende Port 25 ist offen.
azworkspace-port25-shut = Der Server kann E-Mails empfangen, aber noch nicht senden. Anbieter sperren ausgehenden Port 25 anfangs meist.
azworkspace-port25-unclear = Azlin konnte nicht feststellen, ob der Server E-Mails senden kann. Gleich noch einmal versuchen.


# Pages: the words of the model (refusals, states, notes).
azworkspace-pages-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen die Seiten ändern.
azworkspace-pages-unknown = Seite nicht gefunden
azworkspace-pages-limit-pages = Ein Arbeitsbereich hält höchstens { $max } Seiten.
azworkspace-pages-limit-vms = Eine Seite darf von höchstens { $max } Webservern ausgeliefert werden.
azworkspace-pages-file-empty = Die Datei der Seite wählen.
azworkspace-pages-file-too-long = Der Dateiname darf höchstens { $max } Zeichen lang sein.
azworkspace-pages-file-not-sdt = Die Datei muss auf .sdt enden.
azworkspace-pages-file-name = Nur den Dateinamen ohne Ordnerpfad eingeben.
azworkspace-pages-file-exists = Die Datei { $file } ist schon eine Seite.
azworkspace-pages-name-empty = Der Seite einen Namen geben.
azworkspace-pages-name-exists = Eine Seite namens { $name } steht schon in der Liste.
azworkspace-pages-mode-link = Link
azworkspace-pages-mode-proxy = Proxy
azworkspace-pages-mode-cleared-proxy = Die Adresse und die Webserver der Seite wurden entfernt. Eine Link-Seite hat keine.
azworkspace-pages-mode-cleared-link = Der Freigabe-Link der Seite wurde entfernt. Eine Proxy-Seite wird unter ihrer eigenen Adresse ausgeliefert.
azworkspace-pages-address-empty = Die Adresse der Seite eingeben.
azworkspace-pages-address-invalid = { $name } ist keine gültige Webadresse. Einen Namen wie www.example.org nehmen.
azworkspace-pages-address-exists = Die Adresse { $name } gehört zu einer anderen Seite.
azworkspace-pages-address-needs-proxy = Nur eine Proxy-Seite hat eine Adresse. Eine Link-Seite ist ihr Freigabe-Link.
azworkspace-pages-vm-needs-proxy = Nur eine Proxy-Seite wird von Webservern ausgeliefert.
azworkspace-pages-vm-not-a-vm = Dieser Server ist kein Webserver.
azworkspace-pages-link-needs-link = Nur eine Link-Seite hat einen Freigabe-Link.
azworkspace-pages-link-empty = Den Freigabe-Link einfügen.
azworkspace-pages-link-too-long = Ein Freigabe-Link hat höchstens { $max } Zeichen.
azworkspace-pages-link-spaces = Im Link steht ein Leerzeichen oder ein Zeilenumbruch. Ihn noch einmal einfügen, in einem Stück.
azworkspace-pages-link-not-https = Ein Freigabe-Link beginnt mit https://.
azworkspace-pages-link-credentials = Im Link steht ein Benutzername. Ein Freigabe-Link hat keinen.
azworkspace-pages-link-host = Die Adresse im Link ist kein Servername.
azworkspace-pages-link-query = Im Link steht ein ? vor dem #. Den Link so einfügen, wie er erstellt wurde.
azworkspace-pages-link-no-key = Dem Link fehlt der Teil nach dem #, er kann keine Seite öffnen. Den ganzen Link einfügen.
azworkspace-pages-link-key = Hinter dem # fehlt der Schlüssel. Den vollständigen Freigabe-Link einfügen.
azworkspace-pages-link-manifest = Die Manifest-Adresse im Link muss mit https:// beginnen.
azworkspace-pages-version-unknown = Die Version { $version } steht nicht in der Liste.
azworkspace-pages-no-older = Es gibt keine ältere Version zum Zurückgehen.
azworkspace-pages-state-no-link = Noch kein Freigabe-Link
azworkspace-pages-state-link-ok = Wird über den Freigabe-Link ausgeliefert
azworkspace-pages-state-no-address = Noch keine Adresse
azworkspace-pages-state-no-vm = Noch kein Webserver
azworkspace-pages-state-vm-down = { $vm } antwortet nicht
azworkspace-pages-state-vm-quiet = { $vm } braucht einen Blick
azworkspace-pages-state-cert-ended = Das Zertifikat ist abgelaufen
azworkspace-pages-state-cert-soon = { $days ->
    [0] Das Zertifikat läuft heute ab
    [one] Das Zertifikat läuft morgen ab
   *[other] Das Zertifikat läuft in { $days } Tagen ab
}
azworkspace-pages-state-no-version = Wartet auf die erste Version
azworkspace-pages-state-proxy-ok = Wird ausgeliefert
azworkspace-pages-vm-reporting = Meldet sich
azworkspace-pages-vm-no-report = Seit 2 Minuten keine Meldung
azworkspace-pages-vm-state-ok = Meldet sich
azworkspace-pages-vm-state-unknown = Noch nichts gehört
azworkspace-pages-clear-text = Der Proxy auf { $vm } liest diese Seite im Klartext.
azworkspace-pages-clear-text-many = Die Proxys auf { $vms } lesen diese Seite im Klartext.
azworkspace-pages-heal = { $count ->
    [one] Ein Eintrag der Seiten passte nicht mehr und wurde berichtigt.
   *[other] { $count } Einträge der Seiten passten nicht mehr und wurden berichtigt.
}

# Pages: the section, its tabs, the page, the sheets.
azworkspace-section-pages = Seiten
azworkspace-view-pages = Seiten
azworkspace-view-pages-vms = Webserver
azworkspace-view-links = Freigabe-Links
azworkspace-view-requests = Anfragen
# Die Anfragen: Personen senden dem Admin eine Seite
azworkspace-busy-requests = Anfragen werden gesucht
azworkspace-busy-requests-read = Die Seite wird geprüft
azworkspace-busy-requests-approve = Die Seite kommt auf die Server
azworkspace-busy-requests-refuse = Die Antwort wird gesendet
azworkspace-requests-place = Gemeinsames Laufwerk
azworkspace-requests-folder = Ordner des gemeinsamen Laufwerks
azworkspace-requests-folder-placeholder = /home/ada/Team
azworkspace-requests-name = Ihr Name
azworkspace-requests-name-placeholder = Ada Admin
azworkspace-requests-take = Anfragen annehmen
azworkspace-requests-me = { $name }, Code { $code }
azworkspace-requests-look = Jetzt prüfen
azworkspace-requests-stop = Keine Anfragen mehr annehmen
azworkspace-requests-title = { $count ->
    [one] 1 Anfrage
   *[other] { $count } Anfragen
}
azworkspace-requests-none = Keine Anfragen
azworkspace-requests-head = { $host }, Version { $version }
azworkspace-requests-from = Von { $name }, { $date }
azworkspace-requests-new-sender = Neuer Absender
azworkspace-requests-taken-name = Diesen Namen hat ein anderer Schlüssel
azworkspace-requests-removed = Von einer entfernten Person
azworkspace-requests-lost-device = Von einem verlorenen Gerät
azworkspace-requests-review = Prüfen
azworkspace-requests-open = Offen
azworkspace-requests-replaced = Durch eine neuere ersetzt
azworkspace-requests-expired = Abgelaufen
azworkspace-requests-withdrawn = Zurückgezogen
azworkspace-requests-answered = Beantwortet
azworkspace-requests-unreadable = { $count ->
    [one] 1 Anfrage ist nicht lesbar.
   *[other] { $count } Anfragen sind nicht lesbar.
}
azworkspace-requests-more = Es gibt mehr Anfragen, als die Liste fasst.
azworkspace-requests-waiting = Freigegeben, nicht auf allen Servern
azworkspace-requests-following = Spätere Versionen gehen von selbst live
azworkspace-requests-ask-again = Wieder fragen
azworkspace-requests-did-ask-again = { $host }: Spätere Versionen fragen wieder.
azworkspace-requests-put = Auf die Server bringen
azworkspace-requests-sheet = Was diese Seite verlangt
azworkspace-requests-checking = Die Seite wird geprüft.
azworkspace-requests-not-checked = Die Seite hat die Prüfung nicht bestanden.
azworkspace-requests-files = { $count ->
    [one] 1 Datei, { $size }
   *[other] { $count } Dateien, { $size }
}
azworkspace-requests-first = Erste Version
azworkspace-requests-compared-with = Verglichen mit Version { $version } vom { $date }: { $added } Dateien neu, { $changed } geändert, { $removed } entfernt
azworkspace-requests-older = Nicht neuer als die Live-Version
azworkspace-requests-nothing-new = Verlangt nichts Neues
azworkspace-requests-ends = Gültig bis { $date }
azworkspace-requests-other-owner = { $host } hat jetzt eine Seite von { $name }.
azworkspace-requests-unknown-live = { $host } hat eine Seite, Version { $version }, die dieser Computer nicht kennt. Freigeben ersetzt sie.
azworkspace-requests-unasked = Welche Seite jetzt unter diesen Adressen liegt, ist nicht bekannt.
azworkspace-requests-takes-over = Die Seite bekommt die gespeicherten Dateien und Geheimnisse, die die Server für diese Adresse aufbewahren.
azworkspace-requests-hidden = Die erste Version bleibt verborgen, bis Sie ihr einen Anteil der Besucher geben.
azworkspace-requests-new = Neu
azworkspace-requests-absent = Nicht verlangt: { $list }
azworkspace-requests-dropped = Nicht mehr verlangt
azworkspace-requests-opened = Nicht mehr geschlossen
azworkspace-requests-packages = Geänderte Pakete
azworkspace-requests-package-gone = { $name } entfernt
azworkspace-requests-goes-to = Geht an: { $networks }
azworkspace-requests-no-network = Noch liefert kein Server diese Seite aus.
azworkspace-requests-compared = Ich habe den Code mit { $name } verglichen
azworkspace-requests-later = Spätere Versionen, die nichts Neues verlangen, gehen ebenfalls live
azworkspace-requests-despite = Diese Version trotzdem freigeben
azworkspace-requests-approve = Freigeben
azworkspace-requests-refuse-open = Ablehnen ...
azworkspace-requests-refuse = Ablehnen
azworkspace-requests-reason = Grund
azworkspace-requests-reason-placeholder = Die Preisliste ist veraltet
azworkspace-requests-back = Zurück
azworkspace-requests-followed = { $host }: Version { $version } verlangt nichts Neues und ist live.
azworkspace-requests-did-approve = { $host }: Version { $version } ist freigegeben und auf den Servern.
azworkspace-requests-did-no-server = { $host }: Version { $version } ist freigegeben. Noch liefert kein Server sie aus.
azworkspace-requests-did-missed = { $host }: Version { $version } ist freigegeben. Nicht erreicht: { $missed }
azworkspace-requests-did-unsure = { $host }: Version { $version } ist freigegeben. Keine Antwort von { $unsure }. Bitte sehen Sie in der Liste der Server nach, ob es angekommen ist.
azworkspace-requests-did-missed-and-unsure = { $host }: Version { $version } ist freigegeben. Nicht erreicht: { $missed }. Keine Antwort von { $unsure }. Bitte sehen Sie in der Liste der Server nach, ob es angekommen ist.
azworkspace-requests-did-refuse = { $host }: Version { $version } ist abgelehnt.
azworkspace-requests-did-unsaid = { $host }: Version { $version } ist beantwortet. Das Laufwerk hat die Antwort noch nicht angenommen; sie wird bei der nächsten Prüfung gesendet.
azworkspace-requests-no-server = Noch liefert kein Server { $host } aus.
azworkspace-requests-old-server = Ein Server hat ein älteres azproxy ohne Freigaben. Aktualisieren Sie ihn und wählen Sie dann „Auf die Server bringen“.
azworkspace-requests-err-off = Es ist kein Ordner festgelegt.
azworkspace-requests-err-folder = Der Ordner { $folder } ist nicht da.
azworkspace-requests-err-name = Geben Sie Ihren Namen ein.
azworkspace-requests-err-reason = Geben Sie einen Grund ein.
azworkspace-requests-err-compare = Vergleichen Sie zuerst den Code mit dem Absender.
azworkspace-requests-err-out = Der Absender wurde entfernt oder hat das Gerät verloren. Wählen Sie zuerst „Diese Version trotzdem freigeben“.
azworkspace-requests-err-out-place = Der Absender von { $host } wurde entfernt oder hat das Gerät verloren. Die Version kommt nicht auf die Server.
azworkspace-requests-err-more = Öffnen Sie zuerst die ganze Liste.
azworkspace-requests-lost = Version { $version } ist freigegeben, aber ihre Kopie ist nicht lesbar. Neues ist nicht markiert.
azworkspace-requests-err-changed = Die Anfrage hat sich geändert. Öffnen Sie sie erneut.
azworkspace-requests-err-elsewhere = Dieser Computer nimmt die Anfragen nicht mehr an. Wählen Sie „Anfragen annehmen“, um sie hier anzunehmen.
azworkspace-requests-err-other-admin = Ein anderer Schlüssel hat diese Anfragen angenommen. Beenden Sie die Annahme und beginnen Sie neu.
azworkspace-requests-err-key = Der Steuerschlüssel ist nicht verfügbar: { $why }
azworkspace-requests-err-drive = Das gemeinsame Laufwerk hat nicht geantwortet: { $why }
azworkspace-requests-err-gone = Die Seite ist nicht mehr auf dem Laufwerk.
azworkspace-requests-err-other-file = Die Seite auf dem Laufwerk ist nicht die, die gesendet wurde.
azworkspace-requests-err-too-large = Die Seite ist zu groß: { $why }
azworkspace-requests-err-package = Die Seite hat die Prüfung nicht bestanden: { $why }
azworkspace-requests-err-statements = Die Datenbankanweisungen passen nicht zusammen: { $why }
azworkspace-requests-err-ledger = Die Liste der Freigaben ist beschädigt: { $why }
azworkspace-requests-err-other = Es hat nicht geklappt: { $why }
azworkspace-asks-hosts = Adressen
azworkspace-asks-app = App-Runner
azworkspace-asks-secrets = Geheimnisse
azworkspace-asks-storage = Speicher
azworkspace-asks-databases = Datenbank
azworkspace-asks-statements = Datenbankanweisungen
azworkspace-asks-outgoing = Ausgehende Hosts
azworkspace-asks-php-browser = Das PHP der Seite läuft im Browser, und Besucher können den Code lesen
azworkspace-asks-function = Serverfunktion { $name } für { $who }: { $code } ({ $rest })
azworkspace-asks-function-in = bekommt { $list }
azworkspace-asks-function-set = der Server setzt { $list }
azworkspace-asks-function-out = antwortet { $list }
azworkspace-asks-function-most = bis zu { $list }
azworkspace-asks-who-anyone = alle
azworkspace-asks-who-user = angemeldete Besucher
azworkspace-asks-mail-self = den Besucher
azworkspace-asks-out-server = Die Serverfunktion { $name } erreicht { $host }
azworkspace-asks-out-line = Über den Server zu { $host } ({ $kind }), für { $who }
azworkspace-asks-out-mail = Sendet Mails an { $to }, bis zu { $visitor } je Besucher und { $site } für die Seite
azworkspace-asks-exposed = Offen für andere
azworkspace-asks-closed = Geschlossen
azworkspace-asks-closed-deny = Niemand erreicht { $path }
azworkspace-asks-closed-preview = Nur ein Vorschau-Link erreicht { $path }
azworkspace-asks-closed-limit = Grenze für { $path }: { $visitor } je Adresse, { $site } für die Seite
azworkspace-asks-any-host = jedem Host
azworkspace-asks-program = { $name } { $version }, { $digest }
azworkspace-asks-database-dialect = Texte werden als { $name } gelesen
azworkspace-asks-value-fixed = Wert { $slot } ist immer { $value }
azworkspace-asks-value-set = Wert { $slot } ist { $claim } des Besuchers
azworkspace-asks-value-check = Wert { $slot } muss { $claim } des Besuchers sein
azworkspace-asks-value-free = Der Besucher wählt: { $slots }
azworkspace-asks-command = Befehl: { $command }
azworkspace-asks-memory = Arbeitsspeicher: { $mb } MB
azworkspace-asks-body = Uploads bis { $mb } MB
azworkspace-asks-request-seconds = Antworten dauern bis zu { $count } Sekunden
azworkspace-asks-cache = Cache bis { $mb } MB
azworkspace-asks-port = Port { $port } des Servers
azworkspace-asks-job = Aufgabe { $name }, { $when }, bis zu { $count } Sekunden: { $command }
azworkspace-asks-browser-app = Eine App im Browser des Besuchers
azworkspace-asks-storage-server = { $name } unter { $path }, bis zu { $mb } MB
azworkspace-asks-storage-browser = Im Browser des Besuchers, { $mb ->
    [0] ohne Grenze
   *[other] bis zu { $mb } MB
}
azworkspace-asks-database-write = { $name }: schreibt
azworkspace-asks-database-text = { $name }: SQL-Text der App
azworkspace-asks-database-handles = { $name }: nur die Anweisungen der Liste
azworkspace-asks-concurrency = Gleichzeitige Anfragen: { $count }
azworkspace-asks-database-rows = { $name }: bis zu { $count } Zeilen je Antwort
azworkspace-asks-database-rate = { $name }: bis zu { $count } Anweisungen in 10 Sekunden
azworkspace-asks-database-running = { $name }: bis zu { $count } Anweisungen gleichzeitig
azworkspace-asks-database-connections = { $name }: bis zu { $count } Verbindungen je Besucher
azworkspace-asks-database-session = { $name }: Sitzungen von bis zu { $count } Sekunden
azworkspace-asks-database-cache = { $name }: Cache bis { $count } MB
azworkspace-asks-out-load = Lädt von und sendet an: { $host }
azworkspace-asks-out-script = Führt Skripte aus von: { $host }
azworkspace-asks-out-form = Sendet Formulare an: { $host }
azworkspace-asks-out-redirect = Leitet Besucher weiter an: { $host }
azworkspace-asks-secret-file = { $path } sieht nach einer geheimen Datei aus
azworkspace-asks-stored-files = Alle dürfen die gespeicherten Dateien { $name } unter { $path } lesen
azworkspace-asks-read-by = Seiten von { $host } dürfen die Antworten lesen
azworkspace-asks-writes = Schreibt
azworkspace-asks-reads = Liest
azworkspace-asks-tables = Tabellen: { $tables }
azworkspace-asks-columns = Spalten: { $columns }
azworkspace-asks-all-columns = Spalten: alle
azworkspace-asks-no-texts = Der Text der Anweisungen wurde nicht mitgesendet.
azworkspace-asks-show-all = Alle zeigen
azworkspace-asks-more = { $count } weitere
azworkspace-pages-add = Seite hinzufügen
azworkspace-pages-empty = Noch keine Seite
azworkspace-pages-beside = Auch auf Ihren Servern
azworkspace-pages-visit = Ansehen
azworkspace-networks-apps-alone = In { $count } Netzwerken: führt seine Apps allein aus
azworkspace-pages-none-open = Eine Seite wählen
azworkspace-pages-served-by-link = Über ihren Freigabe-Link
azworkspace-pages-no-address-short = Noch keine Adresse
azworkspace-pages-detail-mode = Wie sie ausgeliefert wird
azworkspace-pages-mode-note-link = Über den Freigabe-Link ausgeliefert.
azworkspace-pages-mode-note-proxy = Von Ihren Servern unter Ihrer Adresse ausgeliefert.
azworkspace-pages-address-title = Adresse
azworkspace-pages-address-none = Noch keine Adresse
azworkspace-pages-address-set = Adresse festlegen
azworkspace-pages-address-change = Adresse ändern
azworkspace-pages-address-note = Die Adresse, die Besucher eintippen, etwa www.example.org.
azworkspace-pages-vms-title = Webserver
azworkspace-pages-vms-none = Noch kein Webserver. Fügen Sie einen unter Webserver hinzu.
azworkspace-pages-dns-title = DNS-Zeilen
azworkspace-pages-dns-note = Diese Zeilen kommen in das DNS von { $zone }.
azworkspace-pages-dns-none = Legen Sie die Adresse fest und wählen Sie einen Webserver. Dann stehen die Zeilen hier.
azworkspace-pages-dns-copy = Zeilen kopieren
azworkspace-pages-link-title = Freigabe-Link
azworkspace-pages-link-none = Noch kein Freigabe-Link.
azworkspace-pages-link-add = Freigabe-Link einfügen
azworkspace-pages-link-new = Neuen Link einfügen
azworkspace-pages-link-remove = Link entfernen
azworkspace-pages-link-tail = Der Schlüssel endet auf { $tail }
azworkspace-pages-link-store = Die Seite liegt bei { $store }
azworkspace-pages-link-from = Hinzugefügt { $date }
azworkspace-pages-link-field = Freigabe-Link
azworkspace-pages-link-placeholder = https://
azworkspace-pages-link-note = Jeder mit dem Link kann die Seite öffnen.
azworkspace-pages-link-go = Diesen Link verwenden
azworkspace-pages-versions-title = Versionen
azworkspace-pages-versions-none = Noch keine Version
azworkspace-pages-version-day = { $label }, { $date }
azworkspace-pages-version-live = Aktiv
azworkspace-pages-versions-roll-back = Zurückgehen
azworkspace-pages-versions-all = Alle Versionen
azworkspace-pages-make-live = Aktiv schalten
azworkspace-pages-rename = Umbenennen
azworkspace-pages-pause = Pausieren
azworkspace-pages-go-on = Weiter anzeigen
azworkspace-pages-state-paused = Pausiert
azworkspace-pages-state-paused-partly = Auf { $count } von { $all } Servern pausiert
azworkspace-pages-remove = Entfernen
azworkspace-pages-sheet-page = Seite
azworkspace-pages-sheet-add = Seite hinzufügen
azworkspace-pages-sheet-rename = Seite umbenennen
azworkspace-pages-sheet-address = Die Adresse der Seite
azworkspace-pages-sheet-link = Der Freigabe-Link
azworkspace-pages-sheet-versions = Versionen
azworkspace-pages-sheet-remove = Seite entfernen
azworkspace-pages-file = Datei
azworkspace-pages-file-placeholder = Site.sdt
azworkspace-pages-name = Name
azworkspace-pages-name-placeholder = Firmenseite
azworkspace-pages-name-note = Optional. Standard ist der Name der Datei.
azworkspace-pages-address = Adresse
azworkspace-pages-address-placeholder = www.example.org
azworkspace-pages-pick-vms = Webserver der Seite
azworkspace-pages-add-go = Seite hinzufügen
azworkspace-pages-rename-go = Umbenennen
azworkspace-pages-address-go = Adresse speichern
azworkspace-pages-remove-title = { $name } entfernen?
azworkspace-pages-remove-lead = Entfernt die Seite aus der Liste. Die Datei bleibt im Ordner.
azworkspace-pages-remove-go = Seite entfernen
azworkspace-pages-address-old = { $host } antwortet weiter auf Ihren Servern. Im Terminal: { $command }
azworkspace-pages-remove-lead-served = Nimmt { $host } von Ihren Servern und aus der Liste. Die Adresse antwortet dann nicht mehr. Die Datei bleibt im Ordner.
azworkspace-pages-remove-offline = Offline nehmen
azworkspace-pages-remove-list = Nur aus der Liste
azworkspace-pages-remove-list-note = Nur aus der Liste: Ihre Server zeigen die Seite weiter an, und ein neues Datenbank-Passwort erreicht sie nicht.
azworkspace-pages-vm-add = Webserver hinzufügen
azworkspace-pages-vms-empty = Noch kein Webserver
azworkspace-pages-vm-open = Öffnen
azworkspace-pages-vm-serves = { $count ->
    [0] Liefert keine Seite aus
    [one] Liefert eine Seite aus
   *[other] Liefert { $count } Seiten aus
}
azworkspace-pages-vm-version = Version { $version }
azworkspace-pages-vm-no-version = Noch nicht installiert
azworkspace-pages-links-empty = Noch keine Link-Seite.
## Mail: Versand, Port 25 und das Ticket (ws_port25.rs, port25_ticket.rs)
azworkspace-view-sending = Versand
azworkspace-busy-port25 = Port 25 des Servers wird geprüft
azworkspace-busy-port25-key = Gespeicherter Schlüssel wird gesucht
azworkspace-busy-port25-send = Ticket wird gesendet
azworkspace-port25-title = Kann dieser Server E-Mails senden?
azworkspace-port25-not-looked = Noch nicht geprüft
azworkspace-port25-which = Wo läuft der Server?
azworkspace-port25-change = Anderer Anbieter
azworkspace-port25-asks = Der Anbieter verlangt:
azworkspace-port25-unconfirmed = Ein Teil davon ist auf der Seite des Anbieters nicht bestätigt. Dort prüfen.
azworkspace-port25-open-support = Support-Seite von { $provider } öffnen
azworkspace-port25-ticket-title = Der Text des Tickets
azworkspace-port25-ticket-english = Das Ticket ist auf Englisch.
azworkspace-port25-copy = Ticket kopieren
azworkspace-port25-send-for-me = Dieses Ticket für mich senden
azworkspace-port25-purpose = Verwendungszweck (auf Englisch)
azworkspace-port25-purpose-placeholder = Mail server of a small business
azworkspace-port25-contact = Vor- und Nachname
azworkspace-port25-contact-placeholder = Ada Lovelace
azworkspace-port25-volume = E-Mails pro Tag
azworkspace-port25-volume-placeholder = 200
azworkspace-port25-filed = Ich habe es eingereicht
azworkspace-port25-not-filed = Doch nicht eingereicht
azworkspace-port25-waiting = Ticket { $ago } eingereicht. Azlin prüft alle vier Stunden erneut.
azworkspace-port25-gave-up = Ticket { $ago } eingereicht. Port 25 ist noch gesperrt. Den Anbieter fragen, was passiert ist, oder die E-Mails über ein Relay senden.
azworkspace-port25-sent-no-number = Die App hat { $ago } ein Ticket gesendet. Der Anbieter hat keine Nummer genannt.
azworkspace-port25-sent-number = Die App hat Ticket { $id } { $ago } gesendet.
azworkspace-port25-filed-now = Vermerkt. Azlin prüft in vier Stunden erneut.
azworkspace-port25-copied = Das Ticket ist kopiert.
azworkspace-port25-no-ticket = Für diesen Anbieter gibt es keinen Ticket-Text.
azworkspace-port25-needs-server = Zuerst einen Mailserver hinzufügen. Dann kann Azlin Port 25 ansehen.
azworkspace-port25-needs-domain = Zuerst eine Domain hinzufügen. Das Ticket nennt sie.
azworkspace-port25-failed = Azlin konnte Port 25 nicht ansehen. Prüfen, ob der Server läuft, und es noch einmal versuchen.
azworkspace-port25-not-saved = Azlin konnte diese Seite nicht im Workspace-Ordner speichern. Es fragt beim nächsten Mal wieder.
azworkspace-port25-line-shut = Der Server kann E-Mails empfangen, aber noch nicht senden. Den Reiter Versand öffnen.
azworkspace-port25-line-waiting = Der Server kann noch nicht senden. Das Ticket ist eingereicht. Azlin prüft alle vier Stunden erneut.
azworkspace-port25-line-gave-up = Der Server kann immer noch keine E-Mails senden. Das Ticket wurde vor 30 Tagen eingereicht.
azworkspace-port25-send-title = Ticket senden
azworkspace-port25-send-heading = Ticket an { $provider } senden
azworkspace-port25-preview-intro = Azlin sendet das an { $provider }.
azworkspace-port25-key-from-ticket = Es nutzt den Schlüssel, der für Tickets gespeichert wurde.
azworkspace-port25-key-from-order = Es nutzt den Schlüssel, der zum Bestellen von Servern gespeichert wurde.
azworkspace-port25-key-scope = Der Schlüssel braucht diese Berechtigung: { $scope }
azworkspace-port25-key-wider = Das ist mehr, als das Bestellen von Servern braucht. Einen Schlüssel nur dafür machen, oder die Support-Seite nutzen.
azworkspace-port25-send-again-warning = Diesem Anbieter wurde schon ein Ticket gesendet. Wird jetzt gesendet, wird ein zweites geöffnet.
azworkspace-port25-send-now = Jetzt senden
azworkspace-port25-send-another = Noch ein Ticket senden
azworkspace-port25-other-key = Anderen Schlüssel nutzen
azworkspace-port25-forget-key = Diesen Schlüssel vergessen
azworkspace-port25-send-done = Das Ticket ist gesendet. Seine Nummer ist { $id }.
azworkspace-port25-send-done-no-number = Das Ticket ist gesendet. Der Anbieter hat keine Nummer genannt.
azworkspace-port25-send-done-note = Der Anbieter antwortet per E-Mail. Azlin prüft Port 25 in vier Stunden erneut.
azworkspace-port25-key-intro = Das Ticket braucht einen Schlüssel bei { $provider }.
azworkspace-port25-key-token = Schlüssel
azworkspace-port25-key-token-placeholder = Schlüssel einfügen
azworkspace-port25-key-ovh-app = Application Key
azworkspace-port25-key-ovh-app-placeholder = Application Key einfügen
azworkspace-port25-key-ovh-secret = Application Secret
azworkspace-port25-key-ovh-secret-placeholder = Application Secret einfügen
azworkspace-port25-key-ovh-consumer = Consumer Key
azworkspace-port25-key-ovh-consumer-placeholder = Consumer Key einfügen
azworkspace-port25-key-ovh-region = Region
azworkspace-port25-key-ovh-region-placeholder = eu
azworkspace-port25-key-save = Schlüssel speichern
azworkspace-port25-key-saved = Der Schlüssel ist gespeichert.
azworkspace-port25-key-forgotten = Der Schlüssel ist entfernt.
azworkspace-port25-key-missing = Für { $provider } ist kein Schlüssel gespeichert.
azworkspace-port25-key-linode = Im Cloud Manager von Linode das Profil öffnen und dann API Tokens. Ein Token mit der Berechtigung Account: Read/Write erstellen.
azworkspace-port25-key-vultr = Im Kundenportal von Vultr Account öffnen und dann API. Den Schlüssel kopieren. Wenn der Schlüssel auf einige Adressen beschränkt ist, auch diesen Computer erlauben.
azworkspace-port25-key-ovh = Bei OVHcloud eine Application und einen Consumer Key mit dem Recht, Tickets zu öffnen, erstellen. Das ergibt einen Application Key, ein Application Secret und einen Consumer Key.
azworkspace-port25-key-keyring = Der Schlüsselspeicher dieses Computers konnte den Schlüssel für { $provider } nicht lesen oder speichern; es wurde nichts geändert.
azworkspace-port25-key-unreadable = Der für { $provider } gespeicherte Schlüssel lässt sich nicht lesen. Ihn vergessen und den Schlüssel neu einfügen.
azworkspace-port25-key-wrong = Dieser Schlüssel passt nicht zu { $provider }. Nicht gesendet.
azworkspace-port25-send-none = { $provider } hat von hier aus keinen Weg, ein Ticket zu senden. Den Text kopieren und auf der Support-Seite senden.
azworkspace-port25-send-cut-subject = Der Betreff wurde auf { $max } Zeichen gekürzt.
azworkspace-port25-send-cut-text = Der Text wurde auf { $max } Zeichen gekürzt.
azworkspace-port25-send-refused = Die Adresse von { $provider } ist keine sichere Adresse. Nicht gesendet.
azworkspace-port25-send-not-sent = Azlin konnte { $provider } nicht erreichen. Nicht gesendet.
azworkspace-port25-send-lost = Die Antwort von { $provider } ist nicht zurückgekommen. Das Ticket kann angekommen sein. Vor dem erneuten Senden bei { $provider } in den Tickets nachsehen.
azworkspace-port25-send-err-key = { $provider } hat den Schlüssel nicht angenommen (Status { $status }). Den Schlüssel prüfen und neu einfügen.
azworkspace-port25-send-err-permission = { $provider } sagt, der Schlüssel darf keine Tickets öffnen (Status { $status }). Der Schlüssel braucht diese Berechtigung: { $scope }
azworkspace-port25-send-err-rate = { $provider } bittet zu warten. In { $seconds } Sekunden noch einmal versuchen.
azworkspace-port25-send-err-maybe = { $provider } hatte ein Problem auf seiner Seite (Status { $status }). Das Ticket kann angekommen sein. Vor dem erneuten Senden bei { $provider } in den Tickets nachsehen.
azworkspace-port25-send-err-other = { $provider } hat das Ticket nicht angenommen (Status { $status }): { $message }

## Server bestellen

azworkspace-vmp-tab = Server bestellen
azworkspace-vmp-role-lead = Wofür ist der Server?
azworkspace-vmp-list-title = Anbieter für den { $role }
azworkspace-vmp-light-help = Worauf beruht diese Ampel?
azworkspace-vmp-light-title = Zu dieser Ampel
azworkspace-vmp-light-none = Zu diesem Anbieter gibt es noch nichts zu sagen.
azworkspace-vmp-light-unsure = (nicht sicher)
azworkspace-vmp-way-api = In Azlin bestellen
azworkspace-vmp-way-guided = Auf seiner Seite bestellen
azworkspace-vmp-way-facts = Nur zum Vergleichen
azworkspace-vmp-from = Ab { $price } { $currency } im Monat
azworkspace-vmp-see-offers = Angebote ansehen
azworkspace-vmp-guided-open = Schritte starten
azworkspace-vmp-offers-title = Angebote bei { $provider }
azworkspace-vmp-size = { $cpus } CPU, { $ram } GB Arbeitsspeicher, { $disk } GB Festplatte
azworkspace-vmp-price-month = { $price } { $currency } im Monat
azworkspace-vmp-badge-cheapest = Am günstigsten
azworkspace-vmp-badge-recommended = Empfohlen
azworkspace-vmp-badge-no-mail = Kann keine Mail senden
azworkspace-vmp-choose = Wählen
azworkspace-vmp-token-kept = Das Token liegt im Schlüsselspeicher dieses Computers.
azworkspace-vmp-token-session = Das Token bleibt bis zum Schließen von Azlin. Der Schlüsselspeicher hat ihn nicht angenommen.
azworkspace-vmp-forget-token = Token vergessen
azworkspace-vmp-reload = Neu lesen
azworkspace-vmp-hide-out = Vergriffenes ausblenden
azworkspace-vmp-europe = Nur Europa
azworkspace-vmp-sort-cheapest = Günstigste zuerst
azworkspace-vmp-sort-place = Nach Ort
azworkspace-vmp-no-offers = Nichts passt. Die Filter ändern.
azworkspace-vmp-hidden = Nicht angezeigte Angebote: { $count }.
azworkspace-vmp-back = Zurück zu den Anbietern
azworkspace-vmp-token-title = Token für { $provider }
azworkspace-vmp-token-label = Token
azworkspace-vmp-token-placeholder = Token einfügen
azworkspace-vmp-token-go = Prüfen und behalten
azworkspace-vmp-token-forgotten = Der Token für { $provider } wurde von diesem Computer entfernt. Bei { $provider } gilt er weiter, bis er dort gelöscht wird.
azworkspace-vmp-token-read-only = Dieser Token für { $provider } darf nur lesen. Azlin braucht einen Token, der lesen und schreiben darf. Einen neuen erstellen.
azworkspace-vmp-no-token = Für { $provider } gibt es keinen Token. Zuerst einen einfügen.
azworkspace-vmp-confirm-title = Bestellung bestätigen
azworkspace-vmp-confirm-delete = Mit dem Löschen des Servers beim Anbieter endet die Rechnung.
azworkspace-vmp-caps = Grenzen: { $one } { $currency } für einen Server, { $all } { $currency } für alle Server, die Azlin bestellt.
azworkspace-vmp-label-provider = Anbieter
azworkspace-vmp-label-place = Ort
azworkspace-vmp-label-size = Größe
azworkspace-vmp-label-system = System
azworkspace-vmp-label-price = Preis
azworkspace-vmp-offer-gone = Dieses Angebot steht nicht mehr in der Liste. Keine Bestellung aufgegeben.
azworkspace-vmp-orders-title = Bestellungen
azworkspace-vmp-orders-open = Eine Bestellung ist nicht fertig. Eine neue ist möglich, sobald sie es ist.
azworkspace-vmp-state-sent = Gesendet
azworkspace-vmp-state-pending = Wird erstellt
azworkspace-vmp-state-unknown = Antwort verloren
azworkspace-vmp-state-ready = Bereit
azworkspace-vmp-state-failed = Abgelehnt
azworkspace-vmp-state-dismissed = Geschlossen
azworkspace-vmp-state-deleting = Lösche ...
azworkspace-vmp-state-deleted = Gelöscht
azworkspace-vmp-order-sending = Bestellung wird gesendet. Azlin nicht schließen.
azworkspace-vmp-following = Azlin wartet auf den Server. Das dauert ein paar Minuten.
azworkspace-vmp-look-again = Noch einmal ansehen
azworkspace-vmp-dismiss = Bestellung schließen
azworkspace-vmp-dismiss-note = Das erst drücken, wenn im Konto nachgesehen wurde und dort kein Server ist.
azworkspace-vmp-dismissed = Die Bestellung wurde geschlossen.
azworkspace-vmp-dismiss-none = Zu dieser Bestellung gibt es einen Server. Die Bestellung lässt sich hier nicht schließen.
azworkspace-vmp-set-up = Server einrichten
azworkspace-vmp-end = Diesen Server beenden
azworkspace-vmp-ending = Server wird beendet
azworkspace-vmp-busy-end = Server wird beendet
azworkspace-vmp-end-none = Diesen Server gibt es nicht mehr.
azworkspace-vmp-end-on-it = Was darauf ist
azworkspace-vmp-end-price = Er kostet { $price } { $currency } im Monat. { $provider } kann den angefangenen Monat noch berechnen.
azworkspace-vmp-end-type = Geben Sie zum Fortfahren { $name } ein.
azworkspace-vmp-end-name = Name des Servers
azworkspace-vmp-end-name-placeholder = Name eingeben
azworkspace-vmp-end-go = Server beenden
azworkspace-vmp-end-console = { $provider } öffnen
azworkspace-vmp-end-gone = Er ist dort weg
azworkspace-vmp-end-not-allowed = Nur Administratoren des Arbeitsbereichs können Server beenden.
azworkspace-vm-end-mismatch = { $name } hat sich geändert, seit dies geöffnet wurde. Es wurde nichts gelöscht. Öffnen Sie es noch einmal.
azworkspace-vm-end-not-known = { $provider } kennt mit dem hier hinterlegten Token keinen Server { $name }. Er kann zu einem anderen Projekt oder Konto gehören und weiter Geld kosten. Sehen Sie bei { $provider } nach.
azworkspace-vmp-ended = { $name } ist beendet. { $provider } berechnet ihn nicht mehr.
azworkspace-vmp-end-failed = { $provider } hat { $name } nicht beendet: { $why } Versuchen Sie es noch einmal.
azworkspace-vm-on-mail = { $count ->
    [one] Die Mail von { $domains }, mit einem Postfach
   *[other] Die Mail von { $domains }, mit { $count } Postfächern
}
azworkspace-vm-on-pages = Nur dieser Server liefert { $pages } aus
azworkspace-vm-on-pages-shared = Andere Server liefern { $pages } weiter aus
azworkspace-vm-on-runner = Er führt Builds und Tests aus
azworkspace-vm-ended-names = Der Server ist beendet. Diese Namen zeigen noch auf ihn: { $names }. Ändern Sie sie dort, wo Ihre Domain verwaltet wird.
azworkspace-vmp-cancel-at = Bei { $provider } kündigen…
azworkspace-vmp-open-server = Server öffnen
azworkspace-vmp-no-key = Azlin hat keinen Schlüssel für den neuen Server. Das Angebot noch einmal wählen.
azworkspace-vmp-no-address = Der Anbieter hat Azlin die Adresse des Servers noch nicht genannt. In einer Minute noch einmal nachsehen.
azworkspace-vmp-ssh-late = { $name } läuft, aber sein SSH-Port antwortet noch nicht. Die Einrichtung versucht es von selbst noch einmal.
azworkspace-vmp-server-added = { $name } gehört jetzt zu den Servern. Den Host-Schlüssel prüfen, um weiterzumachen.
azworkspace-vmp-price-changed = Der Preis hat sich auf { $price } { $currency } im Monat geändert. Keine Bestellung aufgegeben. Das neue Angebot lesen und noch einmal bestätigen.
azworkspace-vmp-not-allowed = Nur Admins des Arbeitsbereichs können Server bestellen.
azworkspace-vmp-plan-unknown = Azlin kennt diesen Tarif nicht. Nicht geöffnet.
azworkspace-vmp-address-empty = Zuerst die Adresse des Servers einfügen.
azworkspace-vmp-guided-title = { $provider }: auf seiner Seite bestellen
azworkspace-vmp-guided-step-place = 1. Ort wählen
azworkspace-vmp-guided-step-key = 2. Öffentlichen Schlüssel kopieren
azworkspace-vmp-guided-key-note = Diesen öffentlichen Schlüssel bei der Bestellung in das Feld für den SSH-Schlüssel einfügen.
azworkspace-vmp-guided-key-wait = Azlin macht den Schlüssel.
azworkspace-vmp-guided-step-order = 3. Auf der Seite des Anbieters bestellen
azworkspace-vmp-guided-step-address = 4. Adresse einfügen
azworkspace-vmp-guided-step-watch = 5. Den Bestand beobachten (freiwillig)
azworkspace-vmp-watch = Bestand beobachten
azworkspace-vmp-watch-note = Sieht die Bestellseite alle fünf Minuten an, solange diese Seite offen ist.
azworkspace-vmp-copy-key = Schlüssel kopieren
azworkspace-vmp-open-shop = Bestellseite öffnen
azworkspace-vmp-address-label = Adresse des Servers
azworkspace-vmp-address-placeholder = zum Beispiel 203.0.113.7
azworkspace-vmp-address-go = Server hinzufügen
azworkspace-vmp-busy-open = Angebote werden gelesen
azworkspace-vmp-busy-token = Token wird geprüft
azworkspace-vmp-busy-key = Schlüssel für den Server wird erstellt
azworkspace-vmp-busy-order = Bestellung wird gesendet
azworkspace-vmp-busy-look = Bestellungen werden geprüft
azworkspace-vmp-busy-watch = Bestellseite wird geprüft
azworkspace-vmp-busy-forget = Token wird entfernt

## Mail: ausgehende E-Mails über ein Relay und der Ruf des Servers (ws_mail_relay.rs, ws_mail_reputation.rs)

# Mail: das Relay einer Domain ("Ausgehende E-Mails"), im Tab Senden
azworkspace-relay-title = Ausgehende E-Mails von { $domain }
azworkspace-relay-direct = Der Server sendet die E-Mails dieser Domain direkt.
azworkspace-relay-setup = Über ein Relay senden
azworkspace-relay-through = Die E-Mails dieser Domain gehen über { $name }: { $host }, Port { $port }.
azworkspace-relay-copy-include = { $include } kopieren
azworkspace-relay-include-copied = Kopiert. Dem SPF-Eintrag der Domain hinzufügen.
azworkspace-relay-no-include = Dieses Relay braucht keine Änderung am SPF-Eintrag.
azworkspace-relay-test = Relay testen
azworkspace-relay-change = Relay ändern
azworkspace-relay-off = Wieder direkt senden
azworkspace-relay-need-server = Zuerst den Mailserver einrichten. Das Relay wird auf diesem Server eingestellt.
azworkspace-relay-busy-test = Relay wird getestet
azworkspace-relay-busy-on = Relay wird getestet und eingeschaltet
azworkspace-relay-busy-off = Direkter Weg wird wiederhergestellt
azworkspace-relay-on = Die E-Mails von { $domain } gehen jetzt über das Relay.
azworkspace-relay-direct-again = Die E-Mails von { $domain } werden wieder direkt gesendet. Der Schlüssel des Relays ist von diesem Computer entfernt.
azworkspace-relay-direct-again-keyring = Die E-Mails von { $domain } werden wieder direkt gesendet. Der Schlüssel des Relays konnte nicht aus dem Schlüsselspeicher dieses Computers entfernt werden.
azworkspace-relay-not-saved = Das Relay ist auf dem Server eingeschaltet. Azlin konnte die Einstellung nicht im Arbeitsordner speichern.
azworkspace-relay-secret-missing = Der Schlüssel des Relays von { $domain } ist nicht im Schlüsselspeicher dieses Computers. "Relay ändern" wählen und ihn neu einfügen.
azworkspace-relay-pick-first = Zuerst ein Relay wählen.
azworkspace-relay-sheet-title = Über ein Relay senden
azworkspace-relay-form-heading = Relay für { $domain }
azworkspace-relay-steps = Beim Relay anmelden, dann die Zugangsdaten hier einfügen.
azworkspace-relay-which = Welches Relay?
azworkspace-relay-own = Mein eigenes Relay
azworkspace-relay-get-own = Die Betreiber des Relays nach Host, Port, Benutzername und Schlüssel oder Passwort fragen.
azworkspace-relay-unverified = Nicht alles zu { $name } wurde mit den eigenen Seiten des Dienstes verglichen: { $what }. Mit der Seite des Dienstes vergleichen.
azworkspace-relay-fact-host = der Host
azworkspace-relay-fact-ports = die Ports
azworkspace-relay-fact-login = die Anmeldung
azworkspace-relay-fact-regions = die Regionen
azworkspace-relay-fact-spf = der SPF-Eintrag
azworkspace-relay-fact-other = weitere Einstellungen
azworkspace-relay-signup = Anmeldeseite von { $name } öffnen
azworkspace-relay-docs = SMTP-Seite von { $name } öffnen
azworkspace-relay-region = Region
azworkspace-relay-port = Port
azworkspace-relay-port-tls = { $port } (TLS)
azworkspace-relay-port-starttls = { $port } (STARTTLS)
azworkspace-relay-user = Benutzername
azworkspace-relay-user-placeholder = Vom Relay kopieren
azworkspace-relay-user-fixed = Der Benutzername ist immer { $user }.
azworkspace-relay-host = Host des Relays
azworkspace-relay-host-placeholder = smtp.example.net
azworkspace-relay-secret = Schlüssel oder Passwort
azworkspace-relay-secret-placeholder = Schlüssel oder Passwort einfügen
azworkspace-relay-switch-on = Einschalten
azworkspace-relay-switch-note = Einschalten testet das Relay, dann sendet { $domain } darüber.
azworkspace-relay-plan-unsafe = Ein Wert des Relays lässt sich nicht sicher in die Einstellung übernehmen. Es wurde nichts geändert.
azworkspace-relay-apply-failed = Der Server hat die Relay-Einstellung nicht angenommen: { $detail }
azworkspace-port25-use-relay = Stattdessen ein Relay nutzen

# Mail: der Tab Ruf
azworkspace-view-reputation = Ruf
azworkspace-busy-reputation = Ruf des Servers wird geprüft
azworkspace-rep-title = Ruf von { $domain }
azworkspace-rep-not-looked = Noch nicht geprüft. Die Einträge stammen von der letzten DNS-Prüfung. Für den Reverse-Namen, die Sperrlisten und die Zustellraten braucht es einen Blick vom Server aus.
azworkspace-rep-need-server = Zuerst den Mailserver einrichten. Die Prüfung läuft über diesen Server.
azworkspace-rep-look-failed = Der Server konnte nach den Sperrlisten und den Zustellraten nicht gefragt werden.
azworkspace-rep-relay-note = Diese Domain sendet über ein Relay. Es zählen die Adressen des Relays.
azworkspace-rep-no-ip = Azlin kennt die öffentliche IP des Servers noch nicht; Reverse-DNS und Sperrlisten wurden übersprungen.
azworkspace-rep-dmarc-skipped = { $count ->
    [one] Ein unlesbarer Bericht wurde übersprungen.
   *[other] { $count } unlesbare Berichte wurden übersprungen.
}
azworkspace-rep-fix-dns = DNS-Einträge öffnen
azworkspace-rep-open-list = Seite von { $list } öffnen
azworkspace-rep-cards-title = Wo die großen Anbieter den Ruf zeigen
azworkspace-rep-card-open = { $title } öffnen

# ---- the copy to the drive: what the user gives, the four steps ----
azworkspace-drive-title = Kopie ins Laufwerk
azworkspace-drive-lead = Der Server braucht den Bucket, die Region und den öffentlichen Schlüssel des Laufwerks.
azworkspace-drive-enter = Angaben eintragen
azworkspace-drive-summary = Bucket { $bucket }, Region { $region }, Schlüssel { $key }.
azworkspace-drive-run = Kopie einrichten
azworkspace-drive-run-again = Schritte erneut ausführen
azworkspace-drive-change = Ändern
azworkspace-drive-remove = Entfernen
azworkspace-drive-open-names = Namen öffnen
azworkspace-drive-waiting = Nicht alle Einträge der Domain sind schon in der Zone. Die fehlenden eintragen und die Schritte dann erneut ausführen.
azworkspace-drive-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen die Kopie einrichten.
azworkspace-busy-drive = Kopie ins Laufwerk wird eingerichtet
azworkspace-drive-done = Die Kopie ins Laufwerk ist auf dem Server eingerichtet.
azworkspace-drive-wait-names = Die Schritte haben vor den Namen angehalten. Die Einträge der Domain eintragen und die Schritte dann erneut ausführen.
azworkspace-drive-saved = Gespeichert. „Kopie einrichten“ drücken, um die Schritte auszuführen.
azworkspace-drive-removed = Die Angaben sind entfernt. Was der Server schon hat, bleibt dort.
azworkspace-drive-needs-mail = Zuerst die E-Mail auf dem Server installieren.
azworkspace-drive-needs-storage = Zuerst ein Laufwerk wählen. Die Seite Einstellungen fragt, wo die E-Mails liegen.
azworkspace-drive-needs-key = Der öffentliche Schlüssel des Laufwerks fehlt. Ihn in das Formular einfügen.
azworkspace-drive-drop-bad = { $why ->
    [empty] Es wurde nichts eingefügt. Den öffentlichen Schlüssel des Laufwerks einfügen.
    [too-big] Der Text ist zu lang für einen Schlüssel.
    [not-json] Der Text ist kein Schlüssel. Den Eintrag einfügen, den das Laufwerk zeigt.
    [other-drive] Dieser Schlüssel gehört zu einem anderen Laufwerk.
   *[other] Im Text steht kein Schlüssel.
}
azworkspace-drive-list-bad = Die Programmliste kann nicht gelesen werden.
azworkspace-drive-list-unpublished = Die Programmliste hat nur Dateien eines lokalen Builds. Die App aktualisieren.
azworkspace-drive-folder-bad = Der Ordner ist kein gültiger Pfad.
azworkspace-drive-folder-missing = Den Ordner { $folder } gibt es auf diesem Computer nicht.
azworkspace-drive-names-none = Die Einträge der Domain sind noch nicht geplant. Zuerst die E-Mail installieren.
azworkspace-drive-sheet-form = Angaben für die Kopie
azworkspace-drive-sheet-remove = Angaben entfernen
azworkspace-drive-bucket = Bucket
azworkspace-drive-bucket-placeholder = zum Beispiel mail-drops
azworkspace-drive-region = Region
azworkspace-drive-region-placeholder = auto
azworkspace-drive-key = Öffentlicher Schlüssel des Laufwerks
azworkspace-drive-key-placeholder = Schlüssel oder Text von drop.json einfügen
azworkspace-drive-key-kept = Ein Schlüssel ist gespeichert ({ $key }). Das Feld leer lassen, um ihn zu behalten.
azworkspace-drive-folder = Ordner des Laufwerks auf diesem Computer
azworkspace-drive-folder-placeholder = zum Beispiel /home/anna/AzDrive/team
azworkspace-drive-folder-note = Optional. Enthält die signierten Einstellungen der Runner.
azworkspace-drive-save = Speichern
azworkspace-drive-remove-lead = Vergisst Bucket, Region, Schlüssel und Ordner. Was der Server schon hat, bleibt dort.
azworkspace-drive-remove-go = Entfernen

# ---- Hochladeschlüssel des Mailservers (ws_drive_key.rs) ----
azworkspace-drive-done-no-key = Die Schritte sind erledigt. Der Hochladeschlüssel fehlt noch.
azworkspace-busy-drive-key = Hochladeschlüssel wird geändert
azworkspace-drive-key-missing = Hochladeschlüssel fehlt
azworkspace-drive-key-add = Hochladeschlüssel hinzufügen
azworkspace-drive-key-there = Hochladeschlüssel mit der Endung { $key }, hinzugefügt { $ago }.
azworkspace-drive-key-change = Schlüssel ändern
azworkspace-drive-key-take = Schlüssel entfernen
azworkspace-drive-sheet-upload-key = Hochladeschlüssel für den Server
azworkspace-drive-sheet-take-key = Hochladeschlüssel entfernen
azworkspace-drive-key-rights = Rechte kopieren
azworkspace-drive-key-rights-copied = Die Rechte wurden kopiert.
azworkspace-drive-key-id = Schlüssel-ID
azworkspace-drive-key-id-placeholder = Schlüssel-ID einfügen
azworkspace-drive-key-secret = Geheimer Schlüssel
azworkspace-drive-key-secret-placeholder = Geheimen Schlüssel einfügen
azworkspace-drive-key-go = Zum Server hinzufügen
azworkspace-drive-key-given = Der Hochladeschlüssel funktioniert. Die Kopie läuft.
azworkspace-drive-key-changed = Der neue Hochladeschlüssel funktioniert. Löschen Sie den Schlüssel mit der Endung { $key } bei Ihrem Speicher.
azworkspace-drive-key-taken = Die Kopie wurde angehalten. Löschen Sie den Schlüssel mit der Endung { $key } bei Ihrem Speicher.
azworkspace-drive-key-take-lead = Die Kopie hält an. Die E-Mails bleiben auf dem Server und im Speicher.
azworkspace-drive-key-end-it = Löschen Sie danach den Schlüssel mit der Endung { $key } bei Ihrem Speicher.
azworkspace-drive-key-bad = { $field ->
    [id] Die Schlüssel-ID ist leer oder enthält ein ungültiges Zeichen.
    [secret] Der geheime Schlüssel ist leer oder enthält ein ungültiges Zeichen.
   *[other] Der Schlüssel ist ungültig.
}
azworkspace-drive-key-no-link = Führen Sie zuerst die Schritte der Kopie aus.
azworkspace-drive-key-no-seal = Der Server kann den Schlüssel nicht versiegelt aufbewahren. Er braucht systemd 250 oder neuer.
azworkspace-drive-key-not-loaded = Das Kopierprogramm ist mit dem Schlüssel nicht gestartet.
azworkspace-drive-key-failed = Der Server hat den Schlüssel nicht angenommen (Code { $code }).
azworkspace-drive-key-denied = Der Speicher hat den Schlüssel abgelehnt.
azworkspace-drive-key-ended = Der Hochladeschlüssel ist abgelaufen.
azworkspace-drive-key-wide = Dieser Schlüssel darf mehr, als E-Mail-Kopien hinzuzufügen. Der Server behält ihn nicht. Löschen Sie ihn bei Ihrem Speicher.
azworkspace-drive-key-old-program = Das Kopierprogramm auf dem Server ist zu alt. Führen Sie die Schritte erneut aus.
azworkspace-drive-key-stuck = Der Server hat die Änderung nicht übernommen. Prüfen Sie den Server und fügen Sie den Schlüssel dann erneut hinzu.
azworkspace-drive-key-busy = Der Server arbeitet noch an der vorigen Änderung. Versuchen Sie es in einer Minute erneut.
azworkspace-drive-key-not-running = Der Speicher nimmt den Schlüssel an, aber das Kopierprogramm läuft nicht weiter. Der Schlüssel wurde nicht übernommen.
azworkspace-drive-key-still-running = Das Kopierprogramm wurde nicht beendet. Starten Sie den Server neu.

# ---- Ein Postfach aus dem Speicher zurückholen (ws_mail_back.rs) ----
azworkspace-back-ask = E-Mails zurückholen
azworkspace-back-sheet = E-Mails zurückholen
azworkspace-back-mailbox-first = Ein gelöschtes Postfach muss zuerst unter Postfächer neu angelegt werden.
azworkspace-back-go = Zurückholen
azworkspace-busy-back-start = Laufwerk wird geöffnet
azworkspace-busy-back = { $done } von { $total } Nachrichten
azworkspace-back-done = { $count ->
    [one] Eine Nachricht ist wieder im Postfach { $address }.
   *[other] { $count } Nachrichten sind wieder im Postfach { $address }.
}
azworkspace-back-some = { $count ->
    [one] Eine Nachricht konnte nicht in { $address } gelegt werden. Versuchen Sie es erneut.
   *[other] { $count } Nachrichten konnten nicht in { $address } gelegt werden. Versuchen Sie es erneut.
}
azworkspace-back-nothing = Der Speicher hat keine Kopien dieses Postfachs.
azworkspace-team-mail-not-told = AzMail kennt die Postfächer Ihres Teams noch nicht.
azworkspace-team-mail-tell = Postfächer an AzMail übergeben
azworkspace-team-mail-told = AzMail kennt die Postfächer von { $domain }.
azworkspace-team-mail-others = Im Laufwerk stehen Postfächer, die dieser Arbeitsbereich nicht kennt ({ $count }). Mit Ihrer Liste vergisst AzMail sie.
azworkspace-back-sign-in = Öffnen Sie das Laufwerk zuerst auf diesem Computer in AzDrive.
azworkspace-back-no-key = Dieser Computer hat keinen Schlüssel für das Laufwerk. Öffnen Sie es zuerst in AzDrive.
azworkspace-back-keyring = Der Schlüsselbund dieses Computers hat nicht geantwortet.
azworkspace-back-storage = Der Speicher hat eine unlesbare Antwort gegeben.
azworkspace-back-no-rule = Der Server kopiert dieses Postfach nicht. Führen Sie die Schritte der Kopie erneut aus.
azworkspace-back-password = Der Server hat kein Passwort für dieses Postfach. Legen Sie unter Postfächer ein neues an.
azworkspace-back-quota = Das Mailprogramm nimmt gerade keine weiteren Nachrichten an. Versuchen Sie es in einer Stunde erneut.
azworkspace-back-not-started = Die E-Mails sind zurück, aber das Kopierprogramm ist nicht wieder gestartet. Drücken Sie „Jetzt prüfen“.
azworkspace-back-failed = Der Server hat die E-Mails nicht angenommen (Code { $code }).

# ---- deleting an empty group ----
azworkspace-groups-delete = Löschen
azworkspace-groups-sheet-delete = Gruppe löschen
azworkspace-groups-delete-title = { $name } löschen?
azworkspace-groups-delete-lead = Die Gruppe ist leer. Soll sie bleiben und nur keine neuen Mitglieder bekommen, stattdessen archivieren.
azworkspace-groups-delete-warning = Eine gelöschte Gruppe lässt sich nicht zurückholen.
azworkspace-groups-delete-go = Gruppe löschen
azworkspace-groups-deleted = { $name } wurde gelöscht

# ---- Einstellungen der Runner veröffentlichen (ws_publish.rs, ws_publish_ui.rs, runner_publish) ----
azworkspace-publish-title = Einstellungen für die Runner
azworkspace-publish-lead = Die Runner lesen ihre Rechte aus einer signierten Datei im Ordner des Laufwerks.
azworkspace-publish-folder = Ordner: { $folder }
azworkspace-publish-no-folder = Das Laufwerk hat noch keinen Ordner. Einen bei den Angaben zur Kopie ins Laufwerk angeben.
azworkspace-publish-give-folder = Ordner wählen
azworkspace-publish-go = Einstellungen veröffentlichen
azworkspace-publish-again = Erneut veröffentlichen
azworkspace-publish-state-never = Noch keine Seite veröffentlicht.
azworkspace-publish-state-current = Veröffentlicht als Version { $rev }. Die Runner lesen diese Version.
azworkspace-publish-state-changed = Seit Version { $rev } geändert. Erneut veröffentlichen, damit die Runner es sehen.
azworkspace-publish-needs-folder = Zuerst den Ordner des Laufwerks wählen.
azworkspace-publish-done = { $count ->
    [one] Version { $rev } für einen Runner veröffentlicht.
   *[other] Version { $rev } für { $count } Runner veröffentlicht.
}
azworkspace-busy-publish = Einstellungen werden signiert und geschrieben
azworkspace-runners-publish-failed = Die Einstellungen konnten nicht nach { $folder } geschrieben werden. Grund: { $why }.
azworkspace-runners-publish-folder-missing = Der Ordner { $folder } ist nicht da.

# ---- Gäste in Gruppen (ws_groups_ui.rs) ----
azworkspace-groups-guests-title = Gäste in Gruppen
azworkspace-groups-guests-switch = Ein Gast zählt zu den Gruppen über seinem Projekt
azworkspace-groups-guests-on = Ein Gast eines Projekts ist auch im Team und in der Abteilung, die es enthalten, wie jede andere Person.
azworkspace-groups-guests-off = Ein Gast ist nur in den Gruppen, in die er aufgenommen wurde, und in keiner darüber.
azworkspace-groups-guests-owner-only = Nur Inhaber des Arbeitsbereichs dürfen das ändern.
azworkspace-groups-guests-set-up = Ein Gast zählt jetzt zu den Gruppen über seinem Projekt.
azworkspace-groups-guests-set-stay = Ein Gast bleibt jetzt in den Gruppen, in die er aufgenommen wurde.

## Das Upgrade des Mailservers (die Karte und das Blatt auf dem Tab Versionen)
azworkspace-upgrade-card-title = Upgrade des Mailservers
azworkspace-upgrade-card-available = { $newest } ist verfügbar
azworkspace-upgrade-card-open = Upgrade…
azworkspace-upgrade-card-none = Alles ist aktuell.
azworkspace-upgrade-card-look = Den Server ansehen
azworkspace-upgrade-card-running = Ein Upgrade läuft.
azworkspace-upgrade-card-show = Die Schritte zeigen
azworkspace-upgrade-card-pending = Hier wurde ein Upgrade begonnen. Es ist vielleicht nicht beendet.
azworkspace-upgrade-title = Upgrade des Mailservers
azworkspace-upgrade-looking = Serverstatus wird geprüft, ohne Änderungen
azworkspace-upgrade-list-lead = Stand auf dem Server
azworkspace-upgrade-row-answers = Der Server antwortet
azworkspace-upgrade-row-from = Der Mailserver läuft mit { $release }.
azworkspace-upgrade-row-to = Die neue Version ist { $release }.
azworkspace-upgrade-row-no-newest = Azlin hat für diesen Server keine neuere geprüfte Version.
azworkspace-upgrade-row-space = Für die Kopien ist Platz. Die Kopien brauchen { $need_mb } MB. Frei sind { $free_mb } MB.
azworkspace-upgrade-row-backup = Die Kopie wird in { $path } gemacht.
azworkspace-upgrade-row-hold = Port 25 ist in der Firewall ({ $firewall }) zu, solange die Daten kopiert werden. Absender versuchen es später noch einmal.
azworkspace-upgrade-row-hold-none = Es wurde keine Firewall gefunden. Der Server steht, solange die Daten kopiert werden. Absender versuchen es später noch einmal.
azworkspace-upgrade-row-clean = Es wartet kein früheres Upgrade.
azworkspace-upgrade-continue = Weiter
azworkspace-upgrade-found = Ein Upgrade von { $from } auf { $to } wurde begonnen und nicht beendet.
azworkspace-upgrade-stage-held = Port 25 wurde geschlossen.
azworkspace-upgrade-stage-stopped = Der Mailserver wurde gestoppt.
azworkspace-upgrade-stage-backed-up = Die Mail und die Einstellungen wurden kopiert.
azworkspace-upgrade-stage-replaced = Die neue Version wurde eingesetzt.
azworkspace-upgrade-stage-started = Die neue Version wurde gestartet.
azworkspace-upgrade-stage-rolling-back = Der Weg zurück wurde begonnen.
azworkspace-upgrade-resume = Upgrade fortsetzen
azworkspace-upgrade-back = Zurückgehen…
azworkspace-upgrade-confirm-title = { $from } auf { $to } aktualisieren
azworkspace-upgrade-change-version = Der Mailserver geht von { $from } auf { $to }.
azworkspace-upgrade-change-pause = Eingehende Mail wartet eine Weile. Absender versuchen es später noch einmal.
azworkspace-upgrade-change-backup = Mail und Einstellungen werden zuerst nach { $path } kopiert. Die Kopie bleibt dort.
azworkspace-upgrade-change-rollback = Schlägt ein Schritt fehl, setzt Azlin { $from } von selbst wieder ein, mit der Mail wie vorher.
azworkspace-upgrade-change-stays = Die neue Version lief schon. Schlägt eine Prüfung fehl, bleibt sie, und Sie entscheiden.
azworkspace-upgrade-change-once = Azlin versucht es nicht von selbst noch einmal. Sie entscheiden, wie es weitergeht.
azworkspace-upgrade-notes-first = Die Hinweise zu dieser Version bitten darum, sie zuerst zu lesen.
azworkspace-upgrade-tick = Ich habe die Hinweise gelesen
azworkspace-upgrade-tick-first = Zuerst den Haken bei „Ich habe die Hinweise gelesen“ setzen.
azworkspace-upgrade-go = Jetzt aktualisieren
azworkspace-upgrade-cancel = Abbrechen
azworkspace-upgrade-resume-title = Upgrade auf { $to } fortsetzen
azworkspace-upgrade-change-resume = Azlin macht die Schritte, die noch fehlen. Kam seit der Kopie Mail an, kopiert es noch einmal.
azworkspace-upgrade-change-resume-back = Azlin beendet den Weg zurück zu { $from }.
azworkspace-upgrade-resume-go = Upgrade fortsetzen
azworkspace-upgrade-back-title = Zu { $from } zurückgehen
azworkspace-upgrade-change-back = Azlin setzt { $from } wieder ein.
azworkspace-upgrade-change-back-data = War die neue Version schon eingesetzt, wird die Mail aus der Kopie zurückgespielt. Mail, die seitdem ankam, liegt dann nur in dem Ordner, der beiseitegelegt wird. Gelöscht wird nichts.
azworkspace-upgrade-change-back-open = Port 25 wird wieder geöffnet.
azworkspace-upgrade-back-go = Jetzt zurückgehen
azworkspace-upgrade-went-back = Die alte Version { $version } läuft wieder, mit der Mail wie vorher.
azworkspace-upgrade-running-note = Die App offen lassen. Eingehende Mail wartet bei den Absendern.
azworkspace-upgrade-hide = Ausblenden
azworkspace-upgrade-nothing-changed = Auf dem Server wurde nichts geändert.
azworkspace-upgrade-look-again = Noch einmal ansehen
azworkspace-upgrade-lost-note = Verbindung während des Upgrades abgebrochen. Der Vorgang läuft auf dem Server möglicherweise noch: den Status direkt dort prüfen.
azworkspace-upgrade-look-server = Den Server ansehen
azworkspace-upgrade-no-key = Dieser Server hat noch keinen Schlüssel. Azlin kann ihn nicht ansehen.
azworkspace-upgrade-busy-look = Server wird geprüft
azworkspace-upgrade-busy-run = Mailserver wird aktualisiert

## Der Umzug des DNS zu Cloudflare (die Karte auf der Seite der Namen und das Blatt darüber)
azworkspace-move-title = Cloudflare das DNS überlassen
azworkspace-move-domain = Domain: { $domain }
azworkspace-move-stepline = Schritt { $n } von { $total }: { $name }
azworkspace-move-step-lines = Die Zeilen kopieren
azworkspace-move-step-servers = Die Namensserver ändern
azworkspace-move-step-wait = Auf die Änderung warten
azworkspace-move-step-check = Jede Zeile prüfen
azworkspace-move-opening = Gespeicherter Stand wird gelesen
azworkspace-move-starting = Schlüssel wird geprüft, Zone angelegt, alte Zeilen gelesen. Das dauert etwa eine Minute.
azworkspace-move-copying = Füge die Zeilen bei Cloudflare hinzu ...
azworkspace-move-intro-lead = Cloudflare beantwortet das DNS für { $domain }. Die Domain bleibt bei ihrem Anbieter. Nur die Namensserver ändern sich.
azworkspace-move-does-title = Was die App tut
azworkspace-move-does-zone = Die App legt bei Cloudflare eine Zone für { $domain } an. Die Zone ist ausstehend. Für die Besucher ändert sich nichts.
azworkspace-move-does-read = Die App fragt die alten Namensserver nach den Zeilen von { $domain } und zeigt sie neben dem, was Cloudflare hält.
azworkspace-move-does-copy = Die App fügt die fehlenden Zeilen bei Cloudflare hinzu. Eine eigene Seite sagt vorher, welche Zeilen es sind.
azworkspace-move-key-where = Gebraucht wird ein Schlüssel von Cloudflare. Er lässt sich unter „Mein Profil“, „API-Tokens“ anlegen. Er braucht die Rechte „Zone bearbeiten“, „DNS bearbeiten“ und „Kontoeinstellungen lesen“.
azworkspace-move-key = Schlüssel von Cloudflare
azworkspace-move-key-placeholder = Schlüssel hier einfügen
azworkspace-move-key-kept = Ein Schlüssel für Cloudflare liegt im Schlüsselspeicher dieses Geräts.
azworkspace-move-key-lost = Der Schlüssel ist nicht mehr im Schlüsselspeicher. Ihn noch einmal einfügen.
azworkspace-move-key-save = Schlüssel behalten
azworkspace-move-key-needed = Zuerst den Schlüssel von Cloudflare einfügen.
azworkspace-move-key-keyring = Der Schlüsselspeicher dieses Geräts hat den Schlüssel nicht angenommen, oder er ließ sich nicht lesen.
azworkspace-move-start = Zone anlegen
azworkspace-move-accounts-lead = Das Cloudflare-Konto für diese Domain wählen.
azworkspace-move-no-account = Der Schlüssel sieht kein Cloudflare-Konto. Einen Schlüssel anlegen, der das Konto lesen darf.
azworkspace-move-no-domain = Diese Domain ist nicht im Arbeitsbereich.
azworkspace-move-scan-found = Die alten Namensserver halten { $found } Zeilen. Die App kann { $unreadable } Zeilen nicht lesen. { $failed } Fragen blieben ohne Antwort.
azworkspace-move-counts = { $copied } bei Cloudflare. { $tocopy } zu kopieren. { $different } mit anderem Wert bei Cloudflare. { $cannot } lassen sich nicht kopieren. { $only } nur bei Cloudflare.
azworkspace-move-row-holds = Cloudflare hält: { $value }
azworkspace-move-row-alias = Alias-Zeile. Cloudflare löst sie auf.
azworkspace-move-rows-more = und { $count } weitere Zeilen
azworkspace-move-copied = { $added } von { $sent } Zeilen hinzugefügt. Cloudflare hat { $refused } nicht genommen.
azworkspace-move-paste-title = Zeilen, die die App nicht finden konnte
azworkspace-move-paste-lead = Die Zonendatei des alten Anbieters einfügen.
azworkspace-move-paste-label = Zonendatei
azworkspace-move-paste-placeholder = Zonendatei des alten Anbieters einfügen
azworkspace-move-paste-read = Datei lesen
azworkspace-move-paste-empty = Zuerst eine Zonendatei einfügen.
azworkspace-move-file-read = Die Datei enthält { $lines } Zeilen. { $cannot } davon lassen sich nicht kopieren.
azworkspace-move-check = Noch einmal prüfen
azworkspace-move-copy = Zeilen hinzufügen
azworkspace-move-copy-count = { $count } Zeilen hinzufügen
azworkspace-move-next = Weiter zu den Namensservern
azworkspace-move-not-ready = Noch nicht. Zuerst die fehlenden Zeilen hinzufügen und DNSSEC beim Anbieter ausschalten.
azworkspace-move-not-looked = Die Tabelle und DNSSEC sind noch nicht gelesen. „Noch einmal prüfen“ drücken.
azworkspace-move-confirm-title = { $count } Zeilen bei Cloudflare hinzufügen
azworkspace-move-confirm-what = Die App fügt { $count } Zeilen zur Zone von { $domain } bei Cloudflare hinzu.
azworkspace-move-confirm-dns-only = Jede Zeile kommt als „Nur DNS“ hinein. Cloudflare antwortet mit demselben Wert wie die alten Namensserver.
azworkspace-move-confirm-left-alone = Eine Zeile, die Cloudflare schon hält, bleibt, wie sie ist. Eine Zeile mit anderem Wert wird nicht geändert.
azworkspace-move-confirm-no-change = Die alten Namensserver antworten weiter für { $domain }.
azworkspace-move-confirm-go = { $count } Zeilen hinzufügen
azworkspace-move-cancel = Zurück
azworkspace-move-servers-lead = Beim Anbieter die Einstellungen von { $domain } öffnen. Die Namensserver suchen. Eigene Namensserver wählen und diese zwei eintragen:
azworkspace-move-servers-only = Nur diese zwei eintragen. Jeden alten Namensserver aus der Liste nehmen.
azworkspace-move-old-title = Die alten Namensserver
azworkspace-move-old-lead = Aufbewahren, sie werden zum Zurückgehen gebraucht.
azworkspace-move-switched-note = Drücken, wenn die neuen Namensserver beim Anbieter gespeichert sind.
azworkspace-move-switched = Ich habe sie geändert
azworkspace-move-to-lines = Zurück zu den Zeilen
azworkspace-move-wait-looking = Registry wird geprüft
azworkspace-move-wait-note = Dauert Minuten, manchmal ein bis zwei Tage.
azworkspace-move-wait-servers = Die Namensserver zum Eintragen
azworkspace-move-look = Jetzt nachsehen
azworkspace-move-back = Zurückgehen
azworkspace-move-verify-lead = Die Zone ist aktiv. Die App fragt jetzt die neuen Namensserver nach jeder Zeile.
azworkspace-move-verifying = Neue Namensserver werden gefragt
azworkspace-move-done = Cloudflare kümmert sich um das DNS von { $domain }. Jede Zeile ist da.
azworkspace-move-done-old = Die alte Zone beim Anbieter ist unverändert.
azworkspace-move-done-zone = Die Zone bei Cloudflare bleibt.
azworkspace-move-done-lines = Die Zeilen von { $domain } ab jetzt bei Cloudflare ändern.
azworkspace-move-back-title = Zurückgehen für { $domain }
azworkspace-move-back-what = Die App zeigt die alten Namensserver. Die Namensserver werden beim Anbieter eingetragen.
azworkspace-move-back-zone = Die Zone bei Cloudflare bleibt.
azworkspace-move-back-wait = Bis die alten Namensserver zurück sind, sehen manche Besucher noch die neuen. Das dauert Minuten, manchmal ein bis zwei Tage.
azworkspace-move-back-go = Alte Namensserver zeigen
azworkspace-move-gone-lead = Diese Namensserver für { $domain } beim Anbieter eintragen:
azworkspace-move-gone-none = Die App hat keine alten Namensserver gespeichert. Den Anbieter danach fragen.
azworkspace-move-gone-note = Die Zone bei Cloudflare bleibt, bis sie dort gelöscht wird.
azworkspace-move-again = Noch einmal beginnen
azworkspace-move-card-title = Cloudflare das DNS überlassen
azworkspace-move-card-lead = Das DNS von { $domain } zu Cloudflare umziehen. Die Domain bleibt bei ihrem Anbieter.
azworkspace-move-card-start = DNS umziehen
azworkspace-move-card-open = Umzug öffnen
azworkspace-move-card-lines = Ein Umzug ist begonnen. Die Zeilen werden kopiert.
azworkspace-move-card-servers = Ein Umzug ist begonnen. Die Namensserver beim Anbieter ändern.
azworkspace-move-card-wait = Ein Umzug wartet auf die Namensserver.
azworkspace-move-card-verify = Ein Umzug ist fast fertig: Die Prüfung jeder Zeile läuft.
azworkspace-move-card-done = Cloudflare kümmert sich um das DNS.
azworkspace-move-card-gone = Der Umzug wurde gestoppt. Die alten Namensserver beim Anbieter wieder eintragen.
azworkspace-move-log-done = Cloudflare kümmert sich jetzt um das DNS von { $domain }.
azworkspace-move-busy-open = Gespeicherter Umzug wird gelesen
azworkspace-move-busy-start = Zone wird bei Cloudflare angelegt
azworkspace-move-busy-paste = Zonendatei wird gelesen
azworkspace-move-busy-copy = Zeilen werden bei Cloudflare hinzugefügt
azworkspace-move-busy-check = Tabelle wird gelesen
azworkspace-move-busy-verify = Neue Namensserver werden gefragt
azworkspace-move-busy-save = Umzug wird gespeichert
azworkspace-move-busy-look = Registry wird geprüft
azworkspace-move-busy-key = Schlüssel wird geprüft

## Domain kaufen (ws_buy.rs, ws_buy_page.rs, ws_buy_sheets.rs)
azworkspace-buy-start-title = Eine Domain besorgen
azworkspace-buy-title = { $name } kaufen
azworkspace-buy-lead = Verkäufer für { $name } wählen.
azworkspace-buy-key-looking = Azlin sucht den Schlüssel.
azworkspace-buy-key-kept = Azlin hat den Schlüssel für { $seller }.
azworkspace-buy-check = Preis prüfen
azworkspace-buy-key-forget = Schlüssel vergessen
azworkspace-buy-dns-only = Der Schlüssel für { $seller } darf keine Domains registrieren. Er kann nur DNS-Einträge ändern. Einen neuen Schlüssel erstellen, der Domains registrieren darf.
azworkspace-buy-key-help-cloudflare = Im Cloudflare-Konto einen Schlüssel erstellen, der Domains registrieren darf. Das Zahlungsmittel bei Cloudflare bezahlt den Namen.
azworkspace-buy-key-help-epik = Den API-Schlüssel des Epik-Kontos einfügen. Epik nimmt den Preis vom Guthaben dieses Kontos.
azworkspace-buy-key-field = Schlüssel
azworkspace-buy-key-placeholder = Schlüssel hier einfügen
azworkspace-buy-key-save = Schlüssel prüfen und behalten
azworkspace-buy-price = { $price } { $currency }
azworkspace-buy-price-year = { $price } { $currency } für das erste Jahr
azworkspace-buy-review = Kauf prüfen
azworkspace-buy-open-seller = { $seller } öffnen
azworkspace-buy-sending-lead = Die Bestellung ist unterwegs.
azworkspace-buy-waiting-title = Trage { $name } ein ...
azworkspace-buy-look-now = Jetzt nachsehen
azworkspace-buy-open-title = Der Kauf von { $name } ist nicht abgeschlossen
azworkspace-buy-unknown-title = Ist der Kauf von { $name } durchgegangen?
azworkspace-buy-unknown-lead = Azlin weiß noch nicht, ob { $name } bei { $seller } gekauft wurde.
azworkspace-buy-unknown-note = Im Konto beim Verkäufer nachsehen, dann Noch einmal nachsehen drücken.
azworkspace-buy-look-again = Noch einmal nachsehen
azworkspace-buy-dismiss = Es ist nicht durchgegangen
azworkspace-buy-receipt-title = { $name } gehört Ihnen
azworkspace-buy-label-name = Name
azworkspace-buy-label-paid = Bezahlt
azworkspace-buy-label-bought = Gekauft am
azworkspace-buy-label-expires = Läuft bis
azworkspace-buy-label-seller = Verkäufer
azworkspace-buy-label-price = Preis
azworkspace-buy-label-period = Zeitraum
azworkspace-buy-label-charged = Belastet wird
azworkspace-buy-paid = { $price } { $currency }
azworkspace-buy-use = { $name } im Arbeitsbereich verwenden
azworkspace-buy-close = Schließen
azworkspace-buy-confirm-title = Kauf bestätigen
azworkspace-buy-charged-cloudflare = Das Zahlungsmittel des Cloudflare-Kontos
azworkspace-buy-charged-epik = Das Guthaben des Epik-Kontos
azworkspace-buy-premium-line = Das ist ein Premium-Name. Er kostet weit mehr als ein normaler Name.
azworkspace-buy-caps = Azlin hält einen Kauf an, der mehr als { $one } { $currency } kostet, und Käufe von mehr als { $day } { $currency } an einem Tag.
azworkspace-buy-period = { $years ->
    [one] { $years } Jahr
   *[other] { $years } Jahre
}
azworkspace-buy-not-allowed = Die Rolle darf keine Domain kaufen.
azworkspace-buy-open = Der Kauf von { $name } bei { $seller } ist nicht abgeschlossen. Zuerst dort nachsehen. Kein neuer Kauf ausgelöst.
azworkspace-buy-sending = Eine Bestellung ist unterwegs. Auf die Antwort warten.
azworkspace-buy-mismatch = Die Worte auf dem Bildschirm passen nicht zur Bestellung für { $name }. Kein Kauf durchgeführt.
azworkspace-buy-gone = { $name } steht nicht mehr zum Verkauf. Kein Kauf durchgeführt.
azworkspace-buy-gone-sheet = Dieser Kauf ist nicht mehr offen.
azworkspace-buy-key-shape = Der Schlüssel sieht falsch aus. Er besteht aus einer Zeile ohne Leerzeichen.
azworkspace-buy-key-forgotten = Azlin hat den Schlüssel für { $seller } vergessen.
azworkspace-buy-keyring = Der Schlüsselspeicher dieses Computers hat den Schlüssel für { $seller } nicht behalten. Azlin hält ihn bis zum Schließen der App.
azworkspace-buy-no-key = Für { $seller } gibt es noch keinen Schlüssel. Zuerst einen einfügen.
azworkspace-buy-no-account = Dieser Schlüssel sieht kein Cloudflare-Konto.
azworkspace-buy-many-accounts = Dieser Schlüssel sieht mehr als ein Cloudflare-Konto. Azlin rät nicht, welches zahlt. Einen Schlüssel für ein Konto erstellen.
azworkspace-buy-no-answer = Der Verkäufer hat für { $name } nicht geantwortet. Kein Kauf durchgeführt.
azworkspace-buy-busy-key = Schlüssel wird geprüft
azworkspace-buy-busy-look = Konto wird geprüft
azworkspace-buy-busy-check = Preis wird abgefragt
azworkspace-buy-busy-buy = Bestellung wird gesendet
azworkspace-buy-bought = { $name } bei { $seller } gekauft.
azworkspace-buy-price-changed = { $name } kostet jetzt { $price } { $currency }. Kein Kauf durchgeführt. Es noch einmal lesen und bestätigen.
azworkspace-buy-dismissed = Der Kauf ist geschlossen. Kein Kauf durchgeführt.
azworkspace-buy-dismiss-none = Offene Käufe bleiben bestehen. Ein Kauf, an dem der Verkäufer arbeitet, bleibt offen.
azworkspace-buy-seller-unknown = der Registrierungsstelle
azworkspace-buy-expires-yellow = { $days ->
    [one] { $name } läuft in 1 Tag ab, am { $date }. Den Namen bei { $seller } verlängern.
   *[other] { $name } läuft in { $days } Tagen ab, am { $date }. Den Namen bei { $seller } verlängern.
}
azworkspace-buy-expires-red = { $days ->
    [0] { $name } läuft heute ab, am { $date }. Den Namen jetzt bei { $seller } verlängern.
    [one] { $name } läuft in 1 Tag ab, am { $date }. Den Namen jetzt bei { $seller } verlängern.
   *[other] { $name } läuft in { $days } Tagen ab, am { $date }. Den Namen jetzt bei { $seller } verlängern.
}
azworkspace-buy-expired = { $name } ist am { $date } abgelaufen. Jemand anderes könnte ihn nehmen. Den Namen bei { $seller } verlängern.
azworkspace-buy-limits-title = Ausgabengrenzen
azworkspace-buy-limits-lead = Azlin hält einen Kauf über diesen Grenzen an, in { $currency }.
azworkspace-buy-limit-one = Höchstens für einen Namen
azworkspace-buy-limit-day = Höchstens an einem Tag
azworkspace-buy-limit-placeholder = 50.00
azworkspace-buy-limits-save = Grenzen speichern
azworkspace-buy-limits-saved = Die Grenzen sind gespeichert.
azworkspace-buy-limits-unreadable = Die Datei mit den Grenzen lässt sich nicht lesen. Es gelten die Standardgrenzen.
azworkspace-buy-limits-write = Die Grenzen lassen sich nicht speichern. Es bleibt bei den alten.
azworkspace-buy-limit-shape = Eine Grenze ist eine Zahl, zum Beispiel 50 oder 49.90.
azworkspace-buy-busy-limits = Grenzen werden gespeichert

## Die Gruppendatei (ws_groups_file.rs, groups_settings)
azworkspace-groups-file-title = Gruppendatei
azworkspace-groups-file-lead = Die Gruppen, ihre Personen und Rollen als eine signierte Datei im Ordner des Laufwerks.
azworkspace-groups-file-write = Gruppendatei schreiben
azworkspace-groups-file-read = Gruppendatei lesen
azworkspace-groups-file-written = { $groups } Gruppen und { $members } Mitgliedschaften geschrieben, Version { $rev }.
azworkspace-groups-file-imported = Die Gruppen wurden ersetzt: { $groups } Gruppen und { $members } Mitgliedschaften.
azworkspace-groups-file-imported-repaired = Die Gruppen wurden ersetzt: { $groups } Gruppen und { $members } Mitgliedschaften. { $repairs ->
    [one] Eine Sache wurde
   *[other] { $repairs } Sachen wurden
} dabei repariert.
azworkspace-groups-file-missing = Im Ordner { $folder } liegt keine Gruppendatei.
azworkspace-groups-key-missing = Im Ordner { $folder } liegt eine Gruppendatei, aber nicht der öffentliche Schlüssel, der sie prüft.
azworkspace-groups-sheet-import = Gruppendatei
azworkspace-groups-import-title = Gruppen ersetzen?
azworkspace-groups-import-lead = Die Datei enthält { $groups } Gruppen und { $members } Mitgliedschaften, Version { $rev }.
azworkspace-groups-import-key-own = Die Signatur wird mit dem Schlüssel dieses Computers geprüft.
azworkspace-groups-import-key-other = Die Signatur wird mit dem Schlüssel aus dem Ordner geprüft, nicht mit einem Schlüssel dieses Computers. Jeder, der in den Ordner schreiben darf, könnte ihn dorthin gelegt haben. Ersetzen Sie die Gruppen nur, wenn das der Schlüssel Ihres Arbeitsbereichs ist:
azworkspace-groups-import-warning = Das ersetzt die { $groups } Gruppen und { $members } Mitgliedschaften hier durch die der Datei. Personen aus der Datei, die nicht in diesem Arbeitsbereich sind, bleiben draußen.
azworkspace-groups-import-not-newer = Die Datei hat Version { $file } der Gruppen. Hier ist es Version { $here }. Nur eine neuere Datei kann die Gruppen ersetzen.
azworkspace-groups-import-old = Die Datei ist nicht neuer als die Gruppen hier.
azworkspace-groups-import-go = Gruppen ersetzen
azworkspace-groups-import-nothing = Es wurde keine Datei gelesen.
azworkspace-busy-groups-write = Die Gruppen werden signiert und geschrieben
azworkspace-busy-groups-read = Die Gruppendatei wird gelesen

## Geheimnis-Ablagen und gespeicherte Geheimnisse (secret_stores.rs, secrets_flow.rs)
azworkspace-store-kind-libsql = Turso-Datenbank
azworkspace-store-kind-vault = Tresor
azworkspace-store-kind-azlin = Datei auf diesem Computer
azworkspace-store-access-ro = Nur lesen
azworkspace-store-access-rw = Lesen und schreiben
azworkspace-kept-scope-org = Organisation
azworkspace-kept-scope-repo = Repository
azworkspace-kept-scope-env = Umgebung
azworkspace-kept-scope-runner = Runner
azworkspace-kept-scope-line-org = Ganze Organisation
azworkspace-kept-scope-line-repo = Repository { $target }
azworkspace-kept-scope-line-env = Umgebung { $target }
azworkspace-kept-scope-line-runner = Runner { $target }
azworkspace-store-err-not-found = Diese Ablage oder dieses Geheimnis ist nicht mehr vorhanden. Liste neu laden.
azworkspace-store-err-exists = Dieser Name ist schon vergeben. Namen, die sich nur in der Groß- und Kleinschreibung unterscheiden, gelten als gleich.
azworkspace-store-err-no-keyring = Dieser Computer hat gerade keinen sicheren Platz für Tokens und Schlüssel. Melden Sie sich neu am Computer an und laden Sie dann neu. Unter Linux muss der GNOME-Schlüsselbund oder KWallet laufen.
azworkspace-store-err-keyring-denied = Azlin durfte den Schlüssel nicht lesen. Nichts wurde geändert. Versuchen Sie es erneut.
azworkspace-store-err-account-token = Das ist ein Konto-Token, kein Datenbank-Token. Eine Datenbank nimmt es nicht an, und ein Konto-Token mit vollem Zugriff kann jede Datenbank seiner Gruppe löschen. Es wurde nicht gespeichert. Stattdessen ein Datenbank-Token erstellen: im Turso-Dashboard die Datenbank öffnen und dort ein Token erstellen, oder turso db tokens create mit dem Namen der Datenbank ausführen. Für ein Token, das ein Runner nutzt, --read-only anhängen.
azworkspace-store-err-token-rejected = Die Ablage hat dieses Token nicht angenommen. Prüfen, ob es zu dieser Datenbank gehört und noch gültig ist. Bei Bedarf ein neues Datenbank-Token erstellen.
azworkspace-store-err-unreachable = Die Ablage ist nicht erreichbar. Adresse und Netzwerk prüfen, dann erneut versuchen.
azworkspace-store-err-read-only = Das Token dieser Ablage darf nur lesen. Um hier Geheimnisse zu ändern, die Ablage mit einem Token verbinden, das auch schreiben darf.
azworkspace-store-err-active = Dies ist die aktive Ablage. Zuerst eine andere Ablage aktiv schalten, dann diese löschen.
azworkspace-store-err-built-in = Die lokale Ablage ist immer vorhanden. Sie lässt sich nicht löschen.
azworkspace-store-err-bad-name = Dieser Name ist nicht zulässig. Der Name einer Ablage ist ein Wort aus Buchstaben, Ziffern, Punkten, Bindestrichen und Unterstrichen. Ein Geheimnisname besteht aus Buchstaben, Ziffern und Unterstrichen und beginnt nicht mit einer Ziffer. Ein Name darf nicht wie ein Token aussehen.
azworkspace-store-err-bad-address = Diese Adresse ist nicht zulässig. Eine Turso-Adresse beginnt mit libsql://, die eines Tresors mit https://, und eine lokale Datei ist ein vollständiger Pfad.
azworkspace-store-err-too-large = Zu lang. Erlaubt sind höchstens { $max }.
azworkspace-store-err-too-many = Die Liste ist voll. Erlaubt sind höchstens { $max } Einträge.
azworkspace-store-err-damaged = Der Inhalt der Ablage ist beschädigt und lässt sich nicht lesen.
azworkspace-store-err-missing-key = Der Schlüssel { $item } dieser Ablage ist nicht auf diesem Computer. Die Ablage kommt vielleicht von einem anderen Computer. Verbinden Sie die Ablage erneut.
azworkspace-store-err-not-built = Geheimnis-Ablagen sind in diesem Build noch nicht enthalten.
azworkspace-store-err-failed = Die Ablage konnte das nicht ausführen. Erneut versuchen. Bei weiterem Fehlschlag das Protokoll ansehen.
azworkspace-kept-err-conflict = Dieses Geheimnis wurde zwischenzeitlich geändert. Es steht jetzt bei Version { $version }. Nichts wurde überschrieben. Wert neu laden, dann erneut bearbeiten.
azworkspace-kept-check-denied = Die Prüfung an diesem Computer ist fehlgeschlagen. Der Wert bleibt verborgen.
azworkspace-kept-check-open = Die Rückfrage dieses Computers ist noch offen. Beantworten Sie sie zuerst.
azworkspace-kept-check-cancelled = Die Prüfung wurde abgebrochen. Der Wert bleibt verborgen.
azworkspace-kept-check-unavailable = Dieser Computer kann keine Prüfung abfragen. Es wird kein Wert angezeigt.
azworkspace-kept-check-show = Wert von { $name } anzeigen
azworkspace-kept-check-edit = Wert von { $name } bearbeiten
azworkspace-kept-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen Ablagen und Geheimnisse ändern.
azworkspace-store-name-empty = Namen für die Ablage eingeben.
azworkspace-store-limit-name = Der Name ist länger als { $max } Zeichen.
azworkspace-store-limit-address = Die Adresse ist länger als { $max } Zeichen.
azworkspace-store-address-empty = Adresse der Ablage eingeben.
azworkspace-store-token-empty = Token der Ablage einfügen.
azworkspace-store-limit-token = Das Token ist länger als { $max } Zeichen. Ein Datenbank-Token ist kürzer. Eingefügten Text prüfen.
azworkspace-kept-name-empty = Namen des Geheimnisses eingeben.
azworkspace-kept-limit-name = Der Name ist länger als { $max } Zeichen.
azworkspace-kept-target-empty = Eingeben, worauf sich der Geltungsbereich bezieht.
azworkspace-kept-limit-target = Dies ist länger als { $max } Zeichen.
azworkspace-kept-target-rule-repo = Ein Repository ist ein Name oder Inhaber/Name. Erlaubt sind Buchstaben, Ziffern, Punkte, Unterstriche und Bindestriche.
azworkspace-kept-target-rule-env = Eine Umgebung ist ein Wort aus Buchstaben, Ziffern, Punkten, Unterstrichen und Bindestrichen, zum Beispiel production.
azworkspace-kept-target-rule-runner = Ein Runner ist ein Wort aus Buchstaben, Ziffern, Punkten, Unterstrichen und Bindestrichen, zum Beispiel build-runner-1.
azworkspace-kept-target-rule-org = Die ganze Organisation braucht keinen Namen.
azworkspace-kept-value-empty = Wert eingeben
azworkspace-kept-limit-value = Der Wert ist größer als { $max } Byte.
azworkspace-kept-value-nul = Ein Wert darf kein Nullbyte enthalten.

## Der Reiter Ablagen: Seite, Blätter und Meldungen (ws_secrets.rs, ws_secrets_ui.rs, ws_secret_sheets.rs)
azworkspace-view-stores = Ablagen
azworkspace-busy-store-look = Ablagen werden gelesen
azworkspace-busy-store-connect = Token wird geprüft
azworkspace-busy-store-work = Ablage wird bearbeitet
azworkspace-busy-kept-ask = Warten auf die Prüfung an diesem Computer
azworkspace-busy-kept-work = Geheimnis wird bearbeitet
azworkspace-stores-add = Ablage verbinden
azworkspace-stores-reload = Neu laden
azworkspace-stores-heading = Ablagen
azworkspace-stores-not-loaded = Die Ablagen sind noch nicht gelesen.
azworkspace-store-active = In Benutzung
azworkspace-store-use = Diese Ablage verwenden
azworkspace-store-test = Token prüfen
azworkspace-store-forget = Vergessen
azworkspace-store-connected-ro = { $name } ist verbunden. Das Token darf nur lesen. Mit Diese Ablage verwenden darin arbeiten.
azworkspace-store-connected-rw = { $name } ist verbunden. Das Token darf lesen und schreiben. Mit Diese Ablage verwenden darin arbeiten.
azworkspace-store-switched = { $name } ist jetzt die Ablage in Benutzung.
azworkspace-store-tested-ro = Das Token von { $name } funktioniert. Es darf nur lesen.
azworkspace-store-tested-rw = Das Token von { $name } funktioniert. Es darf lesen und schreiben.
azworkspace-store-deleted = { $name } ist auf diesem Computer vergessen. Beim entfernten Dienst wurde nichts gelöscht.
azworkspace-kept-heading = Geheimnisse in { $store }
azworkspace-kept-empty = In dieser Ablage ist noch kein Geheimnis gespeichert.
azworkspace-kept-not-loaded = Die Ablagen sind noch nicht gelesen. Neu laden drücken.
azworkspace-kept-add = Neues Geheimnis
azworkspace-kept-show = Anzeigen
azworkspace-kept-edit = Bearbeiten
azworkspace-kept-rotate = Neuer Wert
azworkspace-kept-delete = Löschen
azworkspace-kept-version = Version { $version }, { $date }
azworkspace-kept-version-only = Version { $version }
azworkspace-kept-gone = Dieser Wert ist nicht mehr auf dem Bildschirm.
azworkspace-kept-saved = { $name } ist als Version { $version } gespeichert.
azworkspace-kept-rotated = { $name } hat einen neuen Zufallswert. Es ist Version { $version }.
azworkspace-kept-edited = { $name } ist als Version { $version } gespeichert.
azworkspace-kept-deleted = { $name } ist mit { $versions } Versionen gelöscht. Es ist aus den Listen von { $runners } Runnern entfernt.
azworkspace-store-sheet-connect = Ablage verbinden
azworkspace-store-name = Name der Ablage
azworkspace-store-name-ph = team-turso
azworkspace-store-name-rule = Ein Wort aus Buchstaben, Ziffern, Punkten, Bindestrichen und Unterstrichen, höchstens { $max } Zeichen.
azworkspace-store-address = Adresse
azworkspace-store-address-ph-libsql = libsql://name-organisation.turso.io
azworkspace-store-address-ph-vault = https://vault.example.org:8200
azworkspace-store-address-ph-azlin = Vollständiger Pfad der Datei, oder leer für die übliche Datei
azworkspace-store-token = Token
azworkspace-store-token-ph = Token einfügen
azworkspace-store-howto-libsql = Im Turso-Dashboard die Datenbank öffnen und dort ein Token erstellen. Oder turso db tokens create mit dem Namen der Datenbank ausführen. Für ein Token, das ein Runner nutzt, --read-only anhängen. Ein Konto-Token wird nicht angenommen.
azworkspace-store-howto-vault = Ein Token verwenden, das die Geheimnisse des KV-Speichers, Version 2, unter secret/ lesen und schreiben darf. Ein Tresor verschlüsselt seine Werte selbst.
azworkspace-store-howto-azlin = Eine Datei auf diesem Computer. Die Adresse leer lassen für die übliche Datei.
azworkspace-store-connect-go = Verbinden
azworkspace-store-sheet-delete = Ablage vergessen
azworkspace-store-delete-title = { $name } vergessen?
azworkspace-store-delete-lead = Entfernt den Eintrag und sein Token von diesem Computer. Die Geheimnisse bleiben beim Dienst.
azworkspace-store-delete-go = Ablage vergessen
azworkspace-kept-sheet-new = Neues Geheimnis
azworkspace-kept-new-intro = Wird in { $store } gespeichert
azworkspace-kept-name = Name
azworkspace-kept-name-ph = PAGES_DEPLOY_KEY
azworkspace-kept-name-rule = Buchstaben, Ziffern und Unterstriche, nicht mit einer Ziffer beginnend, höchstens { $max } Zeichen. Der Name funktioniert als Variable eines Auftrags. Er darf nicht wie ein Token aussehen.
azworkspace-kept-scope = Gilt für
azworkspace-kept-target = Name
azworkspace-kept-target-ph = Name
azworkspace-kept-runner-here = Dieser Computer
azworkspace-kept-target-hint-org = Die ganze Organisation braucht keinen Namen.
azworkspace-kept-target-hint-repo = Das Repository: ein Name oder Eigentümer/Name, höchstens { $max } Zeichen.
azworkspace-kept-target-hint-env = Die Umgebung: ein Wort, zum Beispiel production, höchstens { $max } Zeichen.
azworkspace-kept-target-hint-runner = Der Runner: ein Wort, zum Beispiel build-runner-1, höchstens { $max } Zeichen.
azworkspace-kept-value = Wert
azworkspace-kept-value-ph = Wert einfügen
azworkspace-kept-value-note = Höchstens { $max } Byte.
azworkspace-kept-save = Speichern
azworkspace-kept-random = Zufallswert verwenden
azworkspace-kept-sheet-shown = Wert
azworkspace-kept-hide = Verbergen
azworkspace-kept-sheet-edit = Geheimnis bearbeiten
azworkspace-kept-edit-new = Neuer Wert
azworkspace-kept-edit-reload = Neu laden
azworkspace-kept-edit-blind = Der aktuelle Wert wird auf diesem Computer nicht angezeigt. Die Änderung wird nur gespeichert, wenn niemand das Geheimnis seit dem Öffnen dieses Blatts geändert hat.
azworkspace-kept-edit-blind-reload = Das nächste Speichern ersetzt Version { $version }.
azworkspace-kept-edit-blind-same = Das Geheimnis ist weiterhin bei Version { $version }.
azworkspace-kept-sheet-rotate = Neuer Wert
azworkspace-kept-rotate-title = Neuen Wert für { $name } erzeugen?
azworkspace-kept-rotate-lead = Das Geheimnis erhält einen Zufallswert als nächste Version. Aufträge erhalten ab jetzt den neuen Wert.
azworkspace-kept-rotate-go = Neuen Wert erzeugen
azworkspace-kept-sheet-delete = Geheimnis löschen
azworkspace-kept-delete-title = { $name } aus { $store } löschen?
azworkspace-kept-delete-lead = Löscht das Geheimnis mit allen Versionen. Das lässt sich nicht rückgängig machen.
azworkspace-kept-delete-runners = Diese Runner dürfen es jetzt sehen: { $runners }. Der Name wird aus ihren Listen entfernt.
azworkspace-kept-delete-other-scope = Ein Geheimnis desselben Namens in einem anderen Geltungsbereich bleibt, deshalb sehen die Runner den Namen weiterhin.
azworkspace-kept-delete-go = Geheimnis löschen

# Netze, die Programme auf einem Server, das Netz der Runner.
azworkspace-networks-kind-pages = Pages-Netz
azworkspace-networks-kind-runners = Runner-Netz
azworkspace-networks-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen die Netze ändern.
azworkspace-networks-name-empty = Einen Namen für das Netz eingeben.
azworkspace-networks-name-invalid = Ein Netzname hat höchstens { $max } Buchstaben, Ziffern, Punkte, Bindestriche oder Unterstriche und beginnt nicht mit einem Punkt oder Bindestrich.
azworkspace-networks-exists = Ein Netz namens { $name } gibt es schon.
azworkspace-networks-limit = Es kann höchstens { $max } Netze geben.
azworkspace-networks-unknown = Netz nicht gefunden
azworkspace-networks-in-use = { $count ->
    [one] Das Netz liefert noch eine Seite aus. Zuerst die Seite verschieben.
   *[other] Das Netz liefert noch { $count } Seiten aus. Zuerst diese verschieben.
}
azworkspace-networks-limit-members = Ein Netz nimmt höchstens { $max } Server auf.
azworkspace-networks-member-needs-program = { $program } ist auf diesem Server noch nicht installiert. Zuerst installieren.
azworkspace-pages-limit-networks = Eine Seite darf von höchstens { $max } Netzen ausgeliefert werden.
azworkspace-pages-network-needs-proxy = Nur eine Seite, die von den eigenen Servern ausgeliefert wird, kann ein Netz haben.
azworkspace-pages-vm-from-network = Die Server dieser Seite ergeben sich aus ihren Netzen. Stattdessen die Netze ändern.
azworkspace-pages-rollout-needs-proxy = Nur eine Seite, die von den eigenen Servern ausgeliefert wird, hat Versionen zum Ausrollen.
azworkspace-pages-rollout-needs-network = Die Seite zuerst in ein Netz mit einem Server legen.
azworkspace-pages-rollout-percent = Ein Rollout erreicht 1 bis 100 Prozent der Besucher.
azworkspace-pages-rollout-no-live = Noch ist keine Version aktiv. Die erste auf 100 Prozent ausrollen.
azworkspace-pages-rollout-same = Diese Version ist schon die aktive.
azworkspace-pages-preview-minutes = Eine Vorschau dauert zwischen { $least } und { $most } Minuten.
azworkspace-pages-state-differs = { $count ->
    [one] Ein Server stimmt mit den anderen nicht überein
   *[other] { $count } Server stimmen mit den anderen nicht überein
}
azworkspace-pages-state-rollout = { $version } geht an { $percent } Prozent der Besucher
azworkspace-pages-agree-unknown = Noch nicht gefragt, ob die Server übereinstimmen
azworkspace-pages-agree-all = { $count ->
    [one] Der Server ist wie vorgesehen
   *[other] Alle { $count } Server stimmen überein
}
azworkspace-pages-agree-differs = { $agree } von { $total } Servern stimmen überein. Diese nicht: { $vms }
azworkspace-pages-delivery-missed = { $done } von { $total } Servern haben es übernommen. Diese nicht: { $vms }
azworkspace-pages-delivery-unsure = Keine Antwort von { $unsure }. Bitte sehen Sie in der Liste der Server nach, ob es angekommen ist.
azworkspace-pages-delivery-missed-and-unsure = { $done } von { $total } Servern haben es übernommen. Diese nicht: { $vms }. Keine Antwort von { $unsure }. Bitte sehen Sie in der Liste der Server nach, ob es angekommen ist.
azworkspace-pages-backend-unreachable = Kein Server antwortet
azworkspace-pages-backend-not-built = { $what } ist mit diesem Fenster noch nicht verbunden.
azworkspace-pages-backend-failed = Die Server haben es nicht ausgeführt. Das Protokoll nennt den Grund.
azworkspace-pages-backend-no-site = Die Server haben die Seite { $host } nicht.
azworkspace-pages-backend-no-version = Die Server haben die Version { $version } nicht.
azworkspace-pages-backend-previews-full = Eine Seite kann höchstens { $max } Vorschau-Links gleichzeitig haben. Zuerst einen beenden.
azworkspace-pages-backend-key-failed = Der Schlüsselspeicher antwortet nicht: { $why }
azworkspace-program-step-connect = Verbinden und den Host-Schlüssel prüfen
azworkspace-program-step-copy = Das Programm auf den Server kopieren
azworkspace-program-step-install = Benutzer, Ordner und Dienst einrichten
azworkspace-program-step-check = Prüfen, ob es antwortet
azworkspace-program-failed = Die Installation wurde abgebrochen. Das Protokoll nennt den Grund.
azworkspace-program-failed-at = Die Installation wurde bei Schritt { $step } von { $of } abgebrochen. Das Protokoll nennt den Grund.
azworkspace-program-unreachable = Der Server antwortet nicht.
azworkspace-program-host-key-changed = Der Host-Schlüssel des Servers ist nicht der bestätigte. Prüfen, ob es noch der eigene Server ist.
azworkspace-program-not-built = { $what } ist mit diesem Fenster noch nicht verbunden.
azworkspace-program-needs-role = Der Server braucht zuerst die Rolle für { $program }.
azworkspace-program-needs-host-key = Zuerst den Host-Schlüssel von { $vm } bestätigen.
azworkspace-program-no-key = Der Server hat keinen Schlüssel zum Anmelden.
azworkspace-program-name-taken = Ein anderer Server hat schon ein Programm namens { $name }.
azworkspace-mesh-unreachable = Das Programm antwortet nicht.
azworkspace-mesh-gone = Die Anfrage ist erledigt: abgelaufen oder schon beantwortet.
azworkspace-mesh-code-differs = Der Code ist nicht der Code der Anfrage. Es wurde nichts angenommen.
azworkspace-mesh-not-built = { $what } ist mit diesem Fenster noch nicht verbunden.
azworkspace-mesh-failed = Die Runner haben es nicht ausgeführt. Das Protokoll nennt den Grund.
azworkspace-mesh-no-machine = Es gibt keinen Rechner namens { $name }.
azworkspace-mesh-members-unread = Die Verbund-Mitglieder fehlen in der Liste: { $why }
azworkspace-mesh-host-key-new = Der Host-Schlüssel von { $host } ist noch nicht bestätigt. Es wurde nichts gesendet.
azworkspace-mesh-limit = Nur die ersten { $max } Einträge werden angezeigt.
azworkspace-mesh-notify-title = Ein Runner möchte beitreten
azworkspace-mesh-notify-body = { $name } möchte Ihren Runnern beitreten.

# The screens of the networks, the programs on a server, the calls to the machines, the mesh of runners.
azworkspace-backend-sample = Beispieldaten: Nichts hiervon erreicht einen echten Rechner.
azworkspace-cli-same = Dasselbe im Terminal:
azworkspace-view-networks = Netzwerke
azworkspace-busy-mesh = Die Runner werden gefragt
azworkspace-busy-mesh-look = Runner werden geprüft
azworkspace-busy-network = Die Server werden dem Netzwerk angeglichen
azworkspace-busy-pages-deploy = Die neue Version wird auf die Server gelegt
azworkspace-busy-pages-look = Server werden geprüft
azworkspace-busy-pages-preview = Der Vorschau-Link wird erstellt
azworkspace-busy-pages-rollout = Die Server werden informiert
azworkspace-busy-pages-remove = Die Seite wird von den Servern genommen
azworkspace-busy-program = Das Programm wird auf den Server gelegt
azworkspace-programs-title = Programme
azworkspace-program-purpose-azproxy = Liefert Ihre Seiten an Besucher aus.
azworkspace-program-purpose-azci = Baut und testet, zusammen mit den anderen Runnern.
azworkspace-program-absent = Nicht installiert
azworkspace-program-installed = Installiert: { $version }
azworkspace-program-install = Installieren
azworkspace-program-update = Aktualisieren
azworkspace-program-both = Beide installieren
azworkspace-program-again = Erneut versuchen
azworkspace-program-busy = Eine andere Installation läuft. Warten, bis sie fertig ist.
azworkspace-program-host-key-first = Zuerst den Host-Schlüssel des Servers bestätigen.
azworkspace-program-running = { $program } wird installiert.
azworkspace-program-show-steps = Schritte zeigen
azworkspace-program-sheet = Programm installieren
azworkspace-program-sheet-head = { $program } auf { $server }
azworkspace-program-none = Keine Installation zu zeigen.
azworkspace-program-of-total = Programm { $index } von { $total }
azworkspace-program-step-line = [{ $n }/{ $of }] { $what }
azworkspace-program-step-done = erledigt
azworkspace-program-step-failed = hier abgebrochen
azworkspace-program-step-running = läuft
azworkspace-program-step-waiting = wartet
azworkspace-program-wait = Das dauert ein bis zwei Minuten.
azworkspace-program-done = { $program } liegt jetzt auf { $server } ({ $version }).
azworkspace-program-done-log = { $program } wurde auf { $server } gelegt.
azworkspace-program-port = Es antwortet auf Port { $port }.
azworkspace-program-joined = Es ist dem Netzwerk { $name } beigetreten.
azworkspace-program-ready-azproxy = Es ist bereit, Seiten auszuliefern.
azworkspace-program-ready-azci = Es ist bereit zum Bauen.
azworkspace-program-pick-network = Das Netzwerk wählen, zu dem es gehört.
azworkspace-program-to-networks = Netzwerk wählen
azworkspace-networks-hint-pages = Ein zweites Netzwerk liefert einige Seiten von anderen Servern aus.
azworkspace-networks-hint-runners = Ein zweites Netzwerk hält einige Runner getrennt.
azworkspace-networks-new = Neues Netzwerk
azworkspace-networks-none = Noch kein Netzwerk. Das erste entsteht, wenn ein Server sein Programm bekommt.
azworkspace-networks-none-open = Kein Netzwerk geöffnet.
azworkspace-networks-counts = Server: { $servers }. Seiten: { $pages }.
azworkspace-networks-servers = Server
azworkspace-networks-no-servers = Noch kein Server in diesem Netzwerk.
azworkspace-networks-pages = Seiten in diesem Netzwerk
azworkspace-networks-no-pages = Noch keine Seite wird von diesem Netzwerk ausgeliefert.
azworkspace-networks-add-server = Server hinzufügen
azworkspace-networks-remove-server = Entfernen
azworkspace-networks-sheet-network = Netzwerk
azworkspace-networks-sheet-new = Neues Netzwerk
azworkspace-networks-sheet-add = Server hinzufügen
azworkspace-networks-sheet-remove = Server herausnehmen
azworkspace-networks-name = Name
azworkspace-networks-name-ph = zum Beispiel edge
azworkspace-networks-name-rule = Höchstens { $max } Buchstaben, Ziffern, Punkte, Bindestriche oder Unterstriche.
azworkspace-networks-create = Erstellen
azworkspace-networks-add = Hinzufügen
azworkspace-networks-add-none = Kein weiterer Server hat die Rolle. Zuerst einen Server hinzufügen oder unter Server einem Server die Rolle geben.
azworkspace-networks-install-first = Zuerst installieren
azworkspace-networks-needs-program = { $program } ist noch nicht darauf
azworkspace-networks-remove-ask = { $server } aus { $network } nehmen?
azworkspace-networks-remove-note = Entfernt den Server aus diesem Netzwerk. Der Server bleibt, wie er ist.
azworkspace-networks-remove-go = Herausnehmen
azworkspace-networks-served-by = Ausgeliefert von
azworkspace-networks-your-servers = Eigene Server
azworkspace-pages-add-your-servers = Ihre Server liefern diese Seite aus.
azworkspace-pages-network-added = Die Seite wird jetzt von diesem Netzwerk ausgeliefert.
azworkspace-pages-network-removed = Die Server dieses Netzwerks liefern die Seite weiter aus, bis sie dort entfernt wird. Im Terminal: { $command }
azworkspace-pages-servers-title = Auf Ihren Servern
azworkspace-pages-chip-rollout = Rollout { $version } bei { $percent } %
azworkspace-pages-chip-staged = wartet { $version }
azworkspace-pages-chip-problem = Problem
azworkspace-pages-deploy = Bereitstellen
azworkspace-pages-preview = Vorschau
azworkspace-pages-rollout = Ausrollen
azworkspace-pages-resend = Erneut senden
azworkspace-pages-end-previews = Vorschauen beenden
azworkspace-pages-look = Jetzt prüfen
azworkspace-pages-look-none = Noch kein Netzwerk hat einen Server, den man ansehen könnte.
azworkspace-pages-looked = Letzte Prüfung { $ago }
azworkspace-pages-report-none = Die Server wurden noch nicht gefragt.
azworkspace-pages-report-down = antwortet nicht
azworkspace-pages-report-live = liefert { $version } aus
azworkspace-pages-report-staged = wartet: { $versions }
azworkspace-pages-report-rollout = { $version } bei { $percent } %
azworkspace-pages-sheet-deploy = Version bereitstellen
azworkspace-pages-sheet-rollout = Version ausrollen
azworkspace-pages-sheet-rollback = Zurückgehen
azworkspace-pages-sheet-preview = Version in der Vorschau
azworkspace-pages-sheet-links = Vorschau-Link
azworkspace-pages-deploy-to = Eine neue Version von { $page } auf die Server legen von: { $networks }.
azworkspace-pages-source-folder = Ein Ordner
azworkspace-pages-source-sdt = Eine .sdt-Datei
azworkspace-pages-deploy-folder = Der Ordner mit der Seite
azworkspace-pages-deploy-folder-ph = /pfad/zur/seite
azworkspace-pages-deploy-file = Die .sdt-Datei
azworkspace-pages-deploy-file-ph = /pfad/zur/seite.sdt
azworkspace-pages-deploy-first = Das ist die erste Version. Sie geht sofort live.
azworkspace-pages-deploy-staged = Zurückhalten, bis ich sie ausrolle
azworkspace-pages-deploy-staged-note = Besucher sehen die aktive Version, bis Sie ausrollen.
azworkspace-pages-deploy-live-note = Geht sofort für alle live.
azworkspace-pages-deploy-go = Bereitstellen
azworkspace-pages-deploy-path-empty = Zuerst den Ordner oder die Datei eintragen.
azworkspace-pages-version-is-live = { $version } (aktiv)
azworkspace-pages-percent = { $percent } %
azworkspace-pages-minutes = { $minutes } Minuten
azworkspace-pages-rollout-version = Version
azworkspace-pages-rollout-share = Anteil der Besucher
azworkspace-pages-rollout-full = Bei 100 Prozent wird die Version für alle aktiv.
azworkspace-pages-rollout-part = Die übrigen Besucher behalten die aktive Version.
azworkspace-pages-rollout-go = Ausrollen
azworkspace-pages-rollback-ask = Die Besucher von { $live } zurück auf { $older } schicken?
azworkspace-pages-rollback-note = Alle Server gehen sofort zurück. Die neuere Version bleibt auf den Servern.
azworkspace-pages-rollback-go = Zurückgehen
azworkspace-pages-preview-note = Öffnet eine Version für jeden mit dem Link.
azworkspace-pages-preview-lasts = Wie lange er gilt
azworkspace-pages-preview-database = Die Vorschau nutzt die Datenbank der Website. Was Sie darin schreiben oder löschen, ändert die Website sofort.
azworkspace-pages-preview-go = Link erstellen
azworkspace-pages-links-once = Der Link wird einmal gezeigt.
azworkspace-pages-links-anyone = Wer den Link hat, kann die Version öffnen, bis er endet.
azworkspace-pages-links-gone = Der Link wird nicht noch einmal gezeigt. Bei Bedarf einen neuen erstellen.
azworkspace-pages-link-on = Auf { $network }, noch { $minutes } Minuten
azworkspace-pages-done-deploy = Die neue Version liegt auf den Servern.
azworkspace-pages-done-live = { $version } ist für alle live.
azworkspace-pages-done-rollout = { $version } geht an { $percent } Prozent der Besucher.
azworkspace-pages-done-rollback = Die Besucher sind zurück bei { $version }.
azworkspace-pages-done-revoke = Die Vorschau-Links sind beendet.
azworkspace-pages-done-resend = Die Server haben den aktuellen Stand erneut erhalten.
azworkspace-pages-done-remove = { $host } ist nicht mehr auf Ihren Servern.
azworkspace-pages-done-pause = Die Seite ist pausiert. Besucher lesen, dass sie bald wieder da ist. Ein Vorschau-Link zeigt sie weiterhin.
azworkspace-pages-done-go-on = Die Seite wird wieder angezeigt.
azworkspace-pages-silent = Ein Server antwortet seit { $minutes } Minuten nicht.
azworkspace-pages-silent-title = Ein Server antwortet nicht
azworkspace-pages-silent-body = { $name } antwortet seit { $minutes } Minuten nicht.
azworkspace-mesh-requests-title = { $count ->
    [one] Ein Rechner möchte beitreten
   *[other] { $count } Rechner möchten beitreten
}
azworkspace-mesh-requests-note = Vor dem Annehmen den Code vergleichen.
azworkspace-mesh-request-facts = { $os } { $arch }, noch { $minutes } Minuten
azworkspace-mesh-review = Prüfen
azworkspace-mesh-sheet-request = Ein Rechner möchte beitreten
azworkspace-mesh-sheet-remove = Rechner herausnehmen
azworkspace-mesh-compare = Code und Fingerabdruck mit dem Bildschirm des anderen Rechners vergleichen. Nur annehmen, wenn beide gleich sind.
azworkspace-mesh-code = Code
azworkspace-mesh-fingerprint = Fingerabdruck
azworkspace-mesh-accept = Annehmen
azworkspace-mesh-refuse = Ablehnen
azworkspace-mesh-ask = Den Gründer fragen
azworkspace-mesh-asked = Gefragt
azworkspace-mesh-asked-ago = { $minutes ->
    [0] Gerade angefragt
   *[other] Vor { $minutes } Min. angefragt
}
azworkspace-mesh-founder-only = Nur der Gründer des Verbunds darf annehmen. Die Anfrage kann weitergegeben werden.
azworkspace-mesh-machines-title = Rechner
azworkspace-mesh-machines-none = Noch keine Rechner im Verbund.
azworkspace-mesh-look = Jetzt prüfen
azworkspace-mesh-update = Aktualisieren
azworkspace-mesh-remove = Entfernen
azworkspace-mesh-remove-ask = { $name } aus den Runnern nehmen?
azworkspace-mesh-remove-note = Entfernt den Rechner aus dem Netzwerk. Der Rechner bleibt, wie er ist.
azworkspace-mesh-remove-go = Herausnehmen
azworkspace-mesh-sheet-host-key = Host-Schlüssel bestätigen
azworkspace-mesh-host-key-ask = Den Fingerabdruck mit dem auf { $host } vergleichen.
azworkspace-mesh-host-key-go = Bestätigen und aktualisieren
azworkspace-mesh-state-idle = Untätig
azworkspace-mesh-state-running = { $jobs ->
    [one] Führt einen Auftrag aus
   *[other] Führt { $jobs } Aufträge aus
}
azworkspace-mesh-state-silent = { $minutes ->
    [0] Antwortet nicht
    [one] Antwortet seit einer Minute nicht
   *[other] Antwortet seit { $minutes } Minuten nicht
}
azworkspace-mesh-state-unasked = Noch nicht gefragt
azworkspace-mesh-state-unconfirmed = Host-Schlüssel nicht bestätigt
azworkspace-mesh-asked-no-azci = azci läuft dort nicht
azworkspace-mesh-trust = Host-Schlüssel bestätigen
azworkspace-mesh-trust-go = Er ist gleich
azworkspace-mesh-update-current = Aktuell
azworkspace-mesh-update-other = Anderer Build als die Version { $version }
azworkspace-mesh-update-available = Aktualisierung auf { $version } verfügbar
azworkspace-mesh-update-running = Wird aktualisiert
azworkspace-mesh-update-failed = Die letzte Aktualisierung ist fehlgeschlagen
azworkspace-mesh-update-unknown = Version nicht bekannt
azworkspace-mesh-done-accepted = { $name } ist den Runnern beigetreten.
azworkspace-mesh-done-refused = { $name } wurde abgelehnt
azworkspace-mesh-done-asked = Der Gründer wurde zu { $name } gefragt.
azworkspace-mesh-done-updated = { $name } wurde auf das neueste Programm gebracht.
azworkspace-mesh-done-removed = { $name } wurde aus den Runnern genommen.
azworkspace-mesh-done-trusted = Der Host-Schlüssel von { $name } ist bestätigt.
azworkspace-mesh-line-request = Ein Runner möchte beitreten. Die Seite Runner zeigt die Anfrage.
azworkspace-mesh-line-silent = Ein Runner antwortet seit { $minutes } Minuten nicht.
azworkspace-mesh-notify-setting = Benachrichtigen, wenn ein Runner beitreten will
azworkspace-notify-title = Benachrichtigungen

## Anmeldung
azworkspace-login-account = Konto { $id }
azworkspace-login-create = Neues Konto anlegen
azworkspace-login-log-in = Anmelden
azworkspace-login-exists = Auf diesem Computer liegt schon ein Kontoschlüssel. „Anmelden“ verwendet ihn.
azworkspace-login-no-key = Auf diesem Computer gibt es noch kein Konto.
azworkspace-login-other-key = Der Schlüssel auf diesem Computer gehört zu einem anderen Konto.
azworkspace-login-failed = Der Schlüssel ließ sich nicht verwenden ({ $why }).
azworkspace-login-save-failed = Die Kontodatei in { $path } ließ sich nicht schreiben.
azworkspace-login-art-caption = { $month }: ein Gemälde aus den Très Riches Heures
azworkspace-login-reason-as = Sie als { $name } anzumelden
azworkspace-login-reason-with = Sie mit Konto { $id } anzumelden
azworkspace-login-used = zuletzt { $day } verwendet
azworkspace-login-made = { $day } auf diesem Computer erstellt
azworkspace-day-today = heute
azworkspace-day-yesterday = gestern
azworkspace-day-on = am { $day }
azworkspace-login-others = Andere Konten auf diesem Computer
azworkspace-login-name-it = Konto benennen
azworkspace-login-rename = Namen ändern
azworkspace-login-name-field = Name des Kontos
azworkspace-login-name-placeholder = Arbeit
azworkspace-login-name-save = Speichern
azworkspace-login-name-taken = Ein anderes Konto heißt schon { $name }.
azworkspace-login-name-long = Ein Name hat höchstens { $most } Zeichen.
azworkspace-login-details = Details
azworkspace-login-letters = Buchstaben des Schlüssels: { $id }
azworkspace-login-asks-mac = macOS fragt jetzt nach dem Zugriff auf Ihren Kontoschlüssel. Wählen Sie „Immer erlauben“.
azworkspace-login-asks-confirm = macOS fragt jetzt nach Touch ID oder dem Passwort dieses Computers.
azworkspace-login-asks = Ihr Computer fragt jetzt nach Ihrem Passwort, um Ihren Kontoschlüssel zu lesen.
azworkspace-login-not-read = AzWorkspace konnte Ihren Kontoschlüssel nicht lesen.
azworkspace-login-closed = Die Frage nach Ihrem Kontoschlüssel wurde geschlossen oder abgelehnt. Nichts wurde geändert.
azworkspace-login-wrong-password = Das Passwort wurde nicht angenommen, oder der Zugriff wurde abgelehnt. Nichts wurde geändert.
azworkspace-login-locked-out = Es gab zu viele falsche Antworten. Ihr Computer fragt erst nach einer Weile wieder.
azworkspace-login-again = Erneut versuchen
azworkspace-login-key-bad = Der Schlüssel dieses Kontos auf diesem Computer ist beschädigt.
azworkspace-login-key-gone = Der Schlüssel dieses Kontos ist nicht mehr auf diesem Computer.
azworkspace-login-key-gone-no-code = Für dieses Konto gibt es hier keinen Wiederherstellungscode. Seine Dateien bleiben, wie sie sind. Hat ein anderer Computer dieses Konto, melden Sie sich dort an.
azworkspace-forget = Von diesem Computer entfernen
azworkspace-forget-title = Konto von diesem Computer entfernen
azworkspace-forget-what = { $name } wird von diesem Computer entfernt: der Schlüssel und die Dateien des Kontos hier.
azworkspace-forget-code-there = Ihr Wiederherstellungscode bringt das Konto zurück. Bewahren Sie das Papier auf.
azworkspace-forget-code-first = Wiederherstellungscode erstellen
azworkspace-forget-failed = Der Schlüssel ließ sich nicht entfernen. Nichts wurde geändert.
azworkspace-forget-done = Das Konto wurde von diesem Computer entfernt
azworkspace-busy-forget = Konto wird entfernt
azworkspace-busy-login = Anmeldung läuft
azworkspace-login-creating = Ihr Konto wird angelegt
azworkspace-login-not-kept = Der Schlüssel des neuen Kontos ließ sich nicht speichern. Es wurde kein Konto angelegt.
azworkspace-login-late-mac = macOS hat noch nicht geantwortet. Das Fenster liegt vielleicht hinter diesem, oder es ist noch vom letzten Versuch offen.
azworkspace-login-late = Ihr Computer hat noch nicht geantwortet. Die Frage liegt vielleicht hinter diesem Fenster, oder sie ist noch vom letzten Versuch offen.
azworkspace-login-late-inside = Ihr Computer hat noch nicht auf die Frage nach Ihrem Kontoschlüssel geantwortet. Beantworten Sie die Frage, und versuchen Sie es dann erneut.
azworkspace-forget-line = { $name } von diesem Computer entfernen
azworkspace-forget-yes = Konto entfernen
azworkspace-forget-stays = Die Server, die Laufwerke und die anderen Konten bleiben, wie sie sind.
azworkspace-forget-no-code = Es gibt keinen Wiederherstellungscode. Ohne ihn kann niemand dieses Konto zurückholen.
azworkspace-forget-code-unknown = Ob Ihr Wiederherstellungscode noch gilt, ließ sich nicht prüfen. Erstellen Sie zuerst einen neuen, sonst ist dieses Konto vielleicht für immer verloren.
azworkspace-forget-checking = Es wird geprüft, ob das Konto Ihnen gehört
azworkspace-forget-code-go = Weiter
azworkspace-forget-needs-login = Ein Konto wird nur nach seiner Anmeldung entfernt. Ein weiteres Konto können Sie jederzeit anlegen.
azworkspace-forget-files = { $path } ließ sich nicht entfernen. AzWorkspace versucht es beim nächsten Start erneut.
azworkspace-forget-key-left = Das Konto wurde entfernt. Sein Schlüssel liegt vielleicht noch auf diesem Computer. AzWorkspace entfernt ihn bei der nächsten Anmeldung.
azworkspace-forget-key-unknown = Ihr Computer hat nicht gemeldet, ob der Schlüssel entfernt wurde. Die Dateien des Kontos sind noch da.
azworkspace-login-signed-out = Abgemeldet
azworkspace-login-session-expired = Ihre Sitzung ist abgelaufen. Melden Sie sich erneut an.
azworkspace-login-sign-out-failed = Abmelden fehlgeschlagen: Die Datei in { $path } ließ sich nicht löschen.
azworkspace-account-title = Konto
azworkspace-account-sign-out = Abmelden
azworkspace-who-unknown = Dieser Arbeitsbereich kennt Ihr Konto nicht. Der Code des Kontos ist { $code }.
azworkspace-who-copy = Code kopieren
azworkspace-own-ask = Ist { $name } Ihr Arbeitsbereich?
azworkspace-own-what = { $servers ->
    [one] 1 Server
   *[other] { $servers } Server
}, { $domains ->
    [one] 1 Domain
   *[other] { $domains } Domains
}, { $people ->
    [one] 1 Person
   *[other] { $people } Personen
}
azworkspace-own-yes = Ja, er gehört mir
azworkspace-own-yes-as = Ja, ich bin { $address }
azworkspace-own-taken = Dieser Arbeitsbereich gehört schon jemandem.
azworkspace-recovery-title = Wiederherstellungscode
azworkspace-recovery-needed = Noch kein Wiederherstellungscode
azworkspace-recovery-there = Aufgeschrieben
azworkspace-recovery-make = Code erstellen
azworkspace-recovery-new = Neuen Code erstellen
azworkspace-recovery-rest = { $count } Schlüssel dieses Computers fehlen noch in der Wiederherstellungskopie
azworkspace-recovery-copy-rest = Kopieren
azworkspace-recovery-what = Mit diesem Code und einer Kopie des Ordners kommen dieser Arbeitsbereich und seine Schlüssel auf einem anderen Computer zurück. Schreiben Sie den Code jetzt auf: Er wird nicht noch einmal gezeigt.
azworkspace-recovery-dead = Der Wiederherstellungscode gilt nicht mehr
azworkspace-recovery-files = Diese Zugänge sind Dateien, der Code bringt sie nicht zurück: { $files }
azworkspace-recovery-left = Der Code gilt ab jetzt. Diese Schlüssel sind nicht auf diesem Computer, nur der ältere Code öffnet sie: { $keys }. Die ältere Datei ist { $file }.
azworkspace-recovery-not-back = Diese Schlüssel kamen nicht zurück: { $keys }. Sie sind beschädigt, oder dieser Computer hat andere unter denselben Namen.
azworkspace-recovery-stores = Die Liste der Speicher für Geheimnisse lässt sich nicht lesen, ihre Schlüssel würden fehlen. Es wurde kein Code erstellt.
azworkspace-recovery-code = Wiederherstellungscode
azworkspace-recovery-code-placeholder = XXXX-XXXX-XXXX-...
azworkspace-recovery-save = Ich habe ihn aufgeschrieben
azworkspace-recovery-typed-other = Das ist nicht der Code oben. Tippen Sie ihn von Ihrem Papier ab.
azworkspace-recovery-made = Der Wiederherstellungscode gilt ab jetzt. Ein älterer gilt nicht mehr.
azworkspace-recovery-enter = Wiederherstellungscode verwenden
azworkspace-recovery-go = Alles zurückholen
azworkspace-recovery-no-code = Das ist kein Wiederherstellungscode. Er hat 52 Buchstaben und Ziffern.
azworkspace-recovery-other-code = Dieser Code gehört zu einem anderen Arbeitsbereich, oder er ist älter.
azworkspace-recovery-none-here = In diesem Ordner liegt keine Wiederherstellungsdatei.
azworkspace-recovery-not-read = { $path } ließ sich nicht lesen. Die Datei blieb, wie sie ist.
azworkspace-recovery-failed = Der Wiederherstellungscode ließ sich nicht verwenden ({ $why }).
azworkspace-busy-recovery = Die Schlüssel für den Wiederherstellungscode werden gesichert
azworkspace-not-allowed = Das kann nur die Administration des Arbeitsbereichs.

## SSH-Schlüssel (ws_sshkeys.rs, ws_sshkeys_ui.rs, ws_sshagent.rs, ws_sshagent_ui.rs)

# SSH keys: the hybrid key, the steps of the hosting companies, the audit of this computer
azworkspace-ssh-key-type-unknown = Die Suite { $suite } ist in dieser Version kein SSH-Schlüsseltyp.
azworkspace-ssh-key-test-failed = Anmeldetest auf { $host } ohne die erwartete Antwort (Code { $code }).
azworkspace-ssh-key-add-failed = Neuer Schlüssel auf { $host } nicht eingetragen (Code { $code }).
azworkspace-ssh-hybrid-not-taken = { $host } hat den Post-Quanten-Schlüssel nicht angenommen ({ $reason }). Der Server behält seinen Ed25519-Schlüssel.
azworkspace-ssh-key-remove-failed = Alter Schlüssel auf { $host } nicht entfernt (Code { $code }).
azworkspace-check-auth-hybrid = Anmeldeschlüssel: { $type } (Post-Quanten)
azworkspace-check-auth-unknown = Anmeldeschlüssel: { $type }, OpenSSH-Version unbekannt
azworkspace-check-auth-can-upgrade = Anmeldeschlüssel: { $type }; OpenSSH { $version } nimmt Post-Quanten-Schlüssel
azworkspace-check-auth-classical = Anmeldeschlüssel: { $type }; Post-Quanten braucht OpenSSH 10.6 (Server: { $version })
azworkspace-ssh-upgraded = { $server } nutzt einen Post-Quanten-Schlüssel
azworkspace-ssh-classical-removed = Alter Schlüssel entfernt
azworkspace-ssh-classical-kept = Alter Schlüssel noch aktiv
azworkspace-ssh-classical-remove = Alten Schlüssel entfernen
azworkspace-ssh-classical-title = Alten Schlüssel entfernen
azworkspace-ssh-classical-ask = Möchten Sie den alten Schlüssel von { $server } entfernen?
azworkspace-ssh-classical-remove-yes = Entfernen
azworkspace-busy-audit = Schlüssel dieses Computers werden gelesen
azworkspace-hostkey-where = Steht beim Start in der Web-Konsole des Servers, in den Zeilen mit SHA256
azworkspace-paste-title = Wo einfügen
azworkspace-paste-other-name = Andere Firma
azworkspace-paste-other = Fügen Sie den Schlüssel unter „SSH-Schlüssel" in den Einstellungen Ihres Anbieters ein
azworkspace-paste-open = { $company } öffnen
azworkspace-paste-checked = Geprüft am { $day }
azworkspace-paste-hetzner-1 = Öffnen Sie in der Hetzner Console Ihr Projekt und drücken Sie "Create Server".
azworkspace-paste-hetzner-2 = Drücken Sie unter "SSH keys" auf "Add SSH key", fügen Sie den Schlüssel ein und geben Sie ihm einen Namen.
azworkspace-paste-hetzner-note = Hetzner trägt Schlüssel nur bei neuen Servern ein; bei einem laufenden Server mit dem Passwort eintragen
azworkspace-paste-digitalocean-1 = Öffnen Sie "Settings" und dort den Reiter "Security".
azworkspace-paste-digitalocean-2 = Drücken Sie unter "SSH Keys" auf "Add SSH Key".
azworkspace-paste-digitalocean-3 = Fügen Sie den Schlüssel in "Public Key" ein, geben Sie unter "Key Name" einen Namen ein und drücken Sie "Add SSH Key".
azworkspace-paste-vultr-1 = Öffnen Sie "Orchestration", dann "SSH Keys", und drücken Sie "Add SSH Key".
azworkspace-paste-vultr-2 = Geben Sie dem Schlüssel einen Namen, fügen Sie ihn ein und drücken Sie "Add SSH Key". Wählen Sie ihn beim Anlegen des Servers aus.
azworkspace-paste-vultr-note = Nur danach erstellte Server erhalten den Schlüssel
azworkspace-paste-linode-1 = Drücken Sie oben rechts auf Ihren Benutzernamen und wählen Sie "SSH Keys".
azworkspace-paste-linode-2 = Drücken Sie "Add an SSH Key", geben Sie einen Namen ein, fügen Sie den Schlüssel ein und drücken Sie "Add Key".
azworkspace-paste-ovh-1 = Öffnen Sie in Ihrem Public-Cloud-Projekt "Project Management", dann den Reiter "SSH keys", und drücken Sie "Create an SSH key".
azworkspace-paste-ovh-2 = Geben Sie unter "Name" einen Namen ein, fügen Sie den Schlüssel unter "Key" ein und drücken Sie "Add".
azworkspace-paste-ovh-note = VPS und dedizierte Server: „Meine Dienste", „SSH-Schlüssel"
azworkspace-paste-worldstream-1 = Öffnen Sie im Portal "Compute", "Flexible VPS", "Settings" und fügen Sie den Schlüssel dort hinzu.
azworkspace-paste-worldstream-2 = Oder fügen Sie ihn im Formular "Create VPS" im Abschnitt "User Account" ein.
azworkspace-audit-title = Schlüssel auf diesem Computer
azworkspace-audit-run = Schlüssel prüfen
azworkspace-audit-none = Keine SSH-Schlüssel gefunden.
azworkspace-audit-findings = Zu tun
azworkspace-audit-truncated = Nicht alle Dateien aufgeführt
azworkspace-audit-agent = Nur im Agenten
azworkspace-audit-passphrase = mit Passphrase
azworkspace-audit-no-passphrase = ohne Passphrase
azworkspace-audit-no-hosts = Von keinem Host genutzt
azworkspace-audit-hosts = Verwendet für: { $hosts }
azworkspace-audit-dir-mode = Der Ordner der Schlüssel ist für andere Benutzer lesbar (Modus { $mode }).
azworkspace-audit-file-mode = { $key } ist für andere Benutzer lesbar (Modus { $mode }).
azworkspace-audit-identity-missing = Die ssh-Konfiguration nennt { $file } für { $host }, aber die Datei fehlt.
azworkspace-audit-option = Die ssh-Konfiguration setzt { $option } { $value } für { $host }.
azworkspace-audit-dsa = { $key } ist ein DSA-Schlüssel. DSA ist gebrochen, OpenSSH lehnt ihn ab.
azworkspace-audit-rsa-weak = { $key } ist ein RSA-Schlüssel mit { $bits } Bit: zu kurz, um sicher zu sein.
azworkspace-audit-rsa-short = { $key } ist ein RSA-Schlüssel mit { $bits } Bit: kürzer als die empfohlenen 3072 Bit.
azworkspace-audit-ecdsa = { $key } ist ein ECDSA-Schlüssel ({ $type }).
azworkspace-audit-hybrid = { $key } ist ein Post-Quanten-Schlüssel ({ $type }).
azworkspace-audit-pq-possible = { $key } ist ein { $type }-Schlüssel. Server mit OpenSSH 10.6 oder neuer nehmen Post-Quanten-Schlüssel an.
azworkspace-audit-agent-only = { $key } liegt im Agenten und in keiner Datei dieses Ordners.
azworkspace-audit-unencrypted = { $key } liegt ohne Passphrase auf der Festplatte: Jedes Programm dieses Benutzers kann ihn kopieren.
azworkspace-audit-unused = { $key } wird von keinem Host der ssh-Konfiguration genannt.
azworkspace-audit-old = { $key } ist { $years } Jahre alt.
azworkspace-audit-duplicate = Derselbe Schlüssel liegt in { $files }.
azworkspace-audit-fix-keyring = Abhilfe: im Schlüsselbund dieses Computers aufbewahren.
azworkspace-audit-fix-replace = Abhilfe: neuen Schlüssel erstellen und diesen auf seinen Servern ersetzen.
azworkspace-audit-fix-mode = Abhilfe: nur für den Eigentümer lesbar machen.
azworkspace-audit-fix-config = Abhilfe: die Zeile entfernen oder auf einen Schlüssel zeigen lassen.
azworkspace-audit-fix-keep-one = Abhilfe: eine Kopie behalten.
azworkspace-audit-fix-limit = Abhilfe: die Option nur für die Hosts setzen, die sie brauchen.
azworkspace-audit-fix-note = Jetzt nichts zu tun.

# SSH keys, part 2: the key agent, the move of a key file into the keyring, replacing a key, the password of a server
azworkspace-agent-key-not-kept = Der Schlüssel { $key } ist nicht im Schlüsselbund.
azworkspace-agent-key-unreadable = Der Schlüssel { $key } im Schlüsselbund ist nicht lesbar.
azworkspace-agent-socket-failed = Der Schlüssel-Agent kann { $path } nicht öffnen: { $reason }
azworkspace-agent-no-keys = Kein Schlüssel im Schlüsselbund für den Agenten.
azworkspace-agent-not-here = Der Schlüssel-Agent läuft unter macOS und Linux.
azworkspace-agent-title = Schlüssel-Agent
azworkspace-agent-on = { $keys ->
    [one] An, ein Schlüssel
   *[other] An, { $keys } Schlüssel
}
azworkspace-agent-off = Aus
azworkspace-agent-start = Agent starten
azworkspace-agent-stop = Sperren
azworkspace-agent-read-log = Signaturen anzeigen
azworkspace-agent-login = Bei Anmeldung starten
azworkspace-agent-login-failed = Anmeldeobjekt nicht geschrieben: { $reason }
azworkspace-agent-keys = Schlüssel
azworkspace-agent-hosts = { $count ->
    [one] Ein Server
   *[other] { $count } Server
}
azworkspace-agent-confirm-always = Immer fragen
azworkspace-agent-confirm-minutes = Alle 10 Min. fragen
azworkspace-agent-confirm-never = Nie fragen
azworkspace-agent-automation = Programme dürfen ihn nutzen
azworkspace-agent-any = Jede Nutzung ohne Frage
azworkspace-agent-log = Signaturen
azworkspace-agent-log-line = { $ago }: { $program } für { $dest } { $name }
azworkspace-agent-program-unknown = ein unbekanntes Programm
azworkspace-agent-ask-title = Signaturanfrage
azworkspace-agent-ask-none = Keine Anfragen
azworkspace-agent-ask-who = { $program } (PID { $pid })
azworkspace-agent-ask-chain = Von: { $chain }
azworkspace-agent-ask-host = Anmeldung an { $host } als { $user }
azworkspace-agent-ask-forwarded = Anmeldung an { $host } über einen anderen Server
azworkspace-agent-ask-file = Dateisignatur ({ $namespace })
azworkspace-agent-ask-unknown = Unbekannter Zweck: nur erlauben, wenn Sie es gestartet haben
azworkspace-agent-ask-key = Schlüssel: { $key } ({ $fingerprint })
azworkspace-agent-ask-more = { $count } weitere warten
azworkspace-agent-allow-once = Einmal erlauben
azworkspace-agent-allow-minutes = 10 Minuten erlauben
azworkspace-agent-deny = Ablehnen
azworkspace-busy-agent = Agent startet
azworkspace-busy-move = Schlüssel wird verschoben
azworkspace-busy-move-test = Anmeldung wird getestet
azworkspace-busy-rotate = Schlüssel wird ersetzt
azworkspace-busy-first-login = Anmeldung läuft
azworkspace-busy-sign-in = Anmeldung wird geändert
azworkspace-moved-title = Verschobene Schlüssel
azworkspace-moved-done = im Schlüsselbund
azworkspace-moved-open = Verschieben offen
azworkspace-moved-continue = Fortsetzen
azworkspace-moved-write-back = In Datei zurückschreiben
azworkspace-keymove-button = In Schlüsselbund
azworkspace-keymove-title = In den Schlüsselbund
azworkspace-keymove-file = Schlüsseldatei: { $path }
azworkspace-keymove-read = In Schlüsselbund kopieren
azworkspace-keymove-needs-passphrase = Passphrase nötig
azworkspace-keymove-passphrase = Passphrase
azworkspace-keymove-passphrase-placeholder = Passphrase
azworkspace-keymove-passphrase-wrong = Die Passphrase öffnet diesen Schlüssel nicht.
azworkspace-keymove-not-moved = { $type }-Schlüssel werden ersetzt, nicht verschoben
azworkspace-keymove-read-failed = { $path } nicht lesbar: { $reason }
azworkspace-keymove-store-mismatch = Der Schlüsselbund gab den Schlüssel von { $path } nicht unverändert zurück. Die Datei bleibt.
azworkspace-keymove-too-many = Der Schlüsselbund hält bereits so viele verschobene Schlüssel wie möglich.
azworkspace-keymove-backup-title = Sicherung
azworkspace-keymove-backup-file = Datei
azworkspace-keymove-backup-paper = Papiercode
azworkspace-keymove-backup-own = Sicherung vorhanden
azworkspace-keymove-backup-path = Speichern unter
azworkspace-keymove-backup-path-placeholder = /Volumes/USB/id_ed25519.azlin-backup
azworkspace-keymove-backup-pass = Passphrase der Sicherung
azworkspace-keymove-backup-again = Passphrase wiederholen
azworkspace-keymove-backup-pass-placeholder = Mindestens 12 Zeichen
azworkspace-keymove-backup-save = Sicherung speichern
azworkspace-keymove-backup-differ = Passphrasen verschieden
azworkspace-keymove-backup-no-path = Speicherort wählen
azworkspace-keymove-backup-passphrase-short = Die Passphrase braucht mindestens { $min } Zeichen.
azworkspace-keymove-backup-failed = Sicherung nicht versiegelt.
azworkspace-keymove-backup-write-failed = { $path } nicht geschrieben: { $reason }
azworkspace-keymove-backup-unreadable = Keine Sicherungsdatei eines Schlüssels.
azworkspace-keymove-backup-wrong-passphrase = Die Passphrase öffnet diese Sicherung nicht.
azworkspace-keymove-paper-note = Diesen Code aufschreiben
azworkspace-keymove-paper-done = Aufgeschrieben
azworkspace-keymove-paper-unreadable = Dieser Code ist nicht lesbar. Prüfen Sie jede Vierergruppe.
azworkspace-keymove-own-done = Weiter
azworkspace-keymove-test-title = Testanmeldung
azworkspace-keymove-test = Anmeldung testen
azworkspace-keymove-agent-first = Zuerst Agent starten
azworkspace-keymove-test-passed = { $host }: ok
azworkspace-keymove-test-failed = { $host }: keine Anmeldung ({ $reason }).
azworkspace-keymove-no-hosts = Kein Server nutzt diesen Schlüssel
azworkspace-keymove-no-host = Test überspringen
azworkspace-keymove-config-title = ssh-Konfiguration
azworkspace-keymove-config = Zeile einfügen
azworkspace-keymove-config-failed = ssh-Konfiguration nicht geändert: { $reason }
azworkspace-keymove-delete-ask = Möchten Sie { $path } löschen?
azworkspace-keymove-delete = Datei löschen
azworkspace-keymove-delete-failed = { $path } nicht gelöscht: { $reason }
azworkspace-keymove-done = { $path } im Schlüsselbund
azworkspace-keymove-write-back-failed = { $path } nicht geschrieben: { $reason }
azworkspace-keymove-written-back = Schlüssel in { $path } geschrieben
azworkspace-rotate-button = Schlüssel ersetzen
azworkspace-rotate-title = Schlüssel ersetzen
azworkspace-rotate-ask = Möchten Sie { $path } auf { $hosts } ersetzen?
azworkspace-rotate-yes = Ersetzen
azworkspace-rotate-done = { $path } ersetzt ({ $type })
azworkspace-rotate-kept = { $path } unverändert: { $hosts } abgelehnt
azworkspace-rotate-no-hosts = Die ssh-Konfiguration nennt keinen Server für diesen Schlüssel.
azworkspace-rotate-too-many = Ein Schlüssel für mehr als { $max } Server wird in Teilen ersetzt.
azworkspace-rotate-write-failed = { $path } nicht geschrieben: { $reason }
azworkspace-first-login-button = Mit Passwort eintragen
azworkspace-first-login-title = Mit Passwort anmelden
azworkspace-first-login-ask = Möchten Sie den Schlüssel mit dem Passwort auf { $server } eintragen?
azworkspace-first-login-password = Server-Passwort
azworkspace-first-login-password-placeholder = Passwort
azworkspace-first-login-yes = Schlüssel eintragen
azworkspace-first-login-done = Schlüssel auf { $server } eingetragen
azworkspace-password-off-button = Passwörter ausschalten
azworkspace-password-off-title = Passwörter
azworkspace-password-off-ask = Möchten Sie Passwörter auf { $server } ausschalten?
azworkspace-password-off-yes = Ausschalten
azworkspace-password-on-button = Einschalten
azworkspace-password-off-done = { $server }: nur Schlüssel
azworkspace-password-on-done = { $server }: Passwörter an
azworkspace-password-off-not-root = Auf { $host } kann nur root die Anmeldung ändern.
azworkspace-password-off-no-dropin = sshd auf { $host } liest keinen Ordner sshd_config.d. Nichts geändert.
azworkspace-password-off-invalid = sshd auf { $host } hat die Änderung abgelehnt. Nichts geändert.
azworkspace-password-off-still-on = Eine andere Zeile der sshd-Konfiguration auf { $host } lässt Passwörter zu. Nichts geändert.
azworkspace-password-off-reload-failed = sshd auf { $host } nicht neu geladen. Nichts geändert.
azworkspace-password-off-failed = Anmeldung von { $host } nicht geändert (Code { $code }).
azworkspace-keymove-linux-note = Linux: andere Programme Ihres Benutzers können den Schlüsselbund lesen
azworkspace-agent-wait = Wartezeit
azworkspace-agent-wait-30 = 30 Sekunden
azworkspace-agent-wait-60 = 1 Minute
azworkspace-agent-wait-300 = 5 Minuten
azworkspace-agent-at-login = Bei Anmeldung
azworkspace-agent-at-login-automation = Nur Programme
azworkspace-agent-at-login-window = Bei Anfrage öffnen
azworkspace-agent-at-login-off = Aus
azworkspace-key-show-whole = Ganzen Schlüssel zeigen
azworkspace-key-show-less = Weniger zeigen
azworkspace-notify-note = Eine Benachrichtigung nennt nur den Rechner. Jede Anfrage steht auch auf der Seite Runner.

## Verbinden einer Seite (connect.rs, connect_fake.rs, ws_connect.rs, ws_connect_ui.rs, ws_connect_real.rs)

azworkspace-connect-step-token = Token
azworkspace-connect-step-records = Einträge
azworkspace-connect-step-resolves = Auflösung
azworkspace-connect-step-registered = Registriert
azworkspace-connect-step-certificate = Zertifikat
azworkspace-connect-fix-new-token = Fügen Sie ein neues Token ein.
azworkspace-connect-fix-token-permission = Geben Sie dem Token Zone Read und DNS Edit für diese Zone.
azworkspace-connect-fix-add-zone = Fügen Sie die Domain dem Konto hinzu, oder nehmen Sie ein Token für ihre Zone.
azworkspace-connect-fix-name-servers = Tragen Sie beim Registrar die Nameserver von Cloudflare ein.
azworkspace-connect-fix-replace = Ersetzen Sie die Einträge, die im Weg sind.
azworkspace-connect-fix-wait-dns = Warten Sie einige Minuten und versuchen Sie es dann erneut.
azworkspace-connect-fix-dns-proof = Öffnen Sie Port 80 der Server, oder verbinden Sie mit einem Cloudflare-Token.
azworkspace-connect-fix-try-again = Versuchen Sie es erneut
azworkspace-connect-fix-import-key = Fügen Sie den Eigentümerschlüssel ein.
azworkspace-connect-no-owner-key = Kein Eigentümerschlüssel auf diesem Computer.
azworkspace-connect-no-keychain = Kein Schlüsselspeicher auf diesem Computer.
azworkspace-connect-owner-key-invalid = Das ist kein Eigentümerschlüssel.
azworkspace-connect-owner-key-other = Ein anderer Eigentümerschlüssel ist bereits gespeichert.
azworkspace-connect-import-failed = Schlüssel nicht importiert: { $why }
azworkspace-connect-host-invalid = { $host } ist kein Hostname.
azworkspace-connect-addresses-count = Ein Host zeigt auf 1 bis { $most } Server.
azworkspace-connect-no-zone = Das Token sieht keine Zone für { $host }.
azworkspace-connect-zone-pending = { $zone } ist ausstehend. Nameserver: { $servers }
azworkspace-connect-records-in-the-way = Im Weg bei { $host }: { $records }
azworkspace-connect-orange-cloud = { $host } antwortet über den Proxy von Cloudflare: { $found }
azworkspace-connect-not-resolving = { $host } antwortet nach { $minutes } Minuten nicht. Es fehlt: { $missing }
azworkspace-connect-no-name-servers = Keine Nameserver für { $host }.
azworkspace-connect-port-80-closed = Port 80 der Server ist geschlossen.
azworkspace-connect-register-failed = { $host } nicht registriert: { $why }
azworkspace-connect-cert-failed = Kein Zertifikat für { $host }: { $why }
azworkspace-connect-cert-names = Für { $host } wurde nichts bestellt: { $why }
azworkspace-connect-cert-later = Noch kein Zertifikat für { $host }: { $why }
azworkspace-pageconnect-button = Verbinden
azworkspace-pageconnect-title-domain = Verbinden: Host
azworkspace-pageconnect-title-credentials = Verbinden: Zugang
azworkspace-pageconnect-title-target = Verbinden: Server
azworkspace-pageconnect-title-progress = Verbinden
azworkspace-pageconnect-host = Hostname
azworkspace-pageconnect-host-placeholder = shop.example.com
azworkspace-pageconnect-find = Anbieter finden
azworkspace-pageconnect-provider = DNS bei { $provider }
azworkspace-pageconnect-provider-unknown = DNS-Anbieter unbekannt
azworkspace-pageconnect-find-first = Finden Sie zuerst den Anbieter.
azworkspace-pageconnect-next = Weiter
azworkspace-pageconnect-back = Zurück
azworkspace-pageconnect-way-cloudflare = Cloudflare-Token
azworkspace-pageconnect-way-provider = Schlüssel von { $provider }
azworkspace-pageconnect-way-manual = Von Hand
azworkspace-pageconnect-token = Zonen-Token
azworkspace-pageconnect-token-placeholder = Token einfügen
azworkspace-pageconnect-token-rights = Rechte: Zone Read und DNS Edit, nur für diese Zone
azworkspace-pageconnect-token-make = Token erstellen
azworkspace-pageconnect-provider-key = Nutzt den gespeicherten Schlüssel von { $provider }.
azworkspace-pageconnect-provider-key-field = Schlüssel
azworkspace-pageconnect-provider-key-placeholder = Schlüssel einfügen
azworkspace-pageconnect-save-key = Speichern
azworkspace-pageconnect-provider-key-empty = Fügen Sie zuerst den Schlüssel ein.
azworkspace-pageconnect-owner-key = Eigentümerschlüssel
azworkspace-pageconnect-owner-key-placeholder = Schlüssel einfügen
azworkspace-pageconnect-import-key = Schlüssel importieren
azworkspace-pageconnect-owner-key-empty = Fügen Sie zuerst den Schlüssel ein.
azworkspace-pageconnect-network = { $name } ({ $count ->
    [one] 1 Server
   *[other] { $count } Server
})
azworkspace-pageconnect-no-target = Noch keine Pages-Server.
azworkspace-pageconnect-source = Quelle
azworkspace-pageconnect-source-placeholder = Ordner, .sdt-Datei oder Link
azworkspace-pageconnect-source-missing = Nennen Sie den Ordner, die Datei oder den Link der Seite.
azworkspace-pageconnect-start = Verbinden
azworkspace-pageconnect-row-waiting = Wartet
azworkspace-pageconnect-row-running = Läuft
azworkspace-pageconnect-row-dns = Wartet auf DNS
azworkspace-pageconnect-row-done = Fertig
azworkspace-pageconnect-row-served = Wird bereits ausgeliefert
azworkspace-pageconnect-row-skipped = Übersprungen
azworkspace-pageconnect-replace = Ersetzen
azworkspace-pageconnect-new-token = Neues Token
azworkspace-pageconnect-again = Erneut versuchen
azworkspace-pageconnect-records = Einträge zum Anlegen
azworkspace-pageconnect-copy = Kopieren
azworkspace-pageconnect-token-missing = Kein Token für { $zone }.
azworkspace-pageconnect-no-provider-key = Kein gespeicherter Schlüssel von { $provider }.
azworkspace-pageconnect-connected = { $host } ist verbunden
azworkspace-busy-pageconnect-find = Anbieter wird gesucht
azworkspace-busy-pageconnect-step = Wird verbunden
## The Overview's guide and its cards

azworkspace-guide-title = Einrichten
azworkspace-guide-key = Richten Sie Ihren ersten Schlüssel ein
azworkspace-guide-server = Richten Sie Ihren ersten Server ein
azworkspace-guide-domain = Richten Sie Ihre erste Domain ein
azworkspace-guide-mailbox = Richten Sie Ihr erstes Postfach ein
azworkspace-guide-team = Richten Sie Ihr erstes Team ein
azworkspace-guide-page = Richten Sie Ihre erste Seite ein
azworkspace-guide-start = Starten
azworkspace-tile-open = Öffnen
azworkspace-tile-people = { $count ->
    [0] Noch kein Team
    [one] Ein Team
   *[other] { $count } Teams
}
azworkspace-tile-pages = { $count ->
    [0] Noch keine Seite
    [one] Eine Seite
   *[other] { $count } Seiten
}

## Die Begriffe des Hostings: Runner, Seiten, Datenbanken

azworkspace-guide-runner = Richten Sie Ihren ersten Runner ein
azworkspace-guide-database = Richten Sie Ihre erste Datenbank ein
azworkspace-section-databases = Datenbanken
azworkspace-view-databases = Datenbanken
azworkspace-databases-add = Datenbank hinzufügen
azworkspace-databases-remove = Datenbank entfernen
azworkspace-databases-remove-ask = { $name } entfernen? Die Datenbank bleibt bei ihrem Anbieter.
azworkspace-databases-name = Name
azworkspace-databases-name-ph = Blog
azworkspace-databases-address = Adresse
azworkspace-databases-address-ph = mysql://user@db.example.com:3306/blog
azworkspace-databases-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen die Datenbanken ändern.
azworkspace-databases-name-empty = Einen Namen für die Datenbank eingeben.
azworkspace-databases-name-long = Ein Name hat höchstens { $max } Zeichen.
azworkspace-databases-exists = Eine Datenbank namens { $name } gibt es schon.
azworkspace-databases-address-empty = Die Adresse der Datenbank eingeben.
azworkspace-databases-address-invalid = Eine Adresse wie mysql://user@db.example.com:3306/blog eingeben.
azworkspace-databases-address-secret = Die Adresse ohne Passwort und ohne Token eingeben.
azworkspace-databases-limit = Es kann höchstens { $max } Datenbanken geben.

# Domain Connect für Seiten
azworkspace-pageconnect-way-dc = Ein-Klick (Domain Connect)
azworkspace-pageconnect-dc-note = Ihr Browser öffnet die Seite des Anbieters, auf der Sie die Einträge bestätigen. Es wird weder ein Token noch ein Schlüssel gespeichert. Für das Zertifikat muss Port 80 erreichbar sein.
azworkspace-pageconnect-dc-addresses = Domain Connect unterstützt 1 oder 2 IPv4-Serveradressen. Wählen Sie ein anderes Ziel oder eine andere Methode.
azworkspace-pageconnect-dc-unavailable = Domain Connect ist für diesen Host nicht verfügbar.
azworkspace-pageconnect-row-dc-waiting = Wartet auf Bestätigung in Ihrem Browser
azworkspace-pageconnect-dc-open = Im Browser öffnen
azworkspace-pageconnect-dc-copy = Link kopieren

# Fixierte Seiten im Arbeitsspeicher und Lastspitzen-Reserve
azworkspace-pages-pin-needs-proxy = Nur eine Proxy-Seite kann im Arbeitsspeicher fixiert werden.
azworkspace-networks-memory-range = Der Arbeitsspeicher muss zwischen { $min } und { $max } MiB liegen, und die Lastspitzen-Reserve muss eine ganze Zahl in MiB sein.
azworkspace-networks-headroom-too-large = Die Lastspitzen-Reserve ({ $headroom } MiB) muss kleiner als der gesamte Arbeitsspeicher ({ $memory } MiB) sein.
azworkspace-pages-backend-pin-budget = Das Fixieren überschreitet das Speicherbudget nach Abzug der Lastspitzen-Reserve. Erhöhen Sie memory-mb, verringern Sie surge-headroom-mb oder lösen Sie eine andere Seite.
azworkspace-pages-backend-memory-full = Der Speicherpool des Proxys ist voll. Erhöhen Sie memory-mb oder entfernen Sie eine Seite.
azworkspace-busy-pages-pin = Speicherfixierung wird auf den Proxys aktualisiert
azworkspace-busy-pages-memory = Speichereinstellungen werden auf den Proxys gespeichert
azworkspace-pages-done-pin = Die Seite wurde auf den Proxys im Arbeitsspeicher fixiert.
azworkspace-pages-done-unpin = Die Speicherfixierung der Seite wurde auf den Proxys aufgehoben.
azworkspace-pages-done-memory = Die Speichereinstellungen wurden für das Netzwerk gespeichert.
azworkspace-pages-chip-pinned = Fixiert
azworkspace-pages-report-pinned = im Speicher fixiert
azworkspace-pages-report-memory = Index { $index }, Inhalte { $bodies }, Cache { $cache }
azworkspace-pages-pin-in-memory = Im Arbeitsspeicher halten
azworkspace-pages-sheet-memory = Speichereinstellungen
azworkspace-pages-memory-mb = Speicherpool (MiB)
azworkspace-pages-memory-mb-ph = 2048
azworkspace-pages-surge-headroom-mb = Lastspitzen-Reserve (MiB)
azworkspace-pages-surge-headroom-mb-ph = 256
azworkspace-pages-memory-summary = Netzwerk { $network }: { $memory } MiB Pool, { $headroom } MiB Lastspitzen-Reserve
azworkspace-pages-memory-edit = Speicher
azworkspace-save = Speichern

# AzCI-Verbund-Aktionen für Rechner
azworkspace-mesh-update-pull-only = { $name } ist ein Verbund-Mitglied: Aktualisierungen werden nur abgeholt. Führen Sie dort `azci update --apply` aus.
azworkspace-mesh-remove-founder = { $name } hält den Eigentümerschlüssel und bleibt im Verbund. Führen Sie dort `azci leave` aus, um das Netzwerk zu beenden.
azworkspace-mesh-remove-owner-only = Nur der Rechner mit dem Eigentümerschlüssel kann { $name } aus dem Verbund entfernen.

# Datenbank-SQL-Relay
azworkspace-busy-databases = Datenbank-Relay wird aktualisiert
azworkspace-databases-access = Zugriff
azworkspace-databases-access-ro = Nur Lesen
azworkspace-databases-access-rw = Lesen und Schreiben
azworkspace-databases-alias-invalid = Geben Sie einen Alias aus Buchstaben, Ziffern, _ oder - ein (höchstens 40 Zeichen, nicht mit - beginnend).
azworkspace-databases-audit = Prüfprotokoll
azworkspace-databases-unbind = Trennen
azworkspace-databases-unbind-ask = { $host } nutzt { $name } dann nicht mehr. Die Server vergessen Adresse und Passwort, und die App nutzt wieder ihre eigene SQLite-Datei. Die Datenbank bleibt bei ihrem Anbieter.
azworkspace-databases-done-unbind = { $host } nutzt die Datenbank nicht mehr.
azworkspace-databases-unbind-partial = { $missed } hat nicht geantwortet und nutzt die Datenbank für { $host } möglicherweise noch. Klicken Sie noch einmal auf „Trennen“, oder entfernen Sie den Server, wenn es ihn nicht mehr gibt.
azworkspace-databases-audit-filter = Filter
azworkspace-databases-audit-filter-ph = Anweisung, Aktion oder Grund
azworkspace-databases-audit-all = Alle
azworkspace-databases-audit-ran = Ausgeführt
azworkspace-databases-audit-stopped = Gestoppt
azworkspace-databases-audit-any-time = Gesamte Zeit
azworkspace-databases-audit-hour = Letzte Stunde
azworkspace-databases-audit-day = Letzte 24 Stunden
azworkspace-databases-audit-week = Letzte 7 Tage
azworkspace-databases-audit-shown = { $shown } der neuesten { $all } Einträge
azworkspace-databases-audit-empty = Es liegen noch keine Einträge im Prüfprotokoll vor.
azworkspace-databases-audit-entry = Nr. { $seq } · { $time } · { $action } · { $outcome } ({ $hash })
azworkspace-databases-audit-export-csv = Als CSV exportieren
azworkspace-databases-audit-export-json = Als JSON exportieren
azworkspace-databases-audit-exported = Das Prüfprotokoll wurde als { $format } exportiert und in die Zwischenablage kopiert.
azworkspace-databases-audit-intact = Kette intakt bis { $seq }.
azworkspace-databases-audit-loading = Prüfprotokoll wird geladen…
azworkspace-databases-audit-unread = Das Protokoll wurde noch nicht gelesen.
azworkspace-databases-audit-tampered = Prüfprotokollkette unterbrochen bei Sequenz { $seq }.
azworkspace-databases-audit-verify = Prüfen
azworkspace-databases-backend-failed = Der Aufruf des Datenbank-Relays ist fehlgeschlagen. Details finden Sie im Protokoll.
azworkspace-databases-backend-key-failed = Der Eigentümerschlüssel konnte nicht gelesen werden: { $why }
azworkspace-databases-backend-not-built = Dieser Build enthält { $what } für Datenbank-Relay-Aufrufe nicht.
azworkspace-databases-no-server = Noch kein Server hat { $host }. Veröffentlichen Sie zuerst die Seite.
azworkspace-databases-missed = { $servers } hat die Änderung nicht übernommen. Versuchen Sie es erneut.
azworkspace-databases-gone-meanwhile = { $host } nutzt jetzt eine Datenbank, die nicht mehr in der Liste steht. Verbinden Sie die Seite mit einer anderen.
azworkspace-databases-page-has-one = { $host } nutzt { $name }. Verbinden Sie die Seite in der Zeile der Datenbank, die sie nutzen soll.
azworkspace-overview-empty = Noch nichts eingerichtet
azworkspace-server-change = Ändern
azworkspace-server-change-title = Server ändern
azworkspace-model-server-programs = Auf { $name } läuft azproxy oder azci mit der jetzigen Adresse. Entfernen Sie den Server aus der Liste und fügen Sie ihn mit der neuen Adresse wieder hinzu.
azworkspace-model-domain-people = { $count } Personen haben eine Adresse bei { $name }. Entfernen Sie diese zuerst.
azworkspace-domain-remove = Aus der Liste entfernen
azworkspace-ask-domain-title = Domain entfernen?
azworkspace-ask-domain = { $name } verlässt die Liste. Beim Registrar und im DNS ändert sich nichts.
azworkspace-ask-domain-go = Domain entfernen
azworkspace-close-unsaved = Nicht gespeichert
azworkspace-close-save = Speichern und schließen
azworkspace-close-question = Es läuft noch etwas
azworkspace-close-text = Wenn AzWorkspace jetzt schließt, bricht es mittendrin ab.
azworkspace-close-after = Danach schließen
azworkspace-close-now = Jetzt schließen
azworkspace-close-stay = Bleiben
azworkspace-install-ended = { $count } Apps installiert, { $failed } fehlgeschlagen.
azworkspace-storage-saved = Gespeichert
azworkspace-databases-backend-unreachable = Der Proxy-Server ist nicht erreichbar. Prüfen Sie die Verbindung und versuchen Sie es erneut.
azworkspace-databases-bind = Website binden
azworkspace-databases-bind-alias = Alias
azworkspace-databases-bind-alias-ph = main
azworkspace-databases-bind-for = Binden Sie eine Website an { $name }.
azworkspace-databases-bind-go = Website binden
azworkspace-databases-bind-host = Website-Host
azworkspace-databases-bind-host-invalid = Geben Sie einen gültigen Hostnamen wie wp.azlin.io ein.
azworkspace-databases-bind-host-opt = Seite, die sie nutzt (optional)
azworkspace-databases-bind-host-ph = wp.azlin.io
azworkspace-databases-bind-limit = Eine Datenbank kann höchstens { $max } Website-Bindungen haben.
azworkspace-databases-bind-partial = Auf { $host } gebunden, aber nicht erreicht: { $missed }.
azworkspace-databases-check = Prüfen
azworkspace-databases-check-failed = Verbindungsprüfung für { $alias } fehlgeschlagen.
azworkspace-databases-check-ok = Verbindungsprüfung für { $alias } erfolgreich.
azworkspace-databases-done-bind = Datenbank auf { $host } gebunden.
azworkspace-databases-done-secret = Passwort auf { $host } aktualisiert.
azworkspace-databases-bind-silent = Datenbank auf { $host } gebunden. { $silent } hat nicht geantwortet. Falls die Seite auch dort liegt, verbinden Sie sie später noch einmal.
azworkspace-databases-secret-silent = Passwort auf { $host } aktualisiert. { $silent } hat nicht geantwortet. Falls die Seite auch dort liegt, setzen Sie das Passwort später noch einmal.
azworkspace-databases-secret-partial = Passwort geändert auf { $host }, aber nicht auf: { $missed }.
azworkspace-databases-health-fail = Nicht erreichbar
azworkspace-databases-health-fail-msg = Fehlgeschlagen: { $msg }
azworkspace-databases-health-ok = Verbunden
azworkspace-databases-health-ok-ms = Verbunden ({ $ms } ms)
azworkspace-databases-refresh = Aktualisieren
azworkspace-databases-rotate = Passwort ändern
azworkspace-databases-rotate-go = Passwort ändern
azworkspace-databases-rotate-sites = Ändert das Passwort auf { $hosts }.
azworkspace-databases-secret-name = Name des Passworts
azworkspace-databases-secret-name-empty = Geben Sie einen Namen für das Passwort ein.
azworkspace-databases-secret-name-invalid = Der Name hat Buchstaben, Ziffern, _, - oder . (höchstens 64 Zeichen, nicht mit - am Anfang).
azworkspace-databases-secret-name-ph = WP_DB_PASS
azworkspace-databases-secret-needs-bind = Die Datenbank ist gespeichert, das Passwort nicht. Verbinden Sie eine Website und drücken Sie dann „Passwort ändern“.
azworkspace-databases-secret-ref = Passwort: { $name }
azworkspace-databases-secret-value = Passwort (optional)
azworkspace-databases-secret-value-empty = Geben Sie das Passwort ein.
azworkspace-databases-secret-value-ph = Bleibt auf Ihren Servern
azworkspace-databases-statements = Abfragen
azworkspace-databases-statements-empty = Für diese Website wurden noch keine Abfragen gemeldet.
azworkspace-databases-statements-loading = Abfragen werden geladen…
azworkspace-databases-stmt-approve = Freigeben
azworkspace-databases-stmt-approved = Freigegeben
azworkspace-databases-stmt-approved-done = Abfrage freigegeben
azworkspace-databases-stmt-disable = Deaktivieren
azworkspace-databases-stmt-disabled = Deaktiviert
azworkspace-databases-stmt-disabled-done = Abfrage deaktiviert
azworkspace-databases-stmt-meta = { $alias } · { $kind } · { $hits } Aufrufe
azworkspace-databases-stmt-pending = Ausstehend

# Eine Site: Monitor, Versionen, Zustand
azworkspace-view-site-visitors = Besucher
azworkspace-view-site-load = Auslastung
azworkspace-view-site-monitor = Monitor
azworkspace-view-site-versions = Versionen
azworkspace-view-site-health = Zustand
azworkspace-view-site-changes = Änderungen
azworkspace-busy-site = Die Server werden gefragt
azworkspace-site-failed = Das hat nicht geklappt: { $why }
azworkspace-site-none = Noch keine Seite wird von Ihren eigenen Servern ausgeliefert.
azworkspace-site-no-numbers = Noch keine Zahlen
azworkspace-site-look = Jetzt nachsehen
azworkspace-site-refresh = Änderungen jetzt zeigen
azworkspace-site-refreshed = { $site } zeigt jetzt alle Änderungen.
azworkspace-busy-refresh = Änderungen werden gezeigt
azworkspace-site-requests = Anfragen, 24 Stunden
azworkspace-site-peak = Bis zu { $count } pro Minute um { $clock }
azworkspace-site-errors = Fehler
azworkspace-site-speed = Tempo
azworkspace-site-p95 = 95 von 100 in { $time }
azworkspace-site-half = Hälfte der Antworten
azworkspace-site-most = 95 von 100
azworkspace-site-memory = Speicher
azworkspace-site-cache = Aus dem Cache
azworkspace-site-surge = Ansturm von { $from } bis { $to }
azworkspace-site-chart-requests = Anfragen pro Minute
azworkspace-site-chart-app = Zeit in App und Datenbank
azworkspace-site-app = App
azworkspace-site-database = Datenbank
azworkspace-site-share = { $percent } % der Besucher
azworkspace-site-version-errors = Fehler { $rate }
azworkspace-site-new = Neu
azworkspace-site-more = Anteil ändern
azworkspace-site-taken-back = { $server } ist { $ago } selbst zu Version { $old } zurückgekehrt: Version { $new } schlug bei { $newrate } von { $visitors } Besuchern fehl, Version { $old } bei { $oldrate }.
azworkspace-site-server = Server
azworkspace-site-reported = Gemeldet { $ago }
azworkspace-site-ready = Bereit
azworkspace-site-starting = Startet
azworkspace-site-failed-state = Fehlgeschlagen
azworkspace-site-memory-of = { $used } von { $total }
azworkspace-site-free = Frei gehalten
azworkspace-site-certificate = Zertifikat
azworkspace-site-days = { $days } Tage
azworkspace-site-no-certificate = Keines
azworkspace-site-self-signed = Selbst signiert, Besucher erhalten eine Warnung
azworkspace-site-ended = Abgelaufen
azworkspace-site-without = Ohne { $servers }
azworkspace-site-kept = Im Speicher gehalten
azworkspace-site-not-kept = Bei Bedarf
azworkspace-site-keep = Im Speicher halten
azworkspace-site-release = Freigeben
azworkspace-numbers-today = Heute (UTC)
azworkspace-numbers-days = { $days } Tage
azworkspace-numbers-year = 1 Jahr
azworkspace-numbers-apart = Server einzeln
azworkspace-numbers-export = CSV exportieren
azworkspace-numbers-export-pages = Seiten exportieren
azworkspace-numbers-missing-hours =
    { $count ->
    [one] In einer Stunde hat ein Server nicht gezählt.
   *[other] In { $count } Stunden hat ein Server nicht gezählt.
}
azworkspace-numbers-missing-days =
    { $count ->
    [one] An einem Tag hat ein Server nicht gezählt.
   *[other] An { $count } Tagen hat ein Server nicht gezählt.
}
azworkspace-numbers-no-answer = Keine Antwort von { $servers }. Die neuesten Zahlen fehlen.
azworkspace-numbers-visitors-today = Besucher heute (UTC)
azworkspace-numbers-visitors-a-day = Besucher pro Tag (UTC)
azworkspace-numbers-sum-of-days = Summe der Tage: { $count }
azworkspace-numbers-pages = Geöffnete Seiten
azworkspace-numbers-robots = Anfragen von Robotern
azworkspace-numbers-robots-count = { $count } Roboter
azworkspace-numbers-sign-ins = Anmeldungen
azworkspace-numbers-top-pages = Meistgeöffnete Seiten
azworkspace-numbers-top-sites = Herkunft
azworkspace-numbers-others = Andere: { $count }
azworkspace-numbers-requests = Anfragen
azworkspace-numbers-from-memory = Aus dem Speicher
azworkspace-numbers-rendered = Neu erzeugt
azworkspace-numbers-in-browser = Im Browser
azworkspace-numbers-made = Ort der Antworten
azworkspace-numbers-speed-most = 95 von 100 Antworten
azworkspace-numbers-sockets = Meiste offene Sockets
azworkspace-numbers-sql = Datenbank, 95 von 100
azworkspace-numbers-functions = Serverfunktionen, 95 von 100
azworkspace-changes-site = Diese Seite
azworkspace-changes-all = Ganzes Netzwerk
azworkspace-changes-more = Ältere anzeigen
azworkspace-changes-none = Noch keine Änderungen
azworkspace-changes-broken = Das Protokoll von { $server } wurde von jemand anderem geändert.
azworkspace-changes-no-answer = Keine Antwort von { $servers }. Die Änderungen dort fehlen hier.
azworkspace-changes-who-control = Steuerschlüssel { $name }
azworkspace-changes-who-publisher = Herausgeber { $name }
azworkspace-changes-who-login = { $name }
azworkspace-changes-who-itself = Server
azworkspace-changes-version = Version { $name } ist online
azworkspace-changes-waiting = Version { $name } hochgeladen, noch nicht online
azworkspace-changes-share = Version { $name }: { $more } der Besucher
azworkspace-changes-went-back = Version { $name } hatte mehr Fehler: zurück zur Version davor
azworkspace-changes-pause-on = Die Seite ist pausiert
azworkspace-changes-pause-off = Die Seite wird wieder angezeigt
azworkspace-changes-mode-auto = Neue Versionen gehen sofort online
azworkspace-changes-mode-staged = Neue Versionen warten auf eine Freigabe
azworkspace-changes-preview = Vorschau-Links: { $name }
azworkspace-changes-access = Anmeldung der Seite: { $name }
azworkspace-changes-access-open = Alle dürfen die Seite besuchen
azworkspace-changes-access-team = Nur das Team darf die Seite besuchen
azworkspace-changes-runs-on = Die App läuft auf { $name }
azworkspace-changes-browsers = Kopien in den Browsern: { $name }
azworkspace-changes-approval = Version { $name } freigegeben
azworkspace-changes-no-approval = Keine Freigabe mehr nötig
azworkspace-changes-pinned = Im Arbeitsspeicher gehalten
azworkspace-changes-unpinned = Aus dem Arbeitsspeicher entlassen
azworkspace-changes-removed = Seite entfernt
azworkspace-changes-settings = Servereinstellungen: { $more }
azworkspace-changes-owner-key = Neu: { $name }
azworkspace-changes-link = Steuerlink gesetzt
azworkspace-changes-no-link = Steuerlink entfernt
azworkspace-changes-network = Netzwerk { $name }: { $more }
azworkspace-changes-database = Datenbank { $name }: { $more }
azworkspace-changes-no-database = Datenbank getrennt
azworkspace-changes-database-settings = Datenbankeinstellungen: { $more }
azworkspace-changes-statements = Freigegebene Anweisungen: { $name }
azworkspace-changes-statement-on = Anweisung { $name } freigegeben
azworkspace-changes-statement-off = Anweisung { $name } gesperrt
azworkspace-changes-secret = Geheimnis { $name } geschrieben
azworkspace-changes-other = { $text }
azworkspace-site-keys-title = Deploy-Schlüssel
azworkspace-site-keys-new = Neuer Schlüssel
azworkspace-site-keys-none = Keine Schlüssel
azworkspace-site-keys-name = Name
azworkspace-site-keys-name-ph = GitHub
azworkspace-site-keys-may = Darf
azworkspace-site-keys-may-preview = Vorschauen
azworkspace-site-keys-may-ask = Live nach einem Ja
azworkspace-site-keys-may-live = Live
azworkspace-site-keys-time = Gilt
azworkspace-site-keys-place = Kommt in
azworkspace-site-keys-place-store = Speicher für Geheimnisse
azworkspace-site-keys-place-show = Einmal zeigen
azworkspace-site-keys-secret = Geheimnis
azworkspace-site-keys-secret-ph = AZPAGES_KEY
azworkspace-site-keys-repository = Repository
azworkspace-site-keys-repository-ph = Alle
azworkspace-site-keys-make = Schlüssel anlegen
azworkspace-site-keys-once = „{ $name }“, einmal gezeigt
azworkspace-site-keys-in-the-job = Im Job
azworkspace-site-keys-stop = Beenden
azworkspace-site-keys-unused = Nie benutzt
azworkspace-site-keys-version = Version { $version }
azworkspace-site-keys-waits = Wartet auf ein Ja
azworkspace-site-keys-let = Live schalten
azworkspace-site-keys-no-name = Geben Sie einen Namen ein
azworkspace-site-keys-no-store = Kein Speicher für Geheimnisse ist aktiv
azworkspace-site-keys-several-networks = Diese Seite ist in mehreren Netzwerken: Verwenden Sie azproxy deploy-key
azworkspace-site-keys-taken = „{ $name }“ ist schon im Speicher. Geben Sie einen anderen Namen ein
azworkspace-site-keys-running = Warten Sie, bis die Änderung davor fertig ist
azworkspace-access-keys-ask = Diese Schlüssel ersetzen?
azworkspace-access-keys-yes = Ja
azworkspace-access-keys-no = Nein
azworkspace-access-keys-decide = Sagen Sie Ja oder Nein zu den Deploy-Schlüsseln
azworkspace-site-keys-used = zuletzt benutzt { $date }
azworkspace-site-keys-by-owner = Vom Inhaber angelegt
azworkspace-site-keys-by = Angelegt von { $name }
azworkspace-site-keys-by-left = Angelegt von { $name }, nicht mehr dabei
azworkspace-site-keys-by-other = Von jemand anderem angelegt
azworkspace-site-keys-needed = „{ $name }“ wurde beendet. Sein CI braucht einen neuen Schlüssel
azworkspace-site-keys-enough = Nicht nötig
azworkspace-site-keys-left-over = „{ $name }“ konnte nicht gespeichert werden. Beenden Sie den Schlüssel
azworkspace-site-keys-stored-done = „{ $name }“ ist im Speicher
azworkspace-site-keys-stored-without = „{ $name }“ ist im Speicher. Nicht erreicht: { $servers }
azworkspace-site-keys-stopped-done = „{ $name }“ ist beendet
azworkspace-site-keys-stopped-without = „{ $name }“ ist beendet. Nicht erreicht: { $servers }
azworkspace-site-keys-let-done = Version { $version } geht live
azworkspace-ask-site-key-title = Schlüssel beenden?
azworkspace-ask-site-key = Jobs mit „{ $name }“ laden nichts mehr hoch, und seine Vorschauen schließen.
azworkspace-ask-site-let-title = Live schalten?
azworkspace-ask-site-let = Version { $version } darf, was neben ihr steht.
azworkspace-busy-site-key-make = Schlüssel wird angelegt
azworkspace-busy-site-key-stop = Schlüssel wird beendet
azworkspace-busy-site-key-let = Version wird live geschaltet
azworkspace-changes-deploy-keys = Deploy-Schlüssel: { $more }
azworkspace-changes-no-deploy-keys = Keine Deploy-Schlüssel
azworkspace-changes-key-preview = Vorschau von Version { $name }
azworkspace-busy-times = Die Jobs werden zusammengezählt
azworkspace-times-failed = Die Zeiten der Jobs konnten nicht gelesen werden: { $why }
azworkspace-times-none = Keine Jobs in dieser Zeit
azworkspace-times-time = Laufzeit
azworkspace-times-cpu = Prozessor: { $time }
azworkspace-times-runs = Läufe
azworkspace-times-failed-runs = { $count } fehlgeschlagen
azworkspace-times-runs-each = { $count } Läufe, je { $time }
azworkspace-times-wait = Wartezeit, 95 von 100
azworkspace-times-cache = Aus dem Zwischenspeicher
azworkspace-times-by-day = Laufzeit pro Tag (UTC)
azworkspace-times-by-week = Laufzeit pro Woche
azworkspace-times-most = Längste Laufzeit
azworkspace-times-slower = Diese Woche langsamer
azworkspace-times-slower-was = vorher { $before }, jetzt { $now }, auf { $machine }
azworkspace-times-machines = Maschinen

# Datenbanken: Erweitert
azworkspace-advdb-open = Erweitert
azworkspace-advdb-close = Erweitert schließen
azworkspace-advdb-nothing = Diese Site hat noch keine Datenbank.
azworkspace-advdb-unknown = Noch keine Antwort der Server.
azworkspace-advdb-running = Eine Änderung dieser Datenbank läuft.
azworkspace-advdb-several-networks = Diese Seite ist in mehreren Netzwerken. Stellen Sie ihre Datenbank mit azproxy in jedem davon ein.
azworkspace-advdb-elsewhere = Die Änderung der Datenbank von { $site } ist beendet: Sehen Sie dort nach.
azworkspace-advdb-number-ph = Zahl
azworkspace-advdb-defaults = SQL-Vorgaben
azworkspace-advdb-max-running = Abfragen gleichzeitig
azworkspace-advdb-read-queue = Wartende Lesezugriffe
azworkspace-advdb-write-queue = Wartende Schreibzugriffe
azworkspace-advdb-deadline = Längste Wartezeit (ms)
azworkspace-advdb-cache-ttl = Antworten behalten (Sekunden)
azworkspace-advdb-cache-size = Speicher für Antworten (MB)
azworkspace-advdb-rows = Zeilen je Antwort
azworkspace-advdb-rate = Abfragen je Besucher in 10 Sekunden
azworkspace-advdb-pool = Verbindungen
azworkspace-advdb-timeout = Zeitlimit (Sekunden)
azworkspace-advdb-columns = Geheime Spalten
azworkspace-advdb-columns-ph = password, api_key
azworkspace-advdb-only-ours = Nur unsere Server schreiben in diese Datenbank
azworkspace-advdb-save = Speichern
azworkspace-advdb-saved = Auf allen Servern gespeichert.
azworkspace-advdb-missed = { $servers } hat die Änderung nicht erhalten: { $why }
azworkspace-advdb-range = { $name } ist eine Zahl von { $least } bis { $most }.

# ---- questions before something that cannot be taken back, and what was missing (21 December) ----

azworkspace-ask-title = Fortfahren?
azworkspace-ask-other = Das kann nicht rückgängig gemacht werden.
azworkspace-ask-go = Fortfahren
azworkspace-ask-server-title = Server entfernen
azworkspace-ask-server = Nimmt { $name } aus der Liste, mit Schlüsselverweis und den Zuordnungen zu Seiten, Netzwerken und Mail. Der Server selbst läuft weiter.
azworkspace-ask-server-go = Entfernen
azworkspace-ask-mode-title = Auslieferung ändern
azworkspace-ask-mode = Dann liefern Ihre Server { $page } aus. Der Freigabe-Link wird entfernt.
azworkspace-ask-mode-go = Ändern
azworkspace-ask-link-title = Freigabelink entfernen
azworkspace-ask-link = Der Link zu { $page } öffnet nichts mehr.
azworkspace-ask-link-go = Entfernen
azworkspace-ask-setup-title = Neu beginnen
azworkspace-ask-setup = Die Antworten der Einrichtung werden gelöscht. Server und Domains bleiben.
azworkspace-ask-setup-go = Neu beginnen
azworkspace-server-confirm = Server bestätigen
azworkspace-key-other = Anderer Schlüssel
azworkspace-ob-again-scan = Erneut versuchen
azworkspace-hostkey-set-up-again = Wurde der Server neu aufgesetzt? Entfernen Sie den Server und fügen Sie ihn neu hinzu.
azworkspace-mesh-host-key-changed = Der Hostschlüssel von { $host } ist nicht der bestätigte. Es wurde nichts gesendet.
azworkspace-log-why = Grund: { $why }
azworkspace-pageconnect-no-address = Die Adresse von { $name } ist nicht bekannt. Zuerst den Server prüfen.

# ---- Updates > Servers (21 December) ----

azworkspace-view-fleet = Server
azworkspace-fleet-update = Aktualisieren
azworkspace-fleet-update-all = Alle aktualisieren
azworkspace-fleet-runner = Apps auf diesem Server ausführen
azworkspace-fleet-runs-apps = Führt Apps aus
azworkspace-fleet-runner-done = { $server } führt jetzt Apps aus.
azworkspace-fleet-runner-none = Die Version enthält noch keinen App-Runner für diesen Server.
azworkspace-fleet-runner-user = azproxy läuft dort als Benutzer. Der App-Runner braucht eine Installation mit root oder sudo.
azworkspace-fleet-runner-old = Zuerst den Server aktualisieren
azworkspace-fleet-back = Zurücksetzen
azworkspace-fleet-back-ask = Startet wieder die Programme, die vor der letzten Aktualisierung in { $network } liefen.
azworkspace-fleet-auto = Automatisch aktualisieren
azworkspace-fleet-list = Serverliste senden
azworkspace-fleet-import = azproxy-Ordner importieren
azworkspace-fleet-adopt = Vorhandenes übernehmen
azworkspace-fleet-newest = Neueste Version: { $version }
azworkspace-fleet-empty = Noch keine Server
azworkspace-fleet-not-looked = Noch nicht geprüft
azworkspace-fleet-current = Aktuell
azworkspace-fleet-all-current = Aktuell
azworkspace-fleet-outdated = Veraltet
azworkspace-fleet-count = { $count } von { $all } veraltet
azworkspace-fleet-unknown = Version nicht bekannt
azworkspace-fleet-other = Anderer Build als die Version
azworkspace-fleet-stopped-service = Ein Dienst ist angehalten
azworkspace-fleet-outdated-tag = { $program }, alt
azworkspace-fleet-stopped-tag = { $program }, angehalten
azworkspace-fleet-list-tag = Serverliste { $serial }
azworkspace-fleet-line = { $count ->
    [one] Ein Server ist veraltet.
   *[other] { $count } Server sind veraltet.
}
azworkspace-fleet-others = Auch im Netzwerk: { $servers }
azworkspace-fleet-app-newer = AzWorkspace { $version } ist da
azworkspace-fleet-app-first = Zuerst AzWorkspace auf { $version } aktualisieren
azworkspace-fleet-app-update = AzWorkspace aktualisieren
azworkspace-fleet-needs-newer = Zuerst AzWorkspace aktualisieren
azworkspace-fleet-no-release = Die Versionsliste antwortet nicht. Später erneut prüfen.
azworkspace-fleet-no-key = Diese Fassung von AzWorkspace hat keinen Versionsschlüssel und kann keine Aktualisierungen prüfen.
azworkspace-fleet-unreachable = Antwortet nicht
azworkspace-fleet-failed = Das hat nicht funktioniert. Der Grund steht unter Aktivität.
azworkspace-fleet-host-key = Zuerst den Server bestätigen.
azworkspace-fleet-denied = Der Server hat den Schlüssel nicht angenommen.
azworkspace-fleet-other-key = Dieser Computer hat schon einen anderen Besitzerschlüssel. Es wurde nichts importiert.
azworkspace-fleet-no-home = In diesem Ordner sind keine azproxy-Server.
azworkspace-fleet-left-missed = { $servers } hat die neue Serverliste nicht bekommen. Senden Sie sie unter Aktualisierungen erneut.
azworkspace-fleet-left-failed = Der Server ist noch in einem Netzwerk von azproxy und bekommt dessen Seiten. Der Grund steht im Verlauf.
azworkspace-busy-fleet-leave = Server verlässt seine Netzwerke
azworkspace-fleet-other-address = Dieser Server ist schon unter einer anderen Adresse bekannt.
azworkspace-fleet-alone = Server ohne Netzwerk
azworkspace-fleet-name-taken = Ein anderer Server hat diesen Namen schon. Es wurde nichts importiert.
azworkspace-fleet-nothing-there = Kein azproxy oder azci auf diesem Server.
azworkspace-fleet-unreadable = Hier läuft azproxy. Zum Lesen braucht es root oder sudo.
azworkspace-fleet-taken = Hinzugefügt: { $servers ->
    [one] ein Server
   *[other] { $servers } Server
} in { $networks ->
    [one] einem Netzwerk
   *[other] { $networks } Netzwerken
}.
azworkspace-fleet-other-owner = Hinzugefügt. Der Server folgt dem Schlüssel eines anderen Computers: Importieren Sie dessen azproxy-Ordner.
azworkspace-fleet-keys-title = Schlüssel importiert
azworkspace-fleet-keys = Die Schlüssel liegen jetzt im Schlüsselbund. Der Ordner enthält sie noch im Klartext.
azworkspace-fleet-keys-delete = Schlüsseldateien löschen
azworkspace-fleet-keys-keep = Behalten
azworkspace-fleet-keys-deleted = Die Schlüsseldateien sind gelöscht.
azworkspace-fleet-step-updating = Wird aktualisiert …
azworkspace-fleet-step-preparing = App-Runner wird installiert …
azworkspace-fleet-step-watching = Seiten werden geprüft …
azworkspace-fleet-step-updated = Aktualisiert
azworkspace-fleet-step-current = War aktuell
azworkspace-fleet-step-taken-back = Zurückgesetzt
azworkspace-fleet-step-failed = Nicht geändert
azworkspace-fleet-step-broken = Antwortet nach dem Zurücksetzen nicht
azworkspace-fleet-step-unknown = Unklar, was hier läuft
azworkspace-fleet-step-no-program = Die Version enthält kein Programm dafür
azworkspace-fleet-step-skipped = Nicht aktualisiert
azworkspace-fleet-why-service = Zurückgesetzt: { $service } lief nicht stabil
azworkspace-fleet-why-site = Zurückgesetzt: { $site } antwortete nicht mehr
azworkspace-fleet-why-other = Zurückgesetzt
azworkspace-fleet-done = Aktuell: { $network }
azworkspace-fleet-stopped = Die Aktualisierung ist auf { $server } fehlgeschlagen. Auf jedem Server läuft die vorherige Version.
azworkspace-fleet-broken = { $server } antwortet nach dem Zurücksetzen nicht. Sehen Sie sich den Server an.
azworkspace-fleet-not-known = Es ist nicht bekannt, was jetzt auf { $server } läuft. Sehen Sie auf dem Server nach; der Grund steht im Verlauf.
azworkspace-fleet-no-program = Die Version enthält kein Programm für { $server }.
azworkspace-fleet-back-done = Wieder auf der vorherigen Version: { $network }
azworkspace-fleet-back-failed = Das Zurücksetzen ist auf { $server } fehlgeschlagen.
azworkspace-fleet-list-done = { $network } hat die Serverliste { $serial }.
azworkspace-fleet-list-missed = Die Serverliste { $serial } hat { $servers } nicht erreicht.
azworkspace-busy-fleet-look = Server werden geprüft
azworkspace-busy-fleet-update = Server werden aktualisiert
azworkspace-busy-fleet-runner = App-Runner wird installiert …
azworkspace-busy-fleet-back = Wird zurückgesetzt
azworkspace-busy-fleet-import = Wird importiert
azworkspace-busy-fleet-adopt = Server wird gelesen
azworkspace-busy-fleet-list = Serverliste wird gesendet

# ---- open a .sdt file (21 December) ----

azworkspace-file-open = .sdt-Datei öffnen …
azworkspace-file-title = Seite
azworkspace-file-version = Version
azworkspace-file-publisher = Herausgeber
azworkspace-file-size = Größe
azworkspace-file-needs-runner = Braucht den App-Runner
azworkspace-file-runner-missing = Braucht den App-Runner, den kein Server dieses Netzwerks hat
azworkspace-file-needs-database = Braucht eine Datenbank
azworkspace-file-no-servers = Noch keine Server. Zuerst einen hinzufügen.
azworkspace-file-push = Ausliefern
azworkspace-file-push-again = Erneut ausliefern
azworkspace-file-copying = Wird kopiert …
azworkspace-file-checking = Wird geprüft …
azworkspace-file-done = Live
azworkspace-file-failed = Fehlgeschlagen
azworkspace-file-unsure = Keine Antwort
azworkspace-file-pushed = Version { $version } ist auf { $host } live.
azworkspace-file-missed = { $servers } hat die Seite nicht übernommen. Erneut ausliefern.
azworkspace-file-may-have = Keine Antwort von { $servers }: Die Seite ist dort möglicherweise live. Erneut ausliefern.
azworkspace-file-missed-and-may-have = { $servers } hat die Seite nicht übernommen. Keine Antwort von { $unsure }: Die Seite ist dort möglicherweise live. Erneut ausliefern.
azworkspace-file-heading = Datei
azworkspace-file-changed = Neue Version auf der Festplatte
azworkspace-file-review = Anzeigen
azworkspace-file-gone = { $file } ist nicht mehr da
azworkspace-file-find = Datei wählen …
azworkspace-file-other = Die Datei hat sich seit dem Öffnen geändert. Öffnen Sie sie erneut.
azworkspace-file-missing = Unter { $path } liegt keine Datei. Wählen Sie die Datei erneut.
azworkspace-file-old-form = { $path } hat das alte Format. Die Website neu verpacken.
azworkspace-file-not-signed = Die Signatur von { $path } ist nicht gültig. Die Datei neu beziehen.
azworkspace-file-damaged = { $path } ist beschädigt oder keine .sdt-Seite.
azworkspace-busy-file-read = Datei wird gelesen
azworkspace-busy-file-push = Seite wird ausgeliefert
azworkspace-sitecert-title = Zertifikat
azworkspace-sitecert-look = Zertifikat prüfen
azworkspace-sitecert-kept = { $by }, vom Server erneuert
azworkspace-sitecert-by-hand = { $by }, wird nicht erneuert
azworkspace-sitecert-self-signed = Selbst signiert, von Hand erstellt: Browser warnen
azworkspace-sitecert-untrusted = Von { $by }: Browser warnen
azworkspace-sitecert-stand-in = Noch keines: Browser warnen
azworkspace-sitecert-none = Keine Antwort über HTTPS
azworkspace-connect-fix-replace-certificate = Ersetzen Sie es durch ein Zertifikat von Let's Encrypt.
azworkspace-connect-cert-self-signed = { $server } hat ein selbst signiertes Zertifikat, das von Hand erstellt wurde. Browser warnen.
azworkspace-connect-cert-untrusted = { $server } hat ein Zertifikat von { $by }. Browser warnen.
azworkspace-connect-cert-by-hand = { $server } hat ein Zertifikat von { $by }, das niemand erneuert.
azworkspace-connect-cert-stand-in = { $server } hat noch kein Zertifikat.
azworkspace-connect-cert-none = { $server } antwortet nicht über HTTPS.
azworkspace-pageconnect-update-first = Aktualisieren Sie zuerst die Server
azworkspace-pageconnect-look-first = Prüfen Sie zuerst diese Server
azworkspace-pageconnect-open-updates = Aktualisierungen öffnen
azworkspace-busy-pageconnect-look = Zertifikat wird geprüft
azworkspace-connect-cert-not-said = { $server } hat nicht geantwortet oder hat { $host } nicht.
azworkspace-connect-fix-send-token = Der DNS-Nachweis braucht Ihr Cloudflare-Token auf den Servern. Sie behalten es, um das Zertifikat zu erneuern, bis Sie auf der Seite Erneuerung beenden drücken. Nehmen Sie ein Token nur für diese Zone.
azworkspace-pageconnect-send-token = Token senden
azworkspace-sitecert-stop = Erneuerung beenden
azworkspace-connect-stop-failed = Erneuerung von { $host } nicht beendet: { $why }
azworkspace-ask-renewal-title = Erneuerung beenden?
azworkspace-ask-renewal = Die Server löschen, was das Zertifikat von { $host } erneuert, auch ein Cloudflare-Token. Das Zertifikat gilt, bis es endet.
azworkspace-ask-renewal-go = Erneuerung beenden

# ---- Zugang: was endet, wenn eine Person geht ----
azworkspace-access-place-mail = Postfach
azworkspace-access-place-mail-admin = Mailverwaltung
azworkspace-access-place-site = Anmeldung an der Website
azworkspace-access-place-previews = Vorschau-Links
azworkspace-access-place-shell = Server-Anmeldung
azworkspace-access-place-mesh = Runner
azworkspace-access-place-drive = Laufwerk
azworkspace-access-place-pages = Seiten, die von selbst live gehen
azworkspace-access-pages-after = Eine spätere Version ging live, bevor der Server davon wusste: { $names }. Sehen Sie sie an.
azworkspace-access-cause-removed = Person entfernt
azworkspace-access-cause-changed = Gruppen oder Regeln geändert
azworkspace-access-cause-device = Gerät verloren: { $device }
azworkspace-access-cause-back = Zugang war wieder da
azworkspace-access-hand-unassigned = { $count ->
    [one] 1 Eintrag gehört niemandem. Ordnen Sie ihn zu.
   *[other] { $count } Einträge gehören niemandem. Ordnen Sie sie zu.
}
azworkspace-access-hand-signing = Signaturschlüssel der Seiten: neu erstellen, falls die Person eine Kopie hatte
azworkspace-access-hand-bucket = Zugangsschlüssel des Speichers { $name }: Alle nutzen denselben. Erstellen Sie dort einen neuen.
azworkspace-access-hand-provider = Anmeldung und Token bei { $name }: dort ändern
azworkspace-access-hand-database = Passwort der Datenbank { $name }: ändern
azworkspace-access-hand-server-password = Dieser Server nimmt Passwörter an. Ändern Sie sie oder erlauben Sie nur Schlüssel.
azworkspace-access-hand-site = { $host }: Besucher melden sich über { $mode } an, nicht über eine Liste. Sperren Sie die Person dort.
azworkspace-access-hand-rooms = Links zu Besprechungs- und Chaträumen: neue Räume anlegen
azworkspace-access-hand-links = Links zu Dateien enden von selbst
azworkspace-access-hand-drive-key = Neuer Schlüssel für das Laufwerk { $name }: Jedes andere Gerät braucht eine neue Einladung
azworkspace-access-open-missed = Nicht übernommen von { $names }. Dort ist der Zugang noch offen.
azworkspace-access-open-left = { $count ->
    [one] 1 Eintrag ist noch da: { $names }
   *[other] { $count } Einträge sind noch da: { $names }
}
azworkspace-access-last-admin = Das ist der letzte Admin. Ernennen Sie zuerst einen anderen.
azworkspace-access-not-yourself = Sie können sich nicht selbst entfernen. Das macht ein anderer Admin.
azworkspace-access-successor-needed = Wählen Sie, wer übernimmt.
azworkspace-access-successor-wrong = Diese Person kann nicht übernehmen.
azworkspace-access-device-empty = Auf { $device } ist nichts bekannt.
azworkspace-access-not-by-hand = Das wird am System geprüft. Versuchen Sie es dort erneut.
azworkspace-access-server-gone = Der Server ist nicht mehr im Workspace. Der Zugang dort wurde nicht entzogen.
azworkspace-access-address-kept = Das Postfach { $address } wird für { $name } aufbewahrt. Geben Sie es zuerst frei.
azworkspace-access-address-leaving = Der Zugang von { $address } wird noch entzogen.
azworkspace-access-limit-jobs = Zu viele offene Punkte: höchstens { $max }. Schließen Sie zuerst einige ab.
azworkspace-access-limit-holdings = Zu viele Einträge: höchstens { $max }.
azworkspace-access-mail-answer = Der Mailserver hat nicht wie erwartet geantwortet ({ $detail }).
azworkspace-access-mail-admin = Der Mailserver hat sein altes Verwaltungspasswort behalten ({ $detail }).
azworkspace-access-shell-answer = Der Server hat seine Schlüssel nicht aufgelistet ({ $detail }).
azworkspace-access-shell-keep = Der Schlüssel dieses Computers ist nicht auf dem Server. Es wurde nichts geändert.
azworkspace-access-shell-own = Das ist der Schlüssel dieses Computers. Er bleibt.
azworkspace-access-log-failed = Das Zugangsprotokoll lässt sich nicht schreiben: { $path }
azworkspace-access-log-big = Das Zugangsprotokoll ist zu groß: { $path }

# ---- Zugang: die Ansichten ----
azworkspace-busy-access = Zugang wird geprüft
azworkspace-access-check = Zugang prüfen
azworkspace-access-sheet = Zugang
azworkspace-access-sheet-change = Das entzieht Zugang
azworkspace-access-sheet-owner = Wem gehört das?
azworkspace-access-sheet-lost = Verlorenes Gerät
azworkspace-access-sheet-places = Nur für diese Gruppe
azworkspace-access-plan-goes = Endet jetzt
azworkspace-access-plan-foreign = Für andere erstellt, vielleicht von dieser Person
azworkspace-access-plan-hand = Von Hand zu tun
azworkspace-access-plan-later = Es wird wiederholt, bis es erledigt ist.
azworkspace-access-foreign-goes = Entfernen
azworkspace-access-foreign-stays = Behalten
azworkspace-access-item-admin = Verwaltungspasswort und Tokens. Apps, die ohne Passwort angemeldet sind, melden sich neu an.
azworkspace-access-item-previews = Alle Vorschau-Links
azworkspace-access-item-app-password = App-Passwort
azworkspace-access-item-api-key = API-Schlüssel
azworkspace-access-item-mail-app = App mit Mail-Anmeldung
azworkspace-access-successor = Wer übernimmt?
azworkspace-access-cannot = Schon kopierte Dateien und Programme, die auf einem Server laufen, bleiben der Person.
azworkspace-access-looking = { $count ->
    [one] 1 Ort wird geprüft
   *[other] { $count } Orte werden geprüft
}
azworkspace-access-wait = Es werden noch Orte geprüft.
azworkspace-access-hours = { $count ->
    [one] Anmeldung gilt höchstens 1 Stunde
   *[other] Anmeldung gilt höchstens { $count } Stunden
}
azworkspace-access-links-until = Links zu Dateien enden von selbst bis { $day }
azworkspace-access-go-on = Ausführen
azworkspace-access-open-title = Zugang noch offen
azworkspace-access-line = { $count ->
    [one] 1 Punkt noch offen
   *[other] { $count } Punkte noch offen
}
azworkspace-access-all-done = Nichts mehr offen
azworkspace-access-day-title = Ist heute der { $day }?
azworkspace-access-day-text = { $count ->
    [one] Die Mitgliedschaften wurden zuletzt am { $before } verglichen. Stimmt das Datum, verliert 1 Person den Zugang. Wenn nicht, stellen Sie die Uhr dieses Computers.
   *[other] Die Mitgliedschaften wurden zuletzt am { $before } verglichen. Stimmt das Datum, verlieren { $count } Personen den Zugang. Wenn nicht, stellen Sie die Uhr dieses Computers.
}
azworkspace-access-day-yes = Das Datum stimmt
azworkspace-access-day-line = { $count ->
    [one] Stimmt dieses Datum? 1 Person würde den Zugang verlieren
   *[other] Stimmt dieses Datum? { $count } Personen würden den Zugang verlieren
}
azworkspace-access-show = Anzeigen
azworkspace-access-again = Erneut versuchen
azworkspace-access-confirm = Erledigt
azworkspace-access-state-done = Beendet
azworkspace-access-state-said = Als erledigt markiert
azworkspace-access-state-running = Läuft
azworkspace-access-state-waiting = Wartet
azworkspace-access-state-hand = Von Hand
azworkspace-access-state-ends = Endet von selbst
azworkspace-access-state-open = Noch offen
azworkspace-access-kept-title = Aufbewahrte Postfächer
azworkspace-access-kept-for = Für { $name }
azworkspace-access-new-password = Neues Passwort
azworkspace-access-release = Freigeben
azworkspace-access-mailbox-open = Das Postfach ist noch nicht gesperrt.
azworkspace-access-nobody-title = Gehört niemandem
azworkspace-access-assign = Zuordnen
azworkspace-access-owner = Person
azworkspace-access-device = Gerät
azworkspace-access-device-laptop = Laptop
azworkspace-access-device-desktop = Desktop
azworkspace-access-device-phone = Telefon
azworkspace-access-device-tablet = Tablet
azworkspace-access-save = Speichern
azworkspace-access-holds = Hat
azworkspace-access-change = Ändern
azworkspace-access-lost = { $device } verloren
azworkspace-access-lost-go = Zugang beenden
azworkspace-access-lost-rest = Die anderen Geräte behalten ihren Zugang.
azworkspace-access-places = Orte
azworkspace-access-places-all = Alle
azworkspace-access-places-group = Diese Gruppe
azworkspace-access-places-none = Noch keine Website, kein Server und kein Laufwerk.
azworkspace-access-server-unknown = Dieser Server hat keinen bestätigten Schlüssel.
azworkspace-access-site-answer = Die Website hat nicht wie erwartet geantwortet ({ $detail }).
azworkspace-access-drive-answer = Das Laufwerk hat nicht wie erwartet geantwortet ({ $detail }).
azworkspace-access-drive-own = Das ist das Gerät, das Sie gerade nutzen. Es bleibt.
azworkspace-access-drive-unknown = Dieser Computer hat das Laufwerk nicht.
azworkspace-access-hand-devices = Hat { $count } Geräte, erlaubt sind { $max }: Zugang der übrigen beenden
azworkspace-access-hand-company-login = { $host }: dort die Firmenanmeldung einrichten
azworkspace-access-sheet-log = Zugangsprotokoll
azworkspace-access-log-started = Begonnen
azworkspace-access-log-ran-out = Von selbst beendet
azworkspace-access-log-assigned = Zugeordnet
azworkspace-access-log-owner = Ist jetzt Inhaberin oder Inhaber
azworkspace-access-log-handed-over = Neues Passwort für die Nachfolge
azworkspace-access-log-released = Postfach freigegeben
azworkspace-access-log-spared = Bewusst behalten
azworkspace-access-log-by = Von { $name }
azworkspace-access-log-whole = { $count ->
    [one] 1 Eintrag, unverändert
   *[other] { $count } Einträge, unverändert
}
azworkspace-access-log-broken = Zeile { $line } wurde geändert oder fehlt
azworkspace-access-rule-nowhere = Wird noch nirgends geprüft
azworkspace-access-hand-forwarding = Weiterleitungen, Verteiler und Hooks prüfen, die diese Person eingerichtet haben kann
azworkspace-access-item-mail-grant = Angemeldete App oder Gerät
azworkspace-access-foreign-effect = Wen es betrifft, der meldet sich dort neu an.
azworkspace-access-foreign-all-go = Alle entfernen
azworkspace-access-foreign-all-stay = Alle behalten
azworkspace-access-hand-ways = Prüfen Sie die anderen Anmeldewege auf diesem Server
azworkspace-access-open-sessions = { $count ->
    [one] 1 offene Verbindung lässt sich nicht zuordnen. Sie wird erneut geprüft, bis sie beendet ist.
   *[other] { $count } offene Verbindungen lassen sich nicht zuordnen. Sie werden erneut geprüft, bis sie beendet sind.
}
azworkspace-access-hand-foreign = { $count ->
    [one] 1 Schlüssel an einem anderen Postfach kann von dieser Person stammen:
   *[other] { $count } Schlüssel an anderen Postfächern können von dieser Person stammen:
}
azworkspace-access-hand-partial = Nur eine Anmeldung dieses Servers war lesbar. Prüfen Sie die anderen.
azworkspace-access-hand-device-mail = Mail von { $address }: Setzen Sie unter Mail ein neues Passwort. Es beendet jede Anmeldung, auch auf diesem Gerät.
azworkspace-access-foreign-decide = Wählen Sie, was entfernt wird und was bleibt.
azworkspace-access-not-asked = Noch nicht gefragt
azworkspace-access-release-ask = Die nächste Person mit dieser Adresse bekommt diese Mails.
azworkspace-access-lost-any = Ein Gerät ist verloren
azworkspace-access-hand-back = { $count ->
    [one] 1 entfernter Eintrag ist wieder da:
   *[other] { $count } entfernte Einträge sind wieder da:
}
azworkspace-access-allow = Wieder erlauben
azworkspace-access-regained = Die Person ist wieder in der Gruppe.
azworkspace-access-strangers-title = Nicht in der Gruppe
azworkspace-access-strangers-group = nur für { $group }

## Läufe von AzCI (runs.rs, ws_runs.rs)

azworkspace-runs-state-waiting = Wartet
azworkspace-runs-state-running = Läuft
azworkspace-runs-state-passed = Bestanden
azworkspace-runs-state-unchanged = Unverändert
azworkspace-runs-state-failed = Fehlgeschlagen
azworkspace-runs-state-cancelled = Gestoppt
azworkspace-runs-state-skipped = Ausgelassen
azworkspace-runs-state-blocked = Kann hier nicht laufen
azworkspace-runs-state-lost = Keine Antwort
# $state: der Zustand des Laufs; $time: wie lange er dauerte, als Uhr; $code: der Code des Laufs
azworkspace-runs-line = { $state } · { $time } · { $code }
azworkspace-runs-stop = Stoppen
azworkspace-runs-stopped = Der Lauf { $code } wurde gestoppt.
azworkspace-runs-back = Alle Läufe
azworkspace-runs-looking = Läufe werden gelesen …
azworkspace-runs-empty = Noch keine Läufe
azworkspace-runs-log-empty = Keine Ausgabe
azworkspace-runs-failed = Die Läufe können nicht gelesen werden: { $why }
azworkspace-runs-stop-failed = Der Lauf wurde nicht gestoppt: { $why }

## CI-Jobs (ws_ci.rs)

azworkspace-ci-open-repository-button = Repository öffnen
azworkspace-ci-open-file-button = Datei öffnen
azworkspace-ci-again-button = Neu lesen
azworkspace-ci-close-button = Schließen
azworkspace-ci-back-button = Alle Workflows
azworkspace-ci-last-heading = Zuletzt geöffnet
azworkspace-ci-list-not-kept = Die Liste der zuletzt geöffneten Orte wurde nicht gespeichert: { $why }
azworkspace-ci-reading-label = Workflows werden gelesen …
azworkspace-ci-gone-label = Nicht mehr vorhanden
azworkspace-ci-no-access-label = Keine Leseberechtigung
azworkspace-ci-none-label = Keine Workflows in diesem Ordner
azworkspace-ci-other-file-label = Keine Workflow-Datei
azworkspace-ci-open-failed = Kann nicht geöffnet werden: { $why }
azworkspace-ci-broken-label = Kann nicht gelesen werden: { $why }
azworkspace-ci-job-count = { $count ->
    [one] 1 Job
   *[other] { $count } Jobs
}
azworkspace-ci-step-count = { $count ->
    [one] 1 Schritt
   *[other] { $count } Schritte
}
# What starts a workflow: a row lists them, separated by commas
azworkspace-ci-start-push-label = Push
azworkspace-ci-start-pull-request-label = Pull Request
azworkspace-ci-start-schedule-label = Zeitplan
azworkspace-ci-start-by-hand-label = Von Hand
azworkspace-ci-start-called-label = Anderer Workflow
azworkspace-ci-checking-label = Jobs werden geprüft …
azworkspace-ci-check-failed = Die Jobs konnten nicht geprüft werden: { $why }
azworkspace-ci-run-button = Ausführen
azworkspace-ci-install-button = azci installieren
azworkspace-ci-starting-label = Wird gestartet …
azworkspace-ci-no-repository-label = Die Datei liegt in keinem Repository
azworkspace-ci-not-started = Nicht gestartet: { $why }
# $jobs: the names of the jobs that this one waits for
azworkspace-ci-after-label = Nach { $jobs }
# Where a job runs. $why: one of the azworkspace-ci-why texts
azworkspace-ci-here-label = Läuft hier
azworkspace-ci-own-machine-label = Auf eigenem Rechner: { $why }
azworkspace-ci-nowhere-label = Kann nicht laufen: { $why }
azworkspace-ci-left-condition-label = Ausgelassen: Bedingung nicht erfüllt
azworkspace-ci-left-publishes-label = Ausgelassen: veröffentlicht etwas
azworkspace-ci-left-needs-label = Ausgelassen: braucht { $job }
azworkspace-ci-no-engine-label = Nicht auf diesem Rechner
azworkspace-ci-not-known-label = Nicht bekannt: { $why }
# $count: how many jobs, steps or files there are beside the ones in the list
azworkspace-ci-more-label = { $count } weitere
azworkspace-ci-system-unknown-label = ein System, das erst im Lauf feststeht
azworkspace-ci-why-needs = braucht { $name }
azworkspace-ci-why-no-tool = kein Werkzeug für { $name }
azworkspace-ci-why-made-up = ein Programm steht erst im Lauf fest
azworkspace-ci-why-line-break = { $name } bekommt ein mehrzeiliges Argument
azworkspace-ci-why-container = braucht einen Container
azworkspace-ci-why-services = braucht Service-Container
azworkspace-ci-why-not-read = { $name } wurde nicht gelesen
azworkspace-ci-why-packages = braucht die Pakete { $names }
azworkspace-ci-why-secret = braucht das Secret { $name }
azworkspace-ci-why-context = braucht { $name } von GitHub
azworkspace-ci-why-network = { $name } braucht das Netz
azworkspace-ci-why-closed = { $name } greift auf { $hosts } zu
azworkspace-ci-why-artifact = braucht das Artefakt { $name }
azworkspace-ci-why-output = braucht { $name } aus einem anderen Job
