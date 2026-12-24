# Die Wörter von AzWorkspace auf Deutsch (src/l10n.rs). Jeder Schlüssel des Quelltexts steht hier und in en.ftl.

## Das Fenster
azworkspace-title = Azlin Workspace
azworkspace-wizard-title = Azlin-Workspace-Setup
azworkspace-about-title = Über Azlin Workspace
azworkspace-about-summary = Installiert die Azlin-Apps und hält sie aktuell.
azworkspace-version = Version
azworkspace-yes = Ja
azworkspace-no = Nein
azworkspace-shortcuts = Azlin Workspace
azworkspace-shortcut-about = Über Azlin Workspace
azworkspace-shortcut-check = Nach Updates suchen
azworkspace-shortcut-escape = Offenes Fenster schließen

## The frame of the flows
azworkspace-flow-step = Schritt { $step } von { $steps }
azworkspace-flow-place = { $step }: { $name }
azworkspace-flow-back = Zurück
azworkspace-flow-continue = Fortsetzen
azworkspace-ask-flow-title = Eingaben verwerfen?
azworkspace-ask-flow = Was Sie hier eingegeben haben, wird gelöscht.
azworkspace-ask-flow-go = Verwerfen
azworkspace-ask-mail-title = E-Mails auf Ihren Server umstellen?
azworkspace-ask-mail = Neue E-Mails an { $domain } gehen heute an { $company }. Ab jetzt kommen sie auf Ihrem Server an. Alle brauchen dort vorher ein Postfach. Die E-Mails, die schon bei { $company } liegen, bleiben dort.
azworkspace-ask-mail-other = Wenn es für { $domain } schon anderswo E-Mail gibt, kommen neue E-Mails ab jetzt auf Ihrem Server an. Alle brauchen dort vorher ein Postfach.
azworkspace-ask-mail-go = Umstellen
azworkspace-mail-today = Neue E-Mails an { $domain } gehen heute an { $company }, bis der MX-Eintrag ersetzt ist.

## Die Schritte des Assistenten
azworkspace-step-welcome = Willkommen
azworkspace-step-package-manager = Paketverwaltung
azworkspace-step-destination = Zielordner
azworkspace-step-components = Apps
azworkspace-step-channel = Updates
azworkspace-step-ready = Bereit zur Installation
azworkspace-step-installing = Installation
azworkspace-step-finish = Fertig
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
azworkspace-channel-beta = Beta
azworkspace-autoupdate = Apps automatisch aktuell halten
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
azworkspace-finish-title = Azlin-Apps installiert
azworkspace-finish-text = Die Azlin-Apps sind installiert.
azworkspace-finish-show-apps = Installierte Apps anzeigen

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
azworkspace-install-start = Apps installieren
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
azworkspace-owner-readonly = Für alle Benutzer installiert
azworkspace-update-through = Über { $manager } aktualisieren
azworkspace-uninstall-through = Mit { $manager } deinstallieren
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
azworkspace-source-none = Noch keine Update-Quelle eingerichtet. Hier die URL zum Update-Manifest der Azlin-Apps eintragen.
azworkspace-source-info = Die Apps und ihre Updates kommen von dieser Adresse. {"{app}"} steht für die App (azwriter), {"{channel}"} für ihren Kanal (stable oder beta). Apps aus einem Paketmanager aktualisiert dieser.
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
azworkspace-destination-dialog = Ordner wählen
azworkspace-space-required = Benötigter Speicherplatz:
azworkspace-space-available = Verfügbarer Speicherplatz:
azworkspace-destination-empty = Einen Ordner für die Installation wählen.
azworkspace-destination-short = Auf dem Laufwerk ist nicht genug Platz frei.
azworkspace-show-details = Details anzeigen
azworkspace-hide-details = Details ausblenden

## Die Speicherfrage der ersten Seite
azworkspace-storage-title = Speicherort
azworkspace-storage-server = Speicherserver
azworkspace-storage-server-placeholder = storage.azlin.io
azworkspace-storage-drive = Team-Laufwerk-ID
azworkspace-storage-drive-placeholder = Optional
azworkspace-storage-default = Leer lassen für den Azlin-Speicher (storage.azlin.io). Die Sicherung ist verschlüsselt.
azworkspace-storage-server-invalid = Der Speicherserver ist eine Webadresse, zum Beispiel speicher.example.com.
azworkspace-storage-drive-invalid = Eine Team-Laufwerk-ID hat Buchstaben, Ziffern, Bindestriche und Unterstriche, höchstens 64.

## Probleme des Verwaltungskerns (libs/workspace-core): Namen nachschlagen
azworkspace-dns-name-invalid = "{ $name }" ist kein gültiger Name. Ein Name hat Buchstaben, Ziffern und Bindestriche, in Teilen mit Punkten dazwischen.
azworkspace-dns-asked = Geprüft über öffentliche DNS-Server: { $servers }
azworkspace-dns-unreachable = Keine Antwort vom Nameserver { $server }.
azworkspace-dns-server-error = Der Nameserver antwortete mit dem Fehlercode { $code }.
azworkspace-dns-truncated = Die Antwort für { $name } war zu groß zum Lesen.
azworkspace-dns-answer-malformed = Die Antwort des Nameservers ließ sich nicht lesen.

## Probleme des Verwaltungskerns: die Verbindung zu Ihrem Namensanbieter
azworkspace-dc-no-zone = { $name } ist nur eine Domain-Endung. Die vollständige Domain angeben, zum Beispiel example.org.
azworkspace-dc-no-servers = Für { $name } wurden keine Namensserver gefunden. Prüfen Sie die Schreibweise, oder kaufen Sie die Domain zuerst.
azworkspace-dc-endpoint-invalid = Der Anbieter nannte eine Adresse, die sich nicht verwenden lässt.
azworkspace-dc-url-not-https = Die Seite des Anbieters ist keine https-Adresse. Die Seite wurde nicht geöffnet.
azworkspace-dc-settings-unreadable = Die Antwort des Anbieters ließ sich nicht lesen.
azworkspace-dc-settings-status = Der Anbieter antwortete mit dem Status { $status }.
azworkspace-dc-settings-unreachable = { $host } antwortete nicht.
azworkspace-dc-probe-status = Der Anbieter antwortete auf die Frage nach unseren DNS-Einträgen mit dem Status { $status }.
azworkspace-dc-no-sync = Dieser Anbieter kann die DNS-Einträge nicht automatisch hinzufügen.
azworkspace-dc-no-signer = Die Signatur für den Link ist nicht verfügbar. Fügen Sie die DNS-Einträge von Hand hinzu.
azworkspace-secret-missing = Das Administrator-Geheimnis konnte nicht vom Server gelesen werden.
azworkspace-dc-signature-algorithm = Die Signatur für den Link nutzt ein Verfahren, das kein Anbieter prüft ({ $algorithm }). Fügen Sie die DNS-Einträge von Hand hinzu.
azworkspace-conflict-dmarc = { $name } hat schon einen DMARC-Eintrag: { $found }. Wird unserer hinzugefügt, sind es zwei, und ein Empfänger liest dann keinen von beiden. Zuerst den alten entfernen.
azworkspace-conflict-tls-report = { $name } hat schon einen DNS-Eintrag für TLS-Berichte: { $found }. Entfernen Sie ihn, bevor Sie unseren hinzufügen.
azworkspace-conflict-mail-exchanger = { $name } leitet Mail schon an { $found }. Unserer käme dazu.
azworkspace-conflict-address = { $name } zeigt schon auf { $found }. Unserer käme dazu.
azworkspace-conflict-dkim = { $name } hat schon einen anderen Schlüssel: { $found }. Unserer ist { $wanted }.
azworkspace-conflict-spf = { $name } hat schon einen SPF-Eintrag: { $found }. Der Anbieter fügt unseren dort ein.
azworkspace-conflict-alias = { $name } zeigt schon auf { $found }. Mailprogramme suchen dort ihre Einstellungen, und unserer würde ihn ersetzen.
azworkspace-conflict-service = { $name } hat schon einen Diensteintrag: { $found }. Unserer ist { $wanted }.
azworkspace-dc-variables-missing = Für die DNS-Einträge fehlt etwas: { $what }.
azworkspace-dc-why-no-provider = Der DNS-Anbieter dieser Domain wurde nicht gefunden.
azworkspace-dc-why-unreadable = Der Anbieter hat nicht gesagt, wie DNS-Einträge hinzuzufügen sind.
azworkspace-dc-why-no-sync = Dieser Anbieter fügt DNS-Einträge nicht per Klick hinzu.
azworkspace-dc-why-no-template = Dieser Anbieter kennt unsere DNS-Einträge noch nicht.
azworkspace-dc-why-unchecked = Es ließ sich nicht prüfen, ob dieser Anbieter unsere DNS-Einträge kennt.
azworkspace-dc-why-no-signer = Die Signatur für den Link ist noch nicht verfügbar.

## Probleme des Verwaltungskerns: Schlüssel und die Verbindung zu einem Server
azworkspace-ssh-key-invalid = Kein gültiger privater Schlüssel.
azworkspace-ssh-key-is-public = Das ist ein öffentlicher Schlüssel. Wählen Sie den privaten.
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
azworkspace-check-service-stopped = { $state ->
    [failed] Der Mailserver ist mit einem Fehler ausgefallen.
    [activating] Der Mailserver startet gerade.
   *[other] Der Mailserver läuft nicht.
 }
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
azworkspace-install-step-host-check = Server prüfen
azworkspace-install-step-download = Mailserver herunterladen
azworkspace-install-step-service = Dienst einrichten
azworkspace-install-step-configure = Domain und Mail-Ports einrichten
azworkspace-install-step-firewall = Mail-Ports öffnen
azworkspace-install-step-verify = Mailserver testen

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
azworkspace-groups-act-create = Untergruppe erstellen
azworkspace-groups-act-rename = Gruppe umbenennen
azworkspace-groups-act-move = Gruppe verschieben
azworkspace-groups-act-archive = Gruppe archivieren oder wiederherstellen
azworkspace-groups-act-delete = Leere Gruppe löschen
azworkspace-groups-act-add = Person hinzufügen
azworkspace-groups-act-remove = Person entfernen
azworkspace-groups-act-role = Admins und Inhaber bestimmen
azworkspace-groups-act-policy = Regeln strenger machen
azworkspace-groups-rule-devices = Geräte pro Person
azworkspace-groups-rule-signin = Dauer einer Anmeldung
azworkspace-groups-rule-approval = Freigabe neuer Geräte
azworkspace-groups-rule-sso = Single Sign-on
azworkspace-groups-rule-passkey = Wiederherstellung mit Passkey
azworkspace-groups-rule-audit = Prüfprotokoll
azworkspace-groups-rule-browser = Geräte im Browser
azworkspace-groups-rule-sharing = Teilen nach außen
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
azworkspace-groups-value-approval-quorum = Eigenes Gerät oder zwei Admins
azworkspace-groups-value-approval-self = Nur eigenes Gerät
azworkspace-groups-value-audit-none = Nur Admin-Änderungen
azworkspace-groups-value-audit-admin = Aktionen der Admins
azworkspace-groups-value-audit-summary = Zusammenfassung der Zugriffe
azworkspace-groups-value-audit-full = Jeder Zugriff
azworkspace-groups-value-sharing-allowed = Erlaubt
azworkspace-groups-value-sharing-inside = Nur im Arbeitsbereich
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
azworkspace-groups-move-loosens = Der Umzug würde die Regeln einer Untergruppe lockern. Das muss ein Admin des Arbeitsbereichs tun.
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
azworkspace-install-blocked = Die Installation kann nicht beginnen. Prüfen Sie zuerst „{ $why }“.
azworkspace-install-failed = Der Schritt "{ $step }" endete mit Code { $code }. { $detail }
azworkspace-install-checksum = Die Datei { $file } passt nicht zu ihrer Prüfsumme. Die Datei wurde nicht verwendet.
azworkspace-install-download = Die Datei { $file } ließ sich nicht herunterladen. Später erneut versuchen.
azworkspace-install-not-checked = Azlin hat die Version { $version } noch nicht geprüft und installiert sie nicht.
azworkspace-install-program-newer = Auf dem Server ist azdrive { $version }. Das ist neuer als das dieses AzWorkspace. Aktualisieren Sie zuerst AzWorkspace.
azworkspace-install-other-release = Die Dateien von Version { $version } auf dem Server wurden verändert. Azlin hat nichts darüber installiert.
azworkspace-install-tools-missing = Diese Programme fehlen auf dem Server und ließen sich nicht installieren: { $tools }.
azworkspace-install-recovery = Der Mailserver ist für seine Einrichtung nicht gestartet. Ins Protokoll des Servers sehen.
azworkspace-install-archive = Die heruntergeladene Datei enthielt den Mailserver nicht.
azworkspace-install-not-running = { $state ->
    [failed] Der Mailserver ist nach der Installation mit einem Fehler ausgefallen.
    [activating] Der Mailserver startet nach der Installation noch.
    [active] Der Mailserver läuft nach der Installation, antwortet aber noch nicht.
   *[other] Der Mailserver läuft nach der Installation nicht.
 }
azworkspace-install-no-keys = Der Server hat seine Signaturschlüssel noch nicht erzeugt. In einer Minute erneut versuchen.
azworkspace-mail-no-domain = Der Server kennt die Domain { $domain } nicht.
azworkspace-mail-failed = Die Adresse { $address } ließ sich nicht anlegen. { $detail }
azworkspace-check-reachable = Port { $port } ({ $name }) antwortet von diesem Computer aus.
azworkspace-check-unreachable = Port { $port } ({ $name }) antwortet von diesem Computer aus nicht. Ein Netzwerk kann ihn sperren. Das heißt nicht, dass der Server ausgefallen ist.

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
azworkspace-drift-action-apply = Ausführen
azworkspace-drift-action-put-back = Wiederherstellen
azworkspace-drift-action-keep = Behalten
azworkspace-drift-action-check-again = Erneut prüfen
# Die vier Schritte nach dem Mailserver; jeder sagt im letzten Satz, wie er rückgängig gemacht wird
azworkspace-install-step-deliver = Die Programme installieren, die E-Mails ins Laufwerk bringen. Die Programme werden nur installiert, nicht gestartet. Rückgängig: beide Dienste stoppen, beide Programme entfernen. Mail, die in ihrem Ordner wartet, bleibt.
azworkspace-install-step-names = Die DNS-Einträge der Domain hinzufügen. Rückgängig: die DNS-Einträge entfernen, die Azlin hinzugefügt hat. Die App listet sie auf.
azworkspace-install-step-drive = Den Server mit dem Laufwerk verbinden. Die beiden Dienste starten, sobald er seinen Upload-Schlüssel hat. Rückgängig: die Dienste stoppen und die Verbindung entfernen. Mail, die schon im Laufwerk ist, bleibt dort.
azworkspace-install-step-sync-rule = Die Regeln für den Mail-Sync schreiben: was gelöscht wird, nachdem es im Laufwerk ist, und wann. Rückgängig: die alten Regeln zurückschreiben.
azworkspace-deliver-binaries = Die Programmliste hat keine Datei von azlin-deliver und azdrive für die CPU { $target }.
azworkspace-deliver-binary-bad = Das Programm { $name } kann nicht installiert werden: Das Feld { $field } ist nicht gültig.
azworkspace-drive-link-bad = Die Verbindung zum Laufwerk kann nicht geschrieben werden: Das Feld { $field } ist nicht gültig.
azworkspace-rules-bad = Die Sync-Regeln können nicht geschrieben werden: Das Feld { $field } ist nicht gültig.
azworkspace-rules-delete-without-rule = Alte Mail kann nicht kopiert und dann gelöscht werden, wenn das Postfach nach dem Sync nicht löscht.
# Cloudflare
azworkspace-cf-url-refused = Die Adresse des Cloudflare-Dienstes ist nicht erlaubt. Erlaubt ist nur https.
azworkspace-cf-unreachable = Cloudflare ist nicht erreichbar.
azworkspace-cf-token-denied = Cloudflare hat das Token nicht angenommen (Code { $code }). Es braucht die Berechtigungen „Zone: Read“ und „DNS: Edit“ für diese Domain.
azworkspace-cf-token-inactive = Das Token ist nicht aktiv. Cloudflare sagt: { $status }.
azworkspace-cf-error = Cloudflare hat mit einem Fehler geantwortet ({ $code }): { $message }
azworkspace-cf-rate-limited = Cloudflare bittet, { $seconds } Sekunden bis zum nächsten Aufruf zu warten.
azworkspace-cf-answer-unreadable = Die Antwort von Cloudflare konnte nicht gelesen werden (Status { $status }).
azworkspace-cf-too-many = Die Domain hat mehr als { $max } DNS-Einträge. So viele liest die App nicht.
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
azworkspace-view-names = DNS-Einträge
azworkspace-view-mailboxes = Postfächer
azworkspace-view-health = Zustand
azworkspace-view-apps = Apps
azworkspace-view-channel = Kanal
azworkspace-view-storage = Speicher
azworkspace-view-services = Konto
azworkspace-view-language = Sprache
azworkspace-sheet = Blatt
azworkspace-sheet-grip = Ziehen, um die Größe zu ändern
azworkspace-waiting = Öffnet sich danach: { $what }
azworkspace-dismiss = Ausblenden
azworkspace-keys-waiting = Die gespeicherten Schlüssel sind noch nicht gelesen. Sie werden gelesen, wenn Sie es möchten.
azworkspace-keys-read = Gespeicherte Schlüssel lesen
azworkspace-close = Schließen
azworkspace-cancel = Abbrechen
azworkspace-look = Ansehen
azworkspace-check-now = Jetzt prüfen
azworkspace-level-ok = In Ordnung
azworkspace-level-warn = Warnung
azworkspace-level-fail = Aktion erforderlich
azworkspace-busy-who = DNS-Anbieter wird gesucht
azworkspace-busy-names = DNS-Einträge werden geprüft
azworkspace-busy-link = Anbieter wird geöffnet
azworkspace-busy-key = Schlüssel wird vorbereitet
azworkspace-busy-server = Server wird geprüft
azworkspace-busy-pin = Fingerabdruck wird gespeichert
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
azworkspace-status-label = Hinweise
azworkspace-status-fine = Alles in Ordnung
azworkspace-status-look = { $count ->
    [one] 1 Hinweis
   *[other] { $count } Hinweise
}
azworkspace-overview-fine = Alles in Ordnung
azworkspace-overview-look = { $count ->
    [one] 1 Hinweis
   *[other] { $count } Hinweise
}
azworkspace-overview-checked = Server geprüft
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
azworkspace-tile-mail-trouble = Aktion erforderlich
azworkspace-tile-updates = { $count ->
    [one] Ein Update
   *[other] { $count } Updates
}
azworkspace-tile-updates-none = Auf dem neuesten Stand
azworkspace-mail-state-not-set = Mail ist noch nicht eingerichtet.
azworkspace-mail-state-setting-up = Mail wird eingerichtet
azworkspace-mail-state-works = Mail funktioniert
azworkspace-mail-state-trouble = Mail: Aktion erforderlich
azworkspace-line-no-mail-server = Die DNS-Einträge haben noch keinen Mailserver, auf den sie zeigen.
azworkspace-line-install-open = Der Mailserver ist noch nicht installiert.
azworkspace-line-dns-missing = { $count ->
    [one] Ein DNS-Eintrag fehlt oder ist falsch.
   *[other] { $count } DNS-Einträge fehlen oder sind falsch.
}
azworkspace-line-dns-waiting = { $count ->
    [one] Ein DNS-Eintrag ist noch nicht sichtbar. Das dauert ein paar Minuten.
   *[other] { $count } DNS-Einträge sind noch nicht sichtbar. Das dauert ein paar Minuten.
}
azworkspace-line-dns-advised = { $count ->
    [one] Ein weiterer DNS-Eintrag wird empfohlen.
   *[other] { $count } weitere DNS-Einträge werden empfohlen.
}
azworkspace-line-mailbox-open = Das Postfach { $address } gibt es noch nicht.
azworkspace-line-updates = { $count ->
    [one] Eine App hat ein Update.
   *[other] { $count } Apps haben ein Update.
}
azworkspace-fix-restart = Neu starten
azworkspace-fix-open-ports = Ports öffnen
azworkspace-fix-add-lines = DNS-Einträge hinzufügen
azworkspace-fix-certificate = Zertifikat holen
azworkspace-fix-install-again = Neu installieren

## Domains and their names
azworkspace-domains-none = Noch keine Domain
azworkspace-domain-add-title = Domain hinzufügen
azworkspace-domain-field = Domain
azworkspace-domain-placeholder = beispiel.de
azworkspace-domain-add = Hinzufügen
azworkspace-domain-at = DNS bei { $provider }
azworkspace-domain-no-provider = DNS-Anbieter unbekannt
azworkspace-domain-fine = Alle DNS-Einträge sind da
azworkspace-domain-look = { $count ->
    [one] Ein DNS-Eintrag stimmt nicht
   *[other] { $count } DNS-Einträge stimmen nicht
}
azworkspace-names-back = Zurück zu den Domains
azworkspace-names-no-lines = Fügen Sie zuerst einen Mailserver hinzu. Dann stehen die DNS-Einträge hier.
azworkspace-names-add-server = Server hinzufügen
azworkspace-who-title = DNS bei { $provider }
azworkspace-who-found = { $provider } kann die DNS-Einträge hinzufügen. Melden Sie sich dort an und genehmigen Sie sie.
azworkspace-who-at = Das DNS wird bei { $provider } verwaltet.
azworkspace-who-again = Erneut prüfen
azworkspace-connect-button = Weiter zu { $provider }
azworkspace-connect-title = { $provider }
azworkspace-connect-done = DNS-Einträge prüfen
azworkspace-connect-browser = Im Browser öffnen
azworkspace-checklist-title = DNS-Einträge beim Anbieter hinzufügen
azworkspace-col-name = Name
azworkspace-col-type = Art
azworkspace-col-should = Wert
azworkspace-col-state = Zustand
azworkspace-row-ok = Gefunden
azworkspace-row-waiting = Wartet
azworkspace-row-missing = Fehlt
azworkspace-row-optional = Optional
azworkspace-row-change = Falscher Wert
azworkspace-row-could-not-ask = Keine Antwort
azworkspace-row-found = Gefunden: { $value }
azworkspace-wrong-title = Falscher Wert für { $name }
azworkspace-wrong-text = Dieser DNS-Eintrag hat beim Anbieter einen anderen Wert.
azworkspace-wrong-now = Jetzt
azworkspace-wrong-after = Richtiger Wert
azworkspace-wrong-copy = Neuen DNS-Eintrag kopieren
azworkspace-dc-signer-unreachable = Der Signaturdienst hat nicht geantwortet.

## The page for a domain you manage yourself
azworkspace-adv-title = DNS-Einträge beim Anbieter hinzufügen
azworkspace-adv-enter = Ich verwalte mein DNS selbst
azworkspace-adv-back = Zurück zum Anbieter
azworkspace-adv-servers = Nameserver: { $servers }
azworkspace-adv-table = Tabelle
azworkspace-adv-zone = Zonendatei
azworkspace-adv-ask = Abfragen bei
azworkspace-adv-ask-zone = Nameserver der Domain
azworkspace-adv-ask-public = Öffentlicher DNS-Server
azworkspace-adv-ask-one = Anderer Nameserver
azworkspace-adv-one-label = Nameserver
azworkspace-adv-one-placeholder = ns1.beispiel.de
azworkspace-adv-copy-all = Alle kopieren
azworkspace-adv-copy-zone = Zonendatei kopieren
azworkspace-adv-copy-again = Noch einmal kopieren
azworkspace-adv-save = Als Datei speichern
azworkspace-adv-saved = Gespeichert in { $path }
azworkspace-save-failed = Die Datei ließ sich nicht nach { $path } schreiben.
azworkspace-save-no-dialog = Der Dialog zum Speichern hat sich nicht geöffnet: { $why }
azworkspace-save-elsewhere = Die Datei lässt sich nur auf diesem Computer speichern. Wählen Sie einen anderen Ordner.
azworkspace-adv-check = Jetzt prüfen
azworkspace-adv-copied = In die Zwischenablage kopiert.
azworkspace-adv-sheet-lines = DNS-Einträge
azworkspace-adv-sheet-zone = Zonendatei
azworkspace-adv-last-look = Zuletzt geprüft: { $ago }
azworkspace-adv-answered = { $server } hat geantwortet
azworkspace-adv-silent = { $server } hat nicht geantwortet

## Servers, keys and the code of a server
azworkspace-servers-none = Noch kein Server
azworkspace-server-add = Server hinzufügen
azworkspace-server-add-title = Server hinzufügen
azworkspace-server-name = Name
azworkspace-server-name-placeholder = Mein Mailserver
azworkspace-server-find = Dieses Netzwerk durchsuchen
azworkspace-server-find-none = Kein Server hat geantwortet. Ein Server antwortet, wenn azci darauf läuft und seine Firewall den UDP-Port 47317 durchlässt.
azworkspace-server-find-take = Übernehmen
azworkspace-busy-server-find = Netzwerk wird durchsucht
azworkspace-server-host = Adresse
azworkspace-server-host-placeholder = 203.0.113.10
azworkspace-server-user = Benutzername
azworkspace-server-user-placeholder = root
azworkspace-server-port = Port
azworkspace-server-port-placeholder = 22
azworkspace-server-connect = Verbinden
azworkspace-server-remove = Aus der Liste entfernen
azworkspace-server-installed = Installiert
azworkspace-server-health = Zustand
azworkspace-server-works = Funktioniert
azworkspace-server-look = { $count ->
    [one] 1 Warnung
   *[other] { $count } Warnungen
 }
azworkspace-server-trouble = Aktion erforderlich
azworkspace-server-not-looked = Noch nicht geprüft
azworkspace-server-needs-key = Erstellen Sie zuerst einen Schlüssel oder fügen Sie einen ein.
azworkspace-server-key-share = Schlüssel für Ihren Hoster
azworkspace-server-key-kept = Schlüssel gespeichert (Fingerabdruck: { $fingerprint }).
azworkspace-server-key-empty = Zuerst den Schlüssel einfügen.
azworkspace-key-make = Schlüssel erstellen
azworkspace-key-paste = Eigenen Schlüssel verwenden
azworkspace-key-title = Eigener Schlüssel
azworkspace-key-paste-label = Privater Schlüssel
azworkspace-key-paste-placeholder = -----BEGIN OPENSSH PRIVATE KEY-----
azworkspace-key-use = Diesen Schlüssel verwenden
azworkspace-key-copy = Schlüssel kopieren
azworkspace-key-line = { $label } ({ $algorithm })
azworkspace-keys-none = Noch kein Schlüssel
azworkspace-hostkey-title = Ist dies Ihr Server?
azworkspace-hostkey-ask = { $host } hat diesen Fingerabdruck. Vergleichen Sie ihn mit dem auf der Seite Ihres Hosters.
azworkspace-hostkey-note = Brechen Sie ab, wenn sie sich unterscheiden.
azworkspace-hostkey-yes = Ja, das ist mein Server
azworkspace-hostkey-no = Nein, abbrechen
azworkspace-hostkey-changed = Der Fingerabdruck von { $host } hat sich geändert. Machen Sie erst weiter, wenn Sie den Grund kennen.
azworkspace-password-title = Passwort für Postfach
azworkspace-password-for = Passwort von { $address }:
azworkspace-password-once = Es wird nur einmal gezeigt.
azworkspace-password-copy = Passwort kopieren
azworkspace-password-new-ask = Neues Passwort für { $address }? Jede Anmeldung mit dem alten endet.
azworkspace-password-new-all = Auch App-Passwörter, API-Schlüssel und Passkeys beenden
azworkspace-password-new-go = Passwort erstellen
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
azworkspace-password-not-stored = Die Mail-Sicherung von { $address } benutzt noch das alte Passwort. Erstellen Sie noch einmal ein neues.
azworkspace-password-notices-open = Alte Geräte bekommen vielleicht noch Hinweise auf neue E-Mails an { $address }. Erstellen Sie noch einmal ein neues Passwort.
azworkspace-password-programs-open = Als { $address } angemeldete Apps sind vielleicht noch offen. Erstellen Sie noch einmal ein neues Passwort.
azworkspace-password-keys-open = Das alte Passwort, App-Passwörter oder Schlüssel von { $address } gelten vielleicht noch. Erstellen Sie noch einmal ein neues Passwort.
azworkspace-password-rules-on = { $count ->
    [one] Eine Regel von { $address } ist noch an. Sie kann Mail woandershin senden.
   *[other] { $count } Regeln von { $address } sind noch an. Sie können Mail woandershin senden.
}
azworkspace-password-rules-unknown = Die Regeln von { $address } ließen sich nicht lesen. Sie können Mail woandershin senden.
azworkspace-password-unsure = Der Mailserver hat nicht geantwortet. Das alte Passwort von { $address } gilt vielleicht schon nicht mehr. Erstellen Sie noch einmal ein neues.
azworkspace-password-not-a-mailbox = { $address } ist auf dem Server eine Gruppe, kein Postfach.
azworkspace-password-wait = Es wird gerade ein anderes Passwort angelegt. Danach noch einmal versuchen.
azworkspace-activity-none = Noch ist nichts passiert
azworkspace-role-mail = Mail
azworkspace-role-pages = Websites
azworkspace-role-runner = Runner
azworkspace-role-owner = Inhaber
azworkspace-role-admin = Administrator
azworkspace-role-member = Mitglied
azworkspace-role-guest = Gast
azworkspace-step-done = Fertig
azworkspace-step-failed = Angehalten
azworkspace-step-next = Als Nächstes
azworkspace-step-later = Später
azworkspace-step-running = Läuft
azworkspace-step-pending = Wartet

## Mail
azworkspace-people-none = Noch niemand. Unten die erste Person hinzufügen.
azworkspace-person-add-title = Person hinzufügen
azworkspace-person-then-share = Die Person bekommt ein Postfach. Geben Sie den Arbeitsbereich auf der Seite Personen frei, damit sie ihn öffnen kann.
azworkspace-person-then-invite = Die Person bekommt ein Postfach. Laden Sie sie auf der Seite Personen ein, damit sie den Arbeitsbereich öffnen kann.
azworkspace-person-needs-domain = Fügen Sie zuerst eine Domain hinzu.
azworkspace-person-name = Name
azworkspace-person-name-placeholder = Anna Meyer
azworkspace-person-local = Adresse vor dem @
azworkspace-person-local-placeholder = anna
azworkspace-person-add = Hinzufügen
azworkspace-mailbox-yes = Postfach angelegt
azworkspace-mailbox-no = Postfach noch nicht angelegt
azworkspace-setup-install = Mailserver installieren
azworkspace-setup-names = DNS-Einträge hinzufügen
azworkspace-setup-certificate = Zertifikat holen
azworkspace-setup-address = Erstes Postfach erstellen

## Settings

## Graphs and alerts (the metrics of the administration core)
azworkspace-part-servers = Server
azworkspace-part-mail = Mail
azworkspace-part-drive = Mail-Sicherung
azworkspace-part-domains = Domains
azworkspace-part-pages = Websites
azworkspace-part-runners = Runner
azworkspace-part-storage = Speicher
azworkspace-part-workspace = Workspace
azworkspace-dash-overview = Übersicht
azworkspace-dash-servers = Server
azworkspace-dash-mail = Mail
azworkspace-dash-drive = Mail-Sicherung
azworkspace-dash-domains = Domains
azworkspace-dash-pages = Websites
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
azworkspace-metric-server-mem-used-pct = Arbeitsspeicher belegt
azworkspace-metric-server-mem-avail-bytes = Arbeitsspeicher verfügbar
azworkspace-metric-server-swap-used-pct = Auslagerung belegt
azworkspace-metric-server-disk-used-pct = Platte belegt
azworkspace-metric-server-disk-inodes-pct = Dateieinträge belegt
azworkspace-metric-server-net-rx-bytes = Netzwerk empfangen
azworkspace-metric-server-net-tx-bytes = Netzwerk gesendet
azworkspace-metric-server-uptime-seconds = Laufzeit
azworkspace-metric-server-reboot-needed = Neustart nötig
azworkspace-metric-server-units-failed = Ausgefallene Dienste
azworkspace-metric-server-unit-failed = Dienstprobleme
azworkspace-metric-server-journal-errors = Fehler im Protokoll
azworkspace-metric-server-reach-ms = Antwortzeit
azworkspace-metric-server-reach-down = Erreichbarkeit
azworkspace-metric-mail-queue-length = Mail-Warteschlange
azworkspace-metric-mail-port-closed = Geschlossene Mail-Ports
azworkspace-metric-mail-cert-days = Zertifikat: Tage übrig
azworkspace-metric-mail-dns-drift = Falsche DNS-Einträge
azworkspace-metric-mail-delivered-count = Mail im Speicher gesichert
azworkspace-metric-mail-failed-count = Fehlgeschlagene Mail
azworkspace-metric-mail-rep-rdns-failed = Reverse-DNS nicht bestätigt
azworkspace-metric-mail-rep-listed-count = Sperrlisten, die den Server nennen
azworkspace-metric-mail-rep-bounce-percent = Endgültig abgelehnte E-Mails
azworkspace-metric-mail-rep-dmarc-pass-percent = E-Mails, die DMARC bestehen
azworkspace-metric-drive-spool-bytes = Wartende Mail, Größe
azworkspace-metric-drive-spool-files = Wartende Mail, Dateien
azworkspace-metric-drive-unsynced-oldest-seconds = Alter der ältesten wartenden Datei
azworkspace-metric-drive-ack-age-seconds = Letzte Antwort des Speichers
azworkspace-metric-drive-storage-down = Verbindung zum Speicher
azworkspace-metric-drive-failed-files = Fehlgeschlagene Dateien
azworkspace-metric-domain-records-drift = Falsche DNS-Einträge
azworkspace-metric-domain-records-missing = Fehlende DNS-Einträge
azworkspace-metric-domain-expiry-days = Domain: Tage übrig
azworkspace-metric-domain-dns-ms = Dauer der DNS-Abfrage
azworkspace-metric-pages-down = Erreichbarkeit der Websites
azworkspace-metric-pages-cert-days = Website-Zertifikat: Tage übrig
azworkspace-metric-pages-requests-minute = Anfragen pro Minute
azworkspace-metric-pages-response-ms = Antwortzeit der Websites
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
azworkspace-alert-inodes-90-name = Über 90 % der Dateieinträge belegt
azworkspace-alert-mem-90 = { $server } nutzt { $value } seines Speichers.
azworkspace-alert-mem-90-name = Arbeitsspeicher zu mehr als 90 % belegt
azworkspace-alert-cpu-90 = { $server } ist seit einiger Zeit ausgelastet: { $value } des Prozessors.
azworkspace-alert-cpu-90-name = Prozessor über 90 %
azworkspace-alert-unit-failed = Der Dienst { $unit } auf { $server } ist ausgefallen.
azworkspace-alert-unit-failed-name = Dienst ausgefallen
azworkspace-alert-reboot-needed = { $server } braucht einen Neustart, um ein Update abzuschließen.
azworkspace-alert-reboot-needed-name = Neustart nötig
azworkspace-alert-cert-14 = Das Zertifikat von { $server } läuft in { $value } ab.
azworkspace-alert-cert-14-name = Zertifikat läuft in unter 14 Tagen ab
azworkspace-alert-cert-3 = Das Zertifikat von { $server } läuft sehr bald ab, in { $value }.
azworkspace-alert-cert-3-name = Zertifikat läuft in unter 3 Tagen ab
azworkspace-alert-queue-growing = Die Mail-Warteschlange von { $server } wächst weiter. Jetzt warten { $value } Nachrichten.
azworkspace-alert-queue-growing-name = Mail-Warteschlange wächst
azworkspace-alert-port-closed-server = Auf Port { $port } von { $server } lauscht kein Dienst.
azworkspace-alert-port-closed-server-name = Mail-Port auf dem Server geschlossen
azworkspace-alert-port-closed-app = Port { $port } von { $server } ist von diesem Computer aus nicht erreichbar.
azworkspace-alert-port-closed-app-name = Mail-Port von hier nicht erreichbar
azworkspace-alert-sync-lag-1h = Mail auf { $server } wartet seit { $value } darauf, in den Speicher zu kommen.
azworkspace-alert-sync-lag-1h-name = Mail-Sicherung über eine Stunde im Rückstand
azworkspace-alert-sync-lag-1d = Mail auf { $server } erreicht den Speicher nicht. Die älteste wartet seit { $value }.
azworkspace-alert-sync-lag-1d-name = Mail-Sicherung über einen Tag im Rückstand
azworkspace-alert-storage-waiting = { $server } wartet auf den Speicher.
azworkspace-alert-storage-waiting-name = Server wartet auf den Speicher
azworkspace-alert-storage-down = { $server } erreicht den Speicher nicht.
azworkspace-alert-storage-down-name = Speicher vom Server nicht erreichbar
azworkspace-alert-failed-files = Einige Dateien auf { $server } konnten nicht im Speicher gesichert werden: { $value }.
azworkspace-alert-failed-files-name = Dateien nicht im Speicher gesichert
azworkspace-alert-drift = Der DNS-Eintrag { $check } von { $domain } ist falsch.
azworkspace-alert-drift-name = Falscher DNS-Eintrag
azworkspace-alert-drift-required = Der DNS-Eintrag { $check } von { $domain } fehlt oder ist falsch.
azworkspace-alert-drift-required-name = Nötiger DNS-Eintrag fehlt oder ist falsch
azworkspace-alert-domain-expiry-30 = { $domain } läuft in { $value } ab. Bald verlängern.
azworkspace-alert-domain-expiry-30-name = Domain läuft in unter 30 Tagen ab
azworkspace-alert-domain-expiry-7 = { $domain } läuft sehr bald ab, in { $value }. Jetzt verlängern.
azworkspace-alert-domain-expiry-7-name = Domain läuft in unter 7 Tagen ab
azworkspace-alert-pages-down = Die Website { $page } antwortet nicht.
azworkspace-alert-pages-down-name = Website antwortet nicht
azworkspace-alert-runner-offline = Der Runner { $runner } ist offline.
azworkspace-alert-runner-offline-name = Runner offline
azworkspace-alert-custom = { $name }: { $value }. Die Grenze ist { $limit }.
azworkspace-gap-app-only-queue = Die Mail-Warteschlange wird nur gelesen, solange diese App geöffnet ist.
azworkspace-gap-app-only-certificate = Das Zertifikat wird nur gelesen, solange diese App geöffnet ist.
azworkspace-gap-app-only-ports-outside = Die Mail-Ports werden von diesem Computer aus nur geprüft, solange diese App geöffnet ist.
azworkspace-gap-app-only-storage = Die Verbindung zum Speicher wird nur angesehen, solange diese App geöffnet ist.
azworkspace-gap-dns = Das DNS von { $domain } hat nicht geantwortet.
azworkspace-gap-domain-expiry = Das Ablaufdatum von { $domain } ist nicht bekannt.
azworkspace-gap-drive-deliver = Der Stand der Mail-Sicherung konnte nicht gelesen werden.
azworkspace-gap-drive-missing = Das Programm für die Mail-Sicherung ist nicht auf diesem Server.
azworkspace-gap-drive-upload = Das Hochladen in den Speicher konnte nicht gelesen werden.
azworkspace-gap-mail-cert = Das Ende des Zertifikats konnte nicht gelesen werden.
azworkspace-gap-mail-host = Auf diesem Server ist kein Mailserver eingerichtet.
azworkspace-gap-mail-queue = Die Mail-Warteschlange konnte nicht gelesen werden.
azworkspace-gap-pages-none = Es sind noch keine Websites eingerichtet.
azworkspace-gap-runners-none = Es sind noch keine Runner eingerichtet.
azworkspace-gap-storage-none = Diese App kann das Speicherkonto noch nicht lesen.
azworkspace-gap-sampler-missing = Das Verlaufsprogramm ist nicht auf diesem Server. Der Verlauf wird nur gespeichert, solange diese App geöffnet ist.
azworkspace-gap-sampler-old = Das Verlaufsprogramm auf diesem Server ist zu alt. Der Verlauf wird nur gespeichert, solange diese App geöffnet ist.
azworkspace-gap-sampler-none = Noch keine Werte vom Server. Der Verlauf wird nur aufgezeichnet, solange diese App geöffnet ist.
azworkspace-gap-sampler-stale = Der Server zeichnet nicht mehr auf. Der Verlauf wird nur aufgezeichnet, solange diese App geöffnet ist.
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
azworkspace-monitor-limit-title = Titel zu lang: höchstens { $max } Zeichen
azworkspace-monitor-metric-invalid = Das ist nicht der Name einer Messgröße.
azworkspace-monitor-no-dashboard = Dieses Dashboard gibt es nicht.
azworkspace-monitor-no-panel = Dieses Panel gibt es nicht.
azworkspace-monitor-shipped = Ein Dashboard, das mit der App kommt, lässt sich nicht ändern. Zuerst duplizieren.
azworkspace-monitor-title-empty = Titel eingeben
azworkspace-monitor-limit-rules = Höchstens { $max } eigene Regeln möglich.
azworkspace-monitor-no-rule = Diese Regel gibt es nicht, oder sie gehört zur App.
azworkspace-monitor-rule-counter = Dieser Wert wächst nur. Eine Regel kann fragen, um wie viel er steigt.
azworkspace-monitor-rule-filter = Der Filter nennt ein Merkmal, das kein Messwert haben kann.
azworkspace-monitor-rule-long = Die Minutenwerte werden nicht so lange behalten. Höchstens { $hours } Stunden.
azworkspace-monitor-rule-state = Wählen Sie „Warnung“ oder „Aktion erforderlich“.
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
azworkspace-graphs-refresh = Aktualisieren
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
azworkspace-graphs-editor-add = Panel hinzufügen
azworkspace-graphs-editor-edit = Panel bearbeiten
azworkspace-graphs-field-title = Titel
azworkspace-graphs-field-metric = Anzuzeigender Wert
azworkspace-graphs-field-kind = Art des Diagramms
azworkspace-graphs-field-agg = Wie Werte zusammengefasst werden
azworkspace-graphs-field-by = Linien
azworkspace-graphs-field-warn = Warnung bei
azworkspace-graphs-field-fail = Aktion erforderlich bei
azworkspace-graphs-field-direction = Warnen, wenn der Wert
azworkspace-graphs-limit-above = über dem Grenzwert liegt
azworkspace-graphs-limit-below = unter dem Grenzwert liegt
azworkspace-graphs-limit-above-name = { $level }: über { $value }
azworkspace-graphs-limit-below-name = { $level }: unter { $value }
azworkspace-graphs-by-every = Eine Linie je Reihe
azworkspace-graphs-by-one = Eine Linie für alle
azworkspace-graphs-by-label = Linie je { $label }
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
azworkspace-monitor-install = Verlauf auf Server aufzeichnen
azworkspace-monitor-installing = Verlauf wird eingerichtet
azworkspace-monitor-installed = Der Server zeichnet den Verlauf jede Minute auf, auch wenn diese App geschlossen ist.
azworkspace-monitor-install-needs-key = Fügen Sie zuerst einen Schlüssel hinzu und bestätigen Sie den Fingerabdruck des Servers.
azworkspace-monitor-install-no-program = Das Sicherungsprogramm ist noch nicht auf diesem Server. Richten Sie zuerst die Mail-Sicherung ein.
azworkspace-monitor-install-old-program = Das Programm auf diesem Server ist für den Verlauf zu alt. Zuerst aktualisieren.
azworkspace-monitor-install-failed = Der Verlauf ließ sich auf dem Server nicht einrichten (Code { $code }).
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
azworkspace-alerts-silence-hour = 1 Stunde stummschalten
azworkspace-alerts-silence-day = 1 Tag stummschalten
azworkspace-alerts-silences = Stumm geschaltet
azworkspace-alerts-silence-line = { $rule } ist stumm geschaltet bis { $until }.
azworkspace-alerts-every-rule = Jede Regel
azworkspace-alerts-unsilence = Stummschaltung aufheben
azworkspace-alerts-rules = Regeln
azworkspace-alerts-turn-off = Ausschalten
azworkspace-alerts-turn-on = Einschalten
azworkspace-alerts-look = Warnungen
azworkspace-alerts-broken = Aktion erforderlich
azworkspace-alerts-history = Verlauf
azworkspace-alerts-history-none = Es hat sich noch nichts gemeldet.
azworkspace-alerts-did-fire = hat sich gemeldet
azworkspace-alerts-did-resolve = behoben
azworkspace-alerts-did-ack = wurde als gesehen markiert
azworkspace-alerts-did-silence = wurde stumm geschaltet

## E-Mail mit eigener Domain
azworkspace-email-step-domain = Domain
azworkspace-email-step-server = Server
azworkspace-email-step-install = Mailserver
azworkspace-email-step-records = DNS-Einträge
azworkspace-email-step-mailbox = Erstes Postfach
azworkspace-email-step-done = Fertig
azworkspace-email-look-up = Nachsehen
azworkspace-email-quick-running = Schaue nach…
azworkspace-email-domain-empty = Geben Sie zuerst Ihre Domain ein.
azworkspace-email-company = DNS-Anbieter
azworkspace-email-server-none = Ihre Mails brauchen einen Server, der immer läuft.
azworkspace-email-install-needs-server = Fügen Sie zuerst einen Server hinzu.
azworkspace-email-install-open = Lassen Sie dieses Fenster offen.
azworkspace-email-records-wait = Warten auf die DNS-Einträge
azworkspace-email-address = Adresse
azworkspace-email-address-placeholder = anna
azworkspace-email-address-empty = Geben Sie zuerst die Adresse ein.
azworkspace-email-done = Mail für { $domain } ist auf dem Server eingerichtet.
azworkspace-email-signin-title = Mit Mail-App anmelden
azworkspace-email-signin-user = Benutzername
azworkspace-email-signin-server = Mailserver
azworkspace-email-signin-imap = Port für eingehende Mails (IMAP)
azworkspace-email-signin-smtp = Port für ausgehende Mails (SMTP)
azworkspace-email-signin-password = Passwort verloren? Legen Sie unter Mail ein neues an.
azworkspace-busy-install = Mailserver wird installiert
azworkspace-busy-health = Mailserver wird geprüft
azworkspace-health-not-looked = Noch nicht geprüft
azworkspace-health-looked = Zuletzt geprüft: { $ago }
azworkspace-health-state-done = In Ordnung
azworkspace-health-state-kept = Anders, und so behalten
azworkspace-health-state-needed = Noch nicht erledigt
azworkspace-health-state-differs = Weicht ab
# Wer verwaltet Ihre Domain (Voreinstellungen)
azworkspace-choice-native-reason = Alles bleibt direkt in dieser App.
azworkspace-choice-no-domain = Ich habe noch keine Domain
azworkspace-choice-do-not-know = Ich weiß es nicht
azworkspace-choice-manage-myself = Ich verwalte mein DNS selbst
azworkspace-preset-cloudflare-where = DNS, Einträge, Eintrag hinzufügen.
azworkspace-preset-cloudflare-trap = Mail-Einträge müssen „Nur DNS“ sein. Lassen Sie die orange Wolke dafür aus.
azworkspace-preset-godaddy-where = Domain Portfolio, die Domain, DNS, Add New Record.
azworkspace-preset-godaddy-trap = Eine Domain mit Domain Protection verlangt weitere Identitätsprüfungen, bevor sie sich ändern lässt.
azworkspace-preset-namecheap-where = Domain List, Manage, Advanced DNS.
azworkspace-preset-namecheap-trap = Der MX-Eintrag steht unter „Mail Settings“ und braucht „Custom MX“. Email Forwarding sperrt ihn.
azworkspace-preset-porkbun-where = Domain Management, Details, DNS Records.
azworkspace-preset-porkbun-trap = Die Park-Einträge (ALIAS und „*“ auf pixie.porkbun.com) blockieren neue DNS-Einträge. Löschen Sie sie zuerst.
azworkspace-preset-gandi-where = Die Domain, DNS Records, Add.
azworkspace-preset-gandi-trap = Die kürzeste Lebensdauer (TTL) ist 300 Sekunden.
azworkspace-preset-ionos-where = Domains & SSL, das Zahnrad, DNS, Eintrag hinzufügen.
azworkspace-preset-ionos-trap = IONOS kann auf einem virtuellen Server den Mail-Port 25 sperren.
azworkspace-preset-hetzner-where = Console, das Projekt, DNS, die Zone, Hinzufügen.
azworkspace-preset-hetzner-trap = Bei neuen Konten sind auf Cloud-Servern die Mail-Ports 25 und 465 geschlossen. Ein Mail-Ziel mit einem Punkt beenden.
azworkspace-preset-ovh-where = Web Cloud, Domainnamen, die DNS-Zone, Eintrag hinzufügen.
azworkspace-preset-ovh-trap = Auf Servern der Public Cloud kann der Mail-Port 25 geschlossen sein.
azworkspace-preset-squarespace-where = Domains, die Domain, DNS, der Stift. Das gilt auch für Domains, die von Google Domains kamen.
azworkspace-preset-squarespace-trap = Änderungen brauchen 24 bis 48 Stunden. Ändern Sie die Login-E-Mail, bevor Sie den alten MX-Eintrag löschen.
azworkspace-preset-strato-where = Kunden-Login, Domains, Domainverwaltung, das Zahnrad, DNS.
azworkspace-preset-strato-trap = Der MX-Eintrag braucht „Eigener Mailserver“. Sein Ziel braucht einen Punkt am Ende und einen eigenen A-Eintrag.
azworkspace-preset-inwx-where = Öffnen Sie bei INWX die DNS-Seite der Domain und fügen Sie die DNS-Einträge dort hinzu.
azworkspace-preset-hostinger-where = Domain portfolio, Manage, DNS.
azworkspace-preset-hostinger-trap = Der Zonen-Editor funktioniert nur, wenn die Domain die Nameserver von Hostinger nutzt.
azworkspace-preset-epik-where = Die Domain, Manage, DNS-Einträge, Eintrag hinzufügen.
# Was die App über eine Domain herausfindet
azworkspace-facts-same = Die Domain liegt bei { $host }.
azworkspace-facts-both = Ihre Domain ist bei { $seller } registriert. Das DNS liegt bei { $host }.
azworkspace-facts-host-only = Das DNS der Domain liegt bei { $host }.
azworkspace-facts-unknown-with-seller = Ihre Domain ist bei { $seller } registriert. Nameserver: { $servers } (unbekannter DNS-Anbieter).
azworkspace-facts-unknown = Nameserver dieser Domain: { $servers } (unbekannter DNS-Anbieter).
azworkspace-facts-seller-only = Ihre Domain ist bei { $seller } registriert. Der DNS-Anbieter wurde nicht gefunden.
azworkspace-facts-nothing = Für { $domain } haben wir keine Nameserver gefunden. Ist der Name richtig geschrieben?
azworkspace-avail-taken = { $name } ist vergeben
azworkspace-avail-free = { $name } scheint frei zu sein. Verfügbarkeit und Preis bestätigt der Anbieter.
azworkspace-avail-cannot-tell = Verfügbarkeit von { $name } nicht prüfbar. Direkt beim Anbieter nachsehen.
azworkspace-avail-leaving = Die Registry meldet, dass dieser Name gesperrt ist oder bald gelöscht wird.
azworkspace-avail-no-service = Für diese Endung gibt es keine öffentliche Abfrage. Sehen Sie beim Registrar nach.
azworkspace-wait-ask-yours = { $domain } wurde { $year } registriert. Gehört diese Domain Ihnen?
azworkspace-wait-ask-yours-no-year = { $domain } wurde bereits früher registriert. Gehört diese Domain Ihnen?
azworkspace-wait-registered-no-dns = { $domain } ist registriert. Die Nameserver sind noch nicht da.
azworkspace-wait-not-yet = { $domain } ist noch nicht registriert.
azworkspace-wait-appeared-at = Die Domain liegt jetzt bei { $host }. Mit { $host } weitermachen?
azworkspace-wait-appeared-unknown = Ihre Domain nutzt jetzt die Nameserver { $servers }. Wir kennen diesen Anbieter nicht. Kopieren Sie die DNS-Einträge von Hand.
azworkspace-rdap-url-refused = Die Adresse des Registry-Dienstes ist nicht erlaubt. Erlaubt ist nur https.
azworkspace-rdap-unreachable = Der Registry-Dienst ist nicht erreichbar.
azworkspace-rdap-rate-limited = Der Registry-Dienst bittet, { $seconds } Sekunden zu warten.
azworkspace-rdap-status = Der Registry-Dienst hat mit dem Status { $status } geantwortet.
azworkspace-rdap-answer-unreadable = Die Antwort des Registry-Dienstes konnte nicht gelesen werden.
azworkspace-rdap-bootstrap-unreadable = Die Liste der Registry-Dienste konnte nicht gelesen werden.
# Erweitert: Ich verwalte mein DNS selbst
azworkspace-adv-state-waiting = Noch nicht geprüft
azworkspace-adv-state-found = Richtig
azworkspace-adv-state-missing = Fehlt
azworkspace-adv-state-wrong = Anderer Wert: { $found }
azworkspace-adv-state-could-not-ask = Keine Antwort
azworkspace-adv-state-needs-change = Falscher Wert
azworkspace-adv-ptr-set-at-server-company = Wird beim Hoster gesetzt
azworkspace-adv-ptr-wrong = Beim Hoster steht ein anderer Name: { $found }
azworkspace-adv-summary = { $found } von { $total } DNS-Einträgen sind richtig
azworkspace-adv-zone-hint = Die Seriennummer der Zone erhöhen und sie neu laden.
azworkspace-adv-servers-capped = Es werden höchstens { $max } Server benutzt.
azworkspace-adv-server-invalid = „{ $text }“ ist nicht die Adresse eines Nameservers.
azworkspace-zone-no-servers = Die Domain { $zone } hat keinen Nameserver, den wir abfragen können.
azworkspace-zone-not-delegated = Die Domain { $zone } ist noch nicht mit ihren Nameservern verbunden. Geben Sie einen Server mit seiner Adresse an.
azworkspace-zone-server-no-address = Der Nameserver { $host } hat keine Adresse.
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
azworkspace-path-why-own-servers = Die Domain nutzt eigene Nameserver.
azworkspace-path-own = Kopieren Sie { $count } DNS-Einträge auf Ihre eigenen Nameserver. Azlin prüft jeden.
azworkspace-path-native = Azlin ändert die DNS-Einträge bei { $provider } mit Ihrem Token.
azworkspace-path-one-click = { $provider } zeigt die DNS-Einträge und bittet Sie um Freigabe.
azworkspace-path-calm = Kopieren Sie { $count } DNS-Einträge zu { $provider }. Azlin prüft jeden.
azworkspace-path-calm-unknown = Kopieren Sie { $count } DNS-Einträge zu Ihrem DNS-Anbieter. Azlin prüft jeden.
azworkspace-copy-name = Namen kopieren
azworkspace-copy-value = Wert kopieren
azworkspace-adv-copy-line = DNS-Eintrag kopieren
azworkspace-adv-check-title = Jetzt prüfen
azworkspace-adv-server-found = { $server }: { $found } von { $total } DNS-Einträgen sind richtig
azworkspace-adv-not-green = Noch nicht richtig
azworkspace-adv-check-again = Erneut prüfen
azworkspace-adv-back-to-lines = Zurück zu den DNS-Einträgen
# Seite 4: wer sich um Ihre Domain kümmert, ein gewünschter Name, das Warten darauf
azworkspace-pick-native-next = Weiter: das Konto bei { $host } verbinden.
azworkspace-pick-rows-next = Weiter: die DNS-Einträge bei { $host } hinzufügen. Azlin prüft jeden.
azworkspace-pick-advanced-next = Weiter: die DNS-Einträge selbst hinzufügen. Azlin prüft jeden.
azworkspace-pick-show-lines = DNS-Einträge zeigen
azworkspace-pick-need-name = Kaufen Sie zuerst eine Domain. Azlin wartet hier darauf.
azworkspace-pick-need-wait = Azlin wartet auf Ihre Domain.
azworkspace-name-title = Neue Domain
azworkspace-name-field = Wunschdomain
azworkspace-name-placeholder = meine-post.org
azworkspace-name-check = Prüfen
azworkspace-name-empty = Zuerst einen Namen eingeben.
azworkspace-name-looks-free = Sieht frei aus
azworkspace-name-taken = Vergeben
azworkspace-name-cannot-tell = Unklar
azworkspace-name-buy-title = Woanders kaufen
azworkspace-name-copy = Domain kopieren
azworkspace-name-bought = Domain gekauft
azworkspace-wait-title = Warten auf { $name }
azworkspace-wait-look = Jetzt prüfen
azworkspace-wait-yes = Ja, sie gehört mir
azworkspace-wait-no = Nein, sie gehört mir nicht
# Die Einträge bei Cloudflare, geschrieben mit einem Schlüssel, den der Benutzer einfügt
azworkspace-cf-title = DNS-Einträge bei { $host } hinzufügen
azworkspace-cf-where = Bei Cloudflare: My Profile, API Tokens, Create Token, Vorlage „Edit zone DNS“, nur diese Domain.
azworkspace-cf-key = Cloudflare-Token
azworkspace-cf-key-placeholder = Hier einfügen
azworkspace-cf-token-shape = Das ist kein Token. Kopieren Sie es noch einmal von Cloudflare, ohne Leerzeichen.
azworkspace-cf-check = Zugang prüfen
azworkspace-cf-write = DNS-Einträge hinzufügen
azworkspace-cf-no-company = Der DNS-Anbieter von { $domain } ist nicht bekannt.
azworkspace-cf-need-check = Zuerst Zugang prüfen
azworkspace-cf-forget = Token vergessen
azworkspace-cf-parts = In dieser Reihenfolge, mit einem Leerzeichen dazwischen: { $names }
azworkspace-cf-ready = Der Zugang funktioniert. { $domain } ist im Cloudflare-Konto { $account }. { $count } DNS-Einträge werden hinzugefügt.
azworkspace-cf-ready-plain = Der Zugang funktioniert. { $domain } liegt bei { $host }. { $count } DNS-Einträge werden hinzugefügt.
azworkspace-cf-done = { $created } DNS-Einträge hinzugefügt, { $kept } waren schon richtig.
azworkspace-cf-replaced = { $count } vorhandene DNS-Einträge wurden ersetzt: { $names }
azworkspace-cf-conflicts = { $count ->
    [one] Ein vorhandener DNS-Eintrag hat einen anderen Wert und wurde nicht geändert: { $names }
   *[other] { $count } vorhandene DNS-Einträge haben andere Werte und wurden nicht geändert: { $names }
}
azworkspace-cf-replace = DNS-Einträge ersetzen
azworkspace-cf-replace-note = Die vorhandenen DNS-Einträge werden gelöscht.
azworkspace-busy-cf = Cloudflare wird gefragt
azworkspace-busy-company = { $host } wird gefragt

## Der Reiter Versionen der Server (nur lesen)
azworkspace-view-versions = Versionen
azworkspace-ago-days = { $count ->
    [one] vor einem Tag
   *[other] vor { $count } Tagen
}
azworkspace-versions-mail = Mailserver (Stalwart)
azworkspace-versions-sync = Sicherungsprogramm (azdrive)
azworkspace-versions-system = Betriebssystem
azworkspace-versions-cert = Zertifikat
azworkspace-versions-released = Erschienen { $date }
azworkspace-versions-changed = Versionshinweise
azworkspace-versions-read-first = Lesen Sie zuerst die Versionshinweise: Diese Version braucht vielleicht eine Migration.
azworkspace-versions-last-checked = Zuletzt geprüft: { $ago }
azworkspace-versions-never = Nach der neuesten Version wurde noch nicht gesucht.
azworkspace-versions-not-looked = Noch nicht geprüft. Drücken Sie „Jetzt prüfen“.
azworkspace-versions-facts-failed = Wir konnten die Versionen auf dem Server nicht lesen.
azworkspace-versions-command = Führen Sie das auf dem Server aus:
azworkspace-versions-no-key = Dieser Server hat noch keinen Schlüssel.
azworkspace-busy-versions = Versionen werden gelesen

## Postfächer, Korrekturen und das Zertifikat
azworkspace-busy-mailbox = Postfach wird erstellt
azworkspace-busy-password = Neues Passwort wird erstellt
azworkspace-busy-fix = Wird repariert
azworkspace-fix-not-here = Diese Korrektur wird nicht von hier aus gemacht.
azworkspace-fix-needs-key = Der Server braucht zuerst seinen Schlüssel und seinen Code. Beides auf der Seite Server hinzufügen.
azworkspace-fix-needs-domain = Zuerst eine Domain hinzufügen.
azworkspace-hostkey-server-gone = { $host } steht nicht mehr in der Liste der Server.
azworkspace-browser-not-open = Der Browser hat sich nicht geöffnet. Adresse: { $url }
azworkspace-fix-done-restart = Der Mailserver wurde neu gestartet.
azworkspace-fix-done-open-ports = Die Ports sind offen.
azworkspace-fix-done-certificate = Zertifikat angefordert. Das dauert ein bis zwei Minuten.
azworkspace-mailbox-needs-server = Es gibt noch keinen Server, auf dem das Postfach angelegt werden kann. Zuerst den Server einrichten.
azworkspace-mailbox-no-password = Der Server hat das Postfach von { $address } angelegt, aber das Passwort nicht genannt. Das Postfach noch einmal anlegen, um ein neues zu bekommen.
azworkspace-mailbox-made-log = Das Postfach von { $address } wurde angelegt.
azworkspace-mailbox-make = Postfach erstellen
azworkspace-mailbox-new-password = Neues Passwort
azworkspace-cert-title = Zertifikat
azworkspace-cert-wait-lines = Noch sind nicht alle DNS-Einträge sichtbar. Danach kommt das Zertifikat.
azworkspace-cert-asked = Der Server holt das Zertifikat. Das dauert ein bis zwei Minuten.
azworkspace-cert-get = Zertifikat holen
azworkspace-cert-look = Erneut prüfen

## Mail im Speicher sichern (der Reiter Abgleich unter Mail)
azworkspace-view-sync = Sicherung
azworkspace-busy-sync = Mail-Sicherung wird geprüft
azworkspace-busy-sync-write = Server wird aktualisiert
azworkspace-sync-saved = Der Server hat die neue Regel.
azworkspace-sync-held-now = Das Löschen ist angehalten
azworkspace-sync-released-now = Das Löschen geht weiter
azworkspace-sync-needs-server = Es gibt noch keinen Server, dem das mitgeteilt werden kann. Zuerst den Server einrichten.
azworkspace-sync-log-empty = Im Protokoll steht noch nichts.
azworkspace-sync-exported = Das Protokoll wurde kopiert.
azworkspace-sync-write-failed = Der Server hat die Regel nicht angenommen. Es wurde nichts geändert.
azworkspace-sync-read-failed = Der Server hat nicht geantwortet.
azworkspace-sync-nothing = Es gibt noch kein Postfach, das kopiert werden kann.
azworkspace-sync-nothing-note = Legen Sie zuerst unter Postfächer ein Postfach an.
azworkspace-sync-none-title = Noch nicht eingerichtet
azworkspace-sync-none-lead = Die E-Mails liegen nur auf dem Server. Speicher hinzufügen, um eine Kopie zu behalten.
azworkspace-sync-add-storage = Speicher hinzufügen
azworkspace-sync-not-looked = Noch nicht geprüft
azworkspace-sync-missing-title = Sicherungsprogramm fehlt auf dem Server
azworkspace-sync-idle-title = Upload-Schlüssel fehlt
azworkspace-sync-idle = Das Sicherungsprogramm ist installiert und noch nicht gestartet. Es startet, sobald der Server seinen Upload-Schlüssel hat.
azworkspace-sync-setting-title = E-Mails nach Sicherung vom Server löschen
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
    [one] Eine Nachricht lag schon auf dem Server, bevor die Sicherung begann. Was soll damit geschehen?
   *[other] { $count } Nachrichten lagen schon auf dem Server, bevor die Sicherung begann. Was soll damit geschehen?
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
azworkspace-sync-progress-title = Mail-Sicherung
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
azworkspace-sync-log-title = Protokoll
azworkspace-sync-export = Protokoll kopieren
azworkspace-sync-step-seen = bemerkt
azworkspace-sync-step-sealed = für den Speicher verschlüsselt
azworkspace-sync-step-verified = im Speicher geprüft
azworkspace-sync-step-deleted = vom Server gelöscht
azworkspace-sync-step-kept = geprüft, auf dem Server behalten
azworkspace-sync-step-skipped = auf dem Server gelassen
azworkspace-sync-step-failed = konnte nicht kopiert werden
azworkspace-sync-code-storage-down = Speicher nicht erreichbar. Die Kopie läuft weiter, sobald er zurück ist.
azworkspace-sync-code-storage-denied = Der Speicher hat die Anmeldung des Servers abgelehnt.
azworkspace-sync-code-storage-full = Der Speicher ist voll oder kann nicht beschrieben werden.
azworkspace-sync-code-clock = Die Uhr des Servers geht falsch. Die Uhr richtig stellen, damit der Speicher ihn annimmt.
azworkspace-sync-code-credentials = Der Upload-Schlüssel fehlt oder ist abgelaufen. Ändern Sie ihn unter „Mail“ > „Sicherung“.
azworkspace-sync-code-update = Azlin auf dem Server aktualisieren.
azworkspace-sync-code-disk = Die Platte des Servers ist fast voll. Die Kopie wartet.
azworkspace-sync-code-jmap-down = Der Mailserver hat dem Sicherungsprogramm nicht geantwortet.
azworkspace-sync-code-jmap-denied = Der Mailserver hat das Passwort eines Postfachs nicht angenommen. Legen Sie unter Postfächer ein neues Passwort an.
azworkspace-sync-code-waiting = Das Sicherungsprogramm wartet auf seine Regeln oder auf den Speicher.
azworkspace-sync-code-large = Eine Nachricht ist für den Speicher zu groß. Die Nachricht bleibt auf dem Server.
azworkspace-sync-code-unproven = Der Speicher weist nicht nach, was er gespeichert hat. Stellen Sie den Bucket auf die Verschlüsselung SSE-S3 um.
azworkspace-sync-code-unsupported = Dieser Speicher kann eine Kopie nicht vor dem Überschreiben schützen. Verwenden Sie einen anderen Speicher.
azworkspace-sync-code-trust = Der Server kann seine Liste der gesperrten Zertifizierungsstellen nicht lesen und verbindet sich mit niemandem.
azworkspace-sync-code-stopped = Das Sicherungsprogramm läuft nicht.
azworkspace-sync-code-other = Das Sicherungsprogramm meldet { $code }.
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
azworkspace-reg-no-payment = Ihr Cloudflare-Konto hat keine Zahlungsart. Tragen Sie bei Cloudflare eine ein. Es wurde nichts gekauft.
azworkspace-reg-no-price = Cloudflare hat keinen Preis für { $name } genannt. Kein Kauf durchgeführt.
azworkspace-reg-over-cap = { $price } { $currency } sind mehr als die Grenze von { $cap } { $currency } pro Domain. Kein Kauf durchgeführt. Die Grenze lässt sich unter Domains in der Karte Ausgabengrenzen erhöhen.
azworkspace-reg-over-day = Nach den { $spent } { $currency } des letzten Tages sind { $price } { $currency } mehr als die Grenze von { $cap } { $currency } pro Tag. Kein Kauf durchgeführt.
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
azworkspace-reg-token-denied = Cloudflare hat dieses Token zum Kaufen einer Domain nicht angenommen (Code { $code }). Es braucht die Berechtigung für den Registrar.

# Follow-up lane: move the DNS to Cloudflare (WS-24)
azworkspace-move-already-cloudflare = { $domain } nutzt Cloudflare bereits als DNS-Anbieter – kein Umzug nötig.
azworkspace-move-zone-elsewhere = { $domain } ist schon in einem anderen Cloudflare-Konto. Melden Sie sich dort an, oder entfernen Sie die Domain dort zuerst.
azworkspace-move-scan-after-switch = { $domain } nutzt schon die Nameserver von Cloudflare. Die alten DNS-Einträge lassen sich nicht mehr lesen. Fügen Sie stattdessen die alte Zonendatei ein.
azworkspace-move-scan-failed = Kein Server von { $domain } hat geantwortet. Die Verbindung prüfen und es noch einmal versuchen, oder die alte Zonendatei einfügen.
azworkspace-move-file-capped = Die Datei ist zu lang. Die App hat { $records } DNS-Einträge und { $kilobytes } KB gelesen. Teilen Sie sie und fügen Sie den Rest ein.
azworkspace-move-new-servers-unreachable = Die neuen Nameserver sind noch nicht zu finden. Ein wenig warten und es noch einmal versuchen.
azworkspace-move-not-copied = { $count } DNS-Einträge sind noch nicht bei Cloudflare. Kopieren Sie sie zuerst.
azworkspace-move-session-write = Der Stand dieses Umzugs konnte nicht gespeichert werden.
azworkspace-move-session-unreadable = Der gespeicherte Stand dieses Umzugs lässt sich nicht lesen. Den Umzug neu beginnen. Bei Cloudflare geht nichts verloren.
azworkspace-move-cannot-redirect = Eine Weiterleitung des alten Anbieters. Bei Cloudflare ist das eine Weiterleitungsregel. Dort von Hand anlegen.
azworkspace-move-cannot-dnssec = DNSSEC-Eintrag übersprungen (Cloudflare erzeugt seinen eigenen).
azworkspace-move-cannot-type = Ein DNS-Eintrag vom Typ { $type }. Die App kopiert diesen Typ nicht. Fügen Sie ihn bei Cloudflare von Hand hinzu.
azworkspace-move-cannot-directive = In der Datei steht { $name }. Das führt die App nicht aus. Fügen Sie die DNS-Einträge selbst ein.
azworkspace-move-cannot-class = Ein DNS-Eintrag mit einer anderen Klasse als IN. Cloudflare nimmt ihn nicht an.
azworkspace-move-cannot-outside = Dieser Name gehört nicht zur Domain und wurde übersprungen.
azworkspace-move-cannot-badline = Diese Zeile ließ sich nicht lesen. In der alten Zonendatei prüfen.
azworkspace-move-cannot-unreadable = Die alten Nameserver haben hier einen SRV-Eintrag, den die App nicht lesen kann. Fügen Sie die alte Zonendatei ein, oder legen Sie ihn bei Cloudflare von Hand an.
azworkspace-move-cannot-refused = Cloudflare hat diesen DNS-Eintrag nicht angenommen. Fügen Sie ihn bei Cloudflare von Hand hinzu.
azworkspace-move-state-copied = Kopiert
azworkspace-move-state-to-copy = Noch zu kopieren
azworkspace-move-state-different = Bei Cloudflare anders
azworkspace-move-state-cannot = Lässt sich nicht kopieren
azworkspace-move-state-only-cloudflare = Nur bei Cloudflare
azworkspace-move-dnssec-off = DNSSEC ist aus. Es kann weitergehen.
azworkspace-move-dnssec-on = DNSSEC ist an ({ $count } DS-Einträge). Schalten Sie es zuerst beim Registrar aus und warten Sie etwa einen Tag. Sonst funktioniert die Domain für viele nicht mehr.
azworkspace-move-dnssec-unknown = Die App konnte DNSSEC nicht prüfen. Sicherstellen, dass es beim Registrar aus ist, bevor die Nameserver geändert werden.
azworkspace-move-wait-old = Die Registry zeigt noch die alten Nameserver: { $servers }. Das kann Minuten dauern, oder ein bis zwei Tage.
azworkspace-move-wait-mixed = Die Registry zeigt alte und neue Nameserver: { $servers }. Die Änderung ist noch nicht abgeschlossen.
azworkspace-move-wait-other = Die Registry zeigt andere Nameserver als die alten und die von Cloudflare: { $servers }. Prüfen, was eingegeben wurde.
azworkspace-move-wait-new = Die Registry zeigt die Nameserver von Cloudflare. Wir warten, bis Cloudflare „aktiv“ meldet.
azworkspace-move-wait-new-asked = Die Registry zeigt die Nameserver von Cloudflare. Cloudflare wurde um eine Prüfung gebeten. Wir warten, bis es „aktiv“ meldet.
azworkspace-move-wait-active = Das DNS liegt jetzt bei Cloudflare.

# Follow-up lane: the upgrade of the mail server (WS-21)
azworkspace-upgrade-step-preflight = Mailserver prüfen
azworkspace-upgrade-step-hold = Eingehende Mail anhalten. Absender versuchen es später noch einmal.
azworkspace-upgrade-step-stop = Mailserver stoppen
azworkspace-upgrade-step-backup = Mail und Einstellungen sichern
azworkspace-upgrade-step-replace = Neue Version herunterladen
azworkspace-upgrade-step-start = Neue Version starten
azworkspace-upgrade-step-health = Prüfen, ob alles wie vorher läuft
azworkspace-upgrade-step-open = Mail wieder hereinlassen
azworkspace-upgrade-step-rollback = Zur alten Version zurückkehren
azworkspace-upgrade-differs-service = { $state ->
    [failed] Der Mailserver ist mit einem Fehler ausgefallen.
    [activating] Der Mailserver startet gerade.
   *[other] Der Mailserver läuft nicht.
 }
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
azworkspace-upgrade-place = Der Mailserver hat seine Daten in { $what }, hinter einem Verweis, auf einer eigenen Platte oder in einem anderen Ordner. Azlin kann sie nicht sicher kopieren und ändert nichts.
azworkspace-upgrade-lock = Der Server konnte den Schritt nicht beginnen. Es wurde nichts geändert. Ist sein Arbeitsspeicher voll?
azworkspace-upgrade-no-copy = Die Kopie von vorher liegt nicht mehr in { $backup }. Es wurde nichts geändert.
azworkspace-upgrade-backup-count = Die Kopie der Mail ist nicht vollständig.
azworkspace-upgrade-no-old-program = Die alte Version ist nicht mehr auf dem Server. Sie muss von Hand dorthin gebracht werden. Die Kopie bleibt erhalten.
azworkspace-upgrade-step-failed = Der Schritt { $step } ist mit dem Code { $code } fehlgeschlagen. { $detail }
azworkspace-upgrade-unfinished = Ein früheres Upgrade wurde nicht beendet. Setzen Sie es fort, oder machen Sie es zuerst rückgängig.
azworkspace-upgrade-no-install = Die laufende Version des Mailservers ließ sich nicht ermitteln.
azworkspace-upgrade-same = Der Mailserver läuft schon mit { $version }.
azworkspace-upgrade-unhealthy = Der Mailserver arbeitet gerade nicht richtig. Das vor dem Upgrade beheben.
azworkspace-upgrade-nothing-to-continue = Es wartet kein Upgrade.
azworkspace-upgrade-meanwhile = Inzwischen hat jemand dieses Upgrade fortgesetzt oder ist zurückgegangen. Sehen Sie sich den Server noch einmal an.
azworkspace-upgrade-marker-unreadable = Die Notiz über das unfertige Upgrade kann nicht gelesen werden.
azworkspace-upgrade-interrupted = Der Rollback wurde unterbrochen.
azworkspace-upgrade-by-user = Von Hand zurückgegangen
azworkspace-upgrade-done = Der Mailserver läuft jetzt mit { $release }.
azworkspace-upgrade-backup-kept = Die Kopie von vorher liegt in { $backup }.
azworkspace-upgrade-rolled-back = Das Upgrade hat nicht funktioniert. Die alte Version { $version } läuft wieder, mit der Mail wie vorher.
azworkspace-upgrade-kept-data = Die Daten des gescheiterten Versuchs liegen in { $kept }.
azworkspace-upgrade-rollback-failed = Die alte Version ließ sich nicht wiederherstellen. Löschen Sie nichts auf dem Server.
azworkspace-upgrade-rollback-refused = Die alte Version ist noch nicht wiederhergestellt, und jetzt wurde nichts geändert. Beheben Sie das und machen Sie das Upgrade dann noch einmal rückgängig.
azworkspace-upgrade-paused = Eingehende Mail bleibt angehalten.
azworkspace-upgrade-undecided = Die neue Version lief schon und läuft jetzt nicht. Azlin hat nichts wiederhergestellt, weil seitdem Mail angekommen sein kann. Setzen Sie das Upgrade fort, oder kehren Sie zur Sicherung zurück.
azworkspace-key-store-failed = Der Schlüssel { $name } ließ sich nicht lesen oder speichern. Versuchen Sie es erneut.
azworkspace-key-store-missing = Der Schlüssel { $name } ist nicht mehr auf diesem Computer. Fügen Sie ihn erneut hinzu.
azworkspace-ssh-agent-unavailable = Auf diesem Computer ist kein ssh-agent verfügbar; die App nutzt ihre eigene SSH-Verbindung.
azworkspace-ssh-key-paste-needs-store = Ein eingefügter Schlüssel wird im Schlüsselbund dieses Computers abgelegt. Das Einfügefeld der Schlüsselseite nutzen.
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
azworkspace-prov-keyring = Der Schlüssel konnte nicht im Schlüsselbund dieses Computers aufbewahrt werden.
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
azworkspace-people-none-open = Person wählen
azworkspace-people-may-do = Rechte der Rolle { $role }
azworkspace-people-role-ask = Die Rolle von { $name } auf { $role } ändern?
azworkspace-people-role-gains = Die Person darf dann: { $list }.
azworkspace-people-role-loses = Die Person darf dann nicht mehr: { $list }.
azworkspace-people-role-same = An dem, was die Person darf, ändert sich nichts
azworkspace-people-role-confirm = Rolle ändern
azworkspace-people-role-cancel = Nein
azworkspace-people-remove = Person entfernen
azworkspace-people-removed = { $name } wurde entfernt
azworkspace-people-act-read = Gemeinsame Dateien und Mail lesen
azworkspace-people-act-write = Gemeinsame Dateien schreiben
azworkspace-people-act-people = Personen hinzufügen und entfernen
azworkspace-people-act-servers = Server und Domains ändern
azworkspace-people-act-owners = Inhaber bestimmen
azworkspace-permissions-workspace = Arbeitsbereich
azworkspace-permissions-group = Gruppe
azworkspace-permissions-info = Ein Gruppen-Admin verwaltet die Gruppe und jede Gruppe darin. Ein Gast ändert nichts. Teams und Projekte nehmen jede Person auf. Eine Abteilung nimmt Personen auf, die noch in keiner Gruppe sind oder zu ihrem eigenen Teil der Firma gehören.
azworkspace-permissions-read-only = nur lesen
azworkspace-permissions-group-admin = Gruppen-Admin
azworkspace-permissions-group-owner = Gruppen-Inhaber
azworkspace-permissions-workspace-admin = Admin des Arbeitsbereichs
azworkspace-groups-everyone-name = Alle
azworkspace-groups-count = { $count ->
    [one] Eine Gruppe
   *[other] { $count } Gruppen
}
azworkspace-groups-counts-once = jede Person zählt einmal
azworkspace-groups-fold = Gruppe einklappen
azworkspace-groups-unfold = Gruppe ausklappen
azworkspace-groups-ends = Endet am { $date }
azworkspace-groups-end-none = Kein Endtag
azworkspace-groups-end-30 = In 30 Tagen
azworkspace-groups-end-90 = In 90 Tagen
azworkspace-groups-end-365 = In einem Jahr
azworkspace-groups-end-clear = Kein Endtag
azworkspace-groups-new = Neue Gruppe
azworkspace-groups-none-yet = Noch keine Gruppe
azworkspace-groups-none-open = Gruppe wählen
azworkspace-groups-add-person = Person hinzufügen
azworkspace-groups-add-group = Untergruppe anlegen
azworkspace-groups-rename = Umbenennen
azworkspace-groups-move = Verschieben
azworkspace-groups-archive = Archivieren
azworkspace-groups-restore = Zurückholen
azworkspace-groups-members = Mitglieder ({ $count })
azworkspace-groups-inside = Untergruppen
azworkspace-groups-no-members = In dieser Gruppe ist noch niemand.
azworkspace-groups-via = über { $group }
azworkspace-groups-added = hinzugefügt von { $by }, { $date }
azworkspace-groups-until-date = bis { $date }
azworkspace-groups-change = Ändern
azworkspace-groups-remove = Entfernen
azworkspace-groups-rules-title = Geltende Regeln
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
azworkspace-groups-rules-edit-info = Nicht gesetzt: Die Gruppe darüber entscheidet.
azworkspace-groups-everyone-info = Alle im Arbeitsbereich, die keine Gäste sind.
azworkspace-groups-rules-above = Darüber gilt: { $value }
azworkspace-groups-rule-unset = Nicht gesetzt
azworkspace-groups-rule-looser = Lockerer, als die Gruppe darüber erlaubt. Das lässt sich nicht speichern.
azworkspace-groups-rules-clear = Alle löschen
azworkspace-groups-rules-save = Regeln speichern
azworkspace-groups-back = Zurück
azworkspace-groups-cancel = Abbrechen
azworkspace-groups-sheet-group = Gruppe
azworkspace-groups-sheet-person = Person
azworkspace-groups-sheet-add = Person hinzufügen
azworkspace-groups-sheet-new = Neue Gruppe
azworkspace-groups-sheet-rename = Gruppe umbenennen
azworkspace-groups-sheet-move = Gruppe verschieben
azworkspace-groups-sheet-rules = Gruppenregeln
azworkspace-groups-sheet-offboard = Person entfernen
azworkspace-groups-add-title = Person zu { $group } hinzufügen
azworkspace-groups-add-search = Person
azworkspace-groups-add-search-placeholder = Name oder Adresse, dann Eingabe
azworkspace-groups-add-already = schon Mitglied: unten die Rolle ändern
azworkspace-groups-add-in = in { $groups }
azworkspace-groups-add-none = Niemand passt
azworkspace-groups-add-more = { $count } weitere. Tippen, um die Liste einzugrenzen.
azworkspace-groups-add-role = Rolle
azworkspace-groups-add-role-note = Um einen Admin oder Inhaber zu bestimmen, braucht es einen Inhaber der Gruppe.
azworkspace-groups-until = Bis
azworkspace-groups-until-none = Kein Endtag
azworkspace-groups-until-7 = 7 Tage
azworkspace-groups-until-30 = 30 Tage
azworkspace-groups-until-90 = 90 Tage
azworkspace-groups-until-365 = 1 Jahr
azworkspace-groups-until-on = Die Person verlässt die Gruppe am { $date }.
azworkspace-groups-add-go = Person hinzufügen
azworkspace-groups-pick-person = Zuerst eine Person wählen.
azworkspace-groups-new-top = Neue Gruppe auf oberster Ebene
azworkspace-groups-new-in = Neue Gruppe in { $group }
azworkspace-groups-rename-title = { $group } umbenennen
azworkspace-groups-name = Name
azworkspace-groups-name-placeholder = Doku-Team
azworkspace-groups-kind = Art
azworkspace-groups-new-go = Gruppe erstellen
azworkspace-groups-rename-go = Umbenennen
azworkspace-groups-move-title = { $group } verschieben
azworkspace-groups-move-takes = Die Untergruppen und die Personen in ihnen ziehen mit um.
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
azworkspace-groups-pick-place = Wählen Sie zuerst ein Ziel.
azworkspace-groups-offboard-title = { $name } entfernen
azworkspace-groups-offboard-go = Person entfernen
azworkspace-groups-handover-to = { $group }: { $person } übernimmt.

## The runners (the settings of the company's runner machines)
azworkspace-limit-runners = Ein Arbeitsbereich hält höchstens { $max } Runner.
azworkspace-runners-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen die Runner ändern.
azworkspace-runners-looks-like-value = Das sieht nach einem Geheimnis aus, nicht nach einem Namen. Einen Namen eingeben, etwa „PAGES_DEPLOY_KEY“.
azworkspace-runners-secret-name-empty = Dem Geheimnis einen Namen geben.
azworkspace-runners-secret-exists = Ein Geheimnis namens { $name } steht schon in der Liste.
azworkspace-runners-limit-secrets = Höchstens { $max } Geheimnisse erlaubt.
azworkspace-runners-unknown-secret = Dieses Geheimnis steht nicht in der Liste.
azworkspace-runners-heal = { $count ->
    [one] Ein Eintrag der Runner-Einstellungen passte nicht mehr und wurde entfernt.
   *[other] { $count } Einträge der Runner-Einstellungen passten nicht mehr und wurden entfernt.
}
azworkspace-runners-state-ok = In Ordnung
azworkspace-runners-state-unknown = Noch nicht geprüft
azworkspace-runners-sign-failed = Die Einstellungen konnten nicht signiert werden. Grund: { $why }.
azworkspace-runners-settings-bad = Diese Einstellungsdatei ließ sich nicht lesen.
azworkspace-runners-settings-too-big = Die Einstellungsdatei ist größer als { $max } Byte.
azworkspace-runners-settings-too-new = Diese Einstellungsdatei hat das Format { $version }. Diese App liest bis Format { $newest }.
azworkspace-runners-settings-unverified = Die Signatur der Einstellungen konnte nicht bestätigt werden. Grund: { $why }.

## The Runners section (the runners, the secret names, the agents, and the compute choice)
azworkspace-section-runners = CI
azworkspace-view-runs = Ausführungen
azworkspace-view-secrets = Geheimnisse
azworkspace-view-agents = Agenten
azworkspace-view-times = Laufzeiten
azworkspace-view-ci-jobs = CI-Jobs
azworkspace-server-role = Zweck
azworkspace-advanced-open = Erweitert
azworkspace-advanced-close = Erweitert schließen
azworkspace-advanced-changed = { $count } geändert
azworkspace-runner-may = Ausführungen, die er annimmt
azworkspace-runner-builds = Builds
azworkspace-runner-tests = Tests
azworkspace-runner-heavy = Schwere Ausführungen anderer Rechner
azworkspace-runner-heavy-by-size = Ab 4 Prozessoren und 8 GB eingeschaltet
azworkspace-runner-compute = Vertrauliches Rechnen
azworkspace-runner-compute-idle = Nur im Leerlauf
azworkspace-runner-compute-no-hardware = Der Prozessor hat kein aktives AMD SEV-SNP oder Intel TDX.
azworkspace-runner-secrets = Geheimnisse für seine Ausführungen
azworkspace-runner-secrets-every = Alle, die azci.json nennt und der Rechner freigegeben hat
azworkspace-runner-senders = Wer Ausführungen senden darf
azworkspace-runner-senders-every = Jeder Rechner des Netzwerks
azworkspace-runner-defaults = Zurück zu den Standardwerten
azworkspace-runner-is-default = Das sind die Standardwerte.
azworkspace-runner-nothing-new = Nichts geändert
azworkspace-runner-follows-defaults = Folgt den Standardwerten
azworkspace-runner-follows = Folgt Version { $version }
azworkspace-runner-follows-since = Folgt Version { $version } seit { $day }, { $clock }
azworkspace-runner-older = Version { $version } ist noch nicht angekommen.
azworkspace-runner-not-reached = Nicht erreicht
azworkspace-runner-stopped = Nimmt keine Ausführungen an: { $why }
azworkspace-runner-stop-no-network = er ist in keinem Netzwerk
azworkspace-runner-stop-gone = seine Einstellungen fehlen
azworkspace-runner-stop-older = seine Einstellungen sind älter als die zuletzt gültigen
azworkspace-runner-stop-signature = seine Einstellungen sind nicht vom Besitzer des Netzwerks signiert
azworkspace-runner-stop-other-network = seine Einstellungen gelten für ein anderes Netzwerk
azworkspace-runner-stop-update = sein azci ist zu alt für diese Einstellungen
azworkspace-runner-stop-damaged = seine Einstellungen sind beschädigt
azworkspace-runner-stop-system = sein Datenträger oder sein Schlüsselbund meldet einen Fehler
azworkspace-runner-stop-unknown = er nennt einen Grund, den diese App nicht kennt
azworkspace-runner-is-agent = Agent: sendet nur Ausführungen
azworkspace-runner-agent-on = { $name } ist jetzt ein Agent.
azworkspace-runner-agent-off = { $name } ist kein Agent mehr.
azworkspace-runner-saved = Die Einstellungen von { $name } sind gespeichert.
azworkspace-runner-overtaken = Die Einstellungen von { $name } wurden inzwischen an anderer Stelle geändert. Die Seite zeigt die neuen.
azworkspace-runner-gone = Dieser Rechner ist nicht mehr im Netzwerk.
azworkspace-runner-no-network = Dieser Computer ist in keinem Netzwerk von Runnern.
azworkspace-runner-no-owner-key = Nur der Computer, der das Netzwerk angelegt hat, kann das ändern.
azworkspace-runner-rules-failed = Die Einstellungen der Runner konnten nicht gelesen oder gespeichert werden. Grund: { $why }.
azworkspace-runners-add = Runner hinzufügen
azworkspace-runners-empty = Noch kein Runner
azworkspace-runners-sheet-runner = Runner
azworkspace-secrets-add = Geheimnis hinzufügen
azworkspace-secrets-empty = Noch keine Geheimnisse
azworkspace-secrets-seen-by = Gesehen von: { $runners }
azworkspace-secrets-rename = Umbenennen
azworkspace-secrets-remove = Entfernen
azworkspace-secrets-sheet-new = Neuer Geheimnisname
azworkspace-secrets-sheet-rename = Geheimnis umbenennen
azworkspace-secrets-sheet-remove = Geheimnis entfernen
azworkspace-secrets-name = Name
azworkspace-secrets-name-placeholder = PAGES_DEPLOY_KEY
azworkspace-secrets-name-note = Nur den Namen eingeben, nicht den Wert.
azworkspace-secrets-add-go = Geheimnis hinzufügen
azworkspace-secrets-rename-go = Umbenennen
azworkspace-secrets-remove-title = { $name } entfernen?
azworkspace-secrets-remove-lead = Entfernt den Namen aus der Liste.
azworkspace-secrets-remove-go = Geheimnis entfernen
azworkspace-groups-unnamed = Gruppe ohne Namen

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
azworkspace-adv-hint-doubled-name = Ein DNS-Eintrag dieses Typs steht bei { $found }. Der Anbieter hat die Domain an den Namen angehängt. Geben Sie im Feld Name nur { $name } ein.
azworkspace-adv-hint-alias-in-the-way = { $name } ist ein CNAME auf { $target }. Kein anderer DNS-Eintrag kann denselben Namen haben. Entfernen Sie den CNAME oder nehmen Sie einen anderen Namen.
azworkspace-adv-hint-proxied = Der Proxy von Cloudflare ist für { $name } an. Stellen Sie die Wolke auf grau (Nur DNS), sonst erreichen E-Mails Ihren Server nicht.
azworkspace-adv-hint-quotes = Der Wert von { $name } enthält Anführungszeichen. Der Anbieter setzt sie selbst. Die eingetippten Anführungszeichen entfernen.
azworkspace-adv-hint-missing-dot = Der Host dieses DNS-Eintrags braucht einen Punkt am Ende: { $host } Ohne ihn wird die Domain ein zweites Mal angehängt.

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
azworkspace-cfsign-keyring = Azlin kann die Anmeldung nicht im Schlüsselbund halten.
azworkspace-cfsign-stored-unreadable = Die gespeicherte Anmeldung bei Cloudflare ist nicht lesbar. Neu anmelden.
azworkspace-cfsign-revoke-failed = Azlin konnte Cloudflare nicht bitten, die Anmeldung zu beenden. Noch einmal versuchen oder Azlin im Cloudflare-Konto entfernen.

# Getting a server at the user's own provider account: the order, the guided path, the facts before the order
azworkspace-vm-account-buyvm = BuyVM will eine Wohnadresse und eine Bestellung vom eigenen Heimanschluss. Mitarbeiter richten den Server von Hand ein. Ein neues Konto kann bis zu 24 Stunden warten.
azworkspace-vm-account-digitalocean = { $provider } nimmt Karten und PayPal. Prepaid- und virtuelle Karten werden nicht angenommen. Ein neues Konto kann für eine Prüfung angehalten werden.
azworkspace-vm-account-hetzner = { $provider } kann vor der ersten Bestellung eine Kopie eines Ausweises oder eine Zahlung per Karte verlangen.
azworkspace-vm-account-linode = { $provider } braucht eine Telefonnummer für einen Code per SMS und eine Karte oder PayPal. Wenige neue Konten werden von Hand geprüft.
azworkspace-vm-account-vultr = { $provider } nimmt Karten, PayPal und andere Zahlungsarten. Ein neues Konto kann bis zu einen Tag lang geprüft werden.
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
azworkspace-vm-err-account-step = { $provider } braucht zuerst etwas von Ihrem Konto, zum Beispiel eine Zahlungsart oder eine Prüfung. Öffnen Sie dort Ihr Konto.
azworkspace-vm-err-duplicate = { $provider } sagt, dass dieser Name oder Schlüssel schon da ist: { $message }
azworkspace-vm-err-invalid = { $provider } hat die Anfrage nicht angenommen (Status { $status }): { $message }
azworkspace-vm-err-not-found = { $provider } hat diesen Server oder Schlüssel nicht gefunden.
azworkspace-vm-err-other = { $provider } hat mit Status { $status } geantwortet: { $message }
azworkspace-vm-err-permission = Das Token ist gültig, aber { $provider } erlaubt das damit nicht. Erstellen Sie ein Token mit Schreibzugriff.
azworkspace-vm-err-quota = Das Konto bei { $provider } hat das Serverlimit erreicht. Bei { $provider } eine Erhöhung beantragen oder einen nicht mehr benötigten Server löschen.
azworkspace-vm-err-rate = { $provider } bittet uns, { $seconds } Sekunden zu warten. Dann noch einmal versuchen.
azworkspace-vm-err-server = { $provider } hatte ein Problem auf seiner Seite (Status { $status }). Es kann sein, dass es getan hat, was wir verlangt haben, oder auch nicht.
azworkspace-vm-err-token = { $provider } hat das Token nicht angenommen. Fügen Sie es noch einmal ein, oder erstellen Sie ein neues.
azworkspace-vm-err-unavailable = { $provider } kann diesen Server jetzt nicht erstellen: { $message } Wählen Sie eine andere Größe oder einen anderen Standort.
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
azworkspace-vm-port25-ask-never = { $provider } öffnet Port 25 nicht. Senden Sie E-Mails über ein Relay auf Port 587, oder nehmen Sie einen anderen Anbieter.
azworkspace-vm-port25-ask-ticket = Ein Ticket bei { $provider } öffnen und sagen, wofür die Mail ist: die eigene Domain, mit SPF und DKIM, und ein kleines Volumen. Dort wird jeder Fall einzeln entschieden.
azworkspace-vm-port25-form = { $provider } kann Port 25 bei einem neuen Konto schließen. Der Support öffnet ihn nach einem kurzen Formular. Bis dahin kann der Server Mail empfangen, aber nicht senden.
azworkspace-vm-port25-month = { $provider } sperrt Port 25 bei neuen Servern. Nach einem Monat Betrieb und einer bezahlten ersten Rechnung wird er auf Anfrage geöffnet; bis dahin kann der Server Mails empfangen, aber nicht senden.
azworkspace-vm-port25-never = { $provider } sperrt die Mail-Ports 25, 465 und 587 dauerhaft auf allen Servern. Dieser Server eignet sich für Websites und Runner, aber nicht für direkten Mailversand.
azworkspace-vm-port25-ticket = { $provider } sperrt Port 25 bei neuen Servern. Die Anfrage geht per Support-Ticket, und dort wird im Einzelfall entschieden; bis dahin kann der Server Mails empfangen, aber nicht senden.
azworkspace-vm-ptr-app = Azlin setzt das Reverse-DNS.
azworkspace-vm-ptr-fix-app = Azlin setzt es, wenn der Server bereit ist. Zeigt sich ein Problem, setzen Sie das Reverse-DNS bei { $provider } auf Ihren Mail-Namen.
azworkspace-vm-ptr-fix-panel = Öffnen Sie bei { $provider } die Netzwerk-Einstellungen des Servers und tragen Sie Ihren Mail-Namen als Reverse-DNS ein.
azworkspace-vm-ptr-fix-record = Fügen Sie zuerst den A-Eintrag Ihres Mail-Namens hinzu. Dann setzt Azlin das Reverse-DNS.
azworkspace-vm-ptr-fix-rename = Nennen Sie den Server bei { $provider } genau wie Ihren Mail-Namen. { $provider } nutzt ihn als Reverse-DNS.
azworkspace-vm-ptr-panel = Das Reverse-DNS setzen Sie bei { $provider }. Die Prüfliste zeigt, wo.
azworkspace-vm-ptr-record = Azlin setzt das Reverse-DNS, sobald der A-Eintrag Ihres Mail-Namens sichtbar ist.
azworkspace-vm-ptr-rename = Azlin nennt den Server nach Ihrem Mail-Namen. { $provider } nutzt ihn als Reverse-DNS.
azworkspace-vm-random-failed = Das System hat keine Zufallszahlen für den Namen des Servers gegeben. Keine Bestellung aufgegeben.
azworkspace-vm-rdns-name-bad = Das ist kein gültiger Hostname für Reverse-DNS.
azworkspace-vm-rdns-no-server = Der Server hat noch keine Adresse. Das Reverse-DNS wird gesetzt, wenn er eine hat.
azworkspace-vm-scope-digitalocean = Im Konto bei { $provider } ein Token mit eigenen Berechtigungen erstellen. Ihm diese geben: Droplets anlegen, lesen und löschen, SSH-Schlüssel lesen und anlegen, Images lesen, Regionen lesen und Größen lesen.
azworkspace-vm-scope-hetzner = In der Konsole von { $provider } ein Projekt öffnen und ein API-Token mit Lesen und Schreiben erstellen. Das Token gehört nur zu diesem Projekt.
azworkspace-vm-scope-linode = Im Cloud Manager ein persönliches Zugriffstoken erstellen. Ihm Lesen und Schreiben für Linodes und für IPs geben und sonst nichts.
azworkspace-vm-scope-none = Dieser Anbieter hat kein Token. Die Bestellung läuft auf seiner eigenen Seite.
azworkspace-vm-scope-vultr = Im Konto bei { $provider } den Bereich API öffnen und einen Schlüssel machen. Ein Schlüssel von { $provider } hat die Rechte des ganzen Kontos, also gut aufbewahren. Azlin hält ihn im Schlüsselbund dieses Computers.
azworkspace-vm-tax-excluded = Der Preis ist ohne Steuer. Die Steuer kommt auf die Rechnung dazu.
azworkspace-vm-tax-included = Die Steuer ist im Preis enthalten.
azworkspace-vm-tax-unknown = Der Shop sagt nicht, ob der Preis die Steuer enthält.
azworkspace-vm-token-keyring = Das Token für { $provider } konnte nicht im Schlüsselbund dieses Computers gehalten werden. Beim nächsten Mal noch einmal einfügen.
azworkspace-vm-token-shape = Ungültiges Token: Keine Leerzeichen erlaubt, höchstens { $max } Zeichen.
azworkspace-vm-unknown = Wir wissen noch nicht, ob die Bestellung von { $name } bei { $provider } geklappt hat. Dort im Konto nachsehen.
azworkspace-vm-unreachable = { $provider } ist nicht erreichbar. Die Verbindung prüfen.
azworkspace-vm-url-refused = Die Adresse von { $provider } ist nicht erlaubt. Erlaubt ist nur https.
azworkspace-vm-watch-blocked = Der Shop hat die Abfrage abgelehnt (Status { $status }). Azlin wartet länger bis zur nächsten.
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
azworkspace-vm-ask-reverse-dns = Reverse-DNS, das zum Mail-Namen passt.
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
azworkspace-vm-light-closed-at-first = Auf Anfrage
azworkspace-vm-light-covers-mail-in = Port 25 hinein und die Web-Ports für den Mail-Namen.
azworkspace-vm-light-covers-mail-out = Ausgehender Port 25. Ein Relay nutzt Port 587 oder 465.
azworkspace-vm-light-covers-pages-in = Die Web-Ports 80 und 443 hinein.
azworkspace-vm-light-covers-pages-out = HTTPS hinaus
azworkspace-vm-light-covers-runner-in = SSH hinein
azworkspace-vm-light-covers-runner-out = HTTPS hinaus, zum Code-Host und zu den Registries.
azworkspace-vm-light-inbound = Eingehend
azworkspace-vm-light-not-known = Unbekannt
azworkspace-vm-light-open = Offen
azworkspace-vm-light-outbound = Ausgehend
azworkspace-vm-light-source-both = Einige Verbindungen wurden am { $day } mit einem Ihrer Server geprüft. Der Rest sind Angaben von { $provider }.
azworkspace-vm-light-source-measured = Am { $day } mit einem Ihrer Server geprüft.
azworkspace-vm-light-source-provider = Angabe auf den Seiten von { $provider }, gelesen am { $day }.
azworkspace-vm-light-unverified = Nicht jede Angabe hier wurde auf einer Seite von { $provider } gelesen. Die Angabe kann falsch sein.
azworkspace-vm-light-why-closed = { $provider } hält diesen Port dauerhaft geschlossen.
azworkspace-vm-light-why-closed-at-first = { $provider } hat das auf einem neuen Server geschlossen. Die Öffnung lässt sich beantragen.
azworkspace-vm-light-why-not-known = Wir konnten nicht herausfinden, wie { $provider } das handhabt.
azworkspace-vm-light-why-open = { $provider } hat das auf einem neuen Server offen.
azworkspace-vm-reach-blocked = Vom Anbieter gesperrt
azworkspace-vm-reach-capped = Offen, aber für einen Mailserver zu stark begrenzt
azworkspace-vm-reach-closed-at-first = Geschlossen, lässt sich öffnen
azworkspace-vm-reach-disputed = Seiten des Anbieters widersprechen sich
azworkspace-vm-reach-open = Offen
azworkspace-vm-reach-relay-only = Nur über ein Relay mit Anmeldung
azworkspace-vm-reach-unknown = Unbekannt
azworkspace-vm-role-mail = Mailserver
azworkspace-vm-role-pages = Webserver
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
azworkspace-vm-stock-unknown = Verfügbarkeit unbekannt
azworkspace-vm-ask-spf = Ein SPF-Eintrag für die Domain.
# Ausgehende E-Mails über ein Relay (WS-29)
azworkspace-relay-plain-truth = Ein Relay sieht jede Nachricht, die Sie senden, und kostet Geld. Es hat eine eigene Anmeldung und eigene Regeln für neue Absender.
azworkspace-relay-setup-invalid = Die Einstellungen für das Relay sind nicht gültig: { $field }.
azworkspace-relay-too-many = Höchstens { $max } Relays lassen sich einrichten.
azworkspace-relay-settings-unreadable = Relay-Einstellungen konnten nicht gelesen werden; keine Änderungen vorgenommen.
azworkspace-relay-secret-invalid = Der Schlüssel oder das Passwort für das Relay ist leer, zu lang oder enthält einen Zeilenumbruch. Es noch einmal einfügen.
azworkspace-relay-keyring = Azlin kann den Schlüssel für das Relay nicht im Schlüsselbund dieses Computers aufbewahren.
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
azworkspace-rep-rdns-ok = Das Reverse-DNS von { $ip } ist { $host }, und { $host } zeigt auf { $ip }.
azworkspace-rep-rdns-other-name = Die Adresse { $ip } zeigt auf { $host }, der Mailserver heißt jedoch { $wanted }. Den Hoster bitten, Reverse-DNS auf { $wanted } zu ändern.
azworkspace-rep-rdns-not-confirmed = Das Reverse-DNS von { $ip } ist { $names }, das nicht auf { $ip } zurückzeigt. Bitten Sie Ihren Hoster, es auf { $wanted } zu setzen.
azworkspace-rep-rdns-missing = Die Adresse { $ip } hat keinen Reverse-DNS-Eintrag. Viele Anbieter lehnen E-Mails eines solchen Servers ab. Den Hoster bitten, Reverse-DNS auf { $wanted } zu setzen.
azworkspace-rep-rdns-unknown = Reverse-DNS für { $ip } ließ sich nicht abfragen. Versuchen Sie es später erneut.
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
azworkspace-rep-warmup-relay = Das Relay baut den Ruf als Absender auf. Befolgen Sie seine Regeln für neue Absender.
azworkspace-rep-warmup-new = Der Server ist { $days } Tage alt. Langsam beginnen, mit einigen Dutzend E-Mails pro Tag an bekannte Kontakte, und das Volumen über Wochen hinweg steigern.
azworkspace-rep-warmup-growing = Der Server ist { $days } Tage alt. Das Versandvolumen weiterhin schrittweise steigern und Massenmails an neue Adressen vermeiden.
azworkspace-rep-card-gmail-title = Gmail Postmaster Tools
azworkspace-rep-card-gmail-body = Google zeigt Absendern, wie Gmail ihre Domain bewertet, zum Beispiel die Spam-Rate. Nötig sind ein kostenloses Konto und ein DNS-Eintrag als Nachweis der Domain.
azworkspace-rep-card-snds-title = Microsoft Smart Network Data Services
azworkspace-rep-card-snds-body = Microsoft zeigt Server-Inhabern über SNDS, wie Outlook und Hotmail ihre Mails bewerten. Nötig sind ein kostenloses Konto und eine Adressbestätigung.
azworkspace-port25-open = Der Server kann E-Mails senden. Der ausgehende Port 25 ist offen.
azworkspace-port25-shut = Der Server kann E-Mails empfangen, aber noch nicht senden. Anbieter sperren ausgehenden Port 25 anfangs meist.
azworkspace-port25-unclear = Azlin konnte nicht feststellen, ob der Server E-Mails senden kann. Gleich noch einmal versuchen.


# Pages: the words of the model (refusals, states, notes).
azworkspace-pages-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen die Websites ändern.
azworkspace-pages-unknown = Website nicht gefunden
azworkspace-pages-limit-pages = Ein Arbeitsbereich hält höchstens { $max } Websites.
azworkspace-pages-limit-vms = Eine Website kann höchstens { $max } Webserver nutzen.
azworkspace-pages-file-empty = Die Website-Datei wählen.
azworkspace-pages-file-too-long = Der Dateiname darf höchstens { $max } Zeichen lang sein.
azworkspace-pages-file-not-sdt = Die Datei muss auf .sdt enden.
azworkspace-pages-file-name = Nur den Dateinamen ohne Ordnerpfad eingeben.
azworkspace-pages-file-exists = Die Datei { $file } ist schon eine Website.
azworkspace-pages-name-empty = Der Website einen Namen geben.
azworkspace-pages-name-exists = Eine Website namens { $name } steht schon in der Liste.
azworkspace-pages-mode-link = Freigabe-Link
azworkspace-pages-mode-proxy = Eigene Server
azworkspace-pages-mode-cleared-proxy = Adresse und Webserver der Website wurden entfernt. Eine Website mit Freigabe-Link hat keine.
azworkspace-pages-mode-cleared-link = Der Freigabe-Link der Website wurde entfernt. Eine Website auf eigenen Servern hat ihre eigene Adresse.
azworkspace-pages-address-empty = Die Adresse der Website eingeben.
azworkspace-pages-address-invalid = { $name } ist keine gültige Webadresse. Einen Namen wie www.example.org nehmen.
azworkspace-pages-address-exists = Die Adresse { $name } gehört zu einer anderen Website.
azworkspace-pages-address-needs-proxy = Nur eine Website auf eigenen Servern hat eine Adresse. Andere Websites öffnet man mit dem Freigabe-Link.
azworkspace-pages-vm-needs-proxy = Nur eine Website auf eigenen Servern kann Webserver nutzen.
azworkspace-pages-vm-not-a-vm = Dieser Server ist kein Webserver.
azworkspace-pages-link-needs-link = Diese Website liegt auf eigenen Servern und hat keinen Freigabe-Link.
azworkspace-pages-link-empty = Den Freigabe-Link einfügen.
azworkspace-pages-link-too-long = Ein Freigabe-Link hat höchstens { $max } Zeichen.
azworkspace-pages-link-spaces = Im Link steht ein Leerzeichen oder ein Zeilenumbruch. Ihn noch einmal einfügen, in einem Stück.
azworkspace-pages-link-not-https = Ein Freigabe-Link beginnt mit https://.
azworkspace-pages-link-credentials = Im Link steht ein Benutzername. Ein Freigabe-Link hat keinen.
azworkspace-pages-link-host = Die Adresse im Link ist kein Servername.
azworkspace-pages-link-query = Im Link steht ein ? vor dem #. Den Link so einfügen, wie er erstellt wurde.
azworkspace-pages-link-no-key = Dem Link fehlt der Teil nach dem #, er kann keine Website öffnen. Den ganzen Link einfügen.
azworkspace-pages-link-key = Hinter dem # fehlt der Schlüssel. Den vollständigen Freigabe-Link einfügen.
azworkspace-pages-link-manifest = Die Manifest-Adresse im Link muss mit https:// beginnen.
azworkspace-pages-version-unknown = Die Version { $version } steht nicht in der Liste.
azworkspace-pages-no-older = Es gibt keine ältere Version zum Zurückgehen.
azworkspace-pages-state-no-link = Noch kein Freigabe-Link
azworkspace-pages-state-link-ok = Online über Freigabe-Link
azworkspace-pages-state-no-address = Noch keine Adresse
azworkspace-pages-state-no-vm = Noch kein Webserver
azworkspace-pages-state-vm-down = { $vm } antwortet nicht
azworkspace-pages-state-vm-quiet = { $vm } prüfen
azworkspace-pages-state-cert-ended = Zertifikat abgelaufen
azworkspace-pages-state-cert-soon = { $days ->
    [0] Das Zertifikat läuft heute ab
    [one] Das Zertifikat läuft morgen ab
   *[other] Das Zertifikat läuft in { $days } Tagen ab
}
azworkspace-pages-state-no-version = Noch keine Version
azworkspace-pages-state-proxy-ok = Online
azworkspace-pages-vm-reporting = Meldet sich
azworkspace-pages-vm-no-report = Seit 2 Minuten keine Meldung
azworkspace-pages-vm-state-ok = Meldet sich
azworkspace-pages-vm-state-unknown = Noch nichts gehört
azworkspace-pages-clear-text = { $vm } kann den Inhalt dieser Website lesen.
azworkspace-pages-clear-text-many = Diese Server können den Inhalt dieser Website lesen: { $vms }.
azworkspace-pages-heal = { $count ->
    [one] Ein Eintrag der Website-Liste passte nicht mehr und wurde berichtigt.
   *[other] { $count } Einträge der Website-Liste passten nicht mehr und wurden berichtigt.
}

# Pages: the section, its tabs, the page, the sheets.
azworkspace-section-pages = Websites
azworkspace-view-pages = Websites
azworkspace-view-pages-vms = Webserver
azworkspace-view-links = Freigabe-Links
azworkspace-view-requests = Anfragen
# Die Anfragen: Personen senden dem Admin eine Seite
azworkspace-busy-requests = Anfragen werden gesucht
azworkspace-busy-requests-read = Website wird geprüft
azworkspace-busy-requests-approve = Website wird veröffentlicht
azworkspace-busy-requests-refuse = Die Antwort wird gesendet
azworkspace-requests-place = Gemeinsames Laufwerk
azworkspace-requests-folder = Ordner im gemeinsamen Laufwerk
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
azworkspace-requests-taken-name = Name gehört schon zu einem anderen Schlüssel
azworkspace-requests-removed = Von einer entfernten Person
azworkspace-requests-lost-device = Von einem verlorenen Gerät
azworkspace-requests-review = Prüfen
azworkspace-requests-open = Offen
azworkspace-requests-replaced = Durch neuere Anfrage ersetzt
azworkspace-requests-expired = Abgelaufen
azworkspace-requests-withdrawn = Zurückgezogen
azworkspace-requests-answered = Beantwortet
azworkspace-requests-unreadable = { $count ->
    [one] 1 Anfrage ist nicht lesbar.
   *[other] { $count } Anfragen sind nicht lesbar.
}
azworkspace-requests-more = Es gibt mehr Anfragen, als die Liste fasst.
azworkspace-requests-waiting = Freigegeben, nicht auf allen Servern
azworkspace-requests-following = Spätere Versionen gehen automatisch live
azworkspace-requests-ask-again = Wieder fragen
azworkspace-requests-did-ask-again = { $host }: Spätere Versionen fragen wieder.
azworkspace-requests-put = Veröffentlichen
azworkspace-requests-sheet = Verlangte Rechte
azworkspace-requests-checking = Die Website wird geprüft.
azworkspace-requests-not-checked = Die Website hat die Prüfung nicht bestanden.
azworkspace-requests-files = { $count ->
    [one] 1 Datei, { $size }
   *[other] { $count } Dateien, { $size }
}
azworkspace-requests-first = Erste Version
azworkspace-requests-compared-with = Verglichen mit Version { $version } vom { $date }: { $added } Dateien neu, { $changed } geändert, { $removed } entfernt
azworkspace-requests-older = Nicht neuer als die Live-Version
azworkspace-requests-nothing-new = Verlangt nichts Neues
azworkspace-requests-ends = Gültig bis { $date }
azworkspace-requests-other-owner = { $host } hat jetzt eine Website von { $name }.
azworkspace-requests-unknown-live = { $host } hat eine Website, Version { $version }, die dieser Computer nicht kennt. Freigeben ersetzt sie.
azworkspace-requests-unasked = Welche Website jetzt unter diesen Adressen liegt, ist nicht bekannt.
azworkspace-requests-takes-over = Die Website bekommt die gespeicherten Dateien und Geheimnisse, die die Server für diese Adresse aufbewahren.
azworkspace-requests-hidden = Die erste Version bleibt verborgen, bis Sie ihr einen Anteil der Besucher geben.
azworkspace-requests-new = Neu
azworkspace-requests-absent = Nicht verlangt: { $list }
azworkspace-requests-dropped = Nicht mehr verlangt
azworkspace-requests-opened = Nicht mehr geschlossen
azworkspace-requests-packages = Geänderte Pakete
azworkspace-requests-package-gone = { $name } entfernt
azworkspace-requests-goes-to = Geht an: { $networks }
azworkspace-requests-no-network = Noch liefert kein Server diese Website aus.
azworkspace-requests-compared = Ich habe den Code mit { $name } verglichen
azworkspace-requests-later = Spätere Versionen, die nichts Neues verlangen, gehen ebenfalls live
azworkspace-requests-despite = Trotzdem freigeben
azworkspace-requests-approve = Freigeben
azworkspace-requests-refuse-open = Ablehnen ...
azworkspace-requests-refuse = Ablehnen
azworkspace-requests-reason = Grund
azworkspace-requests-reason-placeholder = Preisliste veraltet
azworkspace-requests-back = Zurück
azworkspace-requests-followed = { $host }: Version { $version } verlangt nichts Neues und ist live.
azworkspace-requests-did-approve = { $host }: Version { $version } ist freigegeben und auf den Servern.
azworkspace-requests-did-no-server = { $host }: Version { $version } ist freigegeben. Noch liefert kein Server sie aus.
azworkspace-requests-did-missed = { $host }: Version { $version } ist freigegeben. Nicht erreicht: { $missed }
azworkspace-requests-did-unsure = { $host }: Version { $version } ist freigegeben. Keine Antwort von { $unsure }. Die Liste der Server zeigt, ob es angekommen ist.
azworkspace-requests-did-missed-and-unsure = { $host }: Version { $version } ist freigegeben. Nicht erreicht: { $missed }. Keine Antwort von { $unsure }. Die Liste der Server zeigt, ob es angekommen ist.
azworkspace-requests-did-refuse = { $host }: Version { $version } ist abgelehnt.
azworkspace-requests-did-unsaid = { $host }: Version { $version } ist beantwortet. Das Laufwerk hat die Antwort noch nicht angenommen; sie wird bei der nächsten Prüfung gesendet.
azworkspace-requests-no-server = Noch liefert kein Server { $host } aus.
azworkspace-requests-old-server = Ein Server hat ein älteres azproxy ohne Freigaben. Aktualisieren Sie ihn, und wählen Sie dann „Veröffentlichen“.
azworkspace-requests-err-off = Es ist kein Ordner festgelegt.
azworkspace-requests-err-folder = Der Ordner { $folder } ist nicht da.
azworkspace-requests-err-name = Geben Sie Ihren Namen ein
azworkspace-requests-err-reason = Geben Sie einen Grund ein
azworkspace-requests-err-compare = Vergleichen Sie zuerst den Code mit dem Absender.
azworkspace-requests-err-out = Der Absender wurde entfernt oder hat das Gerät verloren. Wählen Sie zuerst „Trotzdem freigeben“.
azworkspace-requests-err-out-place = Der Absender von { $host } wurde entfernt oder hat das Gerät verloren. Die Version kommt nicht auf die Server.
azworkspace-requests-err-more = Öffnen Sie zuerst die ganze Liste.
azworkspace-requests-lost = Version { $version } ist freigegeben, aber ihre Kopie ist nicht lesbar. Neues ist nicht markiert.
azworkspace-requests-err-changed = Die Anfrage hat sich geändert. Öffnen Sie sie erneut.
azworkspace-requests-err-elsewhere = Dieser Computer nimmt die Anfragen nicht mehr an. Wählen Sie „Anfragen annehmen“, um sie hier anzunehmen.
azworkspace-requests-err-other-admin = Ein anderer Schlüssel hat diese Anfragen angenommen. Beenden Sie die Annahme und beginnen Sie neu.
azworkspace-requests-err-key = Der Steuerschlüssel ist nicht verfügbar: { $why }
azworkspace-requests-err-drive = Das gemeinsame Laufwerk hat nicht geantwortet: { $why }
azworkspace-requests-err-gone = Die Website ist nicht mehr auf dem Laufwerk.
azworkspace-requests-err-other-file = Die Website auf dem Laufwerk ist nicht die, die gesendet wurde.
azworkspace-requests-err-too-large = Die Website ist zu groß: { $why }
azworkspace-requests-err-package = Die Website hat die Prüfung nicht bestanden: { $why }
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
azworkspace-asks-php-browser = Das PHP der Website läuft im Browser, und Besucher können den Code lesen
azworkspace-asks-function = Serverfunktion { $name } für { $who }: { $code } ({ $rest })
azworkspace-asks-function-in = bekommt { $list }
azworkspace-asks-function-set = der Server setzt { $list }
azworkspace-asks-function-out = antwortet { $list }
azworkspace-asks-function-most = bis zu { $list }
azworkspace-asks-who-anyone = alle
azworkspace-asks-who-user = angemeldete Besucher
azworkspace-asks-mail-self = den Besucher
azworkspace-asks-out-server = Die Serverfunktion { $name } erreicht { $host }
azworkspace-asks-out-app = Die App erreicht { $host }
azworkspace-asks-out-line = Über den Server zu { $host } ({ $kind }), für { $who }
azworkspace-asks-out-mail = Sendet Mails an { $to }, bis zu { $visitor } je Besucher und { $site } für die Website
azworkspace-asks-exposed = Offen für andere
azworkspace-asks-closed = Geschlossen
azworkspace-asks-closed-deny = Niemand erreicht { $path }
azworkspace-asks-closed-preview = Nur ein Vorschau-Link erreicht { $path }
azworkspace-asks-closed-limit = Grenze für { $path }: { $visitor } je Adresse, { $site } für die Website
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
azworkspace-asks-browser-app = App im Browser des Besuchers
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
azworkspace-asks-read-by = Seiten auf { $host } dürfen die Antworten lesen
azworkspace-asks-writes = Schreibt
azworkspace-asks-reads = Liest
azworkspace-asks-tables = Tabellen: { $tables }
azworkspace-asks-columns = Spalten: { $columns }
azworkspace-asks-all-columns = Spalten: alle
azworkspace-asks-no-texts = Der Text der Anweisungen wurde nicht mitgesendet.
azworkspace-asks-show-all = Alle zeigen
azworkspace-asks-more = { $count } weitere
azworkspace-pages-add = Website hinzufügen
azworkspace-pages-empty = Noch keine Website
azworkspace-pages-beside = Auch auf Ihren Servern
azworkspace-pages-visit = Ansehen
azworkspace-networks-apps-alone = In { $count } Netzwerken: führt seine Apps allein aus
azworkspace-pages-none-open = Website wählen
azworkspace-pages-served-by-link = Über Freigabe-Link
azworkspace-pages-no-address-short = Noch keine Adresse
azworkspace-pages-detail-mode = Hosting
azworkspace-pages-address-title = Adresse
azworkspace-pages-address-none = Noch keine Adresse
azworkspace-pages-address-set = Adresse festlegen
azworkspace-pages-address-change = Adresse ändern
azworkspace-pages-vms-title = Webserver
azworkspace-pages-vms-none = Noch kein Webserver. Fügen Sie einen unter Webserver hinzu.
azworkspace-pages-dns-title = DNS-Einträge für { $zone }
azworkspace-pages-dns-title-none = DNS-Einträge
azworkspace-pages-dns-none = Legen Sie zuerst eine Adresse fest und wählen Sie einen Webserver.
azworkspace-pages-dns-copy = DNS-Einträge kopieren
azworkspace-pages-link-title = Freigabe-Link
azworkspace-pages-link-none = Noch kein Freigabe-Link.
azworkspace-pages-link-add = Freigabe-Link einfügen
azworkspace-pages-link-new = Neuen Link einfügen
azworkspace-pages-link-remove = Link entfernen
azworkspace-pages-link-tail = Schlüssel endet auf { $tail }
azworkspace-pages-link-store = Gespeichert bei { $store }
azworkspace-pages-link-from = Hinzugefügt { $date }
azworkspace-pages-link-field = Freigabe-Link
azworkspace-pages-link-placeholder = https://
azworkspace-pages-link-note = Jeder mit dem Link kann die Website öffnen.
azworkspace-pages-link-go = Diesen Link verwenden
azworkspace-pages-versions-title = Versionen
azworkspace-pages-versions-none = Noch keine Version
azworkspace-pages-version-day = { $label }, { $date }
azworkspace-pages-version-live = Aktiv
azworkspace-pages-versions-roll-back = Version wiederherstellen
azworkspace-pages-versions-all = Alle Versionen
azworkspace-pages-make-live = Aktiv schalten
azworkspace-pages-rename = Umbenennen
azworkspace-pages-pause = Pausieren
azworkspace-pages-go-on = Weiter anzeigen
azworkspace-pages-state-paused = Pausiert
azworkspace-pages-state-paused-partly = Auf { $count } von { $all } Servern pausiert
azworkspace-pages-remove = Entfernen
azworkspace-pages-sheet-page = Website
azworkspace-pages-sheet-add = Website hinzufügen
azworkspace-pages-sheet-rename = Website umbenennen
azworkspace-pages-sheet-address = Adresse der Website
azworkspace-pages-sheet-link = Freigabe-Link
azworkspace-pages-sheet-versions = Versionen
azworkspace-pages-sheet-remove = Website entfernen
azworkspace-pages-file = Datei
azworkspace-pages-file-placeholder = Site.sdt
azworkspace-pages-name = Name
azworkspace-pages-name-opt = Name (optional)
azworkspace-pages-name-placeholder = Firmenseite
azworkspace-pages-address = Adresse
azworkspace-pages-address-placeholder = www.example.org
azworkspace-pages-pick-vms = Webserver
azworkspace-pages-add-go = Website hinzufügen
azworkspace-pages-rename-go = Umbenennen
azworkspace-pages-address-go = Adresse speichern
azworkspace-pages-remove-title = { $name } entfernen?
azworkspace-pages-remove-lead = Entfernt die Website aus der Liste. Die Datei bleibt im Ordner.
azworkspace-pages-remove-go = Website entfernen
azworkspace-pages-address-old = { $host } antwortet weiter auf Ihren Servern. Im Terminal: { $command }
azworkspace-pages-remove-lead-served = Nimmt { $host } von Ihren Servern und aus der Liste. Die Adresse antwortet dann nicht mehr. Die Datei bleibt im Ordner.
azworkspace-pages-remove-offline = Offline nehmen
azworkspace-pages-remove-list = Nur aus der Liste entfernen
azworkspace-pages-remove-list-note = Nur aus der Liste entfernen: Ihre Server zeigen die Website weiter an, und ein neues Datenbank-Passwort erreicht sie nicht.
azworkspace-pages-vm-add = Webserver hinzufügen
azworkspace-pages-vms-empty = Noch kein Webserver
azworkspace-pages-vm-open = Öffnen
azworkspace-pages-vm-serves = { $count ->
    [0] Liefert keine Website aus
    [one] Liefert eine Website aus
   *[other] Liefert { $count } Websites aus
}
azworkspace-pages-vm-version = Version { $version }
azworkspace-pages-vm-no-version = Noch nicht installiert
azworkspace-pages-links-empty = Noch keine geteilte Website.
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
azworkspace-port25-ticket-title = Text des Tickets
azworkspace-port25-ticket-english = Das Ticket ist auf Englisch.
azworkspace-port25-copy = Ticket kopieren
azworkspace-port25-send-for-me = Ticket senden
azworkspace-port25-purpose = Verwendungszweck (auf Englisch)
azworkspace-port25-purpose-placeholder = Small business mail server
azworkspace-port25-contact = Vor- und Nachname
azworkspace-port25-contact-placeholder = Ada Lovelace
azworkspace-port25-volume = E-Mails pro Tag
azworkspace-port25-volume-placeholder = 200
azworkspace-port25-filed = Als gesendet markieren
azworkspace-port25-not-filed = Doch nicht eingereicht
azworkspace-port25-waiting = Ticket { $ago } eingereicht. Azlin prüft alle vier Stunden erneut.
azworkspace-port25-gave-up = Ticket { $ago } eingereicht. Port 25 ist noch gesperrt. Den Anbieter fragen, was passiert ist, oder die E-Mails über ein Relay senden.
azworkspace-port25-sent-no-number = Die App hat { $ago } ein Ticket gesendet. Der Anbieter hat keine Nummer genannt.
azworkspace-port25-sent-number = Die App hat Ticket { $id } { $ago } gesendet.
azworkspace-port25-filed-now = Vermerkt. Azlin prüft in vier Stunden erneut.
azworkspace-port25-copied = Das Ticket ist kopiert.
azworkspace-port25-no-ticket = Für diesen Anbieter gibt es keinen Ticket-Text.
azworkspace-port25-needs-server = Fügen Sie zuerst einen Mailserver hinzu.
azworkspace-port25-needs-domain = Fügen Sie zuerst eine Domain hinzu.
azworkspace-port25-failed = Port 25 ließ sich nicht prüfen. Prüfen Sie, ob der Server läuft, und versuchen Sie es erneut.
azworkspace-port25-not-saved = Azlin konnte diese Seite nicht im Workspace-Ordner speichern. Es fragt beim nächsten Mal wieder.
azworkspace-port25-line-shut = Der Server kann E-Mails empfangen, aber noch nicht senden. Den Reiter Versand öffnen.
azworkspace-port25-line-waiting = Der Server kann noch nicht senden. Das Ticket ist eingereicht. Azlin prüft alle vier Stunden erneut.
azworkspace-port25-line-gave-up = Der Server kann immer noch keine E-Mails senden. Das Ticket wurde vor 30 Tagen eingereicht.
azworkspace-port25-send-title = Ticket senden
azworkspace-port25-send-heading = Ticket an { $provider } senden
azworkspace-port25-preview-intro = Azlin sendet das an { $provider }.
azworkspace-port25-key-from-ticket = Es nutzt den Schlüssel, der für Tickets gespeichert wurde.
azworkspace-port25-key-from-order = Es nutzt den Schlüssel, der zum Bestellen von Servern gespeichert wurde.
azworkspace-port25-key-scope = Nötige Berechtigung: { $scope }
azworkspace-port25-key-wider = Das ist mehr, als das Bestellen von Servern braucht. Einen Schlüssel nur dafür machen, oder die Support-Seite nutzen.
azworkspace-port25-send-again-warning = Diesem Anbieter wurde schon ein Ticket gesendet. Wird jetzt gesendet, wird ein zweites geöffnet.
azworkspace-port25-send-now = Jetzt senden
azworkspace-port25-send-another = Weiteres Ticket senden
azworkspace-port25-other-key = Anderen Schlüssel nutzen
azworkspace-port25-forget-key = Schlüssel vergessen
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
azworkspace-port25-key-keyring = Der Schlüsselbund konnte den Schlüssel für { $provider } nicht lesen oder speichern. Es wurde nichts geändert.
azworkspace-port25-key-unreadable = Der für { $provider } gespeicherte Schlüssel lässt sich nicht lesen. Ihn vergessen und den Schlüssel neu einfügen.
azworkspace-port25-key-wrong = Dieser Schlüssel passt nicht zu { $provider }. Nicht gesendet.
azworkspace-port25-send-none = { $provider } nimmt von hier keine Tickets an. Kopieren Sie den Text und senden Sie ihn auf der Support-Seite.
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
azworkspace-vmp-role-lead = Zweck
azworkspace-vmp-list-title = Anbieter für { $role }
azworkspace-vmp-light-help = Was bedeutet diese Ampel?
azworkspace-vmp-light-title = Zu dieser Ampel
azworkspace-vmp-light-none = Zu diesem Anbieter gibt es noch nichts zu sagen.
azworkspace-vmp-light-unsure = (nicht sicher)
azworkspace-vmp-way-api = In Azlin bestellen
azworkspace-vmp-way-guided = Beim Anbieter bestellen
azworkspace-vmp-way-facts = Nur zum Vergleichen
azworkspace-vmp-from = Ab { $price } { $currency } pro Monat
azworkspace-vmp-see-offers = Angebote zeigen
azworkspace-vmp-guided-open = Starten
azworkspace-vmp-offers-title = Angebote bei { $provider }
azworkspace-vmp-size = { $cpus } CPU, { $ram } GB Arbeitsspeicher, { $disk } GB Festplatte
azworkspace-vmp-price-month = { $price } { $currency } pro Monat
azworkspace-vmp-badge-cheapest = Am günstigsten
azworkspace-vmp-badge-recommended = Empfohlen
azworkspace-vmp-badge-no-mail = Kann keine Mail senden
azworkspace-vmp-choose = Wählen
azworkspace-vmp-token-kept = Das Token liegt im Schlüsselbund dieses Computers.
azworkspace-vmp-token-session = Das Token bleibt gespeichert, bis Sie Azlin schließen. Der Schlüsselbund hat es nicht angenommen.
azworkspace-vmp-forget-token = Token vergessen
azworkspace-vmp-reload = Neu lesen
azworkspace-vmp-hide-out = Vergriffenes ausblenden
azworkspace-vmp-europe = Nur Europa
azworkspace-vmp-sort-cheapest = Günstigste zuerst
azworkspace-vmp-sort-place = Nach Standort
azworkspace-vmp-no-offers = Nichts passt. Die Filter ändern.
azworkspace-vmp-hidden = Nicht angezeigte Angebote: { $count }.
azworkspace-vmp-back = Zurück zu den Anbietern
azworkspace-vmp-token-title = Token für { $provider }
azworkspace-vmp-token-label = Token
azworkspace-vmp-token-placeholder = Token einfügen
azworkspace-vmp-token-go = Token speichern
azworkspace-vmp-token-forgotten = Das Token für { $provider } wurde von diesem Computer entfernt. Bei { $provider } gilt es weiter, bis es dort gelöscht wird.
azworkspace-vmp-token-read-only = Dieses Token für { $provider } darf nur lesen. Erstellen Sie eines, das lesen und schreiben darf.
azworkspace-vmp-no-token = Für { $provider } gibt es keinen Token. Zuerst einen einfügen.
azworkspace-vmp-confirm-title = Bestellung bestätigen
azworkspace-vmp-confirm-delete = Mit dem Löschen des Servers beim Anbieter endet die Rechnung.
azworkspace-vmp-caps = Grenzen: { $one } { $currency } für einen Server, { $all } { $currency } für alle Server, die Azlin bestellt.
azworkspace-vmp-label-provider = Anbieter
azworkspace-vmp-label-place = Standort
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
azworkspace-vmp-look-again = Erneut prüfen
azworkspace-vmp-dismiss = Bestellung schließen
azworkspace-vmp-dismiss-note = Das erst drücken, wenn im Konto nachgesehen wurde und dort kein Server ist.
azworkspace-vmp-dismissed = Die Bestellung wurde geschlossen.
azworkspace-vmp-dismiss-none = Zu dieser Bestellung gibt es einen Server. Die Bestellung lässt sich hier nicht schließen.
azworkspace-vmp-set-up = Server einrichten
azworkspace-vmp-end = Server löschen
azworkspace-vmp-ending = Server wird gelöscht
azworkspace-vmp-busy-end = Server wird beendet
azworkspace-vmp-end-none = Diesen Server gibt es nicht mehr.
azworkspace-vmp-end-on-it = Auf diesem Server
azworkspace-vmp-end-price = Er kostet { $price } { $currency } im Monat. { $provider } kann den angefangenen Monat noch berechnen.
azworkspace-vmp-end-type = Geben Sie zur Bestätigung { $name } ein.
azworkspace-vmp-end-name = Name des Servers
azworkspace-vmp-end-name-placeholder = Name eingeben
azworkspace-vmp-end-go = Server löschen
azworkspace-vmp-end-console = { $provider } öffnen
azworkspace-vmp-end-gone = Löschung bestätigen
azworkspace-vmp-end-not-allowed = Nur Administratoren des Arbeitsbereichs können Server löschen.
azworkspace-vm-end-mismatch = { $name } hat sich geändert, seit dies geöffnet wurde. Es wurde nichts gelöscht. Öffnen Sie es noch einmal.
azworkspace-vm-end-not-known = { $provider } kennt mit dem hier hinterlegten Token keinen Server { $name }. Er kann zu einem anderen Projekt oder Konto gehören und weiter Geld kosten. Sehen Sie bei { $provider } nach.
azworkspace-vmp-ended = { $name } ist gelöscht. { $provider } berechnet ihn nicht mehr.
azworkspace-vmp-end-failed = { $provider } hat { $name } nicht gelöscht: { $why } Versuchen Sie es noch einmal.
azworkspace-vm-on-mail = { $count ->
    [one] Die Mail von { $domains }, mit einem Postfach
   *[other] Die Mail von { $domains }, mit { $count } Postfächern
}
azworkspace-vm-on-pages = Nur dieser Server liefert { $pages } aus
azworkspace-vm-on-pages-shared = Andere Server liefern { $pages } weiter aus
azworkspace-vm-on-runner = Führt Builds und Tests aus
azworkspace-vm-ended-names = Der Server ist beendet. Diese Namen zeigen noch auf ihn: { $names }. Ändern Sie sie dort, wo Ihre Domain verwaltet wird.
azworkspace-vmp-cancel-at = Bei { $provider } kündigen…
azworkspace-vmp-open-server = Server öffnen
azworkspace-vmp-no-key = Azlin hat keinen Schlüssel für den neuen Server. Das Angebot noch einmal wählen.
azworkspace-vmp-no-address = Der Anbieter hat die Adresse des Servers noch nicht gemeldet. Prüfen Sie es in einer Minute erneut.
azworkspace-vmp-ssh-late = { $name } läuft, aber sein SSH-Port antwortet noch nicht. Die Einrichtung versucht es von selbst noch einmal.
azworkspace-vmp-server-added = { $name } gehört jetzt zu den Servern. Den Host-Schlüssel prüfen, um weiterzumachen.
azworkspace-vmp-price-changed = Der Preis hat sich auf { $price } { $currency } im Monat geändert. Keine Bestellung aufgegeben. Das neue Angebot lesen und noch einmal bestätigen.
azworkspace-vmp-not-allowed = Nur Admins des Arbeitsbereichs können Server bestellen.
azworkspace-vmp-plan-unknown = Azlin kennt diesen Tarif nicht. Nicht geöffnet.
azworkspace-vmp-address-empty = Zuerst die Adresse des Servers einfügen.
azworkspace-vmp-guided-title = { $provider }: auf seiner Seite bestellen
azworkspace-vmp-guided-step-place = 1. Standort wählen
azworkspace-vmp-guided-step-key = 2. Öffentlichen Schlüssel kopieren
azworkspace-vmp-guided-key-wait = Schlüssel wird erstellt
azworkspace-vmp-guided-step-order = 3. Auf der Seite des Anbieters bestellen
azworkspace-vmp-guided-key-paste = Fügen Sie den öffentlichen Schlüssel in das Feld für den SSH-Schlüssel ein.
azworkspace-vmp-guided-step-address = 4. Adresse einfügen
azworkspace-vmp-guided-step-watch = 5. Bestand beobachten (optional)
azworkspace-vmp-watch-info = Prüft die Bestellseite alle fünf Minuten, solange diese Seite offen ist.
azworkspace-vmp-watch = Bestand beobachten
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
azworkspace-relay-setup = Relay einrichten
azworkspace-relay-through = Die E-Mails dieser Domain gehen über { $name }: { $host }, Port { $port }.
azworkspace-relay-copy-include = { $include } kopieren
azworkspace-relay-include-copied = Kopiert. Dem SPF-Eintrag der Domain hinzufügen.
azworkspace-relay-no-include = Dieses Relay braucht keine Änderung am SPF-Eintrag.
azworkspace-relay-test = Relay testen
azworkspace-relay-change = Relay ändern
azworkspace-relay-off = Wieder direkt senden
azworkspace-relay-need-server = Zuerst den Mailserver einrichten. Das Relay wird auf diesem Server eingestellt.
azworkspace-relay-busy-test = Relay wird getestet
azworkspace-relay-busy-on = Relay wird getestet
azworkspace-relay-busy-off = Direkter Versand wird wiederhergestellt
azworkspace-relay-on = Die E-Mails von { $domain } gehen jetzt über das Relay.
azworkspace-relay-direct-again = Die E-Mails von { $domain } werden wieder direkt gesendet. Der Schlüssel des Relays ist von diesem Computer entfernt.
azworkspace-relay-direct-again-keyring = Die E-Mails von { $domain } werden wieder direkt gesendet. Der Schlüssel des Relays konnte nicht aus dem Schlüsselbund dieses Computers entfernt werden.
azworkspace-relay-not-saved = Das Relay ist auf dem Server eingeschaltet. Azlin konnte die Einstellung nicht im Arbeitsordner speichern.
azworkspace-relay-secret-missing = Der Schlüssel des Relays von { $domain } ist nicht im Schlüsselbund dieses Computers. Wählen Sie „Relay ändern“, und fügen Sie ihn neu ein.
azworkspace-relay-pick-first = Zuerst ein Relay wählen.
azworkspace-relay-sheet-title = Relay einrichten
azworkspace-relay-form-heading = Relay für { $domain }
azworkspace-relay-steps = Beim Relay anmelden, dann die Zugangsdaten hier einfügen.
azworkspace-relay-which = Welches Relay?
azworkspace-relay-own = Mein eigenes Relay
azworkspace-relay-get-own = Die Betreiber des Relays nach Host, Port, Benutzername und Schlüssel oder Passwort fragen.
azworkspace-relay-unverified = Nicht alles zu { $name } wurde mit den eigenen Seiten des Dienstes verglichen: { $what }. Mit der Seite des Dienstes vergleichen.
azworkspace-relay-fact-host = Host
azworkspace-relay-fact-ports = Ports
azworkspace-relay-fact-login = Anmeldung
azworkspace-relay-fact-regions = Regionen
azworkspace-relay-fact-spf = SPF-Eintrag
azworkspace-relay-fact-other = weitere Einstellungen
azworkspace-relay-signup = Bei { $name } registrieren
azworkspace-relay-docs = SMTP-Seite von { $name }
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
azworkspace-relay-plan-unsafe = Ein Wert des Relays lässt sich nicht sicher in die Einstellung übernehmen. Es wurde nichts geändert.
azworkspace-relay-apply-failed = Der Server hat die Relay-Einstellung nicht angenommen: { $detail }
azworkspace-port25-use-relay = Stattdessen Relay nutzen

# Mail: der Tab Ruf
azworkspace-view-reputation = Zustellbarkeit
azworkspace-busy-reputation = Zustellbarkeit wird geprüft
azworkspace-rep-title = Zustellbarkeit von { $domain }
azworkspace-rep-not-looked = Noch nicht geprüft
azworkspace-rep-need-server = Zuerst den Mailserver einrichten. Die Prüfung läuft über diesen Server.
azworkspace-rep-look-failed = Der Server konnte nach den Sperrlisten und den Zustellraten nicht gefragt werden.
azworkspace-rep-relay-note = Diese Domain sendet über ein Relay. Es zählen die Adressen des Relays.
azworkspace-rep-no-ip = Azlin kennt die öffentliche IP des Servers noch nicht; Reverse-DNS und Sperrlisten wurden übersprungen.
azworkspace-rep-dmarc-skipped = { $count ->
    [one] Ein unlesbarer Bericht wurde übersprungen.
   *[other] { $count } unlesbare Berichte wurden übersprungen.
}
azworkspace-rep-fix-dns = DNS-Einträge öffnen
azworkspace-rep-open-list = { $list } öffnen
azworkspace-rep-cards-title = Bewertung bei großen Anbietern
azworkspace-rep-card-open = { $title } öffnen

# ---- the copy to the drive: what the user gives, the four steps ----
azworkspace-drive-title = Mail-Sicherung ins Laufwerk
azworkspace-drive-info = Der Server braucht den Bucket, die Region und den öffentlichen Schlüssel des Laufwerks.
azworkspace-drive-enter = Angaben eintragen
azworkspace-drive-summary = Bucket { $bucket }, Region { $region }, Schlüssel { $key }.
azworkspace-drive-run = Sicherung einrichten
azworkspace-drive-run-again = Erneut ausführen
azworkspace-drive-change = Ändern
azworkspace-drive-remove = Entfernen
azworkspace-drive-open-names = DNS-Einträge öffnen
azworkspace-drive-waiting = Noch sind nicht alle DNS-Einträge Ihrer Domain sichtbar. Fügen Sie die fehlenden hinzu und starten Sie die Schritte erneut.
azworkspace-drive-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen die Sicherung einrichten.
azworkspace-busy-drive = Mail-Sicherung wird eingerichtet
azworkspace-drive-done = Die Mail-Sicherung ist auf dem Server eingerichtet.
azworkspace-drive-wait-names = Die Schritte haben vor den DNS-Einträgen angehalten. Fügen Sie sie hinzu und starten Sie die Schritte erneut.
azworkspace-drive-saved = Gespeichert. Drücken Sie „Sicherung einrichten“, um die Schritte auszuführen.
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
azworkspace-drive-names-none = Ihre Domain hat noch keine DNS-Einträge für E-Mail. Installieren Sie zuerst den Mailserver.
azworkspace-drive-sheet-form = Angaben für die Sicherung
azworkspace-drive-sheet-remove = Angaben entfernen
azworkspace-drive-bucket = Bucket
azworkspace-drive-bucket-placeholder = zum Beispiel mail-drops
azworkspace-drive-region = Region
azworkspace-drive-region-placeholder = auto
azworkspace-drive-key = Öffentlicher Schlüssel des Laufwerks
azworkspace-drive-key-placeholder = Schlüssel oder Text von drop.json einfügen
azworkspace-drive-key-kept = Ein Schlüssel ist gespeichert ({ $key }). Das Feld leer lassen, um ihn zu behalten.
azworkspace-drive-folder = Laufwerksordner auf diesem Computer (optional)
azworkspace-drive-folder-placeholder = zum Beispiel /home/anna/AzDrive/team
azworkspace-drive-save = Speichern
azworkspace-drive-remove-lead = Entfernt Bucket, Region, Schlüssel und Ordner aus der App. Was der Server schon hat, bleibt dort.
azworkspace-drive-remove-go = Entfernen

# ---- Hochladeschlüssel des Mailservers (ws_drive_key.rs) ----
azworkspace-drive-done-no-key = Die Schritte sind erledigt. Der Upload-Schlüssel fehlt noch.
azworkspace-busy-drive-key = Upload-Schlüssel wird geändert
azworkspace-drive-key-missing = Upload-Schlüssel fehlt
azworkspace-drive-key-add = Upload-Schlüssel hinzufügen
azworkspace-drive-key-there = Upload-Schlüssel mit der Endung { $key }, hinzugefügt { $ago }.
azworkspace-drive-key-change = Schlüssel ändern
azworkspace-drive-key-take = Schlüssel entfernen
azworkspace-drive-sheet-upload-key = Upload-Schlüssel für den Server
azworkspace-drive-sheet-take-key = Upload-Schlüssel entfernen
azworkspace-drive-key-rights = Rechte kopieren
azworkspace-drive-key-rights-copied = Die Rechte wurden kopiert.
azworkspace-drive-key-id = Schlüssel-ID
azworkspace-drive-key-id-placeholder = Schlüssel-ID einfügen
azworkspace-drive-key-secret = Geheimer Schlüssel
azworkspace-drive-key-secret-placeholder = Geheimen Schlüssel einfügen
azworkspace-drive-key-go = Zum Server hinzufügen
azworkspace-drive-key-given = Der Upload-Schlüssel funktioniert. Die Mail-Sicherung läuft.
azworkspace-drive-key-changed = Der neue Upload-Schlüssel funktioniert. Löschen Sie den Schlüssel mit der Endung { $key } bei Ihrem Speicher.
azworkspace-drive-key-taken = Die Kopie wurde angehalten. Löschen Sie den Schlüssel mit der Endung { $key } bei Ihrem Speicher.
azworkspace-drive-key-take-lead = Die Mail-Sicherung hält an. Die E-Mails bleiben auf dem Server und im Speicher.
azworkspace-drive-key-end-it = Löschen Sie danach den Schlüssel mit der Endung { $key } bei Ihrem Speicher.
azworkspace-drive-key-bad = { $field ->
    [id] Die Schlüssel-ID ist leer oder enthält ein ungültiges Zeichen.
    [secret] Der geheime Schlüssel ist leer oder enthält ein ungültiges Zeichen.
   *[other] Der Schlüssel ist ungültig.
}
azworkspace-drive-key-no-link = Führen Sie zuerst die Schritte der Kopie aus.
azworkspace-drive-key-no-seal = Der Server kann den Schlüssel nicht verschlüsselt speichern. Er braucht systemd 250 oder neuer.
azworkspace-drive-key-not-loaded = Das Sicherungsprogramm ist mit dem Schlüssel nicht gestartet.
azworkspace-drive-key-failed = Der Server hat den Schlüssel nicht angenommen (Code { $code }).
azworkspace-drive-key-denied = Der Speicher hat den Schlüssel abgelehnt.
azworkspace-drive-key-ended = Der Upload-Schlüssel ist abgelaufen.
azworkspace-drive-key-wide = Dieser Schlüssel darf mehr, als E-Mail-Kopien hinzuzufügen. Der Server behält ihn nicht. Löschen Sie ihn bei Ihrem Speicher.
azworkspace-drive-key-old-program = Das Sicherungsprogramm auf dem Server ist zu alt. Führen Sie die Schritte erneut aus.
azworkspace-drive-key-stuck = Der Server hat die Änderung nicht übernommen. Prüfen Sie den Server und fügen Sie den Schlüssel dann erneut hinzu.
azworkspace-drive-key-busy = Der Server arbeitet noch an der vorigen Änderung. Versuchen Sie es in einer Minute erneut.
azworkspace-drive-key-not-running = Der Speicher nimmt den Schlüssel an, aber das Sicherungsprogramm läuft nicht weiter. Der Schlüssel wurde nicht übernommen.
azworkspace-drive-key-still-running = Das Sicherungsprogramm wurde nicht beendet. Starten Sie den Server neu.

# ---- Ein Postfach aus dem Speicher zurückholen (ws_mail_back.rs) ----
azworkspace-back-ask = E-Mails zurückholen
azworkspace-back-sheet = E-Mails zurückholen
azworkspace-back-mailbox-first = Ein gelöschtes Postfach muss zuerst unter Postfächer neu angelegt werden.
azworkspace-back-go = Wiederherstellen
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
azworkspace-team-mail-tell = Postfächer an AzMail senden
azworkspace-team-mail-told = AzMail kennt die Postfächer von { $domain }.
azworkspace-team-mail-others = Im Laufwerk stehen Postfächer, die dieser Arbeitsbereich nicht kennt ({ $count }). Mit Ihrer Liste vergisst AzMail sie.
azworkspace-back-sign-in = Öffnen Sie das Laufwerk zuerst auf diesem Computer in AzDrive.
azworkspace-back-no-key = Dieser Computer hat keinen Schlüssel für das Laufwerk. Öffnen Sie es zuerst in AzDrive.
azworkspace-back-keyring = Der Schlüsselbund dieses Computers hat nicht geantwortet.
azworkspace-back-storage = Der Speicher hat eine unlesbare Antwort gegeben.
azworkspace-back-no-rule = Der Server kopiert dieses Postfach nicht. Führen Sie die Schritte der Kopie erneut aus.
azworkspace-back-password = Der Server hat kein Passwort für dieses Postfach. Erstellen Sie unter Postfächer eines.
azworkspace-back-quota = Der Mailserver nimmt gerade keine weiteren Nachrichten an. Versuchen Sie es in einer Stunde erneut.
azworkspace-back-not-started = Die E-Mails sind zurück, aber das Sicherungsprogramm ist nicht wieder gestartet. Drücken Sie „Jetzt prüfen“.
azworkspace-back-failed = Der Server hat die E-Mails nicht angenommen (Code { $code }).

# ---- deleting an empty group ----
azworkspace-groups-delete = Löschen
azworkspace-groups-sheet-delete = Gruppe löschen
azworkspace-groups-delete-title = { $name } löschen?
azworkspace-groups-delete-lead = Die Gruppe ist leer. Soll sie bleiben und nur keine neuen Mitglieder bekommen, stattdessen archivieren.
azworkspace-groups-delete-warning = Eine gelöschte Gruppe lässt sich nicht zurückholen.
azworkspace-groups-delete-go = Gruppe löschen
azworkspace-groups-deleted = { $name } wurde gelöscht

# ---- der Ordner der signierten Dateien ----
azworkspace-publish-folder = Ordner: { $folder }
azworkspace-publish-no-folder = Ihr Laufwerk hat noch keinen Ordner. Geben Sie ihn unter „Mail“ > „Sicherung“ an.
azworkspace-publish-give-folder = Ordner wählen
azworkspace-publish-needs-folder = Zuerst den Ordner des Laufwerks wählen.
azworkspace-runners-publish-failed = Die Einstellungen konnten nicht nach { $folder } geschrieben werden. Grund: { $why }.
azworkspace-runners-publish-folder-missing = Der Ordner { $folder } ist nicht da.

# ---- Gäste in Gruppen (ws_groups_ui.rs) ----
azworkspace-groups-guests-title = Gäste in Gruppen
azworkspace-groups-guests-switch = Gäste zählen zu den Gruppen über ihrem Projekt
azworkspace-groups-guests-on = Ein Gast eines Projekts ist auch im Team und in der Abteilung, die es enthalten, wie jede andere Person.
azworkspace-groups-guests-off = Ein Gast ist nur in den Gruppen, in die er aufgenommen wurde, und in keiner darüber.
azworkspace-groups-guests-owner-only = Nur Inhaber des Arbeitsbereichs dürfen das ändern.
azworkspace-groups-guests-set-up = Ein Gast zählt jetzt zu den Gruppen über seinem Projekt.
azworkspace-groups-guests-set-stay = Ein Gast bleibt jetzt in den Gruppen, in die er aufgenommen wurde.

## Das Upgrade des Mailservers (die Karte und das Blatt auf dem Tab Versionen)
azworkspace-upgrade-card-title = Mailserver-Upgrade
azworkspace-upgrade-card-available = { $newest } ist verfügbar
azworkspace-upgrade-card-open = Upgrade…
azworkspace-upgrade-card-none = Alles ist aktuell.
azworkspace-upgrade-card-unknown = Die Version auf dem Server ist unbekannt.
azworkspace-upgrade-card-look = Server prüfen
azworkspace-upgrade-card-running = Ein Upgrade läuft.
azworkspace-upgrade-card-show = Schritte zeigen
azworkspace-upgrade-card-pending = Hier wurde ein Upgrade begonnen. Es ist vielleicht nicht beendet.
azworkspace-upgrade-title = Mailserver-Upgrade
azworkspace-upgrade-looking = Serverstatus wird geprüft, ohne Änderungen
azworkspace-upgrade-list-lead = Auf dem Server gefunden
azworkspace-upgrade-row-answers = Server antwortet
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
azworkspace-upgrade-stage-replaced = Die neue Version wurde installiert.
azworkspace-upgrade-stage-started = Die neue Version wurde gestartet.
azworkspace-upgrade-stage-rolling-back = Rollback gestartet
azworkspace-upgrade-resume = Upgrade fortsetzen
azworkspace-upgrade-back = Upgrade rückgängig machen…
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
azworkspace-upgrade-change-resume-back = Azlin beendet das Zurücksetzen auf { $from }.
azworkspace-upgrade-resume-go = Upgrade fortsetzen
azworkspace-upgrade-back-title = Zurück zu Version { $from }
azworkspace-upgrade-change-back = Azlin setzt { $from } wieder ein.
azworkspace-upgrade-change-back-data = War die neue Version schon installiert, wird Ihre Mail aus der Sicherung wiederhergestellt. Mail, die seitdem ankam, liegt dann nur in dem Ordner, der beiseitegelegt wird. Gelöscht wird nichts.
azworkspace-upgrade-change-back-open = Port 25 wird wieder geöffnet.
azworkspace-upgrade-back-go = Upgrade rückgängig machen
azworkspace-upgrade-went-back = Die alte Version { $version } läuft wieder, mit der Mail wie vorher.
azworkspace-upgrade-running-note = Die App offen lassen. Eingehende Mail wartet bei den Absendern.
azworkspace-upgrade-hide = Ausblenden
azworkspace-upgrade-nothing-changed = Auf dem Server wurde nichts geändert.
azworkspace-upgrade-look-again = Erneut prüfen
azworkspace-upgrade-lost-note = Verbindung während des Upgrades abgebrochen. Der Vorgang läuft auf dem Server möglicherweise noch: den Status direkt dort prüfen.
azworkspace-upgrade-look-server = Server prüfen
azworkspace-upgrade-no-key = Dieser Server hat noch keinen Schlüssel.
azworkspace-upgrade-busy-look = Server wird geprüft
azworkspace-upgrade-busy-run = Mailserver wird aktualisiert

## Der Umzug des DNS zu Cloudflare (die Karte auf der Seite der Namen und das Blatt darüber)
azworkspace-move-title = DNS zu Cloudflare umziehen
azworkspace-move-domain = Domain: { $domain }
azworkspace-move-stepline = Schritt { $n } von { $total }: { $name }
azworkspace-move-step-lines = DNS-Einträge kopieren
azworkspace-move-step-servers = Nameserver ändern
azworkspace-move-step-wait = Auf DNS warten
azworkspace-move-step-check = DNS-Einträge prüfen
azworkspace-move-opening = Gespeicherter Stand wird gelesen
azworkspace-move-starting = Token wird geprüft, Domain hinzugefügt, alte DNS-Einträge werden gelesen. Das dauert etwa eine Minute.
azworkspace-move-copying = DNS-Einträge werden bei Cloudflare hinzugefügt
azworkspace-move-does-title = Ablauf
azworkspace-move-does-info = Cloudflare beantwortet das DNS für { $domain }. Die Domain bleibt bei ihrem Registrar. Nur die Nameserver ändern sich.
azworkspace-move-does-zone = Fügt die Domain { $domain } bei Cloudflare hinzu. Für Besucher ändert sich noch nichts.
azworkspace-move-does-read = Liest die DNS-Einträge von { $domain } bei den alten Nameservern und vergleicht sie mit Cloudflare.
azworkspace-move-does-copy = Fügt die fehlenden DNS-Einträge bei Cloudflare hinzu. Sie sehen sie vorher.
azworkspace-move-key-where = Legen Sie bei Cloudflare unter My Profile, API Tokens ein Token an. Berechtigungen: Zone Edit, DNS Edit, Account Settings Read.
azworkspace-move-key = Cloudflare-Token
azworkspace-move-key-placeholder = Token einfügen
azworkspace-move-key-kept = Das Cloudflare-Token liegt im Schlüsselbund dieses Geräts.
azworkspace-move-key-lost = Das Token ist nicht mehr im Schlüsselbund. Fügen Sie es noch einmal ein.
azworkspace-move-key-save = Token speichern
azworkspace-move-key-needed = Fügen Sie zuerst das Cloudflare-Token ein.
azworkspace-move-key-keyring = Der Schlüsselbund dieses Geräts hat das Token nicht gespeichert oder nicht gelesen.
azworkspace-move-token-denied = Cloudflare hat das Token nicht angenommen (Code { $code }). Es braucht die Berechtigungen Zone Edit, DNS Edit und Account Settings Read.
azworkspace-move-start = Bei Cloudflare hinzufügen
azworkspace-move-accounts-lead = Cloudflare-Konto
azworkspace-move-no-account = Das Token hat keinen Zugang zu einem Cloudflare-Konto. Legen Sie eines an, das das Konto lesen darf.
azworkspace-move-no-domain = Diese Domain ist nicht im Arbeitsbereich.
azworkspace-move-scan-found = DNS-Einträge bei den alten Nameservern: { $found }. Nicht lesbar: { $unreadable }. Ohne Antwort: { $failed }.
azworkspace-move-counts = Kopiert: { $copied }. Zu kopieren: { $tocopy }. Bei Cloudflare anders: { $different }. Nicht kopierbar: { $cannot }. Nur bei Cloudflare: { $only }.
azworkspace-move-row-holds = Bei Cloudflare: { $value }
azworkspace-move-row-alias = CNAME an der Domain selbst. Cloudflare löst ihn auf.
azworkspace-move-rows-more = und { $count } weitere DNS-Einträge
azworkspace-move-copied = { $added } von { $sent } DNS-Einträgen hinzugefügt. Cloudflare hat { $refused } nicht angenommen.
azworkspace-move-paste-title = Nicht gefundene DNS-Einträge
azworkspace-move-paste-label = Zonendatei
azworkspace-move-paste-placeholder = Zonendatei des alten Anbieters einfügen
azworkspace-move-paste-read = Datei lesen
azworkspace-move-paste-empty = Zuerst eine Zonendatei einfügen.
azworkspace-move-file-read = Die Datei hat { $lines } DNS-Einträge. { $cannot } davon lassen sich nicht kopieren.
azworkspace-move-check = Noch einmal prüfen
azworkspace-move-copy = DNS-Einträge hinzufügen
azworkspace-move-copy-count = { $count } DNS-Einträge hinzufügen
azworkspace-move-next = Weiter: Nameserver
azworkspace-move-not-ready = Fügen Sie zuerst die fehlenden DNS-Einträge hinzu und schalten Sie DNSSEC beim Registrar aus.
azworkspace-move-not-looked = Die Tabelle und DNSSEC sind noch nicht gelesen. „Noch einmal prüfen“ drücken.
azworkspace-move-confirm-title = { $count } DNS-Einträge bei Cloudflare hinzufügen
azworkspace-move-confirm-what = Die App fügt bei Cloudflare { $count } DNS-Einträge zu { $domain } hinzu.
azworkspace-move-confirm-dns-only = Jeder ist „Nur DNS“ und hat denselben Wert wie bei den alten Nameservern.
azworkspace-move-confirm-left-alone = DNS-Einträge, die schon bei Cloudflare sind, ändern sich nicht.
azworkspace-move-confirm-no-change = Die alten Nameserver antworten weiter für { $domain }.
azworkspace-move-confirm-go = { $count } DNS-Einträge hinzufügen
azworkspace-move-cancel = Zurück
azworkspace-move-servers-lead = Öffnen Sie beim Registrar die Einstellungen von { $domain }, wählen Sie eigene Nameserver und tragen Sie diese zwei ein:
azworkspace-move-servers-only = Tragen Sie nur diese zwei ein. Entfernen Sie alle alten Nameserver aus der Liste.
azworkspace-move-old-title = Alte Nameserver
azworkspace-move-old-lead = Aufbewahren, sie werden zum Zurückgehen gebraucht.
azworkspace-move-switched = Ich habe die Nameserver geändert
azworkspace-move-to-lines = Zurück zu den DNS-Einträgen
azworkspace-move-wait-looking = Registry wird geprüft
azworkspace-move-wait-note = Dauert Minuten, manchmal ein bis zwei Tage.
azworkspace-move-wait-servers = Nameserver zum Eintragen
azworkspace-move-look = Jetzt prüfen
azworkspace-move-back = Umzug rückgängig machen
azworkspace-move-verify-lead = Die Domain ist bei Cloudflare aktiv. Die App prüft jeden DNS-Eintrag bei den neuen Nameservern.
azworkspace-move-verifying = Neue Nameserver werden geprüft
azworkspace-move-done = Das DNS von { $domain } liegt bei Cloudflare. Alle DNS-Einträge sind da.
azworkspace-move-done-old = Die DNS-Einträge beim alten Anbieter sind unverändert.
azworkspace-move-done-zone = Die Domain bleibt bei Cloudflare.
azworkspace-move-done-lines = Ändern Sie die DNS-Einträge von { $domain } ab jetzt bei Cloudflare.
azworkspace-move-back-title = Umzug von { $domain } rückgängig machen?
azworkspace-move-back-what = Die App zeigt die alten Nameserver. Tragen Sie sie beim Registrar ein.
azworkspace-move-back-zone = Die Domain bleibt bei Cloudflare.
azworkspace-move-back-wait = Bis die alten Nameserver zurück sind, sehen manche Besucher noch die neuen. Das dauert Minuten, manchmal ein bis zwei Tage.
azworkspace-move-back-go = Alte Nameserver zeigen
azworkspace-move-gone-lead = Tragen Sie diese Nameserver für { $domain } beim Registrar ein:
azworkspace-move-gone-none = Die App hat keine alten Nameserver gespeichert. Fragen Sie Ihren Registrar danach.
azworkspace-move-gone-note = Die Domain bleibt bei Cloudflare, bis sie dort gelöscht wird.
azworkspace-move-again = Noch einmal beginnen
azworkspace-move-card-title = DNS zu Cloudflare umziehen
azworkspace-move-card-info = Die Domain bleibt bei ihrem Registrar.
azworkspace-move-card-start = DNS umziehen
azworkspace-move-card-open = Umzug öffnen
azworkspace-move-card-lines = Ein Umzug läuft. Die DNS-Einträge werden kopiert.
azworkspace-move-card-servers = Ein Umzug läuft. Ändern Sie die Nameserver beim Registrar.
azworkspace-move-card-wait = Ein Umzug wartet auf die Nameserver.
azworkspace-move-card-verify = Ein Umzug ist fast fertig. Die DNS-Einträge werden geprüft.
azworkspace-move-card-done = Das DNS liegt bei Cloudflare.
azworkspace-move-card-gone = Der Umzug wurde gestoppt. Tragen Sie die alten Nameserver beim Registrar ein.
azworkspace-move-log-done = Das DNS von { $domain } liegt jetzt bei Cloudflare.
azworkspace-move-busy-open = Umzug wird geladen
azworkspace-move-busy-start = Domain wird bei Cloudflare hinzugefügt
azworkspace-move-busy-paste = Zonendatei wird gelesen
azworkspace-move-busy-copy = DNS-Einträge werden bei Cloudflare hinzugefügt
azworkspace-move-busy-check = DNS-Einträge werden verglichen
azworkspace-move-busy-verify = Neue Nameserver werden geprüft
azworkspace-move-busy-save = Umzug wird gespeichert
azworkspace-move-busy-look = Registry wird geprüft
azworkspace-move-busy-key = Token wird geprüft

## Domain kaufen (ws_buy.rs, ws_buy_page.rs, ws_buy_sheets.rs)
azworkspace-buy-start-title = Domain kaufen
azworkspace-buy-title = { $name } kaufen
azworkspace-buy-key-looking = Schlüssel wird gesucht.
azworkspace-buy-key-kept = Schlüssel für { $seller } gespeichert.
azworkspace-buy-check = Preis prüfen
azworkspace-buy-key-forget = Schlüssel vergessen
azworkspace-buy-dns-only = Mit dem Schlüssel für { $seller } lassen sich nur DNS-Einträge ändern, keine Domains registrieren. Erstellen Sie einen Schlüssel, der Domains registrieren darf.
azworkspace-buy-key-help-cloudflare = Im Cloudflare-Konto ein API-Token erstellen, das Domains registrieren darf. Das Zahlungsmittel bei Cloudflare bezahlt die Domain.
azworkspace-buy-key-help-epik = Den API-Schlüssel des Epik-Kontos einfügen. Epik nimmt den Preis vom Guthaben dieses Kontos.
azworkspace-buy-key-field = API-Schlüssel
azworkspace-buy-key-placeholder = Hier einfügen
azworkspace-buy-key-save = Schlüssel speichern
azworkspace-buy-price = { $price } { $currency }
azworkspace-buy-price-year = { $price } { $currency } für das erste Jahr
azworkspace-buy-review = Kauf prüfen
azworkspace-buy-open-seller = { $seller } öffnen
azworkspace-buy-sending-lead = Bestellung wird gesendet
azworkspace-buy-waiting-title = { $name } wird registriert
azworkspace-buy-look-now = Jetzt prüfen
azworkspace-buy-open-title = Kauf von { $name } nicht abgeschlossen
azworkspace-buy-unknown-title = Wurde { $name } gekauft?
azworkspace-buy-unknown-lead = Azlin weiß noch nicht, ob { $name } bei { $seller } gekauft wurde.
azworkspace-buy-unknown-note = Sehen Sie in Ihrem Konto beim Registrar nach und drücken Sie dann Erneut prüfen.
azworkspace-buy-look-again = Erneut prüfen
azworkspace-buy-dismiss = Nicht gekauft
azworkspace-buy-receipt-title = { $name } gehört Ihnen
azworkspace-buy-label-name = Name
azworkspace-buy-label-paid = Bezahlt
azworkspace-buy-label-bought = Gekauft am
azworkspace-buy-label-expires = Läuft bis
azworkspace-buy-label-seller = Registrar
azworkspace-buy-label-price = Preis
azworkspace-buy-label-period = Zeitraum
azworkspace-buy-label-charged = Belastet wird
azworkspace-buy-paid = { $price } { $currency }
azworkspace-buy-use = { $name } verwenden
azworkspace-buy-close = Schließen
azworkspace-buy-confirm-title = Kauf bestätigen
azworkspace-buy-charged-cloudflare = Zahlungsmittel Ihres Cloudflare-Kontos
azworkspace-buy-charged-epik = Guthaben Ihres Epik-Kontos
azworkspace-buy-premium-line = Das ist ein Premium-Name. Er kostet weit mehr als ein normaler Name.
azworkspace-buy-caps = Azlin hält einen Kauf an, der mehr als { $one } { $currency } kostet, und Käufe von mehr als { $day } { $currency } an einem Tag.
azworkspace-buy-period = { $years ->
    [one] { $years } Jahr
   *[other] { $years } Jahre
}
azworkspace-buy-not-allowed = Die Rolle darf keine Domain kaufen.
azworkspace-buy-open = Der Kauf von { $name } bei { $seller } ist nicht abgeschlossen. Zuerst dort nachsehen. Kein neuer Kauf ausgelöst.
azworkspace-buy-sending = Eine Bestellung wird gesendet. Warten Sie auf die Antwort.
azworkspace-buy-mismatch = Die Worte auf dem Bildschirm passen nicht zur Bestellung für { $name }. Kein Kauf durchgeführt.
azworkspace-buy-gone = { $name } steht nicht mehr zum Verkauf. Kein Kauf durchgeführt.
azworkspace-buy-gone-sheet = Dieser Kauf ist nicht mehr offen.
azworkspace-buy-key-shape = Der Schlüssel sieht falsch aus. Er besteht aus einer Zeile ohne Leerzeichen.
azworkspace-buy-key-forgotten = Azlin hat den Schlüssel für { $seller } vergessen.
azworkspace-buy-keyring = Der Schlüsselbund dieses Computers hat den Schlüssel für { $seller } nicht behalten. Azlin hält ihn bis zum Schließen der App.
azworkspace-buy-no-key = Für { $seller } gibt es noch keinen Schlüssel. Zuerst einen einfügen.
azworkspace-buy-no-account = Dieser Schlüssel sieht kein Cloudflare-Konto.
azworkspace-buy-many-accounts = Dieser Schlüssel sieht mehr als ein Cloudflare-Konto. Azlin rät nicht, welches zahlt. Einen Schlüssel für ein Konto erstellen.
azworkspace-buy-no-answer = Der Registrar hat für { $name } nicht geantwortet. Es wurde nichts gekauft.
azworkspace-buy-busy-key = Schlüssel wird geprüft
azworkspace-buy-busy-look = Konto wird geprüft
azworkspace-buy-busy-check = Preis wird abgefragt
azworkspace-buy-busy-buy = Bestellung wird gesendet
azworkspace-buy-bought = { $name } bei { $seller } gekauft.
azworkspace-buy-price-changed = { $name } kostet jetzt { $price } { $currency }. Kein Kauf durchgeführt. Es noch einmal lesen und bestätigen.
azworkspace-buy-dismissed = Der Kauf ist geschlossen. Kein Kauf durchgeführt.
azworkspace-buy-dismiss-none = Offene Käufe bleiben bestehen. Ein Kauf, an dem der Registrar arbeitet, bleibt offen.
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
azworkspace-buy-limits-title = Ausgabengrenzen ({ $currency })
azworkspace-buy-limit-one = Höchstbetrag pro Domain
azworkspace-buy-limit-day = Höchstbetrag pro Tag
azworkspace-buy-limit-placeholder = 50.00
azworkspace-buy-limits-save = Grenzen speichern
azworkspace-buy-limits-saved = Die Grenzen sind gespeichert.
azworkspace-buy-limits-unreadable = Die Datei mit den Grenzen lässt sich nicht lesen. Es gelten die Standardgrenzen.
azworkspace-buy-limits-write = Die Grenzen lassen sich nicht speichern. Es bleibt bei den alten.
azworkspace-buy-limit-shape = Eine Grenze ist eine Zahl, zum Beispiel 50 oder 49.90.
azworkspace-buy-busy-limits = Grenzen werden gespeichert

## Die Gruppendatei (ws_groups_file.rs, groups_settings)
azworkspace-groups-file-title = Gruppendatei
azworkspace-groups-file-info = Die Gruppen, ihre Personen und Rollen als eine signierte Datei im Laufwerksordner.
azworkspace-groups-file-write = Gruppendatei speichern
azworkspace-groups-file-read = Gruppendatei öffnen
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
azworkspace-busy-groups-write = Gruppendatei wird gespeichert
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
azworkspace-store-err-no-keyring = Der Schlüsselbund dieses Computers ist nicht verfügbar. Melden Sie sich neu am Computer an und laden Sie dann neu. Unter Linux muss der GNOME-Schlüsselbund oder KWallet laufen.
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
azworkspace-busy-store-work = Ablage wird aktualisiert
azworkspace-busy-kept-ask = Warten auf Ihre Bestätigung
azworkspace-busy-kept-work = Geheimnis wird aktualisiert
azworkspace-stores-add = Ablage verbinden
azworkspace-stores-reload = Neu laden
azworkspace-stores-heading = Ablagen
azworkspace-stores-not-loaded = Noch nicht geladen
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
azworkspace-kept-empty = Noch keine Geheimnisse in dieser Ablage.
azworkspace-kept-not-loaded = Die Ablagen sind noch nicht gelesen. Neu laden drücken.
azworkspace-kept-add = Neues Geheimnis
azworkspace-kept-show = Anzeigen
azworkspace-kept-edit = Bearbeiten
azworkspace-kept-rotate = Neuer Wert
azworkspace-kept-delete = Löschen
azworkspace-kept-version = Version { $version }, { $date }
azworkspace-kept-version-only = Version { $version }
azworkspace-kept-gone = Dieser Wert wird nicht mehr angezeigt.
azworkspace-kept-saved = { $name } ist als Version { $version } gespeichert.
azworkspace-kept-rotated = { $name } hat einen neuen Zufallswert. Es ist Version { $version }.
azworkspace-kept-edited = { $name } ist als Version { $version } gespeichert.
azworkspace-kept-deleted = { $name } ist mit { $versions } Versionen gelöscht.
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
azworkspace-kept-name-rule = Buchstaben, Ziffern und Unterstriche, nicht mit einer Ziffer beginnend, höchstens { $max } Zeichen. Der Name funktioniert als Variable eines Jobs. Er darf nicht wie ein Token aussehen.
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
azworkspace-kept-rotate-title = Wert von { $name } ersetzen?
azworkspace-kept-rotate-lead = Das Geheimnis erhält einen Zufallswert als nächste Version. Jobs erhalten ab jetzt den neuen Wert.
azworkspace-kept-rotate-go = Wert ersetzen
azworkspace-kept-sheet-delete = Geheimnis löschen
azworkspace-kept-delete-title = { $name } aus { $store } löschen?
azworkspace-kept-delete-lead = Löscht das Geheimnis mit allen Versionen. Das lässt sich nicht rückgängig machen.
azworkspace-kept-delete-other-scope = Ein Geheimnis desselben Namens in einem anderen Geltungsbereich bleibt, deshalb sehen die Runner den Namen weiterhin.
azworkspace-kept-delete-go = Geheimnis löschen

# Netze, die Programme auf einem Server, das Netz der Runner.
azworkspace-networks-kind-pages = Website-Netzwerk
azworkspace-networks-kind-runners = Runner
azworkspace-networks-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen die Netzwerke ändern.
azworkspace-networks-name-empty = Einen Namen für das Netzwerk eingeben.
azworkspace-networks-name-invalid = Ein Netzname hat höchstens { $max } Buchstaben, Ziffern, Punkte, Bindestriche oder Unterstriche und beginnt nicht mit einem Punkt oder Bindestrich.
azworkspace-networks-exists = Ein Netzwerk namens { $name } gibt es schon.
azworkspace-networks-limit = Es kann höchstens { $max } Netzwerke geben.
azworkspace-networks-unknown = Netzwerk nicht gefunden
azworkspace-networks-in-use = { $count ->
    [one] Das Netzwerk liefert noch eine Website aus. Zuerst die Website verschieben.
   *[other] Das Netzwerk liefert noch { $count } Websites aus. Zuerst diese verschieben.
}
azworkspace-networks-limit-members = Ein Netzwerk nimmt höchstens { $max } Server auf.
azworkspace-networks-member-needs-program = { $program } ist auf diesem Server noch nicht installiert. Zuerst installieren.
azworkspace-pages-limit-networks = Eine Website kann höchstens { $max } Netzwerke nutzen.
azworkspace-pages-network-needs-proxy = Nur eine Website auf eigenen Servern kann ein Netzwerk nutzen.
azworkspace-pages-vm-from-network = Die Server dieser Website ergeben sich aus ihren Netzwerken. Stattdessen die Netzwerke ändern.
azworkspace-pages-rollout-needs-proxy = Nur eine Website auf eigenen Servern hat Versionen zum Ausrollen.
azworkspace-pages-rollout-needs-network = Die Website zuerst in ein Netzwerk mit einem Server legen.
azworkspace-pages-rollout-percent = Geben Sie 1 bis 100 Prozent der Besucher an.
azworkspace-pages-rollout-no-live = Noch ist keine Version aktiv. Die erste auf 100 Prozent ausrollen.
azworkspace-pages-rollout-same = Diese Version ist schon die aktive.
azworkspace-pages-preview-minutes = Eine Vorschau dauert zwischen { $least } und { $most } Minuten.
azworkspace-pages-state-differs = { $count ->
    [one] Ein Server stimmt mit den anderen nicht überein
   *[other] { $count } Server stimmen mit den anderen nicht überein
}
azworkspace-pages-state-rollout = { $version } geht an { $percent } Prozent der Besucher
azworkspace-pages-agree-unknown = Zwischen den Servern noch nicht verglichen
azworkspace-pages-agree-all = { $count ->
    [one] Der Server ist wie vorgesehen
   *[other] Alle { $count } Server stimmen überein
}
azworkspace-pages-agree-differs = { $agree } von { $total } Servern stimmen überein. Diese nicht: { $vms }
azworkspace-pages-delivery-missed = { $done } von { $total } Servern haben es übernommen. Diese nicht: { $vms }
azworkspace-pages-delivery-unsure = Keine Antwort von { $unsure }. Die Liste der Server zeigt, ob es angekommen ist.
azworkspace-pages-delivery-missed-and-unsure = { $done } von { $total } Servern haben es übernommen. Diese nicht: { $vms }. Keine Antwort von { $unsure }. Die Liste der Server zeigt, ob es angekommen ist.
azworkspace-pages-backend-unreachable = Kein Server antwortet
azworkspace-pages-backend-not-built = { $what } ist mit diesem Fenster noch nicht verbunden.
azworkspace-pages-backend-failed = Die Server haben es nicht ausgeführt. Das Protokoll nennt den Grund.
azworkspace-pages-backend-no-site = Die Server haben die Website { $host } nicht.
azworkspace-pages-backend-no-version = Die Server haben die Version { $version } nicht.
azworkspace-pages-backend-previews-full = Eine Website kann höchstens { $max } Vorschau-Links gleichzeitig haben. Zuerst einen beenden.
azworkspace-pages-backend-key-failed = Schlüsselbund antwortet nicht: { $why }
azworkspace-program-step-connect = Host-Schlüssel prüfen
azworkspace-program-step-copy = Programm kopieren
azworkspace-program-step-install = Dienst einrichten
azworkspace-program-step-check = Programm testen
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
azworkspace-mesh-code-differs = Das ist nicht der Code der Anfrage. Es wurde nichts angenommen.
azworkspace-mesh-not-built = { $what } ist mit diesem Fenster noch nicht verbunden.
azworkspace-mesh-failed = Das hat nicht geklappt. Der Grund steht im Protokoll.
azworkspace-mesh-no-machine = Es gibt keinen Rechner namens { $name }.
azworkspace-mesh-members-unread = Runner des Netzwerks fehlen in der Liste: { $why }
azworkspace-mesh-relay-no-hybrid = Das Relay { $relay } lässt sich nicht nutzen: Seine Verbindung widersteht Quantencomputern nicht.
azworkspace-mesh-relay-silent = Das Relay { $relay } antwortet nicht: { $why }
azworkspace-mesh-host-key-new = Der Host-Schlüssel von { $host } ist noch nicht bestätigt. Es wurde nichts gesendet.
azworkspace-mesh-limit = Nur die ersten { $max } Einträge werden angezeigt.
azworkspace-mesh-notify-title = Runner möchte beitreten
azworkspace-mesh-notify-body = { $name } möchte Ihren Runnern beitreten.

# The screens of the networks, the programs on a server, the calls to the machines, the mesh of runners.
azworkspace-backend-sample = Beispieldaten: Nichts hiervon erreicht einen echten Rechner.
azworkspace-cli-same = Im Terminal:
azworkspace-view-networks = Netzwerke
azworkspace-busy-mesh = Runner werden aktualisiert
azworkspace-busy-mesh-look = Runner werden geprüft
azworkspace-busy-network = Netzwerk wird aktualisiert
azworkspace-busy-pages-deploy = Neue Version wird hochgeladen
azworkspace-busy-pages-workflow = Workflow wird geschrieben
azworkspace-busy-pages-folder = Ordner wird gelesen
azworkspace-busy-pages-look = Server werden geprüft
azworkspace-busy-pages-preview = Vorschau-Link wird erstellt
azworkspace-busy-pages-rollout = Server werden aktualisiert
azworkspace-busy-pages-remove = Website wird offline genommen
azworkspace-busy-program = Programm wird installiert
azworkspace-programs-title = Programme
azworkspace-program-purpose-azproxy = Liefert Ihre Websites an Besucher aus.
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
azworkspace-program-ready-azproxy = Es ist bereit, Websites auszuliefern.
azworkspace-program-ready-azci = Es ist bereit zum Bauen.
azworkspace-program-pick-network = Das Netzwerk wählen, zu dem es gehört.
azworkspace-program-to-networks = Netzwerk wählen
azworkspace-networks-hint-pages = Ein zweites Netzwerk liefert einige Websites von anderen Servern aus.
azworkspace-networks-hint-runners = Ein zweites Netzwerk hält einige Runner getrennt.
azworkspace-networks-new = Neues Netzwerk
azworkspace-networks-none = Noch kein Netzwerk. Das erste entsteht, wenn Sie ein Programm auf einem Server installieren.
azworkspace-networks-none-open = Kein Netzwerk geöffnet.
azworkspace-networks-counts = Server: { $servers }. Websites: { $pages }.
azworkspace-networks-servers = Server
azworkspace-networks-no-servers = Noch kein Server in diesem Netzwerk.
azworkspace-networks-pages = Websites
azworkspace-networks-no-pages = Noch keine Website nutzt dieses Netzwerk.
azworkspace-networks-add-server = Server hinzufügen
azworkspace-networks-remove-server = Entfernen
azworkspace-networks-sheet-network = Netzwerk
azworkspace-networks-sheet-new = Neues Netzwerk
azworkspace-networks-sheet-add = Server hinzufügen
azworkspace-networks-sheet-remove = Server entfernen
azworkspace-networks-name = Name
azworkspace-networks-name-ph = zum Beispiel edge
azworkspace-networks-name-rule = Höchstens { $max } Buchstaben, Ziffern, Punkte, Bindestriche oder Unterstriche.
azworkspace-networks-create = Erstellen
azworkspace-networks-add = Hinzufügen
azworkspace-networks-add-none = Kein weiterer Server hat die Rolle. Zuerst einen Server hinzufügen oder unter Server einem Server die Rolle geben.
azworkspace-networks-install-first = Zuerst installieren
azworkspace-networks-needs-program = { $program } noch nicht installiert
azworkspace-networks-remove-ask = { $server } aus { $network } nehmen?
azworkspace-networks-remove-note = Entfernt den Server aus diesem Netzwerk. Der Server bleibt, wie er ist.
azworkspace-networks-remove-go = Server entfernen
azworkspace-networks-served-by = Ausgeliefert von
azworkspace-networks-your-servers = Eigene Server
azworkspace-networks-learned-joined = Zu diesem Netzwerk gehört auch { $servers }.
azworkspace-networks-learned-left = { $servers } gehört nicht mehr zu diesem Netzwerk.
azworkspace-networks-learned-both = Zu diesem Netzwerk gehört auch { $joined }, aber nicht mehr { $left }.
azworkspace-networks-unsent = Noch nicht gesendet
azworkspace-networks-unsent-silent = Noch nicht gesendet: Kein Server antwortet
azworkspace-try-again = Erneut versuchen
azworkspace-pages-add-your-servers = Ihre Server liefern diese Website aus.
azworkspace-pages-network-added = Die Website nutzt jetzt dieses Netzwerk.
azworkspace-pages-network-removed = Die Server dieses Netzwerks liefern die Website weiter aus, bis sie dort entfernt wird. Im Terminal: { $command }
azworkspace-pages-servers-title = Auf Ihren Servern
azworkspace-pages-chip-rollout = { $version }: { $percent } % der Besucher
azworkspace-pages-chip-staged = wartet { $version }
azworkspace-pages-chip-problem = Problem
azworkspace-pages-deploy = Bereitstellen
azworkspace-pages-preview = Vorschau
azworkspace-pages-rollout = Ausrollen
azworkspace-pages-resend = Erneut senden
azworkspace-pages-end-previews = Vorschauen beenden
azworkspace-pages-look = Jetzt prüfen
azworkspace-pages-look-none = Noch kein Netzwerk hat einen Server, den man ansehen könnte.
azworkspace-pages-looked = Zuletzt geprüft: { $ago }
azworkspace-pages-report-none = Noch nicht geprüft
azworkspace-pages-report-down = antwortet nicht
azworkspace-pages-trouble-app = Die App antwortet nicht: { $note }
azworkspace-pages-trouble-database = Die Datenbank ist nicht erreichbar: { $note }
azworkspace-pages-trouble-sign-in = Die Website ist geschlossen, ihre Anmeldung hat keine gültigen Einstellungen: { $note }
azworkspace-pages-trouble-functions = Die Serverfunktionen laufen nicht: { $note }
azworkspace-pages-trouble-job = Die Aufgabe { $name } ist fehlgeschlagen: { $note }
azworkspace-pages-trouble-site = { $note }
azworkspace-pages-report-live = liefert { $version } aus
azworkspace-pages-report-staged = wartet: { $versions }
azworkspace-pages-report-rollout = { $version } bei { $percent } %
azworkspace-pages-sheet-deploy = Version bereitstellen
azworkspace-pages-sheet-into = Website wählen
azworkspace-pages-into-new = Neue Website
azworkspace-pages-sheet-rollout = Version ausrollen
azworkspace-pages-sheet-rollback = Version wiederherstellen
azworkspace-pages-sheet-preview = Vorschau einer Version
azworkspace-pages-sheet-links = Vorschau-Link
azworkspace-pages-deploy-to = Neue Version von { $page } hochladen auf: { $networks }.
azworkspace-pages-source-folder = Ordner
azworkspace-pages-source-sdt = Website-Datei (.sdt)
azworkspace-pages-deploy-folder = Ordner der Website
azworkspace-pages-deploy-folder-ph = /pfad/zur/seite
azworkspace-pages-deploy-file = Website-Datei (.sdt)
azworkspace-pages-deploy-file-ph = /pfad/zur/seite.sdt
azworkspace-pages-deploy-first = Das ist die erste Version. Sie geht sofort live.
azworkspace-pages-deploy-staged = Hochladen, ohne live zu schalten
azworkspace-pages-deploy-staged-note = Besucher sehen weiter die Live-Version, bis Sie die neue ausrollen.
azworkspace-pages-deploy-live-note = Geht sofort für alle live.
azworkspace-pages-deploy-go = Bereitstellen
azworkspace-pages-deploy-path-empty = Zuerst den Ordner oder die Datei eintragen.
azworkspace-pages-deploy-framework = Framework
azworkspace-pages-deploy-framework-all = Alle zeigen
azworkspace-pages-deploy-framework-empty = Zuerst das Framework wählen.
azworkspace-pages-deploy-framework-none = Azlin Pages hat keine Vorlage für { $name }. Für fertige Seiten Static HTML wählen.
azworkspace-pages-deploy-output = Ausgabeordner
azworkspace-pages-deploy-output-ph = dist
azworkspace-pages-deploy-output-empty = Zuerst den Ausgabeordner eintragen.
azworkspace-pages-deploy-not-built = Diese Website ist noch nicht gebaut. Bauen Sie sie, wie es in ihrer README steht, und klicken Sie wieder auf Bereitstellen.
azworkspace-pages-deploy-not-built-one = Diese Website ist noch nicht gebaut. Öffnen Sie ein Terminal in ihrem Ordner, führen Sie { $build } aus und klicken Sie wieder auf Bereitstellen.
azworkspace-pages-deploy-not-built-two = Diese Website ist noch nicht gebaut. Öffnen Sie ein Terminal in ihrem Ordner, führen Sie { $install } und danach { $build } aus und klicken Sie wieder auf Bereitstellen.
azworkspace-pages-deploy-php = { $name } braucht eine .sdt-Datei: azproxy package erstellt sie.
azworkspace-pages-workflow-write = Workflow schreiben
azworkspace-pages-workflow-no-program = azci hat { $program } noch nicht.
azworkspace-pages-workflow-no-command = { $name } hat keinen eigenen Build-Befehl.
azworkspace-pages-workflow-no-list = Das Projekt hat keine Datei { $file }.
azworkspace-pages-workflow-locks = Mehr als eine Lock-Datei: { $files }.
azworkspace-pages-workflow-no-repository = Der Ordner liegt in keinem Git-Repository.
azworkspace-pages-workflow-no-branch = Das Repository steht auf keinem Branch.
azworkspace-pages-workflow-branch-not-read = Der Branch des Repositorys war nicht lesbar.
azworkspace-pages-workflow-name = { $name } kann nicht in einem Workflow stehen.
azworkspace-pages-workflow-there = { $file } gibt es schon.
azworkspace-pages-advanced = Erweitert
azworkspace-pages-advanced-no-file = { $path } enthält keine azproxy.json.
azworkspace-pages-smaller = Optimierung
azworkspace-pages-smaller-pictures = Bilder (AVIF, WebP)
azworkspace-pages-smaller-texts = CSS, JavaScript, SVG
azworkspace-pages-smaller-copies = Kompression (Brotli, gzip)
azworkspace-pages-version-is-live = { $version } (aktiv)
azworkspace-pages-percent = { $percent } %
azworkspace-pages-minutes = { $minutes } Minuten
azworkspace-pages-rollout-version = Version
azworkspace-pages-rollout-share = Anteil der Besucher
azworkspace-pages-rollout-full = Bei 100 Prozent wird die Version für alle aktiv.
azworkspace-pages-rollout-part = Die übrigen Besucher behalten die aktive Version.
azworkspace-pages-rollout-go = Ausrollen
azworkspace-pages-rollback-ask = Die Besucher von { $live } zurück auf { $older } schicken?
azworkspace-pages-rollback-note = Alle Server gehen zurück. Die neuere Version bleibt auf den Servern.
azworkspace-pages-rollback-go = Version wiederherstellen
azworkspace-pages-preview-note = Öffnet eine Version für jeden mit dem Link.
azworkspace-pages-preview-lasts = Gültig für
azworkspace-pages-preview-database = Die Vorschau nutzt die Datenbank der Website. Was Sie darin schreiben oder löschen, ändert die Website sofort.
azworkspace-pages-preview-go = Link erstellen
azworkspace-pages-links-once = Der Link wird einmal gezeigt.
azworkspace-pages-links-anyone = Wer den Link hat, kann die Version öffnen, bis er endet.
azworkspace-pages-links-gone = Der Link wird nur einmal gezeigt. Erstellen Sie bei Bedarf einen neuen.
azworkspace-pages-link-on = Auf { $network }, noch { $minutes } Minuten
azworkspace-pages-done-deploy = Die neue Version liegt auf den Servern.
azworkspace-pages-done-workflow = Geschrieben: { $file }
azworkspace-pages-done-live = { $version } ist für alle live.
azworkspace-pages-done-rollout = { $version } geht an { $percent } Prozent der Besucher.
azworkspace-pages-done-rollback = Die Besucher sind zurück bei { $version }.
azworkspace-pages-done-revoke = Die Vorschau-Links sind beendet.
azworkspace-pages-done-resend = Die Server haben den aktuellen Stand erneut erhalten.
azworkspace-pages-done-remove = { $host } ist nicht mehr auf Ihren Servern.
azworkspace-pages-done-pause = Die Website ist pausiert. Besucher lesen, dass sie bald wieder da ist. Ein Vorschau-Link zeigt sie weiterhin.
azworkspace-pages-done-go-on = Die Website wird wieder angezeigt.
azworkspace-pages-silent = Ein Server antwortet seit { $minutes } Minuten nicht.
azworkspace-pages-silent-title = Server antwortet nicht
azworkspace-pages-silent-body = { $name } antwortet seit { $minutes } Minuten nicht.
azworkspace-mesh-requests-title = { $count ->
    [one] 1 Runner möchte beitreten
   *[other] { $count } Runner möchten beitreten
}
azworkspace-mesh-requests-note = Vor dem Annehmen den Code vergleichen.
azworkspace-mesh-request-facts = { $os } { $arch }, noch { $minutes } Minuten
azworkspace-mesh-review = Prüfen
azworkspace-mesh-sheet-request = Runner möchte beitreten
azworkspace-mesh-sheet-remove = Runner entfernen
azworkspace-mesh-compare = Code und Fingerabdruck mit dem Bildschirm des anderen Rechners vergleichen. Nur annehmen, wenn beide gleich sind.
azworkspace-mesh-code = Code
azworkspace-mesh-fingerprint = Fingerabdruck
azworkspace-mesh-accept = Annehmen
azworkspace-mesh-refuse = Ablehnen
azworkspace-mesh-ask = Anfrage weiterleiten
azworkspace-mesh-asked = Gefragt
azworkspace-mesh-asked-ago = { $minutes ->
    [0] Gerade angefragt
   *[other] Vor { $minutes } Min. angefragt
}
azworkspace-mesh-founder-only = Nur wer das Netzwerk angelegt hat, darf annehmen. Sie können die Anfrage weiterleiten.
azworkspace-mesh-in-network = In diesem Netzwerk
azworkspace-mesh-machines-title = Rechner
azworkspace-mesh-machines-none = Noch keine Runner im Netzwerk.
azworkspace-mesh-look = Jetzt prüfen
azworkspace-mesh-update = Aktualisieren
azworkspace-mesh-remove = Entfernen
azworkspace-mesh-remove-ask = { $name } aus den Runnern entfernen?
azworkspace-mesh-remove-note = Entfernt den Rechner aus dem Netzwerk. Der Rechner bleibt, wie er ist.
azworkspace-mesh-remove-go = Runner entfernen
azworkspace-mesh-sheet-host-key = Host-Schlüssel bestätigen
azworkspace-mesh-host-key-ask = Den Fingerabdruck mit dem auf { $host } vergleichen.
azworkspace-mesh-host-key-go = Bestätigen und aktualisieren
azworkspace-mesh-state-idle = Untätig
azworkspace-mesh-state-running = { $jobs ->
    [one] Führt einen Job aus
   *[other] Führt { $jobs } Jobs aus
}
azworkspace-mesh-state-silent = { $minutes ->
    [0] Antwortet nicht
    [one] Antwortet seit einer Minute nicht
   *[other] Antwortet seit { $minutes } Minuten nicht
}
azworkspace-mesh-state-unasked = Noch nicht geprüft
azworkspace-mesh-state-unconfirmed = Host-Schlüssel nicht bestätigt
azworkspace-mesh-asked-no-azci = azci läuft dort nicht
azworkspace-mesh-trust = Host-Schlüssel bestätigen
azworkspace-mesh-trust-go = Er ist gleich
azworkspace-mesh-update-current = Aktuell
azworkspace-mesh-update-other = Nicht die Version { $version }
azworkspace-mesh-update-available = Aktualisierung auf { $version } verfügbar
azworkspace-mesh-update-running = Wird aktualisiert
azworkspace-mesh-update-failed = Letzte Aktualisierung fehlgeschlagen
azworkspace-mesh-update-unknown = Version nicht bekannt
azworkspace-mesh-done-accepted = { $name } ist den Runnern beigetreten.
azworkspace-mesh-done-refused = { $name } wurde abgelehnt
azworkspace-mesh-done-asked = Die Anfrage von { $name } wurde weitergeleitet.
azworkspace-mesh-done-updated = { $name } aktualisiert
azworkspace-mesh-done-removed = { $name } wurde aus den Runnern entfernt.
azworkspace-mesh-done-removed-not-yet = { $name } wurde aus den Runnern entfernt. Ohne Antwort, noch mit der alten Liste: { $machines }.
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
azworkspace-login-letters = Schlüssel: { $id }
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
azworkspace-forget-done = Konto von diesem Computer entfernt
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
azworkspace-forget-mark-left = Der Schlüssel ließ sich nicht entfernen, und die Liste der Konten ließ sich nicht schreiben. Beim nächsten Start werden die Dateien dieses Kontos entfernt.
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
azworkspace-recovery-new = Code ersetzen
azworkspace-recovery-rest = { $count ->
    [one] 1 Schlüssel dieses Computers lässt sich mit dem Code noch nicht wiederherstellen
   *[other] { $count } Schlüssel dieses Computers lassen sich mit dem Code noch nicht wiederherstellen
}
azworkspace-recovery-copy-rest = Schlüssel aufnehmen
azworkspace-recovery-what = Mit diesem Code und einer Kopie dieses Ordners können Sie den Arbeitsbereich und seine Schlüssel auf einem anderen Computer wiederherstellen. Schreiben Sie den Code jetzt auf: Er wird nicht noch einmal gezeigt.
azworkspace-recovery-dead = Wiederherstellungscode nicht mehr gültig
azworkspace-recovery-files = Diese Zugänge sind Dateien, der Code bringt sie nicht zurück: { $files }
azworkspace-recovery-left = Der Code gilt ab jetzt. Diese Schlüssel sind nicht auf diesem Computer, nur der ältere Code öffnet sie: { $keys }. Die ältere Datei ist { $file }.
azworkspace-recovery-not-back = Diese Schlüssel kamen nicht zurück: { $keys }. Sie sind beschädigt, oder dieser Computer hat andere unter denselben Namen.
azworkspace-recovery-stores = Die Liste der Speicher für Geheimnisse lässt sich nicht lesen, ihre Schlüssel würden fehlen. Es wurde kein Code erstellt.
azworkspace-recovery-code = Wiederherstellungscode
azworkspace-recovery-code-placeholder = XXXX-XXXX-XXXX-...
azworkspace-recovery-save = Code notiert
azworkspace-recovery-typed-other = Das ist nicht der Code oben. Tippen Sie ihn von Ihrem Papier ab.
azworkspace-recovery-made = Der Wiederherstellungscode gilt ab jetzt. Speichern Sie eine neue Sicherung: Eine ältere öffnet sich nur mit dem älteren Code.
azworkspace-recovery-enter = Wiederherstellungscode verwenden
azworkspace-recovery-go = Alles zurückholen
azworkspace-recovery-no-code = Das ist kein Wiederherstellungscode. Er hat 52 Buchstaben und Ziffern.
azworkspace-recovery-other-code = Dieser Code öffnet diese Datei nicht. Er gehört zu einem anderen Arbeitsbereich, oder er wurde vor oder nach dem Speichern der Datei ersetzt.
azworkspace-recovery-foreign = Diese Datei gehört nicht zu Ihrem Wiederherstellungscode.
azworkspace-recovery-none-here = In diesem Ordner liegt keine Wiederherstellungsdatei.
azworkspace-recovery-not-read = { $path } ließ sich nicht lesen. Die Datei blieb, wie sie ist.
azworkspace-recovery-failed = Der Wiederherstellungscode ließ sich nicht verwenden ({ $why }).
azworkspace-busy-recovery = Wiederherstellungscode wird aktualisiert
azworkspace-team-title = Gemeinsamer Arbeitsbereich
azworkspace-team-alone = Diesen Arbeitsbereich können nur Sie öffnen.
azworkspace-team-share = Arbeitsbereich freigeben
azworkspace-team-share-what = Personen, Server, Websites und Regeln kommen in einen verschlüsselten Ordner, den alle Mitglieder lesen können. Schlüssel bleiben auf diesem Computer.
azworkspace-team-join = Arbeitsbereich beitreten
azworkspace-team-in-folder = Ordner
azworkspace-team-folder = Ordner, in den alle Mitglieder schreiben können
azworkspace-team-folder-placeholder = //server/firma
azworkspace-team-read = { $place }, gelesen { $ago }
azworkspace-team-look = Jetzt prüfen
azworkspace-busy-team = Die Liste wird gelesen
azworkspace-team-wants-in = { $address } möchte beitreten. Auf dem Bildschirm dort muss der Code { $code } stehen.
azworkspace-team-let-in = Zulassen
azworkspace-team-code-open = { $address } ist eingeladen bis { $until }
azworkspace-team-withdraw = Einladung zurückziehen
azworkspace-team-not-in = Kann den Arbeitsbereich noch nicht öffnen
azworkspace-team-invite = Einladen
azworkspace-team-computers = Computer
azworkspace-team-this-computer = Dieser Computer
azworkspace-team-remove-computer = Entfernen
azworkspace-team-add-computer = Computer hinzufügen
azworkspace-team-since = Seit { $since }
azworkspace-team-since-by = Seit { $since }, hinzugefügt von { $by }
azworkspace-team-waiting = Sie sind beigetreten. Ein Mitglied muss Sie noch zulassen. Ihr Code ist { $code }.
azworkspace-team-ended = Sie gehören nicht mehr zu diesem Arbeitsbereich.
azworkspace-team-code = Einladungscode
azworkspace-team-code-placeholder = azlin-space-join:...
azworkspace-team-code-for = Schicken Sie diesen Code an { $address }. Er gilt einmal und läuft nach sieben Tagen ab.
azworkspace-team-code-own = Geben Sie diesen Code auf Ihrem anderen Computer ein. Er gilt einmal und läuft nach sieben Tagen ab. Halten Sie ihn geheim, er ist so viel wert wie Ihr Schlüssel.
azworkspace-team-code-place = Der Arbeitsbereich liegt in { $place }.
azworkspace-team-shared = Der Arbeitsbereich ist freigegeben. Laden Sie Personen auf der Seite Personen ein.
azworkspace-team-joined = Sie sind beigetreten. Jetzt muss ein Mitglied Sie zulassen.
azworkspace-team-moved = Neue Adresse: { $name }. Bestätigen Sie den Schlüssel, bevor Sie den Server benutzen.
azworkspace-team-yourself-first = Tragen Sie zuerst sich selbst ein: Name, Adresse und die Rolle „Inhaber“.
azworkspace-team-not-empty = Auf diesem Computer gibt es schon einen Arbeitsbereich. Treten Sie von einem Computer ohne Arbeitsbereich bei.
azworkspace-team-owner-only = Das können nur Inhaber des Arbeitsbereichs.
azworkspace-team-no-folder = Den Ordner { $path } gibt es nicht.
azworkspace-team-no-drive = Dieses Laufwerk ist nicht mehr in AzDrive auf diesem Computer.
azworkspace-team-place-down = Der Ordner des gemeinsamen Arbeitsbereichs antwortet nicht ({ $why }).
azworkspace-team-place-taken = In diesem Ordner gibt es schon einen gemeinsamen Arbeitsbereich. Bitten Sie um einen Einladungscode.
azworkspace-team-place-unfit = Dort lässt sich kein Arbeitsbereich freigeben ({ $why }).
azworkspace-team-failed = Der gemeinsame Arbeitsbereich ließ sich nicht lesen ({ $why }).
azworkspace-team-put-back = Die gemeinsame Liste auf dem Laufwerk wurde repariert. Einzelne Änderungen können fehlen.
azworkspace-team-other-state = Dieser Computer hatte eine andere Version des Arbeitsbereichs. Jetzt hat er die aktuelle. Prüfen Sie Ihre letzten Änderungen.
azworkspace-team-code-bad = Dieser Code gilt nicht ({ $why }).
azworkspace-team-not-expected = { $address } steht nicht in der Liste oder ist schon dabei.
azworkspace-team-not-read = { $path } ließ sich nicht lesen. Bis dahin wird nichts geändert.
azworkspace-team-too-big = { $what } ist zu groß zum Teilen.
azworkspace-team-line-unreadable = Eine Änderung von jemand anderem ließ sich nicht lesen.
azworkspace-team-line-newer = Eine Änderung stammt von einer neueren Version dieser App ({ $version }).
azworkspace-team-nobody = Dieser Computer gehört nicht zum gemeinsamen Arbeitsbereich.
azworkspace-team-member-twice = Dieses Mitglied ist schon eine andere Person.
azworkspace-team-other-key = Jemand hat für { $name } einen anderen Schlüssel bestätigt. Prüfen Sie ihn, bevor Sie den Server benutzen.
azworkspace-team-overtaken = { $name }: Jemand anderes hat das gleichzeitig geändert. Dessen Änderung gilt.
azworkspace-team-overtaken-rules = Jemand anderes hat gleichzeitig den Namen oder die Gruppenregeln geändert. Dessen Änderung gilt.
azworkspace-team-shut-out = Ein Administrator hat den Arbeitsbereich für Sie gesperrt. Entfernen Sie diese Person auf der Seite Personen.
azworkspace-team-owner-finishes = { $address } wurde entfernt. Zum Abschluss muss ein Inhaber den Arbeitsbereich einmal öffnen.
azworkspace-team-other-account = Dieser Arbeitsbereich gehört zu einem anderen Konto auf diesem Computer.
azworkspace-team-account-twice = Dieses Konto ist schon eine andere Person.
azworkspace-team-only-key = Nur { $address } hat den Schlüssel des gemeinsamen Arbeitsbereichs. Ohne diese Person kann ihn niemand mehr öffnen. Geben Sie den Arbeitsbereich in einem anderen Ordner neu frei, oder entfernen Sie die Person später.
azworkspace-team-no-key-yet = Dieser Computer hat den Schlüssel des gemeinsamen Arbeitsbereichs noch nicht. Er bekommt ihn, sobald ein Mitglied mit diesem Schlüssel AzWorkspace öffnet.
azworkspace-team-no-own-keys = Im Schlüsselbund dieses Computers fehlen die Schlüssel für den gemeinsamen Arbeitsbereich.
azworkspace-team-held-up = Die gemeinsame Liste lässt sich ab einer Änderung von { $name } nicht lesen ({ $why }). Ein Computer mit neueren Daten repariert sie. Sonst entfernen Sie { $name } auf der Seite Personen.
azworkspace-team-others-first = Gerade ändern andere die gemeinsame Liste. Ihre Änderungen werden bei der nächsten Prüfung gespeichert.
azworkspace-team-unsure = Ihre letzte Änderung wurde gesendet, aber das Laufwerk hat sie nicht bestätigt ({ $why }). AzWorkspace prüft das bald noch einmal.
azworkspace-team-last-key = Nur dieser Computer hat den Schlüssel des gemeinsamen Arbeitsbereichs. Öffnen Sie AzWorkspace zuerst auf einem anderen.
azworkspace-team-undone = Rückgängig gemacht: { $name }. { $why }
azworkspace-team-gone = Jemand anderes hat die Gruppe oder die Person entfernt.
azworkspace-team-unfinished = Die gemeinsame Liste auf dem Laufwerk ließ sich noch nicht reparieren ({ $why }). AzWorkspace versucht es bald wieder.
azworkspace-team-unfinished-out = Wer entfernt wurde oder ein Recht verloren hat, hat vielleicht noch Zugriff ({ $why }). AzWorkspace versucht es bald wieder.
azworkspace-team-unfinished-note = Dieser Computer konnte nicht speichern, was er in die gemeinsame Liste geschrieben hat ({ $why }). AzWorkspace versucht es bald wieder.
azworkspace-team-damaged = In der gemeinsamen Liste fehlen Daten oder wurden ersetzt ({ $why }). Ein Computer mit neueren Daten repariert sie. Sonst geben Sie den Arbeitsbereich neu frei.
azworkspace-team-undecided = Es gibt zwei Fassungen der gemeinsamen Liste, die einander widersprechen ({ $why }). Damit das aufgelöst wird, muss ein Inhaber etwas ändern.
azworkspace-team-stranger = { $address } kann den Arbeitsbereich öffnen, steht aber nicht in der Liste. Bleibt das so, entfernen Sie diese Person.
azworkspace-team-news = { $all }
azworkspace-copy-title = Sicherung des Arbeitsbereichs
azworkspace-copy-what = Der Wiederherstellungscode braucht eine Sicherung des Arbeitsbereichs. Sie ist eine Datei, die nur der Code öffnet. Bewahren Sie sie nicht auf diesem Computer auf.
azworkspace-copy-save = Sicherung speichern
azworkspace-copy-folder = Ordner
azworkspace-copy-folder-placeholder = USB-Stick oder Ordner
azworkspace-copy-no-folder = Wählen Sie einen Ordner für die Sicherung.
azworkspace-copy-saved = Sicherung gespeichert: { $path }. Sie öffnet sich nur mit Ihrem aktuellen Wiederherstellungscode. Speichern Sie eine neue Sicherung, wenn Server oder Schlüssel dazukommen oder Sie den Code ersetzen.{ $shared ->
        [yes] { " " }Sie stellt einen eigenen Arbeitsbereich wieder her, nicht den gemeinsamen.
       *[no] { "" }
    }
azworkspace-copy-saved-without = Sicherung gespeichert: { $path }. Sie öffnet sich nur mit Ihrem aktuellen Wiederherstellungscode. Diese Dateien sind nicht darin: { $files }. Speichern Sie eine neue Sicherung, wenn Server oder Schlüssel dazukommen oder Sie den Code ersetzen.{ $shared ->
        [yes] { " " }Sie stellt einen eigenen Arbeitsbereich wieder her, nicht den gemeinsamen.
       *[no] { "" }
    }
azworkspace-copy-back = Arbeitsbereich wiederhergestellt.{ $stays ->
        [none] { "" }
       *[other] { " " }AzCI hat auf diesem Computer eigene Geheimnisse, die der Sicherung wurden deshalb nicht übernommen: { $stays }.
    }{ $aside ->
        [none] { "" }
       *[other] { " " }Was vorher hier war, liegt im selben Ordner: { $aside }.
    }{ $keys ->
        [none] { "" }
       *[other] { " " }Diese Schlüssel wurden nicht wiederhergestellt: { $keys }.
    }
azworkspace-copy-no-workspace = In diesem Arbeitsbereich ist noch nichts.
azworkspace-copy-bring = Arbeitsbereich wiederherstellen
azworkspace-copy-file = Sicherungsdatei
azworkspace-copy-file-placeholder = AzWorkspace.azworkspace
azworkspace-copy-not-one = { $path } ist keine Sicherung eines Arbeitsbereichs, oder eine neuere Version hat sie erstellt.
azworkspace-copy-order-here = Auf diesem Computer liegt noch eine eigene Bestellung: { $path }. Es wurde nichts geändert.
azworkspace-copy-not-empty = In { $path } liegt schon ein Arbeitsbereich. Es wurde nichts geändert.
azworkspace-copy-failed = Die Sicherung ließ sich nicht verwenden ({ $why }).
azworkspace-busy-copy = Sicherung wird gespeichert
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
azworkspace-paste-other-name = Anderer Anbieter
azworkspace-paste-other = Fügen Sie den Schlüssel unter „SSH-Schlüssel" in den Einstellungen Ihres Anbieters ein
azworkspace-paste-open = { $company } öffnen
azworkspace-paste-checked = Geprüft am { $day }
azworkspace-paste-hetzner-1 = Öffnen Sie in der Hetzner Console Ihr Projekt und drücken Sie "Create Server".
azworkspace-paste-hetzner-2 = Drücken Sie unter "SSH keys" auf "Add SSH key", fügen Sie den Schlüssel ein und geben Sie ihm einen Namen.
azworkspace-paste-hetzner-note = Hetzner trägt Schlüssel nur bei neuen Servern ein. Bei einem laufenden Server tragen Sie ihn mit dem Passwort ein.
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
azworkspace-audit-fix-replace = Abhilfe: Erstellen Sie einen neuen Schlüssel, und ersetzen Sie diesen auf seinen Servern.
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
azworkspace-agent-automation = Für Programme erlauben
azworkspace-agent-any = Jede Nutzung ohne Frage
azworkspace-agent-log = Signaturen
azworkspace-agent-log-line = { $ago }: { $program } für { $dest } { $name }
azworkspace-agent-program-unknown = unbekanntes Programm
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
azworkspace-keymove-title = In Schlüsselbund verschieben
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
azworkspace-keymove-backup-failed = Die Sicherung konnte nicht verschlüsselt werden.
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
azworkspace-notify-note = Benachrichtigungen zeigen nur den Namen des Runners.

## Verbinden einer Seite (connect.rs, connect_fake.rs, ws_connect.rs, ws_connect_ui.rs, ws_connect_real.rs)

azworkspace-connect-step-token = Token
azworkspace-connect-step-records = DNS-Einträge
azworkspace-connect-step-resolves = DNS-Antwort
azworkspace-connect-step-registered = Website
azworkspace-connect-step-certificate = Zertifikat
azworkspace-connect-fix-new-token = Fügen Sie ein neues Token ein.
azworkspace-connect-fix-token-permission = Geben Sie dem Token Zone Read und DNS Edit für diese Zone.
azworkspace-connect-fix-add-zone = Fügen Sie die Domain dem Konto hinzu, oder nehmen Sie ein Token für ihre Zone.
azworkspace-connect-fix-name-servers = Tragen Sie beim Registrar die Nameserver von Cloudflare ein.
azworkspace-connect-fix-replace = Ersetzen Sie diese DNS-Einträge.
azworkspace-connect-fix-wait-dns = Warten Sie einige Minuten und versuchen Sie es dann erneut.
azworkspace-connect-fix-dns-proof = Öffnen Sie Port 80 der Server, oder verbinden Sie mit einem Cloudflare-Token.
azworkspace-connect-fix-try-again = Versuchen Sie es erneut
azworkspace-connect-fix-import-key = Fügen Sie den Eigentümerschlüssel ein.
azworkspace-connect-no-owner-key = Kein Eigentümerschlüssel auf diesem Computer.
azworkspace-connect-no-keychain = Kein Schlüsselbund auf diesem Computer.
azworkspace-connect-owner-key-invalid = Das ist kein Eigentümerschlüssel.
azworkspace-connect-owner-key-other = Ein anderer Eigentümerschlüssel ist bereits gespeichert.
azworkspace-connect-import-failed = Schlüssel nicht importiert: { $why }
azworkspace-connect-host-invalid = { $host } ist kein Hostname.
azworkspace-connect-addresses-count = Ein Host zeigt auf 1 bis { $most } Server.
azworkspace-connect-zone-pending = { $zone } ist ausstehend. Nameserver: { $servers }
azworkspace-connect-records-in-the-way = Andere DNS-Einträge bei { $host }: { $records }
azworkspace-connect-orange-cloud = { $host } antwortet über den Proxy von Cloudflare: { $found }
azworkspace-connect-not-resolving = { $host } antwortet nach { $minutes } Minuten nicht. Es fehlt: { $missing }
azworkspace-connect-no-name-servers = Keine Nameserver für { $host }.
azworkspace-connect-port-80-closed = Port 80 der Server ist geschlossen.
azworkspace-connect-register-failed = { $host } nicht registriert: { $why }
azworkspace-connect-cert-failed = Kein Zertifikat für { $host }: { $why }
azworkspace-connect-cert-names = Für { $host } wurde nichts bestellt: { $why }
azworkspace-connect-cert-later = Noch kein Zertifikat für { $host }: { $why }
azworkspace-pageconnect-button = Verbinden
azworkspace-pageconnect-host = Hostname
azworkspace-pageconnect-host-placeholder = shop.example.com
azworkspace-pageconnect-provider = DNS bei { $provider }
azworkspace-pageconnect-provider-unknown = DNS-Anbieter unbekannt
azworkspace-pageconnect-next = Weiter
azworkspace-pageconnect-way-cloudflare = Cloudflare-Token
azworkspace-pageconnect-way-provider = Schlüssel von { $provider }
azworkspace-pageconnect-way-manual = Von Hand
azworkspace-pageconnect-token = Cloudflare-Token
azworkspace-pageconnect-token-placeholder = Token einfügen
azworkspace-pageconnect-provider-key-field = API-Schlüssel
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
azworkspace-pageconnect-no-target = Noch keine Webserver.
azworkspace-pageconnect-source = Quelle
azworkspace-pageconnect-source-placeholder = Ordner, Website-Datei (.sdt) oder Link
azworkspace-pageconnect-source-missing = Nennen Sie den Ordner, die Datei oder den Link der Website.
azworkspace-pageconnect-start = Verbinden
azworkspace-pageconnect-row-waiting = Wartet
azworkspace-pageconnect-row-done = Fertig
azworkspace-pageconnect-row-served = Die Server haben die Website bereits
azworkspace-pageconnect-row-skipped = Übersprungen
azworkspace-pageconnect-replace = Ersetzen
azworkspace-pageconnect-new-token = Neues Token
azworkspace-pageconnect-again = Erneut versuchen
azworkspace-pageconnect-records = DNS-Einträge zum Hinzufügen
azworkspace-pageconnect-copy = Kopieren
azworkspace-pageconnect-token-missing = Kein Token für { $zone }.
azworkspace-pageconnect-no-provider-key = Kein gespeicherter Schlüssel von { $provider }.
azworkspace-pageconnect-connected = { $host } ist verbunden
azworkspace-busy-pageconnect-find = Anbieter wird gesucht
azworkspace-busy-pageconnect-step = Wird verbunden
## The Overview's guide and its cards

azworkspace-you-title = Was trifft auf Sie zu?
azworkspace-you-business = Ich habe einen Laden oder eine Firma
azworkspace-you-team = Ich arbeite in einem Team
azworkspace-you-builder = Ich entwickle Websites und Software
azworkspace-you-experienced = Ich kenne mich gut aus
azworkspace-area-mail-start = E-Mail einrichten
azworkspace-area-mail-add = Postfach hinzufügen
azworkspace-area-see-updates = Updates anzeigen
azworkspace-area-on = An
azworkspace-area-off = Aus
azworkspace-nav-all = Alle anzeigen
azworkspace-nav-fewer = Weniger anzeigen
azworkspace-guide-website = Website veröffentlichen
azworkspace-guide-email = E-Mail mit eigener Domain
azworkspace-guide-files = Dateien mit dem Team teilen
azworkspace-guide-people = Personen hinzufügen
azworkspace-guide-join = Team beitreten
azworkspace-guide-ci = CI-Jobs ausführen
azworkspace-server-key-info = Mit diesem Schlüssel lässt der Server diese App herein. Ihr Hoster nennt ihn SSH-Schlüssel.

azworkspace-guide-title = Was möchten Sie tun?
azworkspace-guide-server = Server hinzufügen
azworkspace-guide-domain = Domain hinzufügen
azworkspace-tile-open = Öffnen
azworkspace-tile-people = { $count ->
    [0] Noch kein Team
    [one] Ein Team
   *[other] { $count } Teams
}
azworkspace-tile-pages = { $count ->
    [0] Noch keine Website
    [one] Eine Website
   *[other] { $count } Websites
}

## Die Begriffe des Hostings: Runner, Seiten, Datenbanken

azworkspace-guide-database = Datenbank hinzufügen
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
azworkspace-pageconnect-dc-note = Ihr Browser öffnet die Seite des Anbieters, auf der Sie die DNS-Einträge bestätigen. Es wird weder ein Token noch ein Schlüssel gespeichert. Für das Zertifikat muss Port 80 erreichbar sein.
azworkspace-pageconnect-dc-addresses = Domain Connect unterstützt 1 oder 2 IPv4-Serveradressen. Wählen Sie ein anderes Ziel oder eine andere Methode.
azworkspace-pageconnect-dc-unavailable = Domain Connect ist für diesen Host nicht verfügbar.
azworkspace-pageconnect-row-dc-waiting = Wartet auf Bestätigung in Ihrem Browser
azworkspace-pageconnect-dc-open = Im Browser öffnen
azworkspace-pageconnect-dc-copy = Link kopieren

# Fixierte Seiten im Arbeitsspeicher und Lastspitzen-Reserve
azworkspace-pages-pin-needs-proxy = Nur eine Website auf eigenen Servern kann im Arbeitsspeicher bleiben.
azworkspace-networks-memory-range = Der Arbeitsspeicher muss zwischen { $min } und { $max } MiB liegen, und die Lastspitzen-Reserve muss eine ganze Zahl in MiB sein.
azworkspace-networks-headroom-too-large = Die Lastspitzen-Reserve ({ $headroom } MiB) muss kleiner als der gesamte Arbeitsspeicher ({ $memory } MiB) sein.
azworkspace-pages-backend-pin-budget = Der Arbeitsspeicher reicht nicht für die Websites, die dort gehalten werden, mit der Reserve für Lastspitzen. Erhöhen Sie memory-mb, verringern Sie surge-headroom-mb, oder nehmen Sie eine Website aus dem Arbeitsspeicher.
azworkspace-pages-backend-memory-full = Der Arbeitsspeicher für Websites ist auf dem Server voll. Erhöhen Sie memory-mb oder entfernen Sie eine Website.
azworkspace-pages-backend-access-unsure = Es wurde nichts veröffentlicht. Diese Website verlangt vielleicht eine Anmeldung, und nicht alle Server antworten. Versuchen Sie es erneut, sobald alle Server erreichbar sind.
azworkspace-pages-backend-access-missing = Es wurde nichts veröffentlicht. Diese Website verlangt eine Anmeldung, aber der Server hat keine Einstellungen dafür. Legen Sie zuerst fest, wer die Website sehen darf.
azworkspace-busy-pages-pin = Speichereinstellungen werden gespeichert
azworkspace-busy-pages-memory = Einstellungen werden gespeichert
azworkspace-pages-done-pin = Die Server halten die Website im Arbeitsspeicher.
azworkspace-pages-done-unpin = Die Server halten die Website nicht mehr im Arbeitsspeicher.
azworkspace-pages-done-memory = Die Speichereinstellungen wurden für das Netzwerk gespeichert.
azworkspace-pages-chip-pinned = Im Arbeitsspeicher
azworkspace-pages-report-pinned = im Arbeitsspeicher
azworkspace-pages-report-memory = Index { $index }, Inhalte { $bodies }, Cache { $cache }
azworkspace-pages-pin-in-memory = Im Arbeitsspeicher halten
azworkspace-pages-sheet-memory = Arbeitsspeicher
azworkspace-pages-memory-mb = Speicherpool (MiB)
azworkspace-pages-memory-mb-ph = 2048
azworkspace-pages-surge-headroom-mb = Lastspitzen-Reserve (MiB)
azworkspace-pages-surge-headroom-mb-ph = 256
azworkspace-pages-memory-summary = Netzwerk { $network }: { $memory } MiB Pool, { $headroom } MiB Lastspitzen-Reserve
azworkspace-pages-memory-edit = Arbeitsspeicher
azworkspace-save = Speichern

# AzCI-Verbund-Aktionen für Rechner
azworkspace-mesh-update-pull-only = { $name } aktualisiert sich selbst. Führen Sie dort `azci update --apply` aus.
azworkspace-mesh-remove-founder = { $name } hat den Eigentümerschlüssel und bleibt im Netzwerk. Führen Sie dort `azci leave` aus, um das Netzwerk zu beenden.
azworkspace-mesh-remove-owner-only = Nur der Rechner mit dem Eigentümerschlüssel kann { $name } aus dem Netzwerk entfernen.

# Datenbank-SQL-Relay
azworkspace-busy-databases = Datenbank-Relay wird aktualisiert
azworkspace-databases-access = Zugriff
azworkspace-databases-access-ro = Nur Lesen
azworkspace-databases-access-rw = Lesen und Schreiben
azworkspace-databases-access-asking = Es wird geprüft, ob { $host } in die Datenbank schreibt.
azworkspace-databases-access-reads = { $host } liest nur aus der Datenbank.
azworkspace-databases-access-writes = { $host } schreibt in die Datenbank.
azworkspace-databases-access-not-said = { $host } gibt nicht an, ob die Website in die Datenbank schreibt. Wählen Sie den Zugriff.
azworkspace-databases-access-choose = Wählen Sie zuerst den Zugriff.
azworkspace-databases-alias-invalid = Geben Sie einen Alias aus Buchstaben, Ziffern, _ oder - ein (höchstens 40 Zeichen, nicht mit - beginnend).
azworkspace-databases-audit = Prüfprotokoll
azworkspace-databases-unsure = Ob { $servers } die Änderung übernommen hat, ist nicht bekannt. Versuchen Sie es erneut.
azworkspace-databases-password-may-stay = Die Website verwendet die Datenbank auf { $servers } nicht mehr. Die Einstellungen dort waren beschädigt, daher kann das Passwort noch unter diesen Geheimnissen sein: { $secrets }. Löschen Sie die, die Sie nicht brauchen.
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
azworkspace-databases-backend-key-failed = Eigentümerschlüssel nicht lesbar: { $why }
azworkspace-databases-backend-not-built = Dieser Build enthält { $what } für Datenbank-Relay-Aufrufe nicht.
azworkspace-databases-no-server = Noch kein Server hat { $host }. Veröffentlichen Sie zuerst die Website.
azworkspace-databases-missed = { $servers } hat die Änderung nicht übernommen. Versuchen Sie es erneut.
azworkspace-databases-gone-meanwhile = { $host } nutzt jetzt eine Datenbank, die nicht mehr in der Liste steht. Verbinden Sie die Website mit einer anderen.
azworkspace-databases-page-has-one = { $host } nutzt { $name }. Verbinden Sie die Website in der Zeile der Datenbank, die sie nutzen soll.
azworkspace-overview-empty = Noch nichts eingerichtet
azworkspace-server-change = Ändern
azworkspace-server-change-title = Server ändern
azworkspace-model-server-programs = Auf { $name } läuft azproxy oder azci mit der jetzigen Adresse. Entfernen Sie den Server aus der Liste und fügen Sie ihn mit der neuen Adresse wieder hinzu.
azworkspace-model-domain-people = { $count } Personen haben eine Adresse bei { $name }. Entfernen Sie diese zuerst.
azworkspace-domain-remove = Aus der Liste entfernen
azworkspace-ask-domain-title = Domain entfernen?
azworkspace-ask-domain = { $name } verschwindet aus der Liste. Die Domain und ihre DNS-Einträge ändern sich nicht.
azworkspace-ask-domain-go = Domain entfernen
azworkspace-close-unsaved = Nicht gespeichert
azworkspace-close-save = Speichern und schließen
azworkspace-close-question = Es läuft noch etwas
azworkspace-close-text = Wenn AzWorkspace jetzt schließt, bricht es mittendrin ab.
azworkspace-work-lost = Eine Aufgabe endete ohne Ergebnis.
azworkspace-left-server-check = Die Abmeldung hat eine Serverprüfung abgebrochen.
azworkspace-left-host-key = Die Abmeldung hat die Prüfung eines Fingerabdrucks abgebrochen.
azworkspace-left-mail-server = Die Abmeldung hat eine Änderung am Mailserver abgebrochen.
azworkspace-left-mailbox = Ein Postfach wurde nicht angelegt, weil Sie sich abgemeldet haben.
azworkspace-left-test-mail = Die Abmeldung hat die Testmail abgebrochen.
azworkspace-left-names = Die Abmeldung hat eine Änderung an einer Domain abgebrochen.
azworkspace-left-keys = Die Abmeldung hat eine Änderung an einem Schlüssel abgebrochen.
azworkspace-left-drive = Die Abmeldung hat eine Änderung am Team-Laufwerk abgebrochen.
azworkspace-left-settings = Die Abmeldung hat eine Änderung an den Einstellungen abgebrochen.
azworkspace-left-order = Die Abmeldung hat eine Bestellung abgebrochen.
azworkspace-left-page = Die Abmeldung hat eine Änderung an einer Website abgebrochen.
azworkspace-left-update = Die Abmeldung hat ein Update abgebrochen.
azworkspace-left-install = Die Abmeldung hat eine Installation abgebrochen.
azworkspace-left-servers = Die Abmeldung hat eine Änderung an den Servern abgebrochen.
azworkspace-left-listed = Ein gelöschter Server steht noch in der Liste von azproxy.
azworkspace-close-after = Danach schließen
azworkspace-close-now = Jetzt schließen
azworkspace-close-stay = Bleiben
azworkspace-install-ended = { $count } Apps installiert, { $failed } fehlgeschlagen.
azworkspace-storage-saved = Gespeichert
azworkspace-databases-backend-unreachable = Der Server ist nicht erreichbar. Prüfen Sie die Verbindung und versuchen Sie es erneut.
azworkspace-databases-bind = Website verbinden
azworkspace-databases-bind-alias = Alias
azworkspace-databases-bind-alias-ph = main
azworkspace-databases-bind-for = Website mit { $name } verbinden
azworkspace-databases-bind-go = Website verbinden
azworkspace-databases-bind-host = Website-Host
azworkspace-databases-bind-host-invalid = Geben Sie einen gültigen Hostnamen wie wp.azlin.io ein.
azworkspace-databases-bind-host-opt = Website (optional)
azworkspace-databases-bind-host-ph = wp.azlin.io
azworkspace-databases-bind-limit = Eine Datenbank kann höchstens { $max } Websites haben.
azworkspace-databases-bind-partial = Auf { $host } verbunden, aber nicht erreicht: { $missed }.
azworkspace-databases-check = Prüfen
azworkspace-databases-check-failed = Verbindungsprüfung für { $alias } fehlgeschlagen.
azworkspace-databases-check-ok = Verbindungsprüfung für { $alias } erfolgreich.
azworkspace-databases-done-bind = Datenbank auf { $host } verbunden.
azworkspace-databases-done-secret = Passwort auf { $host } aktualisiert.
azworkspace-databases-bind-silent = Datenbank auf { $host } verbunden. { $silent } hat nicht geantwortet. Falls die Website auch dort liegt, verbinden Sie sie später noch einmal.
azworkspace-databases-secret-silent = Passwort auf { $host } aktualisiert. { $silent } hat nicht geantwortet. Falls die Website auch dort liegt, setzen Sie das Passwort später noch einmal.
azworkspace-databases-secret-partial = Passwort geändert auf { $host }, aber nicht auf: { $missed }.
azworkspace-databases-bind-partial-silent = Auf { $host } verbunden, aber nicht erreicht: { $missed }. { $silent } hat nicht geantwortet. Falls die Website auch dort liegt, verbinden Sie sie später noch einmal.
azworkspace-databases-secret-partial-silent = Passwort geändert auf { $host }, aber nicht auf: { $missed }. { $silent } hat nicht geantwortet. Falls die Website auch dort liegt, setzen Sie das Passwort später noch einmal.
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
azworkspace-databases-secret-value-empty = Geben Sie das Passwort ein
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
azworkspace-databases-stmt-refused = Abgelehnt

# Eine Site: Monitor, Versionen, Zustand
azworkspace-view-site-visitors = Besucher
azworkspace-view-site-load = Auslastung
azworkspace-view-site-monitor = Statistik
azworkspace-view-site-versions = Versionen
azworkspace-view-site-health = Zustand
azworkspace-view-site-changes = Änderungen
azworkspace-busy-site = Server werden geprüft
azworkspace-site-failed = Das hat nicht geklappt: { $why }
azworkspace-site-none = Noch keine Website auf eigenen Servern
azworkspace-site-no-numbers = Noch keine Zahlen
azworkspace-site-look = Jetzt prüfen
azworkspace-site-refresh = Änderungen jetzt zeigen
azworkspace-site-refreshed = { $site } zeigt jetzt alle Änderungen.
azworkspace-busy-refresh = Änderungen werden geladen
azworkspace-site-requests = Anfragen, 24 Stunden
azworkspace-site-peak = Bis zu { $count } pro Minute um { $clock }
azworkspace-site-errors = Fehler
azworkspace-site-speed = Antwortzeit
azworkspace-site-p95 = 95 von 100 in { $time }
azworkspace-site-half = Hälfte der Antworten
azworkspace-site-most = 95 von 100 Antworten
azworkspace-site-memory = Arbeitsspeicher
azworkspace-site-cache = Aus dem Cache
azworkspace-site-surge = Viele Besucher von { $from } bis { $to }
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
azworkspace-site-app-memory = Arbeitsspeicher der App
azworkspace-site-app-memory-now = { $memory }, { $count ->
    [one] { $count } Prozess
   *[other] { $count } Prozesse
}
azworkspace-site-app-memory-ended = { $memory }, { $count ->
    [one] einmal beendet: zu wenig Arbeitsspeicher
   *[other] { $count }-mal beendet: zu wenig Arbeitsspeicher
}
azworkspace-site-app-memory-no-process = Läuft nicht
azworkspace-site-app-memory-not-started = Auf diesem Server nicht gestartet
azworkspace-site-app-memory-no-answer = Der App-Runner antwortet nicht
azworkspace-site-app-memory-not-known = Unbekannt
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
azworkspace-changes-site = Diese Website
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
azworkspace-changes-pause-on = Website pausiert
azworkspace-changes-pause-off = Website wieder online
azworkspace-changes-mode-auto = Neue Versionen gehen sofort online
azworkspace-changes-mode-staged = Neue Versionen warten auf eine Freigabe
azworkspace-changes-preview = Vorschau-Links: { $name }
azworkspace-changes-access = Anmeldung der Website: { $name }
azworkspace-changes-access-open = Alle können die Website besuchen
azworkspace-changes-access-team = Nur das Team kann die Website besuchen
azworkspace-changes-runs-on = Die App läuft auf { $name }
azworkspace-changes-browsers = Browser-Cache: { $name }
azworkspace-changes-approval = Version { $name } freigegeben
azworkspace-changes-no-approval = Keine Freigabe mehr nötig
azworkspace-changes-pinned = Im Arbeitsspeicher gehalten
azworkspace-changes-unpinned = Aus dem Arbeitsspeicher entlassen
azworkspace-changes-removed = Website entfernt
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
azworkspace-site-keys-may-ask = Live nach Freigabe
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
azworkspace-site-keys-waits = Wartet auf Freigabe
azworkspace-site-keys-let = Live schalten
azworkspace-site-keys-no-name = Geben Sie einen Namen ein
azworkspace-site-keys-no-store = Kein Speicher für Geheimnisse ist aktiv
azworkspace-site-keys-several-networks = Diese Website ist in mehreren Netzwerken: Verwenden Sie azproxy deploy-key
azworkspace-site-keys-taken = „{ $name }“ ist schon im Speicher. Geben Sie einen anderen Namen ein
azworkspace-site-keys-running = Warten Sie, bis die Änderung davor fertig ist
azworkspace-access-keys-ask = Diese Schlüssel ersetzen?
azworkspace-access-keys-yes = Ja
azworkspace-access-keys-no = Nein
azworkspace-access-keys-decide = Entscheiden Sie über die Deploy-Schlüssel
azworkspace-site-keys-used = zuletzt benutzt { $date }
azworkspace-site-keys-by-owner = Vom Inhaber erstellt
azworkspace-site-keys-by = Angelegt von { $name }
azworkspace-site-keys-by-left = Angelegt von { $name }, nicht mehr dabei
azworkspace-site-keys-by-other = Von jemand anderem angelegt
azworkspace-site-keys-needed = „{ $name }“ wurde beendet. Sein CI braucht einen neuen Schlüssel
azworkspace-site-keys-enough = Nicht nötig
azworkspace-site-keys-left-over = „{ $name }“ konnte nicht gespeichert werden. Beenden Sie den Schlüssel
azworkspace-site-keys-stored-done = „{ $name }“ ist gespeichert
azworkspace-site-keys-stored-without = „{ $name }“ ist gespeichert. Nicht aktualisiert: { $servers }
azworkspace-site-keys-stopped-done = „{ $name }“ ist beendet
azworkspace-site-keys-stopped-without = „{ $name }“ ist nicht überall beendet. Der Schlüssel gilt vielleicht noch auf: { $servers }. Diese Server beenden ihn, sobald sie wieder erreichbar sind.
azworkspace-site-keys-let-done = Version { $version } geht live
azworkspace-site-keys-let-without = Version { $version } ist nicht überall live. Es fehlt noch: { $servers }
azworkspace-ask-site-key-title = Schlüssel beenden?
azworkspace-ask-site-key = Jobs mit „{ $name }“ laden nichts mehr hoch, und seine Vorschauen schließen.
azworkspace-ask-site-let-title = Live schalten?
azworkspace-ask-site-let = Version { $version } darf, was neben ihr steht.
azworkspace-busy-site-key-make = Schlüssel wird erstellt
azworkspace-busy-site-key-stop = Schlüssel wird beendet
azworkspace-busy-site-key-let = Wird live geschaltet
azworkspace-changes-deploy-keys = Deploy-Schlüssel: { $more }
azworkspace-changes-no-deploy-keys = Keine Deploy-Schlüssel
azworkspace-changes-key-preview = Vorschau von Version { $name }
azworkspace-busy-times = Zeiten werden geladen
azworkspace-times-failed = Die Zeiten der Jobs konnten nicht gelesen werden: { $why }
azworkspace-times-none = Keine Jobs in diesem Zeitraum
azworkspace-times-time = Laufzeit
azworkspace-times-cpu = Prozessor: { $time }
azworkspace-times-runs = Ausführungen
azworkspace-times-failed-runs = { $count } fehlgeschlagen
azworkspace-times-runs-each = { $count } Ausführungen, je { $time }
azworkspace-times-wait = Wartezeit, 95 von 100
azworkspace-times-cache = Aus dem Cache
azworkspace-times-by-day = Laufzeit pro Tag (UTC)
azworkspace-times-by-week = Laufzeit pro Woche
azworkspace-times-most = Längste Laufzeit
azworkspace-times-slower = Diese Woche langsamer
azworkspace-times-slower-was = vorher { $before }, jetzt { $now }, auf { $machine }
azworkspace-times-machines = Maschinen

# Datenbanken: Erweitert
azworkspace-advdb-nothing = Diese Website hat noch keine Datenbank.
azworkspace-advdb-unknown = Noch keine Antwort der Server.
azworkspace-advdb-running = Eine Änderung dieser Datenbank läuft.
azworkspace-advdb-several-networks = Diese Website ist in mehreren Netzwerken. Stellen Sie ihre Datenbank mit azproxy in jedem davon ein.
azworkspace-advdb-elsewhere = Die Änderung an der Datenbank von { $site } ist beendet. Das Ergebnis steht dort.
azworkspace-advdb-number-ph = Zahl
azworkspace-advdb-defaults = SQL-Vorgaben
azworkspace-advdb-max-running = Gleichzeitige Abfragen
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

# Warum ein Server etwas nicht getan hat (ws_answer.rs): ein Text für sich und das Ende von „hat die Änderung nicht erhalten: …“
azworkspace-answer-unreachable = Nicht erreichbar
azworkspace-answer-silent = Antwortet nicht
azworkspace-answer-unreadable = Unbekannte Antwort
azworkspace-answer-old = Das azproxy dort ist zu alt. Aktualisieren Sie den Server.
azworkspace-answer-needs-database = Die Website braucht eine Datenbank
azworkspace-answer-no-site = Die Website gibt es dort nicht
azworkspace-answer-no-version = Die Version gibt es dort nicht
azworkspace-answer-no-server = azproxy läuft dort nicht
azworkspace-answer-preparing = Die Seiten werden noch erstellt
azworkspace-answer-not-yet = Zeigt noch die vorige Version
azworkspace-answer-not-seen = Unbekannt, welche Version dort zu sehen ist
azworkspace-answer-not-held-back = Neue Versionen gehen dort sofort online
azworkspace-answer-not-for-it = Nicht für diesen Server bestimmt
azworkspace-answer-no-database = Die Website hat dort keine Datenbank
azworkspace-answer-database = Die Datenbank antwortet nicht oder lehnt die Anmeldung ab
azworkspace-answer-statements = Freigegebene Abfragen laufen nicht
azworkspace-answer-statements-unasked = Unbekannt, ob die freigegebenen Abfragen laufen
azworkspace-answer-secrets = Geheimnisse der Website sind noch dort
azworkspace-answer-log = Das Protokoll wurde von anderer Stelle geändert
azworkspace-answer-busy = Dort läuft gerade eine andere Änderung
azworkspace-answer-mail-refused = Abgelehnt. Prüfen Sie den Mailserver, den Benutzer und den Absender.
azworkspace-answer-stranger = Dieser Computer kennt den Server nicht
azworkspace-answer-refused = Abgelehnt: { $why }
azworkspace-answer-failed = Fehlgeschlagen: { $why }
azworkspace-answer-unreached = Nicht erreicht: { $why }
azworkspace-answer-not-known = Unbekannt: { $why }
azworkspace-answer-not-asked = Nicht gefragt: { $why }

# Site: Erweitert
azworkspace-busy-outside = Der Mailserver wird geändert
azworkspace-busy-outside-test = Die Testmail wird gesendet
azworkspace-outside-mail = E-Mail
azworkspace-outside-host = Mailserver
azworkspace-outside-host-ph = smtp.example.org
azworkspace-outside-port = Port
azworkspace-outside-port-ph = 587
azworkspace-outside-port-range = Der Port ist eine Zahl von 1 bis { $most }.
azworkspace-outside-user = Benutzer
azworkspace-outside-user-ph = Ohne Anmeldung
azworkspace-outside-password = Passwort
azworkspace-outside-password-ph = Passwort
azworkspace-outside-password-kept = Gespeichert
azworkspace-outside-from = Absender
azworkspace-outside-from-ph = shop@example.org
azworkspace-outside-per-hour = Empfänger pro Stunde und Server
azworkspace-outside-per-hour-ph = 200
azworkspace-outside-per-hour-range = Empfänger pro Stunde ist eine Zahl von 1 bis { $most }.
azworkspace-outside-previews = E-Mails aus Vorschauen senden
azworkspace-outside-previews-too = auch Vorschauen
azworkspace-outside-kept-back = { $count ->
    [one] Eine E-Mail aus Vorschauen nicht gesendet, an { $to }
   *[other] { $count } E-Mails aus Vorschauen nicht gesendet, die letzte an { $to }
}
azworkspace-outside-kept-back-unknown = E-Mails aus Vorschauen: Anzahl nicht lesbar
azworkspace-outside-save = Speichern
azworkspace-outside-saved = Mailserver auf allen Servern gespeichert.
azworkspace-outside-off = Entfernen
azworkspace-outside-off-done = Mailserver auf allen Servern entfernt.
azworkspace-outside-to = Testmail an
azworkspace-outside-to-ph = sie@example.org
azworkspace-outside-test = Testmail senden
azworkspace-outside-last = Letzte E-Mails
azworkspace-outside-line = { $what }, an { $to }
azworkspace-outside-running = Eine Änderung dieses Mailservers läuft.
azworkspace-outside-elsewhere = Mailserver von { $site }: fertig, sehen Sie dort nach.
azworkspace-outside-missing = Mailserver und Absender werden gebraucht.
azworkspace-outside-save-first = Speichern Sie zuerst: Der Test nimmt, was gespeichert ist.
azworkspace-outside-no-address = Geben Sie eine Mailadresse für den Test ein.
azworkspace-outside-sent = Gesendet
azworkspace-outside-held = Vorschau, nicht gesendet
azworkspace-outside-changing = Version wechselte gerade, nicht gesendet
azworkspace-outside-refused = Vom Mailserver abgelehnt
azworkspace-outside-refused-here = Keine gültige E-Mail
azworkspace-outside-away = Mailserver antwortet nicht
azworkspace-outside-none = Kein Mailserver
azworkspace-outside-unreadable = Einstellungen nicht lesbar
azworkspace-outside-limit-hour = Grenze pro Stunde erreicht
azworkspace-outside-limit-recipients = Zu viele Empfänger
azworkspace-outside-limit-size = E-Mail zu groß
azworkspace-outside-unknown = Unbekannt, ob sie gesendet wurde
azworkspace-outside-given-up = Von der App abgebrochen
azworkspace-outside-not-known = Unbekannte Antwort
azworkspace-outside-line-refused = { $count } abgelehnt
azworkspace-outside-hosts = Hosts
azworkspace-outside-hosts-none = Keine
azworkspace-outside-hosts-not-listed = Nicht in azproxy.json
azworkspace-outside-hosts-not-public = Private Adresse
azworkspace-outside-hosts-here = Führt zu diesem Server
azworkspace-outside-hosts-no-address = Keine Adresse
azworkspace-outside-hosts-silent = Antwortet nicht
azworkspace-outside-hosts-port = Port ist nicht offen
azworkspace-outside-hosts-not-https = Nur HTTPS ist möglich
azworkspace-outside-hosts-not-understood = Anfrage nicht lesbar
azworkspace-outside-hosts-old-version = Alte Version
azworkspace-outside-hosts-sign-in = Keine Anmeldung
azworkspace-outside-hosts-not-tls = Kein HTTPS
azworkspace-outside-hosts-other-name = HTTPS für einen anderen Host
azworkspace-ask-outside-title = Mailserver entfernen?
azworkspace-ask-outside = { $site } sendet keine E-Mails mehr.

# ---- questions before something that cannot be taken back, and what was missing (21 December) ----

azworkspace-ask-title = Fortfahren?
azworkspace-ask-other = Das kann nicht rückgängig gemacht werden.
azworkspace-ask-go = Fortfahren
azworkspace-ask-server-title = Server entfernen
azworkspace-ask-server = Nimmt { $name } aus der Liste, mit Schlüsselverweis und den Zuordnungen zu Websites, Netzwerken und Mail. Der Server selbst läuft weiter.
azworkspace-ask-server-go = Entfernen
azworkspace-ask-mode-title = Hosting ändern
azworkspace-ask-mode = Dann liefern Ihre Server { $page } aus. Der Freigabe-Link wird entfernt.
azworkspace-ask-mode-go = Ändern
azworkspace-ask-link-title = Freigabe-Link entfernen
azworkspace-ask-link = Der Link zu { $page } öffnet nichts mehr.
azworkspace-ask-link-go = Entfernen
azworkspace-ask-team-title = Neu freigeben
azworkspace-ask-team = Dieser Computer verlässt die gemeinsame Liste, die er nicht öffnen kann. Die Liste im Ordner wird nicht gelöscht. Alles, was dieser Computer vom Arbeitsbereich hat, bleibt erhalten. Wählen Sie einen anderen Ordner, und laden Sie alle neu ein.
azworkspace-ask-team-go = Neu freigeben
azworkspace-server-confirm = Server bestätigen
azworkspace-key-other = Anderer Schlüssel
azworkspace-hostkey-set-up-again = Wurde der Server neu aufgesetzt? Entfernen Sie den Server und fügen Sie ihn neu hinzu.
azworkspace-mesh-host-key-changed = Der Hostschlüssel von { $host } ist nicht der bestätigte. Es wurde nichts gesendet.
azworkspace-log-azproxy = azproxy: { $text }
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
azworkspace-fleet-adopt = Vorhandene Installation verwenden
azworkspace-fleet-newest = Neueste Version: { $version }
azworkspace-fleet-empty = Noch keine Server
azworkspace-fleet-not-looked = Noch nicht geprüft
azworkspace-fleet-current = Aktuell
azworkspace-fleet-all-current = Aktuell
azworkspace-fleet-outdated = Veraltet
azworkspace-fleet-count = { $count } von { $all } veraltet
azworkspace-fleet-unknown = Version nicht bekannt
azworkspace-fleet-other = Kein Release-Build
azworkspace-fleet-stopped-service = Dienst angehalten
azworkspace-fleet-outdated-tag = { $program }, alt
azworkspace-fleet-stopped-tag = { $program }, angehalten
azworkspace-fleet-list-tag = Serverliste vom { $date }
azworkspace-fleet-line = { $count ->
    [one] Ein Server ist veraltet.
   *[other] { $count } Server sind veraltet.
}
azworkspace-fleet-others = Auch in diesem Netzwerk: { $servers }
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
azworkspace-fleet-left-failed = Der Server ist noch in einem Netzwerk von azproxy und bekommt dessen Websites. Der Grund steht im Verlauf.
azworkspace-busy-fleet-leave = Server wird aus seinen Netzwerken entfernt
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
azworkspace-fleet-keys = Die Schlüssel liegen jetzt im Schlüsselbund. Der Ordner enthält sie noch unverschlüsselt.
azworkspace-fleet-keys-delete = Schlüsseldateien löschen
azworkspace-fleet-keys-keep = Behalten
azworkspace-fleet-keys-deleted = Die Schlüsseldateien sind gelöscht.
azworkspace-fleet-step-updating = Wird aktualisiert …
azworkspace-fleet-step-preparing = App-Runner wird installiert …
azworkspace-fleet-step-watching = Websites werden geprüft …
azworkspace-fleet-step-updated = Aktualisiert
azworkspace-fleet-step-current = War aktuell
azworkspace-fleet-step-taken-back = Zurückgesetzt
azworkspace-fleet-step-failed = Nicht geändert
azworkspace-fleet-step-broken = Antwortet nach dem Zurücksetzen nicht
azworkspace-fleet-step-unknown = Programm unbekannt
azworkspace-fleet-step-no-program = Kein passendes Programm in der Version
azworkspace-fleet-step-skipped = Nicht aktualisiert
azworkspace-fleet-why-service = Zurückgesetzt: { $service } lief nicht stabil
azworkspace-fleet-why-site = Zurückgesetzt: { $site } antwortete nicht mehr
azworkspace-fleet-why-other = Zurückgesetzt
azworkspace-fleet-done = Aktuell: { $network }
azworkspace-fleet-stopped = Die Aktualisierung ist auf { $server } fehlgeschlagen. Auf jedem Server läuft die vorherige Version.
azworkspace-fleet-broken = { $server } antwortet nach dem Zurücksetzen nicht. Sehen Sie sich den Server an.
azworkspace-fleet-not-known = Es ist nicht bekannt, was jetzt auf { $server } läuft. Sehen Sie auf dem Server nach; der Grund steht im Verlauf.
azworkspace-fleet-no-program = Die Version enthält kein Programm für { $server }.
azworkspace-fleet-back-done = Vorherige Version wiederhergestellt: { $network }
azworkspace-fleet-back-failed = Das Zurücksetzen ist auf { $server } fehlgeschlagen.
azworkspace-fleet-list-done = { $network } hat die Serverliste vom { $date }.
azworkspace-fleet-list-missed = Die Serverliste vom { $date } hat { $servers } nicht erreicht.
azworkspace-busy-fleet-look = Server werden geprüft
azworkspace-busy-fleet-update = Server werden aktualisiert
azworkspace-busy-fleet-runner = App-Runner wird installiert …
azworkspace-busy-fleet-back = Wird zurückgesetzt
azworkspace-busy-fleet-import = Wird importiert
azworkspace-busy-fleet-adopt = Server wird gelesen
azworkspace-busy-fleet-list = Serverliste wird gesendet

# ---- open a .sdt file (21 December) ----

azworkspace-file-open = Website-Datei öffnen …
azworkspace-file-title = Website
azworkspace-file-version = Version
azworkspace-file-publisher = Herausgeber
azworkspace-file-size = Größe
azworkspace-file-needs-runner = Braucht den App-Runner
azworkspace-file-runner-missing = Braucht den App-Runner, den kein Server dieses Netzwerks hat
azworkspace-file-needs-database = Braucht eine Datenbank
azworkspace-file-no-servers = Noch kein Webserver. Zuerst einen hinzufügen.
azworkspace-file-push = Ausliefern
azworkspace-file-push-again = Erneut ausliefern
azworkspace-file-copying = Wird kopiert …
azworkspace-file-checking = Wird geprüft …
azworkspace-file-done = Live
azworkspace-file-failed = Fehlgeschlagen
azworkspace-file-unsure = Keine Antwort
azworkspace-file-pushed = Version { $version } ist auf { $host } live.
azworkspace-file-missed = { $servers } hat die Website nicht übernommen. Erneut ausliefern.
azworkspace-file-may-have = Keine Antwort von { $servers }: Die Website ist dort möglicherweise live. Erneut ausliefern.
azworkspace-file-missed-and-may-have = { $servers } hat die Website nicht übernommen. Keine Antwort von { $unsure }: Die Website ist dort möglicherweise live. Erneut ausliefern.
azworkspace-file-heading = Datei
azworkspace-file-changed = Neue Version auf der Festplatte
azworkspace-file-review = Anzeigen
azworkspace-file-gone = { $file } ist nicht mehr da
azworkspace-file-find = Datei wählen …
azworkspace-file-other = Die Datei hat sich seit dem Öffnen geändert. Öffnen Sie sie erneut.
azworkspace-file-missing = Unter { $path } liegt keine Datei. Wählen Sie die Datei erneut.
azworkspace-file-old-form = { $path } hat das alte Format. Die Website neu verpacken.
azworkspace-file-not-signed = Die Signatur von { $path } ist nicht gültig. Die Datei neu beziehen.
azworkspace-file-damaged = { $path } ist beschädigt oder keine Website-Datei (.sdt).
azworkspace-busy-file-read = Datei wird gelesen
azworkspace-busy-file-push = Website wird veröffentlicht
azworkspace-sitecert-title = Zertifikat
azworkspace-sitecert-look = Zertifikat prüfen
azworkspace-sitecert-kept = { $by }, vom Server erneuert
azworkspace-sitecert-by-hand = { $by }, wird nicht erneuert
azworkspace-sitecert-self-signed = Selbst signiert, von Hand erstellt: Browser warnen
azworkspace-sitecert-untrusted = Von { $by }: Browser warnen
azworkspace-sitecert-stand-in = Noch keines: Browser warnen
azworkspace-sitecert-none = Keine Antwort über HTTPS
azworkspace-connect-fix-replace-certificate = Ersetzen Sie es durch ein Zertifikat von Let's Encrypt, das die Server erneuern. Das Zertifikat, das jetzt da ist, wird gelöscht.
azworkspace-connect-cert-self-signed = { $server } hat ein selbst signiertes Zertifikat, das von Hand erstellt wurde. Browser warnen.
azworkspace-connect-cert-untrusted = { $server } hat ein Zertifikat von { $by }. Browser warnen.
azworkspace-connect-cert-by-hand = { $server } hat ein Zertifikat von { $by }, das niemand erneuert.
azworkspace-connect-cert-stand-in = { $server } hat noch kein Zertifikat.
azworkspace-connect-cert-none = { $server } antwortet nicht über HTTPS.
azworkspace-pageconnect-look-first = Prüfen Sie zuerst diese Server
azworkspace-pageconnect-open-updates = Aktualisierungen öffnen
azworkspace-busy-pageconnect-look = Zertifikat wird geprüft
azworkspace-connect-cert-not-said = { $server } hat nicht geantwortet oder hat { $host } nicht.
azworkspace-connect-fix-send-token = Der DNS-Nachweis braucht Ihr Cloudflare-Token auf den Servern. Sie behalten es, um das Zertifikat zu erneuern, bis Sie unter Websites „Erneuerung beenden“ drücken. Nehmen Sie ein Token nur für diese Zone.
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
azworkspace-access-place-pages = Automatische Veröffentlichung
azworkspace-access-pages-after = Eine spätere Version ging live, bevor der Server davon wusste: { $names }. Sehen Sie sie an.
azworkspace-access-cause-removed = Person entfernt
azworkspace-access-cause-changed = Gruppen oder Regeln geändert
azworkspace-access-cause-device = Gerät verloren: { $device }
azworkspace-access-cause-back = Zugang war wieder da
azworkspace-access-hand-unassigned = { $count ->
    [one] 1 Eintrag gehört niemandem. Ordnen Sie ihn zu.
   *[other] { $count } Einträge gehören niemandem. Ordnen Sie sie zu.
}
azworkspace-access-hand-signing = Signaturschlüssel der Websites: neu erstellen, falls die Person eine Kopie hatte
azworkspace-access-hand-bucket = Zugangsschlüssel des Speichers { $name }: Alle nutzen denselben. Erstellen Sie dort einen neuen.
azworkspace-access-hand-provider = Anmeldung und Token bei { $name }: dort ändern
azworkspace-access-hand-database = Passwort der Datenbank { $name } ändern
azworkspace-access-hand-runner-secret = Wert des Runner-Geheimnisses { $name } ersetzen
azworkspace-access-hand-shared-place = Zugriff der Person auf den Ordner oder das Laufwerk des gemeinsamen Arbeitsbereichs entfernen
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
azworkspace-access-log-failed = Zugangsprotokoll nicht schreibbar: { $path }
azworkspace-access-log-big = Zugangsprotokoll zu groß: { $path }

# ---- Zugang: die Ansichten ----
azworkspace-busy-access = Zugang wird geprüft
azworkspace-access-check = Zugang prüfen
azworkspace-access-sheet = Zugang
azworkspace-access-sheet-change = Das entzieht den Zugang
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
    [one] 1 Dienst wird geprüft
   *[other] { $count } Dienste werden geprüft
 }
azworkspace-access-wait = Es werden noch Orte geprüft.
azworkspace-access-hours = { $count ->
    [one] Anmeldung gilt höchstens 1 Stunde
   *[other] Anmeldung gilt höchstens { $count } Stunden
}
azworkspace-access-links-until = Links zu Dateien enden von selbst bis { $day }
azworkspace-access-go-on = Zugang entziehen
azworkspace-access-open-title = Zugang noch offen
azworkspace-access-line = { $count ->
    [one] 1 Punkt noch offen
   *[other] { $count } Punkte noch offen
}
azworkspace-access-all-done = Nichts mehr offen
azworkspace-access-day-title = Heutiges Datum: { $day }?
azworkspace-access-day-text = { $count ->
    [one] Die Mitgliedschaften wurden zuletzt am { $before } verglichen. Stimmt das Datum, verliert 1 Person den Zugang. Wenn nicht, stellen Sie die Uhr dieses Computers.
   *[other] Die Mitgliedschaften wurden zuletzt am { $before } verglichen. Stimmt das Datum, verlieren { $count } Personen den Zugang. Wenn nicht, stellen Sie die Uhr dieses Computers.
}
azworkspace-access-day-yes = Datum ist richtig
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
azworkspace-access-nobody-title = Ohne Besitzer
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
azworkspace-access-places = Zugriff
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
azworkspace-access-rule-nowhere = Noch nicht aktiv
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
azworkspace-access-lost-any = Gerät verloren
azworkspace-access-hand-back = { $count ->
    [one] 1 entfernter Eintrag ist wieder da:
   *[other] { $count } entfernte Einträge sind wieder da:
}
azworkspace-access-allow = Wieder erlauben
azworkspace-access-regained = Die Person ist wieder in der Gruppe.
azworkspace-access-strangers-title = Nicht in dieser Gruppe
azworkspace-access-strangers-group = nur für { $group }

## Läufe von AzCI (runs.rs, ws_runs.rs)

azworkspace-runs-state-waiting = Wartet
azworkspace-runs-state-running = Läuft
azworkspace-runs-state-passed = Bestanden
azworkspace-runs-state-unchanged = Unverändert
azworkspace-runs-state-failed = Fehlgeschlagen
azworkspace-runs-state-cancelled = Gestoppt
azworkspace-runs-state-skipped = Übersprungen
azworkspace-runs-state-left-out = Ausgelassen
azworkspace-runs-state-partly = Unvollständig
azworkspace-runs-state-timed-out = Zeit überschritten
azworkspace-runs-state-blocked = Kann hier nicht laufen
azworkspace-runs-state-lost = Keine Antwort
# $state: der Zustand des Laufs; $time: wie lange er dauerte, als Uhr; $code: der Code des Laufs
azworkspace-runs-line = { $state } · { $time } · { $code }
azworkspace-runs-stop = Stoppen
azworkspace-runs-stopped = Die Ausführung { $code } wurde gestoppt.
azworkspace-runs-back = Alle Ausführungen
azworkspace-runs-looking = Ausführungen werden geladen …
azworkspace-runs-empty = Noch keine Ausführungen
azworkspace-runs-log-empty = Keine Ausgabe
azworkspace-runs-failed = Ausführungen nicht lesbar: { $why }
azworkspace-runs-stop-failed = Ausführung nicht gestoppt: { $why }

## CI-Jobs (ws_ci.rs)

azworkspace-ci-open-repository-button = Repository öffnen
azworkspace-ci-open-file-button = Datei öffnen
azworkspace-ci-again-button = Neu laden
azworkspace-ci-close-button = Schließen
azworkspace-ci-back-button = Alle Workflows
azworkspace-ci-last-heading = Zuletzt geöffnet
azworkspace-ci-list-not-kept = Die Liste der zuletzt geöffneten Dateien wurde nicht gespeichert: { $why }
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
azworkspace-ci-start-by-hand-label = Manueller Start
azworkspace-ci-start-called-label = Anderer Workflow
azworkspace-ci-checking-label = Jobs werden geprüft …
azworkspace-ci-check-failed = Die Jobs konnten nicht geprüft werden: { $why }
azworkspace-ci-run-button = Ausführen
azworkspace-ci-install-button = azci installieren
azworkspace-ci-starting-label = Wird gestartet …
azworkspace-ci-no-repository-label = Kein Repository für diese Datei
azworkspace-ci-not-started = Nicht gestartet: { $why }
# $jobs: the names of the jobs that this one waits for
azworkspace-ci-after-label = Nach { $jobs }
# Where a job runs. $why: one of the azworkspace-ci-why texts
azworkspace-ci-here-label = Läuft hier
# $steps: the names of the steps that publish something
azworkspace-ci-part-label = Läuft hier, ausgelassen: { $steps }
azworkspace-ci-own-machine-label = Auf eigenem Rechner: { $why }
azworkspace-ci-nowhere-label = Kann nicht laufen: { $why }
azworkspace-ci-left-condition-label = Ausgelassen: Bedingung nicht erfüllt
azworkspace-ci-left-needs-label = Ausgelassen: braucht { $job }
azworkspace-ci-no-engine-label = Nicht auf diesem Rechner
azworkspace-ci-not-known-label = Nicht bekannt: { $why }
# $count: how many jobs, steps or files there are beside the ones in the list
azworkspace-ci-more-label = { $count } weitere
azworkspace-ci-system-unknown = ein System, das erst bei der Ausführung feststeht
azworkspace-ci-why-needs = braucht { $name }
azworkspace-ci-why-no-tool = kein Werkzeug für { $name }
azworkspace-ci-why-made-up = ein Programm steht erst bei der Ausführung fest
azworkspace-ci-why-line-break = { $name } bekommt ein mehrzeiliges Argument
azworkspace-ci-why-container = braucht einen Container
azworkspace-ci-why-services = braucht Service-Container
azworkspace-ci-why-not-read = { $name } wurde nicht gelesen
azworkspace-ci-why-packages = braucht die Pakete { $names }
azworkspace-ci-why-secret = braucht das Geheimnis { $name }
azworkspace-ci-why-context = braucht { $name } von GitHub
azworkspace-ci-why-network = { $name } braucht das Netzwerk
azworkspace-ci-why-closed = { $name } greift auf { $hosts } zu
azworkspace-ci-why-artifact = braucht das Artefakt { $name }
azworkspace-ci-why-output = braucht { $name } aus einem anderen Job

# "Advanced" of a domain: Cloudflare token and DNS records
azworkspace-zone-open = Erweitert
azworkspace-zone-close = Erweitert schließen
azworkspace-zone-token = Cloudflare-Token
azworkspace-zone-token-placeholder = Token einfügen
azworkspace-zone-token-info = Erstellen Sie das Token bei Cloudflare mit { $read } und { $edit } für diese Domain. Es liegt im Schlüsselbund dieses Computers.
azworkspace-zone-token-empty = Fügen Sie zuerst ein Token ein.
azworkspace-zone-check = Token prüfen
azworkspace-zone-need-check = Prüfen Sie zuerst das Token.
azworkspace-zone-save = Speichern
azworkspace-zone-saved = Gespeichert
azworkspace-zone-replace = Ersetzen
azworkspace-zone-remove = Entfernen
azworkspace-zone-tokens-page = Tokens bei Cloudflare
azworkspace-zone-token-removed = Das Token ist von diesem Computer entfernt.
azworkspace-zone-keychain = Der Schlüsselbund dieses Computers hat nicht funktioniert: { $why }
azworkspace-zone-keychain-denied = Die Frage des Schlüsselbunds wurde geschlossen oder abgelehnt.
azworkspace-zone-keychain-missing = Dieser Computer hat keinen Schlüsselbund, den AzWorkspace benutzen kann.
azworkspace-zone-keychain-not-asked = Der Schlüsselbund muss Sie erst fragen. Versuchen Sie es noch einmal.
azworkspace-ask-zone-token-title = Cloudflare-Token entfernen?
azworkspace-ask-zone-token = Es wird von diesem Computer entfernt. Bei Cloudflare bleibt es gültig, bis Sie es dort löschen.
azworkspace-zone-row-token = Token
azworkspace-zone-row-zone = Domain
azworkspace-zone-row-read = DNS-Einträge lesen
azworkspace-zone-row-change = DNS-Einträge ändern
azworkspace-zone-valid = Gültig
azworkspace-zone-valid-until = Gültig bis { $date }
azworkspace-zone-token-unknown = Cloudflare kennt dieses Token nicht.
azworkspace-zone-token-disabled = Bei Cloudflare deaktiviert
azworkspace-zone-token-expired = Abgelaufen
azworkspace-zone-token-inactive = Bei Cloudflare nicht aktiv
azworkspace-zone-found = { $zone } gefunden
azworkspace-zone-found-waits = { $zone } gefunden, noch nicht aktiv. Nameserver, die beim Registrar einzutragen sind: { $servers }
azworkspace-zone-not-listed = { $domain } nicht gefunden. Es fehlt die Berechtigung { $right }, oder die Domain ist in einem anderen Konto.
azworkspace-zone-yes = Ja
azworkspace-zone-missing = Nein. Es fehlt die Berechtigung { $right }
azworkspace-zone-not-known = Erst nach der ersten Änderung bekannt
azworkspace-zone-more-domains = Dieses Token kann mehr als nötig. Weitere Domains, die es öffnet: { $count }
azworkspace-zone-more-rights = Dieses Token kann mehr als nötig. Weitere Berechtigungen: { $rights }
azworkspace-zone-more-both = Dieses Token kann mehr als nötig. Weitere Domains, die es öffnet: { $count }. Weitere Berechtigungen: { $rights }
azworkspace-zone-records = DNS-Einträge
azworkspace-zone-none = Noch keine DNS-Einträge
azworkspace-zone-look = Aktualisieren
azworkspace-zone-search = Suchen
azworkspace-zone-search-placeholder = Name oder Wert
azworkspace-zone-no-match = Kein DNS-Eintrag gefunden
azworkspace-zone-more-rows = { $shown } von { $count } DNS-Einträgen. Die anderen finden Sie über die Suche.
azworkspace-zone-proxied = Cloudflare-Proxy an
azworkspace-zone-managed = Von Cloudflare verwaltet
azworkspace-zone-may-not = Das Token darf keine DNS-Einträge ändern.
azworkspace-zone-add = DNS-Eintrag hinzufügen
azworkspace-zone-add-anyway = Trotzdem hinzufügen
azworkspace-zone-save-anyway = Trotzdem speichern
azworkspace-zone-edit = Bearbeiten
azworkspace-zone-delete = Löschen
azworkspace-zone-title-add = DNS-Eintrag hinzufügen
azworkspace-zone-title-edit = DNS-Eintrag bearbeiten
azworkspace-zone-title-delete = DNS-Eintrag löschen
azworkspace-zone-name = Name
azworkspace-zone-name-ph = wp oder @ für die Domain selbst
azworkspace-zone-value-address = Adresse
azworkspace-zone-value-a-ph = 203.0.113.10
azworkspace-zone-value-aaaa-ph = 2001:db8::10
azworkspace-zone-value-target = Zeigt auf
azworkspace-zone-value-cname-ph = www.example.org
azworkspace-zone-value-text = Text
azworkspace-zone-value-txt-ph = v=spf1 -all
azworkspace-zone-value-mail = Mailserver
azworkspace-zone-value-mx-ph = mail.example.org
azworkspace-zone-priority = Priorität
azworkspace-zone-priority-ph = 10
azworkspace-zone-servers = Eigene Server
azworkspace-zone-now = Jetzt: { $record }
azworkspace-zone-no-undo = Das kann nicht rückgängig gemacht werden.
azworkspace-zone-beside = Dieser Name hat schon einen DNS-Eintrag: { $records }. Mit beiden erreichen Besucher mal die eine, mal die andere Adresse.
azworkspace-zone-beside-left = Nichts wurde geändert. Dieser Name hat schon einen DNS-Eintrag: { $records }
azworkspace-zone-blocked = Nicht möglich zusammen mit: { $records }. Ein Name mit einem CNAME-Eintrag kann keinen A-, AAAA- oder weiteren CNAME-Eintrag haben.
azworkspace-zone-did-add = DNS-Eintrag hinzugefügt: { $record }
azworkspace-zone-did-there = Diesen DNS-Eintrag gab es schon: { $record }
azworkspace-zone-did-change = DNS-Eintrag geändert: { $record }
azworkspace-zone-did-same = Es ist nichts anders als im jetzigen DNS-Eintrag.
azworkspace-zone-did-delete = DNS-Eintrag gelöscht: { $record }
azworkspace-zone-gone = Diesen DNS-Eintrag gibt es nicht mehr. Es wurde nichts geändert.
azworkspace-zone-elsewhere = Jemand hat diesen DNS-Eintrag inzwischen bei Cloudflare geändert: { $record }. Hier wurde nichts geändert.
azworkspace-zone-of-cloudflare = Cloudflare verwaltet diesen DNS-Eintrag. Es wurde nichts geändert.
azworkspace-zone-unsure = Keine eindeutige Antwort von Cloudflare. Sehen Sie in der Liste nach, ob dieser DNS-Eintrag da ist: { $record }
azworkspace-zone-unsure-change = Keine eindeutige Antwort von Cloudflare. Sehen Sie in der Liste nach, ob die Änderung da ist.
azworkspace-zone-unsure-delete = Keine eindeutige Antwort von Cloudflare. Sehen Sie in der Liste nach, ob dieser DNS-Eintrag noch da ist: { $record }
azworkspace-zone-fault-name-empty = Der Name fehlt. @ steht für die Domain selbst.
azworkspace-zone-fault-name = Das ist kein Name für DNS. Erlaubt sind Buchstaben, Ziffern, Bindestriche, Unterstriche und Punkte und * am Anfang.
azworkspace-zone-fault-outside = Dieser Name gehört nicht zu dieser Domain.
azworkspace-zone-fault-value-empty = Geben Sie einen Wert für diesen Eintrag ein.
azworkspace-zone-fault-ipv4 = Das ist keine IPv4-Adresse. Sie sieht so aus: 203.0.113.10.
azworkspace-zone-fault-ipv6 = Das ist keine IPv6-Adresse. Sie sieht so aus: 2001:db8::10.
azworkspace-zone-fault-host = Das ist kein Hostname. Er sieht so aus: www.example.org.
azworkspace-zone-fault-itself = Ein CNAME-Eintrag kann nicht auf sich selbst zeigen.
azworkspace-zone-fault-long = Dieser Text ist zu lang. Erlaubt sind höchstens 2048 Bytes.
azworkspace-zone-fault-text = Dieser Text enthält einen Zeilenumbruch oder ein Zeichen, das hier nicht geht.
azworkspace-zone-fault-priority = Die Priorität ist eine Zahl von 0 bis 65535.
azworkspace-busy-zone-key = Der Schlüsselbund wird geöffnet…
azworkspace-busy-zone-check = Token wird geprüft…
azworkspace-busy-zone-list = DNS-Einträge werden gelesen…
azworkspace-busy-zone-write = DNS-Eintrag wird an Cloudflare gesendet…
azworkspace-busy-zone-delete = DNS-Eintrag wird bei Cloudflare gelöscht…
azworkspace-cf-key-placeholder-saved = Token einfügen oder leer lassen für das gespeicherte
azworkspace-cf-no-token = Für diese Domain ist kein Token gespeichert. Fügen Sie eines ein.

# ---- a new site (23 December) ----

azworkspace-newsite-new = Neue WordPress-Website
azworkspace-newsite-title = Neue WordPress-Website
azworkspace-newsite-site-title = Titel
azworkspace-newsite-site-title-ph = Mein Laden
azworkspace-newsite-admin = Admin
azworkspace-newsite-admin-ph = ada
azworkspace-newsite-email = E-Mail des Admins
azworkspace-newsite-email-ph = ada@example.org
azworkspace-newsite-language = Sprache
azworkspace-newsite-data = Datenbank
azworkspace-newsite-data-new = Andere MySQL-Datenbank
azworkspace-newsite-data-address-ph = mysql://benutzer@db.example.org:3306/laden
azworkspace-newsite-data-password = Passwort der Datenbank
azworkspace-newsite-data-password-ph = Passwort des Datenbankbenutzers
azworkspace-newsite-make = Website erstellen
azworkspace-newsite-step-files = WordPress holen
azworkspace-newsite-step-folder = WordPress verpacken
azworkspace-newsite-step-servers = Auf Server kopieren
azworkspace-newsite-step-database = Datenbank verbinden
azworkspace-newsite-step-setup = Website einrichten
azworkspace-newsite-made-title = Neue Website
azworkspace-newsite-done = { $host } ist eingerichtet.
azworkspace-newsite-later = { $host } wird noch eingerichtet und bleibt bis dahin geschlossen.
azworkspace-newsite-was-there = In dieser Datenbank liegt schon eine Website. Daran wurde nichts geändert.
azworkspace-newsite-password = Passwort
azworkspace-newsite-password-once = Wird nur einmal gezeigt. Speichern Sie es jetzt in Ihrem Passwortmanager.
azworkspace-newsite-open-admin = Adminbereich öffnen
azworkspace-newsite-password-new = Neues Admin-Passwort …
azworkspace-newsite-password-title = Neues Admin-Passwort
azworkspace-newsite-password-ask = { $admin } bekommt ein neues Passwort und wird überall abgemeldet.
azworkspace-newsite-password-go = Passwort erstellen
azworkspace-newsite-password-done = Der Admin von { $host } hat ein neues Passwort.
azworkspace-newsite-log-done = { $host } wurde erstellt
azworkspace-newsite-log-was-there = { $host } wurde mit der Website aus der Datenbank erstellt
azworkspace-newsite-log-open = { $host } wurde erstellt, die Einrichtung ist nicht bestätigt
azworkspace-newsite-log-password-done = Neues Admin-Passwort für { $host }
azworkspace-newsite-log-password-unchanged = Das Admin-Passwort von { $host } wurde nicht geändert
azworkspace-newsite-log-password-open = Neues Admin-Passwort für { $host }, nicht bestätigt
azworkspace-newsite-admin-invalid = Der Name des Admins kann Buchstaben, Ziffern und . _ - @ haben, höchstens { $max } Zeichen.
azworkspace-newsite-email-invalid = Geben Sie die E-Mail-Adresse des Admins ein.
azworkspace-newsite-database-used = { $name } ist die Datenbank von { $host }. Wählen Sie eine andere.
azworkspace-newsite-database-mysql = WordPress braucht eine MySQL- oder MariaDB-Datenbank.
azworkspace-newsite-database-silent = Die Server können die Datenbank nicht nutzen: { $why }
azworkspace-newsite-setup-failed = Die Einrichtung ist fehlgeschlagen: { $why }
azworkspace-newsite-taken = Unter { $host } gibt es schon eine Website.
azworkspace-newsite-folder-other = Dieser Ordner gehört zu { $host }. Nehmen Sie für eine andere Adresse eine Kopie.
azworkspace-newsite-setup-broken = Die Datei setup.json des Ordners ist nicht lesbar. Berichtigen oder löschen Sie sie.
azworkspace-newsite-setup-password = Die Datei setup.json des Ordners enthält ein Passwort. Löschen Sie es: AzWorkspace vergibt ein neues.
azworkspace-newsite-setup-value = In der Datei setup.json des Ordners ist „{ $name }“ nicht zulässig. Berichtigen oder löschen Sie den Eintrag.
azworkspace-busy-newsite = Website wird erstellt
azworkspace-busy-newpassword = Passwort wird gesetzt
azworkspace-newsite-waits-database = { $host } wartet auf die Datenbank und bleibt geschlossen, bis die Website eingerichtet ist.
azworkspace-newsite-waits-server = { $host } wartet auf einen Server und bleibt geschlossen, bis die Website eingerichtet ist.
azworkspace-newsite-no-answer = Die Server haben nicht geantwortet. { $host } bleibt geschlossen, bis die Website eingerichtet ist.
azworkspace-newsite-not-known = Ein Server hat eine Antwort gegeben, die diese Version von AzWorkspace nicht kennt. Aktualisieren Sie AzWorkspace.
azworkspace-newsite-waits-domain = { $host } hat noch keinen DNS-Eintrag. Die Website öffnet, sobald er auf Ihre Server zeigt.
azworkspace-newsite-waits-answer = Die Datenbank von { $host } antwortet nicht. Die Website bleibt geschlossen, bis sie antwortet.
azworkspace-newsite-wait = An einer Website wird noch gearbeitet. Wechseln Sie das Konto, wenn sie fertig ist.
azworkspace-newsite-no-certificate = { $host } hat noch kein HTTPS-Zertifikat. Wählen Sie „Verbinden“.
azworkspace-newsite-domain-elsewhere = { $host } zeigt auf { $found }. Das ist keiner Ihrer Server.
azworkspace-newsite-password-later = Der Admin von { $host } bekommt dieses Passwort innerhalb eines Tages.
azworkspace-newsite-password-no-answer = Die Server haben nicht geantwortet. Versuchen Sie dieses Passwort, danach das alte.
azworkspace-newsite-password-unchanged = Das Passwort des Admins von { $host } wurde nicht geändert.
azworkspace-newsite-setup-foreign = In der Datenbank liegt etwas, das keine fertige Website ist. Es wurde nichts geändert.
azworkspace-newsite-setup-too-old = Kein Server hat den Auftrag innerhalb eines Tages ausgeführt. Versuchen Sie es noch einmal.
azworkspace-newsite-setup-no-step = Diese Website nimmt keine Einrichtung und kein neues Passwort an.

azworkspace-connect-token-unknown = Cloudflare kennt dieses Token nicht.
azworkspace-connect-token-disabled = Dieses Token ist bei Cloudflare deaktiviert.
azworkspace-connect-token-expired = Dieses Token ist abgelaufen.
azworkspace-connect-token-inactive = Dieses Token ist bei Cloudflare nicht aktiv.
azworkspace-connect-token-lacks = Diesem Token fehlt die Berechtigung { $right }.
azworkspace-connect-not-listed = Dieses Token gilt nicht für die Domain von { $host }. Ihm fehlt die Berechtigung { $right }, oder die Domain ist in einem anderen Konto.
azworkspace-connect-site-not-there = { $host } ist noch nicht auf { $servers }.
azworkspace-connect-fix-name-source = Geben Sie Ordner, Datei oder Link der Website an.
azworkspace-pageconnect-title = Verbinden
azworkspace-pageconnect-change = Ändern
azworkspace-pageconnect-token-saved = Cloudflare-Token gespeichert
azworkspace-pageconnect-token-needs = Berechtigungen: { $read } und { $edit }
azworkspace-pageconnect-key-saved = Schlüssel von { $provider } gespeichert
azworkspace-pageconnect-new-key = Neuer Schlüssel
azworkspace-pageconnect-name-source = Quelle angeben
azworkspace-pageconnect-replace-certificate = Zertifikat ersetzen
azworkspace-pageconnect-server-old = { $server }: azproxy { $version } ist zu alt
azworkspace-pageconnect-update-servers = Server aktualisieren
azworkspace-pageconnect-updating = Server werden aktualisiert
azworkspace-pageconnect-need-host = Geben Sie einen Hostnamen ein und drücken Sie auf Weiter.
azworkspace-pageconnect-need-token = Fügen Sie zuerst ein Token ein.
azworkspace-pageconnect-need-servers = Die Server sind noch nicht bereit.
azworkspace-busy-pageconnect-servers = Server werden geprüft
azworkspace-pageconnect-run-token = Berechtigungen des Tokens werden bei Cloudflare geprüft
azworkspace-pageconnect-run-key = Schlüssel von { $provider } wird geprüft
azworkspace-pageconnect-run-records = DNS-Einträge werden geschrieben
azworkspace-pageconnect-run-resolves = DNS wird für { $host } geprüft
azworkspace-pageconnect-run-resolves-again = Noch nicht im DNS: { $missing }. Wird alle paar Sekunden erneut geprüft.
azworkspace-pageconnect-run-send = Website wird an die Server gesendet
azworkspace-pageconnect-run-site = Website wird auf den Servern geprüft
azworkspace-pageconnect-run-certificate = Zertifikat von Let's Encrypt wird geholt
azworkspace-pageconnect-did-token = Gilt für { $zone }
azworkspace-pageconnect-did-token-saved = Gilt für { $zone }. Auf diesem Computer gespeichert.
azworkspace-pageconnect-did-token-unsaved = Gilt für { $zone }. Nicht gespeichert: { $why }
azworkspace-pageconnect-did-key = Der Schlüssel von { $provider } funktioniert
azworkspace-pageconnect-did-added = Hinzugefügt: { $records }.
azworkspace-pageconnect-did-removed = Entfernt: { $records }.
azworkspace-pageconnect-did-kept = Bereits da: { $records }.
azworkspace-pageconnect-did-resolves = { $host } zeigt auf { $addresses }
azworkspace-pageconnect-did-sent = Die Server haben die Website jetzt
azworkspace-pageconnect-did-replace = { $now }. Ersetzt: { $before }
azworkspace-sitecert-not-seen = Hat ein Zertifikat, keine Antwort über HTTPS
azworkspace-connect-cert-not-seen = { $server } hat ein Zertifikat, das dieser Computer nicht sehen kann: keine Antwort über HTTPS.
azworkspace-connect-serves-unknown = { $servers } hat nicht gesagt, ob { $host } dort ist: { $why }
azworkspace-pageconnect-updated-too = Werden auch aktualisiert: { $servers }
azworkspace-pageconnect-replace-deletes = „Ersetzen“ löscht diese Einträge.
