# Die Wörter von AzWorkspace auf Deutsch (src/l10n.rs). Jeder Schlüssel des Quelltexts steht hier und in en.ftl.

## Das Fenster
azworkspace-title = Azlin Workspace
azworkspace-about-title = Über Azlin Workspace
azworkspace-about-summary = Installiert die Azlin-Apps und hält sie aktuell.
azworkspace-version = Version
azworkspace-yes = Ja
azworkspace-no = Nein
azworkspace-shortcuts = Azlin Workspace
azworkspace-shortcut-about = Über Azlin Workspace
azworkspace-shortcut-check = Nach Updates suchen
azworkspace-shortcut-escape = Dialog schließen

## The frame of the flows
azworkspace-flow-step = Schritt { $step } von { $steps }
azworkspace-flow-place = { $step }: { $name }
azworkspace-flow-back = Zurück
azworkspace-flow-continue = Fortsetzen
azworkspace-ask-flow-title = Eingaben verwerfen?
azworkspace-ask-flow = Was Sie hier eingegeben haben, wird gelöscht.
azworkspace-ask-flow-go = Verwerfen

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
azworkspace-welcome-text = Installiert die gewählten Apps in einen eigenen Ordner.
azworkspace-welcome-signed = Jede App wird anhand ihrer Signatur geprüft.
azworkspace-welcome-unsigned = Testbuild: Apps werden nur anhand ihrer Prüfsumme geprüft.
azworkspace-welcome-unavailable = Dieser Build kann keine Apps installieren: Ihm fehlt der Signaturschlüssel für Updates.
azworkspace-pm-found = { $manager } kann die Azlin-Apps installieren und aktuell halten.
azworkspace-pm-root = { $manager } erfordert Administratorrechte. Das Setup installiert stattdessen in den Benutzerordner. Für { $manager } den Befehl unten ausführen.
azworkspace-pm-how = Für die Installation mit { $manager } diesen Befehl im Terminal ausführen:
azworkspace-copy = Kopieren
azworkspace-copied = Befehl kopiert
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

## Die Apps
azworkspace-app-runtime = Die Bibliothek, auf der jede Azlin-App läuft.
azworkspace-app-azwriter = Dokumente auf A4-Seiten, als Markdown-Dateien gespeichert
azworkspace-app-azsheets = Tabellen mit Formeln und Diagrammen
azworkspace-app-azshow = Präsentationen und die Referentenansicht
azworkspace-app-aznotes = Notizen in Notizbüchern, mit Schlagwörtern
azworkspace-app-azpdf = PDF-Dateien lesen und durchsuchen
azworkspace-app-azreader = E-Books lesen
azworkspace-app-azreview = Code-Reviews mit dem Stift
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
azworkspace-update-all = { $count ->
    [0] Alle aktualisieren
   *[other] Alle aktualisieren ({ $count })
}
azworkspace-busy = Eine andere Aufgabe läuft noch. Warten, bis sie fertig ist.
azworkspace-nothing-to-update = Alle installierten Apps sind auf dem neuesten Stand.
azworkspace-no-apps = Keine Apps installiert
azworkspace-update = Aktualisieren
azworkspace-revert-to = Zurück zu { $version }
azworkspace-closes-hole = { $version } schließt eine Sicherheitslücke
azworkspace-autoupdate-off = Automatische Updates sind ausgeschaltet
azworkspace-did-not-open = { $version } hat sich nicht geöffnet
azworkspace-back-has-hole = { $version } hat eine bekannte Sicherheitslücke
azworkspace-back-hole-not-known = Nicht bekannt, ob { $version } eine Sicherheitslücke hat
azworkspace-go-back-to = Zurück zu { $version }
azworkspace-went-back = { $app } ist zurück auf { $version }.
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
azworkspace-reverted-has-hole = { $app } ist zurück auf { $version }. Diese Version hat eine bekannte Sicherheitslücke.
azworkspace-uninstalled = { $app } wurde deinstalliert
azworkspace-all-up-to-date = Alle Apps sind aktuell.
azworkspace-updates-found = { $count ->
    [one] Ein Update ist verfügbar.
   *[other] { $count } Updates sind verfügbar.
}
azworkspace-check-failed = Eine Prüfung ist fehlgeschlagen: { $reason }

## Die Update-Einstellungen
azworkspace-settings-every-app = Alle Apps
azworkspace-settings-each-app = Einzelne Apps
azworkspace-settings-channel = Kanal
azworkspace-settings-this-computer = Dieser Computer
azworkspace-settings-folder = Installationsordner
azworkspace-settings-source = Update-Quelle
azworkspace-source-placeholder = https://.../{"{app}"}/{"{channel}"}.json
azworkspace-source-none = Noch keine Update-Quelle. Die Webadresse eintragen, von der die Apps geladen werden.
azworkspace-source-info = Die Apps und ihre Updates kommen von dieser Adresse. {"{app}"} steht für die App (azwriter), {"{channel}"} für ihren Kanal (stable oder beta). Apps aus einem Paketmanager aktualisiert dieser.
azworkspace-source-not-web = Eine Update-Quelle ist eine Webadresse, die mit https:// (oder http://) beginnt.
azworkspace-source-unset = keine
azworkspace-ready-no-source = Zuerst auf der Seite „Updates“ eine Update-Quelle einrichten: Die Apps werden von dort geladen.
azworkspace-ready-no-key = Dieser Build kann keine Apps installieren: Ihm fehlt der Signaturschlüssel für Updates.
azworkspace-settings-signatures = Signaturprüfung
azworkspace-settings-signed = Jede Version muss mit dem Update-Schlüssel von Azlin signiert sein.
azworkspace-settings-digest-only = Testbuild: Versionen sind nicht signiert, nur die Prüfsumme eines Downloads wird geprüft.
azworkspace-settings-unavailable = Dieser Build kann keine Apps installieren oder aktualisieren: Ihm fehlt der Signaturschlüssel für Updates.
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
azworkspace-storage-drive-invalid = Eine Team-Laufwerk-ID hat höchstens 64 Zeichen: Buchstaben, Ziffern, Bindestriche und Unterstriche.

## Probleme des Verwaltungskerns (libs/workspace-core): Namen nachschlagen
azworkspace-dns-name-invalid = „{ $name }“ ist kein gültiger Name. Erlaubt sind Buchstaben, Ziffern, Bindestriche und Punkte.
azworkspace-dns-asked = Geprüft über öffentliche DNS-Server: { $servers }
azworkspace-dns-unreachable = Keine Antwort vom Nameserver { $server }.
azworkspace-dns-server-error = Der Nameserver meldet den Fehlercode { $code }.
azworkspace-dns-truncated = Die DNS-Antwort für { $name } war zu groß.
azworkspace-dns-answer-malformed = Die Antwort des Nameservers ließ sich nicht lesen.

## Probleme des Verwaltungskerns: die Verbindung zu Ihrem Namensanbieter
azworkspace-dc-no-zone = { $name } ist nur eine Domain-Endung. Die vollständige Domain angeben, zum Beispiel example.org.
azworkspace-dc-no-servers = Für { $name } wurden keine Nameserver gefunden. Prüfen Sie die Schreibweise, oder kaufen Sie die Domain zuerst.
azworkspace-dc-endpoint-invalid = Der DNS-Anbieter hat eine ungültige Adresse geschickt.
azworkspace-dc-url-not-https = Die Seite des Anbieters wurde nicht geöffnet: Die Adresse beginnt nicht mit https.
azworkspace-dc-settings-unreadable = Die Antwort des Anbieters ließ sich nicht lesen.
azworkspace-dc-settings-status = Der Anbieter hat mit dem Status { $status } geantwortet.
azworkspace-dc-settings-unreachable = { $host } hat nicht geantwortet.
azworkspace-dc-probe-status = Der Anbieter konnte nicht sagen, ob er unsere DNS-Einträge kennt (Status { $status }).
azworkspace-dc-no-sync = Dieser Anbieter kann die DNS-Einträge nicht automatisch hinzufügen.
azworkspace-dc-no-signer = Der Link zum Anbieter ließ sich nicht signieren. Fügen Sie die DNS-Einträge von Hand hinzu.
azworkspace-dc-signature-algorithm = Der Link ist mit einem Verfahren signiert, das kein Anbieter annimmt ({ $algorithm }). Fügen Sie die DNS-Einträge von Hand hinzu.
azworkspace-conflict-dmarc = { $name } hat schon einen DMARC-Eintrag: { $found }. Entfernen Sie ihn zuerst: Bei zwei Einträgen ignorieren Empfänger beide.
azworkspace-conflict-tls-report = { $name } hat schon einen DNS-Eintrag für TLS-Berichte: { $found }. Entfernen Sie ihn, bevor Sie unseren hinzufügen.
azworkspace-conflict-mail-exchanger = E-Mails an { $name } gehen schon an { $found }. Unser Eintrag käme dazu.
azworkspace-conflict-address = { $name } zeigt schon auf { $found }. Unser Eintrag käme dazu.
azworkspace-conflict-dkim = { $name } hat schon einen anderen DKIM-Schlüssel: { $found }. Unserer ist { $wanted }.
azworkspace-conflict-spf = { $name } hat schon einen SPF-Eintrag: { $found }. Der Anbieter fügt unseren dort ein.
azworkspace-conflict-alias = { $name } zeigt schon auf { $found }, dort holen Mailprogramme ihre Einstellungen. Unser Eintrag würde das ersetzen.
azworkspace-conflict-service = { $name } hat schon einen SRV-Eintrag: { $found }. Unserer ist { $wanted }.
azworkspace-dc-variables-missing = Für die DNS-Einträge fehlt noch: { $what }.
azworkspace-dc-why-no-provider = Der DNS-Anbieter dieser Domain wurde nicht gefunden.
azworkspace-dc-why-unreadable = Der Anbieter hat nicht mitgeteilt, wie er DNS-Einträge annimmt.
azworkspace-dc-why-no-sync = Dieser Anbieter kann DNS-Einträge nicht automatisch hinzufügen.
azworkspace-dc-why-no-template = Dieser Anbieter kennt unsere DNS-Einträge noch nicht.
azworkspace-dc-why-unchecked = Es ließ sich nicht prüfen, ob dieser Anbieter unsere DNS-Einträge kennt.
azworkspace-dc-why-no-signer = Der Link zum Anbieter lässt sich noch nicht signieren.

## Probleme des Verwaltungskerns: Schlüssel und die Verbindung zu einem Server
azworkspace-ssh-key-invalid = Kein gültiger privater Schlüssel.
azworkspace-ssh-key-is-public = Das ist ein öffentlicher Schlüssel. Wählen Sie den privaten.
azworkspace-ssh-key-passphrase = Dieser Schlüssel hat eine Passphrase. Einen Schlüssel ohne Passphrase verwenden oder einen von der App erstellen lassen.
azworkspace-ssh-key-putty = Das ist ein PuTTY-Schlüssel. Erst als OpenSSH-Schlüssel speichern.
azworkspace-ssh-key-too-big = Das ist kein Schlüssel: Er ist länger als { $max } Bytes.
azworkspace-ssh-key-unreadable = Die Schlüsseldatei { $path } ließ sich nicht lesen.
azworkspace-ssh-key-write-failed = Der Schlüssel ließ sich nicht in { $folder } speichern.
azworkspace-ssh-known-hosts-unread = Die bekannten Server ließen sich nicht lesen: { $file } ({ $why }). Es wurde nichts geändert.
azworkspace-ssh-random-failed = Dieses System konnte keine Zufallszahlen für einen Schlüssel erzeugen.
azworkspace-ssh-host-invalid = Das ist keine gültige Serveradresse.
azworkspace-ssh-user-invalid = Das ist kein gültiger Benutzername.
azworkspace-ssh-port-invalid = Der Port muss eine Zahl von 1 bis 65535 sein.
azworkspace-ssh-no-client = Auf diesem Computer ist kein ssh-Programm installiert. Den OpenSSH-Client installieren.
azworkspace-ssh-auth-failed = { $host } hat den Schlüssel für { $user } nicht angenommen. Liegt der öffentliche Schlüssel auf dem Server?
azworkspace-ssh-only-orders = { $host } führt keine Skripte dieses Computers aus.
azworkspace-ssh-password-refused = { $host } hat das Passwort für { $user } nicht angenommen.
azworkspace-ssh-password-expired = { $host } verlangt zuerst ein neues Passwort für { $user }. Ändern Sie es in der Konsole auf der Seite des Anbieters.
azworkspace-ssh-host-key-changed = Der Host-Schlüssel von { $host } hat sich geändert. Erst fortfahren, wenn der Grund bekannt ist.
azworkspace-ssh-refused = { $host } hat die Verbindung abgelehnt. Läuft der ssh-Dienst?
azworkspace-ssh-unreachable = { $host } hat nicht geantwortet.
azworkspace-ssh-no-such-host = { $host } gibt es nicht. Die Adresse prüfen.
azworkspace-ssh-key-unusable = Die Schlüsseldatei lässt sich mit ssh nicht verwenden.
azworkspace-ssh-timeout = { $host } hat zu lange nicht geantwortet. Der Befehl wurde abgebrochen.
azworkspace-ssh-failed = Die Verbindung zu { $host } ist fehlgeschlagen.

## Prüfungen und Schritte des Verwaltungskerns: einen Server ansehen
azworkspace-check-system = { $os }, Prozessor { $cpu }
azworkspace-check-not-linux = Auf diesem Server läuft { $system }. Der Mailserver braucht Linux.
azworkspace-check-no-privilege = Dieser Benutzer hat keine Administratorrechte. root verwenden oder einen Benutzer, der sudo ohne Passwort ausführen darf.
azworkspace-check-no-systemd = Dieser Server nutzt kein systemd. Der Mailserver braucht es, um von selbst zu starten.
azworkspace-check-disk-small = Nur { $free } MB Platz sind frei. Der Mailserver braucht mindestens 2 GB.
azworkspace-check-disk = { $free } GB Platz sind frei.
azworkspace-check-memory-small = Dieser Server hat { $ram } MB Arbeitsspeicher. Mail läuft, aber 1 GB oder mehr ist besser.
azworkspace-check-port-taken = Port { $port } wird von { $program } benutzt. Der Mailserver braucht ihn.
azworkspace-check-installed = Der Mailserver ist installiert: { $version }.
azworkspace-install-cpu = Dieser Server hat einen { $cpu }-Prozessor. Der Mailserver läuft auf x86_64 und aarch64.
azworkspace-install-script-unsafe = Ein Name oder eine Adresse enthält Zeichen, die sich nicht an den Server senden lassen.
azworkspace-install-version = { $version } ist keine Versionsnummer wie v1.3.2.

## Prüfungen des Verwaltungskerns: ein Server, der läuft
azworkspace-check-service-running = Der Mailserver läuft ({ $version }).
azworkspace-check-service-stopped = { $state ->
    [failed] Der Mailserver ist mit einem Fehler ausgefallen.
    [activating] Der Mailserver startet gerade.
   *[other] Der Mailserver läuft nicht.
 }
azworkspace-check-ready = Der Mailserver antwortet.
azworkspace-check-service-unknown = Es ist nicht bekannt, ob der Mailserver läuft.
azworkspace-check-not-ready = Der Mailserver läuft, antwortet aber noch nicht.
azworkspace-check-port-open = Port { $port } ({ $name }) ist offen.
azworkspace-check-port-closed = Port { $port } ({ $name }) ist geschlossen.
azworkspace-check-ports-unknown = Es ist nicht bekannt, auf welchen Ports der Mailserver Verbindungen annimmt.
azworkspace-check-certificate-ok = Das Zertifikat ist gültig.
azworkspace-check-certificate-temporary = Es wird noch ein selbstsigniertes Zertifikat verwendet. Mailprogramme warnen, bis ein echtes Zertifikat ausgestellt ist.
azworkspace-check-certificate-expiring = Das Zertifikat läuft in weniger als zwei Wochen ab.
azworkspace-check-certificate-none = Der Server hat noch kein Zertifikat.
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
azworkspace-limit-servers = Ein Arbeitsbereich kann höchstens { $max } Server haben.
azworkspace-limit-domains = Ein Arbeitsbereich kann höchstens { $max } Domains haben.
azworkspace-limit-people = Ein Arbeitsbereich kann höchstens { $max } Personen haben.
azworkspace-model-server-exists = { $host } steht schon in der Liste.
azworkspace-model-domain-exists = { $name } steht schon in der Liste.
azworkspace-model-person-exists = { $address } gibt es schon.
azworkspace-model-last-owner = Ein Arbeitsbereich braucht mindestens eine Inhaberin oder einen Inhaber.
azworkspace-model-last-owner-account = Sonst hat noch kein Inhaber ein Konto. Niemand könnte diesen Arbeitsbereich mehr öffnen.
azworkspace-model-local-part = Vor dem @ sind nur Buchstaben, Ziffern und . _ - + erlaubt, höchstens { $max } Zeichen.
azworkspace-model-unknown = { $what } gibt es in diesem Arbeitsbereich nicht.
azworkspace-model-newer = { $path } wurde mit einer neueren Version dieser App gespeichert. Zum Öffnen die App aktualisieren.
azworkspace-model-not-read = { $path } ließ sich nicht lesen. Gespeichert wird erst wieder, wenn das behoben und AzWorkspace neu gestartet ist.
azworkspace-model-unreadable = Der Arbeitsbereich in { $path } ließ sich nicht lesen. Die Datei bleibt unverändert.
azworkspace-model-too-big = Der gespeicherte Arbeitsbereich in { $path } ist zu groß.
azworkspace-model-save-failed = Der Arbeitsbereich ließ sich nicht in { $path } speichern.
azworkspace-not-saved-yet = Die letzten Änderungen sind noch nicht gespeichert.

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
azworkspace-groups-act-end = Enddatum eines Projekts festlegen
azworkspace-groups-rule-devices = Geräte pro Person
azworkspace-groups-rule-signin = Dauer einer Anmeldung
azworkspace-groups-rule-approval = Freigabe neuer Geräte
azworkspace-groups-rule-sso = Single Sign-on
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
azworkspace-groups-not-allowed = Ihre Rolle erlaubt das hier nicht.
azworkspace-groups-everyone-fixed = Die Gruppe Alle lässt sich nicht ändern.
azworkspace-groups-everyone-implied = Zur Gruppe Alle gehören alle Personen außer Gästen. Von Hand lässt sich niemand hinzufügen.
azworkspace-groups-archived = Die Gruppe ist archiviert. Zuerst wiederherstellen.
azworkspace-groups-parent-kind = Eine Gruppe dieser Art lässt sich dort nicht einordnen.
azworkspace-groups-limit-groups = Ein Arbeitsbereich kann höchstens { $max } Gruppen haben.
azworkspace-groups-limit-depth = Gruppen lassen sich höchstens { $max } Ebenen tief verschachteln.
azworkspace-groups-limit-members = Eine Gruppe kann höchstens { $max } Personen haben.
azworkspace-groups-limit-person = Eine Person kann in höchstens { $max } Gruppen sein.
azworkspace-groups-limit-total = Ein Arbeitsbereich kann höchstens { $max } Mitgliedschaften haben.
azworkspace-groups-limit-admins = Eine Gruppe kann höchstens { $max } Admins und Inhaber haben.
azworkspace-groups-name-empty = Der Gruppe einen Namen geben.
azworkspace-groups-name-taken = Hier gibt es schon eine Gruppe namens { $name }.
azworkspace-groups-cycle = Eine Gruppe lässt sich nicht in sich selbst oder in eine ihrer Untergruppen verschieben.
azworkspace-groups-move-loosens = Das Verschieben würde die Regeln einer Untergruppe lockern. Das darf nur ein Admin des Arbeitsbereichs.
azworkspace-groups-move-loosened = Verschoben. { $count } Regeln sind jetzt lockerer.
azworkspace-groups-not-empty = In der Gruppe sind noch Personen oder Gruppen.
azworkspace-groups-project-only = Nur ein Projekt hat ein Enddatum.
azworkspace-groups-project-over = Das Projekt ist beendet. Legen Sie zuerst ein späteres Enddatum fest.
azworkspace-groups-date-past = Das Datum muss in der Zukunft liegen.
azworkspace-groups-date-far = Das Datum darf höchstens { $days } Tage in der Zukunft liegen.
azworkspace-groups-guest-only-projects = Ein Gast kann nur in einem Projekt sein.
azworkspace-groups-other-part = Diese Person gehört zu einem anderen Teil der Firma. Einen Admin des Arbeitsbereichs fragen.
azworkspace-groups-not-member = Diese Person ist nicht in der Gruppe.
azworkspace-groups-policy-loosens = Eine Gruppe kann eine Regel strenger machen, nie lockerer.
azworkspace-groups-policy-held = Die Regeln von { $name } sind lockerer, als diese Gruppe erlaubt. Es gelten die strengeren.
azworkspace-groups-policy-range = Der Wert für { $rule } liegt zwischen { $min } und { $max }.
azworkspace-groups-heal-everyone = Die Gruppe Alle gab es doppelt. Eine wurde entfernt.
azworkspace-groups-heal-duplicate = Zwei Gruppen hatten dieselbe Kennung. Eine wurde entfernt.
azworkspace-groups-heal-cap = { $count } Gruppen über der Grenze von { $max } wurden entfernt.
azworkspace-groups-heal-parent = { $count } Gruppen hatten keine gültige übergeordnete Gruppe und liegen jetzt auf der obersten Ebene.
azworkspace-groups-heal-members = { $count } Mitgliedschaften von Personen oder Gruppen, die es nicht mehr gibt, wurden entfernt.
azworkspace-groups-heal-cap-members = { $count } Mitgliedschaften über der Grenze von { $max } wurden entfernt.

## Probleme der Installation und der Postfächer
azworkspace-install-blocked = Die Installation kann nicht beginnen. Prüfen Sie zuerst „{ $why }“.
azworkspace-install-failed = Der Schritt „{ $step }“ ist fehlgeschlagen (Code { $code }). { $detail }
azworkspace-install-checksum = Die Prüfsumme der Datei { $file } stimmt nicht. Die Datei wurde nicht verwendet.
azworkspace-install-download = Die Datei { $file } ließ sich nicht herunterladen. Später erneut versuchen.
azworkspace-install-not-checked = Azlin hat die Version { $version } noch nicht geprüft und installiert sie nicht.
azworkspace-install-program-newer = azdrive { $version } auf dem Server ist neuer als die Version in AzWorkspace. Aktualisieren Sie zuerst AzWorkspace.
azworkspace-install-recovery = Der Mailserver ist nicht im Einrichtungsmodus gestartet. Das Protokoll des Servers prüfen.
azworkspace-mail-admin-port = Auf Port 8080 des Servers, über den der Mailserver verwaltet wird, lauscht ein anderes Programm. Dorthin wurde kein Passwort gesendet.
azworkspace-mail-admin-unknown = Es ist nicht bekannt, welches Programm auf Port 8080 des Servers lauscht. Dorthin wurde kein Passwort gesendet.
azworkspace-mail-admin-nobody = Der Mailserver antwortet nicht auf Port 8080 des Servers. Prüfen Sie, ob er läuft.
azworkspace-install-archive = Die heruntergeladene Datei enthielt den Mailserver nicht.
azworkspace-mail-program-no-start = Der übertragene Mailserver startet auf { $host } nicht.
azworkspace-drive-program-no-start = Das übertragene Programm azdrive startet auf { $host } nicht.
azworkspace-mail-program-opt-closed = Den Ordner /opt auf { $host } darf nur root öffnen, deshalb kann der Mailserver sein Programm dort nicht starten. Führen Sie auf dem Server chmod o+x /opt aus und versuchen Sie es erneut.
azworkspace-mail-program-other = Auf { $host } läuft bereits Version { $version } des Mailservers.
azworkspace-mail-program-not-ours = Auf { $host } gibt es einen Mailserver, den AzWorkspace nicht eingerichtet hat.
azworkspace-mail-program-port = Ein anderes Programm nutzt Port { $port } auf { $host }. Der Mailserver braucht ihn.
azworkspace-mail-program-lock-first = Sichern Sie { $host } zuerst ab. Bis dahin könnte jeder einen neuen Mailserver erreichen.
azworkspace-mail-program-upgrading = Der Mailserver auf { $host } wird gerade aktualisiert. Versuchen Sie es in einigen Minuten erneut.
azworkspace-mail-program-not-newer = Auf { $host } läuft bereits diese Version des Mailservers oder eine neuere.
azworkspace-mail-program-data-elsewhere = Die Mails auf { $host } liegen nicht im üblichen Ordner, sondern auf einer anderen Festplatte oder hinter einem Link. Azlin kann sie nicht sicher kopieren und ändert nichts.
azworkspace-mail-program-older-than-mail = Die Mails auf { $host } stammen von Version { $version } des Mailservers, und eine ältere kann sie nicht lesen. Aktualisieren Sie zuerst AzWorkspace.
azworkspace-mail-program-mail-not-known = Auf { $host } liegen Mails in /var/lib/stalwart, und es ist nicht bekannt, von welcher Version des Mailservers sie stammen. Verschieben Sie den Ordner, bevor Sie einen Mailserver einrichten.
azworkspace-mail-setup-copies = Der Server kopiert gerade die älteren Mails. Richten Sie danach den Mailserver noch einmal ein.
azworkspace-mail-setup-copies-again = Die älteren Mails konnten nicht kopiert werden, und der Server versucht es noch einmal. Richten Sie danach den Mailserver noch einmal ein.
azworkspace-mail-setup-differs = Jemand hat die Dateien des Mailservers geändert. Stellen Sie sie wieder her, bevor Sie ihn einrichten.
azworkspace-mail-setup-port = Auf diesen Ports nimmt der Mailserver nichts an: { $ports }.
azworkspace-install-not-running = { $state ->
    [failed] Der Mailserver ist nach der Installation mit einem Fehler ausgefallen.
    [activating] Der Mailserver startet nach der Installation noch.
    [active] Der Mailserver läuft nach der Installation, antwortet aber noch nicht.
   *[other] Der Mailserver läuft nach der Installation nicht.
 }
azworkspace-install-no-keys = Der Server hat seine Signaturschlüssel noch nicht erzeugt. In einer Minute erneut versuchen.
azworkspace-mail-no-domain = Der Server kennt die Domain { $domain } nicht.
azworkspace-mail-no-server = Auf { $host } gibt es keinen Mailserver von AzWorkspace.
azworkspace-mail-address-taken = { $address } gibt es schon
azworkspace-mail-password-unfit = Dieses Passwort ist leer, zu lang oder enthält einen Zeilenumbruch.
azworkspace-mail-failed = Die Adresse { $address } ließ sich nicht anlegen. { $detail }
azworkspace-check-reachable = Port { $port } ({ $name }) ist von diesem Computer aus erreichbar.
azworkspace-check-unreachable = Port { $port } ({ $name }) ist von diesem Computer aus nicht erreichbar. Das kann am eigenen Netzwerk liegen, der Server kann trotzdem laufen.

## Der Kopf jedes Eintrags, die Regel für einen schwächeren Schlüsselaustausch
azworkspace-record-magic = Diese App kennt diese Art von Eintrag nicht: { $magic }.
azworkspace-record-kind = Dies ist ein Eintrag der Art { $found }, erwartet wurde die Art { $wanted }.
azworkspace-record-unknown-suite = Dieser Eintrag ist durch das Verfahren Nummer { $suite } geschützt, das diese App nicht kennt. Er wurde nicht geöffnet.
azworkspace-record-too-new = Dieser Eintrag stammt von einer neueren Version der App (Version { $version }, diese liest bis { $newest }). Zum Öffnen die App aktualisieren.
azworkspace-record-key-id = Die Schlüsselnummer in diesem Eintrag ist nicht gültig.
azworkspace-record-short = Dieser Eintrag ist zu kurz, um gelesen zu werden.
azworkspace-record-flags = Dieser Eintrag hat eine Markierung ({ $flags }), die diese App nicht kennt. Er wurde nicht geöffnet.
azworkspace-rule-reason = Einen Grund angeben, warum für diesen Server ein schwächerer Schlüsselaustausch erlaubt ist.
azworkspace-rule-name = { $name } ist nicht der Name eines Schlüsselaustauschs.
azworkspace-ssh-weaker-kex-used = { $host } wurde mit dem schwächeren Schlüsselaustausch { $kex } erreicht, erlaubt von { $set_by }: { $reason }
azworkspace-ssh-kex-refused = { $host } bietet keinen post-quanten-sicheren Schlüsselaustausch an (angeboten: { $offer }). Es wurde nichts gesendet. Aktualisieren Sie OpenSSH auf dem Server auf Version 9.0 oder neuer.
azworkspace-ssh-local-no-pq-kex = Das ssh-Programm auf diesem Computer kennt keinen post-quanten-sicheren Schlüsselaustausch. Aktualisieren Sie OpenSSH auf Version 9.0 oder neuer.

# Prüfmodus der Installationsschritte: was ein Blick auf den Server ergeben hat
azworkspace-check-no-answer = Der Server hat nicht gemeldet, ob der Schritt „{ $step }“ erledigt ist.
azworkspace-install-step-has-no-script = Der Schritt „{ $step }“ hat auf dem Server kein Skript dieser Art.
azworkspace-drift-file = Die Datei { $what } weicht von der Azlin-Version ab.
azworkspace-drift-dir = Rechte oder Besitzer des Ordners { $what } stimmen nicht.
azworkspace-drift-binary = Das Programm { $what } ist nicht das von Azlin installierte.
azworkspace-drift-unit = Die Dienstdatei { $what } weicht von der Azlin-Version ab.
azworkspace-drift-version = Es ist eine andere Version installiert: { $what }.
azworkspace-drift-checksum = Die Datei { $what } wurde nach der Installation geändert.
azworkspace-drift-listener = Der Mailserver lauscht nicht mehr auf „{ $what }“.
azworkspace-drift-domain = Die Domain { $what } ist nicht mehr auf dem Mailserver.
azworkspace-drift-names = Der Mailserver nennt sich nicht { $what }.
azworkspace-drift-dkim = Der Mailserver hat keine DKIM-Schlüssel.
azworkspace-drift-account = Der Mailserver hat keine Adresse { $what }@. Berichte über Ihre E-Mails gehen an den Absender zurück.
azworkspace-drift-doors = Die Verwaltung des Mailservers ist aus dem Internet erreichbar.
azworkspace-drift-pages = Der Mailserver lädt die Seiten seiner Verwaltung aus dem Internet, ohne zu prüfen, von wem sie sind.
azworkspace-drift-drive = Die Verbindung des Servers zum Laufwerk stimmt nicht: { $what }.
azworkspace-drift-rules = Die Sync-Regeln auf dem Server stimmen nicht: { $what }.
azworkspace-drift-credentials = Der Zugang des Servers zum Laufwerk stimmt nicht: { $what }.
azworkspace-drift-other = Eine Einstellung auf dem Server wurde geändert: { $code }.
azworkspace-missing-file = Die Datei { $what } fehlt.
azworkspace-missing-dir = Der Ordner { $what } fehlt.
azworkspace-missing-user = Der Benutzer { $what } existiert nicht.
azworkspace-missing-port = Port { $what } ist in der Firewall nicht offen.
azworkspace-missing-binary = Das Programm { $what } ist nicht installiert.
azworkspace-missing-unit = Der Dienst { $what } ist nicht installiert.
azworkspace-missing-running = Der Dienst { $what } läuft nicht.
azworkspace-missing-other = Auf dem Server fehlt: { $code }.
azworkspace-drift-action-apply = Ausführen
azworkspace-drift-action-put-back = Wiederherstellen
azworkspace-drift-action-keep = Behalten
azworkspace-drift-action-check-again = Erneut prüfen
# Die vier Schritte nach dem Mailserver; jeder sagt im letzten Satz, wie er rückgängig gemacht wird
azworkspace-install-step-deliver = Die beiden Programme installieren, die E-Mails ins Laufwerk bringen, ohne sie zu starten. Rückgängig: beide Dienste stoppen, beide Programme entfernen. Mail, die in ihrem Ordner wartet, bleibt.
azworkspace-install-step-names = Die DNS-Einträge der Domain hinzufügen. Rückgängig: die DNS-Einträge entfernen, die Azlin hinzugefügt hat. Die App listet sie auf.
azworkspace-install-step-drive = Den Server mit dem Laufwerk verbinden. Die beiden Dienste starten, sobald er seinen Schlüssel für den Speicher hat. Rückgängig: die Dienste stoppen und die Verbindung entfernen. Mail, die schon im Laufwerk ist, bleibt dort.
azworkspace-install-step-sync-rule = Die Regeln für den Mail-Sync festlegen: was gelöscht wird, sobald es im Laufwerk ist, und wann. Rückgängig: die alten Regeln wiederherstellen.
azworkspace-deliver-binaries = Die Programmliste hat keine Datei von azlin-deliver und azdrive für die CPU { $target }.
azworkspace-deliver-binary-bad = Das Programm { $name } kann nicht installiert werden: Das Feld { $field } ist nicht gültig.
azworkspace-drive-link-bad = Die Verbindung zum Laufwerk lässt sich nicht speichern: Das Feld { $field } ist nicht gültig.
azworkspace-rules-bad = Die Sync-Regeln lassen sich nicht speichern: Das Feld { $field } ist nicht gültig.
# Cloudflare
azworkspace-cf-url-refused = Die Adresse des Cloudflare-Dienstes muss mit https beginnen.
azworkspace-cf-unreachable = Cloudflare ist nicht erreichbar.
azworkspace-cf-token-denied = Cloudflare hat das Token nicht angenommen (Code { $code }). Es braucht die Berechtigungen „Zone: Read“ und „DNS: Edit“ für diese Domain.
azworkspace-cf-token-inactive = Das Token ist nicht aktiv. Cloudflare meldet: { $status }.
azworkspace-cf-error = Cloudflare hat mit einem Fehler geantwortet ({ $code }): { $message }
azworkspace-cf-rate-limited = Zu viele Anfragen an Cloudflare. In { $seconds } Sekunden erneut versuchen.
azworkspace-cf-answer-unreadable = Die Antwort von Cloudflare konnte nicht gelesen werden (Status { $status }).
azworkspace-cf-too-many = Die Domain hat mehr als { $max } DNS-Einträge. So viele kann die App nicht lesen.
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
azworkspace-view-keys = SSH-Schlüssel
azworkspace-view-activity = Verlauf
azworkspace-view-domains = Domains
azworkspace-view-names = DNS-Einträge
azworkspace-view-mailboxes = Postfächer
azworkspace-view-health = Zustand
azworkspace-view-apps = Apps
azworkspace-view-channel = Updates
azworkspace-view-general = Allgemein
azworkspace-view-storage = Speicherort
azworkspace-view-account = Konto
azworkspace-view-notices = Mitteilungen
azworkspace-view-advanced = Erweitert
azworkspace-sheet = Blatt
azworkspace-sheet-grip = Ziehen, um die Größe zu ändern
azworkspace-waiting = Öffnet sich danach: { $what }
azworkspace-dismiss = Ausblenden
azworkspace-close = Schließen
azworkspace-cancel = Abbrechen
azworkspace-check-now = Jetzt prüfen
azworkspace-level-ok = OK
azworkspace-level-warn = Warnung
azworkspace-level-fail = Fehler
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
azworkspace-overview-fine = Keine Probleme gefunden
azworkspace-overview-look = { $count ->
    [one] 1 offener Punkt
   *[other] { $count } offene Punkte
}
azworkspace-overview-things = Offene Punkte
azworkspace-overview-nothing = Keine Probleme mit E-Mail gefunden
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
azworkspace-tile-mail-not-set = Nicht eingerichtet
azworkspace-tile-mail-setting-up = Wird eingerichtet
azworkspace-tile-mail-works = { $count ->
    [one] Funktioniert, eine Person
   *[other] Funktioniert, { $count } Personen
}
azworkspace-tile-mail-trouble = Der Mailserver hat einen Fehler
azworkspace-tile-updates = { $count ->
    [one] Ein Update
   *[other] { $count } Updates
}
azworkspace-tile-updates-none = Auf dem neuesten Stand
azworkspace-mail-state-not-set = Mail ist nicht eingerichtet
azworkspace-mail-state-setting-up = Mail wird eingerichtet
azworkspace-mail-state-works = Mail funktioniert
azworkspace-mail-state-trouble = Der Mailserver hat einen Fehler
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
azworkspace-line-keys-backup = Ihre Schlüssel liegen nur auf diesem Computer.
azworkspace-line-updates = { $count ->
    [one] Eine App hat ein Update.
   *[other] { $count } Apps haben ein Update.
}
azworkspace-open-server = Server öffnen
azworkspace-open-domain = Domain öffnen
azworkspace-open-mail = Mail öffnen
azworkspace-open-website = Website öffnen
azworkspace-open-network = Netzwerk öffnen
azworkspace-open-people = Personen öffnen
azworkspace-open-group = Gruppe öffnen
azworkspace-open-runners = Runner öffnen
azworkspace-open-updates = Updates anzeigen
azworkspace-open-versions = Versionen anzeigen
azworkspace-open-alerts = Warnungen anzeigen
azworkspace-foot-bell = { $count ->
    [one] Warnung anzeigen
   *[other] { $count } Warnungen anzeigen
}
azworkspace-fix-restart = Mailserver neu starten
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
azworkspace-domain-fine = Alle DNS-Einträge sind richtig
azworkspace-domain-uses = Wird benutzt für: { $uses }
azworkspace-domain-look = { $count ->
    [one] Ein DNS-Eintrag fehlt oder ist falsch
   *[other] { $count } DNS-Einträge fehlen oder sind falsch
}
azworkspace-names-back = Zurück zu den Domains
azworkspace-names-no-lines = Fügen Sie zuerst einen Mailserver hinzu. Dann stehen hier die DNS-Einträge.
azworkspace-who-title = DNS bei { $provider }
azworkspace-who-found = { $provider } kann die DNS-Einträge hinzufügen. Melden Sie sich dort an und genehmigen Sie sie.
azworkspace-who-at = Das DNS wird bei { $provider } verwaltet.
azworkspace-who-again = Erneut prüfen
azworkspace-connect-button = Weiter zu { $provider }
azworkspace-connect-title = { $provider }
azworkspace-connect-done = DNS-Einträge prüfen
azworkspace-connect-browser = Im Browser öffnen
azworkspace-connect-elsewhere = Die Seite liegt auf { $host }. Öffnen Sie sie nur, wenn das die Website Ihres DNS-Anbieters ist.
azworkspace-checklist-title = DNS-Einträge beim Anbieter hinzufügen
azworkspace-col-name = Name
azworkspace-col-used-for = Wofür
azworkspace-col-type = Typ
azworkspace-col-should = Wert
azworkspace-col-state = Status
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
azworkspace-servers-all = Alle
azworkspace-server-add = Server hinzufügen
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
azworkspace-server-remove = Aus der Liste entfernen
azworkspace-server-works = Funktioniert
azworkspace-server-look = { $count ->
    [one] 1 Warnung
   *[other] { $count } Warnungen
 }
azworkspace-server-trouble = Gestört
azworkspace-server-not-looked = Noch nicht geprüft
azworkspace-server-code = Fingerabdruck des Servers
azworkspace-server-tab-keys = Schlüssel
azworkspace-server-uses = Läuft hier
azworkspace-server-update = Update
azworkspace-server-newest = Aktuell
azworkspace-server-no-task = Keine Aufgabe
azworkspace-server-needs-key = Erstellen Sie zuerst einen Schlüssel oder fügen Sie einen ein.
azworkspace-server-key-share = Schlüssel für Ihren Hoster
azworkspace-server-key-kept = Schlüssel gespeichert (Fingerabdruck: { $fingerprint }).
azworkspace-server-key-empty = Zuerst den Schlüssel einfügen.
azworkspace-key-make = Schlüssel erstellen
azworkspace-key-paste = Eigenen Schlüssel verwenden
azworkspace-key-title = Eigenen Schlüssel verwenden
azworkspace-key-paste-label = Privater Schlüssel
azworkspace-key-paste-placeholder = -----BEGIN OPENSSH PRIVATE KEY-----
azworkspace-key-use = Diesen Schlüssel verwenden
azworkspace-key-copy = Schlüssel kopieren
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
azworkspace-password-new-all = Auch App-Passwörter, API-Schlüssel und Passkeys ungültig machen
azworkspace-password-new-go = Passwort erstellen
azworkspace-password-made-log = { $address } hat ein neues Passwort.
azworkspace-password-no-mailbox = Auf dem Server gibt es kein Postfach { $address }.
azworkspace-password-ended-sessions = Anmeldungen mit dem alten Passwort: beendet
azworkspace-password-ended-apps = { $count ->
    [one] Ein App-Passwort: ungültig
   *[other] { $count } App-Passwörter: ungültig
}
azworkspace-password-ended-keys = { $count ->
    [one] Ein API-Schlüssel: ungültig
   *[other] { $count } API-Schlüssel: ungültig
}
azworkspace-password-ended-passkeys = { $count ->
    [one] Ein Passkey: ungültig
   *[other] { $count } Passkeys: ungültig
}
azworkspace-password-ended-programs = { $count ->
    [one] Ein Programm: abgemeldet
   *[other] { $count } Programme: abgemeldet
}
azworkspace-password-ended-notices = { $count ->
    [one] Benachrichtigungen über neue E-Mails an ein Gerät: beendet
   *[other] Benachrichtigungen über neue E-Mails an { $count } Geräte: beendet
}
azworkspace-password-kept = { $count ->
    [one] Ein App-Passwort, API-Schlüssel oder Passkey gilt weiter
   *[other] { $count } App-Passwörter, API-Schlüssel und Passkeys gelten weiter
}
azworkspace-password-not-stored = Die Mail-Sicherung von { $address } benutzt noch das alte Passwort. Erstellen Sie noch einmal ein neues.
azworkspace-password-notices-open = Alte Geräte bekommen vielleicht noch Benachrichtigungen über neue E-Mails an { $address }. Erstellen Sie noch einmal ein neues Passwort.
azworkspace-password-programs-open = Als { $address } angemeldete Apps sind vielleicht noch offen. Erstellen Sie noch einmal ein neues Passwort.
azworkspace-password-keys-open = Das alte Passwort, App-Passwörter oder Schlüssel von { $address } gelten vielleicht noch. Erstellen Sie noch einmal ein neues Passwort.
azworkspace-password-rules-on = { $count ->
    [one] Eine Mailregel von { $address } ist noch an. Sie kann E-Mails an andere Adressen weiterleiten.
   *[other] { $count } Mailregeln von { $address } sind noch an. Sie können E-Mails an andere Adressen weiterleiten.
}
azworkspace-password-rules-unknown = Die Mailregeln von { $address } ließen sich nicht lesen. Sie können E-Mails an andere Adressen weiterleiten.
azworkspace-password-unsure = Der Mailserver hat nicht geantwortet. Das alte Passwort von { $address } gilt vielleicht schon nicht mehr. Erstellen Sie noch einmal ein neues.
azworkspace-password-not-a-mailbox = { $address } ist auf dem Server eine Gruppe, kein Postfach.
azworkspace-password-wait = Es wird gerade ein anderes Passwort erstellt. Danach erneut versuchen.
azworkspace-activity-none = Noch keine Einträge im Verlauf
azworkspace-history-mail = Mailserver { $version } installiert
azworkspace-history-program = { $program } installiert
azworkspace-role-mail = E-Mail
azworkspace-role-pages = Websites
azworkspace-role-runner = CI-Jobs
azworkspace-role-owner = Inhaber
azworkspace-role-admin = Administrator
azworkspace-role-member = Mitglied
azworkspace-role-guest = Gast
azworkspace-step-done = Fertig
azworkspace-step-failed = Fehlgeschlagen
azworkspace-step-next = Als Nächstes
azworkspace-step-later = Später
azworkspace-step-go = Starten
azworkspace-step-running = Läuft
azworkspace-step-pending = Wartet

## Mail
azworkspace-person-add-title = Person hinzufügen
azworkspace-person-then-share = Die Person wird Mitglied und bekommt ein Postfach. Geben Sie den Arbeitsbereich auf der Seite Personen frei, damit sie ihn öffnen kann.
azworkspace-person-then-invite = Die Person wird Mitglied und bekommt ein Postfach. Laden Sie sie auf der Seite Personen ein, damit sie den Arbeitsbereich öffnen kann.
azworkspace-person-name = Name
azworkspace-person-name-placeholder = Anna Meyer
azworkspace-person-whose = Wessen Adresse?
azworkspace-person-whose-mine = Meine
azworkspace-person-whose-other = Von jemand anderem
azworkspace-mailbox-yes = Postfach angelegt
azworkspace-mailbox-no = Noch kein Postfach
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
azworkspace-part-watch = Einbrüche
azworkspace-watch-watched = Überwacht
azworkspace-watch-not-watched = Nicht überwacht
azworkspace-watch-never-heard = Nie gehört
azworkspace-watch-heard = Erreichbar
azworkspace-watch-silent = Meldet sich nicht
azworkspace-watch-not-known = Unbekannt
azworkspace-watch-not-approved = Zustand nicht bestätigt
azworkspace-watch-approved = Zustand bestätigt
azworkspace-watch-other-state = Anderer Zustand als bestätigt
azworkspace-watch-no-alerts = Keine Alarme
azworkspace-watch-seen = Gesehen
azworkspace-watch-copy-prompt = Prompt kopieren
azworkspace-watch-more-since = weitere seit
azworkspace-watch-not-shown = nicht angezeigt
azworkspace-watch-asking = Der Server wird gefragt ...
azworkspace-part-storage = Speicher
azworkspace-part-workspace = Arbeitsbereich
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
azworkspace-metric-server-swap-used-pct = Auslagerungsspeicher belegt
azworkspace-metric-server-disk-used-pct = Platte belegt
azworkspace-metric-server-disk-inodes-pct = Inodes belegt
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
azworkspace-metric-mail-rep-listed-count = Einträge auf Sperrlisten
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
azworkspace-metric-watch-alert = Auffälligkeiten auf Servern
azworkspace-metric-watch-silent = Stumme Wachen
azworkspace-metric-storage-used-bytes = Speicher belegt
azworkspace-metric-storage-plan-bytes = Speicher im Tarif
azworkspace-metric-storage-used-pct = Speicher belegt, Prozent
azworkspace-metric-storage-bill-days = Tage bis zur nächsten Rechnung
azworkspace-metric-workspace-members-count = Personen
azworkspace-metric-workspace-servers-count = Server
azworkspace-metric-workspace-domains-count = Domains
azworkspace-alert-server-down = { $server } antwortet nicht.
azworkspace-alert-server-down-name = Server antwortet nicht
azworkspace-alert-disk-85 = Die Platte { $mount } auf { $server } ist zu { $value } voll.
azworkspace-alert-disk-85-name = Platte wird voll
azworkspace-alert-disk-95 = Die Platte { $mount } auf { $server } ist zu { $value } voll.
azworkspace-alert-disk-95-name = Platte fast voll
azworkspace-alert-inodes-90 = { $value } der Inodes von { $mount } auf { $server } sind belegt.
azworkspace-alert-inodes-90-name = Inodes fast aufgebraucht
azworkspace-alert-mem-90 = { $server } nutzt { $value } des Arbeitsspeichers.
azworkspace-alert-mem-90-name = Arbeitsspeicher fast voll
azworkspace-alert-cpu-90 = { $server } nutzt { $value } des Prozessors.
azworkspace-alert-cpu-90-name = Prozessor ausgelastet
azworkspace-alert-unit-failed = Der Dienst { $unit } auf { $server } ist ausgefallen.
azworkspace-alert-unit-failed-name = Dienst ausgefallen
azworkspace-alert-reboot-needed = { $server } braucht einen Neustart, um ein Update abzuschließen.
azworkspace-alert-reboot-needed-name = Neustart nötig
azworkspace-alert-cert-14 = Das Zertifikat von { $server } läuft in { $value } ab.
azworkspace-alert-cert-14-name = Zertifikat läuft bald ab
azworkspace-alert-cert-3 = Das Zertifikat von { $server } läuft in { $value } ab.
azworkspace-alert-cert-3-name = Zertifikat läuft in Kürze ab
azworkspace-alert-queue-growing = Die Mail-Warteschlange von { $server } wächst weiter. { $value } Nachrichten warten.
azworkspace-alert-queue-growing-name = Mail-Warteschlange wächst
azworkspace-alert-port-closed-server = Port { $port } auf { $server } nimmt keine Verbindungen an.
azworkspace-alert-port-closed-server-name = Mail-Port auf dem Server geschlossen
azworkspace-alert-port-closed-app = Port { $port } von { $server } ist von diesem Computer aus nicht erreichbar.
azworkspace-alert-port-closed-app-name = Mail-Port von hier nicht erreichbar
azworkspace-alert-sync-lag-1h = Mail auf { $server } wartet seit { $value } auf die Sicherung.
azworkspace-alert-sync-lag-1h-name = Mail-Sicherung im Rückstand
azworkspace-alert-sync-lag-1d = Mail auf { $server } wartet seit { $value } darauf, in den Speicher zu kommen.
azworkspace-alert-sync-lag-1d-name = Mail-Sicherung weit im Rückstand
azworkspace-alert-storage-waiting = { $server } wartet auf den Speicher.
azworkspace-alert-storage-waiting-name = Server wartet auf den Speicher
azworkspace-alert-storage-down = { $server } erreicht den Speicher nicht.
azworkspace-alert-storage-down-name = Speicher vom Server nicht erreichbar
azworkspace-alert-failed-files = Dateien auf { $server }, die nicht im Speicher gesichert werden konnten: { $value }
azworkspace-alert-failed-files-name = Dateien nicht im Speicher gesichert
azworkspace-alert-drift = Der DNS-Eintrag { $check } von { $domain } ist falsch.
azworkspace-alert-drift-name = Falscher DNS-Eintrag
azworkspace-alert-drift-required = Der DNS-Eintrag { $check } von { $domain } fehlt oder ist falsch.
azworkspace-alert-drift-required-name = Nötiger DNS-Eintrag fehlt oder ist falsch
azworkspace-alert-domain-expiry-30 = { $domain } läuft in { $value } ab.
azworkspace-alert-domain-expiry-30-name = Domain läuft bald ab
azworkspace-alert-domain-expiry-7 = { $domain } läuft in { $value } ab.
azworkspace-alert-domain-expiry-7-name = Domain läuft in Kürze ab
azworkspace-alert-pages-down = Die Website { $page } antwortet nicht.
azworkspace-alert-pages-down-name = Website antwortet nicht
azworkspace-alert-runner-offline = Der Runner { $runner } antwortet nicht.
azworkspace-alert-runner-offline-name = Runner antwortet nicht
azworkspace-alert-server-changed = { $member }: unangekündigte Änderung oder bekannte Sicherheitslücke.
azworkspace-alert-server-changed-name = Server prüfen
azworkspace-alert-break-in = { $member }: möglicher Einbruch.
azworkspace-alert-break-in-name = Möglicher Einbruch
azworkspace-alert-watch-silent = Die Wache auf { $member } meldet sich nicht.
azworkspace-alert-watch-silent-name = Wache meldet sich nicht
azworkspace-alert-custom = { $name }: { $place }, { $value }
azworkspace-alert-custom-state = { $name }: { $place }
azworkspace-alert-expired-certificate = Das Zertifikat von { $place } ist abgelaufen.
azworkspace-alert-expired-domain = Die Domain { $place } ist abgelaufen.
azworkspace-gap-app-only-queue = Die Mail-Warteschlange wird nur gelesen, solange diese App geöffnet ist.
azworkspace-gap-app-only-certificate = Das Zertifikat wird nur gelesen, solange diese App geöffnet ist.
azworkspace-gap-app-only-ports-outside = Die Mail-Ports werden von diesem Computer aus nur geprüft, solange diese App geöffnet ist.
azworkspace-gap-app-only-storage = Die Verbindung zum Speicher wird nur geprüft, solange diese App geöffnet ist.
azworkspace-gap-dns = Das DNS von { $domain } hat nicht geantwortet.
azworkspace-gap-domain-expiry = Das Ablaufdatum von { $domain } ist nicht bekannt.
azworkspace-gap-drive-deliver = Der Stand der Mail-Sicherung konnte nicht gelesen werden.
azworkspace-gap-drive-missing = Das Programm für die Mail-Sicherung ist nicht auf diesem Server.
azworkspace-gap-drive-upload = Der Stand des Uploads in den Speicher ließ sich nicht lesen.
azworkspace-gap-mail-cert = Das Ablaufdatum des Zertifikats ließ sich nicht lesen.
azworkspace-gap-mail-host = Auf diesem Server ist kein Mailserver eingerichtet.
azworkspace-gap-mail-queue = Die Mail-Warteschlange konnte nicht gelesen werden.
azworkspace-gap-pages-none = Es sind noch keine Websites eingerichtet.
azworkspace-gap-runners-none = Es sind noch keine Runner eingerichtet.
azworkspace-gap-watch-none = Noch kein Server wird überwacht.
azworkspace-gap-storage-none = Diese App kann das Speicherkonto noch nicht lesen.
azworkspace-gap-sampler-missing = Auf diesem Server fehlt das Programm, das den Verlauf aufzeichnet. Aufgezeichnet wird nur, solange diese App geöffnet ist.
azworkspace-gap-sampler-old = Das Programm, das den Verlauf aufzeichnet, ist auf diesem Server zu alt. Aufgezeichnet wird nur, solange diese App geöffnet ist.
azworkspace-gap-sampler-none = Noch keine Werte vom Server. Der Verlauf wird nur aufgezeichnet, solange diese App geöffnet ist.
azworkspace-gap-sampler-stale = Der Server zeichnet nicht mehr auf. Der Verlauf wird nur aufgezeichnet, solange diese App geöffnet ist.
azworkspace-gap-sampler-clock = Die Uhr dieses Servers geht vor, deshalb sind seine Aufzeichnungen nicht verwendbar. Der Verlauf wird nur aufgezeichnet, solange diese App geöffnet ist.
azworkspace-gap-answer-unreadable = Der Server hat geantwortet, aber die Antwort war nicht lesbar.
azworkspace-gap-source-failed = Diese Werte ließen sich nicht lesen.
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
azworkspace-monitor-in-future = Ein Wert mit einer Zeit in der Zukunft wurde übersprungen.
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
azworkspace-monitor-shipped = Mitgelieferte Dashboards bleiben, wie sie sind.
azworkspace-monitor-title-empty = Titel eingeben
azworkspace-monitor-limit-rules = Höchstens { $max } eigene Regeln möglich.
azworkspace-monitor-no-rule = Diese Regel gibt es nicht, oder sie gehört zur App.
azworkspace-monitor-rule-counter = Dieser Wert wächst nur. Eine Regel kann fragen, um wie viel er steigt.
azworkspace-monitor-rule-filter = Der Filter nennt ein Merkmal, das kein Messwert haben kann.
azworkspace-monitor-rule-long = Die Minutenwerte werden nicht so lange behalten. Höchstens { $hours } Stunden.
azworkspace-monitor-rule-state = Diese Bedingung passt nicht zu diesem Messwert.
azworkspace-monitor-rule-name = Namen eingeben
azworkspace-monitor-rule-scope = Mindestens einen Eintrag wählen, oder alle.
azworkspace-monitor-rule-value = Diesen Wert hat dieser Messwert nie.
azworkspace-monitor-rule-window = Die Minuten fehlen, in denen der Wert steigt.

## Die Tabs Diagramme und Warnungen
azworkspace-view-graphs = Diagramme
azworkspace-view-alerts = Warnungen
azworkspace-range-1h = 1 h
azworkspace-range-6h = 6 h
azworkspace-range-24h = 24 h
azworkspace-range-7d = 7 T
azworkspace-range-30d = 30 T
azworkspace-range-1y = 1 J
azworkspace-agg-avg = Mittelwert
azworkspace-agg-min = Niedrigster Wert
azworkspace-agg-max = Höchster Wert
azworkspace-agg-sum = Summe
azworkspace-agg-rate = Pro Sekunde
azworkspace-agg-last = Letzter Wert
azworkspace-graphs-new = Neues Dashboard
azworkspace-graphs-new-title = Dashboard { $number }
azworkspace-graphs-copy-title = Kopie von { $name }
azworkspace-graphs-import = Dashboard importieren
azworkspace-graphs-import-apply = Importieren
azworkspace-graphs-import-placeholder = JSON hier einfügen
azworkspace-graphs-imported = Das Dashboard wurde importiert.
azworkspace-graphs-refresh = Neu laden
azworkspace-graphs-auto = Automatisch aktualisieren
azworkspace-graphs-auto-off = Aus
azworkspace-graphs-auto-seconds = { $count } s
azworkspace-graphs-auto-minutes = { $count } Min.
azworkspace-graphs-add-panel = Panel hinzufügen
azworkspace-graphs-edit = Bearbeiten
azworkspace-graphs-duplicate = Duplizieren
azworkspace-graphs-rename = Umbenennen
azworkspace-graphs-dashboard = Dashboard
azworkspace-graphs-range = Zeitraum
azworkspace-graphs-arrange = Anpassen
azworkspace-graphs-done = Fertig
azworkspace-graphs-remove = Panel entfernen
azworkspace-graphs-delete-dashboard = Dashboard löschen
azworkspace-graphs-export-all = Als CSV exportieren
azworkspace-graphs-own-title = { $name } (angepasst)
azworkspace-graphs-save = Speichern
azworkspace-graphs-cancel = Abbrechen
azworkspace-graphs-copied = Kopiert
azworkspace-graphs-export = Als JSON exportieren
azworkspace-graphs-export-dashboard = Dashboard als JSON
azworkspace-graphs-export-csv = Werte als CSV
azworkspace-graphs-csv = CSV
azworkspace-graphs-csv-cut = Die Datei wurde auf { $rows } Zeilen gekürzt.
azworkspace-graphs-move-left = Nach links
azworkspace-graphs-move-right = Nach rechts
azworkspace-graphs-move-up = Nach oben
azworkspace-graphs-move-down = Nach unten
azworkspace-graphs-editor-add = Panel hinzufügen
azworkspace-graphs-editor-edit = Panel bearbeiten
azworkspace-graphs-field-title = Titel
azworkspace-graphs-field-metric = Messwert
azworkspace-graphs-field-kind = Art des Diagramms
azworkspace-graphs-field-agg = Werte zusammenfassen als
azworkspace-graphs-field-by = Linien
azworkspace-graphs-field-warn = Grenzwert, gelb
azworkspace-graphs-field-fail = Grenzwert, rot
azworkspace-graphs-field-direction = Diagramm einfärben
azworkspace-graphs-limit-above = über dem Grenzwert
azworkspace-graphs-limit-below = unter dem Grenzwert
azworkspace-graphs-limit-above-name = Grenzwert: über { $value }
azworkspace-graphs-limit-below-name = Grenzwert: unter { $value }
azworkspace-graphs-by-every = Eine Linie je Reihe
azworkspace-graphs-by-one = Eine Linie für alle
azworkspace-graphs-by-label = Linie je { $label }
azworkspace-graphs-gaps = Fehlende Werte
azworkspace-graphs-no-data = Noch keine Daten
azworkspace-graphs-no-data-invented = Beispieldaten, kein Server verbunden
azworkspace-graphs-no-panels = Noch keine Panels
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
azworkspace-monitor-threshold-invalid = Ein Grenzwert muss eine Zahl sein.

## Die Seite der Warnungen
azworkspace-alerts-active = { $count ->
    [0] Aktiv
    [one] Aktiv ({ $count })
   *[other] Aktiv ({ $count })
}
azworkspace-alerts-rules = Regeln
azworkspace-alerts-none = Keine Warnungen
azworkspace-alerts-rules-none = Keine Regeln
azworkspace-alerts-since = seit { $span }
azworkspace-alerts-since-now = gerade eben
azworkspace-alerts-more-follow = { $count ->
    [one] 1 weitere Warnung deswegen
   *[other] { $count } weitere Warnungen deswegen
}
azworkspace-alerts-more-alike = { $count ->
    [one] 1 weitere
   *[other] { $count } weitere
}
azworkspace-alerts-silence-button = Stumm schalten
azworkspace-alerts-hush-hour-label = 1 Stunde
azworkspace-alerts-hush-hours-label = 8 Stunden
azworkspace-alerts-hush-day-label = 1 Tag
azworkspace-alerts-hush-fixed-label = Bis behoben
azworkspace-alerts-open-place = Seite öffnen
azworkspace-alerts-quiet = Stumm ({ $count })
azworkspace-alerts-until = bis { $moment }
azworkspace-alerts-until-fixed = bis behoben
azworkspace-alerts-unsilence-button = Stummschaltung beenden
azworkspace-alerts-history = Verlauf
azworkspace-alerts-gone-rule = Gelöschte Regel
azworkspace-alerts-did-fire = Aufgetreten
azworkspace-alerts-did-silence = Stumm { $until }
azworkspace-alerts-did-return = Stummschaltung beendet
azworkspace-alerts-did-resolve = Behoben
azworkspace-severity-note = Hinweis
azworkspace-severity-warning = Warnung
azworkspace-severity-critical = Kritisch
azworkspace-tell-device = Auf diesem Gerät
azworkspace-tell-nobody = Nur in der Liste
azworkspace-rule-name-label = Name
azworkspace-rule-condition-label = Bedingung
azworkspace-rule-lasts-label = Dauer
azworkspace-rule-severity-label = Schweregrad
azworkspace-rule-tell-label = Mitteilung
azworkspace-rule-at-once = sofort
azworkspace-rule-only-for = Nur { $names }
azworkspace-rule-new-button = Neue Regel
azworkspace-rule-edit-button = Regel ändern
azworkspace-rule-copy-button = Regel duplizieren
azworkspace-rule-reset-button = Regel zurücksetzen
azworkspace-rule-delete-button = Regel löschen
azworkspace-rule-subject-label = Bereich
azworkspace-rule-metric-label = Messwert
azworkspace-rule-way-over-label = über
azworkspace-rule-way-under-label = unter
azworkspace-rule-way-rises-label = steigt um
azworkspace-rule-limit-label = Grenzwert
azworkspace-rule-limit-placeholder = Zahl
azworkspace-rule-scale-label = Einheit
azworkspace-rule-minutes-label = Minuten
azworkspace-rule-hours-label = Stunden
azworkspace-rule-days-label = Tage
azworkspace-rule-within-label = Innerhalb von
azworkspace-rule-scope-label = Gilt für
azworkspace-rule-all-label = Alle
azworkspace-rule-chosen-label = Ausgewählte
azworkspace-rule-no-values = Noch keine Messwerte
azworkspace-rule-rehearsal = { $count ->
    [0] Mit dieser Regel: keine Warnung seit { $moment }
    [one] Mit dieser Regel: 1 Warnung seit { $moment }
   *[other] Mit dieser Regel: { $count } Warnungen seit { $moment }
}
azworkspace-condition-over = { $what } über { $value }
azworkspace-condition-under = { $what } unter { $value }
azworkspace-condition-any = { $what }: mindestens 1
azworkspace-condition-rises = { $what }: in { $span } um mehr als { $value } gestiegen
azworkspace-condition-from-here = { $condition }, von diesem Gerät aus
azworkspace-condition-from-server = { $condition }, auf dem Server selbst
azworkspace-condition-lasts = { $condition }, { $span } lang
azworkspace-span-seconds = { $count ->
    [one] 1 Sekunde
   *[other] { $count } Sekunden
}
azworkspace-span-minutes = { $count ->
    [one] 1 Minute
   *[other] { $count } Minuten
}
azworkspace-span-hours = { $count ->
    [one] 1 Stunde
   *[other] { $count } Stunden
}
azworkspace-span-days = { $count ->
    [one] 1 Tag
   *[other] { $count } Tage
}
azworkspace-span-in-days = { $count ->
    [0] weniger als einem Tag
    [one] 1 Tag
   *[other] { $count } Tagen
}

## Was eine Regel der Warnungen fragt
azworkspace-when-server-cpu-pct = Prozessor
azworkspace-when-server-load-1m = Last (1 Minute)
azworkspace-when-server-load-5m = Last (5 Minuten)
azworkspace-when-server-load-15m = Last (15 Minuten)
azworkspace-when-server-mem-used-pct = Arbeitsspeicher
azworkspace-when-server-mem-avail-bytes = Freier Arbeitsspeicher
azworkspace-when-server-swap-used-pct = Auslagerungsspeicher
azworkspace-when-server-disk-used-pct = Platte
azworkspace-when-server-disk-inodes-pct = Inodes
azworkspace-when-server-net-rx-bytes = Empfangene Daten
azworkspace-when-server-net-tx-bytes = Gesendete Daten
azworkspace-when-server-uptime-seconds = Laufzeit
azworkspace-when-server-reboot-needed = Neustart nötig
azworkspace-when-server-units-failed = Ausgefallene Dienste
azworkspace-when-server-unit-failed = Dienst ausgefallen
azworkspace-when-server-journal-errors = Fehler im Protokoll
azworkspace-when-server-reach-ms = Antwortzeit
azworkspace-when-server-reach-down = Server antwortet nicht
azworkspace-when-mail-queue-length = Mail-Warteschlange
azworkspace-when-mail-port-closed = Mail-Port geschlossen
azworkspace-when-mail-cert-days = Restlaufzeit des Zertifikats
azworkspace-when-mail-cert-days-under = Zertifikat läuft in weniger als { $value } ab
azworkspace-when-mail-dns-drift = DNS-Eintrag falsch
azworkspace-when-mail-dns-drift-broken = Nötiger DNS-Eintrag fehlt oder ist falsch
azworkspace-when-mail-delivered-count = Im Speicher gesicherte Mail
azworkspace-when-mail-failed-count = Fehlgeschlagene Mail
azworkspace-when-mail-rep-rdns-failed = Reverse-DNS nicht bestätigt
azworkspace-when-mail-rep-listed-count = Sperrlisten, die den Server nennen
azworkspace-when-mail-rep-bounce-percent = Abgelehnte Mail
azworkspace-when-mail-rep-dmarc-pass-percent = Mail, die DMARC besteht
azworkspace-when-drive-spool-bytes = Noch nicht gesicherte Mail
azworkspace-when-drive-spool-files = Noch nicht gesicherte Dateien
azworkspace-when-drive-unsynced-oldest-seconds = Rückstand der Mail-Sicherung
azworkspace-when-drive-ack-age-seconds = Zeit seit der letzten Antwort des Speichers
azworkspace-when-drive-storage-down = Server wartet auf den Speicher
azworkspace-when-drive-storage-down-broken = Server erreicht den Speicher nicht
azworkspace-when-drive-failed-files = Nicht im Speicher gesicherte Dateien
azworkspace-when-domain-records-drift = DNS-Einträge falsch
azworkspace-when-domain-records-drift-broken = Nötige DNS-Einträge fehlen oder sind falsch
azworkspace-when-domain-records-missing = Fehlende DNS-Einträge
azworkspace-when-domain-expiry-days = Restlaufzeit der Domain
azworkspace-when-domain-expiry-days-under = Domain läuft in weniger als { $value } ab
azworkspace-when-domain-dns-ms = DNS-Abfrage
azworkspace-when-pages-down = Website antwortet nicht
azworkspace-when-pages-cert-days = Restlaufzeit des Website-Zertifikats
azworkspace-when-pages-cert-days-under = Website-Zertifikat läuft in weniger als { $value } ab
azworkspace-when-pages-requests-minute = Anfragen pro Minute
azworkspace-when-pages-response-ms = Antwortzeit der Website
azworkspace-when-runner-offline = Runner antwortet nicht
azworkspace-when-runner-queue-length = Wartende Jobs
azworkspace-when-runner-job-seconds = Dauer eines Jobs
azworkspace-when-runner-job-failed-day = Fehlgeschlagene Jobs in 24 Stunden
azworkspace-when-watch-alert = Unangekündigte Änderung oder bekannte Lücke
azworkspace-when-watch-alert-broken = Möglicher Einbruch
azworkspace-when-watch-silent = Wache meldet sich nicht
azworkspace-when-storage-used-bytes = Belegter Speicher
azworkspace-when-storage-plan-bytes = Speicher im Tarif
azworkspace-when-storage-used-pct = Belegter Anteil des Speichers
azworkspace-when-storage-bill-days = Zeit bis zur nächsten Rechnung
azworkspace-when-storage-bill-days-under = Nächste Rechnung in weniger als { $value }
azworkspace-when-workspace-members-count = Personen
azworkspace-when-workspace-servers-count = Server
azworkspace-when-workspace-domains-count = Domains

## The first setup
azworkspace-ob-step = Schritt { $n } von { $of }
azworkspace-ob-back = Zurück
azworkspace-ob-next = Weiter
azworkspace-ob-finish = Übersicht öffnen
azworkspace-busy-install = Mailserver wird installiert
azworkspace-busy-health = Mailserver wird geprüft
azworkspace-ob-install-needed = Zuerst den Mailserver installieren.
azworkspace-ob-install-needs-server = Der Server braucht zuerst Schlüssel und Fingerabdruck. Gehen Sie zu diesen Schritten zurück.
azworkspace-health-not-looked = Noch nicht geprüft
azworkspace-health-looked = Zuletzt geprüft: { $ago }
azworkspace-health-state-done = OK
azworkspace-health-state-kept = Geändert und behalten
azworkspace-health-state-needed = Noch nicht erledigt
azworkspace-health-state-differs = Geändert
azworkspace-ob-stop = Einrichtung pausieren
azworkspace-ob-continue = Weitermachen
azworkspace-ob-again = Einrichtung neu beginnen
azworkspace-ob-back-title = Einrichtung fortsetzen
azworkspace-ob-back-lead = Bei Schritt { $page } pausiert
azworkspace-ob-chapter-address = Adresse
azworkspace-ob-chapter-server = Server
azworkspace-ob-chapter-setup = Einrichten
azworkspace-ob-chapter-connect = Verbinden
azworkspace-ob-chapter-first = Erstes Postfach
azworkspace-ob-address-title = Ihre Domain
azworkspace-ob-quick-address = Domain prüfen
azworkspace-ob-quick-running = Domain wird geprüft …
azworkspace-ob-quick-address-empty = Geben Sie zuerst Ihre Domain ein.
azworkspace-ob-server-title = Server hinzufügen
azworkspace-ob-key-title = SSH-Schlüssel
azworkspace-ob-fingerprint-title = Ist dies Ihr Server?
azworkspace-ob-fingerprint-lead = Vergleichen Sie den Fingerabdruck mit dem auf der Seite des Hosters.
azworkspace-ob-fingerprint-wait = Fingerabdruck des Servers wird gelesen
azworkspace-ob-hostcheck-title = Server wird geprüft
azworkspace-ob-hostcheck-wait = Wartet auf Antwort des Servers
azworkspace-ob-install-title = Mailserver wird installiert
azworkspace-ob-install-lead = Dieses Fenster offen lassen.
azworkspace-ob-install-go = Jetzt installieren
azworkspace-ob-dns-title = DNS-Einträge hinzufügen
azworkspace-ob-dns-none = Geben Sie zuerst Ihre Domain ein.
azworkspace-ob-waiting-title = Warten auf DNS
azworkspace-ob-waiting-lead = Das dauert ein paar Minuten.
azworkspace-ob-waiting-tally = { $found } von { $all } DNS-Einträgen sind sichtbar.
azworkspace-ob-first-title = Erstes Postfach erstellen
azworkspace-ob-first-label = Adresse
azworkspace-ob-first-placeholder = anna
azworkspace-ob-done-title = E-Mail ist bereit
azworkspace-ob-done-text = Mail für { $domain } ist auf dem Server eingerichtet.
# Wer verwaltet Ihre Domain (Voreinstellungen)
azworkspace-choice-native-reason = Einrichtung in dieser App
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
azworkspace-facts-nothing = Keine Antwort zu { $domain }. Prüfen Sie Ihre Internetverbindung und die Schreibweise.
azworkspace-avail-taken = { $name } ist vergeben
azworkspace-avail-free = { $name } scheint frei zu sein. Verfügbarkeit und Preis bestätigt der Registrar.
azworkspace-avail-cannot-tell = Ob { $name } frei ist, ließ sich nicht prüfen. Sehen Sie beim Registrar nach.
azworkspace-avail-leaving = Die Registry meldet, dass dieser Name gesperrt ist oder bald gelöscht wird.
azworkspace-avail-no-service = Für diese Endung gibt es keine öffentliche Abfrage. Sehen Sie beim Registrar nach.
azworkspace-wait-ask-yours = { $domain } wurde { $year } registriert. Gehört diese Domain Ihnen?
azworkspace-wait-ask-yours-no-year = { $domain } ist schon länger registriert. Gehört diese Domain Ihnen?
azworkspace-wait-registered-no-dns = { $domain } ist registriert, hat aber noch keine Nameserver.
azworkspace-wait-not-yet = { $domain } ist noch nicht registriert.
azworkspace-wait-appeared-at = Die Domain liegt jetzt bei { $host }. Mit { $host } weitermachen?
azworkspace-wait-appeared-unknown = Ihre Domain nutzt jetzt die Nameserver { $servers }. Wir kennen diesen Anbieter nicht. Kopieren Sie die DNS-Einträge von Hand.
azworkspace-rdap-url-refused = Die Adresse des Registry-Dienstes muss mit https beginnen.
azworkspace-rdap-unreachable = Der Registry-Dienst ist nicht erreichbar.
azworkspace-rdap-rate-limited = Zu viele Anfragen an den Registry-Dienst. In { $seconds } Sekunden erneut versuchen.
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
azworkspace-upgrade-url-refused = Die Adresse der Liste neuer Versionen muss mit https beginnen.
azworkspace-upgrade-offline = Die Liste neuer Versionen ist nicht erreichbar. Angezeigt werden die zuletzt bekannten Versionen.
azworkspace-upgrade-unreadable = Die Liste neuer Versionen konnte nicht gelesen werden.
azworkspace-upgrade-rate-limited = Zu viele Abfragen der Liste neuer Versionen. Angezeigt werden die zuletzt bekannten Versionen.
azworkspace-upgrade-status = Die Liste neuer Versionen hat mit dem Status { $status } geantwortet.
azworkspace-upgrade-available = Stalwart { $installed } ist installiert. { $newest } ist verfügbar.
azworkspace-upgrade-current = Stalwart { $installed } ist installiert. Das ist die Version, die Azlin installiert.
azworkspace-upgrade-ahead = Stalwart { $installed } ist installiert. Das ist neuer als die Version, die Azlin installiert.
azworkspace-upgrade-newest-unknown = Stalwart { $installed } ist installiert. Die neueste Version ist noch nicht bekannt.
azworkspace-upgrade-installed-unknown = Die installierte Version von Stalwart ließ sich nicht lesen.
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
azworkspace-upgrade-updates-unknown = Die wartenden System-Updates ließen sich nicht lesen.
azworkspace-upgrade-program-unknown = Die Version von { $name } ließ sich nicht lesen.
azworkspace-upgrade-restart-unknown = Ob das System neu starten muss, ließ sich nicht lesen.
azworkspace-upgrade-cert-unknown = Das Zertifikat ließ sich nicht lesen.
azworkspace-upgrade-cert-own = Das Zertifikat ist nur vorläufig.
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
azworkspace-pick-picked = Azlin hat { $host } gewählt
azworkspace-pick-continue-with = Weiter mit { $host }
azworkspace-pick-native-next = Als Nächstes: Konto bei { $host } verbinden.
azworkspace-pick-rows-next = Als Nächstes: DNS-Einträge bei { $host } hinzufügen. Azlin prüft jeden.
azworkspace-pick-advanced-next = Als Nächstes: DNS-Einträge selbst hinzufügen. Azlin prüft jeden.
azworkspace-pick-show-lines = DNS-Einträge zeigen
azworkspace-pick-need-name = Kaufen Sie zuerst eine Domain. Azlin wartet hier darauf.
azworkspace-pick-need-wait = Azlin wartet auf Ihre Domain.
azworkspace-name-title = Neue Domain
azworkspace-name-field = Wunschdomain
azworkspace-name-placeholder = meine-post.org
azworkspace-name-check = Domain prüfen
azworkspace-name-empty = Zuerst einen Namen eingeben.
azworkspace-name-looks-free = Sieht frei aus
azworkspace-name-taken = Vergeben
azworkspace-name-cannot-tell = Unklar
azworkspace-name-buy-title = Woanders kaufen
azworkspace-name-copy = Domain kopieren
azworkspace-name-bought = Domain gekauft
azworkspace-name-back = Zurück zur Liste
azworkspace-wait-title = Warten auf { $name }
azworkspace-wait-look = Jetzt prüfen
azworkspace-wait-yes = Ja, sie gehört mir
azworkspace-wait-no = Nein, sie gehört mir nicht
# Die Einträge bei Cloudflare, geschrieben mit einem Schlüssel, den der Benutzer einfügt
azworkspace-cf-title = DNS-Einträge bei { $host } hinzufügen
azworkspace-cf-where = Bei Cloudflare: My Profile, API Tokens, Create Token, Vorlage „Edit zone DNS“, nur diese Domain.
azworkspace-cf-key = Cloudflare-Token
azworkspace-cf-token-shape = Das ist kein Token. Kopieren Sie es noch einmal von Cloudflare, ohne Leerzeichen.
azworkspace-cf-check = Zugang prüfen
azworkspace-cf-write = DNS-Einträge hinzufügen
azworkspace-cf-no-company = Der DNS-Anbieter von { $domain } ist nicht bekannt.
azworkspace-cf-need-check = Zuerst Zugang prüfen
azworkspace-cf-forget = Token entfernen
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
azworkspace-cf-held = Kommen beim Umstellen der Mail dazu: { $names }
azworkspace-move-mail-title = Ihre Mail läuft heute bei { $host }
azworkspace-move-text = Nach dem Umstellen kommt neue Mail auf Ihrem Server an.
azworkspace-move-go = Mail umstellen
azworkspace-move-needs-mailbox = Zuerst ein Postfach anlegen
azworkspace-move-needs-mailboxes = Noch nicht alle Adressen haben ein Postfach
azworkspace-move-no-mailbox = An { $domain } gibt es noch kein Postfach.
azworkspace-move-without = Noch ohne Postfach: { $addresses }
azworkspace-line-mail-elsewhere = Mail läuft noch bei { $host }
azworkspace-cf-replace-note = Die vorhandenen DNS-Einträge werden gelöscht.
azworkspace-busy-cf = Cloudflare wird kontaktiert
azworkspace-busy-company = { $host } wird kontaktiert

## Der Reiter Versionen der Server (nur lesen)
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
azworkspace-versions-not-looked = Noch nicht geprüft
azworkspace-versions-facts-failed = Die Versionen auf dem Server ließen sich nicht lesen.
azworkspace-versions-command = Auf dem Server ausführen:
azworkspace-versions-no-key = Dieser Server hat noch keinen Schlüssel.
azworkspace-busy-versions = Versionen werden gelesen

## Postfächer, Korrekturen und das Zertifikat
azworkspace-busy-mailbox = Postfach wird erstellt
azworkspace-busy-password = Neues Passwort wird erstellt
azworkspace-busy-fix = Server wird repariert
azworkspace-fix-not-here = Das lässt sich von hier aus nicht beheben.
azworkspace-fix-needs-key = Der Server braucht zuerst einen Schlüssel und einen bestätigten Fingerabdruck. Beides auf der Seite „Server“ hinzufügen.
azworkspace-fix-needs-domain = Zuerst eine Domain hinzufügen.
azworkspace-hostkey-server-gone = { $host } steht nicht mehr in der Liste der Server.
azworkspace-browser-not-open = Der Browser hat sich nicht geöffnet. Adresse: { $url }
azworkspace-fix-done-restart = Der Mailserver wurde neu gestartet.
azworkspace-fix-done-open-ports = Die Ports sind offen.
azworkspace-fix-done-certificate = Zertifikat angefordert. Das dauert ein bis zwei Minuten.
azworkspace-mailbox-needs-server = Ein Postfach braucht einen Server. Zuerst einen einrichten.
azworkspace-mailbox-no-password = Das Postfach von { $address } ist angelegt, aber der Server hat kein Passwort geschickt. Legen Sie das Postfach noch einmal an, um eines zu bekommen.
azworkspace-mailbox-made-log = Das Postfach von { $address } wurde angelegt.
azworkspace-mailbox-make = Postfach erstellen
azworkspace-mailbox-new-password = Neues Passwort
azworkspace-cert-title = Zertifikat
azworkspace-cert-wait-lines = Noch sind nicht alle DNS-Einträge sichtbar. Danach kommt das Zertifikat.
azworkspace-cert-asked = Der Server holt das Zertifikat. Das dauert ein bis zwei Minuten.
azworkspace-cert-get = Zertifikat holen
azworkspace-cert-look = Erneut prüfen
azworkspace-ob-waiting-needed = Die ersten DNS-Einträge sind noch nicht sichtbar.
azworkspace-ob-first-empty = Den Teil der Adresse vor dem @ eingeben.
azworkspace-ob-first-preview = Ihre Adresse: { $address }
azworkspace-ob-first-preview-other = Die Adresse wird { $address } sein. Die Person wird Mitglied.
azworkspace-ob-first-preview-owner = Die Adresse wird { $address } sein. Der Arbeitsbereich gehört Ihnen.
azworkspace-ob-first-preview-there = Die Adresse ist { $address }.
azworkspace-ob-first-password = Das Passwort wird nur einmal gezeigt.
azworkspace-ob-signin-title = Mit Mail-App anmelden
azworkspace-ob-signin-user = Benutzername
azworkspace-ob-signin-server = Mailserver
azworkspace-ob-signin-imap = Port für eingehende Mails (IMAP)
azworkspace-ob-signin-smtp = Port für ausgehende Mails (SMTP)
azworkspace-ob-signin-password = Passwort verloren? Legen Sie unter Mail ein neues an.

## Mail im Speicher sichern (der Reiter Abgleich unter Mail)
azworkspace-view-sync = Sicherung
azworkspace-busy-sync = Mail-Sicherung wird geprüft
azworkspace-busy-sync-write = Server wird aktualisiert
azworkspace-sync-saved = Regel auf dem Server gespeichert
azworkspace-sync-held-now = Löschen ist pausiert
azworkspace-sync-released-now = Löschen wird fortgesetzt
azworkspace-sync-needs-server = Die Mail-Sicherung braucht einen Server. Zuerst einen einrichten.
azworkspace-sync-log-empty = Das Protokoll ist leer.
azworkspace-sync-exported = Protokoll kopiert
azworkspace-sync-nothing = Noch kein Postfach zum Sichern
azworkspace-sync-nothing-note = Legen Sie zuerst unter Postfächer ein Postfach an.
azworkspace-sync-none-title = Noch nicht eingerichtet
azworkspace-sync-none-lead = Die E-Mails liegen nur auf dem Server. Speicher hinzufügen, um eine Kopie zu behalten.
azworkspace-sync-add-storage = Speicher hinzufügen
azworkspace-sync-not-looked = Noch nicht geprüft
azworkspace-sync-missing-title = Sicherungsprogramm fehlt auf dem Server
azworkspace-sync-idle-title = Schlüssel für den Speicher fehlt
azworkspace-sync-idle = Das Sicherungsprogramm startet, sobald der Server seinen Schlüssel für den Speicher hat.
azworkspace-sync-setting-title = E-Mails nach Sicherung vom Server löschen
azworkspace-sync-setting-lead = Der Server löscht eine Nachricht, sobald sie im Speicher liegt und geprüft ist. Mail-Apps (IMAP) zeigen nur, was noch auf dem Server liegt.
azworkspace-sync-wait-label = Vor dem Löschen warten
azworkspace-sync-delay-none = Nicht warten
azworkspace-sync-delay-hour = 1 Stunde
azworkspace-sync-delay-day = 24 Stunden
azworkspace-sync-delay-week = 7 Tage
azworkspace-sync-delay-month = 30 Tage
azworkspace-sync-held = Löschen ist pausiert
azworkspace-sync-go-on = Löschen fortsetzen
azworkspace-sync-stop = Löschen pausieren
azworkspace-sync-old-title = Alte E-Mails auf dem Server
azworkspace-sync-old-keep = Kopieren und behalten
azworkspace-sync-old-delete = Kopieren, dann löschen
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
azworkspace-sync-step-seen = auf dem Server gefunden
azworkspace-sync-step-sealed = für den Speicher verschlüsselt
azworkspace-sync-step-verified = im Speicher geprüft
azworkspace-sync-step-deleted = vom Server gelöscht
azworkspace-sync-step-kept = geprüft, auf dem Server behalten
azworkspace-sync-step-skipped = auf dem Server gelassen
azworkspace-sync-step-failed = konnte nicht kopiert werden
azworkspace-sync-code-storage-down = Speicher nicht erreichbar. Die Kopie läuft weiter, sobald er zurück ist.
azworkspace-sync-code-storage-denied = Der Speicher hat die Anmeldung des Servers abgelehnt.
azworkspace-sync-code-storage-other = Unter dieser Adresse antwortet ein anderer Speicher. Der Server sendet dorthin keine E-Mails.
azworkspace-sync-code-request = Die Dateianfrage nimmt von diesem Server keine E-Mails mehr an. Fügen Sie unter „Mail“ > „Sicherung“ eine neue Zeile ein.
azworkspace-sync-code-request-key = Der Server hat für dieselbe Dateianfrage einen anderen öffentlichen Schlüssel erhalten. Die Sicherung ist gestoppt, und es wird keine E-Mail gelöscht. Prüfen Sie, wer Zugang zum Server hat.
azworkspace-sync-code-map = Die Serverliste des Speichers passt nicht zu der von vorher. Es wird keine E-Mail gelöscht.
azworkspace-sync-code-storage-full = Der Speicher ist voll oder kann nicht beschrieben werden.
azworkspace-sync-code-clock = Die Uhr des Servers geht falsch, deshalb lehnt der Speicher den Server ab. Stellen Sie die Uhr richtig.
azworkspace-sync-code-credentials = Der Server hat keinen gültigen Schlüssel für den Speicher. Fügen Sie unter „Mail“ > „Sicherung“ eine neue Zeile ein.
azworkspace-sync-code-update = Azlin auf dem Server aktualisieren.
azworkspace-sync-code-disk = Die Platte des Servers ist fast voll. Die Kopie wartet.
azworkspace-sync-code-jmap-down = Der Mailserver hat dem Sicherungsprogramm nicht geantwortet.
azworkspace-sync-code-jmap-denied = Der Mailserver hat das Passwort eines Postfachs nicht angenommen. Legen Sie unter Postfächer ein neues Passwort an.
azworkspace-sync-code-waiting = Das Sicherungsprogramm wartet auf seine Regeln oder auf den Speicher.
azworkspace-sync-code-large = Eine Nachricht ist für den Speicher zu groß und bleibt auf dem Server.
azworkspace-sync-code-unproven = Der Speicher weist nicht nach, was er gespeichert hat. Stellen Sie den Bucket auf die Verschlüsselung SSE-S3 um.
azworkspace-sync-code-unsupported = Dieser Speicher kann eine Kopie nicht vor dem Überschreiben schützen. Verwenden Sie einen anderen Speicher.
azworkspace-sync-code-trust = Der Server kann seine Liste der gesperrten Zertifizierungsstellen nicht lesen und baut deshalb keine Verbindungen auf.
azworkspace-sync-code-stopped = Das Sicherungsprogramm läuft nicht.
azworkspace-sync-code-other = Das Sicherungsprogramm meldet { $code }.
# Der Signaturdienst für Domain-Connect-Links
azworkspace-dc-signer-url-refused = Die Adresse des Signaturdienstes muss mit https beginnen.
azworkspace-dc-signer-unreadable = Die Antwort des Signaturdienstes ließ sich nicht lesen.
azworkspace-dc-signer-status = Der Signaturdienst hat mit dem Status { $status } geantwortet.
azworkspace-dc-signer-refused = Der Signaturdienst hat diese Anfrage nicht signiert ({ $reason }).
azworkspace-dc-signer-busy = Zu viele Anfragen an den Signaturdienst. In { $seconds } Sekunden erneut versuchen.
azworkspace-dc-signer-failed = Der Signaturdienst kann gerade nicht signieren.

# Local files for the programs on the server
azworkspace-ssh-copy-unsupported = Diese Verbindung kann keine Dateien auf den Server kopieren.
azworkspace-ssh-orders-unsupported = Diese Verbindung kann dem Programm auf dem Server keine Aufträge senden.
azworkspace-orders-other-machine = { $host } ist kein Linux-Server mit x86-64- oder ARM-Prozessor.
azworkspace-orders-no-answer = { $host } hat nicht geantwortet. Sehen Sie auf dem Server nach, bevor Sie es erneut versuchen.
azworkspace-orders-not-copied = Das Programm wurde nicht auf { $host } kopiert (Code { $code }). Melden Sie sich dort als root an oder als Benutzer mit sudo ohne Passwort.
azworkspace-orders-other-owner = { $host } nimmt von diesem Computer keine Aufträge an.
azworkspace-orders-app-older = Das Programm auf { $host } ist neuer als diese App. Aktualisieren Sie zuerst die App.
azworkspace-orders-file-older = Das neueste Programm für { $host } ist älter als diese App. Versuchen Sie es nach der nächsten Version erneut.
azworkspace-orders-old-program = { $host } hat noch Version { $version } unseres Programms.
azworkspace-orders-set-back = { $server } läuft mit einer älteren Kopie der Festplatte. Änderungen nach dieser Kopie fehlen.
azworkspace-orders-busy = Auf { $host } läuft eine andere Änderung. Versuchen Sie es in einer Minute erneut.
azworkspace-orders-waiting = Eine Änderung auf { $host } ist noch nicht bestätigt. Versuchen Sie es in fünf Minuten erneut.
azworkspace-orders-no-room = Die Festplatte von { $host } ist voll.
azworkspace-orders-read-only = Die Festplatte von { $host } lässt sich nicht beschreiben.
azworkspace-orders-disk-failed = Die Festplatte von { $host } meldet einen Fehler. Der Anbieter des Servers muss sie prüfen.
azworkspace-orders-refused = { $host } hat es nicht ausgeführt. Nichts geändert. ({ $reason })
azworkspace-orders-half = { $host } hat nur einen Teil ausgeführt. ({ $reason })
azworkspace-orders-key-not-everywhere = Der neue Schlüssel öffnet nicht jedes Konto auf { $host }: { $names }
azworkspace-orders-key-stays = Der alte Schlüssel öffnet noch Konten auf { $host }: { $names }
azworkspace-orders-key-not-root = Die App meldet sich auf { $host } nicht als root an. Nichts geändert.
azworkspace-orders-key-options = Der Schlüssel dieses Computers hat auf { $host } eigene Regeln. Nichts geändert.
azworkspace-mail-not-stored = { $host } konnte das Passwort für die Mail-Sicherung nicht speichern. Es wurde kein Postfach angelegt. Führen Sie die Einrichtung des Servers noch einmal aus.
azworkspace-orders-only-owner = Das kann auf { $host } nur ein Inhaber.
azworkspace-orders-list-changed = Die Liste von { $host } wurde inzwischen geändert. Sehen Sie sie sich erneut an.
azworkspace-signers-unknown = { $name } ({ $role }) kann hier auch Aufträge geben. Schlüssel: { $key }
azworkspace-signers-take-out = Entfernen
azworkspace-signers-out = { $server } nimmt keine Aufträge von { $name } mehr an.
azworkspace-signers-last = Der letzte Auftrag kam von { $name }.
azworkspace-new-key-title = Neue Schlüssel
azworkspace-new-key-ask = Ihr früherer Computer kann sich noch bei Ihren Servern anmelden und ihnen Aufträge geben. Mit neuen Schlüsseln kann das nur noch dieser.
azworkspace-new-key-servers = Server: { $servers }
azworkspace-new-key-owner = { $name } kann den alten Schlüssel auch auf der Seite des Servers entfernen.
azworkspace-new-key-make = Schlüssel ersetzen
azworkspace-new-key-open = Diese Server nehmen noch Aufträge mit dem alten Schlüssel an:
azworkspace-new-key-not-yet = noch nicht erreicht
azworkspace-new-key-logins = Diese SSH-Schlüssel des früheren Computers öffnen Ihre Server noch:
azworkspace-new-key-logins-still = Die SSH-Schlüssel des früheren Computers öffnen noch: { $servers }
azworkspace-new-key-done = Ihr früherer Computer hat keinen Zugriff mehr auf Ihre Server.
azworkspace-new-key-line = Ihr früherer Computer hat noch Zugriff auf Ihre Server.
azworkspace-new-key-still = Der alte Signaturschlüssel gilt noch auf: { $servers }
azworkspace-new-key-look = Neue Schlüssel
azworkspace-new-key-full = Im Schlüsselbund ist kein Platz für einen weiteren alten Signaturschlüssel. Nichts geändert.
azworkspace-new-key-not-noted = Der Ordner des Workspace lässt sich nicht beschreiben: { $reason }
azworkspace-lock-no-keys = { $host } lässt niemanden nur mit einem Schlüssel hinein. Nichts geändert.
azworkspace-lock-no-nft = nftables wurde auf { $host } nicht installiert. Nichts geändert.
azworkspace-lock-by-hand = Die Firewall-Datei auf { $host } wurde von Hand geändert. Nichts geändert.
azworkspace-lock-back = { $host } hat wieder die alten Einstellungen.
azworkspace-lock-shut-out = Die App erhielt mit den neuen Einstellungen keine Antwort. { $host } nimmt innerhalb von fünf Minuten die alten zurück.
azworkspace-lock-stuck = { $host } konnte die alten Einstellungen nicht zurücknehmen. Der Server versucht es jede Minute erneut.
azworkspace-lock-ports-not-known = { $host } konnte nicht sagen, welche Programme erreichbar sind. Nichts geändert.
azworkspace-lock-button = Absichern
azworkspace-lock-title = Absichern
azworkspace-lock-bring = Möchten Sie das Programm azlin-root auf { $server } einrichten? Es läuft als root und nimmt nur Aufträge dieses Workspace an.
azworkspace-lock-looking = { $server } wird geprüft
azworkspace-lock-choose = Was bleibt auf { $server } offen?
azworkspace-lock-ssh = { $port }, SSH: immer offen
azworkspace-lock-usual-web = Websites
azworkspace-lock-usual-mail = Mail
azworkspace-lock-effect = Alle anderen Ports werden geschlossen. Anmelden geht nur noch mit Schlüssel. Sicherheitsupdates werden von selbst installiert.
azworkspace-lock-then-mail = Danach wird der Mailserver installiert, und seine Ports werden geöffnet.
azworkspace-lock-then-programs = Danach wird { $programs } installiert, und die Ports werden geöffnet.
azworkspace-lock-without = Trotzdem installieren
azworkspace-lock-other-firewall = Dort läuft auch { $name } und kann diese Ports geschlossen halten.
azworkspace-lock-yes = Absichern
azworkspace-lock-working = { $server } wird abgesichert. Das kann einige Minuten dauern.
azworkspace-lock-done = { $server } ist abgesichert. Offen: { $ports }
azworkspace-lock-done-no-updates = { $server } ist abgesichert. Offen: { $ports }. Sicherheitsupdates ließen sich nicht einschalten.
azworkspace-lock-opened = Offen auf { $server }: { $ports }
azworkspace-lock-opened-other = Offen auf { $server }: { $ports }. Dort läuft auch { $name } und kann sie geschlossen halten.
azworkspace-lock-opened-not-known = Offen auf { $server }: { $ports }. Ob eine andere Firewall sie geschlossen hält, ließ sich nicht prüfen.
azworkspace-lock-silent = Auf { $server } antwortet kein Programm an: { $ports }. Diese Ports bleiben geschlossen.
azworkspace-lock-still-shut = Diese Ports von { $server } sind vielleicht noch geschlossen: { $ports }
azworkspace-lock-gone = { $server } ist nicht mehr abgesichert.
azworkspace-lock-other-server = Die Adresse { $host } wurde inzwischen geändert oder entfernt. Sehen Sie sich den Server erneut an.
azworkspace-lock-state-open = Nicht abgesichert
azworkspace-lock-state-down = Abgesichert. Dieser Server nimmt noch Skripte an.
azworkspace-lock-state-orders = Abgesichert. Der Schlüssel dieses Computers führt hier keine Skripte aus.
azworkspace-lock-scripts-refuse = Skripte ablehnen
azworkspace-lock-scripts-allow = Skripte erlauben
azworkspace-lock-scripts-off = { $server } führt keine Skripte dieses Computers mehr aus.
azworkspace-lock-scripts-on = { $server } führt wieder Skripte dieses Computers aus.
azworkspace-orders-not-yet = { $host } nimmt noch keine signierten Aufträge an. Öffnen Sie den Server und wählen Sie Absichern.
azworkspace-orders-no-key = Auf diesem Computer fehlt der Schlüssel für Aufträge an die Server. Holen Sie ihn mit Ihrem Wiederherstellungscode zurück.
azworkspace-orders-no-program = Das Programm für den Server konnte nicht geladen werden: { $reason }
azworkspace-ssh-copy-failed = Die Datei konnte nicht nach { $host } kopiert werden.

# Die Mail-Einstellungen im Team-Laufwerk (für AzMail)
azworkspace-mail-settings-bad = Die Mail-Einstellungen für das Team-Laufwerk lassen sich nicht speichern: Das Feld { $field } ist nicht gültig.

# Die Ausnahme für einen Server (die Regel von azul-crypto)
azworkspace-rule-peer = Den Server nennen, für den der schwächere Schlüsselaustausch erlaubt ist.
azworkspace-rule-refused = Die Ausnahme konnte nicht angelegt werden ({ $code }).


# Follow-up lane: the Cloudflare Registrar (WS-22)
azworkspace-reg-account-invalid = Diese Cloudflare-Kontonummer ist nicht gültig.
azworkspace-reg-already = { $name } ist schon gekauft.
azworkspace-reg-answer-unreadable = Cloudflare hat eine Antwort geschickt, die Azlin nicht lesen kann.
azworkspace-reg-buy-button = { $name } für { $price } { $currency } kaufen
azworkspace-reg-confirm-mismatch = Das Angebot für { $name } hat sich geändert. Es wurde nichts gekauft. Prüfen Sie es noch einmal.
azworkspace-reg-confirm = Das belastet Ihr Cloudflare-Konto mit { $price } { $currency } für ein Jahr. Das lässt sich nicht rückgängig machen, und Cloudflare erstattet nichts zurück.
azworkspace-reg-confirm-premium = { $name } ist ein Premium-Name mit hohem Preis. Das belastet Ihr Cloudflare-Konto mit { $price } { $currency } für ein Jahr. Das lässt sich nicht rückgängig machen, und Cloudflare erstattet nichts zurück.
azworkspace-reg-expired = { $name } ist am { $date } abgelaufen. Verlängern Sie die Domain jetzt bei Cloudflare.
azworkspace-reg-expires-red = { $name } läuft am { $date } ab, in { $days } Tagen. Verlängern Sie die Domain bei Cloudflare.
azworkspace-reg-expires-yellow = { $name } läuft am { $date } ab. Verlängern Sie die Domain bei Cloudflare.
azworkspace-reg-journal-unreadable = Die Liste der Käufe lässt sich nicht lesen. Käufe bleiben gesperrt, bis Sie Ihr Cloudflare-Konto geprüft haben.
azworkspace-reg-journal-write = Die Liste der Käufe lässt sich nicht speichern. Es wurde nichts gekauft.
azworkspace-reg-name-invalid = „{ $name }“ ist kein gültiger Domainname.
azworkspace-reg-no-agreement = Nehmen Sie zuerst in Ihrem Cloudflare-Konto die Bedingungen von Cloudflare an. Es wurde nichts gekauft.
azworkspace-reg-no-contact = In Ihrem Cloudflare-Konto fehlt der Kontakt für den Inhaber der Domain. Tragen Sie ihn bei Cloudflare ein. Es wurde nichts gekauft.
azworkspace-reg-no-funds = Cloudflare meldet, dass das Geld nicht reicht. Es wurde nichts gekauft.
azworkspace-reg-no-payment = Ihr Cloudflare-Konto hat keine Zahlungsart. Tragen Sie bei Cloudflare eine ein. Es wurde nichts gekauft.
azworkspace-reg-no-price = Cloudflare hat keinen Preis für { $name } genannt. Es wurde nichts gekauft.
azworkspace-reg-pending = Ein Kauf von { $name } ist noch offen. Zuerst im Cloudflare-Konto nachsehen.
azworkspace-reg-poll-timeout = Cloudflare arbeitet noch an { $name }. Azlin prüft es beim nächsten Öffnen erneut.
azworkspace-reg-premium-off = { $name } ist ein Premium-Name, solche verkauft Azlin nicht. Kaufen Sie ihn auf der Website von Cloudflare.
azworkspace-reg-state-action = Für die Registrierung von { $name } fehlt noch ein Schritt in Ihrem Cloudflare-Konto.
azworkspace-reg-state-blocked = Cloudflare hat den Kauf von { $name } angehalten. Das Cloudflare-Konto öffnen.
azworkspace-reg-state-done = { $name } ist gekauft
azworkspace-reg-state-failed = Cloudflare konnte { $name } nicht registrieren ({ $code }): { $message }
azworkspace-reg-state-progress = Cloudflare registriert { $name }.
azworkspace-reg-state-unknown = Cloudflare kennt den Kauf von { $name } nicht.
azworkspace-reg-too-many = Höchstens { $max } Domains auf einmal prüfen.
azworkspace-reg-unknown = Wir wissen noch nicht, ob der Kauf von { $name } geklappt hat. Im Cloudflare-Konto nachsehen.
azworkspace-reg-verdict-buy = Verfügbar
azworkspace-reg-verdict-not-allowed = Nicht erlaubt
azworkspace-reg-verdict-not-api = Domains mit dieser Endung gibt es nur auf der Website von Cloudflare zu kaufen.
azworkspace-reg-verdict-not-supported = Cloudflare verkauft diese Endung nicht.
azworkspace-reg-verdict-premium = Premium, hoher Preis
azworkspace-reg-verdict-taken = Vergeben
azworkspace-reg-verdict-unknown = Unklar

# Follow-up lane: the Cloudflare Registrar (WS-22), the key
azworkspace-reg-token-denied = Cloudflare hat dieses Token zum Kaufen einer Domain nicht angenommen (Code { $code }). Es braucht die Berechtigung für den Registrar.

# Follow-up lane: move the DNS to Cloudflare (WS-24)
azworkspace-move-already-cloudflare = { $domain } nutzt schon das DNS von Cloudflare.
azworkspace-move-zone-elsewhere = { $domain } ist schon in einem anderen Cloudflare-Konto. Melden Sie sich dort an, oder entfernen Sie die Domain dort zuerst.
azworkspace-move-scan-after-switch = { $domain } nutzt schon die Nameserver von Cloudflare. Die alten DNS-Einträge lassen sich nicht mehr lesen. Fügen Sie stattdessen die alte Zonendatei ein.
azworkspace-move-scan-failed = Kein Server von { $domain } hat geantwortet. Die Verbindung prüfen und es noch einmal versuchen, oder die alte Zonendatei einfügen.
azworkspace-move-file-capped = Die Datei ist zu lang. Die App hat { $records } DNS-Einträge und { $kilobytes } KB gelesen. Teilen Sie sie und fügen Sie den Rest ein.
azworkspace-move-new-servers-unreachable = Die neuen Nameserver sind noch nicht zu finden. In ein paar Minuten erneut versuchen.
azworkspace-move-not-copied = { $count } DNS-Einträge sind noch nicht bei Cloudflare. Kopieren Sie sie zuerst.
azworkspace-move-session-write = Der Stand dieses Umzugs konnte nicht gespeichert werden.
azworkspace-move-session-unreadable = Der gespeicherte Stand dieses Umzugs lässt sich nicht lesen. Den Umzug neu beginnen. Bei Cloudflare geht nichts verloren.
azworkspace-move-cannot-redirect = Das ist eine Weiterleitung des alten Anbieters. Legen Sie sie bei Cloudflare als Weiterleitungsregel an.
azworkspace-move-cannot-dnssec = DNSSEC-Eintrag übersprungen (Cloudflare erzeugt seinen eigenen).
azworkspace-move-cannot-type = DNS-Einträge vom Typ { $type } kopiert die App nicht. Fügen Sie diesen bei Cloudflare von Hand hinzu.
azworkspace-move-cannot-directive = Die Zonendatei nutzt { $name }, das kann die App nicht lesen. Fügen Sie die DNS-Einträge direkt ein.
azworkspace-move-cannot-class = Cloudflare nimmt nur DNS-Einträge der Klasse IN an.
azworkspace-move-cannot-outside = Dieser Name gehört nicht zur Domain und wurde übersprungen.
azworkspace-move-cannot-badline = Diese Zeile ließ sich nicht lesen. In der alten Zonendatei prüfen.
azworkspace-move-cannot-unreadable = Die alten Nameserver haben hier einen SRV-Eintrag, den die App nicht lesen kann. Fügen Sie die alte Zonendatei ein, oder legen Sie ihn bei Cloudflare von Hand an.
azworkspace-move-cannot-refused = Cloudflare hat diesen DNS-Eintrag nicht angenommen. Fügen Sie ihn bei Cloudflare von Hand hinzu.
azworkspace-move-state-copied = Kopiert
azworkspace-move-state-to-copy = Noch zu kopieren
azworkspace-move-state-different = Bei Cloudflare anders
azworkspace-move-state-cannot = Lässt sich nicht kopieren
azworkspace-move-state-only-cloudflare = Nur bei Cloudflare
azworkspace-move-dnssec-off = DNSSEC ist aus
azworkspace-move-dnssec-on = DNSSEC ist an ({ $count } DS-Einträge). Schalten Sie es zuerst beim Registrar aus und warten Sie etwa einen Tag. Sonst funktioniert die Domain für viele nicht mehr.
azworkspace-move-dnssec-unknown = Die App konnte DNSSEC nicht prüfen. Prüfen Sie beim Registrar, dass es aus ist, bevor Sie die Nameserver ändern.
azworkspace-move-wait-old = Die Registry zeigt noch die alten Nameserver: { $servers }. Das kann Minuten dauern, oder ein bis zwei Tage.
azworkspace-move-wait-mixed = Die Registry zeigt alte und neue Nameserver: { $servers }. Die Änderung ist noch nicht abgeschlossen.
azworkspace-move-wait-other = Die Registry zeigt andere Nameserver als die alten und die von Cloudflare: { $servers }. Prüfen Sie die Nameserver, die Sie beim Registrar eingetragen haben.
azworkspace-move-wait-new = Die Registry zeigt die Nameserver von Cloudflare. Cloudflare hat die Domain noch nicht aktiviert.
azworkspace-move-wait-new-asked = Die Registry zeigt die Nameserver von Cloudflare. Cloudflare wurde um eine Prüfung gebeten und hat die Domain noch nicht aktiviert.
azworkspace-move-wait-active = Das DNS liegt jetzt bei Cloudflare.

# Follow-up lane: the upgrade of the mail server (WS-21)
azworkspace-upgrade-step-fetch = Neue Version übertragen
azworkspace-upgrade-step-copies = Mails und Einstellungen kopieren
azworkspace-upgrade-step-tests = Neue Version testen
azworkspace-upgrade-step-opens = Wieder Mails annehmen
azworkspace-upgrade-step-goes-back = Zur alten Version zurückkehren
azworkspace-upgrade-step-worse = Dieser Schritt ist fehlgeschlagen
azworkspace-upgrade-trouble-copy = Ihre Mails konnten nicht kopiert werden.
azworkspace-upgrade-trouble-put-back = Die Kopie Ihrer Mails konnte nicht zurückgespielt werden.
azworkspace-upgrade-trouble-service = Der Dienst des Mailservers konnte nicht geändert werden.
azworkspace-upgrade-trouble-firewall = Die Firewall konnte für den Test nicht geändert werden.
azworkspace-upgrade-trouble-start = Der Mailserver ist nicht gestartet.
azworkspace-upgrade-trouble-answer = Der Mailserver hat nicht geantwortet.
azworkspace-upgrade-still = Die Aktualisierung läuft auf dem Server noch. Sehen Sie später nach.
azworkspace-upgrade-differs-port = Der Mailserver antwortet nicht mehr auf Port { $port }.
azworkspace-upgrade-differs-domain = Die Domain { $domain } fehlt auf dem Mailserver.
azworkspace-upgrade-differs-key = Der Signaturschlüssel { $selector } fehlt oder hat sich geändert.
azworkspace-upgrade-stop = Der Mailserver ließ sich nicht stoppen.
azworkspace-upgrade-no-install = Die laufende Version des Mailservers ließ sich nicht ermitteln.
azworkspace-upgrade-same = Der Mailserver läuft schon mit { $version }.
azworkspace-upgrade-unhealthy = Der Mailserver arbeitet gerade nicht richtig. Das vor dem Upgrade beheben.
azworkspace-upgrade-marker-unreadable = Der gespeicherte Stand des unterbrochenen Upgrades lässt sich nicht lesen.
azworkspace-upgrade-done = Der Mailserver läuft jetzt mit { $release }.
azworkspace-upgrade-backup-kept = Die Sicherung liegt in { $backup }.
azworkspace-upgrade-rolled-back = Das Upgrade ist fehlgeschlagen. Die alte Version { $version } läuft wieder, mit den E-Mails wie vorher.
azworkspace-upgrade-kept-data = Die Daten des gescheiterten Versuchs liegen in { $kept }.
azworkspace-key-store-failed = Der Schlüssel { $name } ließ sich nicht lesen oder speichern. Versuchen Sie es erneut.
azworkspace-key-store-missing = Der Schlüssel { $name } ist nicht mehr auf diesem Computer. Fügen Sie ihn erneut hinzu.
azworkspace-ssh-agent-unavailable = Auf diesem Computer ist kein ssh-agent verfügbar; die App nutzt ihre eigene SSH-Verbindung.
azworkspace-ssh-key-paste-needs-store = Ein eingefügter Schlüssel wird im Schlüsselbund dieses Computers abgelegt. Das Einfügefeld der Schlüsselseite nutzen.
azworkspace-test-mail-ok = Eine Testmail an { $address } ist angekommen und wurde gelesen ({ $seconds } Sekunden).
azworkspace-test-mail-late = Der Server hat die Testmail an { $address } angenommen, sie kam aber innerhalb von { $seconds } Sekunden nicht an. In einer Minute erneut versuchen.
azworkspace-test-mail-not-sent = Der Server hat die Testmail an { $address } nicht angenommen.
azworkspace-test-mail-not-let-in = Der Mailserver hat das Passwort von { $address } nicht angenommen. Azlin hat keine Testmail gesendet.
azworkspace-test-mail-address-bad = { $address } lässt sich nicht für eine Testmail verwenden.
azworkspace-test-mail-running = Testmail wird gesendet. Das Ergebnis erscheint hier.

# Follow-up lane: other providers' DNS with a pasted key (WS-27)
azworkspace-prov-field-api-key = API-Schlüssel
azworkspace-prov-field-secret-key = Geheimer Schlüssel
azworkspace-prov-field-token = Zugriffstoken
azworkspace-prov-field-app-key = Application Key
azworkspace-prov-field-app-secret = Application Secret
azworkspace-prov-field-consumer-key = Consumer Key
azworkspace-prov-field-region = Region (eu, ca oder us)
azworkspace-prov-help-porkbun = Im { $provider }-Konto „API Access“ öffnen und einen Schlüssel erstellen. Dann den API-Zugriff für diese Domain einschalten.
azworkspace-prov-help-gandi = Im { $provider }-Konto ein Personal Access Token erstellen. Es muss DNS-Einträge sehen und ändern dürfen.
azworkspace-prov-help-hetzner = In der { $provider }-Console das Projekt öffnen, das die Domain enthält, und ein API-Token mit Lese- und Schreibrecht erstellen.
azworkspace-prov-help-godaddy = Im { $provider }-Entwicklerbereich ein Personal Access Token erstellen, das DNS-Einträge ändern darf.
azworkspace-prov-help-epik = Im { $provider }-Konto die API-Einstellungen öffnen und einen Schlüssel erstellen. Wenn { $provider } erlaubte Adressen verlangt, die Adresse dieses Computers eintragen.
azworkspace-prov-help-hostinger = Im { $provider }-Konto die API-Einstellungen öffnen und ein Token erstellen.
azworkspace-prov-help-ovh = Im { $provider }-Konto eine Anwendung und einen Consumer Key erstellen, der das DNS dieser Domain ändern darf.
azworkspace-prov-help-ionos = Im { $provider }-Entwicklerportal einen API-Schlüssel für den DNS-Dienst erstellen. Ihn unverändert einfügen, mit dem Punkt in der Mitte.
azworkspace-prov-hint-porkbun = Beide Schlüssel prüfen und ob der API-Zugriff für diese Domain bei { $provider } aktiviert ist.
azworkspace-prov-hint-gandi = Prüfen, ob das Token Lese- und Schreibrechte für DNS-Einträge hat.
azworkspace-prov-hint-hetzner = Prüfen, ob das Token zum Projekt dieser Domain gehört und Schreibrechte hat.
azworkspace-prov-hint-godaddy = Prüfen, ob das Token DNS-Einträge dieser Domain ändern darf.
azworkspace-prov-hint-epik = Den Schlüssel prüfen und ob die IP dieses Computers in den API-Einstellungen freigegeben ist.
azworkspace-prov-hint-hostinger = Prüfen, ob das Token noch gültig ist.
azworkspace-prov-hint-ovh = Alle Angaben prüfen und ob der Consumer Key das DNS dieser Domain ändern darf.
azworkspace-prov-hint-ionos = Den Schlüssel prüfen. Prüfen, ob der DNS-Dienst für das Konto eingeschaltet ist.
azworkspace-prov-key-denied = { $provider } hat den Schlüssel nicht angenommen.
azworkspace-prov-rate-limited = Zu viele Anfragen an { $provider }. In { $seconds } Sekunden erneut versuchen.
azworkspace-prov-error = { $provider } hat abgelehnt: { $message }
azworkspace-prov-unreachable = { $provider } ist nicht erreichbar. Die Verbindung prüfen.
azworkspace-prov-url-refused = Die Adresse von { $provider } muss mit https beginnen.
azworkspace-prov-no-zone = { $provider } führt { $domain } in diesem Konto nicht auf.
azworkspace-prov-too-many = Bei { $provider } sind { $count } Änderungen nötig. Die App schafft höchstens { $max } auf einmal.
azworkspace-prov-partial = { $done } von { $total } DNS-Einträgen wurden hinzugefügt, dann brach { $provider } ab ({ $why }). Erneut ausführen, um die übrigen hinzuzufügen.
azworkspace-prov-key-missing = Das Feld { $field } ist leer.
azworkspace-prov-key-invalid = Das Feld { $field } ist kein Schlüssel. Ihn noch einmal einfügen.
azworkspace-prov-keyring = Der Schlüssel ließ sich nicht im Schlüsselbund dieses Computers speichern.
azworkspace-prov-key-unreadable = Der gespeicherte Schlüssel für { $provider } kann nicht gelesen werden. Ihn noch einmal einfügen.
azworkspace-prov-name-refused = Ein DNS-Eintrag dieser Domain hat ein unzulässiges Zeichen im Namen.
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
azworkspace-people-you = Sie
azworkspace-people-your-address = Eigene Adresse hinzufügen
azworkspace-people-is-me = Als eigenen Eintrag festlegen
azworkspace-people-not-me = Konto von diesem Eintrag lösen
azworkspace-people-not-me-shared = In einem freigegebenen Arbeitsbereich behält jede Person ihr Konto.
azworkspace-groups-sheet-hand-over = Wem gehört dieser Arbeitsbereich?
azworkspace-hand-over-what = Dieser Arbeitsbereich wurde als { $name } freigegeben. Wählen Sie den richtigen Inhaber. { $name } kann 48 Stunden später entfernt werden.
azworkspace-hand-over-go = Zum Inhaber machen
azworkspace-owner-ask = In 48 Stunden entfernen
azworkspace-owner-waits = Ein Inhaber kann erst 48 Stunden nach der Ankündigung durch einen anderen Inhaber entfernt oder geändert werden.
azworkspace-owner-no-wait = Diese Person ist kein Inhaber des freigegebenen Arbeitsbereichs. Es gibt keine Wartezeit.
azworkspace-owner-goes-in = { $hours ->
    [one] { $name } kann in einer Stunde entfernt werden.
   *[other] { $name } kann in { $hours } Stunden entfernt werden.
}
azworkspace-owner-goes = { $name } kann jetzt entfernt werden.
azworkspace-owner-you-go-in = { $hours ->
    [one] Ein anderer Inhaber kann Sie in einer Stunde entfernen.
   *[other] Ein anderer Inhaber kann Sie in { $hours } Stunden entfernen.
}
azworkspace-owner-you-go = Ein anderer Inhaber kann Sie jetzt entfernen.
azworkspace-owner-stay = Nicht entfernen
azworkspace-owner-i-stay = Ich bleibe
azworkspace-owner-asked-you = { $by } möchte Sie als Inhaber entfernen. Das ist in { $hours } Stunden möglich. Wenn Sie nicht einverstanden sind, klicken Sie auf der Seite "Personen" auf "Ich bleibe".
azworkspace-owner-asked = { $by } möchte den Inhaber { $name } entfernen. Das ist in { $hours } Stunden möglich.
azworkspace-people-gone = Diese Person steht nicht mehr in der Liste.
azworkspace-people-no-groups = Keine Gruppe
azworkspace-people-role = Rolle
azworkspace-people-groups = Gruppen
azworkspace-people-none-open = Person wählen
azworkspace-people-may-do = Rechte der Rolle { $role }
azworkspace-people-role-ask = Die Rolle von { $name } auf { $role } ändern?
azworkspace-people-role-gains = Die Person darf dann: { $list }.
azworkspace-people-role-loses = Die Person darf dann nicht mehr: { $list }.
azworkspace-people-role-same = Die Rechte bleiben gleich
azworkspace-people-role-owner-warn = Ein Inhaber kann auch Ihre Rolle ändern und Sie entfernen.
azworkspace-people-role-confirm = Rolle ändern
azworkspace-people-role-cancel = Abbrechen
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
azworkspace-groups-over = Beendet seit { $date }
azworkspace-groups-held-out = Kein Zugriff, bis das Enddatum verschoben wird
azworkspace-project-ends-line = { $count ->
    [one] Endet am { $date }. Dann verliert 1 Person den Zugriff
   *[other] Endet am { $date }. Dann verlieren { $count } Personen den Zugriff
}
azworkspace-project-over-line = { $count ->
    [one] Beendet seit { $date }. 1 Person hat keinen Zugriff mehr
   *[other] Beendet seit { $date }. { $count } Personen haben keinen Zugriff mehr
}
azworkspace-groups-end-none = Kein Enddatum
azworkspace-groups-end-30 = In 30 Tagen
azworkspace-groups-end-90 = In 90 Tagen
azworkspace-groups-end-365 = In einem Jahr
azworkspace-groups-end-clear = Kein Enddatum
azworkspace-groups-new = Neue Gruppe
azworkspace-groups-none-yet = Noch keine Gruppe
azworkspace-groups-none-open = Gruppe wählen
azworkspace-groups-add-person = Person hinzufügen
azworkspace-groups-add-group = Untergruppe anlegen
azworkspace-groups-rename = Umbenennen
azworkspace-groups-move = Verschieben
azworkspace-groups-archive = Archivieren
azworkspace-groups-restore = Wiederherstellen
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
azworkspace-groups-held-back = ohne Wirkung
azworkspace-groups-stricter = strenger
azworkspace-groups-held-count = { $count } ohne Wirkung
azworkspace-groups-held-note = Eine Regel hier ist lockerer, als die Gruppe darüber erlaubt. Sie hat keine Wirkung.
azworkspace-groups-rules-edit = Regeln ändern
azworkspace-groups-rules-in = Regeln in { $group }
azworkspace-groups-rules-edit-info = Nicht gesetzt: Die Gruppe darüber entscheidet.
azworkspace-groups-everyone-info = Alle im Arbeitsbereich, die keine Gäste sind.
azworkspace-groups-rules-above = Gruppe darüber: { $value }
azworkspace-groups-rule-unset = Nicht gesetzt
azworkspace-groups-rule-looser = Lockerer, als die Gruppe darüber erlaubt. Das lässt sich nicht speichern.
azworkspace-groups-rules-clear = Regeln löschen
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
azworkspace-groups-add-none = Keine Treffer
azworkspace-groups-add-more = { $count } weitere. Tippen, um die Liste einzugrenzen.
azworkspace-groups-add-role = Rolle
azworkspace-groups-add-role-note = Nur ein Inhaber der Gruppe kann Admins und Inhaber bestimmen.
azworkspace-groups-until = Bis
azworkspace-groups-until-none = Kein Enddatum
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
    [one] Das Verschieben lockert eine Regel in der Gruppe.
   *[other] Das Verschieben lockert { $count } Regeln in der Gruppe.
}
azworkspace-groups-move-preview-line = { $group }: { $rule }
azworkspace-groups-move-preview-more = und { $count } weitere
azworkspace-groups-place-top = Oberste Ebene
azworkspace-groups-place-top-note = nur Admins des Arbeitsbereichs
azworkspace-groups-place-here = liegt jetzt hier
azworkspace-groups-place-itself = eine Gruppe passt nicht in sich selbst
azworkspace-groups-place-kind = nimmt diese Art nicht auf
azworkspace-groups-place-project = ein Projekt enthält keine Gruppe
azworkspace-groups-move-go = Verschieben
azworkspace-groups-pick-place = Wählen Sie zuerst ein Ziel.
azworkspace-groups-offboard-title = { $name } entfernen
azworkspace-groups-offboard-go = Person entfernen
azworkspace-groups-handover-to = { $group }: { $person } übernimmt.

## The runners (the settings of the company's runner machines)
azworkspace-limit-runners = Ein Arbeitsbereich kann höchstens { $max } Runner haben.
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
azworkspace-runners-state-ok = Keine Probleme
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
azworkspace-advanced-open = Erweitert
azworkspace-advanced-close = Erweitertes ausblenden
azworkspace-advanced-changed = { $count } geändert
azworkspace-runner-may = Angenommene Ausführungen
azworkspace-runner-builds = Builds
azworkspace-runner-tests = Tests
azworkspace-runner-heavy = Schwere Ausführungen von anderen Runnern
azworkspace-runner-heavy-by-size = Ab 4 Prozessoren und 8 GB eingeschaltet
azworkspace-runner-compute = Confidential Computing
azworkspace-runner-compute-idle = Nur im Leerlauf
azworkspace-runner-compute-no-hardware = Der Prozessor hat kein aktives AMD SEV-SNP oder Intel TDX.
azworkspace-runner-native = Native Ausführungen von anderen Runnern
azworkspace-runner-native-reads = Absender können lesen, was native Ausführungen desselben Repositorys dort kompiliert und geladen haben.
azworkspace-runner-native-off-there = Der Runner selbst lehnt noch ab: Führen Sie dort azci set native-from-members on aus.
azworkspace-runner-secrets = Geheimnisse für seine Ausführungen
azworkspace-runner-secrets-every = Alle, die in azci.json stehen und auf dem Runner freigegeben sind
azworkspace-runner-senders = Wer Ausführungen senden darf
azworkspace-runner-senders-every = Jeder Rechner des Netzwerks
azworkspace-runner-defaults = Standardwerte wiederherstellen
azworkspace-runner-is-default = Das sind die Standardwerte.
azworkspace-runner-nothing-new = Nichts geändert
azworkspace-runner-follows-defaults = Standardeinstellungen
azworkspace-runner-follows = Einstellungen: Version { $version }
azworkspace-runner-follows-since = Einstellungen: Version { $version } seit { $day }, { $clock }
azworkspace-runner-older = (Version { $version } ist noch nicht angekommen)
azworkspace-runner-not-reached = Nicht erreichbar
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
azworkspace-runner-gone = Dieser Runner ist nicht mehr im Netzwerk.
azworkspace-runner-no-network = Dieser Computer gehört zu keinem Runner-Netzwerk.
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
azworkspace-secrets-sheet-new = Neues Geheimnis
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
azworkspace-epik-confirm = Das bucht { $price } { $currency } vom Guthaben Ihres Epik-Kontos ab, für ein Jahr. Das lässt sich nicht rückgängig machen, und Epik erstattet nichts zurück.
azworkspace-epik-balance-low = { $name } kostet { $price } { $currency }, Ihr Epik-Konto hat aber nur { $balance } { $currency } Guthaben. Es wurde nichts gekauft. Laden Sie zuerst Ihr Epik-Konto auf.
azworkspace-epik-balance-unreadable = Azlin kann das Guthaben des Epik-Kontos nicht lesen. Es wurde nichts gekauft.
azworkspace-epik-premium-api = { $name } ist ein Premium-Name. Epik verkauft solche Namen nur auf der eigenen Website.
azworkspace-epik-pending = Ein Kauf von { $name } läuft noch. Zuerst im Epik-Konto nachsehen.
azworkspace-epik-unknown = Wir wissen noch nicht, ob der Kauf von { $name } geklappt hat. Im Epik-Konto nachsehen.
azworkspace-epik-refused = Epik hat die Bestellung für { $name } abgelehnt: { $message } Es wurde nichts gekauft.
azworkspace-epik-state-progress = Epik registriert { $name }.
azworkspace-epik-state-failed = Epik konnte { $name } nicht registrieren: { $message }
azworkspace-epik-state-unknown = Epik hat keinen klaren Stand zu { $name } gemeldet. Sehen Sie in Ihrem Epik-Konto nach.
azworkspace-epik-answer-unreadable = Epik hat eine Antwort geschickt, die Azlin nicht lesen kann.
azworkspace-epik-poll-timeout = Epik arbeitet noch an { $name }. Azlin prüft es beim nächsten Öffnen erneut.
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
azworkspace-cfsign-random-failed = Die Anmeldung wurde nicht gestartet: Dieser Computer lieferte keine sichere Zufallszahl.
azworkspace-cfsign-redirect = Anmeldung fehlgeschlagen: Die Antwort von Cloudflare kam nicht bei Azlin an.
azworkspace-cfsign-denied = Anmeldung bei Cloudflare abgelehnt.
azworkspace-cfsign-error = Cloudflare hat die Anmeldung gestoppt: { $reason }
azworkspace-cfsign-state = Anmeldung fehlgeschlagen: Die Antwort gehört zu einer anderen Anmeldung. Erneut versuchen.
azworkspace-cfsign-no-code = Anmeldung fehlgeschlagen: Cloudflare hat keinen Code geschickt.
azworkspace-cfsign-code-refused = Cloudflare hat die Anmeldung nicht angenommen. Noch einmal versuchen.
azworkspace-cfsign-unreachable = Azlin erreicht Cloudflare nicht. Die Verbindung prüfen und es noch einmal versuchen.
azworkspace-cfsign-answer-unreadable = Cloudflare hat eine Antwort geschickt, die Azlin nicht lesen kann.
azworkspace-cfsign-not-signed-in = Nicht bei Cloudflare angemeldet.
azworkspace-cfsign-expired = Die Anmeldung bei Cloudflare ist abgelaufen. Neu anmelden.
azworkspace-cfsign-no-refresh = Diese Anmeldung bei Cloudflare endet, wenn Sie die App schließen.
azworkspace-cfsign-keyring = Die Anmeldung ließ sich nicht im Schlüsselbund speichern.
azworkspace-cfsign-stored-unreadable = Die gespeicherte Anmeldung bei Cloudflare ist nicht lesbar. Neu anmelden.
azworkspace-cfsign-revoke-failed = Die Anmeldung bei Cloudflare ließ sich nicht beenden. Erneut versuchen oder Azlin im Cloudflare-Konto entfernen.

# A server that an earlier version ordered (its list, its token, its delete), and the address of a server
azworkspace-vm-delete-confirm = Damit wird der Server { $name } ({ $address }) bei { $provider } gelöscht. Alles darauf geht verloren und lässt sich nicht wiederherstellen.
azworkspace-vm-delete-no-server = Azlin hat für { $name } keinen Server zum Löschen.
azworkspace-vm-delete-not-ours = { $name } steht nicht in der Liste der bestellten Server. Azlin löscht ihn nicht.
azworkspace-vm-err-account-step = In Ihrem Konto bei { $provider } fehlt noch etwas, zum Beispiel eine Zahlungsart oder eine Prüfung. Öffnen Sie dort Ihr Konto.
azworkspace-vm-err-duplicate = { $provider } hat diesen Namen oder Schlüssel schon: { $message }
azworkspace-vm-err-invalid = { $provider } hat die Anfrage nicht angenommen (Status { $status }): { $message }
azworkspace-vm-err-not-found = { $provider } hat diesen Server oder Schlüssel nicht gefunden.
azworkspace-vm-err-other = { $provider } hat mit Status { $status } geantwortet: { $message }
azworkspace-vm-err-permission = Mit dem gespeicherten Token lassen sich keine Server löschen. Löschen Sie den Server bei { $provider }, und bestätigen Sie es dann hier.
azworkspace-vm-err-quota = Das Konto bei { $provider } hat eine Grenze erreicht: { $message }
azworkspace-vm-err-rate = Zu viele Anfragen an { $provider }. In { $seconds } Sekunden erneut versuchen.
azworkspace-vm-err-server = { $provider } meldet einen internen Fehler (Status { $status }). Ob die Anfrage ausgeführt wurde, ist nicht bekannt.
azworkspace-vm-err-token = { $provider } nimmt das gespeicherte Token nicht an. Löschen Sie den Server bei { $provider }, und bestätigen Sie es dann hier.
azworkspace-vm-err-unavailable = { $provider } kann das jetzt nicht: { $message }
azworkspace-vm-id-bad = Ungültige Server-ID; wurde nicht verwendet.
azworkspace-vm-ip-not-address = „{ $text }“ ist keine IP-Adresse. Nur die Zahlen einfügen, zum Beispiel 203.0.113.10.
azworkspace-vm-ip-private = { $address } ist keine öffentliche Adresse ({ $kind }). Die öffentliche Adresse vom Anbieter einfügen.
azworkspace-vm-ip-too-long = Eine Adresse hat höchstens { $max } Zeichen.
azworkspace-vm-journal-unreadable = Die Liste der bestellten Server lässt sich nicht lesen. Sehen Sie im Konto beim Anbieter nach, was dort läuft.
azworkspace-vm-journal-write = Die Liste der bestellten Server lässt sich nicht speichern.
azworkspace-vm-ptr-fix-panel = Öffnen Sie bei { $provider } die Netzwerk-Einstellungen des Servers und tragen Sie den Namen Ihres Mailservers als Reverse-DNS ein.
azworkspace-vm-ptr-fix-record = Fügen Sie zuerst den A-Eintrag Ihres Mailservers hinzu. Dann setzt Azlin das Reverse-DNS.
azworkspace-vm-ptr-fix-rename = Geben Sie dem Server bei { $provider } genau den Namen Ihres Mailservers. { $provider } nutzt ihn als Reverse-DNS.
azworkspace-vm-rdns-name-bad = Das ist kein gültiger Hostname für Reverse-DNS.
azworkspace-vm-token-keyring = Das Token für { $provider } im Schlüsselbund dieses Computers ließ sich nicht lesen oder entfernen.
azworkspace-vm-token-shape = Ungültiges Token: Keine Leerzeichen erlaubt, höchstens { $max } Zeichen.
azworkspace-vm-unreachable = { $provider } ist nicht erreichbar. Die Verbindung prüfen.
azworkspace-vm-url-refused = Die Adresse von { $provider } muss mit https beginnen.

# Port 25 facts of the providers, the ticket text, the lights and the provider list of "Add server"
azworkspace-vm-ask-account-age = Zuerst ein Monat Laufzeit.
azworkspace-vm-ask-domains = Die Domainnamen, von denen die Mail gesendet wird.
azworkspace-vm-ask-identity = Ein Identitätsnachweis.
azworkspace-vm-ask-name = Vor- und Nachname.
azworkspace-vm-ask-paid-invoice = Die erste Rechnung, bezahlt.
azworkspace-vm-ask-payment = Ein Nachweis der Zahlungsart.
azworkspace-vm-ask-reverse-dns = Reverse-DNS, das zum Namen des Mailservers passt.
azworkspace-vm-ask-spf-dkim-dmarc = SPF, DKIM und DMARC sind für die Domain eingerichtet.
azworkspace-vm-ask-use-case = Verwendungszweck des Mailservers
azworkspace-vm-ask-volume = Geschätztes E-Mail-Aufkommen.
azworkspace-vm-chan-in-smtp = Eingehende Mail (Port 25)
azworkspace-vm-chan-in-ssh = Eingehendes SSH (Port 22)
azworkspace-vm-chan-in-web = Eingehender Webverkehr (Ports 80 und 443)
azworkspace-vm-chan-out-465 = Mail an ein Relay (Port 465)
azworkspace-vm-chan-out-587 = Mail an ein Relay (Port 587)
azworkspace-vm-chan-out-https = Ausgehendes HTTPS (Port 443)
azworkspace-vm-chan-out-smtp = Ausgehende Mail (Port 25)
azworkspace-vm-light-closed = Geschlossen
azworkspace-vm-light-closed-at-first = Auf Anfrage
azworkspace-vm-light-covers-mail-in = Eingehender Port 25 und die Web-Ports für den Namen des Mailservers.
azworkspace-vm-light-covers-mail-out = Ausgehender Port 25. Ein Relay nutzt Port 587 oder 465.
azworkspace-vm-light-covers-pages-in = Eingehende Web-Ports 80 und 443.
azworkspace-vm-light-covers-pages-out = Ausgehendes HTTPS
azworkspace-vm-light-covers-runner-in = Eingehendes SSH
azworkspace-vm-light-covers-runner-out = Ausgehendes HTTPS, zum Code-Host und zu den Registries.
azworkspace-vm-light-inbound = Eingehend
azworkspace-vm-light-not-known = Unbekannt
azworkspace-vm-light-open = Offen
azworkspace-vm-light-outbound = Ausgehend
azworkspace-vm-light-source-both = Einige Verbindungen wurden am { $day } mit einem Ihrer Server geprüft. Der Rest sind Angaben von { $provider }.
azworkspace-vm-light-source-measured = Am { $day } mit einem Ihrer Server geprüft.
azworkspace-vm-light-source-provider = Angabe auf den Seiten von { $provider }, gelesen am { $day }.
azworkspace-vm-light-unverified = Nicht alle Angaben hier sind durch eine Seite von { $provider } belegt. Einzelne können falsch sein.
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
azworkspace-vm-role-pages = Websites
azworkspace-vm-role-runner = Build-Runner
azworkspace-vm-ticket-domain-bad = Kein gültiger Domainname für den Mailversand.
azworkspace-vm-ticket-name-cut = Der Name wurde auf { $max } Zeichen gekürzt.
azworkspace-vm-ticket-need-name = { $provider } verlangt in der Anfrage den Vor- und Nachnamen. Zuerst eintragen.
azworkspace-vm-ticket-none = { $provider } nimmt dafür keine schriftliche Anfrage an. Die Seite nutzen, die der Anbieter nennt.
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
azworkspace-vm-ask-spf = Ein SPF-Eintrag für die Domain.
# Ausgehende E-Mails über ein Relay (WS-29)
azworkspace-relay-plain-truth = Ein Relay sieht jede Nachricht, die Sie senden, und kostet Geld. Es braucht ein eigenes Konto und hat eigene Regeln für neue Absender.
azworkspace-relay-setup-invalid = Die Einstellungen für das Relay sind nicht gültig: { $field }.
azworkspace-relay-too-many = Höchstens { $max } Relays lassen sich einrichten.
azworkspace-relay-settings-unreadable = Die Relay-Einstellungen ließen sich nicht lesen. Es wurde nichts geändert.
azworkspace-relay-secret-invalid = Der Schlüssel oder das Passwort für das Relay ist leer, zu lang oder enthält einen Zeilenumbruch. Es noch einmal einfügen.
azworkspace-relay-keyring = Der Schlüssel für das Relay ließ sich nicht im Schlüsselbund dieses Computers speichern.
azworkspace-relay-secret-unreadable = Der gespeicherte Schlüssel für das Relay lässt sich nicht lesen. Ihn noch einmal einfügen.
azworkspace-relay-check-rdns-not-needed = Der Reverse-DNS-Name des Servers spielt hier keine Rolle: { $host } sendet die Mails über eigene Adressen.
azworkspace-relay-check-spf-ok = Der SPF-Eintrag nennt { $name }: { $include }.
azworkspace-relay-check-spf-missing = Der SPF-Eintrag nennt { $name } noch nicht. { $include } hinzufügen, damit andere Mailserver Ihre E-Mails annehmen.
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
azworkspace-relay-probe-ready = { $host } hat auf Port { $port } mit einer verschlüsselten Verbindung geantwortet und die Anmeldung angenommen.
azworkspace-relay-probe-blocked = Der Server erreicht { $host } auf Port { $port } nicht. Vielleicht sperrt Ihr Hoster diesen Port. Port 2525 oder 465 versuchen, oder das Relay nach einem anderen Port fragen.
azworkspace-relay-probe-not-smtp = Bei { $host } auf Port { $port } antwortet etwas, aber es ist kein Mailserver. Host und Port prüfen.
azworkspace-relay-probe-no-tls = { $host } bietet auf Port { $port } keine verschlüsselte Verbindung an. Azlin sendet Zugangsdaten nie unverschlüsselt. Einen anderen Port versuchen.
azworkspace-relay-probe-tls-failed = Die verschlüsselte Verbindung zu { $host } auf Port { $port } ist fehlgeschlagen, oder das Zertifikat ist ungültig. Azlin sendet dorthin nichts.
azworkspace-relay-probe-wrong-password = { $host } hat die Anmeldung abgelehnt. Den Benutzernamen prüfen und den Schlüssel oder das Passwort noch einmal einfügen.
azworkspace-relay-probe-try-later = { $host } ist gerade ausgelastet. In einigen Minuten noch einmal versuchen.
azworkspace-relay-probe-no-login = { $host } bietet auf Port { $port } keine Anmeldung an. Den Port prüfen.
azworkspace-relay-probe-unclear = Azlin konnte die Antwort von { $host } nicht lesen. Noch einmal versuchen.
azworkspace-relay-reply-delay = Das Relay verzögert die E-Mail (Code { $code }). Es versucht es von selbst noch einmal. Neue Absender werden anfangs oft gebremst.
azworkspace-relay-reply-login = Das Relay nimmt die Anmeldung nicht an (Code { $code }). Den Schlüssel oder das Passwort noch einmal einfügen.
azworkspace-relay-reply-sender = Das Relay akzeptiert diesen Absender noch nicht (Code { $code }). Zuerst die Domain oder Adresse beim Relay bestätigen.
azworkspace-relay-reply-refused = Das Relay hat eine Nachricht abgelehnt (Code { $code }). Diesen Code auf der Website des Relays nachschlagen.
azworkspace-relay-reply-unknown = Das Relay hat mit Code { $code } geantwortet. Azlin kennt diese Antwort nicht.
azworkspace-rep-dnsbl-terms = Die kostenlosen Sperrlisten sind für geringe Nutzung gedacht. Ein Unternehmen, das viele E-Mails sendet, braucht womöglich den bezahlten Dienst einer Liste.
azworkspace-rep-dnsbl-listed = { $list } listet { $subject } (Antwort { $code }). Manche Mailserver lehnen E-Mails deshalb ab. Die Ursache auf der Seite der Liste prüfen, das Problem beheben und danach die Austragung beantragen.
azworkspace-rep-dnsbl-refused = { $list } hat die Abfrage abgelehnt, weil sie über einen großen öffentlichen DNS-Server kam oder zu häufig war. Das heißt nicht, dass der Server auf der Liste steht.
azworkspace-rep-dnsbl-clear = Der Server steht auf keiner der { $count } Sperrlisten.
azworkspace-rep-dnsbl-clear-some = { $count } Sperrlisten geprüft, der Server steht auf keiner davon.
azworkspace-rep-dnsbl-unclear = { $lists } ließ sich nicht abfragen. Ob der Server dort steht, ist nicht bekannt. Später erneut versuchen.
azworkspace-rep-dmarc-none-yet = Noch keine DMARC-Berichte vorhanden. Große Anbieter senden täglich Berichte, sobald E-Mails an sie gehen.
azworkspace-rep-dmarc-good = { $percent } % von { $messages } E-Mails haben DMARC bestanden, in { $reports } Berichten.
azworkspace-rep-dmarc-some-fail = Nur { $percent } % von { $messages } E-Mails haben DMARC bestanden, in { $reports } Berichten. Die Absender, die durchfallen, stehen unten.
azworkspace-rep-dmarc-own-fails = { $failed } von { $messages } E-Mails des Servers { $ip } haben DMARC nicht bestanden. Prüfen, ob DKIM die E-Mails signiert und ob SPF den Server nennt.
azworkspace-rep-dmarc-other-fails = { $failed } von { $messages } E-Mails von { $ip } haben DMARC nicht bestanden. Diese Adresse ist nicht der Server. Es kann eine Weiterleitung sein oder jemand, der unter Ihrer Domain sendet.
azworkspace-rep-dmarc-ok = DMARC ist bei { $name } gesetzt. Die Richtlinie ist { $policy }.
azworkspace-rep-dmarc-ok-none = DMARC ist für { $name } auf p=none (nur Beobachtung) gesetzt. Nach einigen Wochen sauberer Berichte lässt sich auf p=quarantine umstellen.
azworkspace-rep-dmarc-missing = Bei { $name } gibt es keinen DMARC-Eintrag. Große Anbieter vertrauen einer Domain mehr, wenn sie einen hat. Die DNS-Einträge unter Domains hinzufügen.
azworkspace-rep-dmarc-wrong = Der DMARC-Eintrag bei { $name } ist nicht der, den Azlin erstellt hat. Er lautet: { $found }
azworkspace-rep-rdns-relay = Nicht nötig: Die E-Mails laufen über das Relay, daher spielt der Reverse-DNS-Name dieses Servers keine Rolle.
azworkspace-rep-rdns-ok = Das Reverse-DNS von { $ip } ist { $host }, und { $host } zeigt auf { $ip }.
azworkspace-rep-rdns-other-name = Das Reverse-DNS von { $ip } ist { $host }, der Mailserver heißt aber { $wanted }. Bitten Sie Ihren Hoster, es auf { $wanted } zu ändern.
azworkspace-rep-rdns-not-confirmed = Das Reverse-DNS von { $ip } ist { $names }, das nicht auf { $ip } zurückzeigt. Bitten Sie Ihren Hoster, es auf { $wanted } zu setzen.
azworkspace-rep-rdns-missing = Die Adresse { $ip } hat keinen Reverse-DNS-Eintrag. Viele Anbieter lehnen E-Mails eines solchen Servers ab. Den Hoster bitten, Reverse-DNS auf { $wanted } zu setzen.
azworkspace-rep-rdns-unknown = Reverse-DNS für { $ip } ließ sich nicht abfragen. Versuchen Sie es später erneut.
azworkspace-rep-dns-unknown = { $name } ließ sich im DNS nicht abfragen. Später erneut versuchen.
azworkspace-rep-spf-ok = SPF ist bei { $name } gesetzt.
azworkspace-rep-spf-missing = Bei { $name } gibt es keinen SPF-Eintrag. Ohne ihn sortieren viele Anbieter die E-Mails als Spam aus. Die DNS-Einträge unter Domains hinzufügen.
azworkspace-rep-spf-wrong = Der SPF-Eintrag bei { $name } lautet anders: { $found } E-Mails des Servers werden damit vielleicht abgelehnt. Der richtige Eintrag steht unter Domains.
azworkspace-rep-dkim-ok = DKIM ist bei { $name } gesetzt.
azworkspace-rep-dkim-missing = Der DKIM-Schlüssel steht bei { $name } nicht im DNS, deshalb kann kein Anbieter die Signatur Ihrer E-Mails prüfen. Die DNS-Einträge unter Domains hinzufügen.
azworkspace-rep-dkim-wrong = Der DKIM-Schlüssel bei { $name } ist nicht der, den der Server erstellt hat: { $found } E-Mails bestehen die Prüfung womöglich nicht.
azworkspace-rep-tls-relay = Die Verbindung zum Relay ist verschlüsselt.
azworkspace-rep-tls-plain = { $percent } % der letzten { $mails } E-Mails gingen unverschlüsselt hinaus, weil der andere Server keine Verschlüsselung anbot.
azworkspace-rep-tls-ok = { $percent } % der letzten { $mails } E-Mails wurden verschlüsselt gesendet.
azworkspace-rep-delivery-early = Bisher ist das Ergebnis von { $mails } E-Mails bekannt. Für eine Quote sind mindestens { $needed } nötig.
azworkspace-rep-delivery-ok = Die Zustellung läuft: { $bounced } % von { $mails } E-Mails kamen zurück, { $deferred } % wurden verzögert.
azworkspace-rep-delivery-bounces = Zu viele E-Mails kommen zurück: Andere Server haben { $bounced } % von { $mails } endgültig abgelehnt. Prüfen Sie die Empfängeradressen und die Ergebnisse oben.
azworkspace-rep-delivery-some-bounces = Einige E-Mails kommen zurück: { $bounced } % von { $mails }. Ein paar falsche Adressen sind normal. Werden es mehr, sehen Sie sich die Ergebnisse oben an.
azworkspace-rep-delivery-deferred = Empfängerserver verzögern { $deferred } % der Zustellversuche vorübergehend. Neue Server werden anfangs oft gedrosselt. Einige Tage lang weniger senden.
azworkspace-rep-delivery-not-known = Das Mail-Protokoll des Servers ließ sich nicht lesen. Wie viele E-Mails zurückkommen, ist nicht bekannt.
azworkspace-rep-reports-not-known = Die DMARC-Berichte auf dem Server ließen sich nicht lesen.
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
azworkspace-pages-limit-pages = Ein Arbeitsbereich kann höchstens { $max } Websites haben.
azworkspace-pages-limit-vms = Eine Website kann höchstens { $max } Server nutzen.
azworkspace-pages-file-empty = Die Website-Datei wählen.
azworkspace-pages-file-too-long = Der Dateiname darf höchstens { $max } Zeichen lang sein.
azworkspace-pages-file-not-sdt = Die Datei muss auf .sdt enden.
azworkspace-pages-file-name = Nur den Dateinamen ohne Ordnerpfad eingeben.
azworkspace-pages-file-exists = Die Datei { $file } ist schon eine Website.
azworkspace-pages-name-empty = Der Website einen Namen geben.
azworkspace-pages-name-exists = Eine Website namens { $name } steht schon in der Liste.
azworkspace-pages-mode-link = Freigabe-Link
azworkspace-pages-mode-proxy = Eigene Server
azworkspace-pages-mode-cleared-proxy = Adresse und Server der Website wurden entfernt. Eine Website mit Freigabe-Link hat keine.
azworkspace-pages-mode-cleared-link = Der Freigabe-Link der Website wurde entfernt. Eine Website auf eigenen Servern hat ihre eigene Adresse.
azworkspace-pages-address-empty = Die Adresse der Website eingeben.
azworkspace-pages-address-invalid = { $name } ist keine gültige Webadresse. Einen Namen wie www.example.org nehmen.
azworkspace-pages-address-exists = Die Adresse { $name } gehört zu einer anderen Website.
azworkspace-pages-address-needs-proxy = Nur eine Website auf eigenen Servern hat eine Adresse. Andere Websites werden mit dem Freigabe-Link geöffnet.
azworkspace-pages-vm-needs-proxy = Eine Website mit Freigabe-Link hat keine Server.
azworkspace-pages-vm-not-a-vm = Dieser Server ist nicht für Websites eingerichtet.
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
azworkspace-pages-no-older = Es gibt keine ältere Version.
azworkspace-pages-state-no-link = Noch kein Freigabe-Link
azworkspace-pages-state-link-ok = Online über Freigabe-Link
azworkspace-pages-state-no-address = Noch keine Adresse
azworkspace-pages-state-no-vm = Noch kein Server
azworkspace-pages-state-vm-down = { $vm } antwortet nicht
azworkspace-pages-state-vm-quiet = Zustand von { $vm } unklar
azworkspace-pages-state-cert-ended = Zertifikat abgelaufen
azworkspace-pages-state-cert-soon = { $days ->
    [0] Das Zertifikat läuft heute ab
    [one] Das Zertifikat läuft morgen ab
   *[other] Das Zertifikat läuft in { $days } Tagen ab
}
azworkspace-pages-state-no-version = Noch keine Version
azworkspace-pages-state-proxy-ok = Online
azworkspace-pages-vm-reporting = Online
azworkspace-pages-vm-no-report = Seit 2 Minuten keine Meldung
azworkspace-pages-vm-state-ok = Online
azworkspace-pages-vm-state-unknown = Noch keine Meldung
azworkspace-pages-clear-text = { $vm } kann den Inhalt dieser Website lesen.
azworkspace-pages-clear-text-many = Diese Server können den Inhalt dieser Website lesen: { $vms }.
azworkspace-pages-heal = { $count ->
    [one] Ein Eintrag der Website-Liste passte nicht mehr und wurde berichtigt.
   *[other] { $count } Einträge der Website-Liste passten nicht mehr und wurden berichtigt.
}

# Pages: the section, its tabs, the page, the sheets.
azworkspace-section-pages = Websites
azworkspace-view-pages = Websites
azworkspace-view-links = Freigabe-Links
azworkspace-view-requests = Anfragen
# Die Anfragen: Personen senden dem Admin eine Seite
azworkspace-busy-requests = Anfragen werden gesucht
azworkspace-busy-requests-read = Website wird geprüft
azworkspace-busy-requests-approve = Website wird veröffentlicht
azworkspace-busy-requests-refuse = Antwort wird gesendet
azworkspace-requests-place = Gemeinsames Laufwerk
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
azworkspace-requests-ask-again = Vor dem Veröffentlichen fragen
azworkspace-requests-did-ask-again = { $host }: Spätere Versionen brauchen wieder Ihre Freigabe.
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
azworkspace-requests-nothing-new = Keine neuen Rechte
azworkspace-requests-ends = Gültig bis { $date }
azworkspace-requests-other-owner = { $host } hat jetzt eine Website von { $name }.
azworkspace-requests-unknown-live = { $host } hat schon eine Website, Version { $version }, die dieser Computer nicht kennt. Ihre Freigabe ersetzt sie.
azworkspace-requests-unasked = Es ist nicht bekannt, welche Website jetzt unter diesen Adressen liegt.
azworkspace-requests-takes-over = Die Website bekommt die Dateien und Geheimnisse, die auf den Servern für diese Adresse gespeichert sind.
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
azworkspace-requests-later = Spätere Versionen ohne neue Rechte gehen ebenfalls live
azworkspace-requests-despite = Trotzdem freigeben
azworkspace-requests-approve = Freigeben
azworkspace-requests-refuse-open = Ablehnen ...
azworkspace-requests-refuse = Ablehnen
azworkspace-requests-reason = Grund
azworkspace-requests-reason-placeholder = Preisliste veraltet
azworkspace-requests-back = Zurück
azworkspace-requests-followed = { $host }: Version { $version } brauchte keine neuen Rechte und ist live.
azworkspace-requests-did-approve = { $host }: Version { $version } ist freigegeben und auf den Servern.
azworkspace-requests-did-no-server = { $host }: Version { $version } ist freigegeben. Noch liefert kein Server sie aus.
azworkspace-requests-did-missed = { $host }: Version { $version } ist freigegeben. Nicht erreicht: { $missed }
azworkspace-requests-did-unsure = { $host }: Version { $version } ist freigegeben. Keine Antwort von { $unsure }. Die Liste der Server zeigt, ob es angekommen ist.
azworkspace-requests-did-missed-and-unsure = { $host }: Version { $version } ist freigegeben. Nicht erreicht: { $missed }. Keine Antwort von { $unsure }. Die Liste der Server zeigt, ob es angekommen ist.
azworkspace-requests-did-refuse = { $host }: Version { $version } ist abgelehnt.
azworkspace-requests-did-unsaid = { $host }: Version { $version } ist beantwortet, die Antwort liegt aber noch nicht im Laufwerk. Sie wird bei der nächsten Prüfung gesendet.
azworkspace-requests-no-server = Noch liefert kein Server { $host } aus.
azworkspace-requests-old-server = Ein Server hat ein älteres azproxy ohne Freigaben. Aktualisieren Sie ihn, und wählen Sie dann „Veröffentlichen“.
azworkspace-requests-err-off = Es ist kein Ordner festgelegt.
azworkspace-requests-err-name = Geben Sie Ihren Namen ein
azworkspace-requests-err-reason = Geben Sie einen Grund ein
azworkspace-requests-err-compare = Vergleichen Sie zuerst den Code mit dem Absender.
azworkspace-requests-err-out = Der Absender wurde entfernt oder hat das Gerät verloren. Wählen Sie zuerst „Trotzdem freigeben“.
azworkspace-requests-err-out-place = Der Absender von { $host } wurde entfernt oder hat das Gerät verloren. Die Version kommt nicht auf die Server.
azworkspace-requests-err-more = Öffnen Sie zuerst die ganze Liste.
azworkspace-requests-lost = Die Kopie der freigegebenen Version { $version } ist nicht lesbar, deshalb sind neue Rechte nicht markiert.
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
azworkspace-requests-err-other = Die Anfrage ließ sich nicht bearbeiten: { $why }
azworkspace-asks-hosts = Adressen
azworkspace-asks-app = App-Dienst
azworkspace-asks-secrets = Geheimnisse
azworkspace-asks-storage = Speicher
azworkspace-asks-databases = Datenbank
azworkspace-asks-statements = Datenbankanweisungen
azworkspace-asks-outgoing = Ausgehende Hosts
azworkspace-asks-php-browser = Das PHP der Website läuft im Browser, und Besucher können den Code lesen
azworkspace-asks-function = Serverfunktion { $name } für { $who }: { $code } ({ $rest })
azworkspace-asks-function-in = bekommt { $list }
azworkspace-asks-function-set = der Server setzt { $list }
azworkspace-asks-function-out = gibt { $list } zurück
azworkspace-asks-function-most = bis zu { $list }
azworkspace-asks-who-anyone = alle
azworkspace-asks-who-user = angemeldete Besucher
azworkspace-asks-mail-self = den Besucher
azworkspace-asks-out-server = Die Serverfunktion { $name } erreicht: { $host }
azworkspace-asks-out-app = Die App erreicht: { $host }
azworkspace-asks-out-line = Über den Server erreichbar: { $host } ({ $kind }), für { $who }
azworkspace-asks-out-mail = Sendet Mails an { $to }, bis zu { $visitor } je Besucher und { $site } für die Website
azworkspace-asks-exposed = Offen für andere
azworkspace-asks-closed = Geschlossen
azworkspace-asks-closed-sign-in = Nur angemeldete Besucher erreichen { $path }
azworkspace-asks-closed-deny = Niemand erreicht { $path }
azworkspace-asks-closed-preview = Nur ein Vorschau-Link erreicht { $path }
azworkspace-asks-closed-limit = Grenze für { $path }: { $visitor } je Adresse, { $site } für die Website
azworkspace-asks-any-host = alle Hosts
azworkspace-asks-program = { $name } { $version }, { $digest }
azworkspace-asks-database-dialect = SQL-Dialekt: { $name }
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
azworkspace-asks-database-text = { $name }: Die App sendet eigenes SQL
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
azworkspace-pages-empty = Noch keine Website
azworkspace-pages-beside = Auch auf Ihren Servern
azworkspace-pages-visit = Website öffnen
azworkspace-networks-apps-alone = In { $count } Netzwerken, deshalb laufen seine Apps nur auf diesem Server
azworkspace-pages-none-open = Website wählen
azworkspace-pages-served-by-link = Über Freigabe-Link
azworkspace-pages-no-address-short = Noch keine Adresse
azworkspace-pages-detail-mode = Hosting
azworkspace-pages-address-title = Adresse
azworkspace-pages-address-none = Noch keine Adresse
azworkspace-pages-address-set = Adresse festlegen
azworkspace-pages-address-change = Adresse ändern
azworkspace-pages-vms-title = Server
azworkspace-pages-vms-none = Noch kein Server für Websites
azworkspace-pages-dns-title = DNS-Einträge für { $zone }
azworkspace-pages-dns-title-none = DNS-Einträge
azworkspace-pages-dns-none = Legen Sie zuerst eine Adresse fest und wählen Sie einen Server.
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
azworkspace-pages-version-live = Live
azworkspace-pages-versions-roll-back = Version wiederherstellen
azworkspace-pages-versions-all = Alle Versionen
azworkspace-pages-make-live = Live schalten
azworkspace-pages-rename = Umbenennen
azworkspace-pages-pause = Pausieren
azworkspace-pages-go-on = Fortsetzen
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
azworkspace-pages-pick-vms = Server
azworkspace-pages-add-go = Website hinzufügen
azworkspace-pages-rename-go = Umbenennen
azworkspace-pages-address-go = Adresse speichern
azworkspace-pages-remove-title = { $name } entfernen?
azworkspace-pages-remove-lead = Entfernt die Website aus der Liste. Die Datei bleibt im Ordner.
azworkspace-pages-remove-go = Website entfernen
azworkspace-pages-address-old = { $host } antwortet weiter auf Ihren Servern. Zum Beenden im Terminal ausführen: { $command }
azworkspace-pages-remove-lead-served = Nimmt { $host } von Ihren Servern und aus der Liste. Die Adresse antwortet dann nicht mehr. Die Datei bleibt im Ordner.
azworkspace-pages-remove-offline = Offline nehmen
azworkspace-pages-remove-list = Nur aus der Liste entfernen
azworkspace-pages-remove-list-note = Nur aus der Liste entfernen: Ihre Server zeigen die Website weiter an, und ein neues Datenbank-Passwort erreicht sie nicht.
azworkspace-pages-vm-add = Server hinzufügen
azworkspace-pages-vm-version = Version { $version }
azworkspace-pages-links-empty = Noch keine geteilte Website.
## Mail: Versand, Port 25 und das Ticket (ws_port25.rs, port25_ticket.rs)
azworkspace-view-sending = Versand
azworkspace-busy-port25 = Port 25 des Servers wird geprüft
azworkspace-busy-port25-key = Gespeicherter Schlüssel wird gesucht
azworkspace-busy-port25-send = Ticket wird gesendet
azworkspace-port25-title = Kann dieser Server E-Mails senden?
azworkspace-port25-not-looked = Noch nicht geprüft
azworkspace-port25-which = Wo läuft der Server?
azworkspace-port25-asks = Der Anbieter verlangt:
azworkspace-port25-unconfirmed = Ein Teil davon ist auf der Seite des Anbieters nicht bestätigt. Dort prüfen.
azworkspace-port25-open-support = Support-Seite von { $provider } öffnen
azworkspace-port25-ticket-title = Text des Tickets
azworkspace-port25-ticket-english = Das Ticket ist auf Englisch.
azworkspace-port25-send-for-me = Ticket senden
azworkspace-port25-purpose = Verwendungszweck (auf Englisch)
azworkspace-port25-purpose-placeholder = Small business mail server
azworkspace-port25-contact = Vor- und Nachname
azworkspace-port25-contact-placeholder = Ada Lovelace
azworkspace-port25-volume = E-Mails pro Tag
azworkspace-port25-volume-placeholder = 200
azworkspace-port25-filed = Als gesendet markieren
azworkspace-port25-not-filed = Als nicht gesendet markieren
azworkspace-port25-waiting = Ticket { $ago } gesendet. Azlin prüft Port 25 alle vier Stunden.
azworkspace-port25-gave-up = Ticket { $ago } gesendet, und Port 25 ist noch gesperrt. Fragen Sie beim Anbieter nach, oder senden Sie die E-Mails über ein Relay.
azworkspace-port25-sent-no-number = Die App hat { $ago } ein Ticket gesendet. Der Anbieter hat keine Ticketnummer genannt.
azworkspace-port25-sent-number = Die App hat Ticket { $id } { $ago } gesendet.
azworkspace-port25-filed-now = Azlin prüft Port 25 in vier Stunden erneut.
azworkspace-port25-copied = Ticket kopiert
azworkspace-port25-no-ticket = Für diesen Anbieter gibt es keinen Ticket-Text.
azworkspace-port25-needs-server = Fügen Sie zuerst einen Mailserver hinzu.
azworkspace-port25-needs-domain = Fügen Sie zuerst eine Domain hinzu.
azworkspace-port25-not-saved = Ihre Angaben auf dieser Seite ließen sich nicht speichern. Azlin fragt beim nächsten Mal erneut danach.
azworkspace-port25-line-shut = Der Server kann E-Mails empfangen, aber noch nicht senden. Den Reiter Versand öffnen.
azworkspace-port25-line-waiting = Der Server kann noch nicht senden. Das Ticket ist gesendet, und Azlin prüft Port 25 alle vier Stunden.
azworkspace-port25-line-gave-up = Der Server kann immer noch keine E-Mails senden. Das Ticket wurde vor 30 Tagen gesendet.
azworkspace-port25-send-title = Ticket senden
azworkspace-port25-send-heading = Ticket an { $provider } senden
azworkspace-port25-preview-intro = Azlin sendet das an { $provider }.
azworkspace-port25-key-from-ticket = Es nutzt den Schlüssel, der für Tickets gespeichert wurde.
azworkspace-port25-key-from-servers = Es nutzt den Schlüssel, der zum Bestellen von Servern gespeichert wurde.
azworkspace-port25-key-scope = Nötige Berechtigung: { $scope }
azworkspace-port25-key-wider = Das ist mehr, als Azlin sonst braucht. Erstellen Sie einen Schlüssel nur dafür, oder nutzen Sie die Support-Seite.
azworkspace-port25-send-again-warning = Sie haben diesem Anbieter schon ein Ticket gesendet. Wenn Sie jetzt senden, entsteht ein zweites.
azworkspace-port25-send-now = Jetzt senden
azworkspace-port25-send-another = Weiteres Ticket senden
azworkspace-port25-other-key = Anderen Schlüssel nutzen
azworkspace-port25-forget-key = Schlüssel entfernen
azworkspace-port25-send-done = Das Ticket ist gesendet. Seine Nummer ist { $id }.
azworkspace-port25-send-done-no-number = Das Ticket ist gesendet. Der Anbieter hat keine Ticketnummer genannt.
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
azworkspace-port25-key-unreadable = Der für { $provider } gespeicherte Schlüssel lässt sich nicht lesen. Entfernen Sie ihn und fügen Sie den Schlüssel neu ein.
azworkspace-port25-key-wrong = Dieser Schlüssel passt nicht zu { $provider }. Das Ticket wurde nicht gesendet.
azworkspace-port25-send-none = { $provider } nimmt von hier keine Tickets an. Kopieren Sie den Text und senden Sie ihn auf der Support-Seite.
azworkspace-port25-send-cut-subject = Der Betreff wurde auf { $max } Zeichen gekürzt.
azworkspace-port25-send-cut-text = Der Text wurde auf { $max } Zeichen gekürzt.
azworkspace-port25-send-refused = Die Adresse von { $provider } muss mit https beginnen. Das Ticket wurde nicht gesendet.
azworkspace-port25-send-not-sent = Azlin konnte { $provider } nicht erreichen. Das Ticket wurde nicht gesendet.
azworkspace-port25-send-lost = Von { $provider } kam keine Antwort, das Ticket kann aber angekommen sein. Sehen Sie bei { $provider } in Ihren Tickets nach, bevor Sie es erneut senden.
azworkspace-port25-send-err-key = { $provider } hat den Schlüssel nicht angenommen (Status { $status }). Den Schlüssel prüfen und neu einfügen.
azworkspace-port25-send-err-permission = Dieser Schlüssel darf bei { $provider } keine Tickets öffnen (Status { $status }). Er braucht diese Berechtigung: { $scope }
azworkspace-port25-send-err-rate = Zu viele Anfragen an { $provider }. In { $seconds } Sekunden erneut versuchen.
azworkspace-port25-send-err-maybe = { $provider } meldet einen internen Fehler (Status { $status }), das Ticket kann aber angekommen sein. Sehen Sie bei { $provider } in Ihren Tickets nach, bevor Sie es erneut senden.
azworkspace-port25-send-err-other = { $provider } hat das Ticket nicht angenommen (Status { $status }): { $message }

## Add server: the providers, the steps on their pages, the address, the check (ws_vm_page.rs)

azworkspace-server-rent-button = Server mieten
azworkspace-vmp-step-vendor-label = Anbieter
azworkspace-vmp-step-server-label = Server
azworkspace-vmp-step-address-label = Adresse
azworkspace-vmp-step-check-label = Prüfung
azworkspace-vmp-step-tasks-label = Aufgaben
azworkspace-vmp-sign-in = Erste Anmeldung
azworkspace-vmp-sign-in-password = Passwort
azworkspace-vmp-sign-in-key = Schlüssel
azworkspace-vmp-log-in = Anmelden
azworkspace-vmp-password-empty = Zuerst das Passwort des Servers eingeben.
azworkspace-vmp-next-button = Weiter
azworkspace-vmp-done-button = Fertig
azworkspace-vmp-choose-vendor = Öffnen Sie zuerst einen Anbieter, oder verbinden Sie einen vorhandenen Server.
azworkspace-vmp-compare-first = Vergleichen Sie zuerst den Fingerabdruck.
azworkspace-vmp-own-title = Vorhandener Server
azworkspace-vmp-own-button = Server verbinden
azworkspace-vmp-own-key-put = Tragen Sie diesen Schlüssel auf dem Server als Zeile in ~/.ssh/authorized_keys ein.
azworkspace-vmp-role-label = Zweck
azworkspace-vmp-sort-label = Sortieren nach
azworkspace-vendor-sort-price = Preis
azworkspace-vendor-sort-name = Name
azworkspace-vendor-sort-network = Offene Ports
azworkspace-vendor-sort-mail = Mailversand
azworkspace-vendor-mail-at-once = Versendet Mails ab dem ersten Tag
azworkspace-vendor-mail-by-switch = Versendet Mails, sobald Sie es dort freigeben
azworkspace-vendor-mail-on-request = Versendet Mails nach einer Anfrage beim Support
azworkspace-vendor-mail-after-month = Versendet im ersten Monat keine Mails
azworkspace-vendor-mail-not-known = Nicht bekannt, ob Mails versendet werden
azworkspace-vendor-mail-never = Versendet keine Mails
azworkspace-vendor-you-pay = Sie bestellen und bezahlen auf der Seite des Anbieters, mit Ihrem eigenen Konto dort.
azworkspace-vendor-read-on = Von den Seiten der Anbieter, gelesen am { $day }.
azworkspace-vendor-open = { $vendor } öffnen
azworkspace-vendor-price = { $price } pro Monat
azworkspace-vendor-size = { $plan }: { $cpus } CPU, { $memory } GB Arbeitsspeicher, { $disk } GB Festplatte
azworkspace-vendor-tax-added = zuzüglich Steuer
azworkspace-vendor-tax-included = inklusive { $percent } % Steuer
azworkspace-vendor-tax-not-said = Steuer nicht angegeben
azworkspace-vendor-term = mindestens { $months } Monate
azworkspace-vendor-countries = { $count } Länder
azworkspace-vendor-key-title = Öffentlicher Schlüssel
azworkspace-vendor-key-info = Mit diesem Schlüssel meldet sich Azlin ohne Passwort am Server an. Die private Hälfte liegt im Schlüsselbund dieses Computers.
azworkspace-vendor-key-wait = Schlüssel wird erstellt
azworkspace-vendor-mails-password = { $vendor } schickt Ihnen das Root-Passwort per E-Mail.
azworkspace-vmp-server-gone = Dieser Server steht nicht mehr in der Liste.
azworkspace-vmp-token-removed = Von diesem Computer entfernt: das Token für { $providers }, gespeichert zum Bestellen von Servern. Es gilt, bis Sie es beim Anbieter löschen.
azworkspace-vmp-tokens-kept = Die Liste der bestellten Server lässt sich nicht lesen. Die Token zum Bestellen von Servern bleiben auf diesem Computer.
azworkspace-vmp-orders-info = Eine frühere Version von Azlin hat diese Server bestellt. Sie kosten Geld, bis sie beim Anbieter gelöscht sind.
azworkspace-vm-end-by-hand = Azlin kann { $name } nicht selbst löschen. Löschen Sie den Server bei { $provider }, und bestätigen Sie es dann hier.

# What a person does on the page of a provider, with the names the page has
azworkspace-vendor-order = Drücken Sie dann „{ $button }“.
azworkspace-vendor-plan = Wählen Sie den Tarif { $plan }.
azworkspace-vendor-both = Wählen Sie einen Standort, { $system } und { $plan }.
azworkspace-vendor-buyvm-1 = Wählen Sie in der Liste einen Standort. Drücken Sie dann bei { $plan } „{ $button }“.
azworkspace-vendor-buyvm-2 = Wählen Sie { $system } als System.
azworkspace-vendor-buyvm-3 = Wenn die Bestellung nach einem SSH-Schlüssel fragt, fügen Sie den Schlüssel unten ein. Sonst notieren Sie das Root-Passwort.
azworkspace-vendor-digitalocean-1 = Wählen Sie eine Region. Öffnen Sie unter „Choose an image“ den Reiter „OS“ und wählen Sie { $system }.
azworkspace-vendor-digitalocean-3 = Öffnen Sie unter „Authentication“ den Reiter „SSH Keys“, drücken Sie „Add SSH Key“ und fügen Sie den Schlüssel unten ein.
azworkspace-vendor-hetzner-1 = Öffnen Sie Ihr Projekt, dann „Servers“, und drücken Sie „Add server“.
azworkspace-vendor-linode-2 = Drücken Sie „Add an SSH Key“ und fügen Sie den Schlüssel unten ein.
azworkspace-vendor-netcup-1 = Wählen Sie { $plan } und drücken Sie „{ $button }“.
azworkspace-vendor-netcup-2 = { $vendor } schickt Ihnen die Adresse und das Root-Passwort per E-Mail. Der Server kommt mit { $system }.
azworkspace-vendor-vultr-1 = Wählen Sie „Shared CPU“, einen Standort und den Tarif { $plan }. Drücken Sie dann „Configure“.
azworkspace-vendor-vultr-2 = Wählen Sie unter „Operating System“ { $system }.
azworkspace-vendor-vultr-3 = Fügen Sie unter „SSH Keys“ den Schlüssel unten hinzu und wählen Sie ihn aus.

# The countries a server can stand in
azworkspace-country-at = Österreich
azworkspace-country-au = Australien
azworkspace-country-br = Brasilien
azworkspace-country-ca = Kanada
azworkspace-country-ch = Schweiz
azworkspace-country-cl = Chile
azworkspace-country-de = Deutschland
azworkspace-country-es = Spanien
azworkspace-country-fi = Finnland
azworkspace-country-fr = Frankreich
azworkspace-country-gb = Vereinigtes Königreich
azworkspace-country-id = Indonesien
azworkspace-country-il = Israel
azworkspace-country-in = Indien
azworkspace-country-it = Italien
azworkspace-country-jp = Japan
azworkspace-country-kr = Südkorea
azworkspace-country-mx = Mexiko
azworkspace-country-nl = Niederlande
azworkspace-country-pl = Polen
azworkspace-country-se = Schweden
azworkspace-country-sg = Singapur
azworkspace-country-us = USA
azworkspace-country-za = Südafrika

# The lights of a provider, and the servers that an earlier version ordered

azworkspace-vmp-light-help = Was bedeutet diese Ampel?
azworkspace-vmp-light-title = Bedeutung dieser Ampel
azworkspace-vmp-light-none = Noch keine Angaben zu diesem Anbieter
azworkspace-vmp-light-unsure = (nicht sicher)
azworkspace-vmp-price-month = { $price } { $currency } pro Monat
azworkspace-vmp-orders-title = Früher bestellte Server
azworkspace-vmp-state-sent = Gesendet
azworkspace-vmp-state-pending = Wird erstellt
azworkspace-vmp-state-unknown = Keine Antwort
azworkspace-vmp-state-ready = Bereit
azworkspace-vmp-state-failed = Abgelehnt
azworkspace-vmp-state-dismissed = Geschlossen
azworkspace-vmp-state-deleting = Wird gelöscht
azworkspace-vmp-state-deleted = Gelöscht
azworkspace-vmp-end = Server löschen
azworkspace-vmp-ending = Server wird gelöscht
azworkspace-vmp-busy-end = Server wird gelöscht
azworkspace-vmp-end-none = Diesen Server gibt es nicht mehr.
azworkspace-vmp-end-on-it = Auf diesem Server
azworkspace-vmp-end-price = Er kostet { $price } { $currency } im Monat. { $provider } kann den angefangenen Monat noch berechnen.
azworkspace-vmp-end-type = Geben Sie zur Bestätigung { $name } ein.
azworkspace-vmp-end-name = Name des Servers
azworkspace-vmp-end-name-placeholder = Name eingeben
azworkspace-vmp-end-go = Server löschen
azworkspace-vmp-end-console = { $provider } öffnen
azworkspace-vmp-end-gone = Als gelöscht markieren
azworkspace-vmp-end-not-allowed = Nur Administratoren des Arbeitsbereichs können Server löschen.
azworkspace-vm-end-mismatch = { $name } hat sich geändert, während dieses Fenster offen war. Es wurde nichts gelöscht. Öffnen Sie das Fenster noch einmal.
azworkspace-vm-end-not-known = Mit dem gespeicherten Token findet { $provider } keinen Server { $name }. Er kann in einem anderen Projekt oder Konto liegen und weiter Geld kosten. Sehen Sie bei { $provider } nach.
azworkspace-vmp-ended = { $name } ist gelöscht. { $provider } berechnet ihn nicht mehr.
azworkspace-vmp-end-failed = { $provider } hat { $name } nicht gelöscht: { $why } Versuchen Sie es noch einmal.
azworkspace-vm-on-mail = { $count ->
    [one] E-Mail für { $domains }, ein Postfach
   *[other] E-Mail für { $domains }, { $count } Postfächer
}
azworkspace-vm-on-pages = Nur dieser Server liefert { $pages } aus
azworkspace-vm-on-pages-shared = Andere Server liefern { $pages } weiter aus
azworkspace-vm-leftover = { $name } zeigt noch auf { $address }, die Adresse eines gelöschten Servers. Wer diese Adresse als Nächster bekommt, erhält, was an den Namen geht. Löschen Sie den DNS-Eintrag.
azworkspace-vm-on-runner = Führt Builds und Tests aus
azworkspace-vm-ended-names = Der Server ist gelöscht. Die DNS-Einträge dieser Namen zeigen noch auf ihn: { $names }. Ändern Sie sie dort, wo Ihre Domain verwaltet wird.
azworkspace-vmp-no-key = Azlin hat noch keinen Schlüssel für diesen Server. Gehen Sie einen Schritt zurück, um ihn zu erstellen.
azworkspace-vmp-not-allowed = Nur Administratoren des Arbeitsbereichs können Server hinzufügen.
azworkspace-vmp-address-empty = Zuerst die Adresse des Servers einfügen.
azworkspace-vmp-busy-key = Schlüssel wird vorbereitet
azworkspace-vmp-busy-look = Serverliste wird gelesen

## Mail: ausgehende E-Mails über ein Relay und der Ruf des Servers (ws_mail_relay.rs, ws_mail_reputation.rs)

# Mail: das Relay einer Domain ("Ausgehende E-Mails"), im Tab Senden
azworkspace-relay-title = Ausgehende E-Mails von { $domain }
azworkspace-relay-direct = Der Server sendet die E-Mails dieser Domain direkt.
azworkspace-relay-setup = Relay einrichten
azworkspace-relay-through = Die E-Mails dieser Domain gehen über { $name }: { $host }, Port { $port }.
azworkspace-relay-copy-include = { $include } kopieren
azworkspace-relay-include-copied = Kopiert. Fügen Sie es in den SPF-Eintrag der Domain ein.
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
azworkspace-relay-not-saved = Das Relay ist eingeschaltet, aber Azlin konnte die Einstellung nicht im Ordner des Arbeitsbereichs speichern.
azworkspace-relay-secret-missing = Der Schlüssel des Relays von { $domain } ist nicht im Schlüsselbund dieses Computers. Wählen Sie „Relay ändern“, und fügen Sie ihn neu ein.
azworkspace-relay-pick-first = Zuerst ein Relay wählen.
azworkspace-relay-sheet-title = Relay einrichten
azworkspace-relay-form-heading = Relay für { $domain }
azworkspace-relay-steps = Registrieren Sie sich beim Relay und fügen Sie die Zugangsdaten hier ein.
azworkspace-relay-which = Welches Relay?
azworkspace-relay-own = Mein eigenes Relay
azworkspace-relay-get-own = Fragen Sie den Betreiber Ihres Relays nach Host, Port, Benutzername und Schlüssel oder Passwort.
azworkspace-relay-unverified = Diese Angaben zu { $name } sind nicht bestätigt: { $what }. Vergleichen Sie sie mit der Seite des Dienstes.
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
azworkspace-relay-switch-on = Relay einschalten
azworkspace-relay-plan-unsafe = Die Angaben zum Relay enthalten ein unzulässiges Zeichen. Es wurde nichts geändert.
azworkspace-relay-old-stays = Die Änderung gilt. Der Schlüssel des alten Relays ist noch auf dem Mailserver. Ändern Sie noch einmal ein Relay, um ihn zu entfernen.
azworkspace-port25-use-relay = Stattdessen Relay nutzen

# Mail: der Tab Ruf
azworkspace-view-reputation = Zustellbarkeit
azworkspace-busy-reputation = Zustellbarkeit wird geprüft
azworkspace-rep-title = Zustellbarkeit von { $domain }
azworkspace-rep-not-looked = Noch nicht geprüft
azworkspace-rep-need-server = Zuerst den Mailserver einrichten. Die Prüfung läuft über diesen Server.
azworkspace-rep-look-failed = Azlin konnte Sperrlisten und Zustellraten nicht vom Server abfragen.
azworkspace-rep-relay-note = Diese Domain sendet über ein Relay. Bewertet werden dessen Adressen, nicht die Ihres Servers.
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
azworkspace-drive-title = Mail-Sicherung auf dem Laufwerk
azworkspace-drive-info = Der Server kann E-Mails im Laufwerk ablegen. Lesen oder löschen kann er sie dort nicht.
azworkspace-drive-enter = Angaben eintragen
azworkspace-drive-summary = Speicher { $storage }, Dateianfrage { $request }.
azworkspace-drive-run = Sicherung einrichten
azworkspace-drive-run-again = Schritte erneut ausführen
azworkspace-drive-change = Angaben ändern
azworkspace-drive-remove = Angaben entfernen
azworkspace-drive-open-names = DNS-Einträge öffnen
azworkspace-drive-waiting = Noch sind nicht alle DNS-Einträge Ihrer Domain sichtbar. Fügen Sie die fehlenden hinzu und führen Sie die Schritte erneut aus.
azworkspace-drive-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen die Sicherung einrichten.
azworkspace-busy-drive = Mail-Sicherung wird eingerichtet
azworkspace-drive-done = Die Mail-Sicherung ist auf dem Server eingerichtet.
azworkspace-drive-wait-names = Es fehlen DNS-Einträge. Fügen Sie sie hinzu und führen Sie die Schritte erneut aus.
azworkspace-drive-saved = Gespeichert. Drücken Sie „Sicherung einrichten“, um die Schritte auszuführen.
azworkspace-drive-removed = Die Angaben wurden aus der App entfernt. Auf dem Server ändert sich nichts.
azworkspace-drive-needs-mail = Richten Sie zuerst den Mailserver ein.
azworkspace-drive-needs-storage = Wählen Sie zuerst unter Einstellungen ein Laufwerk für Ihre E-Mails.
azworkspace-drive-needs-key = Geben Sie zuerst den Bucket mit den älteren Kopien an.
azworkspace-drive-needs-line = Fügen Sie zuerst die Zeile aus mail-copy.txt ein.
azworkspace-drive-line-bad = { $why ->
    [newer] Diese Zeile braucht eine neuere Version der App. Aktualisieren Sie die App.
    [damaged] Die Zeile ist nicht vollständig. Kopieren Sie sie noch einmal.
   *[other] Das ist nicht die Zeile aus mail-copy.txt.
}
azworkspace-drive-list-bad = Die Programmliste kann nicht gelesen werden.
azworkspace-drive-list-unpublished = Die Programme für den Server sind für diese Version der App nicht veröffentlicht. Aktualisieren Sie die App.
azworkspace-drive-names-none = Ihre Domain hat noch keine DNS-Einträge für E-Mail. Installieren Sie zuerst den Mailserver.
azworkspace-drive-sheet-form = Angaben für die Sicherung
azworkspace-drive-sender-ask = Befehl abrufen
azworkspace-busy-drive-sender = Öffentlicher Schlüssel des Servers wird gelesen
azworkspace-drive-command = Führen Sie den Befehl auf einem Computer aus, der beim Laufwerk angemeldet ist. Fügen Sie dann die Zeile aus mail-copy.txt ein.
azworkspace-drive-command-copy = Befehl kopieren
azworkspace-drive-command-copied = Der Befehl wurde kopiert.
azworkspace-drive-line = Zeile aus mail-copy.txt
azworkspace-drive-line-placeholder = Zeile einfügen
azworkspace-drive-line-kept = Dateianfrage { $request } ist gespeichert. Das Feld leer lassen, um sie zu behalten.
azworkspace-drive-sheet-remove = Angaben entfernen
azworkspace-drive-bucket = Bucket mit älteren Kopien (optional)
azworkspace-drive-bucket-placeholder = zum Beispiel mail-drops
azworkspace-drive-region = Region des Buckets
azworkspace-drive-region-placeholder = auto
azworkspace-drive-save = Speichern
azworkspace-drive-remove-lead = Entfernt Dateianfrage und Bucket aus der App. Auf dem Server ändert sich nichts.
azworkspace-drive-remove-access = Der Mailserver kann weiterhin E-Mails im Laufwerk speichern. Dieser Befehl beendet das, auf einem Computer, der beim Laufwerk angemeldet ist: azdrive cloud mail-server { $request } --end --yes
azworkspace-drive-remove-go = Entfernen

# ---- Schlüssel des Mailservers für den Speicher (ws_drive_key.rs) ----
azworkspace-drive-done-no-key = Die Schritte sind erledigt. Der Server braucht noch einen Schlüssel für den Speicher. Fügen Sie eine neue Zeile ein.
azworkspace-busy-drive-key = Schlüssel wird vom Server entfernt
azworkspace-drive-key-missing = Server hat keinen Schlüssel für den Speicher
azworkspace-drive-key-title = Serverschlüssel
azworkspace-drive-key-add = Neue Zeile einfügen
azworkspace-drive-key-there = Serverschlüssel mit der Endung { $key }, hinzugefügt { $ago }.
azworkspace-drive-key-take = Schlüssel entfernen
azworkspace-drive-sheet-take-key = Serverschlüssel entfernen
azworkspace-drive-key-given = Der Serverschlüssel funktioniert. Die Mail-Sicherung läuft.
azworkspace-drive-key-taken = Die Mail-Sicherung ist gestoppt. Der Server hat keinen Schlüssel für den Speicher mehr.
azworkspace-drive-key-take-lead = Die Mail-Sicherung wird gestoppt. Die E-Mails bleiben auf dem Server und im Laufwerk.
azworkspace-drive-key-no-link = Richten Sie zuerst die Sicherung ein.
azworkspace-drive-key-no-seal = Der Server kann den Schlüssel nicht verschlüsselt speichern. Er braucht systemd 250 oder neuer.
azworkspace-drive-key-not-loaded = Das Sicherungsprogramm ist mit dem Schlüssel nicht gestartet.
azworkspace-drive-key-denied = Der Speicher nimmt den Serverschlüssel nicht an. Fügen Sie eine neue Zeile ein.
azworkspace-drive-key-old-program = Das Sicherungsprogramm auf dem Server ist zu alt. Führen Sie die Schritte erneut aus.
azworkspace-drive-key-stuck = Der Server hat die Änderung nicht übernommen. Prüfen Sie den Server und führen Sie die Schritte dann erneut aus.
azworkspace-drive-key-not-running = Der Speicher nimmt den Schlüssel an, aber das Sicherungsprogramm beendet sich wieder. Der Schlüssel wurde nicht gespeichert.
azworkspace-drive-key-still-running = Das Sicherungsprogramm wurde nicht beendet. Starten Sie den Server neu.

# ---- Ein Postfach aus dem Speicher zurückholen (ws_mail_back.rs) ----
azworkspace-back-ask = E-Mails wiederherstellen
azworkspace-back-sheet = E-Mails wiederherstellen
azworkspace-back-mailbox-first = Ein gelöschtes Postfach muss zuerst unter Postfächer neu angelegt werden.
azworkspace-back-go = Wiederherstellen
azworkspace-busy-back-start = Laufwerk wird geöffnet
azworkspace-busy-back = { $done } von { $total } Nachrichten
azworkspace-back-done = { $count ->
    [one] Eine Nachricht wurde in { $address } wiederhergestellt.
   *[other] { $count } Nachrichten wurden in { $address } wiederhergestellt.
}
azworkspace-back-some = { $count ->
    [one] Eine Nachricht konnte nicht in { $address } wiederhergestellt werden. Versuchen Sie es erneut.
   *[other] { $count } Nachrichten konnten nicht in { $address } wiederhergestellt werden. Versuchen Sie es erneut.
}
azworkspace-back-nothing = Der Speicher hat keine Kopien dieses Postfachs.
azworkspace-team-mail-not-told = AzMail kennt die Postfächer Ihres Teams noch nicht.
azworkspace-team-mail-tell = Postfächer an AzMail senden
azworkspace-team-mail-told = AzMail kennt die Postfächer von { $domain }.
azworkspace-team-mail-others = Im Laufwerk stehen Postfächer, die dieser Arbeitsbereich nicht hat ({ $count }). Wenn Sie Ihre senden, entfernt AzMail diese.
azworkspace-back-sign-in = Öffnen Sie das Laufwerk zuerst auf diesem Computer in AzDrive.
azworkspace-back-no-key = Dieser Computer hat keinen Schlüssel für das Laufwerk. Öffnen Sie es zuerst in AzDrive.
azworkspace-back-keyring = Der Schlüsselbund dieses Computers hat nicht geantwortet.
azworkspace-back-storage = Der Speicher hat eine unlesbare Antwort gegeben.
azworkspace-back-no-rule = Dieses Postfach ist nicht in der Sicherung. Führen Sie die Schritte der Sicherung erneut aus.
azworkspace-back-password = Der Server hat kein Passwort für dieses Postfach. Erstellen Sie unter Postfächer eines.
azworkspace-back-quota = Der Mailserver nimmt gerade keine weiteren Nachrichten an. Versuchen Sie es in einer Stunde erneut.
azworkspace-back-not-started = Die E-Mails sind zurück, aber das Sicherungsprogramm ist nicht wieder gestartet. Drücken Sie „Jetzt prüfen“.

# ---- deleting an empty group ----
azworkspace-groups-delete = Löschen
azworkspace-groups-sheet-delete = Gruppe löschen
azworkspace-groups-delete-title = { $name } löschen?
azworkspace-groups-delete-lead = Die Gruppe ist leer. Soll sie bleiben, aber keine neuen Mitglieder bekommen, archivieren Sie sie stattdessen.
azworkspace-groups-delete-warning = Eine gelöschte Gruppe lässt sich nicht zurückholen.
azworkspace-groups-delete-go = Gruppe löschen
azworkspace-groups-deleted = { $name } wurde gelöscht

# ---- der Ordner der signierten Dateien ----
azworkspace-publish-folder = Ordner: { $folder }
azworkspace-publish-give-folder = Ordner verwenden
azworkspace-publish-other-folder = Anderer Ordner
# the question for a folder, the same everywhere (ws_folder.rs)
azworkspace-folder = Ordner, in den alle Mitglieder schreiben können
azworkspace-folder-placeholder = //server/firma
azworkspace-folder-bad = Der Ordner ist kein gültiger Pfad.
azworkspace-folder-missing = Den Ordner { $folder } gibt es auf diesem Computer nicht.
azworkspace-publish-needs-folder = Wählen Sie zuerst einen Ordner.
azworkspace-runners-publish-failed = Die Einstellungen konnten nicht nach { $folder } geschrieben werden. Grund: { $why }.
azworkspace-runners-publish-folder-missing = Den Ordner { $folder } gibt es nicht.

# ---- Gäste in Gruppen (ws_groups_ui.rs) ----
azworkspace-groups-guests-title = Gäste in Gruppen
azworkspace-groups-guests-switch = Gäste gehören auch zu übergeordneten Gruppen
azworkspace-groups-guests-on = Ein Gast eines Projekts gehört auch zu dessen Team und Abteilung.
azworkspace-groups-guests-off = Ein Gast ist nur in den Gruppen, in die er aufgenommen wurde.
azworkspace-groups-guests-owner-only = Nur Inhaber des Arbeitsbereichs dürfen das ändern.
azworkspace-groups-guests-set-up = Gäste gehören jetzt auch zu den übergeordneten Gruppen.
azworkspace-groups-guests-set-stay = Gäste sind jetzt nur noch in den Gruppen, in die sie aufgenommen wurden.

## Das Upgrade des Mailservers (die Karte und das Blatt auf dem Tab Versionen)
azworkspace-upgrade-card-title = Mailserver-Upgrade
azworkspace-upgrade-card-available = { $newest } ist verfügbar
azworkspace-upgrade-card-open = Upgrade…
azworkspace-upgrade-card-none = Der Mailserver ist aktuell.
azworkspace-upgrade-card-unknown = Die Version auf dem Server ist unbekannt.
azworkspace-upgrade-card-look = Server prüfen
azworkspace-upgrade-card-running = Ein Upgrade läuft.
azworkspace-upgrade-card-show = Schritte zeigen
azworkspace-upgrade-card-pending = Hier wurde ein Upgrade gestartet, das vielleicht noch nicht fertig ist.
azworkspace-upgrade-title = Mailserver-Upgrade
azworkspace-upgrade-looking = Server wird geprüft, ohne etwas zu ändern.
azworkspace-upgrade-list-lead = Auf dem Server gefunden
azworkspace-upgrade-row-answers = Server antwortet
azworkspace-upgrade-row-from = Der Mailserver läuft mit { $release }.
azworkspace-upgrade-row-to = Die neue Version ist { $release }.
azworkspace-upgrade-row-no-newest = Azlin hat für diesen Server keine neuere geprüfte Version.
azworkspace-upgrade-row-backup = Die Kopie kommt nach { $path }.
azworkspace-upgrade-row-went-back = Das letzte Upgrade auf { $release } ist fehlgeschlagen.
azworkspace-upgrade-row-old-data = Frühere Upgrades haben { $size } Maildaten auf dem Server hinterlassen.
azworkspace-upgrade-may-delete = Diese Daten sind der Stand der Mails vor früheren Upgrades. Kein Mailserver benutzt sie. Gelöschte Daten lassen sich nicht wiederherstellen.
azworkspace-upgrade-old-data-gone = Die Maildaten früherer Upgrades wurden gelöscht.
azworkspace-upgrade-busy-delete = Alte Maildaten werden gelöscht
azworkspace-upgrade-continue = Weiter
azworkspace-upgrade-confirm-title = { $from } auf { $to } aktualisieren
azworkspace-upgrade-change-version = Der Mailserver wird von { $from } auf { $to } aktualisiert.
azworkspace-upgrade-change-pause = Eingehende E-Mails verspäten sich. Die sendenden Server versuchen es von selbst noch einmal.
azworkspace-upgrade-change-backup = Ihre E-Mails und Einstellungen werden zuerst nach { $path } kopiert. Die Kopie bleibt dort.
azworkspace-upgrade-change-rollback = Wenn ein Schritt fehlschlägt, stellt der Server { $from } und Ihre E-Mails selbst wieder her.
azworkspace-upgrade-change-once = Azlin versucht es nicht von selbst noch einmal. Sie entscheiden, wie es weitergeht.
azworkspace-upgrade-notes-first = Lesen Sie zuerst die Hinweise zu dieser Version.
azworkspace-upgrade-tick = Ich habe die Hinweise gelesen
azworkspace-upgrade-tick-first = Zuerst den Haken bei „Ich habe die Hinweise gelesen“ setzen.
azworkspace-upgrade-go = Jetzt aktualisieren
azworkspace-upgrade-cancel = Abbrechen
azworkspace-upgrade-running-note = Eingehende E-Mails kommen nach dem Upgrade an. Nach dem ersten Schritt arbeitet der Server allein weiter, auch wenn die App geschlossen ist.
azworkspace-upgrade-hide = Ausblenden
azworkspace-upgrade-nothing-changed = Ihr Mailserver wurde nicht verändert.
azworkspace-upgrade-look-again = Erneut prüfen
azworkspace-upgrade-lost-note = Der Server setzt das Upgrade allein fort. Prüfen Sie ihn später.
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
azworkspace-move-opening = Umzug wird geladen
azworkspace-move-starting = Token wird geprüft, Domain hinzugefügt, alte DNS-Einträge werden gelesen. Das dauert etwa eine Minute.
azworkspace-move-copying = DNS-Einträge werden bei Cloudflare hinzugefügt
azworkspace-move-does-title = Ablauf
azworkspace-move-does-info = Cloudflare übernimmt das DNS von { $domain }. Die Domain bleibt bei ihrem Registrar. Nur die Nameserver ändern sich.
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
azworkspace-move-token-denied = Cloudflare hat das Token nicht angenommen, Code { $code }. Es braucht die Berechtigungen Zone Edit, DNS Edit und Account Settings Read.
azworkspace-move-start = Bei Cloudflare hinzufügen
azworkspace-move-accounts-lead = Cloudflare-Konto
azworkspace-move-no-account = Das Token hat keinen Zugang zu einem Cloudflare-Konto. Erstellen Sie ein Token, das das Konto lesen darf.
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
azworkspace-move-not-looked = Die DNS-Einträge und DNSSEC sind noch nicht gelesen. Drücken Sie „Noch einmal prüfen“.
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
azworkspace-move-old-lead = Bewahren Sie diese auf, falls Sie den Umzug rückgängig machen.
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
azworkspace-buy-key-looking = Gespeicherter Schlüssel wird gesucht
azworkspace-buy-key-kept = Schlüssel für { $seller } gespeichert.
azworkspace-buy-check = Preis prüfen
azworkspace-buy-key-forget = Schlüssel entfernen
azworkspace-buy-dns-only = Mit dem Schlüssel für { $seller } lassen sich nur DNS-Einträge ändern, keine Domains registrieren. Erstellen Sie einen Schlüssel, der Domains registrieren darf.
azworkspace-buy-key-help-cloudflare = Im Cloudflare-Konto ein API-Token erstellen, das Domains registrieren darf. Bezahlt wird mit dem Zahlungsmittel, das bei Cloudflare hinterlegt ist.
azworkspace-buy-key-help-epik = Den API-Schlüssel des Epik-Kontos einfügen. Epik bucht den Preis vom Guthaben dieses Kontos ab.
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
azworkspace-buy-unknown-note = Sehen Sie in Ihrem Konto beim Registrar nach und drücken Sie dann „Erneut prüfen“.
azworkspace-buy-look-again = Erneut prüfen
azworkspace-buy-dismiss = Als nicht gekauft markieren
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
azworkspace-buy-period = { $years ->
    [one] { $years } Jahr
   *[other] { $years } Jahre
}
azworkspace-buy-not-allowed = Ihre Rolle erlaubt keinen Kauf von Domains.
azworkspace-buy-open = Der Kauf von { $name } bei { $seller } ist nicht abgeschlossen. Sehen Sie zuerst dort nach. Es wurde kein neuer Kauf ausgelöst.
azworkspace-buy-sending = Eine Bestellung wird gesendet. Warten Sie auf die Antwort.
azworkspace-buy-mismatch = Das Angebot für { $name } hat sich geändert. Es wurde nichts gekauft.
azworkspace-buy-gone = { $name } steht nicht mehr zum Verkauf. Es wurde nichts gekauft.
azworkspace-buy-gone-sheet = Dieser Kauf ist nicht mehr offen.
azworkspace-buy-key-shape = Das ist kein Schlüssel. Ein Schlüssel ist eine Zeile ohne Leerzeichen.
azworkspace-buy-key-forgotten = Schlüssel für { $seller } entfernt
azworkspace-buy-keyring = Der Schlüssel für { $seller } ließ sich nicht im Schlüsselbund speichern. Azlin behält ihn, bis Sie die App schließen.
azworkspace-buy-no-key = Für { $seller } gibt es noch keinen Schlüssel. Zuerst einen einfügen.
azworkspace-buy-no-account = Dieser Schlüssel hat keinen Zugriff auf ein Cloudflare-Konto.
azworkspace-buy-many-accounts = Dieser Schlüssel gilt für mehrere Cloudflare-Konten, und Azlin weiß nicht, welches zahlt. Erstellen Sie einen Schlüssel für ein einzelnes Konto.
azworkspace-buy-no-answer = Der Registrar hat für { $name } nicht geantwortet. Es wurde nichts gekauft.
azworkspace-buy-busy-key = Schlüssel wird geprüft
azworkspace-buy-busy-look = Konto wird geprüft
azworkspace-buy-busy-check = Preis wird abgefragt
azworkspace-buy-busy-buy = Bestellung wird gesendet
azworkspace-buy-bought = { $name } bei { $seller } gekauft.
azworkspace-buy-price-changed = { $name } kostet jetzt { $price } { $currency }. Es wurde nichts gekauft. Bestätigen Sie den neuen Preis, um zu kaufen.
azworkspace-buy-dismissed = Als nicht gekauft markiert
azworkspace-buy-dismiss-none = Dieser Kauf bleibt offen: Der Registrar arbeitet noch daran.
azworkspace-buy-seller-unknown = Ihrem Registrar
azworkspace-buy-expires-yellow = { $days ->
    [one] { $name } läuft in 1 Tag ab, am { $date }. Verlängern Sie die Domain bei { $seller }.
   *[other] { $name } läuft in { $days } Tagen ab, am { $date }. Verlängern Sie die Domain bei { $seller }.
}
azworkspace-buy-expires-red = { $days ->
    [0] { $name } läuft heute ab, am { $date }. Verlängern Sie die Domain jetzt bei { $seller }.
    [one] { $name } läuft in 1 Tag ab, am { $date }. Verlängern Sie die Domain jetzt bei { $seller }.
   *[other] { $name } läuft in { $days } Tagen ab, am { $date }. Verlängern Sie die Domain jetzt bei { $seller }.
}
azworkspace-buy-expired = { $name } ist am { $date } abgelaufen, jemand anderes könnte die Domain registrieren. Verlängern Sie sie bei { $seller }.

## Die Gruppendatei (ws_groups_file.rs, groups_settings)
azworkspace-groups-file-title = Gruppendatei
azworkspace-groups-file-info = Die Gruppen, ihre Personen und Rollen als eine signierte Datei im Laufwerksordner.
azworkspace-groups-file-write = Gruppendatei speichern
azworkspace-groups-file-read = Gruppendatei öffnen
azworkspace-groups-file-written = { $groups } Gruppen und { $members } Mitgliedschaften geschrieben, Version { $rev }.
azworkspace-groups-file-imported = Die Gruppen wurden ersetzt: { $groups } Gruppen und { $members } Mitgliedschaften.
azworkspace-groups-file-imported-repaired = Die Gruppen wurden ersetzt: { $groups } Gruppen und { $members } Mitgliedschaften. { $repairs ->
    [one] Ein Fehler in der Datei wurde
   *[other] { $repairs } Fehler in der Datei wurden
} korrigiert.
azworkspace-groups-file-missing = Im Ordner { $folder } liegt keine Gruppendatei.
azworkspace-groups-key-missing = Im Ordner { $folder } liegt eine Gruppendatei, aber der öffentliche Schlüssel zum Prüfen fehlt.
azworkspace-groups-sheet-import = Gruppendatei
azworkspace-groups-import-title = Gruppen ersetzen?
azworkspace-groups-import-lead = Die Datei enthält { $groups } Gruppen und { $members } Mitgliedschaften, Version { $rev }.
azworkspace-groups-import-key-own = Die Signatur wird mit dem Schlüssel dieses Computers geprüft.
azworkspace-groups-import-key-other = Die Signatur wird mit dem Schlüssel aus dem Ordner geprüft, nicht mit einem Schlüssel dieses Computers. Jeder, der in den Ordner schreiben darf, könnte ihn dorthin gelegt haben. Ersetzen Sie die Gruppen nur, wenn das der Schlüssel Ihres Arbeitsbereichs ist:
azworkspace-groups-import-warning = Die { $groups } Gruppen und { $members } Mitgliedschaften hier werden durch die aus der Datei ersetzt. Personen aus der Datei, die nicht in diesem Arbeitsbereich sind, werden nicht übernommen.
azworkspace-groups-import-not-newer = Die Datei hat Version { $file }, dieser Arbeitsbereich hat Version { $here }. Nur eine neuere Datei kann die Gruppen ersetzen.
azworkspace-groups-import-old = Die Datei ist nicht neuer als die Gruppen hier.
azworkspace-groups-import-go = Gruppen ersetzen
azworkspace-groups-import-nothing = Es wurde keine Datei gelesen.
azworkspace-busy-groups-write = Gruppendatei wird gespeichert
azworkspace-busy-groups-read = Gruppendatei wird gelesen

## Geheimnis-Ablagen und gespeicherte Geheimnisse (secret_stores.rs, secrets_flow.rs)
azworkspace-store-kind-libsql = Turso-Datenbank
azworkspace-store-kind-vault = Vault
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
azworkspace-store-err-not-found = Diese Ablage oder dieses Geheimnis gibt es nicht mehr. Laden Sie die Liste neu.
azworkspace-store-err-exists = Dieser Name ist schon vergeben. Namen, die sich nur in der Groß- und Kleinschreibung unterscheiden, gelten als gleich.
azworkspace-store-err-no-keyring = Der Schlüsselbund dieses Computers ist nicht verfügbar. Melden Sie sich neu am Computer an und laden Sie dann neu. Unter Linux muss der GNOME-Schlüsselbund oder KWallet laufen.
azworkspace-store-err-keyring-denied = Azlin durfte den Schlüssel nicht lesen. Es wurde nichts geändert. Versuchen Sie es erneut.
azworkspace-store-err-account-token = Dieses Token gehört zu Ihrem Turso-Konto, nicht zu einer Datenbank. Mit vollem Zugriff kann es jede Datenbank seiner Gruppe löschen, deshalb wurde es nicht gespeichert. Erstellen Sie ein Datenbank-Token: im Turso-Dashboard oder mit turso db tokens create und dem Namen der Datenbank. Für ein Token, das ein Runner nutzt, --read-only anhängen.
azworkspace-store-err-token-rejected = Die Ablage hat dieses Token nicht angenommen. Prüfen Sie, ob es zu dieser Datenbank gehört und noch gilt, oder erstellen Sie ein neues.
azworkspace-store-err-unreachable = Die Ablage ist nicht erreichbar. Adresse und Netzwerk prüfen, dann erneut versuchen.
azworkspace-store-err-read-only = Das Token dieser Ablage darf nur lesen. Um hier Geheimnisse zu ändern, verbinden Sie die Ablage mit einem Token, das auch schreiben darf.
azworkspace-store-err-active = Diese Ablage ist aktiv. Aktivieren Sie zuerst eine andere, dann können Sie diese löschen.
azworkspace-store-err-built-in = Die lokale Ablage ist immer vorhanden. Sie lässt sich nicht löschen.
azworkspace-store-err-bad-name = Dieser Name ist nicht zulässig. Der Name einer Ablage ist ein Wort aus Buchstaben, Ziffern, Punkten, Bindestrichen und Unterstrichen. Ein Geheimnisname besteht aus Buchstaben, Ziffern und Unterstrichen und beginnt nicht mit einer Ziffer. Ein Name darf nicht wie ein Token aussehen.
azworkspace-store-err-bad-address = Diese Adresse ist nicht zulässig. Eine Turso-Adresse beginnt mit libsql://, eine Vault-Adresse mit https://, und eine lokale Datei ist ein vollständiger Pfad.
azworkspace-store-err-too-large = Zu lang. Erlaubt sind höchstens { $max }.
azworkspace-store-err-too-many = Die Liste ist voll. Erlaubt sind höchstens { $max } Einträge.
azworkspace-store-err-damaged = Der Inhalt der Ablage ist beschädigt und lässt sich nicht lesen.
azworkspace-store-err-missing-key = Der Schlüssel { $item } dieser Ablage ist nicht auf diesem Computer. Die Ablage kommt vielleicht von einem anderen Computer. Verbinden Sie die Ablage erneut.
azworkspace-store-err-not-built = Geheimnis-Ablagen sind in diesem Build noch nicht enthalten.
azworkspace-store-err-failed = Die Ablage hat einen Fehler gemeldet. Versuchen Sie es erneut oder sehen Sie im Protokoll nach.
azworkspace-kept-err-conflict = Dieses Geheimnis wurde inzwischen geändert (jetzt Version { $version }). Ihre Änderung wurde nicht gespeichert. Laden Sie den Wert neu und bearbeiten Sie ihn noch einmal.
azworkspace-kept-err-older = Die Ablage zeigt Version { $shown } dieses Geheimnisses, dieser Computer kennt aber schon Version { $known }. Der ältere Wert wird nicht verwendet. Speichern Sie den aktuellen Wert noch einmal.
azworkspace-kept-err-gone = Die Ablage zeigt dieses Geheimnis nicht mehr, dieser Computer kennt aber Version { $known }. Speichern Sie es noch einmal, wenn es dort sein soll.
azworkspace-kept-err-letters = Der Repository-Name dieses Eintrags hat Großbuchstaben, und kein Runner bekommt seinen Wert. Speichern Sie den Wert als neues Geheimnis und löschen Sie dann diesen Eintrag.
azworkspace-kept-check-denied = Fingerabdruck oder Passwort wurde nicht angenommen.
azworkspace-kept-check-open = Dieser Computer fragt noch nach Ihrem Fingerabdruck oder Passwort. Beantworten Sie das zuerst.
azworkspace-kept-check-cancelled = Fingerabdruck oder Passwort wurde nicht eingegeben.
azworkspace-kept-check-unavailable = Dieser Computer kann nicht nach Ihrem Passwort fragen. Legen Sie in seinen Einstellungen ein Passwort oder eine PIN fest.
azworkspace-kept-check-not-now = Dieser Computer konnte nicht nach Fingerabdruck oder Passwort fragen. Versuchen Sie es noch einmal.
azworkspace-kept-check-no-password = Ihr Konto auf diesem Computer hat kein Passwort. Legen Sie in den Einstellungen des Computers eins fest.
azworkspace-kept-check-not-checked = Dieser Computer hat Ihr Passwort nicht geprüft: Seine Anmeldung verlangt etwas anderes.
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
azworkspace-kept-target-empty = Namen des Repositorys, der Umgebung oder des Runners eingeben.
azworkspace-kept-limit-target = Dies ist länger als { $max } Zeichen.
azworkspace-kept-target-rule-repo = Ein Repository ist Inhaber/Name, auf einem anderen Server als GitHub gitlab.com/Inhaber/Name. Erlaubt sind Buchstaben, Ziffern, Punkte, Unterstriche und Bindestriche.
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
azworkspace-store-forget = Ablage entfernen
azworkspace-store-connected-ro = { $name } ist verbunden. Das Token darf nur lesen. Drücken Sie „Diese Ablage verwenden“, um damit zu arbeiten.
azworkspace-store-connected-rw = { $name } ist verbunden. Das Token darf lesen und schreiben. Drücken Sie „Diese Ablage verwenden“, um damit zu arbeiten.
azworkspace-store-switched = { $name } wird jetzt verwendet.
azworkspace-store-tested-ro = Das Token von { $name } funktioniert. Es darf nur lesen.
azworkspace-store-tested-rw = Das Token von { $name } funktioniert. Es darf lesen und schreiben.
azworkspace-store-deleted = { $name } wurde von diesem Computer entfernt. Beim Dienst wurde nichts gelöscht.
azworkspace-kept-heading = Geheimnisse in { $store }
azworkspace-kept-empty = Noch keine Geheimnisse in dieser Ablage.
azworkspace-kept-not-loaded = Die Ablagen sind noch nicht gelesen. Drücken Sie „Neu laden“.
azworkspace-kept-add = Neues Geheimnis
azworkspace-kept-show = Anzeigen
azworkspace-kept-edit = Bearbeiten
azworkspace-kept-rotate = Neuer Wert
azworkspace-kept-delete = Löschen
azworkspace-kept-version = Version { $version }, { $date }
azworkspace-kept-version-only = Version { $version }
azworkspace-kept-gone = Dieser Wert wird nicht mehr angezeigt.
azworkspace-kept-saved = { $name } ist als Version { $version } gespeichert.
azworkspace-kept-rotated = { $name } hat einen neuen Zufallswert (Version { $version }).
azworkspace-kept-edited = { $name } ist als Version { $version } gespeichert.
azworkspace-kept-deleted = { $name } wurde gelöscht (Versionen: { $versions }).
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
azworkspace-store-howto-vault = Verwenden Sie ein Token, das die Geheimnisse des KV-Speichers, Version 2, unter secret/ lesen und schreiben darf. Vault verschlüsselt die Werte selbst.
azworkspace-store-howto-azlin = Eine Datei auf diesem Computer. Die Adresse leer lassen für die übliche Datei.
azworkspace-store-connect-go = Verbinden
azworkspace-store-sheet-delete = Ablage entfernen
azworkspace-store-delete-title = { $name } entfernen?
azworkspace-store-delete-lead = Entfernt den Eintrag und sein Token von diesem Computer. Die Geheimnisse bleiben beim Dienst.
azworkspace-store-delete-go = Ablage entfernen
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
azworkspace-kept-target-hint-repo = Das Repository: Inhaber/Name auf GitHub, gitlab.com/Inhaber/Name auf einem anderen Server, höchstens { $max } Zeichen.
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
azworkspace-networks-name-invalid = Ein Netzname hat höchstens { $max } Buchstaben, Ziffern, Punkte, Bindestriche oder Unterstriche und beginnt mit einem Buchstaben oder einer Ziffer.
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
azworkspace-pages-rollout-same = Diese Version ist schon aktiv.
azworkspace-pages-preview-minutes = Eine Vorschau dauert zwischen { $least } und { $most } Minuten.
azworkspace-pages-state-differs = { $count ->
    [one] Auf einem Server weicht die Website ab
   *[other] Auf { $count } Servern weicht die Website ab
}
azworkspace-pages-state-rollout = { $version } geht an { $percent } Prozent der Besucher
azworkspace-pages-agree-unknown = Zwischen den Servern noch nicht verglichen
azworkspace-pages-agree-all = { $count ->
    [one] Auf einem Server
   *[other] Auf allen { $count } Servern gleich
}
azworkspace-pages-agree-differs = Auf { $agree } von { $total } Servern gleich. Abweichend oder ohne Antwort: { $vms }
azworkspace-pages-delivery-missed = Die Änderung ist auf { $done } von { $total } Servern angekommen. Nicht auf: { $vms }
azworkspace-pages-delivery-unsure = Keine Antwort von { $unsure }. Die Liste der Server zeigt, ob die Änderung angekommen ist.
azworkspace-pages-delivery-missed-and-unsure = Die Änderung ist auf { $done } von { $total } Servern angekommen. Nicht auf: { $vms }. Keine Antwort von { $unsure }. Die Liste der Server zeigt, ob die Änderung angekommen ist.
azworkspace-pages-backend-unreachable = Kein Server antwortet
azworkspace-pages-backend-not-built = Diese Version von Azlin kann { $what } noch nicht steuern.
azworkspace-pages-backend-failed = Die Server haben einen Fehler gemeldet. Das Protokoll nennt den Grund.
azworkspace-pages-backend-servers-old = Zuerst die Server aktualisieren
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
azworkspace-program-not-joined = azci ist installiert, aber der Server ist nicht in Ihrem Netzwerk: { $why }
azworkspace-program-no-jobs = Der Server ist in Ihrem Netzwerk, nimmt aber noch keine Jobs an: { $why }
azworkspace-program-unreachable = Der Server antwortet nicht.
azworkspace-program-host-key-changed = Der Host-Schlüssel des Servers hat sich geändert, seit Sie ihn bestätigt haben. Prüfen Sie, ob das noch Ihr Server ist.
azworkspace-program-not-built = Diese Version von Azlin kann { $what } noch nicht installieren.
azworkspace-program-needs-role = Der Server braucht zuerst die Rolle für { $program }.
azworkspace-program-needs-host-key = Zuerst den Host-Schlüssel von { $vm } bestätigen.
azworkspace-program-no-key = Der Server hat keinen Schlüssel zum Anmelden.
azworkspace-program-name-taken = Ein anderer Server hat schon ein Programm namens { $name }.
azworkspace-mesh-unreachable = AzCI antwortet nicht.
azworkspace-mesh-gone = Diese Anfrage ist abgelaufen oder schon beantwortet.
azworkspace-mesh-code-differs = Der Code stimmt nicht überein. Die Anfrage wurde nicht angenommen.
azworkspace-mesh-not-built = Diese Version von Azlin kann { $what } noch nicht steuern.
azworkspace-mesh-failed = AzCI hat einen Fehler gemeldet. Das Protokoll nennt den Grund.
azworkspace-mesh-no-machine = Es gibt keinen Runner namens { $name }.
azworkspace-mesh-members-unread = Die Runner des Netzwerks konnten nicht gelesen werden: { $why }
azworkspace-mesh-relay-no-hybrid = Das Relay { $relay } lässt sich nicht nutzen: Seine Verbindung ist nicht quantensicher verschlüsselt.
azworkspace-mesh-relay-silent = Das Relay { $relay } antwortet nicht: { $why }
azworkspace-mesh-host-key-new = Der Host-Schlüssel von { $host } ist noch nicht bestätigt. Es wurde nichts gesendet.
azworkspace-mesh-limit = Nur die ersten { $max } Einträge werden angezeigt.
azworkspace-mesh-notify-title = Runner möchte beitreten
azworkspace-mesh-notify-body = { $name } möchte Ihren Runnern beitreten.

# The screens of the networks, the programs on a server, the calls to the machines, the mesh of runners.
azworkspace-backend-sample = Beispieldaten. Nichts davon ändert einen echten Server.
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
azworkspace-program-busy = Eine andere Installation läuft. Warten Sie, bis sie fertig ist.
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
azworkspace-program-done = { $program } ist jetzt auf { $server } installiert ({ $version }).
azworkspace-program-port = Es antwortet auf Port { $port }.
azworkspace-program-joined = Es ist dem Netzwerk { $name } beigetreten.
azworkspace-program-ready-azproxy = Es ist bereit, Websites auszuliefern.
azworkspace-program-ready-azci = Es kann jetzt bauen und testen.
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
azworkspace-networks-name-rule = Höchstens { $max } Buchstaben, Ziffern, Punkte, Bindestriche oder Unterstriche, am Anfang ein Buchstabe oder eine Ziffer.
azworkspace-networks-create = Erstellen
azworkspace-networks-add = Hinzufügen
azworkspace-networks-add-none = Kein weiterer Server hat die passende Rolle. Fügen Sie einen Server hinzu oder geben Sie einem vorhandenen unter „Server“ die Rolle.
azworkspace-networks-install-first = Zuerst installieren
azworkspace-networks-needs-program = { $program } noch nicht installiert
azworkspace-networks-remove-ask = { $server } aus { $network } entfernen?
azworkspace-networks-remove-note = Der Server selbst bleibt, wie er ist.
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
azworkspace-pages-chip-staged = { $version } wartet
azworkspace-pages-chip-problem = Problem
azworkspace-pages-deploy = Bereitstellen
azworkspace-pages-preview = Vorschau
azworkspace-pages-rollout = Ausrollen
azworkspace-pages-resend = Erneut senden
azworkspace-pages-end-previews = Vorschauen beenden
azworkspace-pages-look = Jetzt prüfen
azworkspace-pages-look-none = Noch kein Netzwerk hat einen Server.
azworkspace-pages-looked = Zuletzt geprüft: { $ago }
azworkspace-pages-report-none = Noch nicht geprüft
azworkspace-pages-report-down = antwortet nicht
azworkspace-pages-trouble-app = Die App antwortet nicht: { $note }
azworkspace-pages-trouble-database = Die Datenbank ist nicht erreichbar: { $note }
azworkspace-pages-trouble-sign-in = Die Website ist geschlossen, weil die Einstellungen für die Anmeldung ungültig sind: { $note }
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
azworkspace-pages-deploy-php-not-packed = Die Website konnte nicht gepackt werden: { $why }
azworkspace-pages-workflow-write = Workflow schreiben
azworkspace-pages-workflow-no-program = azci hat { $program } noch nicht.
azworkspace-pages-workflow-no-command = { $name } hat keinen eigenen Build-Befehl.
azworkspace-pages-workflow-no-list = Das Projekt hat keine Datei { $file }.
azworkspace-pages-workflow-locks = Mehr als eine Lock-Datei: { $files }.
azworkspace-pages-workflow-no-repository = Der Ordner liegt in keinem Git-Repository.
azworkspace-pages-workflow-no-branch = Im Repository ist kein Branch ausgecheckt.
azworkspace-pages-workflow-branch-not-read = Der Branch des Repositorys war nicht lesbar.
azworkspace-pages-workflow-name = { $name } kann in einem Workflow nicht verwendet werden.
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
azworkspace-pages-rollback-note = Gilt für alle Server. Die neuere Version bleibt auf den Servern.
azworkspace-pages-rollback-go = Version wiederherstellen
azworkspace-pages-preview-note = Öffnet eine Version für jeden mit dem Link.
azworkspace-pages-preview-lasts = Gültig für
azworkspace-pages-preview-database = Die Vorschau nutzt die Datenbank der Website. Was Sie darin schreiben oder löschen, ändert die Website sofort.
azworkspace-pages-preview-go = Link erstellen
azworkspace-pages-links-once = Der Link wird einmal gezeigt.
azworkspace-pages-links-anyone = Wer den Link hat, kann die Version öffnen, bis der Link abläuft.
azworkspace-pages-links-gone = Der Link wird nur einmal gezeigt. Erstellen Sie bei Bedarf einen neuen.
azworkspace-pages-link-on = Auf { $network }, noch { $minutes } Minuten
azworkspace-pages-done-deploy = Die neue Version liegt auf den Servern.
azworkspace-pages-done-workflow = Geschrieben: { $file }
azworkspace-pages-done-live = { $version } ist für alle live.
azworkspace-pages-done-rollout = { $version } geht an { $percent } Prozent der Besucher.
azworkspace-pages-done-rollback = Die Besucher sehen wieder { $version }.
azworkspace-pages-done-revoke = Die Vorschau-Links funktionieren nicht mehr.
azworkspace-pages-done-resend = Die Server haben den aktuellen Stand erneut erhalten.
azworkspace-pages-done-remove = { $host } ist nicht mehr auf Ihren Servern.
azworkspace-pages-done-pause = Die Website ist pausiert. Besucher sehen den Hinweis, dass sie bald wieder da ist. Mit einem Vorschau-Link ist sie weiter zu sehen.
azworkspace-pages-done-go-on = Die Website wird wieder angezeigt.
azworkspace-pages-silent = Ein Server antwortet seit { $minutes } Minuten nicht.
azworkspace-pages-silent-title = Server antwortet nicht
azworkspace-pages-silent-body = { $name } antwortet seit { $minutes } Minuten nicht.
azworkspace-node-silent = Speicherserver { $server } ({ $address }) antwortet nicht.
azworkspace-node-silent-title = Speicherserver antwortet nicht
azworkspace-node-silent-body = { $server } in { $storage }
azworkspace-node-no-proof = Speicherserver { $server } ({ $address }) weist sich nicht aus.
azworkspace-node-no-proof-title = Speicherserver weist sich nicht aus
azworkspace-node-no-proof-body = { $server } in { $storage }
azworkspace-node-back-title = Speicherserver antwortet wieder
azworkspace-node-back-body = { $server } in { $storage }
azworkspace-node-none = Kein Speicherserver antwortet diesem Computer.
azworkspace-node-none-title = Speicher antwortet nicht
azworkspace-node-none-body = Kein Server von { $storage } antwortet diesem Computer.
azworkspace-node-nobody-proves = Kein Speicherserver weist sich aus. Vielleicht fehlt ein Update von AzWorkspace.
azworkspace-node-nobody-proves-title = Kein Speicherserver weist sich aus
azworkspace-node-nobody-proves-body = { $storage }: Vielleicht fehlt ein Update von AzWorkspace.
azworkspace-node-again-title = Speicher antwortet wieder
azworkspace-node-again-body = { $storage }
azworkspace-node-weak = Speicherserver { $server } ({ $address }) meldet, dass eine Festplatte oder sein Platz in der Metadaten-Gruppe fehlt.
azworkspace-node-leaving = Speicherserver { $server } ({ $address }) wird geleert.
azworkspace-mesh-requests-title = { $count ->
    [one] 1 Runner möchte beitreten
   *[other] { $count } Runner möchten beitreten
}
azworkspace-mesh-requests-note = Vor dem Annehmen den Code vergleichen.
azworkspace-mesh-request-facts = { $os } { $arch }, noch { $minutes } Minuten
azworkspace-mesh-review = Prüfen
azworkspace-mesh-sheet-request = Runner möchte beitreten
azworkspace-mesh-sheet-remove = Runner entfernen
azworkspace-mesh-compare = Vergleichen Sie Code und Fingerabdruck mit denen auf dem anderen Computer. Nehmen Sie nur an, wenn beide gleich sind.
azworkspace-mesh-code = Code
azworkspace-mesh-fingerprint = Fingerabdruck
azworkspace-mesh-accept = Annehmen
azworkspace-mesh-refuse = Ablehnen
azworkspace-mesh-ask = Anfrage weiterleiten
azworkspace-mesh-asked = Anfrage weitergeleitet
azworkspace-mesh-asked-ago = { $minutes ->
    [0] Gerade angefragt
   *[other] Vor { $minutes } Min. angefragt
}
azworkspace-mesh-founder-only = Nur wer das Netzwerk angelegt hat, darf annehmen. Sie können die Anfrage weiterleiten.
azworkspace-mesh-in-network = In diesem Netzwerk
azworkspace-mesh-machines-title = Runner
azworkspace-mesh-machines-none = Noch keine Runner im Netzwerk.
azworkspace-mesh-look = Jetzt prüfen
azworkspace-mesh-update = Aktualisieren
azworkspace-mesh-remove = Entfernen
azworkspace-mesh-remove-ask = { $name } aus den Runnern entfernen?
azworkspace-mesh-remove-note = Der Computer selbst bleibt, wie er ist.
azworkspace-mesh-remove-go = Runner entfernen
azworkspace-mesh-sheet-host-key = Host-Schlüssel bestätigen
azworkspace-mesh-host-key-ask = Vergleichen Sie den Fingerabdruck mit dem auf { $host }.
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
azworkspace-mesh-trust-go = Fingerabdruck bestätigen
azworkspace-mesh-update-current = Aktuell
azworkspace-mesh-update-other = Nicht der Release-Build { $version }
azworkspace-mesh-update-available = Aktualisierung auf { $version } verfügbar
azworkspace-mesh-update-running = Wird aktualisiert
azworkspace-mesh-update-failed = Letzte Aktualisierung fehlgeschlagen
azworkspace-mesh-update-unknown = Version unbekannt
azworkspace-mesh-done-accepted = { $name } ist den Runnern beigetreten.
azworkspace-mesh-done-refused = { $name } wurde abgelehnt
azworkspace-mesh-done-asked = Die Anfrage von { $name } wurde weitergeleitet.
azworkspace-mesh-done-updated = { $name } aktualisiert
azworkspace-mesh-done-removed = { $name } wurde aus den Runnern entfernt.
azworkspace-mesh-done-removed-not-yet = { $name } wurde aus den Runnern entfernt. Diese haben nicht geantwortet und haben noch die alte Liste: { $machines }.
azworkspace-mesh-done-trusted = Der Host-Schlüssel von { $name } ist bestätigt.
azworkspace-mesh-line-request = Ein Runner möchte beitreten. Die Anfrage steht unter CI.
azworkspace-mesh-line-silent = Ein Runner antwortet seit { $minutes } Minuten nicht.
azworkspace-mesh-notify-setting = Benachrichtigen, wenn ein Runner beitreten will
azworkspace-notices-title = Mitteilen
azworkspace-notices-trouble = Wenn es eine neue Warnung gibt
azworkspace-notices-joining = Wenn ein Runner beitreten will

## Anmeldung
azworkspace-login-welcome = Willkommen bei
azworkspace-login-account = Konto { $id }
azworkspace-login-create = Neues Konto anlegen
azworkspace-login-log-in = Anmelden
azworkspace-login-exists = Auf diesem Computer liegt schon ein Kontoschlüssel. „Anmelden“ verwendet ihn.
azworkspace-login-no-key = Auf diesem Computer gibt es noch kein Konto.
azworkspace-login-no-account-way = Ihr Konto ist auf einem anderen Computer? Speichern Sie dort eine Sicherung des Arbeitsbereichs, und stellen Sie sie hier mit Ihrem Wiederherstellungscode wieder her.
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
azworkspace-login-not-asked = Dieser Computer konnte nicht nach Ihrem Fingerabdruck oder Passwort fragen.
azworkspace-login-wait-work = AzWorkspace arbeitet noch auf einem Server. Wechseln Sie das Konto, wenn das fertig ist.
azworkspace-login-wait-unsaved = Einige Änderungen sind noch nicht gespeichert. Melden Sie sich zuerst mit diesem Konto an, damit sie erhalten bleiben.
azworkspace-login-wait-save = Ihre letzte Änderung wird gerade gespeichert. Versuchen Sie es gleich noch einmal.
azworkspace-login-closed = Der Zugriff auf Ihren Kontoschlüssel wurde abgebrochen oder abgelehnt.
azworkspace-login-wrong-password = Das Passwort wurde nicht angenommen, oder der Zugriff wurde abgelehnt.
azworkspace-login-locked-out = Es gab zu viele falsche Antworten. Ihr Computer fragt erst nach einer Weile wieder.
azworkspace-login-again = Erneut versuchen
azworkspace-login-key-bad = Der Schlüssel dieses Kontos auf diesem Computer ist beschädigt.
azworkspace-login-key-gone = Der Schlüssel dieses Kontos ist nicht mehr auf diesem Computer.
azworkspace-login-key-gone-no-code = Für dieses Konto gibt es hier keinen Wiederherstellungscode. Seine Dateien bleiben, wie sie sind. Hat ein anderer Computer dieses Konto, melden Sie sich dort an.
azworkspace-forget = Von diesem Computer entfernen
azworkspace-forget-title = Konto von diesem Computer entfernen
azworkspace-forget-what = { $name } wird von diesem Computer entfernt: der Schlüssel und die Dateien des Kontos hier.
azworkspace-forget-code-there = Mit Ihrem Wiederherstellungscode können Sie das Konto zurückholen. Bewahren Sie ihn auf.
azworkspace-forget-code-first = Wiederherstellungscode erstellen
azworkspace-forget-failed = Der Schlüssel ließ sich nicht entfernen. Nichts wurde geändert.
azworkspace-other-window = AzWorkspace arbeitet noch in einem anderen Fenster. Versuchen Sie es noch einmal, wenn es fertig ist. Nichts wurde geändert.
azworkspace-forget-done = Konto von diesem Computer entfernt
azworkspace-busy-forget = Konto wird entfernt
azworkspace-busy-login = Anmeldung läuft
azworkspace-login-creating = Ihr Konto wird angelegt
azworkspace-login-not-kept = Der Schlüssel des neuen Kontos ließ sich nicht speichern. Es wurde kein Konto angelegt.
azworkspace-login-late-mac = macOS hat noch nicht geantwortet. Das Fenster liegt vielleicht hinter diesem, oder es ist noch vom letzten Versuch offen.
azworkspace-login-late = Ihr Computer hat noch nicht geantwortet. Die Frage liegt vielleicht hinter diesem Fenster, oder sie ist noch vom letzten Versuch offen.
azworkspace-forget-line = { $name } von diesem Computer entfernen
azworkspace-forget-yes = Konto entfernen
azworkspace-forget-stays = Die Server, die Laufwerke und die anderen Konten bleiben, wie sie sind.
azworkspace-forget-stays-last = Die Server und die Laufwerke bleiben, wie sie sind.
azworkspace-forget-stays-here = Die Schlüssel Ihrer Server und Websites, die Anmeldungen bei Ihren Anbietern und die Geheimnisse für Builds bleiben auf diesem Computer. Die SSH-Schlüssel und Anmeldungen des Kontos funktionieren erst wieder, wenn Sie es mit dem Wiederherstellungscode zurückholen.
azworkspace-forget-no-code = Es gibt keinen Wiederherstellungscode. Ohne ihn kann niemand dieses Konto zurückholen.
azworkspace-forget-code-unknown = Ob Ihr Wiederherstellungscode noch gilt, ließ sich nicht prüfen. Erstellen Sie zuerst einen neuen, sonst ist dieses Konto vielleicht für immer verloren.
azworkspace-forget-checking = Es wird geprüft, ob das Konto Ihnen gehört
azworkspace-forget-code-go = Weiter
azworkspace-forget-needs-login = Melden Sie sich zuerst mit diesem Konto an, dann können Sie es entfernen. Ein weiteres Konto können Sie jederzeit anlegen.
azworkspace-forget-needs-person = Der Schlüssel dieses Kontos ist nicht mehr auf diesem Computer, und es gibt hier keinen Wiederherstellungscode dafür. Bestätigen Sie mit Ihrem Fingerabdruck oder dem Passwort dieses Computers, um das Konto zu entfernen.
azworkspace-forget-not-confirmed = Sie haben nicht bestätigt, dass Sie es sind. Es wurde nichts entfernt.
azworkspace-forget-has-login = Dieser Computer hat wieder einen Schlüssel oder einen Wiederherstellungscode für dieses Konto. Es wurde nichts entfernt.
azworkspace-forget-lost = Der Schlüssel dieses Kontos ist nicht mehr auf diesem Computer, und es gibt hier keinen Wiederherstellungscode dafür. Hat kein anderer Computer das Konto und haben Sie keine Sicherung davon, ist es für immer verloren: Niemand kann sich damit anmelden oder öffnen, was nur dieses Konto öffnet.
azworkspace-forget-lost-files = Die Dateien von { $name } auf diesem Computer werden endgültig gelöscht.
azworkspace-forget-files = { $path } ließ sich nicht entfernen. AzWorkspace versucht es beim nächsten Start erneut.
azworkspace-forget-key-left = Das Konto wurde entfernt. Sein Schlüssel liegt vielleicht noch auf diesem Computer. AzWorkspace entfernt ihn bei der nächsten Anmeldung.
azworkspace-forget-key-unknown = Ihr Computer hat nicht gemeldet, ob der Schlüssel entfernt wurde. Die Dateien des Kontos sind noch da.
azworkspace-forget-mark-left = Der Schlüssel ließ sich nicht entfernen, und die Liste der Konten ließ sich nicht schreiben. Beim nächsten Start werden die Dateien dieses Kontos entfernt.
azworkspace-login-signed-out = Abgemeldet
azworkspace-login-reason = Sie anzumelden
azworkspace-login-reason-create = ein neues Konto zu erstellen
azworkspace-login-asks-person = Ihr Computer fragt jetzt nach Ihrem Finger oder Ihrem Passwort.
azworkspace-person-title = Bestätigen Sie, dass Sie es sind
azworkspace-person-reason = ein Passwort oder Geheimnis anzuzeigen oder zu ändern
azworkspace-ci-allow-reason = zu erlauben, was die azci.json eines Repositorys öffnet
azworkspace-ci-secrets-reason = { $program } diese Geheimnisse zu geben: { $names }. Wofür, sagt das Programm nicht
azworkspace-ci-secrets-command = { $program } diese Geheimnisse zu geben: { $names }. Das Programm nennt dafür einen Befehl in { $folder }: { $command }
azworkspace-ci-secrets-workflow = { $program } diese Geheimnisse zu geben: { $names }. Das Programm nennt dafür { $what } von { $repository }
azworkspace-ci-secrets-no-program = einem Programm, das dieser Computer nicht nennt,
azworkspace-ask-page = Seite { $number } von { $of }
azworkspace-ask-last-page = Ihr Ja zu allen { $of } Seiten zu bekommen. { $of } von { $of }: { $text }
azworkspace-person-password = Passwort dieses Computers
azworkspace-person-placeholder = Passwort
azworkspace-person-confirm = Bestätigen
azworkspace-person-wrong = Das Passwort stimmt nicht.
azworkspace-person-one-wrong = Das Passwort oder die Antwort stimmt nicht.
azworkspace-person-more-asked = Dieser Computer fragt außerdem: { $question }
azworkspace-person-more = Antwort
azworkspace-forget-reason = { $name } von diesem Computer zu entfernen
azworkspace-forget-reason-with = Konto { $id } von diesem Computer zu entfernen
azworkspace-lock-told = AzWorkspace meldet Sie ab, wenn Sie es schließen oder wenn es länger als 5 Sekunden im Hintergrund ist.
azworkspace-lock-work = Was Sie gestartet haben, läuft weiter.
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
azworkspace-own-reason = zu bestätigen, dass { $name } Ihr Arbeitsbereich ist
azworkspace-recovery-title = Wiederherstellungscode
azworkspace-recovery-needed = Kein Wiederherstellungscode
azworkspace-recovery-there = Aufgeschrieben
azworkspace-recovery-make = Code erstellen
azworkspace-recovery-new = Code ersetzen
azworkspace-recovery-rest = { $count ->
    [one] 1 Schlüssel dieses Computers lässt sich mit dem Code noch nicht wiederherstellen
   *[other] { $count } Schlüssel dieses Computers lassen sich mit dem Code noch nicht wiederherstellen
}
azworkspace-recovery-copy-rest = Schlüssel aufnehmen
azworkspace-recovery-what = Mit diesem Code und einer Kopie dieses Ordners können Sie den Arbeitsbereich und seine Schlüssel auf einem anderen Computer wiederherstellen. Schreiben Sie den Code jetzt auf: Er wird nicht noch einmal gezeigt.
azworkspace-recovery-dead = Der Wiederherstellungscode gilt nicht mehr
azworkspace-recovery-files = Diese Zugänge kann der Code nicht wiederherstellen, weil sie als Dateien gespeichert sind: { $files }
azworkspace-recovery-left = Der Code gilt ab jetzt. Diese Schlüssel öffnet nur der ältere Code: { $keys }. Die ältere Datei ist { $file }.
azworkspace-recovery-not-back = Diese Schlüssel wurden nicht wiederhergestellt: { $keys }. Sie sind beschädigt, oder dieser Computer hat andere unter denselben Namen.
azworkspace-recovery-stores = Die Liste der Ablagen für Geheimnisse lässt sich nicht lesen, ihre Schlüssel würden fehlen. Es wurde kein Code erstellt.
azworkspace-recovery-code = Wiederherstellungscode
azworkspace-recovery-code-placeholder = XXXX-XXXX-XXXX-...
azworkspace-recovery-save = Code notiert
azworkspace-recovery-typed-other = Das ist nicht der Code oben. Tippen Sie ihn von Ihrem Papier ab.
azworkspace-recovery-made = Der Wiederherstellungscode gilt ab jetzt. Speichern Sie eine neue Sicherung: Eine ältere öffnet sich nur mit dem älteren Code.
azworkspace-recovery-enter = Wiederherstellungscode verwenden
azworkspace-recovery-go = Mit Code wiederherstellen
azworkspace-recovery-no-code = Ein Wiederherstellungscode hat 52 Buchstaben und Ziffern.
azworkspace-recovery-other-code = Dieser Code öffnet diese Datei nicht. Er gehört zu einem anderen Arbeitsbereich, oder er ist älter oder neuer als die Datei.
azworkspace-recovery-not-typed = Geben Sie Ihren Wiederherstellungscode ein.
azworkspace-copy-no-file = Wählen Sie die Datei mit der Sicherung.
azworkspace-recovery-foreign = Diese Datei gehört nicht zu Ihrem Wiederherstellungscode.
azworkspace-recovery-none-here = In diesem Ordner liegt keine Wiederherstellungsdatei.
azworkspace-recovery-not-read = { $path } ließ sich nicht lesen. Die Datei wurde nicht geändert.
azworkspace-recovery-failed = Der Wiederherstellungscode ließ sich nicht verwenden ({ $why }).
azworkspace-busy-recovery = Wiederherstellungscode wird aktualisiert
azworkspace-old-keys-title = Alte Schlüssel
azworkspace-old-keys-whose = Diese Schlüssel konnte bisher jedes Konto auf diesem Computer benutzen. Ab jetzt hat jedes Konto seine eigenen. Wem gehören sie?
azworkspace-old-keys-yours = Diese Schlüssel konnte bisher jedes Konto auf diesem Computer benutzen. Ab jetzt gehören sie Ihrem Konto. Das System fragt Sie um Erlaubnis.
azworkspace-old-keys-not-now = Nicht jetzt
azworkspace-old-keys-all = Alle Konten
azworkspace-old-keys-reason = Schlüssel den Konten zuzuordnen
azworkspace-busy-old-keys = Schlüssel werden zugeordnet
azworkspace-old-keys-line = { $count ->
    [one] 1 Schlüssel aus einer früheren Version gehört noch keinem Konto
   *[other] { $count } Schlüssel aus einer früheren Version gehören noch keinem Konto
}
azworkspace-old-keys-beside = Ihr Konto hat neuere Schlüssel mit demselben Namen und benutzt diese. Die älteren bleiben im Schlüsselbund: { $keys }.
azworkspace-old-keys-not-saved = Nicht enthalten, weil sie noch keinem Konto gehören: { $keys }
azworkspace-old-keys-elsewhere = Ein anderes Fenster hat diese Schlüssel gerade einem anderen Konto zugeordnet: { $keys }.
azworkspace-old-keys-in-use = Ihr Arbeitsbereich benutzt diesen Schlüssel.
azworkspace-old-keys-not-known = Ihr Arbeitsbereich ließ sich nicht vollständig lesen. Ob er diesen Schlüssel benutzt, ist nicht bekannt.
azworkspace-old-keys-not-yours = Ihr Arbeitsbereich benutzt diesen Schlüssel nicht. Er gehört vielleicht zu einem anderen Konto.
azworkspace-old-keys-signing-one = Die anderen Konten können die Einstellungen Ihrer Server dann nicht mehr ändern.
azworkspace-old-keys-asks = Der Schlüsselbund braucht für diesen Schlüssel Ihre Erlaubnis.
azworkspace-old-keys-not-read = Dieser Schlüssel ließ sich nicht lesen. Er wurde nicht geändert.
azworkspace-old-keys-not-written = Dieser Schlüssel ließ sich nicht für das Konto speichern. Der alte Eintrag wurde nicht geändert.
azworkspace-old-keys-not-removed = Das Konto hat diesen Schlüssel jetzt, der alte Eintrag ließ sich aber nicht entfernen.
azworkspace-old-keys-no-place = Das Konto hat zwei andere Schlüssel mit diesem Namen. Dieser wurde nicht geändert.
azworkspace-old-key-signing = Schlüssel, der die Einstellungen Ihrer Server signiert
azworkspace-old-key-ssh = SSH-Schlüssel { $name }
azworkspace-old-key-page = Schlüssel des privaten Links einer Seite
azworkspace-old-key-relay = Passwort für den Mailversand von { $name }
azworkspace-old-key-zone = Zugriff auf das DNS von { $name }
azworkspace-old-key-cloudflare = Zugriff auf Cloudflare
azworkspace-old-key-registrar = Zugriff auf Cloudflare zum Kauf von Domains
azworkspace-old-key-provider = Zugriff auf { $name }
azworkspace-old-key-servers = Zugriff auf die Server bei { $name }
azworkspace-old-key-support = Zugriff auf den Support von { $name }
azworkspace-team-title = Gemeinsamer Arbeitsbereich
azworkspace-team-alone = Diesen Arbeitsbereich können nur Sie öffnen.
azworkspace-team-share = Arbeitsbereich freigeben
azworkspace-team-share-what = Personen, Server, Websites und Regeln kommen in einen verschlüsselten Ordner, den alle Mitglieder lesen können. Schlüssel bleiben auf diesem Computer.
azworkspace-team-share-as = Sie geben ihn als { $name } frei.
azworkspace-team-in-folder = Ordner
azworkspace-team-read = { $place }, gelesen { $ago }
azworkspace-team-look = Jetzt prüfen
azworkspace-busy-team = Gemeinsamer Arbeitsbereich wird geprüft
azworkspace-team-wants-in = { $name } möchte als { $role } beitreten. Auf dem Bildschirm dort muss der Code { $code } stehen.
azworkspace-team-let-in = Zulassen
azworkspace-team-code-open = { $name } ist bis { $until } eingeladen
azworkspace-team-withdraw = Einladung zurückziehen
azworkspace-team-not-in = Nicht eingeladen
azworkspace-team-invite = Einladen
azworkspace-team-computers = Computer
azworkspace-team-this-computer = Dieser Computer
azworkspace-team-remove-computer = Entfernen
azworkspace-team-add-computer = Computer hinzufügen
azworkspace-team-leaving-title = Computer entfernen
azworkspace-team-leaving = Computer { $id } von { $name }, hinzugefügt am { $since }
azworkspace-team-leaving-replaced = Sie haben stattdessen einen anderen Computer. Die Links, die auf dem alten erstellt wurden, gelten weiter.
azworkspace-team-leaving-keep = Entfernen, Links behalten
azworkspace-team-leaving-lost = Er ist verloren, gestohlen oder verkauft. Links zu Dokumenten und Links, über die andere Dateien hinzufügen, enden, wenn sie auf ihm erstellt wurden.
azworkspace-team-leaving-end = Entfernen, Links beenden
azworkspace-team-leaving-this = Sie benutzen diesen Computer gerade. Links zu Dokumenten und Links, über die andere Dateien hinzufügen, enden, wenn sie auf ihm erstellt wurden. Um sie zu behalten, entfernen Sie ihn auf einem anderen Ihrer Computer.
azworkspace-team-leaving-others = Links zu Dokumenten und Links, über die andere Dateien hinzufügen, enden, wenn { $name } sie auf ihm erstellt hat. Nur { $name } kann sie behalten, auf einem anderen Computer.
azworkspace-team-leaving-views = Links, die Dateien nur zeigen, gelten in jedem Fall weiter.
azworkspace-team-leaving-gone = Der Computer ist nicht mehr im Arbeitsbereich.
azworkspace-team-since = Seit { $since }
azworkspace-team-since-by = Seit { $since }, hinzugefügt von { $by }
azworkspace-team-waiting = Sie sind beigetreten. Der Arbeitsbereich öffnet sich, sobald ein Administrator ihn auch geöffnet hat. Ihr Code ist { $code }.
azworkspace-team-ended = Sie gehören nicht mehr zu diesem Arbeitsbereich.
azworkspace-team-out = Dieser Computer wurde aus dem Arbeitsbereich entfernt, und seine Kopie wurde gelöscht.
azworkspace-team-code = Einladung
azworkspace-team-code-own = Öffnen Sie diese Einladung auf Ihrem anderen Computer. Sie gilt einmal und läuft nach sieben Tagen ab. Halten Sie sie geheim, sie ist so viel wert wie Ihr Schlüssel.
azworkspace-team-shared = Der Arbeitsbereich ist freigegeben. Laden Sie Personen auf der Seite Personen ein.
azworkspace-team-joined = Sie sind beigetreten. Der Arbeitsbereich öffnet sich, sobald ein Administrator ihn auch geöffnet hat.
azworkspace-team-moved = Neue Adresse: { $name }. Bestätigen Sie den Host-Schlüssel, bevor Sie den Server benutzen.
azworkspace-team-yourself-first = Fügen Sie zuerst Ihre eigene Adresse hinzu.
azworkspace-team-not-empty = Auf diesem Computer gibt es schon einen Arbeitsbereich. Treten Sie von einem Computer ohne Arbeitsbereich bei.
azworkspace-team-owner-only = Das können nur Inhaber des Arbeitsbereichs.
azworkspace-team-no-drive = Dieses Laufwerk ist nicht mehr in AzDrive auf diesem Computer.
azworkspace-team-place-down = Der Ordner des gemeinsamen Arbeitsbereichs antwortet nicht ({ $why }).
azworkspace-team-on-the-way = Einige Dateien des gemeinsamen Arbeitsbereichs sind noch auf dem Weg zu diesem Computer. Er öffnet sich, sobald sie da sind.
azworkspace-team-place-taken = In diesem Ordner gibt es schon einen gemeinsamen Arbeitsbereich. Bitten Sie um eine Einladung.
azworkspace-team-place-unfit = Dort lässt sich kein Arbeitsbereich freigeben ({ $why }).
azworkspace-team-failed = Der gemeinsame Arbeitsbereich ließ sich nicht lesen ({ $why }).
azworkspace-team-put-back = Die gemeinsame Liste auf dem Laufwerk wurde repariert. Einzelne Änderungen können fehlen.
azworkspace-team-other-state = Dieser Computer hatte eine andere Version des Arbeitsbereichs. Jetzt hat er die aktuelle. Prüfen Sie Ihre letzten Änderungen.
azworkspace-team-code-bad = Diese Einladung gilt nicht ({ $why }).
azworkspace-team-not-expected = { $name } steht nicht in der Liste der Personen oder ist schon beigetreten.
azworkspace-team-not-read = { $path } ließ sich nicht lesen. Solange das so ist, wird nichts geändert.
azworkspace-team-too-big = { $what } ist zu groß zum Teilen.
azworkspace-team-line-unreadable = Eine Änderung von jemand anderem ließ sich nicht lesen.
azworkspace-team-line-newer = Eine Änderung stammt von einer neueren Version dieser App ({ $version }).
azworkspace-team-nobody = Dieser Computer gehört nicht zum gemeinsamen Arbeitsbereich.
azworkspace-team-member-twice = Dieses Mitglied gehört schon zu einer anderen Person.
azworkspace-team-other-key = Jemand hat für { $name } einen anderen Host-Schlüssel bestätigt. Prüfen Sie ihn, bevor Sie den Server benutzen.
azworkspace-team-overtaken = { $name }: Jemand anderes hat das gleichzeitig geändert. Dessen Änderung gilt.
azworkspace-team-overtaken-rules = Jemand anderes hat gleichzeitig den Namen oder die Gruppenregeln geändert. Dessen Änderung gilt.
azworkspace-team-shut-out = Ein Administrator hat den Arbeitsbereich für Sie gesperrt. Entfernen Sie diese Person auf der Seite Personen.
azworkspace-team-owner-finishes = { $name } wurde entfernt. Zum Abschluss muss ein Inhaber den Arbeitsbereich einmal öffnen.
azworkspace-team-other-account = Dieser Arbeitsbereich gehört zu einem anderen Konto auf diesem Computer.
azworkspace-team-account-twice = Dieses Konto gehört schon zu einer anderen Person.
azworkspace-team-only-key = Nur { $name } hat den Schlüssel des gemeinsamen Arbeitsbereichs. Ohne diese Person kann ihn niemand mehr öffnen. Geben Sie den Arbeitsbereich in einem anderen Ordner neu frei, oder entfernen Sie die Person später.
azworkspace-team-no-key-yet = Dieser Computer hat den Schlüssel des gemeinsamen Arbeitsbereichs noch nicht. Er bekommt ihn, sobald ein Mitglied mit diesem Schlüssel AzWorkspace öffnet.
azworkspace-team-no-own-keys = Im Schlüsselbund dieses Computers fehlen die Schlüssel für den gemeinsamen Arbeitsbereich.
azworkspace-team-held-up = Eine Änderung von { $name } blockiert die gemeinsame Liste ({ $why }). Ein Computer mit neueren Daten repariert sie. Sonst entfernen Sie { $name } auf der Seite Personen.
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
azworkspace-team-stranger = { $name } kann den Arbeitsbereich öffnen, steht aber nicht in der Liste. Bleibt das so, entfernen Sie diese Person.
azworkspace-team-news = { $all }
azworkspace-invite-own-name = Ihr Name
azworkspace-invite-own-name-placeholder = Maria Berger
azworkspace-invite-own-name-missing = Geben Sie auch Ihren eigenen Namen ein.
azworkspace-invite-later = Später einladen
azworkspace-invite-go = Einladung erstellen
azworkspace-invite-came = { $name } ist dem Arbeitsbereich beigetreten.
azworkspace-invite-waits = Warten auf { $name }. Die Einladung gilt einmal, bis { $until }.
azworkspace-invite-step-who = Person
azworkspace-invite-step-place = Speicherort
azworkspace-invite-step-code = Einladung
azworkspace-invitation-copy = Einladung kopieren
azworkspace-invitation-share = Einladung teilen
azworkspace-invitation-text-by = { $by } lädt Sie in einen gemeinsamen Arbeitsbereich ein.
azworkspace-invitation-text-into = { $by } lädt Sie in den Arbeitsbereich "{ $team }" ein.
azworkspace-invitation-text-own = Damit öffnet sich der Arbeitsbereich als { $name }, auf einem weiteren Computer von Ihnen. Schicken Sie dies niemandem.
azworkspace-invitation-text-app = 1. Installieren Sie AzWorkspace: { $page }
azworkspace-invitation-text-paste = 2. Öffnen Sie es, wählen Sie "{ $button }" und fügen Sie dies ein:
azworkspace-invitation-text-until = Diese Einladung gilt einmal, bis { $until }. Geben Sie sie nicht weiter.
azworkspace-invitation-no-link = In diesem Text steht keine Einladung. Fügen Sie die ganze Nachricht ein.
azworkspace-invitation-cut = Diese Einladung ist nicht vollständig. Kopieren Sie die ganze Nachricht.
azworkspace-invitation-newer = Diese Einladung stammt aus einer neueren Version von AzWorkspace. Aktualisieren Sie zuerst die App.
azworkspace-join-link = Einladung
azworkspace-join-link-placeholder = azlin://join/...
azworkspace-join-by = { $by } lädt Sie ein
azworkspace-join-team = Arbeitsbereich
azworkspace-join-name = Ihr Name
azworkspace-join-until = Gilt bis
azworkspace-join-expected = Nehmen Sie nur eine Einladung an, die Sie erwarten.
azworkspace-join-no-drive = Fügen Sie zuerst in AzDrive das Laufwerk { $name } hinzu, oder wählen Sie hier den Ordner.
azworkspace-join-own-folder = Öffnen Sie zuerst selbst den Ordner { $path } und wählen Sie ihn dann hier.
azworkspace-join-step-link = Einladung
azworkspace-join-step-look = Details
azworkspace-team-code-used = Diese Einladung wurde schon benutzt. Bitten Sie um eine neue.
azworkspace-team-code-back = Diese Einladung wurde zurückgezogen. Bitten Sie um eine neue.
azworkspace-team-code-ended = Diese Einladung ist abgelaufen. Bitten Sie um eine neue.
azworkspace-team-code-other = Diese Einladung gehört zu einem anderen Arbeitsbereich als dem in diesem Ordner.
azworkspace-team-came = { $name } ist { $ago } beigetreten
azworkspace-team-tried = Jemand hat die Einladung von { $name } ein zweites Mal benutzt, { $ago }. Das wurde abgelehnt.
azworkspace-team-tried-read = Hinweis entfernen
azworkspace-team-invite-again = Neu einladen
azworkspace-standing-waits = Eingeladen bis { $until }
azworkspace-standing-ended = Einladung abgelaufen
azworkspace-standing-arrived = Wartet auf Zulassung
azworkspace-standing-in = Im Arbeitsbereich
azworkspace-model-person-name = Geben Sie den Namen der Person ein.
azworkspace-model-has-mailbox = { $name } hat schon ein Postfach.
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
azworkspace-copy-saved-without = Sicherung gespeichert: { $path }. Sie öffnet sich nur mit Ihrem aktuellen Wiederherstellungscode. Nicht darin sind: { $without }. Speichern Sie eine neue Sicherung, wenn Server oder Schlüssel dazukommen oder Sie den Code ersetzen.{ $shared ->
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
azworkspace-copy-order-here = Auf diesem Computer liegt schon eine Bestellung in { $path }. Es wurde nichts geändert.
azworkspace-copy-key-here = Auf diesem Computer liegt ein Schlüssel für einen Server, der noch eingerichtet wird: { $path }. Schließen Sie das ab oder brechen Sie es ab. Es wurde nichts geändert.
azworkspace-copy-not-in-yet = Sie sind noch nicht in diesem Arbeitsbereich.
azworkspace-copy-moves = Die Dateien haben sich beim Lesen geändert. Speichern Sie die Sicherung erneut.
azworkspace-copy-not-empty = In { $path } liegt schon ein Arbeitsbereich. Es wurde nichts geändert.
azworkspace-copy-failed = Die Sicherung ließ sich nicht verwenden ({ $why }).
azworkspace-busy-copy = Sicherung wird gespeichert
azworkspace-not-allowed = Das dürfen nur Admins und Inhaber des Arbeitsbereichs.

## SSH-Schlüssel (ws_sshkeys.rs, ws_sshkeys_ui.rs, ws_keys_ui.rs, ws_key_work.rs)

# SSH keys: the hybrid key, the steps of the hosting companies, the page of the keys
azworkspace-ssh-key-type-unknown = Diese Version von Azlin kennt { $suite } nicht als SSH-Schlüsseltyp.
azworkspace-ssh-key-test-failed = Der Anmeldetest auf { $host } ist fehlgeschlagen (Code { $code }).
azworkspace-ssh-key-add-failed = Neuer Schlüssel auf { $host } nicht eingetragen (Code { $code }).
azworkspace-ssh-hybrid-not-taken = { $host } hat den Post-Quanten-Schlüssel nicht angenommen ({ $reason }). Der Server behält seinen Ed25519-Schlüssel.
azworkspace-ssh-key-remove-failed = Alter Schlüssel auf { $host } nicht entfernt (Code { $code }).
azworkspace-check-auth-hybrid = Anmeldeschlüssel: { $type } (Post-Quanten)
azworkspace-check-auth-unknown = Anmeldeschlüssel: { $type }, OpenSSH-Version unbekannt
azworkspace-check-auth-can-upgrade = Anmeldeschlüssel: { $type }; OpenSSH { $version } nimmt Post-Quanten-Schlüssel
azworkspace-check-auth-classical = Anmeldeschlüssel: { $type }; Post-Quanten braucht OpenSSH 10.6 (Server: { $version })
azworkspace-ssh-upgraded = { $server } nutzt einen Post-Quanten-Schlüssel
azworkspace-ssh-classical-removed = Alter Schlüssel entfernt
azworkspace-ssh-classical-remove = Alten Schlüssel entfernen
azworkspace-ssh-classical-title = Alten Schlüssel entfernen
azworkspace-ssh-classical-ask = Möchten Sie den alten Schlüssel von { $server } entfernen?
azworkspace-ssh-classical-remove-yes = Entfernen
azworkspace-busy-audit = Schlüssel dieses Computers werden gelesen
azworkspace-hostkey-where = Steht beim Start in der Web-Konsole des Servers, in den Zeilen mit SHA256
azworkspace-paste-title = Schlüssel einfügen bei
azworkspace-paste-other-name = Anderer Anbieter
azworkspace-paste-other = Fügen Sie den Schlüssel unter „SSH-Schlüssel“ in den Einstellungen Ihres Anbieters ein
azworkspace-paste-open = { $company } öffnen
azworkspace-paste-checked = Geprüft am { $day }
azworkspace-paste-hetzner-1 = Öffnen Sie in der Hetzner Console Ihr Projekt und drücken Sie „Create Server“.
azworkspace-paste-hetzner-2 = Drücken Sie unter „SSH keys“ auf „Add SSH key“, fügen Sie den Schlüssel ein und geben Sie ihm einen Namen.
azworkspace-paste-hetzner-note = Hetzner trägt Schlüssel nur bei neuen Servern ein. Bei einem laufenden Server tragen Sie ihn mit dem Passwort ein.
azworkspace-paste-digitalocean-1 = Öffnen Sie „Settings“ und dort den Reiter „Security“.
azworkspace-paste-digitalocean-2 = Drücken Sie unter „SSH Keys“ auf „Add SSH Key“.
azworkspace-paste-digitalocean-3 = Fügen Sie den Schlüssel in „Public Key“ ein, geben Sie unter „Key Name“ einen Namen ein und drücken Sie „Add SSH Key“.
azworkspace-paste-vultr-1 = Öffnen Sie „Orchestration“, dann „SSH Keys“, und drücken Sie „Add SSH Key“.
azworkspace-paste-vultr-2 = Geben Sie dem Schlüssel einen Namen, fügen Sie ihn ein und drücken Sie „Add SSH Key“. Wählen Sie ihn beim Anlegen des Servers aus.
azworkspace-paste-vultr-note = Nur danach erstellte Server erhalten den Schlüssel
azworkspace-paste-linode-1 = Drücken Sie oben rechts auf Ihren Benutzernamen und wählen Sie „SSH Keys“.
azworkspace-paste-linode-2 = Drücken Sie „Add an SSH Key“, geben Sie einen Namen ein, fügen Sie den Schlüssel ein und drücken Sie „Add Key“.
azworkspace-paste-ovh-1 = Öffnen Sie in Ihrem Public-Cloud-Projekt „Project Management“, dann den Reiter „SSH keys“, und drücken Sie „Create an SSH key“.
azworkspace-paste-ovh-2 = Geben Sie unter „Name“ einen Namen ein, fügen Sie den Schlüssel unter „Key“ ein und drücken Sie „Add“.
azworkspace-paste-ovh-note = VPS und dedizierte Server: „Meine Dienste“, „SSH-Schlüssel“
azworkspace-paste-worldstream-1 = Öffnen Sie im Portal „Compute“, „Flexible VPS“, „Settings“ und fügen Sie den Schlüssel dort hinzu.
azworkspace-paste-worldstream-2 = Oder fügen Sie ihn im Formular „Create VPS“ im Abschnitt „User Account“ ein.
azworkspace-keys-column-name = Name
azworkspace-keys-column-used = Verwendet auf
azworkspace-keys-column-place = Ort
azworkspace-keys-column-made = Erstellt
azworkspace-keys-place-keychain = Schlüsselbund
azworkspace-keys-place-disk = Festplatte
azworkspace-keys-place-program = Anderes Programm
azworkspace-keys-any-host = Jeder Server
azworkspace-keys-not-known = Nicht bekannt
azworkspace-keys-looking = Schlüssel auf diesem Computer werden gesucht
azworkspace-keys-todo-broken = DSA ist nicht mehr sicher
azworkspace-keys-todo-too-short = Nur { $bits } Bit, nicht sicher
azworkspace-keys-todo-short = { $bits } Bit, empfohlen sind 3072
azworkspace-keys-todo-readable = Für andere Benutzer lesbar, ssh lehnt ihn ab
azworkspace-keys-todo-no-password = Ohne Passwort auf der Festplatte
azworkspace-keys-todo-still-on = Alter Schlüssel, noch auf { $server }
azworkspace-keys-todo-file-there = Im Schlüsselbund, und die Datei liegt noch auf der Festplatte
azworkspace-keys-todo-no-terminal = Terminal und git können diesen Schlüssel nicht verwenden
azworkspace-keys-config = { $count ->
    [one] SSH-Konfiguration: 1 Hinweis
   *[other] SSH-Konfiguration: { $count } Hinweise
}
azworkspace-keys-config-show = Anzeigen
azworkspace-keys-config-hide = Ausblenden
azworkspace-keys-config-folder = Andere Benutzer können den Ordner { $folder } öffnen
azworkspace-keys-config-missing = Der Schlüssel { $file } fehlt. Eingetragen für: { $hosts }
azworkspace-keys-config-unchecked = ssh prüft nicht, ob es der richtige Server ist. Eingetragen für: { $hosts }
azworkspace-keys-config-forward = Jeder Server darf Ihre Schlüssel verwenden, solange Sie angemeldet sind (ForwardAgent)
azworkspace-keys-back-button = Zurück
azworkspace-keys-kind-label = Typ
azworkspace-keys-kind-bits = { $kind }, { $bits } Bit
azworkspace-keys-fingerprint-label = Fingerabdruck
azworkspace-keys-public-title = Öffentlicher Schlüssel
azworkspace-keys-of-server-title = Schlüssel dieses Servers
azworkspace-audit-truncated = Es sind nicht alle Dateien aufgeführt

# SSH keys, part 2: a key of the keychain and its file, replacing a key, the password of a server
azworkspace-agent-key-not-kept = Der Schlüssel { $key } ist nicht im Schlüsselbund.
azworkspace-agent-key-unreadable = Der Schlüssel { $key } im Schlüsselbund ist nicht lesbar.
azworkspace-agent-socket-failed = Der Schlüssel-Agent kann { $path } nicht öffnen: { $reason }
azworkspace-busy-move = Schlüssel wird verschoben
azworkspace-busy-move-test = Anmeldung wird getestet
azworkspace-busy-rotate = Schlüssel wird ersetzt
azworkspace-busy-first-login = Anmeldung läuft
azworkspace-busy-lock = Server wird abgesichert
azworkspace-moved-write-back = Wieder als Datei ablegen
azworkspace-keymove-passphrase-wrong = Die Passphrase öffnet diesen Schlüssel nicht.
azworkspace-keymove-read-failed = { $path } nicht lesbar: { $reason }
azworkspace-keymove-store-mismatch = Der Schlüsselbund gab den Schlüssel von { $path } nicht unverändert zurück. Die Datei bleibt.
azworkspace-keymove-backup-passphrase-short = Die Passphrase braucht mindestens { $min } Zeichen.
azworkspace-keymove-backup-failed = Die Sicherung konnte nicht verschlüsselt werden.
azworkspace-keymove-backup-unreadable = Diese Datei ist keine Schlüsselsicherung.
azworkspace-keymove-backup-wrong-passphrase = Die Passphrase öffnet diese Sicherung nicht.
azworkspace-keymove-paper-unreadable = Dieser Code ist nicht lesbar. Prüfen Sie jede Vierergruppe.
azworkspace-keymove-config-failed = ssh-Konfiguration nicht geändert: { $reason }
azworkspace-keymove-write-back-failed = { $path } nicht geschrieben: { $reason }
azworkspace-keymove-written-back = Schlüssel in { $path } geschrieben
azworkspace-rotate-button = Schlüssel ersetzen
azworkspace-rotate-title = Schlüssel ersetzen
azworkspace-rotate-ask = Möchten Sie { $key } auf { $hosts } ersetzen?
azworkspace-rotate-loses = Andere Server kennen nur den alten Schlüssel. Er bleibt in der Liste, bis Sie ihn löschen.
azworkspace-rotate-yes = Ersetzen
azworkspace-rotate-done = { $key } ersetzt
azworkspace-rotate-kept = { $key } unverändert: von { $hosts } abgelehnt
azworkspace-rotate-older-first = Auf { $server } ist noch ein alter Schlüssel. Entfernen Sie zuerst diesen.
azworkspace-rotate-no-hosts = Für diesen Schlüssel ist kein Server bekannt.
azworkspace-rotate-too-many = Azlin ersetzt einen Schlüssel auf höchstens { $max } Servern auf einmal. Dieser liegt auf mehr Servern.
azworkspace-rotate-write-failed = { $path } nicht geschrieben: { $reason }
azworkspace-first-login-button = Mit Passwort eintragen
azworkspace-first-login-title = Mit Passwort anmelden
azworkspace-first-login-ask = Möchten Sie den Schlüssel mit dem Passwort auf { $server } eintragen?
azworkspace-first-login-password = Server-Passwort
azworkspace-first-login-password-placeholder = Passwort
azworkspace-first-login-yes = Schlüssel eintragen
azworkspace-first-login-done = Schlüssel auf { $server } eingetragen
azworkspace-password-off-no-dropin = sshd auf { $host } liest keinen Ordner sshd_config.d. Nichts geändert.
azworkspace-password-off-invalid = sshd auf { $host } hat die Änderung abgelehnt. Nichts geändert.
azworkspace-password-off-still-on = Eine andere Zeile der sshd-Konfiguration auf { $host } lässt Passwörter zu. Nichts geändert.
azworkspace-password-off-reload-failed = sshd auf { $host } nicht neu geladen. Nichts geändert.
azworkspace-key-show-whole = Ganzen Schlüssel zeigen
azworkspace-key-show-less = Weniger zeigen
azworkspace-key-new = Neuer Schlüssel
azworkspace-key-name = Name
azworkspace-key-name-placeholder = Laptop
azworkspace-key-name-empty = Geben Sie zuerst einen Namen ein.
azworkspace-keys-full = Die Liste hat { $max } Schlüssel, mehr passen nicht hinein. Löschen Sie zuerst einen.
azworkspace-key-put = Auf Server übertragen
azworkspace-key-put-done = Schlüssel ist auf { $server }
azworkspace-key-put-no-server = Es gibt noch keinen Server.
azworkspace-key-put-everywhere = Jeder Server hat diesen Schlüssel.
azworkspace-key-put-no-login = { $server }: Azlin kann sich dort noch nicht anmelden
azworkspace-key-put-type = { $server }: nimmt diese Art von Schlüssel nicht an
azworkspace-key-no-public = Der öffentliche Schlüssel ist nicht bekannt.
azworkspace-key-delete = Schlüssel löschen
azworkspace-key-delete-ask = { $key } löschen?
azworkspace-key-delete-files = Wird von diesem Computer gelöscht: { $files }
azworkspace-key-delete-locks = Sie können sich damit nicht mehr anmelden auf: { $servers }
azworkspace-key-delete-any = ssh verwendet ihn auch für jeden anderen Server.
azworkspace-key-delete-unknown = Azlin weiß nicht, welche Server er öffnet.
azworkspace-key-delete-waits = Er ist der Schlüssel für Ihren nächsten Server. Haben Sie den Server schon damit bestellt, können Sie sich dort nicht anmelden.
azworkspace-key-delete-yes = Löschen
azworkspace-key-deleted = Schlüssel gelöscht
azworkspace-key-delete-signs-in = Azlin meldet sich damit an auf: { $servers }. Ersetzen Sie ihn zuerst.
azworkspace-key-delete-records = Azlin erreicht damit noch: { $names }. Entfernen Sie diese zuerst.
azworkspace-key-delete-still-on = Er ist noch auf { $server }. Entfernen Sie ihn dort zuerst.
azworkspace-key-other-program = Ein anderes Programm verwahrt diesen Schlüssel.
azworkspace-key-delete-changed = { $path } enthält inzwischen einen anderen Schlüssel. Es wurde nichts gelöscht.
azworkspace-key-delete-failed = { $path } konnte nicht gelöscht werden: { $reason }
azworkspace-key-protect = Datei schützen
azworkspace-key-protect-folder = Ordner schützen
azworkspace-key-protect-failed = { $path } konnte nicht geschützt werden: { $reason }
azworkspace-keys-todo-replaced = Durch einen neueren Schlüssel ersetzt
azworkspace-key-replace-no-server = Für diesen Schlüssel ist kein Server bekannt.
azworkspace-key-replace-two-places = Dieser Schlüssel liegt an zwei Orten.
azworkspace-key-existing = Schlüssel aus der Liste
azworkspace-key-records-failed = azproxy nennt noch den alten Schlüssel: { $reason }
azworkspace-rotate-done-except = { $key } ersetzt. Der alte Schlüssel ist noch auf: { $hosts }
azworkspace-busy-key-put = Schlüssel wird übertragen
azworkspace-busy-key-delete = Schlüssel wird gelöscht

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
azworkspace-connect-addresses-count = Ein Hostname kann auf 1 bis { $most } Server zeigen.
azworkspace-connect-zone-pending = Cloudflare wartet noch auf die Nameserver von { $zone }: { $servers }
azworkspace-connect-records-in-the-way = Andere DNS-Einträge bei { $host }: { $records }
azworkspace-connect-orange-cloud = { $host } antwortet über den Proxy von Cloudflare: { $found }
azworkspace-connect-not-resolving = { $host } antwortet auch nach { $minutes } Minuten nicht. Es fehlt: { $missing }
azworkspace-connect-no-name-servers = Keine Nameserver für { $host }.
azworkspace-connect-port-80-closed = Port 80 der Server ist geschlossen.
azworkspace-connect-register-failed = { $host } nicht registriert: { $why }
azworkspace-connect-cert-failed = Kein Zertifikat für { $host }: { $why }
azworkspace-connect-cert-names = Für { $host } wurde kein Zertifikat bestellt: { $why }
azworkspace-connect-cert-later = Noch kein Zertifikat für { $host }: { $why }
azworkspace-pageconnect-button = Domain verbinden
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
azworkspace-pageconnect-no-target = Noch kein Server
azworkspace-pageconnect-source = Quelle
azworkspace-pageconnect-source-placeholder = Ordner, Website-Datei (.sdt) oder Link
azworkspace-pageconnect-source-missing = Geben Sie den Ordner, die Datei oder den Link der Website an.
azworkspace-pageconnect-start = Domain verbinden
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
azworkspace-busy-pageconnect-step = Domain wird verbunden
## The Overview's guide and its cards

azworkspace-want-title = Was möchten Sie zuerst tun?
azworkspace-want-info = Sie können das später in den Einstellungen ändern. Es geht nichts verloren.
azworkspace-want-office = Mail, Kalender und Dateien für meine Firma
azworkspace-want-team = Einen Verein, eine Familie oder ein Team einrichten
azworkspace-want-website = Eine Website veröffentlichen
azworkspace-want-software = Software schreiben und veröffentlichen
azworkspace-want-companies = Andere Firmen betreuen
azworkspace-want-companies-info = Jede Firma bekommt ein eigenes Konto. Sie wählen es beim Anmelden.
azworkspace-want-everything = Alles anzeigen
azworkspace-want-none = Wählen Sie mindestens eine Antwort.
azworkspace-want-setting = Bereiche in der Seitenleiste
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

azworkspace-guide-title = Nächste Schritte
azworkspace-guide-server = Server hinzufügen
azworkspace-guide-domain = Domain hinzufügen
azworkspace-tile-open = Öffnen
azworkspace-tile-people = { $count ->
    [0] Noch niemand
    [one] Eine Person
   *[other] { $count } Personen
}
azworkspace-tile-pages = { $count ->
    [0] Noch keine Website
    [one] Eine Website
   *[other] { $count } Websites
}

## Die großen Karten der Übersicht, für alle ohne eigene Server
azworkspace-plain-mail = Mail
azworkspace-plain-website = Website
azworkspace-plain-files = Dateien
azworkspace-plain-mailboxes = { $count ->
    [0] Noch kein Postfach
    [one] Ein Postfach
   *[other] { $count } Postfächer
}
azworkspace-plain-website-none = Noch keine Website
azworkspace-plain-website-show = Website anzeigen
azworkspace-plain-websites-show = Websites anzeigen
azworkspace-plain-files-none = Noch keine geteilten Dateien
azworkspace-plain-files-groups = { $count ->
    [one] Eine Gruppe
   *[other] { $count } Gruppen
}
azworkspace-plain-files-show = Gruppen anzeigen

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
azworkspace-pageconnect-dc-note = Ihr Browser öffnet die Seite des Anbieters, auf der Sie die DNS-Einträge bestätigen. Für das Zertifikat muss Port 80 erreichbar sein.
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
azworkspace-busy-pages-memory = Speichereinstellungen werden gespeichert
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
azworkspace-pages-memory-edit = Arbeitsspeicher ändern
azworkspace-save = Speichern

# AzCI-Verbund-Aktionen für Rechner
azworkspace-mesh-update-pull-only = { $name } aktualisiert sich selbst. Führen Sie dort `azci update --apply` aus.
azworkspace-mesh-remove-founder = { $name } hat den Eigentümerschlüssel und bleibt im Netzwerk. Führen Sie dort `azci leave` aus, um das Netzwerk zu beenden.
azworkspace-mesh-remove-owner-only = Nur der Computer mit dem Eigentümerschlüssel kann { $name } aus dem Netzwerk entfernen.

# Datenbank-SQL-Relay
azworkspace-busy-databases = Datenbank wird aktualisiert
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
azworkspace-databases-audit-empty = Noch keine Einträge im Prüfprotokoll.
azworkspace-databases-audit-entry = Nr. { $seq } · { $time } · { $action } · { $outcome } ({ $hash })
azworkspace-databases-audit-export-csv = Als CSV exportieren
azworkspace-databases-audit-export-json = Als JSON exportieren
azworkspace-databases-audit-exported = Das Prüfprotokoll wurde als { $format } exportiert und in die Zwischenablage kopiert.
azworkspace-databases-audit-intact = Das Protokoll ist bis Eintrag { $seq } vollständig und unverändert.
azworkspace-databases-audit-loading = Prüfprotokoll wird geladen…
azworkspace-databases-audit-unread = Das Protokoll wurde noch nicht gelesen.
azworkspace-databases-audit-tampered = Ab Eintrag { $seq } wurde das Protokoll verändert, oder es fehlen Einträge.
azworkspace-databases-audit-verify = Protokoll prüfen
azworkspace-databases-backend-failed = Die Server haben einen Datenbankfehler gemeldet. Das Protokoll nennt den Grund.
azworkspace-databases-backend-not-built = Diese Version von Azlin kann Datenbanken noch nicht mit { $what } verbinden.
azworkspace-databases-no-server = Noch kein Server hat { $host }. Veröffentlichen Sie zuerst die Website.
azworkspace-databases-missed = { $servers } hat die Änderung nicht übernommen. Versuchen Sie es erneut.
azworkspace-databases-gone-meanwhile = { $host } nutzt jetzt eine Datenbank, die nicht mehr in der Liste steht. Verbinden Sie die Website mit einer anderen.
azworkspace-databases-page-has-one = { $host } nutzt { $name }. Verbinden Sie die Website in der Zeile der Datenbank, die sie nutzen soll.
azworkspace-overview-empty = Noch nichts eingerichtet
azworkspace-server-change = Server ändern
azworkspace-server-change-title = Server ändern
azworkspace-model-server-programs = Auf { $name } läuft azproxy oder azci mit der jetzigen Adresse. Entfernen Sie den Server aus der Liste und fügen Sie ihn mit der neuen Adresse wieder hinzu.
azworkspace-domain-open = Öffnen
azworkspace-domain-remove = Aus der Liste entfernen
azworkspace-ask-domain-title = Domain entfernen?
azworkspace-ask-domain = Nur der Eintrag in der Liste wird entfernt. Die Domain { $name } und ihre DNS-Einträge ändern sich nicht.
azworkspace-ask-domain-go = Domain entfernen
azworkspace-close-unsaved = Nicht gespeichert
azworkspace-close-save = Speichern und schließen
azworkspace-close-question = AzWorkspace arbeitet noch
azworkspace-close-text = Wenn Sie jetzt schließen, wird die laufende Aufgabe abgebrochen.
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
azworkspace-left-mailbox-password = Das Passwort eines Postfachs wurde erstellt, während Sie abgemeldet waren. Es wurde nicht gezeigt und nicht gespeichert. Erstellen Sie unter „Postfächer“ ein neues.
azworkspace-left-site-password = Das Admin-Passwort einer Website wurde erstellt, während Sie abgemeldet waren. Es wurde nicht gezeigt und nicht gespeichert. Erstellen Sie ein anderes Admin-Passwort.
azworkspace-left-site-key = Ein Deploy-Schlüssel wurde erstellt, während Sie abgemeldet waren. Er wurde nicht gezeigt und nicht gespeichert. Widerrufen Sie ihn und legen Sie einen neuen an.
azworkspace-left-invitation = Eine Einladung wurde erstellt, während Sie abgemeldet waren. Sie wurde nicht gezeigt und nicht gespeichert. Erstellen Sie eine neue.
azworkspace-close-after = Danach schließen
azworkspace-close-now = Jetzt schließen
azworkspace-close-stay = Offen lassen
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
azworkspace-databases-bind-partial = { $host } nutzt jetzt die Datenbank, aber nicht auf diesen Servern: { $missed }.
azworkspace-databases-check = Verbindung prüfen
azworkspace-databases-check-failed = Keine Verbindung zu { $alias }.
azworkspace-databases-check-ok = Die Verbindung zu { $alias } funktioniert.
azworkspace-databases-done-bind = { $host } nutzt jetzt die Datenbank.
azworkspace-databases-done-secret = Das Passwort von { $host } wurde geändert.
azworkspace-databases-bind-silent = { $host } nutzt jetzt die Datenbank. { $silent } hat nicht geantwortet. Falls die Website auch dort liegt, verbinden Sie sie später noch einmal.
azworkspace-databases-secret-silent = Das Passwort von { $host } wurde geändert. { $silent } hat nicht geantwortet. Falls die Website auch dort liegt, setzen Sie das Passwort später noch einmal.
azworkspace-databases-secret-partial = Das Passwort von { $host } wurde geändert, aber nicht auf diesen Servern: { $missed }.
azworkspace-databases-bind-partial-silent = { $host } nutzt jetzt die Datenbank, aber nicht auf diesen Servern: { $missed }. { $silent } hat nicht geantwortet. Falls die Website auch dort liegt, verbinden Sie sie später noch einmal.
azworkspace-databases-secret-partial-silent = Das Passwort von { $host } wurde geändert, aber nicht auf diesen Servern: { $missed }. { $silent } hat nicht geantwortet. Falls die Website auch dort liegt, setzen Sie das Passwort später noch einmal.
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
azworkspace-view-site-monitor = Letzte 24 Stunden
azworkspace-view-site-versions = Versionen
azworkspace-view-site-health = Zustand
azworkspace-view-site-changes = Änderungen
azworkspace-busy-site = Server werden geprüft
azworkspace-site-failed = Die Server melden einen Fehler: { $why }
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
azworkspace-site-app-memory-no-answer = App-Dienst antwortet nicht
azworkspace-site-app-memory-not-known = Unbekannt
azworkspace-site-free = Frei gehalten
azworkspace-site-certificate = Zertifikat
azworkspace-site-days = { $days } Tage
azworkspace-site-no-certificate = Keines
azworkspace-site-self-signed = Selbst signiert, Besucher erhalten eine Warnung
azworkspace-site-ended = Abgelaufen
azworkspace-site-without = Ohne { $servers }
azworkspace-site-kept = Im Arbeitsspeicher
azworkspace-site-not-kept = Bei Bedarf geladen
azworkspace-site-keep = Im Arbeitsspeicher halten
azworkspace-site-release = Aus Arbeitsspeicher entfernen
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
azworkspace-numbers-robots = Anfragen von Bots
azworkspace-numbers-robots-count = { $count } Bots
azworkspace-numbers-sign-ins = Anmeldungen
azworkspace-numbers-top-pages = Meistgeöffnete Seiten
azworkspace-numbers-top-sites = Herkunft
azworkspace-numbers-others = Andere: { $count }
azworkspace-numbers-requests = Anfragen
azworkspace-numbers-from-memory = Aus dem Arbeitsspeicher
azworkspace-numbers-rendered = Neu erzeugt
azworkspace-numbers-in-browser = Im Browser
azworkspace-numbers-made = Anfragen nach Quelle
azworkspace-numbers-speed-most = 95 von 100 Antworten
azworkspace-numbers-sockets = Offene Sockets, Höchstwert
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
azworkspace-changes-unpinned = Nicht mehr im Arbeitsspeicher gehalten
azworkspace-changes-removed = Website entfernt
azworkspace-changes-settings = Servereinstellungen: { $more }
azworkspace-changes-owner-key = Neu: { $name }
azworkspace-changes-link = Steuerlink gesetzt
azworkspace-changes-no-link = Steuerlink entfernt
azworkspace-changes-network = Netzwerk { $name }: { $more }
azworkspace-changes-database = Datenbank { $name }: { $more }
azworkspace-changes-no-database = Datenbank getrennt
azworkspace-changes-database-settings = Datenbankeinstellungen: { $more }
azworkspace-changes-statements = Freigegebene Abfragen: { $name }
azworkspace-changes-statement-on = Abfrage { $name } freigegeben
azworkspace-changes-statement-off = Abfrage { $name } gesperrt
azworkspace-changes-secret = Geheimnis { $name } gespeichert
azworkspace-changes-other = { $text }
azworkspace-site-keys-title = Deploy-Schlüssel
azworkspace-site-keys-new = Neuer Schlüssel
azworkspace-site-keys-none = Keine Schlüssel
azworkspace-site-keys-name = Name
azworkspace-site-keys-name-ph = GitHub
azworkspace-site-keys-may = Erlaubt
azworkspace-site-keys-may-preview = Vorschauen
azworkspace-site-keys-may-ask = Live nach Freigabe
azworkspace-site-keys-may-live = Live
azworkspace-site-keys-time = Gültig für
azworkspace-site-keys-place = Nach dem Erstellen
azworkspace-site-keys-place-store = In Ablage speichern
azworkspace-site-keys-place-show = Einmal zeigen
azworkspace-site-keys-secret = Geheimnis
azworkspace-site-keys-secret-ph = AZPAGES_KEY
azworkspace-site-keys-repository = Repository
azworkspace-site-keys-repository-ph = Alle
azworkspace-site-keys-make = Schlüssel anlegen
azworkspace-site-keys-once = „{ $name }“, wird nur einmal gezeigt
azworkspace-site-keys-in-the-job = Im Job
azworkspace-site-keys-stop = Schlüssel widerrufen
azworkspace-site-keys-unused = Nie benutzt
azworkspace-site-keys-version = Version { $version }
azworkspace-site-keys-waits = Wartet auf Freigabe
azworkspace-site-keys-let = Live schalten
azworkspace-site-keys-no-name = Geben Sie einen Namen ein
azworkspace-site-keys-no-store = Es ist keine Ablage für Geheimnisse in Benutzung
azworkspace-site-keys-several-networks = Diese Website ist in mehreren Netzwerken: Verwenden Sie azproxy deploy-key
azworkspace-site-keys-taken = „{ $name }“ ist schon in der Ablage. Geben Sie einen anderen Namen ein
azworkspace-site-keys-running = Warten Sie, bis die vorige Änderung fertig ist
azworkspace-access-keys-ask = Diese Schlüssel ersetzen?
azworkspace-access-keys-yes = Schlüssel ersetzen
azworkspace-access-keys-no = Schlüssel behalten
azworkspace-access-keys-decide = Wählen Sie, ob die Deploy-Schlüssel ersetzt werden
azworkspace-site-keys-used = zuletzt benutzt { $date }
azworkspace-site-keys-by-owner = Vom Inhaber erstellt
azworkspace-site-keys-by = Angelegt von { $name }
azworkspace-site-keys-by-left = Angelegt von { $name }, nicht mehr dabei
azworkspace-site-keys-by-other = Von jemand anderem angelegt
azworkspace-site-keys-needed = „{ $name }“ wurde widerrufen. Die CI-Jobs damit brauchen einen neuen Schlüssel
azworkspace-site-keys-enough = Kein neuer Schlüssel nötig
azworkspace-site-keys-left-over = „{ $name }“ konnte nicht in der Ablage gespeichert werden. Widerrufen Sie den Schlüssel
azworkspace-site-keys-stored-done = „{ $name }“ ist gespeichert
azworkspace-site-keys-stored-without = „{ $name }“ ist gespeichert. Nicht aktualisiert: { $servers }
azworkspace-site-keys-stopped-done = „{ $name }“ ist widerrufen
azworkspace-site-keys-stopped-without = „{ $name }“ ist nicht überall widerrufen. Der Schlüssel gilt vielleicht noch auf: { $servers }. Diese Server widerrufen ihn, sobald sie wieder erreichbar sind.
azworkspace-site-keys-let-done = Version { $version } geht live
azworkspace-site-keys-let-without = Version { $version } ist nicht überall live. Es fehlt noch: { $servers }
azworkspace-ask-site-key-title = Schlüssel widerrufen?
azworkspace-ask-site-key = Jobs mit „{ $name }“ können nichts mehr hochladen, und die Vorschauen damit werden geschlossen.
azworkspace-ask-site-let-title = Live schalten?
azworkspace-ask-site-let = Version { $version } geht live und bekommt die Berechtigungen, die bei ihr aufgeführt sind.
azworkspace-busy-site-key-make = Schlüssel wird erstellt
azworkspace-busy-site-key-stop = Schlüssel wird widerrufen
azworkspace-busy-site-key-let = Wird live geschaltet
azworkspace-changes-deploy-keys = Deploy-Schlüssel: { $more }
azworkspace-changes-no-deploy-keys = Keine Deploy-Schlüssel
azworkspace-changes-key-preview = Vorschau von Version { $name }
azworkspace-busy-times = Laufzeiten werden geladen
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
azworkspace-times-machines = Runner

# Datenbanken: Erweitert
azworkspace-advdb-nothing = Diese Website hat noch keine Datenbank.
azworkspace-advdb-unknown = Noch keine Antwort der Server.
azworkspace-advdb-running = Eine Änderung dieser Datenbank läuft.
azworkspace-advdb-several-networks = Diese Website ist in mehreren Netzwerken. Stellen Sie ihre Datenbank mit azproxy in jedem davon ein.
azworkspace-advdb-elsewhere = Die Datenbankänderung für { $site } ist fertig. Das Ergebnis steht auf der Seite dieser Website.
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
azworkspace-answer-secret-unset = Ein Geheimnis der App ist nicht gesetzt
azworkspace-answer-app-starts = Die App startet gerade
azworkspace-answer-app-down = Die App antwortet nicht
azworkspace-answer-not-set-up = Die Website ist noch nicht eingerichtet
azworkspace-answer-not-seen = Unbekannt, welche Version dort zu sehen ist
azworkspace-answer-not-held-back = Neue Versionen gehen dort sofort online
azworkspace-answer-not-for-it = Nicht für diesen Server bestimmt
azworkspace-answer-no-database = Die Website hat dort keine Datenbank
azworkspace-answer-database = Die Datenbank antwortet nicht oder lehnt die Anmeldung ab
azworkspace-answer-statements = Freigegebene Abfragen laufen nicht
azworkspace-answer-statements-unasked = Unbekannt, ob die freigegebenen Abfragen laufen
azworkspace-answer-secrets = Geheimnisse der Website sind noch dort
azworkspace-answer-log = Das Protokoll wurde von jemand anderem geändert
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
azworkspace-outside-kept-back-count = { $count ->
    [one] Eine E-Mail aus Vorschauen nicht gesendet
   *[other] { $count } E-Mails aus Vorschauen nicht gesendet
}
azworkspace-outside-kept-back-unknown = E-Mails aus Vorschauen: Anzahl nicht lesbar
azworkspace-outside-save = Speichern
azworkspace-outside-saved = Mailserver auf allen Servern gespeichert.
azworkspace-outside-off = Mailserver entfernen
azworkspace-outside-off-done = Mailserver auf allen Servern entfernt.
azworkspace-outside-to = Testmail an
azworkspace-outside-to-ph = sie@example.org
azworkspace-outside-test = Testmail senden
azworkspace-outside-last = Letzte E-Mails
azworkspace-outside-line = { $what }, an { $to }
azworkspace-outside-running = Eine Änderung dieses Mailservers läuft.
azworkspace-outside-elsewhere = Die Mailserver-Änderung für { $site } ist fertig. Das Ergebnis steht auf der Seite dieser Website.
azworkspace-outside-missing = Geben Sie Mailserver und Absender ein.
azworkspace-outside-save-first = Speichern Sie zuerst. Der Test verwendet die gespeicherten Einstellungen.
azworkspace-outside-no-address = Geben Sie eine E-Mail-Adresse für den Test ein.
azworkspace-outside-sent = Gesendet
azworkspace-outside-held = Vorschau, nicht gesendet
azworkspace-outside-changing = Nicht gesendet: Die Version wurde gerade gewechselt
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
azworkspace-outside-hosts-here = Zeigt auf diesen Server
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
azworkspace-ask-outside = { $site } kann dann keine E-Mails mehr senden.

# ---- questions before something that cannot be taken back, and what was missing (21 December) ----

azworkspace-ask-title = Fortfahren?
azworkspace-ask-other = Das kann nicht rückgängig gemacht werden.
azworkspace-ask-go = Fortfahren
azworkspace-ask-server-title = Server entfernen
azworkspace-ask-server = Entfernt { $name } aus der Liste. Die Zuordnungen zu Schlüssel, Websites, Netzwerken und Mail entfallen ebenfalls. Der Server selbst läuft weiter.
azworkspace-ask-server-go = Entfernen
azworkspace-ask-mode-title = Hosting ändern
azworkspace-ask-mode = Dann liefern Ihre Server { $page } aus. Der Freigabe-Link wird entfernt.
azworkspace-ask-mode-go = Ändern
azworkspace-ask-link-title = Freigabe-Link entfernen
azworkspace-ask-link = Der Link zu { $page } funktioniert dann nicht mehr.
azworkspace-ask-link-go = Entfernen
azworkspace-ask-own-key-title = Neuen Schlüssel erstellen?
azworkspace-ask-own-key = Azlin benutzt Ihren eigenen Schlüssel für diesen Server nicht mehr. Kennt der Server nur Ihren Schlüssel, fügen Sie den neuen dort hinzu.
azworkspace-ask-setup-title = Einrichtung neu beginnen
azworkspace-ask-setup = Die Antworten der Einrichtung werden gelöscht. Server und Domains bleiben.
azworkspace-ask-setup-go = Einrichtung neu beginnen
azworkspace-ask-relay-title = Ohne Relay senden?
azworkspace-ask-relay = E-Mails von { $domain } verlassen Ihren Server dann direkt. Der Schlüssel des Relays wird hier gelöscht.
azworkspace-ask-sync-title = E-Mails vom Server löschen?
azworkspace-ask-sync = Jede E-Mail von { $address } wird vom Server gelöscht, sobald ihre Kopie im Speicher geprüft ist.
azworkspace-ask-sync-go = Nach Sicherung löschen
azworkspace-ask-sync-old = Die alten E-Mails von { $address } werden vom Server gelöscht, sobald ihre Kopie im Speicher geprüft ist.
azworkspace-ask-dashboard-title = Dashboard löschen?
azworkspace-ask-dashboard = { $name } und die Anordnung der Panels werden gelöscht. Die Messwerte bleiben.
azworkspace-ask-rule-title = Regel löschen?
azworkspace-ask-rule = { $name } und die Warnungen dazu werden gelöscht. Der Verlauf bleibt.
azworkspace-ask-panel-title = Panel entfernen?
azworkspace-ask-panel = { $name } verschwindet aus diesem Dashboard. Die Messwerte bleiben.
azworkspace-ask-team-title = Neu freigeben
azworkspace-ask-team = Dieser Computer verlässt die gemeinsame Liste, die er nicht öffnen kann. Die Liste im Ordner wird nicht gelöscht. Alles, was dieser Computer vom Arbeitsbereich hat, bleibt erhalten. Wählen Sie einen anderen Ordner, und laden Sie alle neu ein.
azworkspace-ask-team-go = Neu freigeben
azworkspace-ask-is-me-title = Ihr Eintrag?
azworkspace-ask-is-me = Ihr Konto wird zu { $name }, Inhaber dieses Arbeitsbereichs.
azworkspace-ask-owner-title = Inhaber entfernen?
azworkspace-ask-owner = { $name } wird jetzt informiert und kann 48 Stunden lang widersprechen. Danach können Sie { $name } entfernen.
azworkspace-ask-not-me-title = Nicht Ihr Eintrag?
azworkspace-ask-not-me = { $name } wird Mitglied, ohne Konto. Die Schlüssel auf Servern, die bei { $name } vermerkt sind, werden entfernt. Der Arbeitsbereich gehört weiter Ihnen.
azworkspace-server-confirm = Server bestätigen
azworkspace-ob-again-scan = Erneut versuchen
azworkspace-hostkey-set-up-again = Wurde der Server neu aufgesetzt? Entfernen Sie den Server und fügen Sie ihn neu hinzu.
azworkspace-mesh-host-key-changed = Der Host-Schlüssel von { $host } hat sich geändert, seit Sie ihn bestätigt haben. Es wurde nichts gesendet.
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
azworkspace-fleet-runner-none = Die Version enthält noch keinen App-Dienst für diesen Server.
azworkspace-fleet-runner-user = azproxy läuft dort als Benutzer. Der App-Dienst braucht eine Installation mit root oder sudo.
azworkspace-fleet-runner-old = Zuerst den Server aktualisieren
azworkspace-fleet-back = Update rückgängig machen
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
azworkspace-fleet-outdated-tag = { $program }, veraltet
azworkspace-fleet-stopped-tag = { $program }, angehalten
azworkspace-fleet-list-tag = Serverliste vom { $date }
azworkspace-fleet-line = { $count ->
    [one] Ein Server ist veraltet.
   *[other] { $count } Server sind veraltet.
}
azworkspace-fleet-others = Auch in diesem Netzwerk: { $servers }
azworkspace-fleet-app-newer = AzWorkspace { $version } ist verfügbar
azworkspace-fleet-app-first = Zuerst AzWorkspace auf { $version } aktualisieren
azworkspace-fleet-app-update = AzWorkspace aktualisieren
azworkspace-fleet-needs-newer = Zuerst AzWorkspace aktualisieren
azworkspace-fleet-no-release = Die Versionsliste ließ sich nicht laden. Prüfen Sie es später erneut.
azworkspace-fleet-no-key = Diese Version von AzWorkspace kann keine Updates prüfen: Der Schlüssel dafür fehlt.
azworkspace-fleet-unreachable = Antwortet nicht
azworkspace-fleet-failed = Die Server haben einen Fehler gemeldet. Der Grund steht im Verlauf.
azworkspace-fleet-host-key = Zuerst den Server bestätigen.
azworkspace-fleet-denied = Der Server hat den Schlüssel nicht angenommen.
azworkspace-fleet-other-key = Dieser Computer hat schon einen anderen Eigentümerschlüssel. Es wurde nichts importiert.
azworkspace-fleet-no-home = In diesem Ordner sind keine azproxy-Server.
azworkspace-fleet-left-missed = { $servers } hat die neue Serverliste nicht bekommen. Senden Sie sie unter Updates erneut.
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
azworkspace-fleet-other-owner = Hinzugefügt. Dieser Server wird mit dem Schlüssel eines anderen Computers gesteuert. Importieren Sie den azproxy-Ordner von dort.
azworkspace-fleet-keys-title = Schlüssel importiert
azworkspace-fleet-keys = Die Schlüssel liegen jetzt im Schlüsselbund. Der Ordner enthält sie noch unverschlüsselt.
azworkspace-fleet-keys-delete = Schlüsseldateien löschen
azworkspace-fleet-keys-keep = Behalten
azworkspace-fleet-keys-deleted = Die Schlüsseldateien sind gelöscht.
azworkspace-fleet-step-updating = Wird aktualisiert …
azworkspace-fleet-step-preparing = App-Dienst wird installiert …
azworkspace-fleet-step-watching = Websites werden geprüft …
azworkspace-fleet-step-updated = Aktualisiert
azworkspace-fleet-step-current = Schon aktuell
azworkspace-fleet-step-taken-back = Update zurückgenommen
azworkspace-fleet-step-failed = Nicht geändert
azworkspace-fleet-step-broken = Antwortet nach dem Rollback nicht
azworkspace-fleet-step-unknown = Programm unbekannt
azworkspace-fleet-step-no-program = Kein passendes Programm in der Version
azworkspace-fleet-step-skipped = Nicht aktualisiert
azworkspace-fleet-why-service = Update zurückgenommen: { $service } lief nicht stabil
azworkspace-fleet-why-site = Update zurückgenommen: { $site } antwortete nicht mehr
azworkspace-fleet-why-other = Update zurückgenommen
azworkspace-fleet-done = Aktuell: { $network }
azworkspace-fleet-stopped = Die Aktualisierung ist auf { $server } fehlgeschlagen. Auf allen Servern läuft wieder die vorherige Version.
azworkspace-fleet-broken = { $server } antwortet nach dem Rollback nicht. Prüfen Sie den Server.
azworkspace-fleet-not-known = Azlin konnte nicht feststellen, welche Version jetzt auf { $server } läuft. Prüfen Sie den Server, der Grund steht im Verlauf.
azworkspace-fleet-no-program = Die Version enthält kein Programm für { $server }.
azworkspace-fleet-back-done = Vorherige Version wiederhergestellt: { $network }
azworkspace-fleet-back-failed = Der Rollback ist auf { $server } fehlgeschlagen.
azworkspace-fleet-list-done = { $network } hat die Serverliste vom { $date }.
azworkspace-fleet-list-missed = Die Serverliste vom { $date } hat { $servers } nicht erreicht.
azworkspace-busy-fleet-look = Server werden geprüft
azworkspace-busy-fleet-update = Server werden aktualisiert
azworkspace-busy-fleet-runner = App-Dienst wird installiert …
azworkspace-busy-fleet-back = Update wird rückgängig gemacht
azworkspace-busy-fleet-import = azproxy-Ordner wird importiert
azworkspace-busy-fleet-adopt = Server wird gelesen
azworkspace-busy-fleet-list = Serverliste wird gesendet

# ---- open a .sdt file (21 December) ----

azworkspace-file-open = Website-Datei öffnen …
azworkspace-file-title = Website
azworkspace-file-version = Version
azworkspace-file-publisher = Herausgeber
azworkspace-file-size = Größe
azworkspace-file-needs-runner = Braucht den App-Dienst
azworkspace-file-runner-missing = Braucht den App-Dienst, den kein Server dieses Netzwerks hat
azworkspace-file-needs-database = Braucht eine Datenbank
azworkspace-file-no-servers = Noch kein Server. Zuerst einen hinzufügen.
azworkspace-file-push = Website bereitstellen
azworkspace-file-push-again = Erneut bereitstellen
azworkspace-file-copying = Wird kopiert …
azworkspace-file-checking = Wird geprüft …
azworkspace-file-done = Live
azworkspace-file-failed = Fehlgeschlagen
azworkspace-file-unsure = Keine Antwort
azworkspace-file-pushed = Version { $version } ist auf { $host } live.
azworkspace-file-missed = { $servers } hat die Website nicht übernommen. Stellen Sie sie erneut bereit.
azworkspace-file-may-have = Keine Antwort von { $servers }: Die Website ist dort vielleicht live. Stellen Sie sie erneut bereit.
azworkspace-file-missed-and-may-have = { $servers } hat die Website nicht übernommen. Keine Antwort von { $unsure }: Die Website ist dort vielleicht live. Stellen Sie sie erneut bereit.
azworkspace-file-heading = Datei
azworkspace-file-changed = Neue Version auf der Festplatte
azworkspace-file-review = Neue Version anzeigen
azworkspace-file-gone = { $file } gibt es nicht mehr
azworkspace-file-find = Datei wählen …
azworkspace-file-other = Die Datei hat sich seit dem Öffnen geändert. Öffnen Sie sie erneut.
azworkspace-file-missing = Unter { $path } liegt keine Datei. Wählen Sie die Datei erneut.
azworkspace-file-old-form = { $path } hat das alte Format. Verpacken Sie die Website neu.
azworkspace-file-not-signed = Die Signatur von { $path } ist nicht gültig. Holen Sie die Datei noch einmal vom Herausgeber.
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
azworkspace-pageconnect-open-updates = Updates öffnen
azworkspace-busy-pageconnect-look = Zertifikat wird geprüft
azworkspace-connect-cert-not-said = { $server } hat nicht geantwortet oder hat { $host } nicht.
azworkspace-connect-fix-send-token = Der DNS-Nachweis braucht Ihr Cloudflare-Token auf den Servern. Sie behalten es, um das Zertifikat zu erneuern, bis Sie unter Websites „Erneuerung beenden“ drücken. Nehmen Sie ein Token nur für diese Zone.
azworkspace-pageconnect-send-token = Token senden
azworkspace-sitecert-stop = Erneuerung beenden
azworkspace-connect-stop-failed = Erneuerung von { $host } nicht beendet: { $why }
azworkspace-ask-renewal-title = Erneuerung beenden?
azworkspace-ask-renewal = Die Server erneuern das Zertifikat von { $host } nicht mehr und löschen das Cloudflare-Token dafür, falls es eines gibt. Das Zertifikat gilt, bis es abläuft.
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
azworkspace-access-pages-after = Diese Versionen gingen live, bevor der Server vom Entzug des Zugangs wusste: { $names }. Prüfen Sie sie.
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
azworkspace-access-hand-server-settings = Die SSH-Einstellungen dieses Servers ließen sich nicht lesen. Prüfen Sie sie.
azworkspace-access-hand-site = { $host }: Besucher melden sich über { $mode } an, nicht über eine Liste. Sperren Sie die Person dort.
azworkspace-access-hand-rooms = Links zu Besprechungs- und Chaträumen: neue Räume anlegen
azworkspace-access-hand-links = Links zu Dateien laufen von selbst ab
azworkspace-access-hand-drive-key = Neuer Schlüssel für das Laufwerk { $name }: Jedes andere Gerät braucht eine neue Einladung
azworkspace-access-open-missed = { $names } hat die Änderung nicht übernommen. Dort ist der Zugang noch offen.
azworkspace-access-open-left = { $count ->
    [one] 1 Eintrag ist noch da: { $names }
   *[other] { $count } Einträge sind noch da: { $names }
}
azworkspace-access-last-admin = Das ist der letzte Admin. Ernennen Sie zuerst einen anderen.
azworkspace-access-not-yourself = Sie können sich nicht selbst entfernen. Das muss ein anderer Admin tun.
azworkspace-access-successor-needed = Wählen Sie, wer übernimmt.
azworkspace-access-successor-you = Fügen Sie zuerst Ihre eigene Adresse hinzu, damit Sie übernehmen können.
azworkspace-access-successor-wrong = Diese Person kann nicht übernehmen.
azworkspace-access-device-empty = Für { $device } ist kein Zugang bekannt.
azworkspace-access-not-by-hand = Das lässt sich nicht von Hand als erledigt markieren. Drücken Sie „Erneut versuchen“.
azworkspace-access-server-gone = Der Server ist nicht mehr im Arbeitsbereich. Der Zugang dort wurde nicht entzogen.
azworkspace-access-address-kept = Das Postfach { $address } wird für { $name } aufbewahrt. Geben Sie zuerst die Adresse frei.
azworkspace-access-address-leaving = Der Zugang von { $address } wird noch entzogen.
azworkspace-access-limit-jobs = Zu viele offene Punkte: höchstens { $max }. Schließen Sie zuerst einige ab.
azworkspace-access-limit-holdings = Zu viele Einträge: höchstens { $max }.
azworkspace-access-mail-admin = Der Mailserver hat sein altes Administratorpasswort behalten ({ $detail }).
azworkspace-access-shell-answer = Der Server hat seine Schlüssel nicht aufgelistet ({ $detail }).
azworkspace-access-shell-keep = Der Schlüssel dieses Computers ist nicht auf dem Server. Es wurde nichts geändert.
azworkspace-access-shell-own = Das ist der Schlüssel dieses Computers. Er bleibt.
azworkspace-access-shell-ours = AzWorkspace nutzt dieses Konto selbst. Seine Programme lassen sich hier nicht beenden.
azworkspace-access-shell-unread = Die Schlüssel dieser Konten ließen sich nicht lesen: { $names }
azworkspace-access-shell-settings = Die SSH-Einstellungen des Servers ließen sich nicht lesen. Prüfen Sie, ob er andere Schlüsseldateien liest.
azworkspace-access-log-failed = Zugangsprotokoll nicht schreibbar: { $path }
azworkspace-access-log-big = Zugangsprotokoll zu groß: { $path }

# ---- Zugang: die Ansichten ----
azworkspace-busy-access = Zugang wird geprüft
azworkspace-access-check = Zugang prüfen
azworkspace-access-sheet = Zugang
azworkspace-access-sheet-change = Zugang entziehen
azworkspace-access-sheet-owner = Wem gehört das?
azworkspace-access-sheet-lost = Verlorenes Gerät
azworkspace-access-sheet-places = Nur für diese Gruppe
azworkspace-access-plan-goes = Endet jetzt
azworkspace-access-plan-foreign = Für andere erstellt, vielleicht von dieser Person
azworkspace-access-plan-hand = Von Hand zu tun
azworkspace-access-plan-later = Azlin versucht es weiter, bis es erledigt ist.
azworkspace-access-foreign-goes = Entfernen
azworkspace-access-foreign-stays = Behalten
azworkspace-access-item-admin = Administratorpasswort und Tokens. Apps, die ohne Passwort angemeldet sind, melden sich neu an.
azworkspace-access-item-previews = Alle Vorschau-Links
azworkspace-access-item-order-key = { $name }: Schlüssel für Aufträge an den Server
azworkspace-access-item-app-password = App-Passwort
azworkspace-access-item-api-key = API-Schlüssel
azworkspace-access-item-mail-app = App mit Mail-Anmeldung
azworkspace-access-successor = Wer übernimmt?
azworkspace-access-cannot = Schon kopierte Dateien und Programme, die auf einem Server zurückbleiben, behält die Person.
azworkspace-access-looking = { $count ->
    [one] 1 Dienst wird geprüft
   *[other] { $count } Dienste werden geprüft
 }
azworkspace-access-wait = Es werden noch Dienste geprüft.
azworkspace-access-hours = { $count ->
    [one] Anmeldung gilt höchstens 1 Stunde
   *[other] Anmeldung gilt höchstens { $count } Stunden
}
azworkspace-access-links-until = Links zu Dateien laufen bis { $day } von selbst ab
azworkspace-access-go-on = Zugang entziehen
azworkspace-access-open-title = Zugang noch offen
azworkspace-access-line = { $count ->
    [one] Zugang entziehen: noch 1 Schritt
   *[other] Zugang entziehen: noch { $count } Schritte
}
azworkspace-access-all-done = Alle Schritte erledigt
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
azworkspace-access-confirm = Als erledigt markieren
azworkspace-access-state-done = Beendet
azworkspace-access-state-said = Als erledigt markiert
azworkspace-access-state-running = Läuft
azworkspace-access-state-waiting = Wartet
azworkspace-access-state-hand = Von Hand
azworkspace-access-state-ends = Läuft von selbst ab
azworkspace-access-state-open = Noch offen
azworkspace-access-kept-title = Aufbewahrte Postfächer
azworkspace-access-kept-for = Für { $name }
azworkspace-access-new-password = Neues Passwort
azworkspace-access-release = Adresse freigeben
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
azworkspace-access-holds = Hat Zugang zu
azworkspace-access-change = Besitzer ändern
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
azworkspace-access-log-owner = Ist jetzt Inhaber
azworkspace-access-log-asked-to-go = Kann nach 48 Stunden entfernt werden
azworkspace-access-log-stays = Bleibt Inhaber
azworkspace-access-log-not-owner = Gehört nicht mehr zum Konto des Arbeitsbereichs
azworkspace-access-log-handed-over = Neues Passwort für die Nachfolge
azworkspace-access-log-released = Adresse freigegeben
azworkspace-access-log-spared = Bewusst behalten
azworkspace-access-log-started-again = Wieder gestartet
azworkspace-access-log-by = Von { $name }
azworkspace-access-log-whole = { $count ->
    [one] 1 Eintrag, unverändert
   *[other] { $count } Einträge, unverändert
}
azworkspace-access-log-missing = { $count ->
    [one] Ein Eintrag wurde von diesem Computer signiert und fehlt in seiner Datei
   *[other] { $count } Einträge wurden von diesem Computer signiert und fehlen in seiner Datei
}
azworkspace-access-log-broken = Zeile { $line } wurde geändert oder fehlt
azworkspace-access-rule-nowhere = Noch nicht aktiv
azworkspace-access-hand-forwarding = Weiterleitungen, Verteiler, Hooks, Relays und Mail-Kopien prüfen, die diese Person eingerichtet haben kann
azworkspace-access-item-mail-grant = Angemeldete App oder Gerät
azworkspace-access-foreign-effect = Wer einen entfernten Zugang benutzt, muss sich neu anmelden.
azworkspace-access-foreign-all-go = Alle entfernen
azworkspace-access-foreign-all-stay = Alle behalten
azworkspace-access-hand-ways = Prüfen Sie die anderen Anmeldewege auf diesem Server
azworkspace-access-ends-sessions = { $count ->
    [0] Keine offene Sitzung
    [one] Beendet 1 Sitzung
   *[other] Beendet { $count } Sitzungen
}
azworkspace-access-ends-its-sessions = Beendet die Sitzungen des Schlüssels
azworkspace-access-ends-only-sessions = Nur Sitzungen des Schlüssels
azworkspace-access-ends-all = Beendet alle Programme von { $name }
azworkspace-access-shared = Auch andere nutzen { $name }
azworkspace-access-shared-started = Ein Programm, das diese Person als { $name } gestartet hat, läuft vielleicht noch
azworkspace-access-stops-services = Dienste, die enden: { $names }
azworkspace-access-stops-services-unread = Die Dienste von { $name } ließen sich nicht lesen
azworkspace-access-stops-jobs = Cron- und at-Aufträge, die enden: { $names }
azworkspace-access-stops-jobs-unread = Die Cron- und at-Aufträge von { $name } ließen sich nicht lesen
azworkspace-access-stops-sites = Websites, die enden: { $names }
azworkspace-access-stops-sites-unread = Die Websites von { $name } ließen sich nicht lesen
azworkspace-access-stops-root-jobs = Ändern Sie diese Cron-Dateien selbst: { $names }
azworkspace-access-stops-none = { $name } hat keine Dienste, Aufträge oder Websites
azworkspace-access-stopped = Gestoppt, bis Sie es wieder starten: { $names }
azworkspace-access-stopped-title = Gestoppte Programme
azworkspace-access-start-again = Wieder starten
azworkspace-access-start-left = Nicht gestartet: { $names }
azworkspace-access-start-not-now = Die Programme von { $name } können jetzt nicht starten
azworkspace-busy-access-start = Programme werden gestartet
azworkspace-access-open-remains = Läuft noch oder kann wieder starten: { $names }
azworkspace-access-open-remains-unread = Es ließ sich nicht prüfen, was noch als { $names } läuft.
azworkspace-access-hand-wrote-back = Der Schlüssel ist wieder da. Ein Programm schreibt ihn neu: { $names }
azworkspace-access-open-sessions-unread = Die offenen Sitzungen des Servers ließen sich nicht lesen.
azworkspace-access-open-sessions = { $count ->
    [one] Es ist nicht bekannt, wer diese Sitzung geöffnet hat: { $names }
   *[other] Es ist nicht bekannt, wer diese { $count } Sitzungen geöffnet hat: { $names }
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
azworkspace-runs-stop = Ausführung stoppen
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
# $host: the server of the repository, such as github.com
azworkspace-ci-results-label = Ergebnisse neuer Commits bei { $host } zeigen
azworkspace-ci-results-not-read = Die Einstellung für Ergebnisse kann nicht gelesen werden: { $why }
azworkspace-ci-results-not-kept = Die Einstellung für Ergebnisse wurde nicht gespeichert: { $why }
# What the azci.json of a repository opens, before a person allows it
azworkspace-ci-allow-first-heading = Dieses Repository erlauben?
# $host: a host such as ziglang.org, new in azci.json
azworkspace-ci-allow-host-heading = { $host } neu erlauben?
azworkspace-ci-allow-more-heading = { $count ->
    [one] 1 Änderung erlauben?
   *[other] { $count } Änderungen erlauben?
}
azworkspace-ci-server-title = CI
azworkspace-ci-server-repository = Repository
azworkspace-ci-server-repository-placeholder = https://github.com/firma/projekt
azworkspace-ci-server-connect = Verbinden
azworkspace-ci-server-fetching = Der Server holt das Repository …
azworkspace-ci-server-key = Diesen Schlüssel beim Repository { $name } eintragen
azworkspace-ci-server-key-page = { $name } öffnen
azworkspace-ci-server-host-key = { $name } hat den Schlüssel { $print } gezeigt. Vergleichen Sie ihn mit dem Ihres Git-Servers.
azworkspace-ci-server-host-key-not-read = Der Server hat nicht gesagt, welchen Schlüssel { $name } gezeigt hat.
azworkspace-ci-server-no-workflows = Der Hauptbranch hat keine Workflows (.github/workflows).
azworkspace-ci-server-allow = Erlauben und starten
azworkspace-ci-server-start = Starten
azworkspace-ci-server-other = Anderes Repository
azworkspace-ci-server-starting = Wird gestartet …
azworkspace-ci-server-started = { $name } läuft bei jedem Push.
azworkspace-ci-server-address-wrong = Das ist keine Adresse eines Repositorys.
azworkspace-ci-server-failed = Das hat nicht geklappt: { $why }
azworkspace-ci-allow-button = Erlauben
azworkspace-ci-allowing-label = Wird erlaubt …
azworkspace-ci-allow-main-label = Hauptbranch: { $name }
azworkspace-ci-allow-main-was-label = Hauptbranch bisher: { $name }
# $commit: the short id of the commit; $name: who made it
azworkspace-ci-allow-commit-label = azci.json aus Commit { $commit } von { $name }
azworkspace-ci-allow-not-asked-label = Stand des letzten Abrufs, Server nicht erreicht: { $why }
azworkspace-ci-allow-here-label = Für diesen Computer
azworkspace-ci-allow-network-label = Für alle Rechner des Netzwerks
azworkspace-ci-allow-failed = Nicht erlaubt: { $why }
azworkspace-ci-allow-not-known = azci.json konnte nicht geprüft werden: { $why }
azworkspace-ci-allow-silent = Erlaubt. Nicht erreicht: { $names }
# The lines of azci.json, one for each thing that jobs may do
# $jobs: names of jobs with commas; $file: their workflow file, ci.yml
azworkspace-ci-from-jobs = { $jobs } ({ $file })
azworkspace-ci-from-commands = von Hand gestarteten Befehlen
# $from: one of the two texts above; $hosts: names of hosts with commas
azworkspace-ci-ask-open = Jeden öffentlichen Host erreichen, aus { $from }, in Jobs ohne Geheimnis
azworkspace-ci-ask-host = { $hosts } erreichen, aus { $from }
azworkspace-ci-ask-host-classical = { $hosts } erreichen, aus { $from }, auch ohne Post-Quanten-Verschlüsselung
azworkspace-ci-ask-redirect = Anfragen an { $from } an { $to } senden
azworkspace-ci-ask-github-here = Anfragen an GitHub auf diesem Computer beantworten
azworkspace-ci-ask-github = GitHub mit Ihrem Token anfragen
azworkspace-ci-ask-secret-to = Das Geheimnis { $name } an { $host } senden
azworkspace-ci-ask-secret-from = Das Geheimnis { $name } aus { $store } nehmen ({ $other })
azworkspace-ci-ask-secret-in-job = Jobs das Geheimnis { $name } geben, ohne Netzwerk
azworkspace-ci-ask-pages-preview = Vorschauen auf { $site } veröffentlichen, signiert mit { $name }
azworkspace-ci-ask-pages-ask = Entwürfe auf { $site } veröffentlichen, signiert mit { $name }
azworkspace-ci-ask-pages-live = Direkt auf { $site } veröffentlichen, signiert mit { $name }
azworkspace-ci-ask-branch = Geheimnisse auch dem Branch { $name } geben
azworkspace-ci-ask-native = Jobs direkt auf dem Computer ausführen, je mit { $cpus } Prozessoren, { $memory } GB Arbeitsspeicher, { $disk } GB Speicherplatz, { $minutes } Minuten
azworkspace-ci-ask-environment = Jobs der Umgebung { $name } ohne deren Prüfer ausführen
azworkspace-ci-ask-results = Ergebnisse neben den Commits auf dem Server zeigen
azworkspace-ci-ask-without = Ohne den Schritt { $step } bestehen
azworkspace-ci-ask-freed = Das Geheimnis { $name } nicht länger zurückhalten
azworkspace-ci-ask-no-file = Die Hosts erreichen, die in den Workflows stehen
azworkspace-ci-no-repository-label = Kein Repository für diese Datei
azworkspace-ci-not-started = Nicht gestartet: { $why }
# $jobs: the names of the jobs that this one waits for
azworkspace-ci-after-label = Nach { $jobs }
# Where a job runs. $why: one of the azworkspace-ci-why texts
azworkspace-ci-here-label = Läuft hier
# $steps: the names of the steps that publish something
azworkspace-ci-part-label = Läuft hier, ausgelassen: { $steps }
azworkspace-ci-own-machine-label = Auf einem anderen Runner: { $why }
azworkspace-ci-nowhere-label = Kann nicht laufen: { $why }
azworkspace-ci-left-condition-label = Ausgelassen: Bedingung nicht erfüllt
azworkspace-ci-left-needs-label = Ausgelassen: braucht { $job }
azworkspace-ci-no-engine-label = Kann auf diesem Computer nicht laufen
azworkspace-ci-not-known-label = Nicht bekannt: { $why }
# $count: how many jobs, steps or files there are beside the ones in the list
azworkspace-ci-more-label = { $count } weitere
azworkspace-ci-system-unknown = ein System, das erst bei der Ausführung feststeht
azworkspace-ci-why-needs = braucht { $name }
azworkspace-ci-why-no-tool = kein Werkzeug für { $name }
azworkspace-ci-why-made-up = der Name eines Programms steht erst bei der Ausführung fest
azworkspace-ci-why-target = Rust-Code für { $name } wird in WASM nicht geprüft
azworkspace-ci-why-git-package = { $name } kommt aus dem Git-Repository { $repository }, das in WASM nicht geladen wird
azworkspace-ci-why-from-job = { $name } kommt aus dem Job { $job } und läuft nur auf dessen System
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
azworkspace-zone-replace = Token ersetzen
azworkspace-zone-remove = Token entfernen
azworkspace-zone-tokens-page = Tokens bei Cloudflare
azworkspace-zone-token-removed = Das Token ist von diesem Computer entfernt.
azworkspace-zone-keychain = Der Schlüsselbund dieses Computers hat einen Fehler gemeldet: { $why }
azworkspace-zone-keychain-denied = Der Zugriff auf den Schlüsselbund wurde abgebrochen oder abgelehnt.
azworkspace-zone-keychain-missing = Dieser Computer hat keinen Schlüsselbund, den AzWorkspace benutzen kann.
azworkspace-zone-keychain-not-asked = Der Schlüsselbund braucht Ihre Erlaubnis. Versuchen Sie es noch einmal und erlauben Sie den Zugriff.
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
azworkspace-zone-did-same = Der DNS-Eintrag hat diese Werte schon.
azworkspace-zone-did-delete = DNS-Eintrag gelöscht: { $record }
azworkspace-zone-gone = Diesen DNS-Eintrag gibt es nicht mehr. Es wurde nichts geändert.
azworkspace-zone-elsewhere = Jemand hat diesen DNS-Eintrag inzwischen bei Cloudflare geändert: { $record }. Hier wurde nichts geändert.
azworkspace-zone-of-cloudflare = Cloudflare verwaltet diesen DNS-Eintrag. Es wurde nichts geändert.
azworkspace-zone-unsure = Keine eindeutige Antwort von Cloudflare. Sehen Sie in der Liste nach, ob dieser DNS-Eintrag da ist: { $record }
azworkspace-zone-unsure-change = Keine eindeutige Antwort von Cloudflare. Sehen Sie in der Liste nach, ob die Änderung da ist.
azworkspace-zone-unsure-delete = Keine eindeutige Antwort von Cloudflare. Sehen Sie in der Liste nach, ob dieser DNS-Eintrag noch da ist: { $record }
azworkspace-zone-fault-name-empty = Der Name fehlt. @ steht für die Domain selbst.
azworkspace-zone-fault-name = Das ist kein gültiger DNS-Name. Erlaubt sind Buchstaben, Ziffern, Bindestriche, Unterstriche und Punkte und * am Anfang.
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
azworkspace-cf-key-placeholder-saved-key = Schlüssel einfügen oder leer lassen für den gespeicherten
azworkspace-cf-key-saved = Auf diesem Computer gespeichert.
azworkspace-cf-no-token = Für diese Domain ist kein Token gespeichert. Fügen Sie eines ein.

# ---- a new site (23 December) ----

azworkspace-newsite-new = Neue Website
azworkspace-newsite-from-wordpress = WordPress
azworkspace-newsite-from-file = Website-Datei (.sdt)
azworkspace-newsite-from-folder = Ordner oder CI-Job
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
azworkspace-newsite-password-not-copied = Das Passwort ist noch nicht kopiert. Ohne es brauchen Sie ein neues Admin-Passwort.
azworkspace-newsite-connect-without = Ohne Kopieren verbinden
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
azworkspace-newsite-may-stand = Keine Antwort von { $servers }. Dort kann es unter { $host } schon eine Website geben.
azworkspace-newsite-make-anyway = Trotzdem erstellen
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
azworkspace-newsite-wait = Eine Website wird noch eingerichtet. Wechseln Sie das Konto, wenn sie fertig ist.
azworkspace-newsite-no-certificate = { $host } hat noch kein HTTPS-Zertifikat. Wählen Sie „Domain verbinden“.
azworkspace-newsite-domain-elsewhere = { $host } zeigt auf { $found }. Das ist keiner Ihrer Server.
azworkspace-newsite-password-later = Der Admin von { $host } bekommt dieses Passwort innerhalb eines Tages.
azworkspace-newsite-password-no-answer = Die Server haben nicht geantwortet. Versuchen Sie dieses Passwort, danach das alte.
azworkspace-newsite-password-unchanged = Das Passwort des Admins von { $host } wurde nicht geändert.
azworkspace-newsite-setup-foreign = Die Datenbank enthält Daten, aber keine fertige Website. Es wurde nichts geändert.
azworkspace-newsite-setup-too-old = Kein Server hat den Auftrag innerhalb eines Tages ausgeführt. Versuchen Sie es noch einmal.
azworkspace-newsite-setup-no-step = Azlin kann diese Website nicht einrichten und ihr Passwort nicht ändern.

azworkspace-connect-token-unknown = Cloudflare kennt dieses Token nicht.
azworkspace-connect-token-disabled = Dieses Token ist bei Cloudflare deaktiviert.
azworkspace-connect-token-expired = Dieses Token ist abgelaufen.
azworkspace-connect-token-inactive = Dieses Token ist bei Cloudflare nicht aktiv.
azworkspace-connect-token-lacks = Diesem Token fehlt die Berechtigung { $right }.
azworkspace-connect-not-listed = Dieses Token gilt nicht für die Domain von { $host }. Ihm fehlt die Berechtigung { $right }, oder die Domain ist in einem anderen Konto.
azworkspace-connect-site-not-there = { $host } ist noch nicht auf { $servers }.
azworkspace-connect-fix-name-source = Geben Sie Ordner, Datei oder Link der Website an.
azworkspace-pageconnect-title = Domain verbinden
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

## Halb Fertiges: was jedem noch fehlt, und die Liste dessen, was noch zu tun ist

azworkspace-half-title = Offene Punkte
azworkspace-half-for = Für { $name }
azworkspace-half-waits = Wartet auf { $name }
azworkspace-half-unused = Noch nicht verwendet
azworkspace-half-no-mail-there = Diese Domain hat keine DNS-Einträge für E-Mail.
azworkspace-half-use-for-mail = Für E-Mail verwenden
azworkspace-half-reads-dns = DNS wird geprüft
azworkspace-half-sets-up = Wird eingerichtet
azworkspace-half-needs-domain = Braucht eine Domain
azworkspace-half-needs-this-domain = Braucht die Domain { $name }
azworkspace-half-needs-mail-server = Braucht einen Mailserver
azworkspace-half-needs-web-server = Braucht einen Server
azworkspace-half-which-domain = Domain wählen
azworkspace-half-get-this-domain = Domain { $name } hinzufügen
azworkspace-half-get-mail-server = Mailserver hinzufügen
azworkspace-half-do-key = Serverschlüssel hinzufügen
azworkspace-half-do-mail = Mailserver einrichten
azworkspace-half-do-web = Für Websites einrichten
azworkspace-half-do-runner = Runner einrichten
azworkspace-half-do-address = Website-Adresse festlegen
azworkspace-half-do-server = Server wählen
azworkspace-half-do-link = Freigabelink einfügen
azworkspace-half-put-online = { $name } online stellen
azworkspace-half-drop-folder = Ordner entfernen
azworkspace-half-folders-full = Zu viele Ordner warten auf einen Server. Entfernen Sie zuerst einen davon.
azworkspace-address-add-title = Adresse hinzufügen
azworkspace-address-add = Adresse hinzufügen
azworkspace-address-label = E-Mail-Adresse
azworkspace-address-placeholder = anna@example.com
