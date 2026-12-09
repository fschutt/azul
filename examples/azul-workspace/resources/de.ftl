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
