# Die Wörter von AzWorkspace auf Deutsch (src/l10n.rs). Jeder Schlüssel des Quelltexts steht hier und in en.ftl.

## Das Fenster
azworkspace-title = Azlin Workspace
azworkspace-wizard-title = Azlin-Workspace-Setup
azworkspace-about-title = Über Azlin Workspace
azworkspace-about-summary = Installiert die Azlin-Apps und hält sie aktuell: stabil oder Beta, Versionen, die jeden Computer in Stufen erreichen, eine frühere Version für „Zurücksetzen“. Teil der Azlin-Apps, gebaut mit azul.
azworkspace-version = Version
azworkspace-yes = Ja
azworkspace-no = Nein
azworkspace-exit-title = Setup beenden?
azworkspace-exit-text = Das Setup ist nicht abgeschlossen. Wenn Sie jetzt beenden, werden die Azlin-Apps nicht installiert.

    Sie können das Setup später erneut ausführen.
azworkspace-shortcuts = Azlin Workspace
azworkspace-shortcut-about = Über Azlin Workspace
azworkspace-shortcut-check = Nach Updates suchen
azworkspace-shortcut-escape = Das offene Fenster schließen oder fragen, ob das Setup beendet werden soll

## Die Schritte des Assistenten
azworkspace-step-welcome = Willkommen
azworkspace-step-package-manager = Paketverwaltung
azworkspace-step-destination = Zielordner
azworkspace-step-components = Apps
azworkspace-step-channel = Updates
azworkspace-step-ready = Bereit zur Installation
azworkspace-step-installing = Installation
azworkspace-step-finish = Fertig
azworkspace-subtitle-package-manager = Die Azlin-Apps gibt es auch über Ihre Paketverwaltung.
azworkspace-subtitle-destination = Wohin sollen die Azlin-Apps installiert werden?
azworkspace-subtitle-components = Welche Apps sollen installiert werden?
azworkspace-subtitle-channel = Wie sollen die Apps aktuell bleiben?
azworkspace-subtitle-ready = Das Setup ist bereit, die Azlin-Apps zu installieren.
azworkspace-subtitle-installing = Bitte warten Sie, während das Setup die Apps lädt und installiert.
azworkspace-button-back = < Zurück
azworkspace-button-next = Weiter >
azworkspace-button-install = Installieren
azworkspace-button-finish = Fertigstellen
azworkspace-button-cancel = Abbrechen

## Die Seiten des Assistenten
azworkspace-welcome-title = Willkommen bei Azlin Workspace
azworkspace-welcome-text = Hiermit installieren Sie die Azlin-Apps: die, die Sie auswählen, in einen eigenen Ordner, ohne Administratorrechte.
azworkspace-welcome-signed = Jede App wird von ihrer Update-Quelle geladen und vor der Installation anhand ihrer Signatur geprüft.
azworkspace-welcome-unsigned = Dies ist ein Testbuild des Setups: Apps werden nur anhand ihrer Prüfsumme geprüft, nicht anhand einer Signatur.
azworkspace-welcome-unavailable = Dieses Setup enthält keinen Update-Signaturschlüssel und kann daher keine Apps laden oder installieren: Updates sind in diesem Build nicht verfügbar.
azworkspace-welcome-next = Klicken Sie auf „Weiter“, um fortzufahren, oder auf „Abbrechen“, um das Setup zu beenden.
azworkspace-pm-found = { $manager } ist auf diesem Computer installiert. Es kann die Azlin-Apps stattdessen installieren und hält sie dann zusammen mit allem anderen aktuell.
azworkspace-pm-root = { $manager } ist auf diesem Computer installiert, und die Installation damit verlangt Administratorrechte. Das führt Setup nicht für Sie aus: Die Apps werden auf Azlins eigene Art in Ihren Benutzerordner installiert. Wenn Sie sie trotzdem über { $manager } wollen, steht der Befehl unten.
azworkspace-pm-how = Um die Apps, die Sie auf den nächsten Seiten auswählen, über { $manager } zu installieren, führen Sie dies in einem Terminal aus:
azworkspace-copy = Kopieren
azworkspace-copied = Der Befehl ist in der Zwischenablage.
azworkspace-pm-choose-manager = Mit { $manager } installieren (empfohlen)
azworkspace-pm-choose-azlin = Auf Azlins eigene Art installieren: in Ihren Benutzerordner, aktualisiert von einer Update-Quelle
azworkspace-pm-runs = Azlin Workspace führt dies über { $manager } für die Apps aus, die Sie als Nächstes auswählen, und zeigt, was es meldet. { $manager } fragt eventuell nach Ihrem Passwort.
azworkspace-ready-manager-intro = { $manager } installiert diese Apps und hält sie zusammen mit allem anderen aktuell, das es installiert.
azworkspace-ready-command = Befehl
azworkspace-ready-no-apps = Wählen Sie mindestens eine App aus.
azworkspace-installing-through = Installation über { $manager }...
azworkspace-destination-intro = Das Setup installiert die Apps in den folgenden Ordner. Um einen anderen Ordner zu verwenden, geben Sie ihn ein oder klicken Sie auf „Durchsuchen“. In den Ordner müssen Sie schreiben dürfen: Das Setup fragt nicht nach Administratorrechten.
azworkspace-components-intro = Wählen Sie die Apps aus, die installiert werden sollen; entfernen Sie den Haken bei den anderen. Die Laufzeitumgebung teilen sich alle Apps.
azworkspace-component-runtime = Azlin-Laufzeitumgebung
azworkspace-group-office = Büro
azworkspace-group-communication = E-Mail, Kalender und Kontakte
azworkspace-group-media = Bilder, Musik und Video
azworkspace-group-tools = Werkzeuge
azworkspace-channel-stable = Stabil
azworkspace-channel-stable-help = Geprüfte Versionen. Eine neue Version erreicht diesen Computer einige Tage nach ihrer Veröffentlichung, wenn sie sich auf anderen bewährt hat.
azworkspace-channel-beta = Beta
azworkspace-channel-beta-help = Jede Version, sobald sie veröffentlicht ist, vor allen anderen. Zum Testen.
azworkspace-autoupdate = Die Apps automatisch aktuell halten
azworkspace-autoupdate-help = Updates werden im Hintergrund geladen und geprüft; eine App fragt, bevor sie eines installiert.
azworkspace-ready-intro = Das Setup ist bereit, die Azlin-Apps zu installieren. Prüfen Sie die Auswahl unten; gehen Sie zurück, um etwas zu ändern.
azworkspace-ready-folder = Zielordner
azworkspace-ready-apps = Apps
azworkspace-ready-channel = Kanal
azworkspace-installing-status = Die Azlin-Apps werden installiert …
azworkspace-installing-app = { $app } wird installiert …
azworkspace-installing-wait = Die Apps werden installiert …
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
azworkspace-finish-text = Das Setup hat die Azlin-Apps auf Ihrem Computer installiert.

    Sie finden sie bei Ihren anderen Programmen. Azlin Workspace hält sie aktuell.
azworkspace-finish-show-apps = Die installierten Apps anzeigen

## Die Apps
azworkspace-app-runtime = Die Bibliothek, auf der jede Azlin-App läuft.
azworkspace-app-azwriter = Dokumente auf A4-Seiten, als Markdown-Dateien gespeichert.
azworkspace-app-azsheets = Tabellen mit Formeln und Diagrammen.
azworkspace-app-azshow = Präsentationen und die Referentenansicht.
azworkspace-app-aznotes = Notizen in Notizbüchern, mit Schlagwörtern.
azworkspace-app-azpdf = PDF-Dateien lesen und durchsuchen.
azworkspace-app-azreader = E-Books lesen.
azworkspace-app-azreview = Code mit dem Stift begutachten.
azworkspace-app-azmail = E-Mails Ihrer Konten, als Dateien gespeichert.
azworkspace-app-azcalendar = Ihre Kalender und Termine.
azworkspace-app-azcontacts = Ihr Adressbuch.
azworkspace-app-aztasks = Aufgaben und Erinnerungen.
azworkspace-app-azmeet = Videokonferenzen.
azworkspace-app-aznews = Nachrichten aus den Feeds, denen Sie folgen.
azworkspace-app-azphoto = Fotos bearbeiten.
azworkspace-app-azpaint = Malen und zeichnen.
azworkspace-app-azmusic = Ihre Musiksammlung.
azworkspace-app-azplayer = Videos ansehen.
azworkspace-app-azvideocut = Videos schneiden.
azworkspace-app-azdrive = Ihre Dateien, hier und in der Cloud.
azworkspace-app-azpasswordmanager = Ihre Passwörter, verschlüsselt.
azworkspace-app-azmaps = Karten und Routen.
azworkspace-app-azclock = Wecker, Timer und Weltuhr.
azworkspace-app-azcalculator = Rechnen, Datumsrechnung und Einheiten.
azworkspace-app-azcode = Code bearbeiten.
azworkspace-app-azterm = Ein Terminal.
azworkspace-app-azmonitor = Was Ihr Computer gerade tut.
azworkspace-app-azdashboard = Bestellungen und Zahlen in Tabellen und Diagrammen.
azworkspace-app-azerp = Anlagen und Akten eines Unternehmens.

## Die installierten Apps
azworkspace-check = Nach Updates suchen
azworkspace-update-all = { $count ->
    [0] Alle aktualisieren
   *[other] Alle aktualisieren ({ $count })
}
azworkspace-busy = Warten Sie, bis die laufende Arbeit erledigt ist.
azworkspace-nothing-to-update = Es gibt nichts zu aktualisieren.
azworkspace-cohort = Dieser Computer ist in Verteilungsgruppe { $cohort } von 100.
azworkspace-no-apps = Es ist noch keine Azlin-App installiert. Starten Sie das Setup mit --screen wizard, um welche zu installieren.
azworkspace-column-app = App
azworkspace-column-installed = Installiert
azworkspace-column-available = Verfügbar
azworkspace-column-channel = Kanal
azworkspace-column-size = Größe
azworkspace-column-updated = Zuletzt aktualisiert
azworkspace-column-actions = Aktionen
azworkspace-status-checking = Wird geprüft …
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
azworkspace-uninstall-text = Die App und ihre frühere Version werden von diesem Computer entfernt. Ihre Dokumente und Einstellungen bleiben, wo sie sind.
azworkspace-owner-elsewhere = Nicht von Azlin Workspace installiert
azworkspace-owner-readonly = Für alle Benutzer dieses Computers installiert
azworkspace-update-through = Über { $manager } aktualisieren
azworkspace-copied-command = Kopiert: { $command }
azworkspace-updated = { $app } ist jetzt { $version }.
azworkspace-update-failed = { $app } wurde nicht aktualisiert: { $reason }
azworkspace-reverted = { $app } ist zurück auf { $version }. Version { $skipped } wird ab jetzt übersprungen; eine neuere wird wieder angeboten.
azworkspace-uninstalled = { $app } wurde deinstalliert.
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
azworkspace-source-help = Die Apps und ihre Updates kommen von dieser Adresse: {"{app}"} steht für die App (azwriter), {"{channel}"} für ihren Kanal (stable oder beta). Drücken Sie die Eingabetaste, um eine neue zu übernehmen. Apps, die ein Paketmanager installiert hat, aktualisiert er selbst; diese Adresse gilt für die Apps, die Azlin Workspace selbst installiert.
azworkspace-source-none = Es ist keine Update-Quelle eingerichtet, daher kann noch nichts installiert oder aktualisiert werden. Tragen Sie hier die Adresse der Update-Manifeste der Apps ein: Wer Ihnen die Azlin-Apps gibt, sagt Ihnen, wo sie veröffentlicht sind.
azworkspace-source-not-web = Eine Update-Quelle ist eine Webadresse, die mit https:// (oder http://) beginnt.
azworkspace-source-unset = keine
azworkspace-source-unset-reason = Richten Sie zuerst in den Einstellungen eine Update-Quelle ein.
azworkspace-ready-no-source = Richten Sie zuerst auf der Seite „Updates“ eine Update-Quelle ein: Die Apps werden von dort geladen.
azworkspace-ready-no-key = Updates sind in diesem Build nicht verfügbar: Er enthält keinen Update-Signaturschlüssel, daher kann keine App geladen werden.
azworkspace-settings-signatures = Signaturprüfung
azworkspace-settings-signed = Jede Version muss mit dem Update-Schlüssel von Azlin signiert sein.
azworkspace-settings-digest-only = Testbuild: Versionen sind nicht signiert, nur die Prüfsumme eines Downloads wird geprüft.
azworkspace-settings-unavailable = Updates sind in diesem Build nicht verfügbar: Er enthält keinen Update-Signaturschlüssel, daher kann keine App installiert oder aktualisiert werden.
azworkspace-settings-group = Verteilungsgruppe
azworkspace-settings-window = Updates im Hintergrund
azworkspace-settings-any-time = Jederzeit
azworkspace-settings-config = Diese Einstellungen stehen in { $path }.
azworkspace-settings-saved = Gespeichert. Die Apps folgen ab ihrer nächsten Prüfung.

## Die eigenen Wörter der Assistentenseiten
azworkspace-destination-field = Zielordner
azworkspace-browse = Durchsuchen …
azworkspace-destination-dialog = Den Ordner für die Azlin-Apps wählen
azworkspace-space-required = Benötigter Speicherplatz:
azworkspace-space-available = Verfügbarer Speicherplatz:
azworkspace-destination-empty = Wählen Sie einen Ordner für die Installation.
azworkspace-destination-short = Auf dem Laufwerk ist nicht genug Platz frei.
azworkspace-show-details = Details anzeigen
azworkspace-hide-details = Details ausblenden

## Die Speicherfrage der ersten Seite
azworkspace-storage-title = Wo liegt Ihr Speicher?
azworkspace-storage-intro = Ihre Mails und Dateien liegen auf einem Speicherserver. Standard ist der Azlin-Speicher unter storage.azlin.io. Eine Antwort wird nur auf diesem Computer gespeichert. Sie können beide Felder leer lassen und das später beantworten.
azworkspace-storage-server = Speicherserver
azworkspace-storage-server-placeholder = storage.azlin.io
azworkspace-storage-drive = Team-Laufwerk-ID
azworkspace-storage-drive-placeholder = Optional
azworkspace-storage-server-invalid = Der Speicherserver ist eine Webadresse, zum Beispiel speicher.example.com.
azworkspace-storage-drive-invalid = Eine Team-Laufwerk-ID hat Buchstaben, Ziffern, Bindestriche und Unterstriche, höchstens 64.

## Probleme des Verwaltungskerns (examples/azul-workspace-core): Namen nachschlagen
azworkspace-dns-name-invalid = "{ $name }" ist kein gültiger Name. Ein Name hat Buchstaben, Ziffern und Bindestriche, in Teilen mit Punkten dazwischen.
azworkspace-dns-unreachable = Keine Antwort vom Namensserver { $server }.
azworkspace-dns-server-error = Der Namensserver antwortete mit dem Fehlercode { $code }.
azworkspace-dns-truncated = Die Antwort für { $name } war zu groß zum Lesen.
azworkspace-dns-answer-malformed = Die Antwort des Namensservers ließ sich nicht lesen.

## Probleme des Verwaltungskerns: die Verbindung zu Ihrem Namensanbieter
azworkspace-dc-no-zone = { $name } ist ein Name der obersten Ebene. Geben Sie den Namen Ihrer Domain an, zum Beispiel example.org.
azworkspace-dc-endpoint-invalid = Der Anbieter nannte eine Adresse, die sich nicht verwenden lässt.
azworkspace-dc-url-not-https = Die Seite des Anbieters ist keine https-Adresse. Sie wurde nicht geöffnet.
azworkspace-dc-settings-unreadable = Die Antwort des Anbieters ließ sich nicht lesen.
azworkspace-dc-settings-status = Der Anbieter antwortete mit dem Status { $status }.
azworkspace-dc-settings-unreachable = { $host } antwortete nicht.
azworkspace-dc-probe-status = Der Anbieter antwortete auf die Frage nach unseren Einträgen mit dem Status { $status }.
azworkspace-dc-no-sync = Dieser Anbieter kann die Einträge nicht für Sie anlegen.
azworkspace-dc-no-signer = Die Signatur für den Link ist nicht verfügbar. Legen Sie die Einträge stattdessen von Hand an.
azworkspace-secret-missing = Das Administrator-Geheimnis konnte nicht vom Server gelesen werden.
azworkspace-dc-signature-algorithm = Die Signatur für den Link nutzt ein Verfahren, das kein Anbieter prüft ({ $algorithm }). Legen Sie die Einträge stattdessen von Hand an.
azworkspace-conflict-dmarc = { $name } hat schon einen DMARC-Eintrag: { $found }. Wird unserer hinzugefügt, sind es zwei, und ein Empfänger liest dann keinen von beiden. Entfernen Sie zuerst den alten.
azworkspace-conflict-tls-report = { $name } hat schon einen Eintrag für TLS-Berichte: { $found }. Wird unserer hinzugefügt, sind es zwei. Entfernen Sie zuerst den alten.
azworkspace-conflict-mail-exchanger = { $name } leitet Mail schon an { $found }. Unserer käme dazu.
azworkspace-conflict-address = { $name } zeigt schon auf { $found }. Unserer käme dazu.
azworkspace-conflict-dkim = { $name } hat schon einen anderen Schlüssel: { $found }. Unserer ist { $wanted }.
azworkspace-conflict-spf = { $name } hat schon einen SPF-Eintrag: { $found }. Der Anbieter fügt unseren dort ein.
azworkspace-conflict-alias = { $name } zeigt schon auf { $found }. Mailprogramme suchen dort ihre Einstellungen, und unserer würde ihn ersetzen.
azworkspace-conflict-service = { $name } hat schon einen Diensteintrag: { $found }. Unserer ist { $wanted }.
azworkspace-dc-variables-missing = Für die Einträge fehlt etwas: { $what }.
azworkspace-dc-why-no-provider = Wir konnten nicht feststellen, wer die Namen dieser Domain verwaltet.
azworkspace-dc-why-unreadable = Der Anbieter hat uns nicht gesagt, wie wir Einträge für Sie anlegen.
azworkspace-dc-why-no-sync = Dieser Anbieter legt Einträge nicht per Klick an.
azworkspace-dc-why-no-template = Dieser Anbieter kennt unsere Einträge noch nicht.
azworkspace-dc-why-unchecked = Wir konnten nicht prüfen, ob dieser Anbieter unsere Einträge kennt.
azworkspace-dc-why-no-signer = Die Signatur für den Link ist noch nicht verfügbar.

## Probleme des Verwaltungskerns: Schlüssel und die Verbindung zu einem Server
azworkspace-ssh-key-invalid = Das ist kein privater Schlüssel, der sich verwenden lässt.
azworkspace-ssh-key-is-public = Das ist die öffentliche Hälfte eines Schlüssels. Wählen Sie den privaten.
azworkspace-ssh-key-passphrase = Dieser Schlüssel ist durch eine Passphrase geschützt. Nehmen Sie einen Schlüssel ohne, oder lassen Sie die App einen erzeugen.
azworkspace-ssh-key-putty = Das ist ein PuTTY-Schlüssel. Speichern Sie ihn zuerst als OpenSSH-Schlüssel.
azworkspace-ssh-key-too-big = Der Schlüssel ist länger als { $max } Bytes. Ein Schlüssel ist viel kürzer.
azworkspace-ssh-key-unreadable = Die Schlüsseldatei { $path } ließ sich nicht lesen.
azworkspace-ssh-key-write-failed = Der Schlüssel ließ sich nicht in { $folder } speichern.
azworkspace-ssh-random-failed = Dieser Computer lieferte keine Zufallszahlen für einen Schlüssel.
azworkspace-ssh-host-invalid = Das ist keine Adresse eines Servers.
azworkspace-ssh-user-invalid = Das ist kein Benutzername auf einem Server.
azworkspace-ssh-port-invalid = Der Port muss eine Zahl von 1 bis 65535 sein.
azworkspace-ssh-no-client = Dieser Computer hat kein ssh-Programm. Installieren Sie den OpenSSH-Client.
azworkspace-ssh-auth-failed = { $host } hat den Schlüssel für { $user } nicht angenommen. Liegt der öffentliche Schlüssel auf dem Server?
azworkspace-ssh-host-key-changed = Der Schlüssel von { $host } ist nicht der, den Sie bestätigt haben. Machen Sie nicht weiter, bevor Sie wissen, warum.
azworkspace-ssh-refused = { $host } hat die Verbindung abgelehnt. Läuft der ssh-Dienst?
azworkspace-ssh-unreachable = { $host } antwortete nicht.
azworkspace-ssh-no-such-host = { $host } gibt es nicht. Prüfen Sie die Adresse.
azworkspace-ssh-key-unusable = Die Schlüsseldatei lässt sich mit ssh nicht verwenden.
azworkspace-ssh-timeout = { $host } brauchte zu lange für eine Antwort. Der Befehl wurde abgebrochen.
azworkspace-ssh-failed = Die Verbindung zu { $host } ist fehlgeschlagen.

## Prüfungen und Schritte des Verwaltungskerns: einen Server ansehen
azworkspace-check-system = { $os } auf einem { $cpu }-Rechner.
azworkspace-check-not-linux = Auf diesem Server läuft { $system }. Der Mailserver braucht Linux.
azworkspace-check-no-privilege = Dieser Benutzer darf nicht als Administrator handeln. Nehmen Sie root oder einen Benutzer, der sudo ohne Passwort ausführen darf.
azworkspace-check-no-systemd = Dieser Server nutzt kein systemd. Der Mailserver braucht es, um von selbst zu starten.
azworkspace-check-disk-small = Nur { $free } MB Platz sind frei. Der Mailserver braucht mindestens 2 GB.
azworkspace-check-disk = { $free } GB Platz sind frei.
azworkspace-check-memory-small = Dieser Server hat { $ram } MB Arbeitsspeicher. Mail läuft, aber 1 GB oder mehr ist besser.
azworkspace-check-tools-missing = Diese Programme fehlen, und die App kann sie nicht installieren: { $tools }.
azworkspace-check-port-taken = Port { $port } wird von { $program } benutzt. Der Mailserver braucht ihn.
azworkspace-check-installed = Der Mailserver ist installiert: { $version }.
azworkspace-install-cpu = Dieser Server hat einen { $cpu }-Prozessor. Der Mailserver läuft auf x86_64 und aarch64.
azworkspace-install-script-unsafe = Ein Text der Einrichtung lässt sich nicht sicher senden.
azworkspace-install-version = { $version } ist keine Versionsnummer wie v1.2.4.

## Prüfungen des Verwaltungskerns: ein Server, der läuft
azworkspace-check-service-running = Der Mailserver läuft ({ $version }).
azworkspace-check-service-stopped = Der Mailserver läuft nicht ({ $state }).
azworkspace-check-ready = Der Mailserver antwortet.
azworkspace-check-not-ready = Der Mailserver läuft, antwortet aber noch nicht (Code { $code }).
azworkspace-check-port-open = Port { $port } ({ $name }) ist offen.
azworkspace-check-port-closed = Port { $port } ({ $name }) ist geschlossen.
azworkspace-check-certificate-ok = Das Zertifikat ist gültig.
azworkspace-check-certificate-temporary = Das Zertifikat ist ein vorläufiges. Mailprogramme warnen, bis Sie ein echtes haben.
azworkspace-check-certificate-expiring = Das Zertifikat läuft in weniger als zwei Wochen ab.
azworkspace-check-certificate-none = Der Server zeigt noch kein Zertifikat.
azworkspace-check-disk-full = Die Festplatte ist zu { $used } Prozent voll. Schaffen Sie jetzt Platz.
azworkspace-check-disk-filling = Die Festplatte ist zu { $used } Prozent voll.
azworkspace-check-disk-fine = Die Festplatte ist zu { $used } Prozent voll.

## Die sieben Schritte der Installation
azworkspace-install-step-connect = Beim Server anmelden
azworkspace-install-step-host-check = Den Server ansehen
azworkspace-install-step-download = Den Mailserver holen und prüfen
azworkspace-install-step-service = Als Dienst einrichten
azworkspace-install-step-configure = Ihre Domain und die Mail-Ports einrichten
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
azworkspace-model-local-part = Der Teil vor dem @ hat nur Buchstaben, Ziffern und . _ - +, höchstens { $max } Zeichen.
azworkspace-model-unknown = { $what } gibt es in diesem Arbeitsbereich nicht.
azworkspace-model-newer = Die Datei { $path } wurde von einer neueren Version dieser App gespeichert. Sie wurde nicht geöffnet.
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
azworkspace-groups-not-allowed = Deine Rolle erlaubt das hier nicht.
azworkspace-groups-everyone-fixed = Die Gruppe Alle lässt sich nicht ändern.
azworkspace-groups-everyone-implied = In Alle sind alle Personen, die keine Gäste sind. Niemand wird hinzugefügt.
azworkspace-groups-archived = Die Gruppe ist archiviert. Hole sie zuerst zurück.
azworkspace-groups-parent-kind = Eine Gruppe dieser Art gehört nicht dorthin.
azworkspace-groups-limit-groups = Ein Arbeitsbereich hält höchstens { $max } Gruppen.
azworkspace-groups-limit-depth = Gruppen gehen höchstens { $max } Ebenen tief.
azworkspace-groups-limit-members = Eine Gruppe hält höchstens { $max } Personen.
azworkspace-groups-limit-person = Eine Person ist in höchstens { $max } Gruppen.
azworkspace-groups-limit-total = Ein Arbeitsbereich hält höchstens { $max } Mitgliedschaften.
azworkspace-groups-limit-admins = Eine Gruppe hat höchstens { $max } Admins und Inhaber.
azworkspace-groups-name-empty = Gib der Gruppe einen Namen.
azworkspace-groups-name-taken = Eine andere Gruppe hier heißt { $name }.
azworkspace-groups-cycle = Eine Gruppe kann nicht in sich selbst und nicht in eine Gruppe in ihr.
azworkspace-groups-move-loosens = Der Umzug würde die Regeln einer Gruppe darin lockern. Das muss ein Admin des Arbeitsbereichs tun.
azworkspace-groups-move-loosened = Verschoben. { $count } Regeln sind jetzt lockerer.
azworkspace-groups-not-empty = In der Gruppe sind noch Personen oder Gruppen.
azworkspace-groups-project-only = Nur ein Projekt hat einen Endtag.
azworkspace-groups-date-past = Der Tag muss in der Zukunft liegen.
azworkspace-groups-date-far = Der Tag ist zu weit weg. Die Grenze ist { $days } Tage.
azworkspace-groups-guest-only-projects = Ein Gast kann nur in einem Projekt sein.
azworkspace-groups-other-part = Diese Person gehört zu einem anderen Teil der Firma. Frage einen Admin des Arbeitsbereichs.
azworkspace-groups-not-member = Diese Person ist nicht in der Gruppe.
azworkspace-groups-policy-loosens = Eine Gruppe kann eine Regel strenger machen, nie lockerer.
azworkspace-groups-policy-held = Die Regeln von { $name } sind lockerer, als diese Gruppe erlaubt. Es gelten die strengeren.
azworkspace-groups-policy-range = Der Wert für { $rule } liegt zwischen { $min } und { $max }.
azworkspace-groups-offboard-stop = Die Anmeldungen der Person beenden.
azworkspace-groups-offboard-leave = { $count ->
    [one] Die Person aus einer Gruppe nehmen.
   *[other] Die Person aus { $count } Gruppen nehmen.
}
azworkspace-groups-offboard-handover = { $count ->
    [one] Eine Gruppe, der sie allein vorsteht, an eine andere Inhaberin oder einen anderen Inhaber geben.
   *[other] { $count } Gruppen, denen sie allein vorsteht, an andere Inhaber geben.
}
azworkspace-groups-offboard-rekey = { $count ->
    [one] Den Schlüssel einer Gruppe wechseln.
   *[other] Die Schlüssel von { $count } Gruppen wechseln.
}
azworkspace-groups-offboard-keep = Dateien und Mails der Person bleiben, wo sie sind.
azworkspace-groups-heal-everyone = Die Gruppe Alle war doppelt da. Eine ist geblieben.
azworkspace-groups-heal-duplicate = Zwei Gruppen hatten dieselbe Kennung. Eine wurde entfernt.
azworkspace-groups-heal-cap = { $count } Gruppen über der Grenze von { $max } wurden entfernt.
azworkspace-groups-heal-parent = { $count } Gruppen hatten keine gültige übergeordnete Gruppe. Sie liegen jetzt auf der obersten Ebene.
azworkspace-groups-heal-members = { $count } Mitgliedschaften von Personen oder Gruppen, die es nicht mehr gibt, wurden entfernt.
azworkspace-groups-heal-cap-members = { $count } Mitgliedschaften über der Grenze von { $max } wurden entfernt.

## Probleme der Installation und der Postfächer
azworkspace-install-blocked = Die Installation kann nicht beginnen. Sehen Sie sich zuerst die Zeile "{ $why }" an.
azworkspace-install-failed = Der Schritt "{ $step }" endete mit Code { $code }. { $detail }
azworkspace-install-checksum = Die Datei { $file } passt nicht zu ihrer Prüfsumme. Sie wurde nicht verwendet.
azworkspace-install-tools-missing = Diese Programme fehlen auf dem Server und ließen sich nicht installieren: { $tools }.
azworkspace-install-recovery = Der Mailserver ist für seine Einrichtung nicht gestartet. Sehen Sie ins Protokoll des Servers.
azworkspace-install-archive = Die heruntergeladene Datei enthielt den Mailserver nicht.
azworkspace-install-not-running = Der Mailserver läuft nach der Installation nicht ({ $state }).
azworkspace-install-no-keys = Der Server hat seine Signaturschlüssel noch nicht erzeugt. Versuchen Sie es in einer Minute erneut.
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
azworkspace-rule-reason = Nennen Sie den Grund, warum für diesen Server ein schwächerer Austausch erlaubt ist.
azworkspace-rule-name = { $name } ist nicht der Name eines Schlüsselaustauschs.
azworkspace-ssh-weaker-kex-used = { $host } wurde mit dem schwächeren Schlüsselaustausch { $kex } erreicht, erlaubt von { $set_by }: { $reason }
azworkspace-ssh-kex-refused = { $host } bietet keinen Schlüsselaustausch an, der Quantencomputern standhält. Angeboten wird: { $offer }. Die Verbindung wurde abgelehnt. Sie können für diesen Server bewusst einen schwächeren erlauben.
azworkspace-ssh-local-no-pq-kex = Das Programm ssh auf diesem Computer kennt keinen Schlüsselaustausch, der Quantencomputern standhält. Aktualisieren Sie es, oder erlauben Sie bewusst einen schwächeren Austausch.
azworkspace-check-kex-strong = Die Verbindung zum Server nutzt { $kex }, das Quantencomputern standhält.
azworkspace-check-kex-weak = Die Verbindung zum Server nutzt { $kex }, das Quantencomputern nicht standhält. Eine Regel von Ihnen erlaubt es.

# Prüfmodus der Installationsschritte: was ein Blick auf den Server ergeben hat
azworkspace-check-no-answer = Der Server hat nicht gesagt, ob der Schritt „{ $step }“ erledigt ist.
azworkspace-install-step-has-no-script = Der Schritt „{ $step }“ hat auf dem Server kein Skript dieser Art.
azworkspace-drift-file = Die Datei { $what } weicht von dem ab, was Azlin schreiben würde.
azworkspace-drift-dir = Der Ordner { $what } hat andere Rechte oder einen anderen Besitzer, als Azlin setzt.
azworkspace-drift-binary = Das Programm { $what } ist nicht das, das Azlin installiert hat.
azworkspace-drift-unit = Die Dienstdatei { $what } weicht von dem ab, was Azlin schreiben würde.
azworkspace-drift-version = Es ist eine andere Version installiert: { $what }.
azworkspace-drift-checksum = Die Datei { $what } wurde nach der Installation geändert.
azworkspace-drift-listener = Der Mailserver hat keinen Listener „{ $what }“ mehr.
azworkspace-drift-domain = Die Domain { $what } ist nicht mehr auf dem Mailserver.
azworkspace-drift-dkim = Der Mailserver hat keine DKIM-Schlüssel.
azworkspace-drift-drive = Die Verbindung zum Laufwerk weicht ab: { $what }.
azworkspace-drift-rules = Die Sync-Regeln weichen ab: { $what }.
azworkspace-drift-credentials = Die Zugangsdaten des Laufwerks brauchen Aufmerksamkeit: { $what }.
azworkspace-drift-other = Der Server weicht von dem ab, was Azlin will: { $code }.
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
azworkspace-install-step-deliver = Die Programme installieren, die Ihre Mail ins Laufwerk bringen. Sie werden installiert und nicht gestartet. Rückgängig: beide Dienste stoppen, beide Programme entfernen. Mail, die in ihrem Ordner wartet, bleibt.
azworkspace-install-step-names = Die Einträge Ihrer Domain in die Zone schreiben. Rückgängig: die Einträge entfernen, die Azlin geschrieben hat. Die App listet sie mit ihren Werten auf.
azworkspace-install-step-drive = Den Server mit Ihrem Laufwerk verbinden und die beiden Dienste starten. Rückgängig: die Dienste stoppen und die Verbindung entfernen. Mail, die schon im Laufwerk ist, bleibt dort.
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
azworkspace-cf-zone-pending = Die Domain { $domain } ist bei Cloudflare noch nicht aktiv ({ $status }). Ändern Sie zuerst ihre Name-Server.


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
azworkspace-close = Schließen
azworkspace-cancel = Abbrechen
azworkspace-look = Ansehen
azworkspace-check-now = Jetzt prüfen
azworkspace-level-ok = In Ordnung
azworkspace-level-warn = Braucht einen Blick
azworkspace-level-fail = Braucht eine Änderung
azworkspace-busy-who = Es wird gefragt, wer Ihre Namen verwaltet
azworkspace-busy-names = Ihre Einträge werden aus dem Internet gelesen
azworkspace-busy-link = Der Link zu Ihrem Anbieter wird gemacht
azworkspace-busy-save = Eine Datei wird gespeichert
azworkspace-busy-key = Der Schlüssel wird vorbereitet
azworkspace-busy-server = Der Server wird angesehen
azworkspace-busy-pin = Der Code des Servers wird gemerkt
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
azworkspace-overview-fine = Alles in Ordnung.
azworkspace-overview-look = { $count ->
    [one] Eine Sache braucht einen Blick.
   *[other] { $count } Sachen brauchen einen Blick.
}
azworkspace-overview-checked = Die Server wurden angesehen. Mit „Jetzt prüfen“ sehen Sie noch einmal nach.
azworkspace-overview-not-checked = Noch nichts wurde angesehen. Drücken Sie „Jetzt prüfen“.
azworkspace-overview-things = Das sollten Sie ansehen
azworkspace-overview-nothing = Es gibt nichts anzusehen.
azworkspace-health-note = Eine Prüfung läuft, wenn Sie „Jetzt prüfen“ drücken.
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
    [one] Ein Update wartet
   *[other] { $count } Updates warten
}
azworkspace-tile-updates-none = Auf dem neuesten Stand
azworkspace-mail-state-not-set = Mail ist noch nicht eingerichtet.
azworkspace-mail-state-setting-up = Mail wird eingerichtet.
azworkspace-mail-state-works = Mail funktioniert.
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
azworkspace-domains-none = Noch keine Domain. Fügen Sie die Webadresse Ihrer Mails hinzu.
azworkspace-domain-add-title = Domain hinzufügen
azworkspace-domain-add-note = Es ist der Teil nach dem @ in Ihrer Mailadresse.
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
azworkspace-names-no-lines = Die Einträge kommen, sobald ein Mailserver gewählt ist. Fügen Sie zuerst einen Server hinzu.
azworkspace-names-add-server = Server hinzufügen
azworkspace-who-title = Ihre Namen liegen bei { $provider }
azworkspace-who-found = { $provider } kann die Einträge für Sie hinzufügen. Sie melden sich dort an und drücken auf „Genehmigen“.
azworkspace-who-at = Ihre Namen liegen bei { $provider }.
azworkspace-who-again = Noch einmal fragen
azworkspace-connect-button = Weiter zu { $provider }
azworkspace-connect-title = { $provider }
azworkspace-connect-note = Sie melden sich bei Ihrem Anbieter an, nicht hier. Wir sehen Ihr Passwort nie.
azworkspace-connect-done = Ich habe sie hinzugefügt
azworkspace-connect-browser = Stattdessen im Browser öffnen
azworkspace-checklist-title = Fügen Sie diese Einträge bei Ihrem Anbieter hinzu
azworkspace-checklist-lead = Wir können das bei Ihrem Anbieter noch nicht für Sie einrichten. Das müssen Sie hinzufügen.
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
azworkspace-wrong-text = Der Eintrag bei Ihrem Anbieter ist nicht der, den wir brauchen.
azworkspace-wrong-now = Jetzt
azworkspace-wrong-after = Nach der Änderung
azworkspace-wrong-copy = Neuen Eintrag kopieren
azworkspace-dc-signer-unreachable = Der Signaturdienst hat nicht geantwortet.

## The page for a domain you manage yourself
azworkspace-adv-title = Fügen Sie diese Einträge dort hinzu, wo Ihr DNS verwaltet wird
azworkspace-adv-intro = Azlin kann Ihr DNS hier nicht ändern. Sie fügen die Einträge selbst hinzu. Azlin schaut alle 30 Sekunden nach jedem einzelnen.
azworkspace-adv-enter = Ich verwalte mein DNS selbst
azworkspace-adv-back = Der Anbieter soll sie hinzufügen
azworkspace-adv-servers = Ihre Namensserver: { $servers }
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
azworkspace-adv-saved = Gespeichert in { $path }.
azworkspace-adv-check = Jetzt prüfen
azworkspace-adv-copied = In die Zwischenablage kopiert.
azworkspace-adv-sheet-lines = Die Einträge
azworkspace-adv-sheet-zone = Die Zonendatei
azworkspace-adv-table-note = Fügen Sie eine Zeile pro Eintrag hinzu. Art und Name bleiben, wie sie sind.
azworkspace-adv-zone-note = Eine Zonendatei lässt sich bei den meisten Anbietern importieren. Lesen Sie sie vor dem Import.
azworkspace-adv-ttl-note = Ein neuer Eintrag kann ein paar Minuten brauchen, bis er sichtbar ist.
azworkspace-adv-last-look = Letzter Blick { $ago }.
azworkspace-adv-answered = { $server } hat geantwortet.
azworkspace-adv-silent = { $server } hat nicht geantwortet.

## Servers, keys and the code of a server
azworkspace-servers-none = Noch kein Server.
azworkspace-servers-none-note = Mail braucht einen kleinen Computer, der immer an ist. Fügen Sie Ihren mit einem Schlüssel hinzu.
azworkspace-server-add = Server hinzufügen
azworkspace-server-add-title = Server hinzufügen
azworkspace-server-name = Name
azworkspace-server-name-placeholder = Mein Mailserver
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
azworkspace-server-needs-key = Machen Sie zuerst einen Schlüssel oder fügen Sie einen ein.
azworkspace-server-key-title = Ein Schlüssel, damit diese App hinein darf
azworkspace-server-key-choose = Ein Schlüssel ist wie ein Hausschlüssel, der nur zu Ihrem Server passt. Lassen Sie die App einen machen, oder nehmen Sie Ihren eigenen.
azworkspace-server-key-ready = Der Schlüssel ist bereit
azworkspace-server-key-share = Geben Sie dem Server diese öffentliche Hälfte. Die andere Hälfte verlässt diesen Computer nie.
azworkspace-server-key-put = Tragen Sie sie dort ein, wo Ihre Server-Firma nach einem Schlüssel fragt.
azworkspace-server-key-kept = Ihr Schlüssel ist gespeichert. Sein Code ist { $fingerprint }.
azworkspace-server-key-empty = Fügen Sie zuerst den Schlüssel ein.
azworkspace-key-make = Schlüssel für mich machen
azworkspace-key-paste = Meinen eigenen Schlüssel nehmen
azworkspace-key-title = Ihr eigener Schlüssel
azworkspace-key-paste-note = Fügen Sie den privaten Schlüssel Ihres Servers ein. Er bleibt auf diesem Computer und wird nie in der Arbeitsbereich-Datei gespeichert.
azworkspace-key-paste-label = Privater Schlüssel
azworkspace-key-paste-placeholder = -----BEGIN OPENSSH PRIVATE KEY-----
azworkspace-key-use = Diesen Schlüssel nehmen
azworkspace-key-copy = Schlüssel kopieren
azworkspace-key-line = { $label } ({ $algorithm })
azworkspace-keys-none = Noch kein Schlüssel. Ein Schlüssel entsteht, wenn Sie einen Server hinzufügen.
azworkspace-hostkey-title = Ist das Ihr Server?
azworkspace-hostkey-ask = { $host } zeigt diesen Code. Vergleichen Sie ihn mit dem Code auf der Seite Ihrer Server-Firma. Sind sie gleich, ist es Ihr Server.
azworkspace-hostkey-note = Wenn sie sich unterscheiden, hören Sie auf. Machen Sie nicht weiter.
azworkspace-hostkey-yes = Ja, das ist meiner
azworkspace-hostkey-no = Nein, abbrechen
azworkspace-hostkey-changed = Der Code von { $host } ist nicht der, den Sie bestätigt haben. Machen Sie nicht weiter, bevor Sie wissen, warum.
azworkspace-password-title = Ein Passwort für das Postfach
azworkspace-password-for = Das Passwort von { $address }:
azworkspace-password-once = Es wird nur einmal gezeigt. Geben Sie es der Person jetzt.
azworkspace-password-copy = Passwort kopieren
azworkspace-activity-none = Noch ist nichts passiert.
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
azworkspace-people-none = Noch niemand. Fügen Sie unten die erste Person hinzu.
azworkspace-person-add-title = Person hinzufügen
azworkspace-person-add-note = Die Person bekommt ein Postfach auf Ihrem Server.
azworkspace-person-needs-domain = Fügen Sie zuerst eine Domain hinzu. Die Adresse braucht eine.
azworkspace-person-name = Name
azworkspace-person-name-placeholder = Anna Meyer
azworkspace-person-local = Adresse vor dem @
azworkspace-person-local-placeholder = anna
azworkspace-person-add = Hinzufügen
azworkspace-mailbox-yes = Postfach angelegt
azworkspace-mailbox-no = Postfach noch nicht angelegt
azworkspace-setup-note = Die Schritte in der Reihenfolge, in der sie gemacht werden. Der nächste ist markiert.
azworkspace-setup-install = Das Mailprogramm auf den Server legen
azworkspace-setup-names = Die Einträge zur Webadresse hinzufügen
azworkspace-setup-certificate = Ein Zertifikat holen
azworkspace-setup-address = Die erste Adresse anlegen

## Settings
azworkspace-services-title = Dienste
azworkspace-services-note = Womit diese App spricht, und warum.
azworkspace-services-servers = Ihre Server: über ssh, nur zu den Adressen, die Sie hinzugefügt haben.
azworkspace-services-domains = Ihre Domain: öffentliche Namensabfragen, und die Seite Ihres Anbieters, wenn Sie auf „Weiter“ drücken.
azworkspace-services-dns = Namensserver: jeder einzelne Ihrer Zone, um die Einträge zu sehen.
azworkspace-language-title = Sprache
azworkspace-language-note = Die App folgt der Sprache dieses Computers. Starten Sie sie mit --language en oder --language de, um zu wählen.

## Graphs and alerts (the metrics of the administration core)
azworkspace-part-servers = Server
azworkspace-part-mail = Mail
azworkspace-part-drive = Mail in Ihren Speicher
azworkspace-part-domains = Domains
azworkspace-part-pages = Seiten
azworkspace-part-runners = Runner
azworkspace-part-storage = Speicher
azworkspace-part-workspace = Workspace
azworkspace-dash-overview = Übersicht
azworkspace-dash-servers = Server
azworkspace-dash-mail = Mail
azworkspace-dash-drive = Mail in Ihren Speicher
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
azworkspace-metric-mail-delivered-count = Mail in Ihren Speicher geliefert
azworkspace-metric-mail-failed-count = Fehlgeschlagene Mail
azworkspace-metric-mail-rep-rdns-failed = Reverse-Name nicht bestätigt
azworkspace-metric-mail-rep-listed-count = Sperrlisten, die dich nennen
azworkspace-metric-mail-rep-bounce-percent = Endgültig abgelehnte E-Mails
azworkspace-metric-mail-rep-dmarc-pass-percent = E-Mails, die DMARC bestehen
azworkspace-metric-drive-spool-bytes = Wartende Mail, Größe
azworkspace-metric-drive-spool-files = Wartende Mail, Dateien
azworkspace-metric-drive-unsynced-oldest-seconds = Alter der ältesten wartenden Datei
azworkspace-metric-drive-ack-age-seconds = Zeit seit der letzten Antwort Ihres Speichers
azworkspace-metric-drive-storage-down = Verbindung zu Ihrem Speicher
azworkspace-metric-drive-failed-files = Fehlgeschlagene Dateien
azworkspace-metric-domain-records-drift = Namenszeilen
azworkspace-metric-domain-records-missing = Fehlende Namenszeilen
azworkspace-metric-domain-expiry-days = Domain: Tage übrig
azworkspace-metric-domain-dns-ms = Dauer der Namensabfrage
azworkspace-metric-pages-down = Erreichbarkeit der Seiten
azworkspace-metric-pages-cert-days = Seitenzertifikat: Tage übrig
azworkspace-metric-pages-served-count = Ausgelieferte Seiten
azworkspace-metric-pages-response-ms = Antwortzeit der Seiten
azworkspace-metric-runner-offline = Runner offline
azworkspace-metric-runner-queue-length = Runner-Warteschlange
azworkspace-metric-runner-job-seconds = Dauer der Jobs
azworkspace-metric-runner-job-failed-count = Fehlgeschlagene Jobs
azworkspace-metric-runner-secrets-used-count = Genutzte Geheimnisse
azworkspace-metric-storage-used-bytes = Speicher belegt
azworkspace-metric-storage-plan-bytes = Speicher in Ihrem Tarif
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
azworkspace-alert-sync-lag-1h = Mail auf { $server } wartet seit { $value } darauf, in Ihren Speicher zu kommen.
azworkspace-alert-sync-lag-1h-name = Mail wartet über eine Stunde auf Ihren Speicher
azworkspace-alert-sync-lag-1d = Mail auf { $server } erreicht Ihren Speicher nicht. Die älteste wartet seit { $value }.
azworkspace-alert-sync-lag-1d-name = Mail wartet über einen Tag auf Ihren Speicher
azworkspace-alert-storage-waiting = { $server } wartet auf Ihren Speicher.
azworkspace-alert-storage-waiting-name = Der Server wartet auf Ihren Speicher
azworkspace-alert-storage-down = { $server } erreicht Ihren Speicher nicht.
azworkspace-alert-storage-down-name = Der Server erreicht Ihren Speicher nicht
azworkspace-alert-failed-files = Einige Dateien auf { $server } konnten nicht in Ihrem Speicher gesichert werden: { $value }.
azworkspace-alert-failed-files-name = Dateien konnten nicht in Ihrem Speicher gesichert werden
azworkspace-alert-drift = Die Zeile { $check } von { $domain } ist nicht, wie sie sein soll.
azworkspace-alert-drift-name = Eine Namenszeile weicht ab
azworkspace-alert-drift-required = Die Zeile { $check } von { $domain } fehlt oder ist falsch.
azworkspace-alert-drift-required-name = Eine nötige Namenszeile fehlt oder ist falsch
azworkspace-alert-domain-expiry-30 = { $domain } läuft in { $value } ab. Verlängern Sie bald.
azworkspace-alert-domain-expiry-30-name = Domain läuft in unter 30 Tagen ab
azworkspace-alert-domain-expiry-7 = { $domain } läuft sehr bald ab, in { $value }. Verlängern Sie jetzt.
azworkspace-alert-domain-expiry-7-name = Domain läuft in unter 7 Tagen ab
azworkspace-alert-pages-down = Die Seite { $page } antwortet nicht.
azworkspace-alert-pages-down-name = Eine Seite antwortet nicht
azworkspace-alert-runner-offline = Der Runner { $runner } ist offline.
azworkspace-alert-runner-offline-name = Ein Runner ist offline
azworkspace-alert-custom = { $name }: { $value }. Die Grenze ist { $limit }.
azworkspace-gap-app-only-queue = Die Mail-Warteschlange wird nur gelesen, solange diese App geöffnet ist.
azworkspace-gap-app-only-certificate = Das Zertifikat wird nur gelesen, solange diese App geöffnet ist.
azworkspace-gap-app-only-ports-outside = Die Mail-Ports werden von diesem Computer aus nur geprüft, solange diese App geöffnet ist.
azworkspace-gap-app-only-storage = Die Verbindung zu Ihrem Speicher wird nur angesehen, solange diese App geöffnet ist.
azworkspace-gap-dns = Die Namen von { $domain } konnten nicht abgefragt werden.
azworkspace-gap-domain-expiry = Das Ablaufdatum von { $domain } ist nicht bekannt.
azworkspace-gap-drive-deliver = Die Zustellung der Mail in Ihren Speicher konnte nicht gelesen werden.
azworkspace-gap-drive-missing = Das Programm für Mail in Ihren Speicher ist nicht auf diesem Server.
azworkspace-gap-drive-upload = Das Hochladen in Ihren Speicher konnte nicht gelesen werden.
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
azworkspace-monitor-too-many-series = Der Verlauf enthält so viele Reihen, wie er darf: { $max }. Neue bleiben draußen.
azworkspace-monitor-not-finite = Ein Wert ist keine Zahl und wurde ausgelassen.
azworkspace-monitor-too-many-lines = Die Antwort wurde auf { $max } Linien gekürzt.
azworkspace-monitor-too-many-points = Der Schritt wurde erhöht, damit eine Linie höchstens { $max } Punkte hat.
azworkspace-monitor-file-too-big = Die Verlaufsdatei ist größer als { $max } Bytes und wurde nicht gelesen.
azworkspace-monitor-file-broken = Die Verlaufsdatei ist beschädigt. Sie wurde beiseitegelegt und eine neue begonnen.
azworkspace-monitor-file-tail = Das Ende der Verlaufsdatei war beschädigt und wurde abgeschnitten.
azworkspace-monitor-file-newer = Die Verlaufsdatei stammt aus einer neueren Version dieser App. Sie blieb unberührt.
azworkspace-monitor-line-skipped = Eine Zeile des Verlaufs war nicht lesbar und wurde ausgelassen.
azworkspace-monitor-io = Die Verlaufsdatei konnte nicht gelesen oder geschrieben werden.
azworkspace-monitor-import-invalid = Diese Datei ist kein Dashboard dieser App.
azworkspace-monitor-import-newer = Dieses Dashboard stammt aus einer neueren Version dieser App.
azworkspace-monitor-import-too-big = Diese Datei ist größer als { $max } KiB und wurde nicht gelesen.
azworkspace-monitor-limit-dashboards = Sie können { $max } eigene Dashboards behalten.
azworkspace-monitor-limit-filters = Ein Panel kann höchstens { $max } Filter haben.
azworkspace-monitor-limit-panels-row = Eine Zeile kann höchstens { $max } Panels enthalten.
azworkspace-monitor-limit-panels = Ein Dashboard kann höchstens { $max } Panels enthalten.
azworkspace-monitor-limit-rows = Ein Dashboard kann höchstens { $max } Zeilen enthalten.
azworkspace-monitor-limit-silences = Sie können { $max } Stummschaltungen gleichzeitig behalten.
azworkspace-monitor-limit-thresholds = Ein Panel kann höchstens { $max } Schwellen haben.
azworkspace-monitor-limit-title = Ein Titel kann höchstens { $max } Zeichen haben.
azworkspace-monitor-metric-invalid = Das ist nicht der Name einer Messgröße.
azworkspace-monitor-no-dashboard = Dieses Dashboard gibt es nicht.
azworkspace-monitor-no-panel = Dieses Panel gibt es nicht.
azworkspace-monitor-shipped = Ein Dashboard, das mit der App kommt, lässt sich nicht ändern. Duplizieren Sie es zuerst.
azworkspace-monitor-title-empty = Geben Sie einen Titel an.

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
azworkspace-graphs-import-note = Fügen Sie ein Dashboard ein, das aus dieser App exportiert wurde. Es wird geprüft, bevor es benutzt wird.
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
azworkspace-graphs-copied = Kopiert.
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
azworkspace-graphs-no-data = Noch keine Daten.
azworkspace-graphs-no-data-hint = Die ersten Werte erscheinen nach dem nächsten Blick auf Ihre Server.
azworkspace-graphs-no-data-invented = Dies ist ein Beispielfenster. Es sieht sich nichts an.
azworkspace-graphs-no-panels = Dieses Dashboard hat noch keine Panels. Fügen Sie eines hinzu.
azworkspace-graphs-picked = { $name }: { $value } um { $time }
azworkspace-graphs-as-of = Gemessen { $ago }.
azworkspace-graphs-more-series = { $count ->
    [one] Eine weitere Linie wird nicht gezeichnet.
   *[other] { $count } weitere Linien werden nicht gezeichnet.
}
azworkspace-graphs-history-note = Zeiten sind in UTC. Standardmäßig hält der Verlauf Minuten für 2 Tage, Viertelstunden für 30 Tage und Tage für 2 Jahre.
azworkspace-monitor-install = Verlaufs-Timer installieren
azworkspace-monitor-installing = Der Timer wird installiert
azworkspace-monitor-installed = Der Verlaufs-Timer läuft. Er schreibt jede Minute einen Wert, auch wenn diese App geschlossen ist.
azworkspace-monitor-install-needs-key = Fügen Sie zuerst einen Schlüssel hinzu und bestätigen Sie den Code des Servers.
azworkspace-monitor-install-no-program = Das Programm für die Post in Ihren Speicher ist noch nicht auf diesem Server. Richten Sie zuerst die Post ein.
azworkspace-monitor-install-old-program = Das Programm auf diesem Server ist für den Verlauf zu alt. Aktualisieren Sie es zuerst.
azworkspace-monitor-install-failed = Der Verlaufs-Timer konnte nicht auf den Server gelegt werden (Code { $code }).
azworkspace-monitor-threshold-invalid = Ein Grenzwert muss eine Zahl sein.
azworkspace-monitor-rule-when = { $metric } { $op } { $value }
azworkspace-monitor-rule-rises = { $metric } steigt um { $value } innerhalb von { $minutes } Minuten
azworkspace-monitor-rule-for = { $minutes ->
    [one] eine Minute lang
   *[other] { $minutes } Minuten lang
}
azworkspace-alerts-none = Im Moment meldet sich nichts.
azworkspace-alerts-count = { $count ->
    [one] Eine Warnung ist aktiv.
   *[other] { $count } Warnungen sind aktiv.
}
azworkspace-alerts-firing = Jetzt aktiv
azworkspace-alerts-quiet = Alle Regeln sind ruhig.
azworkspace-alerts-since = Begann { $ago }.
azworkspace-alerts-seen = Sie haben es als gesehen markiert.
azworkspace-alerts-silenced = Es ist stumm geschaltet.
azworkspace-alerts-ack = Gesehen
azworkspace-alerts-silence-hour = Eine Stunde stumm
azworkspace-alerts-silence-day = Einen Tag stumm
azworkspace-alerts-silences = Stumm geschaltet
azworkspace-alerts-silence-line = { $rule } ist stumm geschaltet bis { $until }.
azworkspace-alerts-every-rule = Jede Regel
azworkspace-alerts-unsilence = Stummschaltung beenden
azworkspace-alerts-rules = Regeln
azworkspace-alerts-rules-note = Jede Regel beobachtet einen Wert. Hält ihre Bedingung lange genug an, erscheint eine Zeile in der Liste dessen, was Sie ansehen sollten. Nichts wird per Mail oder an einen Webdienst gesendet.
azworkspace-alerts-turn-off = Ausschalten
azworkspace-alerts-turn-on = Einschalten
azworkspace-alerts-look = Braucht einen Blick
azworkspace-alerts-broken = Braucht eine Änderung
azworkspace-alerts-history = Verlauf
azworkspace-alerts-history-none = Es hat sich noch nichts gemeldet.
azworkspace-alerts-did-fire = hat sich gemeldet
azworkspace-alerts-did-resolve = ist vorbei
azworkspace-alerts-did-ack = wurde als gesehen markiert
azworkspace-alerts-did-silence = wurde stumm geschaltet

## The first setup
azworkspace-ob-step = Schritt { $n } von { $of }
azworkspace-ob-back = Zurück
azworkspace-ob-next = Weiter
azworkspace-ob-begin = Los geht's
azworkspace-ob-finish = Übersicht öffnen
azworkspace-busy-install = Das Mailprogramm wird eingerichtet
azworkspace-busy-health = Das Mailprogramm auf dem Server wird angesehen
azworkspace-ob-install-needed = Richten Sie es zuerst ein. Dann können Sie weitermachen.
azworkspace-ob-install-needs-server = Der Server braucht zuerst seinen Schlüssel und seinen Code. Gehen Sie zu den Schritten davor zurück.
azworkspace-health-not-looked = Noch nicht angesehen.
azworkspace-health-looked = Letzter Blick { $ago }.
azworkspace-health-state-done = Wie gewünscht
azworkspace-health-state-kept = Anders, und so behalten
azworkspace-health-state-needed = Noch nicht gemacht
azworkspace-health-state-differs = Anders, als Azlin es schreibt
azworkspace-ob-skip-storage = Speicher überspringen
azworkspace-ob-stop = Jetzt pausieren
azworkspace-ob-continue = Weitermachen
azworkspace-ob-again = Neu beginnen
azworkspace-ob-back-title = Willkommen zurück
azworkspace-ob-back-lead = Sie haben bei Schritt { $page } pausiert. Alles, was Sie beantwortet haben, ist noch da.
azworkspace-ob-chapter-start = Start
azworkspace-ob-chapter-storage = Speicher
azworkspace-ob-chapter-address = Ihre Adresse
azworkspace-ob-chapter-server = Ihr Server
azworkspace-ob-chapter-setup = Einrichten
azworkspace-ob-chapter-connect = Verbinden
azworkspace-ob-chapter-first = Erste Mail
azworkspace-ob-welcome-title = Ihre eigene Mail, Ihre eigene Adresse
azworkspace-ob-welcome-lead = Azlin Workspace hilft Ihnen, Mail auf Ihrer eigenen Adresse zu betreiben. Sie behalten die Kontrolle. Es dauert etwa 20 Minuten. Sie können jederzeit pausieren und wiederkommen.
azworkspace-ob-welcome-note = Ihre Antworten bleiben auf diesem Computer.
azworkspace-ob-goal-title = Was möchten Sie tun?
azworkspace-ob-goal-lead = Wählen Sie eins. Den Rest können Sie später hinzufügen.
azworkspace-ob-goal-mail = Mail auf meiner eigenen Adresse
azworkspace-ob-goal-mail-note = Wir richten mit Ihnen Schritt für Schritt einen Mailserver ein.
azworkspace-ob-goal-look = Nur umsehen
azworkspace-ob-goal-look-note = Die App öffnen, ohne etwas einzurichten.
azworkspace-ob-goal-needed = Wählen Sie eins, um weiterzumachen.
azworkspace-ob-storage-title = Wo soll Ihre Mail sicher liegen?
azworkspace-ob-storage-lead = Ihre Mail liegt auf Ihrem Server. Sie können auch eine sichere Kopie im Azlin-Speicher halten. Sie entscheiden.
azworkspace-ob-address-title = Wer kümmert sich um Ihre Domain?
azworkspace-ob-address-lead = Geben Sie Ihre Webadresse ein, den Teil nach dem @, und Azlin sieht nach. Oder wählen Sie die Firma selbst.
azworkspace-ob-quick-address = Nachsehen
azworkspace-ob-quick-running = Es wird nachgesehen ...
azworkspace-ob-quick-address-empty = Geben Sie zuerst Ihre Webadresse ein.
azworkspace-ob-quick-address-found = Wir haben sie gefunden. Die Einträge fügen Sie später selbst hinzu.
azworkspace-ob-quick-address-provider = Wir haben sie gefunden. Ihre Namen liegen bei { $provider }.
azworkspace-ob-question-label = Kurze Frage
azworkspace-ob-question-storage = Wenn Sie das überspringen, wo liegt Ihre Mail?
azworkspace-ob-question-storage-a1 = Nur auf meinem Server
azworkspace-ob-question-storage-a2 = Nirgends
azworkspace-ob-question-storage-right = Richtig. Speicher können Sie später in den Einstellungen hinzufügen.
azworkspace-ob-question-storage-wrong = Nicht ganz. Ohne Speicher liegt Ihre Mail nur auf Ihrem Server. Speicher können Sie später in den Einstellungen hinzufügen.
azworkspace-ob-question-address = Welcher Teil von ben@shop.example ist die Webadresse?
azworkspace-ob-question-address-a1 = shop.example
azworkspace-ob-question-address-a2 = ben
azworkspace-ob-question-address-right = Richtig. Genau diese richten wir ein.
azworkspace-ob-question-address-wrong = Nicht ganz. Die Webadresse ist der Teil nach dem @, hier shop.example.
azworkspace-ob-question-key = Ist die öffentliche Hälfte ein Geheimnis?
azworkspace-ob-question-key-a1 = Nein, man darf sie weitergeben
azworkspace-ob-question-key-a2 = Ja, sie bleibt versteckt
azworkspace-ob-question-key-right = Richtig. Nur die andere Hälfte ist geheim.
azworkspace-ob-question-key-wrong = Nicht ganz. Die öffentliche Hälfte darf man weitergeben. Nur die andere Hälfte ist geheim.
azworkspace-ob-server-title = Mail braucht einen kleinen Computer, der immer an ist
azworkspace-ob-server-lead = Das heißt Server. Geben Sie seine Adresse und den Benutzernamen ein, den Ihre Server-Firma Ihnen gegeben hat.
azworkspace-ob-key-title = Diese App mit einem Schlüssel hineinlassen
azworkspace-ob-key-lead = Ein Schlüssel ist wie ein Hausschlüssel, der nur zu Ihrem Server passt. Die App macht ein Paar. Geben Sie dem Server die öffentliche Hälfte. Die andere Hälfte verlässt diesen Computer nie.
azworkspace-ob-fingerprint-title = Ist das Ihr Server?
azworkspace-ob-fingerprint-lead = Ihr Server zeigt einen Code. Vergleichen Sie ihn mit dem Code auf der Seite Ihrer Server-Firma. Sind sie gleich, ist es Ihr Server.
azworkspace-ob-fingerprint-wait = Es wird auf den Code des Servers gewartet.
azworkspace-ob-hostcheck-title = Ihr Server wird angesehen
azworkspace-ob-hostcheck-lead = Ein paar kurze Fragen an Ihren Server.
azworkspace-ob-hostcheck-wait = Der Server wird gefragt ...
azworkspace-ob-install-title = Das Mailprogramm wird eingerichtet
azworkspace-ob-install-lead = Die App legt das Mailprogramm auf Ihren Server. Bitte lassen Sie dieses Fenster offen.
azworkspace-ob-install-go = Jetzt einrichten
azworkspace-ob-dns-title = Fügen Sie die Einträge zu Ihrer Webadresse hinzu
azworkspace-ob-dns-lead = Diese Einträge sagen dem Internet, wohin Ihre Mail geht und wer sie senden darf.
azworkspace-ob-dns-none = Geben Sie zuerst bei Schritt 4 Ihre Webadresse ein.
azworkspace-ob-waiting-title = Warten auf das Internet
azworkspace-ob-waiting-lead = Das Internet braucht ein paar Minuten, um die neuen Einträge zu lernen. Sie können die App schließen. Ihre Antworten bleiben.
azworkspace-ob-waiting-tally = { $found } von { $all } Einträgen sind da.
azworkspace-ob-first-title = Legen Sie Ihre erste Adresse an
azworkspace-ob-first-lead = An diese Adresse schreiben die Leute. Weitere Personen können Sie später hinzufügen.
azworkspace-ob-first-label = Ihre Adresse
azworkspace-ob-first-placeholder = anna
azworkspace-ob-done-title = Sie sind eingerichtet
azworkspace-ob-done-lead = Die Schritte sind erledigt. Die Übersicht behält Ihre Mail im Blick.
azworkspace-ob-done-text = Mail für { $domain } ist auf Ihrem Server eingerichtet.
# Wer verwaltet Ihre Domain (Voreinstellungen)
azworkspace-choice-title = Wer verwaltet Ihre Domain?
azworkspace-choice-native-reason = Sie bleiben in dieser App.
azworkspace-choice-no-domain = Ich habe noch keine Domain
azworkspace-choice-do-not-know = Ich weiß es nicht
azworkspace-choice-manage-myself = Ich verwalte mein DNS selbst
azworkspace-preset-cloudflare-where = DNS, Einträge, Eintrag hinzufügen.
azworkspace-preset-cloudflare-trap = Mail-Einträge müssen „Nur DNS“ sein. Schalten Sie für sie nie die orange Wolke ein.
azworkspace-preset-godaddy-where = Domain Portfolio, Ihre Domain, DNS, Add New Record.
azworkspace-preset-godaddy-trap = Eine Domain mit Domain Protection verlangt weitere Identitätsprüfungen, bevor Sie sie ändern können.
azworkspace-preset-namecheap-where = Domain List, Manage, Advanced DNS.
azworkspace-preset-namecheap-trap = Der Mail-Eintrag steht unter „Mail Settings“ und braucht „Custom MX“. Email Forwarding sperrt den Mail-Eintrag.
azworkspace-preset-porkbun-where = Domain Management, Details, DNS Records.
azworkspace-preset-porkbun-trap = Ein ALIAS-Eintrag zum Parken und ein „*“-Eintrag auf pixie.porkbun.com verhindern neue Einträge. Löschen Sie sie zuerst.
azworkspace-preset-gandi-where = Ihre Domain, DNS Records, Add.
azworkspace-preset-gandi-trap = Die kürzeste Lebensdauer (TTL) ist 300 Sekunden.
azworkspace-preset-ionos-where = Domains & SSL, das Zahnrad, DNS, Eintrag hinzufügen.
azworkspace-preset-ionos-trap = IONOS kann auf einem virtuellen Server den Mail-Port 25 sperren.
azworkspace-preset-hetzner-where = Console, Ihr Projekt, DNS, die Zone, Hinzufügen.
azworkspace-preset-hetzner-trap = Bei neuen Konten sind auf Cloud-Servern die Mail-Ports 25 und 465 geschlossen. Beenden Sie ein Mail-Ziel mit einem Punkt.
azworkspace-preset-ovh-where = Web Cloud, Domainnamen, die DNS-Zone, Eintrag hinzufügen.
azworkspace-preset-ovh-trap = Auf Servern der Public Cloud kann der Mail-Port 25 geschlossen sein.
azworkspace-preset-squarespace-where = Domains, Ihre Domain, DNS, der Stift. Das gilt auch für Domains, die von Google Domains kamen.
azworkspace-preset-squarespace-trap = Änderungen brauchen 24 bis 48 Stunden. Löschen Sie den alten Mail-Eintrag erst, wenn Sie die Login-E-Mail geändert haben.
azworkspace-preset-strato-where = Kunden-Login, Domains, Domainverwaltung, das Zahnrad, DNS.
azworkspace-preset-strato-trap = Der Mail-Eintrag braucht „Eigener Mailserver“. Sein Ziel braucht einen Punkt am Ende und einen eigenen Adress-Eintrag.
azworkspace-preset-inwx-where = Öffnen Sie bei INWX die DNS-Seite Ihrer Domain und legen Sie die Einträge dort an.
azworkspace-preset-hostinger-where = Domain portfolio, Manage, DNS.
azworkspace-preset-hostinger-trap = Der Zonen-Editor funktioniert nur, wenn die Domain die Name-Server von Hostinger nutzt.
azworkspace-preset-epik-where = Ihre Domain, Manage, DNS-Einträge, Eintrag hinzufügen.
# Was die App über eine Domain herausfindet
azworkspace-facts-same = Ihre Domain liegt bei { $host }.
azworkspace-facts-both = Ihre Domain wurde bei { $seller } gekauft. Ihr DNS liegt bei { $host }.
azworkspace-facts-host-only = Das DNS Ihrer Domain liegt bei { $host }.
azworkspace-facts-unknown-with-seller = Ihre Domain wurde bei { $seller } gekauft. Ihre Name-Server sind { $servers }. Wir kennen diesen Anbieter nicht.
azworkspace-facts-unknown = Ihre Name-Server sind { $servers }. Wir kennen diesen Anbieter nicht.
azworkspace-facts-seller-only = Ihre Domain wurde bei { $seller } gekauft. Wir konnten nicht feststellen, wer ihr DNS verwaltet.
azworkspace-facts-nothing = Für { $domain } haben wir keine Name-Server gefunden. Ist der Name richtig geschrieben?
azworkspace-avail-taken = { $name } ist vergeben.
azworkspace-avail-free = { $name } scheint frei zu sein. Der Verkäufer gibt die endgültige Antwort und zeigt den Preis.
azworkspace-avail-cannot-tell = Wir können nicht sagen, ob { $name } frei ist. Die Seite des Verkäufers kann es.
azworkspace-avail-leaving = Die Registry meldet, dass dieser Name gesperrt ist oder bald gelöscht wird.
azworkspace-avail-no-service = Für diese Endung gibt es keine öffentliche Abfrage. Die Seite des Verkäufers kann es sagen.
azworkspace-wait-ask-yours = { $domain } wurde { $year } registriert. Gehört sie Ihnen?
azworkspace-wait-ask-yours-no-year = { $domain } wurde vor einiger Zeit registriert. Gehört sie Ihnen?
azworkspace-wait-registered-no-dns = { $domain } ist registriert. Die Name-Server sind noch nicht da.
azworkspace-wait-not-yet = { $domain } ist noch nicht registriert. Wir schauen bald wieder nach.
azworkspace-wait-appeared-at = Ihre Domain liegt jetzt bei { $host }. Mit { $host } weitermachen?
azworkspace-wait-appeared-unknown = Ihre Domain hat jetzt Name-Server: { $servers }. Wir kennen diesen Anbieter nicht. Sie können die Einträge selbst kopieren.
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
azworkspace-adv-zone-hint = Erhöhen Sie die Seriennummer der Zone und laden Sie sie neu.
azworkspace-adv-servers-capped = Es werden höchstens { $max } Server benutzt.
azworkspace-adv-server-invalid = „{ $text }“ ist nicht die Adresse eines Name-Servers.
azworkspace-zone-no-servers = Die Zone { $zone } hat keinen Name-Server, den wir abfragen können.
azworkspace-zone-not-delegated = Die Zone { $zone } ist noch nicht delegiert. Nennen Sie einen Server mit seiner Adresse.
azworkspace-zone-server-no-address = Der Name-Server { $host } hat keine Adresse.
azworkspace-zone-ask-failed = Die Abfrage dieses Servers ist fehlgeschlagen.
# Die Upgrade-Karte (nur lesen)
azworkspace-upgrade-url-refused = Die Adresse der Liste neuer Versionen ist nicht erlaubt. Erlaubt ist nur https.
azworkspace-upgrade-offline = Die Liste neuer Versionen ist nicht erreichbar. Gezeigt wird die letzte Antwort.
azworkspace-upgrade-unreadable = Die Liste neuer Versionen konnte nicht gelesen werden.
azworkspace-upgrade-rate-limited = Die Liste neuer Versionen bittet uns zu warten. Gezeigt wird die letzte Antwort.
azworkspace-upgrade-status = Die Liste neuer Versionen hat mit dem Status { $status } geantwortet.
azworkspace-upgrade-available = Stalwart { $installed } ist installiert. { $newest } ist verfügbar.
azworkspace-upgrade-current = Stalwart { $installed } ist installiert. Das ist die neueste Version.
azworkspace-upgrade-ahead = Stalwart { $installed } ist installiert. Das ist neuer als die neueste veröffentlichte Version.
azworkspace-upgrade-newest-unknown = Stalwart { $installed } ist installiert. Die neueste Version haben wir noch nicht abgefragt.
azworkspace-upgrade-installed-unknown = Wir konnten die installierte Version von Stalwart nicht lesen.
azworkspace-upgrade-untested = Azlin hat Versionen bis { $tested } getestet. Die neueste ist noch nicht getestet.
azworkspace-upgrade-program = { $name } { $version } ist installiert.
azworkspace-upgrade-program-missing = { $name } ist nicht installiert.
azworkspace-upgrade-updates-none = Das System ist auf dem neuesten Stand.
azworkspace-upgrade-updates = Wartende Updates: { $total }. Davon für die Sicherheit: { $security }.
azworkspace-upgrade-updates-unknown = Wir können nicht sagen, welche System-Updates warten.
azworkspace-upgrade-restart-needed = Ein Neustart ist nötig.
azworkspace-upgrade-cert-days = Das Zertifikat ist noch { $days } Tage gültig.
azworkspace-upgrade-cert-expired = Das Zertifikat ist abgelaufen.
azworkspace-upgrade-cert-renews = Es erneuert sich von selbst.
# Auf welchem Weg die DNS-Einträge geschrieben werden
azworkspace-path-why-own-servers = Ihre Domain nutzt Ihre eigenen Name-Server.
azworkspace-path-own = Ihre Domain nutzt Ihre eigenen Name-Server. Sie kopieren { $count } Einträge in Ihre Zone. Azlin prüft jeden gegen Ihre Server.
azworkspace-path-native = Azlin ändert die DNS-Einträge bei { $provider } mit Ihrem Schlüssel.
azworkspace-path-one-click = { $provider } öffnet eine Seite, die die Einträge zeigt und Ihre Freigabe verlangt.
azworkspace-path-calm = { $provider } kann Einträge anlegen, aber noch nicht für Azlin. Sie kopieren { $count } Einträge. Azlin prüft jeden für Sie.
azworkspace-path-calm-unknown = Wir wissen nicht, wer Ihr DNS verwaltet. Sie kopieren { $count } Einträge. Azlin prüft jeden für Sie.
azworkspace-adv-calm = Es ist nichts falsch. So machen es auch alle, die eigene Namensserver betreiben.
azworkspace-copy-name = Namen kopieren
azworkspace-copy-value = Wert kopieren
azworkspace-adv-copy-line = Den Eintrag kopieren
azworkspace-adv-check-title = Jetzt prüfen
azworkspace-adv-server-found = { $server } hat geantwortet: { $found } von { $total } Einträgen stimmen
azworkspace-adv-not-green = Noch nicht grün
azworkspace-adv-silent-note = Ein Server, der nicht antwortet, ist kein Fehler. Azlin fragt in 30 Sekunden noch einmal.
azworkspace-adv-check-again = Noch einmal prüfen
azworkspace-adv-back-to-lines = Zurück zu den Einträgen
# Seite 4: wer sich um Ihre Domain kümmert, ein gewünschter Name, das Warten darauf
azworkspace-pick-picked = Wir haben { $host } für Sie gewählt.
azworkspace-pick-continue-with = Weiter mit { $host }
azworkspace-pick-native-next = Als Nächstes verbinden Sie Ihr Konto bei { $host }. Azlin zeigt, was es dafür braucht. Den Schlüssel können Sie jederzeit entziehen.
azworkspace-pick-rows-next = Als Nächstes zeigt Azlin die Einträge, die Sie bei { $host } hinzufügen. Azlin prüft jeden einzelnen.
azworkspace-pick-advanced-next = Die Einträge fügen Sie selbst hinzu. Azlin zeigt sie Ihnen und prüft jeden einzelnen.
azworkspace-pick-show-lines = Stattdessen die Einträge zeigen
azworkspace-pick-need-name = Kaufen Sie zuerst einen Namen. Azlin wartet hier darauf.
azworkspace-pick-need-wait = Azlin wartet auf Ihren Namen.
azworkspace-name-title = Möchten Sie eine neue Domain?
azworkspace-name-lead = Geben Sie einen Namen ein, der Ihnen gefällt. Azlin fragt im Internet, ob er frei aussieht.
azworkspace-name-field = Ein Name, der Ihnen gefällt
azworkspace-name-placeholder = meine-post.org
azworkspace-name-check = Prüfen
azworkspace-name-empty = Geben Sie zuerst einen Namen ein.
azworkspace-name-looks-free = Sieht frei aus
azworkspace-name-taken = Vergeben
azworkspace-name-cannot-tell = Unklar
azworkspace-name-kept = Azlin behält die letzten { $count } Namen, die Sie geprüft haben.
azworkspace-name-buy-title = Woanders kaufen
azworkspace-name-buy-note = Öffnet die Seite des Anbieters.
azworkspace-name-copy = Namen kopieren
azworkspace-name-bought = Ich habe ihn gekauft
azworkspace-name-back = Zurück zur Liste
azworkspace-wait-title = Warten auf { $name }
azworkspace-wait-lead = Wenn Sie den Namen gekauft haben, erscheint er hier. Azlin schaut alle 30 Sekunden nach und bei jedem Start noch einmal.
azworkspace-wait-look = Jetzt nachsehen
azworkspace-wait-yes = Ja, er gehört mir
azworkspace-wait-no = Nein, er gehört mir nicht
# Die Einträge bei Cloudflare, geschrieben mit einem Schlüssel, den der Benutzer einfügt
azworkspace-cf-title = Einträge bei { $host } hinzufügen
azworkspace-cf-lead = Azlin schreibt die Einträge für Sie. Sie geben ihm einen Schlüssel, der das DNS dieser einen Domain ändern darf. Der Schlüssel bleibt in diesem Fenster. Er wird nie gespeichert. Sie können ihn jederzeit wegnehmen.
azworkspace-cf-where = Bei Cloudflare: My Profile, API Tokens, Create token, die Vorlage "Edit zone DNS", nur diese Domain. Kopieren Sie den Schlüssel und fügen Sie ihn hier ein.
azworkspace-cf-key = Schlüssel von Cloudflare
azworkspace-cf-key-placeholder = Fügen Sie den Schlüssel hier ein
azworkspace-cf-token-shape = Das sieht nicht nach einem Schlüssel aus. Kopieren Sie ihn noch einmal von Cloudflare, ohne Leerzeichen.
azworkspace-cf-check = Schlüssel prüfen
azworkspace-cf-write = Einträge hinzufügen
azworkspace-cf-need-check = Prüfen Sie zuerst den Schlüssel.
azworkspace-cf-forget = Schlüssel wegnehmen
azworkspace-cf-ready = Der Schlüssel funktioniert. { $domain } liegt bei Cloudflare, im Konto { $account }. { $count } Einträge werden hinzugefügt.
azworkspace-cf-done = { $created } Einträge hinzugefügt, { $kept } waren schon richtig.
azworkspace-cf-replaced = { $count } Ihrer Einträge wurden ersetzt: { $names }
azworkspace-cf-conflicts = { $count ->
    [one] Ein Eintrag von Ihnen ist im Weg und wurde nicht angefasst: { $names }
   *[other] { $count } Einträge von Ihnen sind im Weg und wurden nicht angefasst: { $names }
}
azworkspace-cf-replace = Ersetzen
azworkspace-cf-replace-note = Ersetzen nimmt Ihren Eintrag weg und setzt unseren dorthin.
azworkspace-busy-cf = Es wird mit Cloudflare gesprochen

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
azworkspace-versions-changed-note = Öffnet die Hinweise zur Version.
azworkspace-versions-read-first = Lesen Sie zuerst die Hinweise: Diese Version braucht vielleicht eine Migration.
azworkspace-versions-by-hand = Das Upgrade von hier aus kommt in einer späteren Version. Die Hinweise sagen, wie es von Hand geht.
azworkspace-versions-last-checked = Zuletzt geprüft { $ago }.
azworkspace-versions-never = Nach der neuesten Version wurde noch nicht gefragt.
azworkspace-versions-not-looked = Noch nicht angesehen. Drücken Sie „Jetzt prüfen“.
azworkspace-versions-facts-failed = Wir konnten die Versionen auf dem Server nicht lesen.
azworkspace-versions-command = Um das System von Hand zu aktualisieren, führen Sie dies auf dem Server aus:
azworkspace-versions-no-key = Dieser Server hat noch keinen Schlüssel. Wir können ihn nicht ansehen.
azworkspace-busy-versions = Die Versionen werden gelesen

## Postfächer, Korrekturen und das Zertifikat
azworkspace-busy-mailbox = Das Postfach wird auf dem Server angelegt
azworkspace-busy-fix = Es wird auf dem Server korrigiert
azworkspace-fix-not-here = Diese Korrektur wird nicht von hier aus gemacht.
azworkspace-fix-needs-key = Der Server braucht zuerst seinen Schlüssel und seinen Code. Fügen Sie sie auf der Seite Server hinzu.
azworkspace-fix-done-restart = Das Mail-Programm wurde neu gestartet.
azworkspace-fix-done-open-ports = Die Zugänge des Servers sind offen.
azworkspace-fix-done-certificate = Der Server wurde um ein Zertifikat gebeten. Das dauert ein bis zwei Minuten.
azworkspace-mailbox-needs-server = Es gibt noch keinen Server, auf dem das Postfach angelegt werden kann. Richten Sie zuerst Ihren Server ein.
azworkspace-mailbox-no-password = Der Server hat das Postfach von { $address } angelegt, aber das Passwort nicht genannt. Legen Sie das Postfach noch einmal an, um ein neues zu bekommen.
azworkspace-mailbox-made-log = Das Postfach von { $address } wurde angelegt.
azworkspace-mailbox-make = Postfach anlegen
azworkspace-mailbox-new-password = Neues Passwort
azworkspace-cert-title = Das Zertifikat
azworkspace-cert-lead = Mail-Programme vertrauen Ihrem Server nur mit einem Zertifikat. Ihr Server fragt von selbst danach, sobald Ihre Einträge da sind.
azworkspace-cert-wait-lines = Ihre Einträge sind noch nicht alle da. Das Zertifikat kommt danach, weil die Stelle zuerst Ihre Namen nachschlägt.
azworkspace-cert-asked = Der Server fragt gerade nach dem Zertifikat. Das dauert ein bis zwei Minuten. Sehen Sie danach noch einmal nach.
azworkspace-cert-get = Zertifikat holen
azworkspace-cert-look = Noch einmal ansehen
azworkspace-ob-waiting-needed = Ihre ersten Einträge sind noch nicht da. Sie können jetzt anhalten und später weitermachen.
azworkspace-ob-first-empty = Tippen Sie zuerst den Teil der Adresse vor dem @.
azworkspace-ob-first-preview = Ihre Adresse wird { $address } sein.
azworkspace-ob-first-password = Der Server legt das Passwort fest. Es wird einmal gezeigt. Geben Sie es der Person sofort weiter.
azworkspace-ob-signin-title = Mit einer Mail-App anmelden
azworkspace-ob-signin-lead = Tragen Sie diese Angaben in die Mail-App Ihres Telefons oder Computers ein.
azworkspace-ob-signin-user = Benutzername
azworkspace-ob-signin-server = Mail-Server
azworkspace-ob-signin-imap = Port für eingehende Mails (IMAP)
azworkspace-ob-signin-smtp = Port für ausgehende Mails (SMTP)
azworkspace-ob-signin-password = Das Passwort ist das, das einmal gezeigt wurde. Ist es verloren, legen Sie unter Mail ein neues an.

## Mail im Speicher sichern (der Reiter Abgleich unter Mail)
azworkspace-view-sync = Abgleich
azworkspace-busy-sync = Die Kopie Ihrer E-Mails wird angesehen
azworkspace-busy-sync-write = Der Server wird informiert
azworkspace-sync-saved = Der Server hat die neue Regel.
azworkspace-sync-held-now = Das Löschen ist angehalten.
azworkspace-sync-released-now = Das Löschen geht weiter.
azworkspace-sync-needs-server = Es gibt noch keinen Server, dem das mitgeteilt werden kann. Richten Sie zuerst Ihren Server ein.
azworkspace-sync-log-empty = Im Protokoll steht noch nichts.
azworkspace-sync-exported = Das Protokoll wurde kopiert.
azworkspace-sync-write-failed = Der Server hat die Regel nicht angenommen. Es wurde nichts geändert.
azworkspace-sync-read-failed = Der Server hat nicht geantwortet.
azworkspace-sync-nothing = Es gibt noch kein Postfach, das kopiert werden kann.
azworkspace-sync-nothing-note = Legen Sie zuerst unter Postfächer ein Postfach an. Danach beginnt die Kopie.
azworkspace-sync-none-title = Noch nicht eingerichtet
azworkspace-sync-none-lead = Ihre E-Mails bleiben nur auf Ihrem Server. Geht der Server verloren, gehen auch die E-Mails verloren. Fügen Sie Speicher hinzu, um eine sichere Kopie zu behalten.
azworkspace-sync-add-storage = Speicher hinzufügen
azworkspace-sync-none-note = Sonst ändert sich nichts. Ihre E-Mail funktioniert wie bisher.
azworkspace-sync-not-looked = Der Server wurde noch nicht gefragt. Drücken Sie Jetzt prüfen.
azworkspace-sync-missing-title = Das Kopierprogramm ist nicht auf dem Server
azworkspace-sync-missing = Das Programm, das Ihre E-Mails in Ihren Speicher kopiert, ist auf diesem Server nicht installiert.
azworkspace-sync-missing-note = Es wird zusammen mit der Verbindung zum Speicher installiert. Ihre E-Mails bleiben unberührt.
azworkspace-sync-idle-title = Wartet auf die Verbindung zum Speicher
azworkspace-sync-idle = Das Kopierprogramm ist installiert und noch nicht gestartet. Es startet, sobald die Verbindung zum Speicher auf den Server geschrieben ist.
azworkspace-sync-setting-title = Die Kopie auf dem Server löschen, sobald sie in Ihrem Speicher sicher ist
azworkspace-sync-setting-lead = Der Server behält dann keine alten E-Mails. Ein Mailprogramm, das mit dem Server spricht (IMAP), sieht nur, was noch da ist. Ihre E-Mails bleiben in Ihrem Speicher. Eine Nachricht wird erst gelöscht, wenn Ihr Speicher sie hat und sie zurückgelesen und geprüft wurde.
azworkspace-sync-on = An
azworkspace-sync-off = Aus
azworkspace-sync-wait-label = Vor dem Löschen warten
azworkspace-sync-delay-none = Nicht warten
azworkspace-sync-delay-hour = 1 Stunde
azworkspace-sync-delay-day = 24 Stunden
azworkspace-sync-delay-week = 7 Tage
azworkspace-sync-delay-month = 30 Tage
azworkspace-sync-held = Das Löschen ist angehalten. Es wird nichts gelöscht, bis Sie fortfahren.
azworkspace-sync-go-on = Mit dem Löschen fortfahren
azworkspace-sync-stop = Löschen anhalten
azworkspace-sync-old-title = Alte E-Mails auf dem Server
azworkspace-sync-old-lead = { $count ->
    [one] Eine Nachricht lag schon auf dem Server, bevor die Kopie begann. Was soll damit geschehen?
   *[other] { $count } Nachrichten lagen schon auf dem Server, bevor die Kopie begann. Was soll damit geschehen?
}
azworkspace-sync-old-keep = Kopieren und auf dem Server behalten
azworkspace-sync-old-delete = Kopieren, dann jede vom Server löschen, nachdem sie geprüft wurde
azworkspace-sync-old-needs-delete = Schalten Sie zuerst das Löschen ein.
azworkspace-sync-old-note = Das wird nur einmal gefragt. Neue E-Mails folgen der Einstellung oben.
azworkspace-sync-old-kept = { $count ->
    [one] Eine alte Nachricht wird kopiert und bleibt auf dem Server.
   *[other] { $count } alte Nachrichten werden kopiert und bleiben auf dem Server.
}
azworkspace-sync-old-deleted = { $count ->
    [one] Eine alte Nachricht wird kopiert und danach vom Server gelöscht, sobald sie geprüft ist.
   *[other] { $count } alte Nachrichten werden kopiert und danach vom Server gelöscht, sobald sie geprüft sind.
}
azworkspace-sync-progress-title = Abgleich mit Ihrem Speicher
azworkspace-sync-count-copying = Werden kopiert
azworkspace-sync-count-waiting = Geprüft, wartet
azworkspace-sync-count-deleted = Vom Server gelöscht
azworkspace-sync-count-kept = Auf dem Server behalten
azworkspace-sync-problems = { $count ->
    [one] Eine Nachricht blieb auf dem Server oder konnte nicht kopiert werden. Sehen Sie im Protokoll nach.
   *[other] { $count } Nachrichten blieben auf dem Server oder konnten nicht kopiert werden. Sehen Sie im Protokoll nach.
}
azworkspace-sync-never-deleted = Eine Nachricht, die nicht geprüft wurde, wird nie gelöscht.
azworkspace-sync-log-title = Protokoll auf dem Server
azworkspace-sync-export = Protokoll kopieren
azworkspace-sync-log-note = Das Protokoll enthält die Zeit, die ersten 8 Zeichen des Hashs und den Zustand. Keinen Betreff, keine Adresse.
azworkspace-sync-step-seen = bemerkt
azworkspace-sync-step-sealed = für Ihren Speicher versiegelt
azworkspace-sync-step-verified = in Ihrem Speicher geprüft
azworkspace-sync-step-deleted = vom Server gelöscht
azworkspace-sync-step-kept = geprüft, auf dem Server behalten
azworkspace-sync-step-skipped = auf dem Server gelassen
azworkspace-sync-step-failed = konnte nicht kopiert werden
azworkspace-sync-code-storage-down = Der Speicher antwortet nicht. Es geht nichts verloren. Die Kopie geht weiter, sobald er antwortet.
azworkspace-sync-code-storage-denied = Der Speicher hat die Anmeldung des Servers abgelehnt.
azworkspace-sync-code-storage-full = Der Speicher ist voll oder kann nicht beschrieben werden.
azworkspace-sync-code-clock = Die Uhr des Servers geht falsch. Stellen Sie sie richtig, damit der Speicher ihn annimmt.
azworkspace-sync-code-credentials = Die Anmeldung beim Speicher ist abgelaufen. Erneuern Sie sie in den Einstellungen.
azworkspace-sync-code-update = Aktualisieren Sie Azlin auf dem Server.
azworkspace-sync-code-disk = Die Platte des Servers ist fast voll. Die Kopie wartet. Es geht keine E-Mail verloren.
azworkspace-sync-code-jmap-down = Das Mailprogramm hat dem Kopierprogramm nicht geantwortet.
azworkspace-sync-code-jmap-denied = Das Mailprogramm hat das Passwort eines Postfachs nicht angenommen. Erzeugen Sie unter Postfächer ein neues Passwort.
azworkspace-sync-code-waiting = Das Kopierprogramm wartet auf seine Regeln oder auf die Verbindung zum Speicher.
azworkspace-sync-code-large = Eine Nachricht ist für den Speicher zu groß. Sie bleibt auf dem Server.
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
azworkspace-rule-peer = Nennen Sie den Server, für den der schwächere Austausch erlaubt ist.
azworkspace-rule-refused = Die Ausnahme konnte nicht angelegt werden ({ $code }).


# Follow-up lane: the Cloudflare Registrar (WS-22)
azworkspace-reg-account-invalid = Diese Cloudflare-Kontonummer sieht nicht richtig aus.
azworkspace-reg-already = Du hast { $name } schon gekauft.
azworkspace-reg-answer-unreadable = Cloudflare hat eine Antwort geschickt, die Azlin nicht lesen kann.
azworkspace-reg-buy-button = { $name } für { $price } { $currency } kaufen
azworkspace-reg-cap-changed = Die Grenze war { $was }. Jetzt ist sie { $now }.
azworkspace-reg-cap-currency = „{ $currency }“ ist keine Währung. Die Grenzen gelten in USD.
azworkspace-reg-confirm-mismatch = Was auf dem Bildschirm steht, ist nicht das, was du kaufen würdest. Es wurde nichts gekauft. Sieh dir { $name } noch einmal an.
azworkspace-reg-confirm = Das belastet dein Cloudflare-Konto mit { $price } { $currency } für ein Jahr. Du kannst es nicht rückgängig machen. Cloudflare erstattet nichts zurück.
azworkspace-reg-confirm-premium = { $name } ist ein Premium-Name. Das belastet dein Cloudflare-Konto mit { $price } { $currency } für ein Jahr. Der Preis ist hoch. Du kannst es nicht rückgängig machen. Cloudflare erstattet nichts zurück.
azworkspace-reg-currency = Cloudflare nennt den Preis in { $currency }. Deine Grenze gilt in { $cap_currency }. Es wurde nichts gekauft.
azworkspace-reg-expired = { $name } ist am { $date } abgelaufen. Verlängere den Namen jetzt bei Cloudflare.
azworkspace-reg-expires-red = { $name } läuft am { $date } ab, in { $days } Tagen. Verlängere den Namen bei Cloudflare.
azworkspace-reg-expires-yellow = { $name } läuft am { $date } ab. Verlängere den Namen bei Cloudflare.
azworkspace-reg-journal-unreadable = Die Liste deiner Käufe lässt sich nicht lesen. Es wird nichts gekauft, bis du in dein Cloudflare-Konto gesehen hast.
azworkspace-reg-journal-write = Die Liste deiner Käufe lässt sich nicht speichern. Es wurde nichts gekauft.
azworkspace-reg-name-invalid = „{ $name }“ ist kein Name, den man kaufen kann.
azworkspace-reg-no-agreement = Cloudflare möchte zuerst, dass du die Bedingungen annimmst. Tu das in deinem Cloudflare-Konto. Es wurde nichts gekauft.
azworkspace-reg-no-contact = Dein Cloudflare-Konto hat keinen Kontakt für den Inhaber des Namens. Trage bei Cloudflare einen ein. Es wurde nichts gekauft.
azworkspace-reg-no-funds = Dein Cloudflare-Konto kann das nicht bezahlen. Es wurde nichts gekauft.
azworkspace-reg-no-payment = Dein Cloudflare-Konto hat keine Zahlungsart. Trage bei Cloudflare eine ein. Es wurde nichts gekauft.
azworkspace-reg-no-price = Cloudflare hat keinen Preis für { $name } genannt. Es wurde nichts gekauft.
azworkspace-reg-over-cap = { $price } { $currency } sind mehr als deine Grenze von { $cap } { $currency } für einen Namen. Es wurde nichts gekauft. Du kannst die Grenze unter Domains in der Karte Ausgabengrenzen erhöhen.
azworkspace-reg-over-day = Nach den { $spent } { $currency } des letzten Tages sind { $price } { $currency } mehr als deine Grenze von { $cap } { $currency } für einen Tag. Es wurde nichts gekauft.
azworkspace-reg-pending = Ein Kauf von { $name } ist noch offen. Sieh zuerst in dein Cloudflare-Konto.
azworkspace-reg-poll-timeout = Cloudflare arbeitet noch an { $name }. Azlin sieht wieder nach, wenn du es öffnest.
azworkspace-reg-premium-off = { $name } ist ein Premium-Name. Azlin verkauft solche Namen nicht. Öffne die Seite von Cloudflare.
azworkspace-reg-state-action = Cloudflare braucht etwas von dir für { $name }. Öffne dein Cloudflare-Konto.
azworkspace-reg-state-blocked = Cloudflare hat den Kauf von { $name } angehalten. Öffne dein Cloudflare-Konto.
azworkspace-reg-state-done = { $name } gehört dir.
azworkspace-reg-state-failed = Cloudflare konnte { $name } nicht eintragen ({ $code }): { $message }
azworkspace-reg-state-progress = Cloudflare trägt { $name } ein.
azworkspace-reg-state-unknown = Cloudflare hat keine Antwort für { $name }.
azworkspace-reg-too-many = Frage höchstens { $max } Namen auf einmal ab.
azworkspace-reg-unknown = Wir wissen noch nicht, ob der Kauf von { $name } geklappt hat. Sieh in dein Cloudflare-Konto.
azworkspace-reg-verdict-buy = Du kannst ihn kaufen.
azworkspace-reg-verdict-not-allowed = Nicht erlaubt.
azworkspace-reg-verdict-not-api = Cloudflare kann diese Endung nicht über seine Schnittstelle verkaufen. Öffne die Seite von Cloudflare.
azworkspace-reg-verdict-not-supported = Cloudflare verkauft diese Endung nicht.
azworkspace-reg-verdict-premium = Premium: ein hoher Preis.
azworkspace-reg-verdict-taken = Vergeben.
azworkspace-reg-verdict-unknown = Nicht zu sagen.

# Follow-up lane: the Cloudflare Registrar (WS-22), the key
azworkspace-reg-token-denied = Cloudflare hat diesen Schlüssel zum Kaufen eines Namens nicht angenommen (Code { $code }). Der Schlüssel braucht das Recht, die Registrierstelle zu benutzen. Ein Schlüssel, der nur DNS ändert, kann nicht kaufen.

# Follow-up lane: move the DNS to Cloudflare (WS-24)
azworkspace-move-already-cloudflare = { $domain } nutzt Cloudflare schon für sein DNS. Es gibt nichts umzuziehen.
azworkspace-move-zone-elsewhere = { $domain } ist bei Cloudflare schon in einem anderen Konto. Melden Sie sich in diesem Konto an, oder entfernen Sie den Namen dort zuerst.
azworkspace-move-scan-after-switch = Die Namensserver von { $domain } sind schon die von Cloudflare. Die alten Zeilen lassen sich dort nicht mehr lesen. Fügen Sie stattdessen Ihre alte Zonendatei ein.
azworkspace-move-scan-failed = Kein Server von { $domain } hat geantwortet. Prüfen Sie Ihre Verbindung und versuchen Sie es noch einmal, oder fügen Sie Ihre alte Zonendatei ein.
azworkspace-move-file-capped = Die Datei war zu lang. Die App hat bis zu { $records } Zeilen und { $kilobytes } KB gelesen. Teilen Sie sie in zwei Teile und fügen Sie den Rest ein.
azworkspace-move-new-servers-unreachable = Die neuen Namensserver sind noch nicht zu finden. Warten Sie ein wenig und versuchen Sie es noch einmal.
azworkspace-move-not-copied = { $count } Zeilen sind noch nicht bei Cloudflare. Kopieren Sie sie zuerst.
azworkspace-move-session-write = Der Stand dieses Umzugs konnte nicht gespeichert werden.
azworkspace-move-session-unreadable = Der gespeicherte Stand dieses Umzugs lässt sich nicht lesen. Beginnen Sie den Umzug neu. Bei Cloudflare geht nichts verloren.
azworkspace-move-cannot-redirect = Eine Weiterleitung Ihres alten Anbieters. Bei Cloudflare ist das eine Weiterleitungsregel. Legen Sie sie dort von Hand an.
azworkspace-move-cannot-dnssec = Eine DNSSEC-Zeile. Cloudflare macht seine eigene. Es gibt nichts zu kopieren.
azworkspace-move-cannot-type = Eine Zeile vom Typ { $type }. Die App kopiert diesen Typ nicht. Fügen Sie ihn bei Cloudflare von Hand hinzu.
azworkspace-move-cannot-directive = In der Datei steht { $name }. Das befolgt die App nie. Fügen Sie die Zeilen selbst ein.
azworkspace-move-cannot-class = Eine Zeile mit einer anderen Klasse als IN. Cloudflare nimmt sie nicht.
azworkspace-move-cannot-outside = Dieser Name gehört nicht zu Ihrer Domain. Er wurde weggelassen.
azworkspace-move-cannot-badline = Diese Zeile ließ sich nicht lesen. Prüfen Sie sie in Ihrer alten Zonendatei.
azworkspace-move-cannot-unreadable = Die alten Server haben hier eine Dienstzeile, und die App kann ihren Wert nicht lesen. Fügen Sie Ihre alte Zonendatei ein, oder legen Sie sie bei Cloudflare von Hand an.
azworkspace-move-cannot-refused = Cloudflare hat diese Zeile nicht genommen. Fügen Sie sie bei Cloudflare von Hand hinzu.
azworkspace-move-state-copied = Kopiert
azworkspace-move-state-to-copy = Noch zu kopieren
azworkspace-move-state-different = Bei Cloudflare anders
azworkspace-move-state-cannot = Lässt sich nicht kopieren
azworkspace-move-state-only-cloudflare = Nur bei Cloudflare
azworkspace-move-dnssec-off = DNSSEC ist aus. Sie können weitermachen.
azworkspace-move-dnssec-on = DNSSEC ist an ({ $count } Schlüsselzeilen bei der Registry). Schalten Sie es zuerst bei Ihrem Registrar aus. Warten Sie, bis die alte Zeile weg ist, etwa einen Tag. Sonst funktioniert Ihre Domain für viele Menschen nicht mehr.
azworkspace-move-dnssec-unknown = Die App konnte DNSSEC nicht prüfen. Stellen Sie sicher, dass es bei Ihrem Registrar aus ist, bevor Sie die Namensserver ändern.
azworkspace-move-wait-old = Die Registry zeigt noch die alten Namensserver: { $servers }. Das kann Minuten dauern, oder ein bis zwei Tage.
azworkspace-move-wait-mixed = Die Registry zeigt alte und neue Namensserver: { $servers }. Die Änderung ist unterwegs.
azworkspace-move-wait-other = Die Registry zeigt andere Namensserver als die alten und die von Cloudflare: { $servers }. Prüfen Sie, was Sie eingegeben haben.
azworkspace-move-wait-new = Die Registry zeigt die Namensserver von Cloudflare. Wir warten, bis Cloudflare „aktiv“ meldet.
azworkspace-move-wait-new-asked = Die Registry zeigt die Namensserver von Cloudflare. Cloudflare wurde um eine Prüfung gebeten. Wir warten, bis es „aktiv“ meldet.
azworkspace-move-wait-active = Cloudflare kümmert sich jetzt um Ihr DNS.

# Follow-up lane: the upgrade of the mail server (WS-21)
azworkspace-upgrade-step-preflight = Den Mailserver ansehen
azworkspace-upgrade-step-hold = Eingehende Mail anhalten. Absender versuchen es später noch einmal.
azworkspace-upgrade-step-stop = Den Mailserver stoppen
azworkspace-upgrade-step-backup = Ihre Mail und Einstellungen kopieren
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
azworkspace-upgrade-backup-count = Die Kopie Ihrer Mail ist nicht vollständig.
azworkspace-upgrade-no-old-program = Die alte Version ist nicht mehr auf dem Server. Ihre Kopie bleibt erhalten.
azworkspace-upgrade-step-failed = Der Schritt { $step } ist mit dem Code { $code } fehlgeschlagen. { $detail }
azworkspace-upgrade-unfinished = Ein früheres Upgrade wurde nicht beendet. Setzen Sie es fort oder gehen Sie zuerst zurück.
azworkspace-upgrade-no-install = Wir können nicht erkennen, welche Version des Mailservers hier läuft.
azworkspace-upgrade-same = Der Mailserver läuft schon mit { $version }.
azworkspace-upgrade-unhealthy = Der Mailserver arbeitet gerade nicht richtig. Beheben Sie das vor dem Upgrade.
azworkspace-upgrade-nothing-to-continue = Es wartet kein Upgrade.
azworkspace-upgrade-marker-unreadable = Die Notiz über das unfertige Upgrade kann nicht gelesen werden.
azworkspace-upgrade-interrupted = Der Weg zurück wurde unterbrochen.
azworkspace-upgrade-by-user = Sie sind zurückgegangen.
azworkspace-upgrade-done = Ihr Mailserver läuft jetzt mit { $release }.
azworkspace-upgrade-backup-kept = Ihre Kopie von vorher liegt in { $backup }.
azworkspace-upgrade-rolled-back = Das Upgrade hat nicht funktioniert. Die alte Version { $version } läuft wieder, mit Ihrer Mail wie vorher.
azworkspace-upgrade-kept-data = Die Daten des gescheiterten Versuchs liegen in { $kept }.
azworkspace-upgrade-rollback-failed = Die alte Version konnte nicht zurückgespielt werden. Eingehende Mail bleibt angehalten. Löschen Sie nichts auf dem Server.
azworkspace-key-store-failed = Der Schlüsselspeicher dieses Computers hat den Schlüssel { $name } nicht angenommen. Entsperren Sie ihn und versuchen Sie es erneut.
azworkspace-key-store-missing = Der Schlüssel { $name } ist nicht im Schlüsselspeicher dieses Computers. Fügen Sie den Schlüssel erneut hinzu.
azworkspace-ssh-agent-unavailable = Dieser Computer kann den Schlüssel für ssh nicht im Speicher halten: es gibt keinen ssh-agent. Die App nutzt stattdessen ihre eigene Verbindung.
azworkspace-ssh-key-paste-needs-store = Ein eingefügter Schlüssel wird im Schlüsselspeicher dieses Computers abgelegt. Nutzen Sie das Einfügefeld der Schlüsselseite.
azworkspace-test-mail-ok = Eine Testmail an { $address } ist angekommen und wurde gelesen ({ $seconds } Sekunden).
azworkspace-test-mail-late = Der Server hat die Testmail an { $address } angenommen, sie kam aber innerhalb von { $seconds } Sekunden nicht an. Versuchen Sie es in einer Minute erneut.
azworkspace-test-mail-not-sent = Der Server hat die Testmail an { $address } nicht angenommen.
azworkspace-test-mail-address-bad = { $address } lässt sich nicht für eine Testmail verwenden.
azworkspace-test-mail-running = Eine Testmail an dieses Postfach wird gesendet. Das Ergebnis erscheint hier.

# Follow-up lane: other providers' DNS with a pasted key (WS-27)
azworkspace-prov-field-api-key = API-Schlüssel
azworkspace-prov-field-secret-key = Geheimer Schlüssel
azworkspace-prov-field-token = Zugriffstoken
azworkspace-prov-field-app-key = Anwendungsschlüssel
azworkspace-prov-field-app-secret = Anwendungsgeheimnis
azworkspace-prov-field-consumer-key = Consumer-Schlüssel
azworkspace-prov-field-region = Region (eu, ca oder us)
azworkspace-prov-help-porkbun = Öffnen Sie in Ihrem { $provider }-Konto „API Access“ und erstellen Sie einen Schlüssel. Schalten Sie dann den API-Zugriff für diese Domain ein.
azworkspace-prov-help-gandi = Erstellen Sie in Ihrem { $provider }-Konto ein Personal Access Token. Es muss DNS-Einträge sehen und ändern dürfen.
azworkspace-prov-help-hetzner = Öffnen Sie in der { $provider }-Console das Projekt, das Ihre Domain enthält, und erstellen Sie ein API-Token mit Lese- und Schreibrecht.
azworkspace-prov-help-godaddy = Erstellen Sie im { $provider }-Entwicklerbereich ein Personal Access Token, das DNS-Einträge ändern darf.
azworkspace-prov-help-epik = Öffnen Sie in Ihrem { $provider }-Konto die API-Einstellungen und erstellen Sie einen Schlüssel. Wenn { $provider } erlaubte Adressen verlangt, tragen Sie die Adresse dieses Computers ein.
azworkspace-prov-help-hostinger = Öffnen Sie in Ihrem { $provider }-Konto die API-Einstellungen und erstellen Sie ein Token.
azworkspace-prov-help-ovh = Erstellen Sie in Ihrem { $provider }-Konto eine Anwendung und einen Consumer-Schlüssel, der das DNS dieser Domain ändern darf.
azworkspace-prov-help-ionos = Erstellen Sie im { $provider }-Entwicklerportal einen API-Schlüssel für den DNS-Dienst. Fügen Sie ihn unverändert ein, mit dem Punkt in der Mitte.
azworkspace-prov-hint-porkbun = Prüfen Sie beide Schlüssel. Prüfen Sie, ob der API-Zugriff für diese Domain bei { $provider } eingeschaltet ist.
azworkspace-prov-hint-gandi = Prüfen Sie, ob das Token DNS-Einträge sehen und ändern darf.
azworkspace-prov-hint-hetzner = Prüfen Sie, ob das Token aus dem Projekt dieser Domain stammt und schreiben darf.
azworkspace-prov-hint-godaddy = Prüfen Sie, ob das Token DNS-Einträge dieser Domain ändern darf.
azworkspace-prov-hint-epik = Prüfen Sie den Schlüssel. Prüfen Sie, ob die Adresse dieses Computers in den API-Einstellungen erlaubt ist.
azworkspace-prov-hint-hostinger = Prüfen Sie, ob das Token noch gültig ist.
azworkspace-prov-hint-ovh = Prüfen Sie alle Werte. Prüfen Sie, ob der Consumer-Schlüssel das DNS dieser Domain ändern darf.
azworkspace-prov-hint-ionos = Prüfen Sie den Schlüssel. Prüfen Sie, ob der DNS-Dienst für Ihr Konto eingeschaltet ist.
azworkspace-prov-key-denied = { $provider } hat den Schlüssel nicht angenommen.
azworkspace-prov-rate-limited = { $provider } bittet uns, { $seconds } Sekunden zu warten. Versuchen Sie es dann noch einmal.
azworkspace-prov-error = { $provider } hat abgelehnt: { $message }
azworkspace-prov-unreachable = { $provider } ist nicht erreichbar. Prüfen Sie Ihre Verbindung.
azworkspace-prov-url-refused = Die Adresse von { $provider } ist nicht erlaubt. Erlaubt ist nur https.
azworkspace-prov-no-zone = { $provider } führt { $domain } in diesem Konto nicht auf.
azworkspace-prov-too-many = { $provider } bräuchte { $count } Änderungen. Die App macht höchstens { $max } auf einmal.
azworkspace-prov-partial = { $done } von { $total } Einträgen wurden geschrieben, bevor { $provider } aufgehört hat: { $why } Starten Sie es noch einmal, um fertig zu werden. Nichts wird doppelt geschrieben.
azworkspace-prov-key-missing = Das Feld { $field } ist leer.
azworkspace-prov-key-invalid = Das Feld { $field } ist kein Schlüssel. Fügen Sie ihn noch einmal ein.
azworkspace-prov-keyring = Der Schlüssel konnte nicht im Schlüsselspeicher dieses Computers aufbewahrt werden.
azworkspace-prov-key-unreadable = Der gespeicherte Schlüssel für { $provider } kann nicht gelesen werden. Fügen Sie ihn noch einmal ein.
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
azworkspace-people-empty = Noch niemand. Füge die erste Person mit der Schaltfläche oben hinzu.
azworkspace-people-no-groups = Keine Gruppe
azworkspace-people-role = Rolle
azworkspace-people-groups = Gruppen
azworkspace-people-none-open = Wähle eine Person.
azworkspace-people-may-do = Was die Rolle { $role } erlaubt
azworkspace-people-role-ask = Die Rolle von { $name } auf { $role } ändern?
azworkspace-people-role-gains = Die Person darf dann: { $list }.
azworkspace-people-role-loses = Die Person darf dann nicht mehr: { $list }.
azworkspace-people-role-same = An dem, was die Person darf, ändert sich nichts.
azworkspace-people-role-confirm = Ja, ändern
azworkspace-people-role-cancel = Nein
azworkspace-people-remove = Diese Person entfernen
azworkspace-people-removed = { $name } wurde entfernt.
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
azworkspace-permissions-note-1 = Ein Gruppen-Admin handelt in der Gruppe und in jeder Gruppe darin. Nicht darüber und nicht daneben.
azworkspace-permissions-note-2 = Ein Gast handelt nie.
azworkspace-permissions-note-3 = Ein Team oder ein Projekt nimmt jede Person auf.
azworkspace-permissions-note-4 = Eine Abteilung nimmt Personen auf, die noch in keiner Gruppe sind oder zu ihrem eigenen Teil der Firma gehören.
azworkspace-groups-everyone-name = Alle
azworkspace-groups-everyone-note = alle, die keine Gäste sind
azworkspace-groups-everyone-lead = In Alle sind alle Personen, die keine Gäste sind. Die Gruppe lässt sich nicht ändern.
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
azworkspace-groups-none-yet = Noch keine Gruppe. Lege die erste mit „Neue Gruppe“ an.
azworkspace-groups-none-open = Wähle eine Gruppe.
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
azworkspace-groups-held-note = Eine Regel dieser Gruppe ist lockerer, als die Gruppe darüber erlaubt. Sie bleibt gespeichert und wird zurückgehalten.
azworkspace-groups-note-rules = Eine Gruppe kann eine Regel strenger machen, nie lockerer. Ein lockerer Wert unter einem strengeren bleibt gespeichert und wird zurückgehalten.
azworkspace-groups-note-up = Mitgliedschaft geht nach oben: Wer in einer Gruppe darin ist, ist auch in den Gruppen darüber. Rechte gehen nach unten: Ein Admin einer Gruppe handelt in jeder Gruppe darin.
azworkspace-groups-rules-edit = Regeln ändern
azworkspace-groups-rules-in = Regeln in { $group }
azworkspace-groups-rules-edit-lead = Wähle nur dort einen Wert, wo diese Gruppe strenger sein soll. „Nicht gesetzt“ heißt: Die Gruppe darüber entscheidet.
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
azworkspace-groups-add-already = schon hier: ändere unten die Rolle
azworkspace-groups-add-in = in { $groups }
azworkspace-groups-add-none = Niemand passt.
azworkspace-groups-add-more = { $count } weitere. Tippe, um die Liste einzugrenzen.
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
azworkspace-groups-pick-person = Wähle zuerst eine Person.
azworkspace-groups-new-top = Neue Gruppe auf der obersten Ebene
azworkspace-groups-new-in = Neue Gruppe in { $group }
azworkspace-groups-rename-title = { $group } umbenennen
azworkspace-groups-name = Name
azworkspace-groups-name-placeholder = Doku-Team
azworkspace-groups-kind = Art
azworkspace-groups-kinds-note = Eine Abteilung und ein Team nehmen Teams und Projekte auf. Ein Projekt enthält keine Gruppe und darf Gäste aufnehmen.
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
azworkspace-groups-pick-place = Wähle zuerst den Ort.
azworkspace-groups-offboard-title = { $name } entfernen
azworkspace-groups-offboard-lead = Das Blatt nennt jede Folge, bevor etwas geschieht.
azworkspace-groups-offboard-warning = Das lässt sich nicht rückgängig machen. Die Person kann wieder eingeladen werden.
azworkspace-groups-offboard-go = Person entfernen
azworkspace-groups-handover-to = { $group }: { $person } übernimmt.
azworkspace-groups-handover-admins = { $group }: Darüber ist kein Inhaber, daher übernehmen die Admins des Arbeitsbereichs.

## The runners (the settings of the company's runner machines)
azworkspace-limit-runners = Ein Arbeitsbereich hält höchstens { $max } Runner.
azworkspace-runners-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen die Runner ändern.
azworkspace-runners-not-a-runner = Dieser Server ist kein Runner.
azworkspace-runners-looks-like-value = Das sieht aus wie ein Geheimnis selbst, nicht wie sein Name. Gib einen Namen ein, etwa „Pages-Deploy-Schlüssel“. Das Geheimnis selbst wird hier nie eingegeben.
azworkspace-runners-secret-name-empty = Gib dem Geheimnis einen Namen.
azworkspace-runners-secret-exists = Ein Geheimnis namens { $name } steht schon in der Liste.
azworkspace-runners-limit-secrets = Die Liste hält höchstens { $max } Geheimnisse.
azworkspace-runners-limit-secrets-runner = Ein Runner darf höchstens { $max } Geheimnisse sehen.
azworkspace-runners-unknown-secret = Dieses Geheimnis steht nicht in der Liste.
azworkspace-runners-secret-removed = { $count ->
    [one] Das Geheimnis wurde einem Runner entzogen.
   *[other] Das Geheimnis wurde { $count } Runnern entzogen.
}
azworkspace-runners-agent-name-empty = Gib dem Agenten einen Namen.
azworkspace-runners-agent-exists = Ein Agent namens { $name } steht schon in der Liste.
azworkspace-runners-limit-agents = Die Liste hält höchstens { $max } Agenten.
azworkspace-runners-unknown-agent = Dieser Agent steht nicht in der Liste.
azworkspace-runners-agent-unconfirmed = Bestätige den Agenten zuerst. Er darf erst Läufe an einen Runner senden, wenn ein Admin ihn geprüft hat.
azworkspace-runners-compute-confirm = Bestätige zuerst, dass du verstehst, was das bewirkt.
azworkspace-runners-compute-check-failed = Die letzte Prüfung dieses Runners hat ein Problem gefunden. Behebe es, bevor du das einschaltest.
azworkspace-runners-heal = { $count ->
    [one] Ein Eintrag der Runner-Einstellungen passte nicht mehr und wurde entfernt.
   *[other] { $count } Einträge der Runner-Einstellungen passten nicht mehr und wurden entfernt.
}
azworkspace-runners-state-ok = In Ordnung
azworkspace-runners-state-unknown = Noch nicht geprüft
azworkspace-runners-duty-build = Baut die Programme
azworkspace-runners-duty-test = Führt die Tests aus
azworkspace-runners-sign-failed = Die Einstellungen konnten nicht signiert werden. Grund: { $why }.
azworkspace-runners-settings-bad = Diese Einstellungsdatei kann diese App nicht lesen.
azworkspace-runners-settings-too-big = Die Einstellungsdatei ist größer als { $max } Byte.
azworkspace-runners-settings-too-new = Diese Einstellungsdatei hat das Format { $version }. Diese App liest bis Format { $newest }.
azworkspace-runners-settings-unverified = Die Signatur der Einstellungen konnte nicht bestätigt werden. Grund: { $why }.
azworkspace-runners-settings-changed = Die Einstellungen haben sich nach dem Signieren geändert. Signiere sie erneut.
azworkspace-runners-job-unknown-runner = Dieser Runner steht nicht in den signierten Einstellungen.
azworkspace-runners-job-no-build = Dieser Runner darf nicht bauen.
azworkspace-runners-job-no-test = Dieser Runner darf keine Tests ausführen.
azworkspace-runners-job-compute-off = Dieser Runner nimmt nicht am vertraulichen Rechnen teil.
azworkspace-runners-job-compute-secret = Ein Auftrag für vertrauliches Rechnen darf kein Geheimnis anfordern.
azworkspace-runners-job-offload = Dieser Runner nimmt keine schweren Läufe von den Rechnern des Teams an.
azworkspace-runners-job-agent = Der Agent { $name } darf keine Läufe an diesen Runner senden.
azworkspace-runners-job-secret = Dieser Runner darf das Geheimnis { $name } nicht sehen.

## The Runners section (the runners, the secret names, the agents, and the compute choice)
azworkspace-section-runners = Runner
azworkspace-view-runners = Runner
azworkspace-view-secrets = Geheimnisse
azworkspace-view-agents = Agenten
azworkspace-view-compute = Rechnen
azworkspace-server-role = Wofür ist er da?
azworkspace-server-role-note-mail = Ein Mailserver bewahrt die E-Mails deiner Leute auf.
azworkspace-server-role-note-pages = Ein Webseiten-Server zeigt deine Webseiten allen im Netz.
azworkspace-server-role-note-runner = Ein Runner baut und testet deine Programme von selbst.
azworkspace-runners-add = Runner hinzufügen
azworkspace-runners-intro = Ein Runner ist ein Computer, der deine Programme baut und testet, während du etwas anderes tust. Er sieht nur, was du hier erlaubst.
azworkspace-runners-empty = Noch kein Runner. Füge mit der Schaltfläche oben einen Computer als Runner hinzu.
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
azworkspace-runners-detail-may = Was er darf
azworkspace-runners-offload = Rechner deines Teams dürfen diesem Runner schwere Läufe übergeben
azworkspace-runners-offload-note = Aus, bis du es einschaltest. Ein Rechner des Teams übergibt diesem Runner dann die Läufe, die ihm selbst zu schwer sind.
azworkspace-runners-secrets-title = Geheimnisse, die er sehen darf
azworkspace-runners-secrets-note = Hier stehen nur die Namen. Ein Geheimnis geht für einen Auftrag an einen Runner, und nur an einen, der es sehen darf.
azworkspace-runners-secrets-none = Noch keine Geheimnisnamen.
azworkspace-runners-agents-title = Agenten, die hierher Läufe senden dürfen
azworkspace-runners-agents-none = Noch keine Agenten.
azworkspace-runners-agent-waiting = Noch nicht bestätigt
azworkspace-runners-compute-line-off = Vertrauliches Rechnen ist für diesen Runner aus.
azworkspace-runners-compute-line-idle = Vertrauliches Rechnen ist für diesen Runner an, nur wenn er nichts zu tun hat.
azworkspace-runners-compute-line-always = Vertrauliches Rechnen ist für diesen Runner an, auch während er arbeitet.
azworkspace-secrets-add = Geheimnisnamen hinzufügen
azworkspace-secrets-intro = Hier wird nur der Name eines Geheimnisses gespeichert. Das Geheimnis selbst bleibt dort, wo du es aufbewahrst. Es geht für einen Auftrag an einen Runner, und nur an einen, der es sehen darf.
azworkspace-secrets-empty = Noch keine Geheimnisnamen.
azworkspace-secrets-seen-by = Gesehen von: { $runners }
azworkspace-secrets-seen-by-none = Kein Runner sieht es.
azworkspace-secrets-rename = Umbenennen
azworkspace-secrets-remove = Entfernen
azworkspace-secrets-sheet-new = Neuer Geheimnisname
azworkspace-secrets-sheet-rename = Geheimnis umbenennen
azworkspace-secrets-sheet-remove = Geheimnisnamen entfernen
azworkspace-secrets-name = Name
azworkspace-secrets-name-placeholder = Pages-Deploy-Schlüssel
azworkspace-secrets-name-note = Gib nur den Namen ein. Gib nie das Geheimnis selbst ein.
azworkspace-secrets-add-go = Namen hinzufügen
azworkspace-secrets-rename-go = Umbenennen
azworkspace-secrets-remove-title = { $name } entfernen?
azworkspace-secrets-remove-lead = Der Name wird aus der Liste und von jedem Runner entfernt. Das Geheimnis selbst bleibt, wo es ist.
azworkspace-secrets-remove-go = Namen entfernen
azworkspace-agents-add = Agenten hinzufügen
azworkspace-agents-intro = Ein Agent ist ein Programm, das für dich Läufe an deine Runner sendet. Er darf einem Runner erst Läufe senden, wenn du ihn bestätigt und dort erlaubt hast.
azworkspace-agents-empty = Noch keine Agenten.
azworkspace-agents-confirmed = Bestätigt
azworkspace-agents-waiting = Wartet auf dich
azworkspace-agents-sends-to = Sendet Läufe an: { $runners }
azworkspace-agents-sends-to-none = Sendet Läufe an keinen Runner.
azworkspace-agents-confirm = Bestätigen
azworkspace-agents-remove = Entfernen
azworkspace-agents-sheet-new = Neuer Agent
azworkspace-agents-sheet-remove = Agenten entfernen
azworkspace-agents-name = Name
azworkspace-agents-name-placeholder = Doku-Agent
azworkspace-agents-new-note = Ein neuer Agent wartet, bis du ihn bestätigst.
azworkspace-agents-add-go = Agenten hinzufügen
azworkspace-agents-remove-title = { $name } entfernen?
azworkspace-agents-remove-lead = Der Agent wird aus der Liste und von jedem Runner entfernt.
azworkspace-agents-remove-go = Agenten entfernen
azworkspace-compute-title = Vertrauliches Rechnen
azworkspace-compute-what-1 = Ein Runner, der teilnimmt, kann versiegelte Aufträge anderer Teams bekommen, solange er nichts zu tun hat.
azworkspace-compute-what-2 = Du kannst nicht lesen, was ein solcher Auftrag enthält. Der Auftrag kann deine Dateien und deine Geheimnisse nicht lesen.
azworkspace-compute-what-3 = Er nutzt Prozessor und Speicher des Runners. Du kannst es jederzeit ausschalten.
azworkspace-compute-note = Die App merkt sich nur deine Wahl. Noch nimmt kein Runner einen versiegelten Auftrag an.
azworkspace-compute-empty = Noch kein Runner. Füge einen auf dem Reiter „Runner“ hinzu.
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
azworkspace-epik-confirm = Das bucht { $price } { $currency } vom Guthaben deines Epik-Kontos ab, für ein Jahr. Du kannst das nicht rückgängig machen. Epik erstattet es nicht.
azworkspace-epik-balance-low = Das Guthaben deines Epik-Kontos beträgt { $balance } { $currency }, und { $name } kostet { $price } { $currency }. Es wurde nichts gekauft. Lade zuerst Guthaben in deinem Epik-Konto auf. Azlin nimmt keine Zahlungen an.
azworkspace-epik-balance-unreadable = Azlin kann das Guthaben deines Epik-Kontos nicht lesen. Es wurde nichts gekauft.
azworkspace-epik-premium-api = { $name } ist ein Premium-Name. Epik verkauft Premium-Namen nicht über seine Schnittstelle. Öffne die Seite von Epik.
azworkspace-epik-currency = Epik nennt den Preis in { $currency }, dein Limit gilt aber in { $cap_currency }. Es wurde nichts gekauft.
azworkspace-epik-pending = Ein Kauf von { $name } läuft noch. Schau zuerst in dein Epik-Konto.
azworkspace-epik-unknown = Wir wissen noch nicht, ob der Kauf von { $name } geklappt hat. Schau in dein Epik-Konto.
azworkspace-epik-refused = Epik hat die Bestellung für { $name } nicht angenommen: { $message } Es wurde nichts gekauft.
azworkspace-epik-state-progress = Epik registriert { $name }.
azworkspace-epik-state-failed = Epik konnte { $name } nicht registrieren: { $message }
azworkspace-epik-state-unknown = Epik hat keine Antwort für { $name }.
azworkspace-epik-answer-unreadable = Epik hat eine Antwort geschickt, die Azlin nicht lesen kann.
azworkspace-epik-poll-timeout = Epik arbeitet noch an { $name }. Azlin schaut wieder nach, wenn du es öffnest.
azworkspace-epik-verdict-no = Epik verkauft diese Endung nicht.

# Follow-up lane: the slips of the checklist path, named under a row (WS-27)
azworkspace-adv-hint-doubled-name = Eine Zeile dieses Typs steht bei { $found }. Ihr Anbieter hat die Domain selbst an den Namen angehängt. Tragen Sie im Feld Name nur { $name } ein.
azworkspace-adv-hint-alias-in-the-way = { $name } ist ein Alias für { $target }. Ein Alias teilt seinen Namen mit keiner anderen Zeile. Entfernen Sie den Alias oder wählen Sie einen anderen Namen.
azworkspace-adv-hint-proxied = Cloudflare antwortet für { $name }, nicht Ihr Server. Stellen Sie die Wolke dieser Zeile auf grau (nur DNS).
azworkspace-adv-hint-quotes = Der Wert von { $name } enthält Anführungszeichen. Ihr Anbieter setzt sie selbst. Entfernen Sie die Anführungszeichen, die Sie eingetippt haben.
azworkspace-adv-hint-missing-dot = Der Host dieser Zeile braucht einen Punkt am Ende: { $host } Ohne ihn wird die Domain ein zweites Mal angehängt.

# Follow-up lane: "Continue with Cloudflare" (WS-25)
azworkspace-cfsign-not-set-up = Die Anmeldung mit Cloudflare ist noch nicht eingerichtet. Verwenden Sie stattdessen einen Schlüssel.
azworkspace-cfsign-setup-invalid = Die Einstellungen der Anmeldung sind nicht gültig: { $field }.
azworkspace-cfsign-random-failed = Azlin konnte keine sichere Zufallszahl erzeugen. Es wurde nichts gestartet.
azworkspace-cfsign-redirect = Die Antwort kam nicht zu Azlin zurück. Es wurde nichts angemeldet.
azworkspace-cfsign-denied = Sie haben bei Cloudflare Nein gesagt. Es wurde nichts angemeldet.
azworkspace-cfsign-error = Cloudflare hat die Anmeldung gestoppt: { $reason }
azworkspace-cfsign-state = Die Antwort gehört nicht zu dieser Anmeldung. Es wurde nichts angemeldet. Versuchen Sie es noch einmal.
azworkspace-cfsign-no-code = Cloudflare hat keinen Code geschickt. Es wurde nichts angemeldet.
azworkspace-cfsign-code-refused = Cloudflare hat die Anmeldung nicht angenommen. Versuchen Sie es noch einmal.
azworkspace-cfsign-unreachable = Azlin erreicht Cloudflare nicht. Prüfen Sie Ihre Verbindung und versuchen Sie es noch einmal.
azworkspace-cfsign-answer-unreadable = Cloudflare hat eine Antwort geschickt, die Azlin nicht lesen kann.
azworkspace-cfsign-not-signed-in = Sie sind bei Cloudflare nicht angemeldet.
azworkspace-cfsign-expired = Ihre Anmeldung bei Cloudflare ist abgelaufen. Melden Sie sich neu an.
azworkspace-cfsign-no-refresh = Cloudflare bietet nicht an, Sie angemeldet zu lassen. Azlin nutzt die Anmeldung nur für diese Sitzung.
azworkspace-cfsign-keyring = Azlin kann die Anmeldung nicht im Schlüsselspeicher halten.
azworkspace-cfsign-stored-unreadable = Die gespeicherte Anmeldung bei Cloudflare ist nicht lesbar. Melden Sie sich neu an.
azworkspace-cfsign-revoke-failed = Azlin konnte Cloudflare nicht bitten, die Anmeldung zu beenden. Versuchen Sie es noch einmal oder entfernen Sie Azlin in Ihrem Cloudflare-Konto.

# Getting a server at the user's own provider account: the order, the guided path, the facts before the order
azworkspace-vm-account-buyvm = BuyVM will eine Wohnadresse und eine Bestellung von Ihrem eigenen Heimanschluss. Mitarbeiter richten den Server von Hand ein. Ein neues Konto kann bis zu 24 Stunden warten.
azworkspace-vm-account-digitalocean = { $provider } nimmt Karten und PayPal. Prepaid- und virtuelle Karten werden nicht angenommen. Ein neues Konto kann für eine Prüfung angehalten werden.
azworkspace-vm-account-hetzner = { $provider } kann vor der ersten Bestellung eine Kopie eines Ausweises oder eine Zahlung per Karte verlangen.
azworkspace-vm-account-linode = { $provider } braucht eine Telefonnummer für einen Code per SMS und eine Karte oder PayPal. Wenige neue Konten werden von Hand geprüft.
azworkspace-vm-account-vultr = { $provider } nimmt Karten, PayPal und einige andere Zahlwege. Ein neues Konto kann bis zu einen Tag für eine Prüfung angehalten werden.
azworkspace-vm-answer-unreadable = { $provider } hat eine Antwort geschickt, die Azlin nicht lesen kann (Status { $status }).
azworkspace-vm-broken = { $provider } meldet für den Server { $name } den Zustand „{ $why }“. Sehen Sie dort in Ihr Konto. Sie können den Server in Azlin löschen.
azworkspace-vm-cap-changed = Die Grenze war { $was } { $currency }. Jetzt sind es { $now } { $currency }.
azworkspace-vm-cap-currency-bad = „{ $currency }“ ist keine Währung.
azworkspace-vm-cap-none = Für { $currency } gibt es keine Ausgabengrenze. Legen Sie eine in den Einstellungen fest. Es wurde nichts bestellt.
azworkspace-vm-cap-too-many = Azlin merkt sich Grenzen für höchstens { $max } Währungen.
azworkspace-vm-confirm = Das startet eine Rechnung bei Ihrem Konto bei { $provider }. Server: { $size }, { $system }, in { $place }. Preis: { $price } { $currency } im Monat. Die Rechnung läuft, bis Sie den Server löschen. Azlin nimmt kein Geld. { $provider } stellt es Ihnen in Rechnung.
azworkspace-vm-confirm-mismatch = Was auf dem Bildschirm steht, ist nicht das, was Sie bestellen würden. Es wurde nichts bei { $provider } bestellt. Sehen Sie sich das Angebot noch einmal an.
azworkspace-vm-confirm-tax = Das startet eine Rechnung bei Ihrem Konto bei { $provider }. Server: { $size }, { $system }, in { $place }. Preis: { $price } { $currency } im Monat, ohne Steuer. { $provider } rechnet die Steuer dazu. Die Rechnung läuft, bis Sie den Server löschen. Azlin nimmt kein Geld. { $provider } stellt es Ihnen in Rechnung.
azworkspace-vm-delete-confirm = Das löscht den Server { $name } ({ $address }) bei { $provider }. Alles darauf geht verloren. Sie können es nicht rückgängig machen.
azworkspace-vm-delete-no-server = Azlin hat für { $name } keinen Server zum Löschen.
azworkspace-vm-delete-not-ours = { $name } ist kein Server, den Azlin gemacht hat. Azlin löscht ihn nicht.
azworkspace-vm-err-account-step = { $provider } verlangt zuerst etwas von Ihrem Konto, zum Beispiel einen Zahlweg oder eine Prüfung. Öffnen Sie dort Ihr Konto.
azworkspace-vm-err-duplicate = { $provider } sagt, dass dieser Name oder Schlüssel schon da ist: { $message }
azworkspace-vm-err-invalid = { $provider } hat die Anfrage nicht angenommen (Status { $status }): { $message }
azworkspace-vm-err-not-found = { $provider } kennt nicht, wonach wir gefragt haben.
azworkspace-vm-err-other = { $provider } hat mit Status { $status } geantwortet: { $message }
azworkspace-vm-err-permission = Das Token ist gut, aber { $provider } erlaubt ihm das nicht. Machen Sie ein neues Token mit Schreibrechten.
azworkspace-vm-err-quota = Ihr Konto bei { $provider } hat keinen Platz für einen weiteren Server. Bitten Sie { $provider }, die Grenze zu erhöhen, oder löschen Sie einen Server, den Sie nicht brauchen.
azworkspace-vm-err-rate = { $provider } bittet uns, { $seconds } Sekunden zu warten. Versuchen Sie es dann noch einmal.
azworkspace-vm-err-server = { $provider } hatte ein Problem auf seiner Seite (Status { $status }). Es kann sein, dass es getan hat, was wir verlangt haben, oder auch nicht.
azworkspace-vm-err-token = { $provider } hat das Token nicht angenommen. Fügen Sie es noch einmal ein oder machen Sie ein neues.
azworkspace-vm-err-unavailable = { $provider } kann diesen Server jetzt nicht machen: { $message } Wählen Sie eine andere Größe oder einen anderen Ort.
azworkspace-vm-gone = { $provider } kennt den Server { $name } nicht mehr.
azworkspace-vm-id-bad = Die Kennung des Servers ist keine, die ein Anbieter vergibt. Azlin hat sie nicht benutzt.
azworkspace-vm-image-missing = { $provider } führt { $image } jetzt nicht. Wählen Sie ein anderes System oder einen anderen Anbieter.
azworkspace-vm-ip-not-address = „{ $text }“ ist keine IP-Adresse. Fügen Sie nur die Zahlen ein, zum Beispiel 203.0.113.10.
azworkspace-vm-ip-private = { $address } kann kein Server im Internet sein ({ $kind }). Fügen Sie die öffentliche Adresse von Ihrem Anbieter ein.
azworkspace-vm-ip-too-long = Das ist zu lang für eine Adresse. Erlaubt sind höchstens { $max } Zeichen.
azworkspace-vm-ipv4-extra = { $provider } berechnet die IPv4-Adresse extra.
azworkspace-vm-ipv4-included = Die IPv4-Adresse ist im Preis enthalten.
azworkspace-vm-journal-unreadable = Die Liste Ihrer Server lässt sich nicht lesen. Es wird nichts bestellt, bis Sie in Ihr Konto beim Anbieter gesehen haben.
azworkspace-vm-journal-write = Die Liste Ihrer Server lässt sich nicht speichern. Es wurde nichts bestellt.
azworkspace-vm-key-bad = Der SSH-Schlüssel ist kein gültiger öffentlicher Schlüssel. Es wurde nichts bestellt.
azworkspace-vm-order-button = Für { $price } { $currency } im Monat bestellen
azworkspace-vm-order-gone = { $provider } bietet diese Größe in { $place } nicht mehr an. Es wurde nichts bestellt.
azworkspace-vm-order-no-price = { $provider } hat keinen Preis genannt. Es wurde nichts bestellt.
azworkspace-vm-order-open = Die Bestellung von { $name } bei { $provider } ist noch offen. Sehen Sie sie zuerst an. Es wurde nichts Neues bestellt.
azworkspace-vm-order-out-of-stock = { $provider } hat in { $place } gerade nichts auf Lager. Es wurde nichts bestellt.
azworkspace-vm-over-cap = { $price } { $currency } sind mehr als Ihre Grenze von { $cap } { $currency } für einen Server. Es wurde nichts bestellt. Sie können die Grenze in den Einstellungen erhöhen.
azworkspace-vm-over-total = Ihre Server kosten schon { $committed } { $currency } im Monat. Mit { $price } { $currency } mehr würden Sie Ihre Grenze von { $cap } { $currency } überschreiten. Es wurde nichts bestellt. Sie können die Grenze in den Einstellungen erhöhen.
azworkspace-vm-poll-timeout = Der Server wird nach { $minutes } Minuten noch gemacht. Azlin sieht wieder nach, wenn Sie ihn öffnen.
azworkspace-vm-port25-ask-form = Bitten Sie den Support von { $provider }, den ausgehenden Port 25 zu öffnen. Sagen Sie, wofür: ein Mailserver für Ihre eigene Domain. Sagen Sie, dass SPF, DKIM und DMARC gesetzt sind.
azworkspace-vm-port25-ask-month = Bitten Sie { $provider } nach einem Monat und der ersten bezahlten Rechnung, die Ports 25 und 465 zu öffnen. Öffnen Sie in der Konsole Ihre Grenzen und bitten Sie um die Änderung.
azworkspace-vm-port25-ask-never = { $provider } bietet keinen Weg, Port 25 zu öffnen. Senden Sie die Mail über ein Relay auf Port 587 oder nehmen Sie einen anderen Anbieter.
azworkspace-vm-port25-ask-ticket = Öffnen Sie ein Ticket bei { $provider } und sagen Sie, wofür die Mail ist: Ihre eigene Domain, mit SPF und DKIM, und ein kleines Volumen. Dort wird jeder Fall einzeln entschieden.
azworkspace-vm-port25-form = { $provider } kann Port 25 bei einem neuen Konto schließen. Der Support öffnet ihn nach einem kurzen Formular. Bis dahin kann der Server Mail empfangen, aber nicht senden.
azworkspace-vm-port25-month = { $provider } schließt Port 25 bei neuen Servern. Er öffnet sich nach einem Monat Betrieb und einer bezahlten ersten Rechnung, wenn Sie darum bitten. Bis dahin kann der Server Mail empfangen, aber nicht senden.
azworkspace-vm-port25-never = { $provider } sperrt die Mail-Ports 25, 465 und 587 auf jedem Server und bietet keinen Weg, das aufzuheben. Dieser Server kann nicht selbst Mail senden. Für Seiten und Runner ist er gut.
azworkspace-vm-port25-ticket = { $provider } schließt Port 25 bei neuen Servern. Sie bitten per Support-Ticket darum, und dort wird jeder Fall einzeln entschieden. Bis dahin kann der Server Mail empfangen, aber nicht senden.
azworkspace-vm-ptr-app = Azlin setzt den Reverse-Namen der Adresse für Sie.
azworkspace-vm-ptr-fix-app = Azlin setzt ihn, wenn der Server bereit ist. Zeigt sich ein Problem, setzen Sie den Reverse-Namen im Panel von { $provider } auf Ihren Mail-Namen.
azworkspace-vm-ptr-fix-panel = Setzen Sie ihn im Panel von { $provider }. Öffnen Sie den Server, öffnen Sie seine Netzwerk-Einstellungen und tragen Sie Ihren Mail-Namen als Reverse-Namen ein.
azworkspace-vm-ptr-fix-record = Legen Sie zuerst den Adress-Eintrag Ihres Mail-Namens an. Dann setzt Azlin den Reverse-Namen. { $provider } will den Eintrag, bevor es den Reverse-Namen annimmt.
azworkspace-vm-ptr-fix-rename = Nennen Sie den Server im Panel von { $provider } genau wie Ihren Mail-Namen. { $provider } nimmt den Namen des Servers als Reverse-Namen.
azworkspace-vm-ptr-panel = Den Reverse-Namen setzen Sie im Panel von { $provider }. Die Prüfliste zeigt, wo.
azworkspace-vm-ptr-record = Azlin setzt den Reverse-Namen, wenn der Adress-Eintrag Ihres Mail-Namens da ist. { $provider } will ihn zuerst.
azworkspace-vm-ptr-rename = Azlin nennt den Server nach Ihrem Mail-Namen. { $provider } nimmt das als Reverse-Namen.
azworkspace-vm-random-failed = Das System hat keine Zufallszahlen für den Namen des Servers gegeben. Es wurde nichts bestellt.
azworkspace-vm-rdns-name-bad = Das ist kein Name, der ein Reverse-Name sein kann.
azworkspace-vm-rdns-no-server = Der Server hat noch keine Adresse. Der Reverse-Name wird gesetzt, wenn er eine hat.
azworkspace-vm-scope-digitalocean = Machen Sie in Ihrem Konto bei { $provider } ein Token mit eigenen Berechtigungen. Geben Sie ihm diese: Droplets anlegen, lesen und löschen, SSH-Schlüssel lesen und anlegen, Images lesen, Regionen lesen und Größen lesen.
azworkspace-vm-scope-hetzner = Öffnen Sie in der Konsole von { $provider } ein Projekt und machen Sie ein API-Token mit Lesen und Schreiben. Das Token gehört nur zu diesem Projekt.
azworkspace-vm-scope-linode = Machen Sie im Cloud Manager ein persönliches Zugriffstoken. Geben Sie ihm Lesen und Schreiben für Linodes und für IPs und sonst nichts.
azworkspace-vm-scope-none = Dieser Anbieter hat kein Token. Sie bestellen auf seiner eigenen Seite.
azworkspace-vm-scope-vultr = Öffnen Sie in Ihrem Konto bei { $provider } den Bereich API und machen Sie einen Schlüssel. Ein Schlüssel von { $provider } hat die Rechte Ihres ganzen Kontos, bewahren Sie ihn also gut auf. Azlin hält ihn im Schlüsselspeicher dieses Computers.
azworkspace-vm-tax-excluded = Der Preis ist ohne Steuer. Die Steuer kommt auf Ihre Rechnung dazu.
azworkspace-vm-tax-included = Die Steuer ist im Preis enthalten.
azworkspace-vm-tax-unknown = Der Shop sagt nicht, ob der Preis die Steuer enthält.
azworkspace-vm-token-keyring = Das Token für { $provider } konnte nicht im Schlüsselspeicher dieses Computers gehalten werden. Fügen Sie es beim nächsten Mal noch einmal ein.
azworkspace-vm-token-shape = Das ist kein Token. Ein Token hat keine Leerzeichen und höchstens { $max } Zeichen.
azworkspace-vm-unknown = Wir wissen noch nicht, ob die Bestellung von { $name } bei { $provider } geklappt hat. Sehen Sie dort in Ihr Konto.
azworkspace-vm-unreachable = { $provider } ist nicht erreichbar. Prüfen Sie Ihre Verbindung.
azworkspace-vm-url-refused = Die Adresse von { $provider } ist nicht erlaubt. Erlaubt ist nur https.
azworkspace-vm-watch-blocked = Der Shop hat unseren Blick abgelehnt (Status { $status }). Azlin wartet länger, bevor es wieder nachsieht.
azworkspace-vm-watch-challenge = Der Shop hat eine Prüfung verlangt, ob ein Mensch da ist. Azlin hört auf nachzusehen. Öffnen Sie den Shop in Ihrem Browser.
azworkspace-vm-watch-in-stock = { $name } in { $city } ist für { $price } USD im Monat auf Lager. Öffnen Sie jetzt die Bestellseite.
azworkspace-vm-watch-interval = Azlin sieht höchstens einmal in { $min } Minuten nach, aus Rücksicht auf den Shop.
azworkspace-vm-watch-layout = Die Bestellseite des Shops sieht jetzt anders aus. Azlin kann sie nicht lesen. Öffnen Sie den Shop in Ihrem Browser.
azworkspace-vm-watch-status = Der Shop hat mit Status { $status } geantwortet. Azlin wartet und sieht wieder nach.
azworkspace-vm-watch-unreachable = Der Shop ist nicht erreichbar. Azlin sieht später wieder nach.

# Port 25 facts of the providers, the ticket text, the lights and the provider list of "Get a server"
azworkspace-vm-ask-account-age = Zuerst ein Monat Laufzeit.
azworkspace-vm-ask-domains = Die Domainnamen, von denen die Mail gesendet wird.
azworkspace-vm-ask-identity = Ein Nachweis, wer Sie sind.
azworkspace-vm-ask-name = Ihr Vor- und Nachname.
azworkspace-vm-ask-paid-invoice = Die erste Rechnung, bezahlt.
azworkspace-vm-ask-payment = Ein Nachweis Ihres Zahlwegs.
azworkspace-vm-ask-reverse-dns = Ein Reverse-Name, der zu Ihrem Mail-Namen passt.
azworkspace-vm-ask-spf-dkim-dmarc = SPF, DKIM und DMARC sind für Ihre Domain eingerichtet.
azworkspace-vm-ask-use-case = Wofür die Mail gebraucht wird.
azworkspace-vm-ask-volume = Wie viel Mail Sie erwarten.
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
azworkspace-vm-light-covers-pages-out = HTTPS hinaus.
azworkspace-vm-light-covers-runner-in = SSH hinein.
azworkspace-vm-light-covers-runner-out = HTTPS hinaus, zum Code-Host und zu den Registries.
azworkspace-vm-light-inbound = Eingehend
azworkspace-vm-light-not-known = Unbekannt
azworkspace-vm-light-open = Offen
azworkspace-vm-light-outbound = Ausgehend
azworkspace-vm-light-source-both = Einige Wege wurden am { $day } von Ihrem Server aus probiert. Für den Rest gilt das Wort von { $provider }.
azworkspace-vm-light-source-measured = Am { $day } von Ihrem Server aus probiert.
azworkspace-vm-light-source-provider = Das Wort von { $provider }, am { $day } auf seinen Seiten gelesen.
azworkspace-vm-light-unverified = Nicht jede Angabe hier wurde auf einer Seite von { $provider } gelesen. Sie kann falsch sein.
azworkspace-vm-light-why-closed = { $provider } hält das geschlossen und öffnet es nicht.
azworkspace-vm-light-why-closed-at-first = { $provider } hat das auf einem neuen Server geschlossen. Sie können die Öffnung beantragen.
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
azworkspace-vm-ticket-domain-bad = Das ist kein Domainname, von dem ein Mail-Server senden kann.
azworkspace-vm-ticket-name-cut = Der Name wurde auf { $max } Zeichen gekürzt.
azworkspace-vm-ticket-need-name = { $provider } will Ihren Vor- und Nachnamen in der Anfrage. Tragen Sie ihn zuerst ein.
azworkspace-vm-ticket-none = { $provider } hat dafür keine schriftliche Anfrage. Nutzen Sie die Seite, die genannt wird.
azworkspace-vm-ticket-purpose-cut = Der Text wurde auf { $max } Zeichen gekürzt.
azworkspace-vm-ticket-purpose-empty = Sagen Sie in wenigen Worten, wofür der Server gebraucht wird.
azworkspace-vm-ticket-volume-cut = Die Zahl der Nachrichten wurde auf { $max } am Tag gesenkt. Mehr ist kein kleines Volumen.
azworkspace-vm-wait-days = Bis zu { $days } Tage.
azworkspace-vm-wait-hours = Bis zu { $hours } Stunden.
azworkspace-vm-wait-instant = Sofort.
azworkspace-vm-wait-month = Nach einem Monat Laufzeit und einer bezahlten ersten Rechnung.
azworkspace-vm-wait-unstated = Der Anbieter sagt nicht, wie lange es dauert.
azworkspace-vm-way-checkbox = Nach der Identitätsprüfung schalten Sie es selbst im Panel von { $provider } ein.
azworkspace-vm-way-not-at-all = { $provider } öffnet diesen Port nicht.
azworkspace-vm-way-not-needed = Nichts zu tun. Der Port ist offen.
azworkspace-vm-way-panel-rule = Entfernen Sie die Regel, die ihn sperrt, aus der Firewall im Panel von { $provider }.
azworkspace-vm-way-phone = Rufen Sie den Kundendienst von { $provider } an.
azworkspace-vm-way-ticket = Senden Sie eine Anfrage an den Support von { $provider }.
azworkspace-vm-way-unknown = Wir wissen noch nicht, wie { $provider } ihn öffnet. Fragen Sie den Support.
azworkspace-vm-way-wait-then-request = { $provider } öffnet ihn nach einem Monat Laufzeit und einer bezahlten ersten Rechnung. Dann senden Sie eine Anfrage.
azworkspace-vm-orderway-api = Azlin bestellt den Server für Sie, nachdem Sie bestätigt haben.
azworkspace-vm-orderway-facts = Azlin bestellt hier nicht. Sie sehen, was das Netz erlaubt, zum Vergleichen.
azworkspace-vm-orderway-guided = Sie bestellen auf der Seite des Anbieters. Azlin wartet, bis der Server erscheint.
azworkspace-vm-stock-in = Auf Lager
azworkspace-vm-stock-none = Nicht über Azlin bestellbar
azworkspace-vm-stock-out = Nicht auf Lager
azworkspace-vm-stock-unknown = Lagerstand unbekannt
azworkspace-vm-ask-spf = Ein SPF-Eintrag für Ihre Domain.
# Ausgehende E-Mails über ein Relay (WS-29)
azworkspace-relay-plain-truth = Ein Relay versendet Ihre E-Mails für Sie. Es sieht jede Nachricht, die Sie senden, solange sie durchläuft. Es kostet Geld. Es hat eine eigene Anmeldung und eigene Regeln für neue Absender. Ohne Relay sendet Ihr Server die E-Mails direkt.
azworkspace-relay-setup-invalid = Die Einstellungen für das Relay sind nicht gültig: { $field }.
azworkspace-relay-too-many = Sie können höchstens { $max } Relays einrichten.
azworkspace-relay-settings-unreadable = Die Einstellungen für das Relay lassen sich nicht lesen. Es wurde nichts geändert.
azworkspace-relay-secret-invalid = Der Schlüssel oder das Passwort für das Relay ist leer, zu lang oder enthält einen Zeilenumbruch. Fügen Sie es noch einmal ein.
azworkspace-relay-keyring = Azlin kann den Schlüssel für das Relay nicht im Schlüsselspeicher dieses Computers aufbewahren.
azworkspace-relay-secret-unreadable = Der gespeicherte Schlüssel für das Relay lässt sich nicht lesen. Fügen Sie ihn noch einmal ein.
azworkspace-relay-check-rdns-not-needed = Der Rückwärtsname Ihres Servers spielt jetzt keine Rolle. { $host } sendet Ihre E-Mails, und seine eigenen Adressen sind bekannt.
azworkspace-relay-check-spf-ok = Ihr SPF-Eintrag nennt { $name }: { $include }.
azworkspace-relay-check-spf-missing = Ihr SPF-Eintrag nennt { $name } noch nicht. Fügen Sie { $include } hinzu. Ohne diesen Eintrag zweifeln manche Mailserver an Ihren E-Mails.
azworkspace-relay-check-spf-none = { $name } verlangt keine Änderung an Ihrem SPF-Eintrag.
azworkspace-relay-check-spf-own = Fragen Sie die Betreiber Ihres Relays ({ $name }), ob Ihr SPF-Eintrag dafür einen Zusatz braucht.
azworkspace-relay-get-ses = Öffnen Sie in der Amazon-SES-Konsole die SMTP-Einstellungen und erstellen Sie SMTP-Zugangsdaten. Das sind nicht Ihre AWS-Zugriffsschlüssel. Jede Region hat eigene.
azworkspace-relay-get-mailgun = Öffnen Sie bei Mailgun Sending, dann Domain settings, dann SMTP credentials. Jede Absender-Domain hat eigene Zugangsdaten.
azworkspace-relay-get-postmark = Öffnen Sie bei Postmark Ihren Server und seine Einstellungen und schalten Sie SMTP ein. Das Server-Token ist Benutzername und Passwort zugleich.
azworkspace-relay-get-sendgrid = Erstellen Sie bei SendGrid einen API-Schlüssel, der E-Mails senden darf. Der Benutzername ist immer apikey. Der Schlüssel ist das Passwort.
azworkspace-relay-get-brevo = Öffnen Sie bei Brevo SMTP und API, dann SMTP. Nehmen Sie den dort gezeigten Login und erstellen Sie einen SMTP-Schlüssel. Ein API-Schlüssel funktioniert hier nicht.
azworkspace-relay-get-mailjet = Öffnen Sie bei Mailjet die SMTP-Einstellungen Ihres Kontos. Der API-Schlüssel ist der Benutzername. Der geheime Schlüssel ist das Passwort.
azworkspace-relay-get-smtp2go = Erstellen Sie bei SMTP2GO in Ihrem Konto einen SMTP-Benutzer. Tragen Sie hier seinen Namen und sein Passwort ein.
azworkspace-relay-get-resend = Erstellen Sie bei Resend einen API-Schlüssel. Der Benutzername ist immer resend. Der Schlüssel ist das Passwort.
azworkspace-relay-probe-ready = { $host } hat auf Port { $port } geantwortet, schützt die Verbindung und hat Ihre Anmeldung angenommen. Es wurde keine E-Mail gesendet.
azworkspace-relay-probe-blocked = Ihr Server erreicht { $host } auf Port { $port } nicht. Ihr Hosting-Anbieter hält diesen Port vielleicht geschlossen. Versuchen Sie Port 2525 oder 465, oder fragen Sie das Relay nach einem anderen Port.
azworkspace-relay-probe-not-smtp = Bei { $host } auf Port { $port } antwortet etwas, aber es ist kein Mailserver. Prüfen Sie Host und Port.
azworkspace-relay-probe-no-tls = { $host } bietet auf Port { $port } keine geschützte Verbindung an. Azlin sendet nichts ungeschützt. Versuchen Sie einen anderen Port.
azworkspace-relay-probe-tls-failed = Die geschützte Verbindung zu { $host } auf Port { $port } hat nicht funktioniert, oder das Zertifikat ist nicht in Ordnung. Dann sendet Azlin nichts.
azworkspace-relay-probe-wrong-password = { $host } hat die Anmeldung abgelehnt. Prüfen Sie den Benutzernamen und fügen Sie den Schlüssel oder das Passwort noch einmal ein.
azworkspace-relay-probe-try-later = { $host } ist gerade ausgelastet. Versuchen Sie es in einigen Minuten noch einmal.
azworkspace-relay-probe-no-login = { $host } bietet auf Port { $port } keine Anmeldung an. Prüfen Sie den Port.
azworkspace-relay-probe-unclear = Azlin konnte die Antwort von { $host } nicht lesen. Versuchen Sie es noch einmal.
azworkspace-relay-reply-delay = Das Relay verzögert Ihre E-Mail (Code { $code }). Es versucht es von selbst noch einmal. Neue Absender werden anfangs oft gebremst.
azworkspace-relay-reply-login = Das Relay nimmt die Anmeldung nicht an (Code { $code }). Fügen Sie den Schlüssel oder das Passwort noch einmal ein.
azworkspace-relay-reply-sender = Das Relay nimmt diesen Absender noch nicht an (Code { $code }). Bestätigen Sie zuerst Ihre Domain oder Ihre Adresse beim Relay.
azworkspace-relay-reply-refused = Das Relay hat eine Nachricht abgelehnt (Code { $code }). Sehen Sie auf der Seite des Relays zu diesem Code nach.
azworkspace-relay-reply-unknown = Das Relay hat mit Code { $code } geantwortet. Azlin kennt diese Antwort nicht.
azworkspace-rep-dnsbl-terms = Die kostenlosen Sperrlisten sind für geringe Nutzung gedacht. Ein Unternehmen, das viele E-Mails sendet, braucht womöglich den bezahlten Dienst einer Liste.
azworkspace-rep-dnsbl-listed = { $list } führt { $subject } (Antwort { $code }). Manche Mailserver lehnen Ihre E-Mails deshalb ab. Finden Sie zuerst den Grund: Die Seite der Liste sagt, was sie gesehen hat. Beheben Sie die Ursache und bitten Sie die Liste dann, Sie zu streichen.
azworkspace-rep-dnsbl-refused = { $list } hat die Frage nicht beantwortet. Die Liste lehnt Fragen ab, die über große öffentliche Resolver kommen oder zu häufig sind. Das ist kein Eintrag auf der Liste.
azworkspace-rep-dnsbl-clear = Keine der { $count } Sperrlisten führt Sie.
azworkspace-rep-dnsbl-clear-some = { $count } Sperrlisten führen Sie nicht.
azworkspace-rep-dnsbl-unclear = Azlin konnte { $lists } nicht fragen. Das ist kein Eintrag auf der Liste. Versuchen Sie es später noch einmal.
azworkspace-rep-dmarc-unreadable = Dieser DMARC-Bericht konnte nicht gelesen werden.
azworkspace-rep-dmarc-none-yet = Noch keine DMARC-Berichte. Die großen E-Mail-Anbieter senden einen pro Tag, sobald Sie ihnen E-Mails schicken.
azworkspace-rep-dmarc-good = { $percent } % von { $messages } E-Mails haben DMARC bestanden, in { $reports } Berichten.
azworkspace-rep-dmarc-some-fail = Nur { $percent } % von { $messages } E-Mails haben DMARC bestanden, in { $reports } Berichten. Die Absender, die durchfallen, stehen unten.
azworkspace-rep-dmarc-own-fails = { $failed } von { $messages } E-Mails Ihres Servers { $ip } haben DMARC nicht bestanden. Prüfen Sie, ob DKIM die E-Mails signiert und ob SPF den Server nennt.
azworkspace-rep-dmarc-other-fails = { $failed } von { $messages } E-Mails von { $ip } haben DMARC nicht bestanden. Diese Adresse ist nicht Ihr Server. Es kann eine Weiterleitung sein oder jemand, der in Ihrem Domainnamen sendet.
azworkspace-rep-dmarc-ok = DMARC ist bei { $name } gesetzt. Die Richtlinie ist { $policy }.
azworkspace-rep-dmarc-ok-none = DMARC ist bei { $name } gesetzt. Die Richtlinie ist none: Sie beobachtet nur. Nach einigen Wochen sauberer Berichte können Sie sie auf quarantine stellen.
azworkspace-rep-dmarc-missing = Bei { $name } gibt es keinen DMARC-Eintrag. Große Anbieter vertrauen einer Domain mehr, wenn sie einen hat. Fügen Sie die Einträge des DNS-Schritts hinzu.
azworkspace-rep-dmarc-wrong = Der DMARC-Eintrag bei { $name } ist nicht der, den Azlin erstellt hat. Er lautet: { $found }
azworkspace-rep-rdns-relay = Nicht nötig: Ihre E-Mails gehen über Ihr Relay hinaus, der Rückwärtsname dieses Servers spielt daher keine Rolle.
azworkspace-rep-rdns-ok = Die Adresse { $ip } nennt { $host }, und { $host } gibt { $ip } zurück. Danach suchen E-Mail-Anbieter.
azworkspace-rep-rdns-other-name = Die Adresse { $ip } nennt { $host }, und das stimmt überein. Ihr Mailserver heißt aber { $wanted }. Bitten Sie Ihre Hosting-Firma, den Rückwärtsnamen auf { $wanted } zu setzen.
azworkspace-rep-rdns-not-confirmed = Die Adresse { $ip } nennt { $names }, aber dieser Name gibt { $ip } nicht zurück. Bitten Sie Ihre Hosting-Firma, den Rückwärtsnamen von { $ip } auf { $wanted } zu setzen.
azworkspace-rep-rdns-missing = Die Adresse { $ip } hat keinen Rückwärtsnamen. Viele Anbieter lehnen E-Mails eines solchen Servers ab. Bitten Sie Ihre Hosting-Firma, ihn auf { $wanted } zu setzen. Nur sie kann das.
azworkspace-rep-rdns-unknown = Azlin konnte den Rückwärtsnamen von { $ip } nicht abfragen. Versuchen Sie es später noch einmal.
azworkspace-rep-dns-unknown = Azlin konnte DNS nicht nach { $name } fragen. Versuchen Sie es später noch einmal.
azworkspace-rep-spf-ok = SPF ist bei { $name } gesetzt. Es sagt, welche Server Ihre E-Mails senden dürfen.
azworkspace-rep-spf-missing = Bei { $name } gibt es keinen SPF-Eintrag. Ohne ihn sortieren viele Anbieter Ihre E-Mails als Spam aus. Fügen Sie die Einträge des DNS-Schritts hinzu.
azworkspace-rep-spf-wrong = Der SPF-Eintrag bei { $name } lautet anders: { $found } E-Mails Ihres Servers bestehen die Prüfung womöglich nicht. Der DNS-Schritt zeigt den Eintrag, den Azlin möchte.
azworkspace-rep-dkim-ok = DKIM ist bei { $name } gesetzt. Ihre E-Mails sind signiert, ein Anbieter sieht also, dass sie unterwegs nicht verändert wurden.
azworkspace-rep-dkim-missing = Der DKIM-Schlüssel steht bei { $name } nicht in DNS. Ihre E-Mails sind signiert, aber ein Anbieter kann die Signatur nicht prüfen. Fügen Sie die Einträge des DNS-Schritts hinzu.
azworkspace-rep-dkim-wrong = Der DKIM-Schlüssel bei { $name } ist nicht der, den Ihr Server erstellt hat: { $found } E-Mails bestehen die Prüfung womöglich nicht.
azworkspace-rep-tls-relay = Die Verbindung zu Ihrem Relay ist geschützt. Azlin sendet ohne Schutz nichts dorthin.
azworkspace-rep-tls-plain = { $percent } % Ihrer letzten { $mails } E-Mails gingen ohne geschützte Verbindung hinaus. Der andere Server bot keinen Schutz an. Das liegt meist nicht in Ihrer Hand.
azworkspace-rep-tls-ok = { $percent } % Ihrer letzten { $mails } E-Mails wurden über eine geschützte Verbindung gesendet.
azworkspace-rep-delivery-early = Bisher { $mails } E-Mails mit einem Ergebnis. Für eine Quote braucht es mindestens { $needed }. Es ist zu früh, um zu sagen, wie die Zustellung läuft.
azworkspace-rep-delivery-ok = Die Zustellung sieht gesund aus: { $bounced } % von { $mails } E-Mails kamen zurück und { $deferred } % wurden verzögert.
azworkspace-rep-delivery-bounces = Zu viele E-Mails kommen zurück: { $bounced } % von { $mails }. Die anderen Server lehnen sie endgültig ab. Prüfen Sie die Adressen, an die Sie senden, und die Prüfungen oben.
azworkspace-rep-delivery-some-bounces = Einige E-Mails kommen zurück: { $bounced } % von { $mails }. Ein paar falsche Adressen sind normal. Wenn es mehr wird, sehen Sie sich die Prüfungen oben an.
azworkspace-rep-delivery-deferred = Andere Server bitten Sie bei { $deferred } % der Versuche, es später noch einmal zu versuchen. Neue Absender werden oft gebremst. Senden Sie einige Tage weniger.
azworkspace-rep-warmup-relay = Das Aufwärmen ist Sache Ihres Relays. Befolgen Sie dessen Regeln für neue Absender.
azworkspace-rep-warmup-new = Ihr Server ist { $days } Tage alt. Fangen Sie klein an: einige Dutzend E-Mails am Tag an Leute, die Sie kennen, und steigern Sie langsam. E-Mail-Anbieter lernen Sie über Wochen kennen.
azworkspace-rep-warmup-growing = Ihr Server ist { $days } Tage alt. Steigern Sie weiter langsam und schreiben Sie nicht an einem Tag an viele neue Adressen.
azworkspace-rep-card-gmail-title = Gmail Postmaster Tools
azworkspace-rep-card-gmail-body = Google zeigt Absendern, wie Gmail ihre Domain sieht: Spam-Rate und Ruf. Dafür braucht es ein kostenloses Konto und einen DNS-Eintrag, der beweist, dass die Domain Ihnen gehört. Es zeigt nur Daten, wenn Sie genug E-Mails an Gmail senden. Azlin meldet sich dort nicht an.
azworkspace-rep-card-snds-title = Microsoft Smart Network Data Services
azworkspace-rep-card-snds-body = Microsoft zeigt dem Inhaber einer Serveradresse, wie Outlook und Hotmail deren E-Mails sehen. Dafür braucht es ein kostenloses Konto, und Sie müssen beweisen, dass die Adresse Ihnen gehört. Azlin meldet sich dort nicht an.
azworkspace-port25-open = Ihr Server kann E-Mails senden. Der ausgehende Port 25 ist offen.
azworkspace-port25-shut = Ihr Server kann E-Mails empfangen, aber noch nicht senden. Ihr Anbieter hält das zu Beginn geschlossen.
azworkspace-port25-unclear = Azlin konnte nicht feststellen, ob Ihr Server E-Mails senden kann. Versuchen Sie es gleich noch einmal.


# Pages: the words of the model (refusals, states, notes).
azworkspace-pages-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen die Seiten ändern.
azworkspace-pages-unknown = Diese Seite gibt es nicht.
azworkspace-pages-limit-pages = Ein Arbeitsbereich hält höchstens { $max } Seiten.
azworkspace-pages-limit-vms = Eine Seite darf von höchstens { $max } Pages-VMs ausgeliefert werden.
azworkspace-pages-file-empty = Wähle die Datei der Seite.
azworkspace-pages-file-too-long = Der Dateiname darf höchstens { $max } Zeichen lang sein.
azworkspace-pages-file-not-sdt = Die Datei muss auf .sdt enden.
azworkspace-pages-file-name = Das ist kein Dateiname. Gib nur den Namen an, ohne Ordner.
azworkspace-pages-file-exists = Die Datei { $file } ist schon eine Seite.
azworkspace-pages-name-empty = Gib der Seite einen Namen.
azworkspace-pages-name-exists = Eine Seite namens { $name } steht schon in der Liste.
azworkspace-pages-mode-link = Link
azworkspace-pages-mode-proxy = Proxy
azworkspace-pages-mode-cleared-proxy = Die Adresse und die Pages-VMs der Seite wurden entfernt. Eine Link-Seite hat keine.
azworkspace-pages-mode-cleared-link = Der Freigabe-Link der Seite wurde entfernt. Eine Proxy-Seite wird unter ihrer eigenen Adresse ausgeliefert.
azworkspace-pages-address-empty = Gib die Adresse der Seite ein.
azworkspace-pages-address-invalid = { $name } ist keine Adresse, die Besucher eintippen können. Nimm einen Namen wie www.example.org.
azworkspace-pages-address-exists = Die Adresse { $name } gehört zu einer anderen Seite.
azworkspace-pages-address-needs-proxy = Nur eine Proxy-Seite hat eine Adresse. Eine Link-Seite ist ihr Freigabe-Link.
azworkspace-pages-vm-needs-proxy = Nur eine Proxy-Seite wird von Pages-VMs ausgeliefert.
azworkspace-pages-vm-not-a-vm = Dieser Server ist keine Pages-VM.
azworkspace-pages-link-needs-link = Nur eine Link-Seite hat einen Freigabe-Link.
azworkspace-pages-link-empty = Füge den Freigabe-Link ein.
azworkspace-pages-link-too-long = Ein Freigabe-Link hat höchstens { $max } Zeichen.
azworkspace-pages-link-spaces = Im Link steht ein Leerzeichen oder ein Zeilenumbruch. Füge ihn noch einmal ein, in einem Stück.
azworkspace-pages-link-not-https = Ein Freigabe-Link beginnt mit https://.
azworkspace-pages-link-credentials = Im Link steht ein Benutzername. Ein Freigabe-Link hat keinen.
azworkspace-pages-link-host = Die Adresse im Link ist kein Servername.
azworkspace-pages-link-query = Im Link steht ein ? vor dem #. Füge den Link so ein, wie er erstellt wurde.
azworkspace-pages-link-no-key = Dem Link fehlt der Teil nach dem #, er kann keine Seite öffnen. Füge den ganzen Link ein.
azworkspace-pages-link-key = Hinter dem # steht kein Schlüssel. Füge den ganzen Link ein.
azworkspace-pages-link-manifest = Die Liste der Seite im Link ist keine https://-Adresse.
azworkspace-pages-version-unknown = Die Version { $version } steht nicht in der Liste.
azworkspace-pages-no-older = Es gibt keine ältere Version, zu der du zurückgehen kannst.
azworkspace-pages-state-paused = Angehalten
azworkspace-pages-state-no-link = Noch kein Freigabe-Link
azworkspace-pages-state-link-ok = Wird über den Freigabe-Link ausgeliefert
azworkspace-pages-state-no-address = Noch keine Adresse
azworkspace-pages-state-no-vm = Noch keine Pages-VM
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
azworkspace-pages-clear-text = Der Proxy auf { $vm } liest diese Seite im Klartext. Besucher sehen sie ohnehin. Der Speicher nie.
azworkspace-pages-clear-text-many = Die Proxys auf { $vms } lesen diese Seite im Klartext. Besucher sehen sie ohnehin. Der Speicher nie.
azworkspace-pages-heal = { $count ->
    [one] Ein Eintrag der Seiten passte nicht mehr und wurde berichtigt.
   *[other] { $count } Einträge der Seiten passten nicht mehr und wurden berichtigt.
}

# Pages: the section, its tabs, the page, the sheets.
azworkspace-section-pages = Seiten
azworkspace-view-pages = Seiten
azworkspace-view-pages-vms = Pages-VMs
azworkspace-view-links = Freigabe-Links
azworkspace-pages-add = Seite hinzufügen
azworkspace-pages-intro = Eine Seite ist eine .sdt-Datei, die du in den Ordner ~/.azlin/pages kopiert hast. Eine Link-Seite wird über ihren Freigabe-Link ausgeliefert. Eine Proxy-Seite wird von deinen eigenen Pages-VMs unter deiner eigenen Adresse ausgeliefert.
azworkspace-pages-empty = Noch keine Seite. Kopiere eine .sdt-Datei nach ~/.azlin/pages und füge sie mit der Schaltfläche oben hinzu.
azworkspace-pages-none-open = Wähle eine Seite.
azworkspace-pages-served-by-link = Über ihren Freigabe-Link
azworkspace-pages-no-address-short = Noch keine Adresse
azworkspace-pages-detail-mode = Wie sie ausgeliefert wird
azworkspace-pages-mode-note-link = Die Seite wird über ihren Freigabe-Link ausgeliefert. Sie hat keinen eigenen Rechner und keine eigene Adresse.
azworkspace-pages-mode-note-proxy = Deine Pages-VMs liefern die Seite unter deiner Adresse aus. Sie halten die Dateien im Speicher bereit.
azworkspace-pages-address-title = Adresse
azworkspace-pages-address-none = Noch keine Adresse.
azworkspace-pages-address-set = Adresse festlegen
azworkspace-pages-address-change = Adresse ändern
azworkspace-pages-address-note = Die Adresse, die Besucher eintippen, etwa www.example.org. Die DNS-Zeilen dafür stehen auf der Seite.
azworkspace-pages-vms-title = Pages-VMs
azworkspace-pages-vms-none = Noch keine Pages-VM. Füge eine auf dem Tab Pages-VMs hinzu.
azworkspace-pages-dns-title = DNS-Zeilen
azworkspace-pages-dns-note = Diese Zeilen kommen in das DNS von { $zone }.
azworkspace-pages-dns-none = Lege die Adresse fest und wähle eine Pages-VM. Dann stehen die Zeilen hier.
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
azworkspace-pages-link-note = Der Link öffnet die Seite für jeden, der ihn hat. Hier wird nur sein Ende gezeigt. Der Rest liegt im Schlüsselspeicher dieses Geräts.
azworkspace-pages-link-go = Diesen Link verwenden
azworkspace-pages-versions-title = Versionen
azworkspace-pages-versions-none = Noch keine Version eingetroffen. Kopiere die Datei nach ~/.azlin/pages.
azworkspace-pages-version-day = { $label }, { $date }
azworkspace-pages-version-live = Aktiv
azworkspace-pages-versions-roll-back = Zurückgehen
azworkspace-pages-versions-all = Alle Versionen
azworkspace-pages-versions-lead = Die aktive Version bekommen die Besucher. Geh zur Version davor zurück oder wähle eine.
azworkspace-pages-make-live = Aktiv schalten
azworkspace-pages-rename = Umbenennen
azworkspace-pages-pause = Anhalten
azworkspace-pages-resume = Wieder ausliefern
azworkspace-pages-remove = Entfernen
azworkspace-pages-sheet-page = Seite
azworkspace-pages-sheet-add = Seite hinzufügen
azworkspace-pages-sheet-rename = Seite umbenennen
azworkspace-pages-sheet-address = Die Adresse der Seite
azworkspace-pages-sheet-link = Der Freigabe-Link
azworkspace-pages-sheet-versions = Versionen
azworkspace-pages-sheet-remove = Seite entfernen
azworkspace-pages-add-lead = Kopiere die .sdt-Datei zuerst nach ~/.azlin/pages. Gib dann hier ihren Namen ein.
azworkspace-pages-file = Datei
azworkspace-pages-file-placeholder = Site.sdt
azworkspace-pages-name = Name
azworkspace-pages-name-placeholder = Firmenseite
azworkspace-pages-name-note = Der Name ist freiwillig. Bleibt er leer, wird der Name der Datei verwendet.
azworkspace-pages-address = Adresse
azworkspace-pages-address-placeholder = www.example.org
azworkspace-pages-pick-vms = Pages-VMs, die die Seite ausliefern
azworkspace-pages-add-go = Seite hinzufügen
azworkspace-pages-rename-go = Umbenennen
azworkspace-pages-address-go = Adresse speichern
azworkspace-pages-remove-title = { $name } entfernen?
azworkspace-pages-remove-lead = Die Seite wird aus der Liste genommen. Die Datei bleibt in deinem Ordner.
azworkspace-pages-remove-go = Seite entfernen
azworkspace-pages-vm-add = Pages-VM hinzufügen
azworkspace-pages-vms-intro = Eine Pages-VM ist ein Rechner, der deine Proxy-Seiten ausliefert. Auf ihr läuft AzPageProxy. Du fügst sie so hinzu, wie du den Mailserver hinzugefügt hast.
azworkspace-pages-vms-empty = Noch keine Pages-VM.
azworkspace-pages-vm-open = Öffnen
azworkspace-pages-vm-serves = { $count ->
    [0] Liefert keine Seite aus
    [one] Liefert eine Seite aus
   *[other] Liefert { $count } Seiten aus
}
azworkspace-pages-vm-version = Version { $version }
azworkspace-pages-vm-no-version = Noch nicht installiert
azworkspace-pages-links-intro = Eine Link-Seite wird über ihren Freigabe-Link ausgeliefert. Von jedem Schlüssel wird nur das Ende gezeigt. Der Rest liegt im Schlüsselspeicher dieses Geräts.
azworkspace-pages-links-empty = Noch keine Link-Seite.
## Mail: Versand, Port 25 und das Ticket (ws_port25.rs, port25_ticket.rs)
azworkspace-view-sending = Versand
azworkspace-busy-port25 = Port 25 deines Servers wird angesehen
azworkspace-busy-port25-key = Der gespeicherte Schlüssel wird gesucht
azworkspace-busy-port25-send = Das Ticket wird gesendet
azworkspace-port25-title = Kann dieser Server E-Mails senden?
azworkspace-port25-not-looked = Noch nicht geprüft.
azworkspace-port25-not-looked-note = Azlin verbindet sich mit deinem Server und probiert Port 25 einiger großer Mailserver aus. Es sendet keine E-Mail.
azworkspace-port25-why = Die meisten Anbieter sperren den ausgehenden Port 25 bei einem neuen Server. Das stoppt Spam. Die Anbieter öffnen ihn, wenn du darum bittest.
azworkspace-port25-which = Wo läuft dein Server?
azworkspace-port25-change = Anderer Anbieter
azworkspace-port25-asks = Der Anbieter verlangt:
azworkspace-port25-unconfirmed = Ein Teil davon ist auf der Seite des Anbieters nicht bestätigt. Prüfe es dort.
azworkspace-port25-open-support = Support-Seite von { $provider } öffnen
azworkspace-port25-ticket-title = Der Text des Tickets
azworkspace-port25-ticket-english = Der Text ist auf Englisch. Das Support-Team deines Anbieters liest ihn.
azworkspace-port25-copy = Ticket kopieren
azworkspace-port25-send-for-me = Dieses Ticket für mich senden
azworkspace-port25-purpose = Wofür der Server ist (auf Englisch)
azworkspace-port25-purpose-placeholder = Mail server of a small business
azworkspace-port25-contact = Dein Vor- und Nachname
azworkspace-port25-contact-placeholder = Ada Lovelace
azworkspace-port25-volume = E-Mails pro Tag
azworkspace-port25-volume-placeholder = 200
azworkspace-port25-filed = Ich habe es eingereicht
azworkspace-port25-not-filed = Doch nicht eingereicht
azworkspace-port25-waiting = Du hast das Ticket { $ago } eingereicht. Azlin prüft alle vier Stunden erneut.
azworkspace-port25-gave-up = Du hast das Ticket { $ago } eingereicht. Port 25 ist noch gesperrt. Frag deinen Anbieter, was passiert ist, oder sende die E-Mails über ein Relay.
azworkspace-port25-sent-no-number = Die App hat { $ago } ein Ticket gesendet. Der Anbieter hat keine Nummer genannt.
azworkspace-port25-sent-number = Die App hat Ticket { $id } { $ago } gesendet.
azworkspace-port25-filed-now = Vermerkt. Azlin prüft in vier Stunden erneut.
azworkspace-port25-copied = Das Ticket ist kopiert.
azworkspace-port25-no-ticket = Für diesen Anbieter gibt es keinen Ticket-Text.
azworkspace-port25-needs-server = Füge zuerst einen Mailserver hinzu. Dann kann Azlin Port 25 ansehen.
azworkspace-port25-needs-domain = Füge zuerst eine Domain hinzu. Das Ticket nennt sie.
azworkspace-port25-failed = Azlin konnte Port 25 nicht ansehen. Prüfe, ob dein Server läuft, und versuche es noch einmal.
azworkspace-port25-not-saved = Azlin konnte diese Seite nicht im Workspace-Ordner speichern. Es fragt beim nächsten Mal wieder.
azworkspace-port25-line-shut = Dein Server kann E-Mails empfangen, aber noch nicht senden. Öffne den Reiter Versand.
azworkspace-port25-line-waiting = Dein Server kann noch nicht senden. Das Ticket ist eingereicht. Azlin prüft alle vier Stunden erneut.
azworkspace-port25-line-gave-up = Dein Server kann immer noch keine E-Mails senden. Das Ticket wurde vor 30 Tagen eingereicht.
azworkspace-port25-send-title = Ticket senden
azworkspace-port25-send-heading = Ticket an { $provider } senden
azworkspace-port25-preview-intro = Azlin sendet genau das an { $provider }. Lies es vorher.
azworkspace-port25-key-from-ticket = Es nutzt den Schlüssel, den du für Tickets gespeichert hast.
azworkspace-port25-key-from-order = Es nutzt den Schlüssel, den du zum Bestellen von Servern gespeichert hast.
azworkspace-port25-key-scope = Der Schlüssel braucht diese Berechtigung: { $scope }
azworkspace-port25-key-wider = Das ist mehr, als das Bestellen von Servern braucht. Mache einen Schlüssel nur dafür, oder nutze die Support-Seite.
azworkspace-port25-send-again-warning = Du hast diesem Anbieter schon ein Ticket gesendet. Wenn du jetzt sendest, wird ein zweites geöffnet.
azworkspace-port25-send-now = Jetzt senden
azworkspace-port25-send-another = Noch ein Ticket senden
azworkspace-port25-other-key = Anderen Schlüssel nutzen
azworkspace-port25-forget-key = Diesen Schlüssel vergessen
azworkspace-port25-send-done = Das Ticket ist gesendet. Seine Nummer ist { $id }.
azworkspace-port25-send-done-no-number = Das Ticket ist gesendet. Der Anbieter hat keine Nummer genannt.
azworkspace-port25-send-done-note = Azlin hat es als eingereicht vermerkt. Der Anbieter antwortet per E-Mail. Azlin sieht in vier Stunden wieder nach Port 25.
azworkspace-port25-key-intro = Azlin braucht deinen eigenen Schlüssel bei { $provider }, um das Ticket zu senden.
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
azworkspace-port25-key-stays = Der Schlüssel bleibt im Schlüsselspeicher dieses Computers. Azlin sendet ihn nur an { $provider }.
azworkspace-port25-key-save = Schlüssel speichern
azworkspace-port25-key-saved = Der Schlüssel ist gespeichert.
azworkspace-port25-key-forgotten = Der Schlüssel ist entfernt.
azworkspace-port25-key-missing = Für { $provider } ist kein Schlüssel gespeichert.
azworkspace-port25-key-linode = Öffne im Cloud Manager von Linode dein Profil und dann API Tokens. Erstelle ein Token mit der Berechtigung Account: Read/Write.
azworkspace-port25-key-vultr = Öffne im Kundenportal von Vultr Account und dann API. Kopiere den Schlüssel. Wenn du den Schlüssel auf einige Adressen beschränkt hast, erlaube auch diesen Computer.
azworkspace-port25-key-ovh = Erstelle bei OVHcloud eine Application und einen Consumer Key mit dem Recht, Tickets zu öffnen. Du erhältst einen Application Key, ein Application Secret und einen Consumer Key.
azworkspace-port25-key-keyring = Der Schlüsselspeicher dieses Computers hat für den Schlüssel von { $provider } nicht funktioniert. Es wurde nichts gespeichert oder gelesen.
azworkspace-port25-key-unreadable = Der für { $provider } gespeicherte Schlüssel lässt sich nicht lesen. Vergiss ihn und füge den Schlüssel neu ein.
azworkspace-port25-key-wrong = Dieser Schlüssel passt nicht zu { $provider }. Es wurde nichts gesendet.
azworkspace-port25-send-none = { $provider } hat von hier aus keinen Weg, ein Ticket zu senden. Kopiere den Text und sende ihn auf der Support-Seite.
azworkspace-port25-send-cut-subject = Der Betreff wurde auf { $max } Zeichen gekürzt.
azworkspace-port25-send-cut-text = Der Text wurde auf { $max } Zeichen gekürzt.
azworkspace-port25-send-refused = Die Adresse von { $provider } ist keine sichere Adresse. Es wurde nichts gesendet.
azworkspace-port25-send-not-sent = Azlin konnte { $provider } nicht erreichen. Es wurde nichts gesendet.
azworkspace-port25-send-lost = Die Antwort von { $provider } ist nicht zurückgekommen. Das Ticket kann angekommen sein. Sieh bei { $provider } in deine Tickets, bevor du es noch einmal sendest.
azworkspace-port25-send-err-key = { $provider } hat den Schlüssel nicht angenommen (Status { $status }). Prüfe den Schlüssel und füge ihn neu ein.
azworkspace-port25-send-err-permission = { $provider } sagt, der Schlüssel darf keine Tickets öffnen (Status { $status }). Der Schlüssel braucht diese Berechtigung: { $scope }
azworkspace-port25-send-err-rate = { $provider } bittet dich zu warten. Versuche es in { $seconds } Sekunden noch einmal.
azworkspace-port25-send-err-maybe = { $provider } hatte ein Problem auf seiner Seite (Status { $status }). Das Ticket kann angekommen sein. Sieh bei { $provider } in deine Tickets, bevor du es noch einmal sendest.
azworkspace-port25-send-err-other = { $provider } hat das Ticket nicht angenommen (Status { $status }): { $message }

## Server bestellen

azworkspace-vmp-tab = Server bestellen
azworkspace-vmp-title = Server bestellen
azworkspace-vmp-intro = Du hast eine Domain, aber noch keinen Server. Bestelle einen bei einem Hosting-Anbieter, mit deinem eigenen Konto. Azlin zeigt, was jeder Anbieter erlaubt und was er kostet. Du bestätigst jede Bestellung. Azlin nimmt keine Zahlung an.
azworkspace-vmp-role-lead = Wofür ist der Server?
azworkspace-vmp-list-title = Anbieter für den { $role }
azworkspace-vmp-lights-note = Jeder Anbieter hat zwei Ampeln. Die erste gilt für Verkehr, der hereinkommt. Die zweite gilt für Verkehr, der hinausgeht. Das Fragezeichen zeigt, worauf eine Ampel beruht.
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
azworkspace-vmp-token-kept = Dein Token liegt im Schlüsselspeicher dieses Computers.
azworkspace-vmp-token-session = Dein Token bleibt, bis du Azlin schließt. Der Schlüsselspeicher hat ihn nicht angenommen.
azworkspace-vmp-forget-token = Token vergessen
azworkspace-vmp-reload = Neu lesen
azworkspace-vmp-hide-out = Vergriffenes ausblenden
azworkspace-vmp-europe = Nur Europa
azworkspace-vmp-sort-cheapest = Günstigste zuerst
azworkspace-vmp-sort-place = Nach Ort
azworkspace-vmp-no-offers = Nichts passt. Ändere die Filter.
azworkspace-vmp-hidden = Nicht angezeigte Angebote: { $count }.
azworkspace-vmp-back = Zurück zu den Anbietern
azworkspace-vmp-token-title = Dein Token für { $provider }
azworkspace-vmp-token-note = Füge den Token hier ein. Azlin prüft ihn und legt ihn im Schlüsselspeicher dieses Computers ab. Er wird nie in eine Datei geschrieben.
azworkspace-vmp-token-label = Token
azworkspace-vmp-token-placeholder = Token einfügen
azworkspace-vmp-token-go = Prüfen und behalten
azworkspace-vmp-token-forgotten = Der Token für { $provider } wurde von diesem Computer entfernt. Bei { $provider } gilt er weiter, bis du ihn dort löschst.
azworkspace-vmp-token-read-only = Dieser Token für { $provider } darf nur lesen. Azlin braucht einen Token, der lesen und schreiben darf. Erstelle einen neuen.
azworkspace-vmp-no-token = Für { $provider } gibt es keinen Token. Füge zuerst einen ein.
azworkspace-vmp-confirm-title = Bestellung bestätigen
azworkspace-vmp-confirm-delete = Wenn du den Server bei deinem Anbieter löschst, endet die Rechnung.
azworkspace-vmp-caps = Deine Grenzen: { $one } { $currency } für einen Server, { $all } { $currency } für alle Server, die Azlin bestellt.
azworkspace-vmp-label-provider = Anbieter
azworkspace-vmp-label-place = Ort
azworkspace-vmp-label-size = Größe
azworkspace-vmp-label-system = System
azworkspace-vmp-label-price = Preis
azworkspace-vmp-offer-gone = Dieses Angebot steht nicht mehr in der Liste. Es wurde nichts bestellt.
azworkspace-vmp-orders-title = Deine Bestellungen
azworkspace-vmp-orders-open = Eine Bestellung ist nicht fertig. Eine neue ist möglich, sobald sie es ist.
azworkspace-vmp-state-sent = Gesendet
azworkspace-vmp-state-pending = Wird erstellt
azworkspace-vmp-state-unknown = Antwort verloren
azworkspace-vmp-state-ready = Bereit
azworkspace-vmp-state-failed = Abgelehnt
azworkspace-vmp-state-dismissed = Geschlossen
azworkspace-vmp-state-deleting = Wird gelöscht
azworkspace-vmp-state-deleted = Gelöscht
azworkspace-vmp-order-sending = Die Bestellung wird gesendet. Schließe Azlin nicht.
azworkspace-vmp-order-sending-note = Azlin sendet die Bestellung einmal. Es sendet sie nicht noch einmal, auch wenn die Antwort langsam ist.
azworkspace-vmp-following = Azlin wartet auf den Server. Das dauert ein paar Minuten.
azworkspace-vmp-look-again = Noch einmal ansehen
azworkspace-vmp-dismiss = Bestellung schließen
azworkspace-vmp-dismiss-note = Drücke das erst, wenn du in deinem Konto nachgesehen hast und dort kein Server ist.
azworkspace-vmp-dismissed = Die Bestellung wurde geschlossen. Du kannst neu bestellen. Azlin fragt dich vorher noch einmal.
azworkspace-vmp-dismiss-none = Zu dieser Bestellung gibt es einen Server. Sie lässt sich hier nicht schließen.
azworkspace-vmp-set-up = Server einrichten
azworkspace-vmp-open-server = Server öffnen
azworkspace-vmp-no-key = Azlin hat keinen Schlüssel für den neuen Server. Wähle das Angebot noch einmal.
azworkspace-vmp-no-address = Der Anbieter hat Azlin die Adresse des Servers noch nicht genannt. Sieh in einer Minute noch einmal nach.
azworkspace-vmp-ssh-late = { $name } läuft, aber sein SSH-Port antwortet noch nicht. Die Einrichtung versucht es von selbst noch einmal.
azworkspace-vmp-server-added = { $name } gehört jetzt zu deinen Servern. Prüfe seinen Host-Schlüssel, um weiterzumachen.
azworkspace-vmp-price-changed = Der Preis hat sich auf { $price } { $currency } im Monat geändert. Es wurde nichts bestellt. Lies das neue Angebot und bestätige noch einmal.
azworkspace-vmp-not-allowed = Nur Administratoren des Workspace können einen Server bestellen.
azworkspace-vmp-plan-unknown = Azlin kennt diesen Tarif nicht. Es wurde nichts geöffnet.
azworkspace-vmp-address-empty = Füge zuerst die Adresse des Servers ein.
azworkspace-vmp-guided-title = { $provider }: auf seiner Seite bestellen
azworkspace-vmp-guided-lead = Azlin kann bei { $provider } nicht für dich bestellen. Du bestellst auf der Seite des Anbieters, in fünf kurzen Schritten. Azlin nimmt keine Zahlung an.
azworkspace-vmp-guided-step-place = 1. Ort wählen
azworkspace-vmp-guided-step-key = 2. Öffentlichen Schlüssel kopieren
azworkspace-vmp-guided-key-note = Azlin hat diesen Schlüssel für den Server gemacht. Das ist seine öffentliche Hälfte. Du darfst sie weitergeben. Füge sie bei der Bestellung in das Feld für den SSH-Schlüssel ein. Die private Hälfte bleibt auf diesem Computer.
azworkspace-vmp-guided-key-wait = Azlin macht den Schlüssel.
azworkspace-vmp-guided-step-order = 3. Auf der Seite des Anbieters bestellen
azworkspace-vmp-guided-order-note = Ein Knopf öffnet die Bestellseite des Tarifs in deinem Browser. Dort bestellst und zahlst du.
azworkspace-vmp-guided-step-address = 4. Adresse einfügen
azworkspace-vmp-guided-step-watch = 5. Den Bestand beobachten (freiwillig)
azworkspace-vmp-watch = Bestand beobachten
azworkspace-vmp-watch-note = Tarife sind oft vergriffen. Azlin kann die Bestellseite alle fünf Minuten ansehen, solange diese Seite offen ist. Es sagt dir Bescheid, wenn ein Tarif wieder da ist.
azworkspace-vmp-copy-key = Schlüssel kopieren
azworkspace-vmp-open-shop = Bestellseite öffnen
azworkspace-vmp-address-label = Adresse des Servers
azworkspace-vmp-address-placeholder = zum Beispiel 203.0.113.7
azworkspace-vmp-address-go = Server hinzufügen
azworkspace-vmp-busy-open = Angebote werden gelesen
azworkspace-vmp-busy-token = Token wird geprüft
azworkspace-vmp-busy-key = Schlüssel für den Server wird gemacht
azworkspace-vmp-busy-order = Bestellung wird gesendet
azworkspace-vmp-busy-look = Bestellungen werden angesehen
azworkspace-vmp-busy-watch = Bestellseite wird angesehen
azworkspace-vmp-busy-forget = Token wird entfernt

## Mail: ausgehende E-Mails über ein Relay und der Ruf des Servers (ws_mail_relay.rs, ws_mail_reputation.rs)

# Mail: das Relay einer Domain ("Ausgehende E-Mails"), im Tab Senden
azworkspace-relay-title = Ausgehende E-Mails von { $domain }
azworkspace-relay-direct = Dein Server sendet die E-Mails dieser Domain direkt.
azworkspace-relay-setup = Über ein Relay senden
azworkspace-relay-through = Die E-Mails dieser Domain gehen über { $name }: { $host }, Port { $port }.
azworkspace-relay-copy-include = { $include } kopieren
azworkspace-relay-include-copied = Kopiert. Füge es dem SPF-Eintrag der Domain hinzu.
azworkspace-relay-no-include = Dieses Relay braucht keine Änderung an deinem SPF-Eintrag.
azworkspace-relay-test = Relay testen
azworkspace-relay-change = Relay ändern
azworkspace-relay-off = Wieder direkt senden
azworkspace-relay-need-server = Richte zuerst den Mailserver ein. Das Relay wird auf diesem Server eingestellt.
azworkspace-relay-busy-test = Das Relay wird getestet
azworkspace-relay-busy-on = Das Relay wird getestet und eingeschaltet
azworkspace-relay-busy-off = Der direkte Weg wird wiederhergestellt
azworkspace-relay-on = Die E-Mails von { $domain } gehen jetzt über das Relay.
azworkspace-relay-direct-again = Die E-Mails von { $domain } werden wieder direkt gesendet. Der Schlüssel des Relays ist von diesem Computer entfernt.
azworkspace-relay-direct-again-keyring = Die E-Mails von { $domain } werden wieder direkt gesendet. Der Schlüssel des Relays konnte nicht aus dem Schlüsselspeicher dieses Computers entfernt werden.
azworkspace-relay-not-saved = Das Relay ist auf deinem Server eingeschaltet. Azlin konnte die Einstellung nicht im Arbeitsordner speichern.
azworkspace-relay-secret-missing = Der Schlüssel des Relays von { $domain } ist nicht im Schlüsselspeicher dieses Computers. Wähle "Relay ändern" und füge ihn neu ein.
azworkspace-relay-pick-first = Wähle zuerst ein Relay.
azworkspace-relay-sheet-title = Über ein Relay senden
azworkspace-relay-form-heading = Relay für { $domain }
azworkspace-relay-steps = Du meldest dich selbst beim Relay an. Dann fügst du die Zugangsdaten hier ein. Azlin testet die Zugangsdaten von deinem Server aus, bevor es etwas ändert.
azworkspace-relay-which = Welches Relay?
azworkspace-relay-own = Mein eigenes Relay
azworkspace-relay-get-own = Frag die Betreiber deines Relays nach Host, Port, Benutzername und Schlüssel oder Passwort.
azworkspace-relay-unverified = Nicht alles zu { $name } wurde mit den eigenen Seiten des Dienstes verglichen: { $what }. Vergleiche es mit der Seite des Dienstes.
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
azworkspace-relay-secret-stays = Der Schlüssel bleibt im Schlüsselspeicher dieses Computers. Azlin sendet ihn nur an deinen Server, über SSH.
azworkspace-relay-switch-on = Einschalten
azworkspace-relay-switch-note = "Einschalten" testet das Relay zuerst. Nur wenn der Test klappt, ändert Azlin die Einstellungen deines Servers, und { $domain } sendet über das Relay.
azworkspace-relay-plan-unsafe = Ein Wert des Relays lässt sich nicht sicher in die Einstellung übernehmen. Es wurde nichts geändert.
azworkspace-relay-apply-failed = Dein Server hat die Relay-Einstellung nicht angenommen: { $detail }
azworkspace-port25-use-relay = Stattdessen ein Relay nutzen

# Mail: der Tab Ruf
azworkspace-view-reputation = Ruf
azworkspace-busy-reputation = Der Ruf deines Servers wird angesehen
azworkspace-rep-title = Ruf von { $domain }
azworkspace-rep-intro = Mail-Anbieter sehen sich deinen Server an, bevor sie deine E-Mails in den Posteingang lassen. Das können sie sehen, und das kannst du dagegen tun.
azworkspace-rep-not-looked = Noch nicht geprüft. Die Einträge stammen von der letzten DNS-Prüfung. Für den Reverse-Namen, die Sperrlisten und die Zustellraten braucht es einen Blick von deinem Server aus.
azworkspace-rep-need-server = Richte zuerst den Mailserver ein. Der Blick wird von diesem Server aus gemacht.
azworkspace-rep-look-failed = Dein Server konnte nach den Sperrlisten und den Zustellraten nicht gefragt werden.
azworkspace-rep-relay-note = Diese Domain sendet über ein Relay. Die E-Mails verlassen das Netz von den Adressen des Relays aus. Der Reverse-Name und die Adresslisten deines Servers spielen deshalb keine Rolle.
azworkspace-rep-no-ip = Azlin kennt die öffentliche Adresse deines Servers noch nicht. Der Reverse-Name und die Sperrlisten der Adresse bleiben weg.
azworkspace-rep-dmarc-skipped = { $count ->
    [one] Ein Bericht deines Servers ließ sich nicht lesen. Er fehlt in der Rechnung.
   *[other] { $count } Berichte deines Servers ließen sich nicht lesen. Diese fehlen in der Rechnung.
}
azworkspace-rep-fix-dns = DNS-Einträge öffnen
azworkspace-rep-open-list = Seite von { $list } öffnen
azworkspace-rep-cards-title = Wo die großen Anbieter deinen Ruf zeigen
azworkspace-rep-cards-note = Azlin meldet sich dort nicht für dich an. Du öffnest die Seite und meldest dich selbst an.
azworkspace-rep-card-open = { $title } öffnen
azworkspace-rep-card-unverified = Azlin hat diese Seite nicht gelesen. Die Adresse kann sich geändert haben.

# ---- the copy to the drive: what the user gives, the four steps ----
azworkspace-drive-title = Kopie in dein Laufwerk
azworkspace-drive-lead = Dein Server braucht drei Angaben, um E-Mails in dein Laufwerk zu kopieren: den Bucket, die Region und den öffentlichen Schlüssel des Laufwerks.
azworkspace-drive-enter = Angaben eintragen
azworkspace-drive-summary = Bucket { $bucket }, Region { $region }, Schlüssel { $key }.
azworkspace-drive-run = Kopie einrichten
azworkspace-drive-run-again = Schritte erneut ausführen
azworkspace-drive-change = Ändern
azworkspace-drive-remove = Entfernen
azworkspace-drive-open-names = Namen öffnen
azworkspace-drive-waiting = Nicht alle Einträge deiner Domain sind schon in der Zone. Trage sie ein und führe die Schritte dann erneut aus.
azworkspace-drive-credentials-note = Der Schlüssel zum Hochladen kommt später dazu, wenn du dich bei deinem Laufwerk anmeldest. Bis dahin wartet die Kopie.
azworkspace-drive-not-allowed = Nur Admins und Inhaber des Arbeitsbereichs dürfen die Kopie einrichten.
azworkspace-busy-drive = Die Kopie in dein Laufwerk wird eingerichtet
azworkspace-drive-done = Die Kopie in dein Laufwerk ist auf dem Server eingerichtet.
azworkspace-drive-wait-names = Die Schritte haben vor den Namen angehalten. Trage die Einträge deiner Domain ein und führe die Schritte dann erneut aus.
azworkspace-drive-saved = Gespeichert. Drücke „Kopie einrichten“, um die Schritte auszuführen.
azworkspace-drive-removed = Die Angaben sind entfernt. Was der Server schon hat, bleibt dort.
azworkspace-drive-needs-mail = Installiere zuerst die E-Mail auf dem Server.
azworkspace-drive-needs-storage = Wähle zuerst ein Laufwerk. Die Seite Einstellungen fragt, wo deine E-Mails liegen.
azworkspace-drive-needs-key = Der öffentliche Schlüssel des Laufwerks fehlt. Füge ihn in das Formular ein.
azworkspace-drive-drop-bad = { $why ->
    [empty] Es wurde nichts eingefügt. Füge den öffentlichen Schlüssel des Laufwerks ein.
    [too-big] Der Text ist zu lang für einen Schlüssel.
    [not-json] Der Text ist kein Schlüssel. Füge den Eintrag ein, den das Laufwerk zeigt.
   *[other] Im Text steht kein Schlüssel.
}
azworkspace-drive-list-bad = Die Programmliste kann nicht gelesen werden.
azworkspace-drive-list-unpublished = Die Programmliste hat nur Dateien eines lokalen Builds. Aktualisiere die App.
azworkspace-drive-folder-bad = Der Ordner ist kein gültiger Pfad.
azworkspace-drive-folder-missing = Den Ordner { $folder } gibt es auf diesem Computer nicht.
azworkspace-drive-names-none = Die Einträge deiner Domain sind noch nicht geplant. Installiere zuerst die E-Mail.
azworkspace-drive-sheet-form = Angaben für die Kopie
azworkspace-drive-sheet-remove = Angaben entfernen
azworkspace-drive-sheet-lead = Gib an, was der Server braucht, um dein Laufwerk zu erreichen. Der Schlüssel ist der öffentliche. Hier wird nichts Geheimes eingegeben.
azworkspace-drive-bucket = Bucket
azworkspace-drive-bucket-placeholder = zum Beispiel mail-drops
azworkspace-drive-region = Region
azworkspace-drive-region-placeholder = auto
azworkspace-drive-key = Öffentlicher Schlüssel des Laufwerks
azworkspace-drive-key-placeholder = Füge den Schlüssel oder den Text von drop.json ein
azworkspace-drive-key-kept = Ein Schlüssel ist gespeichert ({ $key }). Lass das Feld leer, um ihn zu behalten.
azworkspace-drive-folder = Ordner des Laufwerks auf diesem Computer
azworkspace-drive-folder-placeholder = zum Beispiel /home/anna/AzDrive/team
azworkspace-drive-folder-note = Optional. Die signierten Einstellungen deiner Runner werden dort abgelegt.
azworkspace-drive-save = Speichern
azworkspace-drive-remove-lead = Bucket, Region, Schlüssel und Ordner werden hier vergessen. Was der Server schon hat, bleibt dort.
azworkspace-drive-remove-go = Entfernen

# ---- deleting an empty group ----
azworkspace-groups-delete = Löschen
azworkspace-groups-sheet-delete = Gruppe löschen
azworkspace-groups-delete-title = { $name } löschen?
azworkspace-groups-delete-lead = Die Gruppe ist leer. Willst du sie behalten und nur neue Mitglieder verhindern, archiviere sie stattdessen.
azworkspace-groups-delete-warning = Eine gelöschte Gruppe lässt sich nicht zurückholen.
azworkspace-groups-delete-go = Gruppe löschen
azworkspace-groups-deleted = { $name } wurde gelöscht.

# ---- Einstellungen der Runner veröffentlichen (ws_publish.rs, ws_publish_ui.rs, runner_publish) ----
azworkspace-publish-title = Einstellungen für deine Runner
azworkspace-publish-lead = Deine Runner lesen aus einer signierten Datei im Ordner deines Laufwerks, was jeder darf und sieht. Die Datei enthält Namen, nie Geheimnisse.
azworkspace-publish-folder = Ordner: { $folder }
azworkspace-publish-no-folder = Dein Laufwerk hat noch keinen Ordner. Gib einen bei den Angaben zur Kopie ins Laufwerk an.
azworkspace-publish-give-folder = Ordner angeben
azworkspace-publish-go = Einstellungen veröffentlichen
azworkspace-publish-again = Erneut veröffentlichen
azworkspace-publish-state-never = Noch nichts veröffentlicht.
azworkspace-publish-state-current = Veröffentlicht als Version { $rev }. Die Runner lesen diese Version.
azworkspace-publish-state-changed = Seit Version { $rev } geändert. Veröffentliche erneut, damit die Runner es sehen.
azworkspace-publish-key-note = Die Datei wird mit einem Schlüssel signiert, der im Schlüsselspeicher dieses Computers bleibt. Der öffentliche Schlüssel wird daneben geschrieben.
azworkspace-publish-needs-folder = Gib zuerst den Ordner deines Laufwerks an.
azworkspace-publish-done = { $count ->
    [one] Version { $rev } für einen Runner veröffentlicht.
   *[other] Version { $rev } für { $count } Runner veröffentlicht.
}
azworkspace-busy-publish = Die Einstellungen werden signiert und geschrieben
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

## Domain kaufen (ws_buy.rs, ws_buy_page.rs, ws_buy_sheets.rs)
azworkspace-buy-start-title = Eine Domain besorgen
azworkspace-buy-start-lead = Tippe den Namen ein, den du willst. Azlin fragt zuerst die Registry. Ist der Name frei, kannst du ihn hier kaufen.
azworkspace-buy-title = { $name } kaufen
azworkspace-buy-lead = Wähle, wer { $name } verkauft. Du siehst den Preis und bestätigst, bevor etwas gekauft wird.
azworkspace-buy-key-looking = Azlin sucht deinen Schlüssel.
azworkspace-buy-key-kept = Azlin hat deinen Schlüssel für { $seller }.
azworkspace-buy-check = Preis erfragen
azworkspace-buy-key-forget = Schlüssel vergessen
azworkspace-buy-dns-only = Der Schlüssel für { $seller } darf keine Domains registrieren. Er kann nur DNS-Einträge ändern. Erstelle einen neuen Schlüssel, der Domains registrieren darf.
azworkspace-buy-key-help-cloudflare = Erstelle in deinem Cloudflare-Konto einen Schlüssel, der Domains registrieren darf. Dein Zahlungsmittel bei Cloudflare bezahlt den Namen.
azworkspace-buy-key-help-epik = Füge den API-Schlüssel deines Epik-Kontos ein. Epik nimmt den Preis vom Guthaben dieses Kontos.
azworkspace-buy-key-field = Schlüssel
azworkspace-buy-key-placeholder = Schlüssel hier einfügen
azworkspace-buy-key-save = Schlüssel prüfen und behalten
azworkspace-buy-key-note = Azlin legt den Schlüssel im Schlüsselspeicher dieses Computers ab. Er wird nie in eine Datei geschrieben.
azworkspace-buy-price = { $price } { $currency }
azworkspace-buy-price-year = { $price } { $currency } für das erste Jahr
azworkspace-buy-review = Kauf prüfen
azworkspace-buy-open-seller = { $seller } öffnen
azworkspace-buy-sending-lead = Die Bestellung ist unterwegs. Azlin schickt sie nie ein zweites Mal.
azworkspace-buy-waiting-title = { $name } wird eingetragen
azworkspace-buy-waiting-note = Azlin sieht nur nach. Es kauft nicht noch einmal. Das kann ein paar Minuten dauern.
azworkspace-buy-look-now = Jetzt nachsehen
azworkspace-buy-open-title = Der Kauf von { $name } ist nicht abgeschlossen
azworkspace-buy-unknown-title = Ist der Kauf von { $name } durchgegangen?
azworkspace-buy-unknown-lead = Azlin weiß noch nicht, ob { $name } bei { $seller } gekauft wurde.
azworkspace-buy-unknown-note = Azlin kauft denselben Namen nie zweimal. Sieh in dein Konto beim Verkäufer. Drücke dann Noch einmal nachsehen.
azworkspace-buy-look-again = Noch einmal nachsehen
azworkspace-buy-dismiss = Es ist nicht durchgegangen
azworkspace-buy-receipt-title = { $name } gehört dir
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
azworkspace-buy-charged-cloudflare = Das Zahlungsmittel deines Cloudflare-Kontos
azworkspace-buy-charged-epik = Das Guthaben deines Epik-Kontos
azworkspace-buy-premium-line = Das ist ein Premium-Name. Er kostet weit mehr als ein normaler Name.
azworkspace-buy-caps = Azlin hält einen Kauf an, der mehr als { $one } { $currency } kostet, und Käufe von mehr als { $day } { $currency } an einem Tag.
azworkspace-buy-period = { $years ->
    [one] { $years } Jahr
   *[other] { $years } Jahre
}
azworkspace-buy-not-allowed = Deine Rolle darf keine Domain kaufen.
azworkspace-buy-open = Der Kauf von { $name } bei { $seller } ist nicht abgeschlossen. Sieh zuerst dort nach. Es wird nichts Neues gekauft.
azworkspace-buy-sending = Eine Bestellung ist unterwegs. Warte auf ihre Antwort.
azworkspace-buy-mismatch = Die Worte auf dem Bildschirm passen nicht zur Bestellung für { $name }. Es wurde nichts gekauft.
azworkspace-buy-gone = { $name } steht nicht mehr zum Verkauf. Es wurde nichts gekauft.
azworkspace-buy-gone-sheet = Dieser Kauf ist nicht mehr offen.
azworkspace-buy-key-shape = Der Schlüssel sieht falsch aus. Er besteht aus einer Zeile ohne Leerzeichen.
azworkspace-buy-key-forgotten = Azlin hat den Schlüssel für { $seller } vergessen.
azworkspace-buy-keyring = Der Schlüsselspeicher dieses Computers hat den Schlüssel für { $seller } nicht behalten. Azlin hält ihn, bis du die App schließt.
azworkspace-buy-no-key = Für { $seller } gibt es noch keinen Schlüssel. Füge zuerst einen ein.
azworkspace-buy-no-account = Dieser Schlüssel sieht kein Cloudflare-Konto.
azworkspace-buy-many-accounts = Dieser Schlüssel sieht mehr als ein Cloudflare-Konto. Azlin rät nicht, welches zahlt. Erstelle einen Schlüssel für ein Konto.
azworkspace-buy-no-answer = Der Verkäufer hat für { $name } nicht geantwortet. Es wurde nichts gekauft.
azworkspace-buy-busy-key = Azlin prüft den Schlüssel.
azworkspace-buy-busy-look = Azlin sieht im Konto nach.
azworkspace-buy-busy-check = Azlin fragt nach dem Preis.
azworkspace-buy-busy-buy = Azlin schickt die Bestellung.
azworkspace-buy-bought = { $name } bei { $seller } gekauft.
azworkspace-buy-price-changed = { $name } kostet jetzt { $price } { $currency }. Es wurde nichts gekauft. Lies es noch einmal und bestätige.
azworkspace-buy-dismissed = Der Kauf ist geschlossen. Es wurde nichts gekauft.
azworkspace-buy-dismiss-none = Es wurde nichts geschlossen. Ein Kauf, an dem der Verkäufer arbeitet, bleibt offen.
azworkspace-buy-seller-unknown = deiner Registrierungsstelle
azworkspace-buy-expires-yellow = { $days ->
    [one] { $name } läuft in 1 Tag ab, am { $date }. Verlängere den Namen bei { $seller }.
   *[other] { $name } läuft in { $days } Tagen ab, am { $date }. Verlängere den Namen bei { $seller }.
}
azworkspace-buy-expires-red = { $days ->
    [0] { $name } läuft heute ab, am { $date }. Verlängere den Namen jetzt bei { $seller }.
    [one] { $name } läuft in 1 Tag ab, am { $date }. Verlängere den Namen jetzt bei { $seller }.
   *[other] { $name } läuft in { $days } Tagen ab, am { $date }. Verlängere den Namen jetzt bei { $seller }.
}
azworkspace-buy-expired = { $name } ist am { $date } abgelaufen. Jemand anderes könnte ihn nehmen. Verlängere den Namen bei { $seller }.
azworkspace-buy-limits-title = Ausgabengrenzen
azworkspace-buy-limits-lead = Azlin hält einen Kauf an, der über diesen Grenzen liegt. Die Grenzen gelten in { $currency } und schützen dich vor einem Tippfehler.
azworkspace-buy-limit-one = Höchstens für einen Namen
azworkspace-buy-limit-day = Höchstens an einem Tag
azworkspace-buy-limit-placeholder = 50.00
azworkspace-buy-limits-save = Grenzen speichern
azworkspace-buy-limits-saved = Die Grenzen sind gespeichert.
azworkspace-buy-limits-unreadable = Die Datei mit deinen Grenzen lässt sich nicht lesen. Es gelten die Standardgrenzen.
azworkspace-buy-limits-write = Die Grenzen lassen sich nicht speichern. Es bleibt bei den alten.
azworkspace-buy-limit-shape = Eine Grenze ist eine Zahl, zum Beispiel 50 oder 49.90.
azworkspace-buy-busy-limits = Azlin speichert die Grenzen.
