# Die Wörter der Forge-Ansichten auf Deutsch (src/l10n.rs). Jeder Schlüssel, den der Quelltext nennt, steht hier und in en.ftl.

## Die Reiter des Repositorys
azforge-tab-code = Code
azforge-tab-issues = Issues
azforge-tab-pulls = Pull-Requests
azforge-tab-pulls-short = PRs
azforge-tab-actions = Actions
azforge-tab-insights = Einblicke

## Wie lange her
azforge-ago-now = gerade eben
azforge-ago-seconds = vor { $count } s
azforge-ago-minutes =
    { $count ->
        [one] vor einer Minute
       *[other] vor { $count } Minuten
    }
azforge-ago-hours =
    { $count ->
        [one] vor einer Stunde
       *[other] vor { $count } Stunden
    }
azforge-ago-yesterday = gestern
azforge-ago-days =
    { $count ->
        [one] vor einem Tag
       *[other] vor { $count } Tagen
    }
azforge-ago-weeks =
    { $count ->
        [one] vor einer Woche
       *[other] vor { $count } Wochen
    }
azforge-ago-months =
    { $count ->
        [one] vor einem Monat
       *[other] vor { $count } Monaten
    }
azforge-ago-years =
    { $count ->
        [one] vor einem Jahr
       *[other] vor { $count } Jahren
    }

## Die Herkunftszeile
azforge-strip-live = Live von { $host } als { $login }. Aktualisiert { $when }.
azforge-strip-live-cli = Live von { $host } über die Kommandozeile als { $login }. Aktualisiert { $when }.
azforge-strip-quota = Noch { $left } von { $limit } Anfragen.
azforge-strip-public = Öffentliche Ansicht von { $host }.
azforge-strip-sign-in-for-more = Melden Sie sich an, um mehr zu sehen.
azforge-strip-offline = Offline-Kopie. Zuletzt mit { $host } abgeglichen am { $date }.
azforge-strip-offline-never = Offline-Kopie. Noch nie mit { $host } abgeglichen.
azforge-strip-attention = Prüfen Sie die Anmeldung von { $login } bei { $host }.
azforge-strip-limited = Das Anfragelimit von { $host } ist erreicht.
azforge-strip-limited-reset =
    { $minutes ->
        [one] Das Anfragelimit von { $host } ist erreicht. Es wird in 1 Minute zurückgesetzt.
       *[other] Das Anfragelimit von { $host } ist erreicht. Es wird in { $minutes } Minuten zurückgesetzt.
    }
azforge-strip-unreachable = { $host } ist nicht erreichbar.
azforge-strip-unreachable-since = { $host } ist nicht erreichbar. Zuletzt geladen { $when }.

## Was schiefging
azforge-error-transport = Der Server ist nicht erreichbar. Prüfen Sie Ihre Internetverbindung.
azforge-error-unauthorized = Die Anmeldung wurde abgelehnt. Melden Sie sich erneut an.
azforge-error-sso-required = Ihre Organisation muss diese Anmeldung zuerst freigeben. Öffnen Sie die Einstellungen der Organisation.
azforge-error-rate-limited = Das Anfragelimit ist erreicht. Versuchen Sie es später noch einmal.
azforge-error-forbidden = Dieser Anmeldung fehlt die Berechtigung für diese Aktion.
azforge-error-not-found = Nicht gefunden, oder für dieses Konto nicht sichtbar.
azforge-error-status = Der Server meldet einen Fehler. Versuchen Sie es später noch einmal.
azforge-error-parse = Die Antwort des Servers ist nicht lesbar.
azforge-error-limit = Limit erreicht. Ein Teil der Daten fehlt.
azforge-error-door-unavailable = Das Kommandozeilenprogramm konnte nicht gestartet werden.
azforge-error-door-not-installed = Das Kommandozeilenprogramm ist nicht installiert.
azforge-error-door-too-old = Das Kommandozeilenprogramm ist zu alt. Aktualisieren Sie es.
azforge-error-door-not-signed-in = Das Kommandozeilenprogramm ist nicht angemeldet. Melden Sie sich dort zuerst an.
azforge-error-door-wrong-account = Das Kommandozeilenprogramm ist mit einem anderen Konto angemeldet.
azforge-error-door-login-rejected = Die Anmeldung des Kommandozeilenprogramms wurde abgelehnt. Melden Sie sich dort erneut an.
azforge-error-door-wanted-input = Das Kommandozeilenprogramm braucht eine Eingabe. Führen Sie es einmal im Terminal aus.
azforge-error-door-failed = Das Kommandozeilenprogramm ist fehlgeschlagen.
azforge-error-keyring = Die Anmeldung konnte nicht aus dem Schlüsselbund gelesen werden. Entsperren Sie den Schlüsselbund und versuchen Sie es erneut.
azforge-error-store = Die Kontodatei konnte nicht gelesen oder geschrieben werden.
azforge-error-cancelled = Abgebrochen.

## Der Code-Reiter
azforge-retry = Erneut versuchen
azforge-loading = Lädt ...
azforge-readme = Readme
azforge-readme-plain = Als einfacher Text gezeigt.
azforge-code-tags-group = Tags
azforge-code-branches =
    { $count ->
        [one] 1 Branch
       *[other] { $count } Branches
    }
azforge-code-tags =
    { $count ->
        [one] 1 Tag
       *[other] { $count } Tags
    }
azforge-code-clone = Klonen
azforge-code-commits-total =
    { $count ->
        [one] 1 Commit
       *[other] { $count } Commits
    }
azforge-code-open-commits = Commits anzeigen
azforge-code-up = Übergeordneter Ordner
azforge-code-empty-folder = Dieser Ordner ist leer.
azforge-code-about = Info
azforge-code-no-description = Keine Beschreibung
azforge-code-licence = Lizenz { $name }
azforge-code-stars =
    { $count ->
        [one] 1 Stern
       *[other] { $count } Sterne
    }
azforge-code-forks =
    { $count ->
        [one] 1 Fork
       *[other] { $count } Forks
    }
azforge-code-releases = Releases
azforge-code-latest = Neueste
azforge-code-no-releases = Noch keine Releases
azforge-code-languages = Sprachen

## Der Zustand eines Issues oder Pull-Requests
azforge-state-open = Offen
azforge-state-closed = Geschlossen
azforge-state-merged = Zusammengeführt

## Das Vorschaufenster
azforge-preview-title = Forge-Vorschau

## Die Listen der Issues und Pull-Requests
azforge-items-open = Offen
azforge-items-closed = Geschlossen
azforge-items-all = Alle
azforge-items-new-issue = Neues Issue
azforge-items-new-change = Neuer Pull-Request
azforge-items-more = Mehr laden
azforge-items-none-issues = Keine passenden Issues
azforge-items-none-changes = Keine passenden Pull-Requests.
azforge-item-opened = { $ref } { $when } von { $author } geöffnet
azforge-item-merged = { $ref } von { $author } wurde { $when } zusammengeführt
azforge-item-closed = { $ref } wurde { $when } geschlossen

## Die Seite eines Issues oder Pull-Requests
azforge-someone = jemand
azforge-state-draft = Entwurf
azforge-role-author = Autor
azforge-page-back = Zurück zur Liste
azforge-page-back-issues = Issues
azforge-page-back-changes = Pull-Requests
azforge-page-no-description = Keine Beschreibung angegeben
azforge-page-cut = Nur die ersten { $count } Kommentare werden gezeigt.
azforge-page-opened-issue =
    { $author } hat dieses Issue { $when } geöffnet - { $count ->
        [one] 1 Kommentar
       *[other] { $count } Kommentare
    }
azforge-page-wants =
    { $author } möchte { $count ->
        [one] 1 Commit
       *[other] { $count } Commits
    } von { $head } in { $base } zusammenführen
azforge-page-wants-plain = { $author } möchte Änderungen von { $head } in { $base } zusammenführen
azforge-page-merged =
    { $author } hat { $count ->
        [one] 1 Commit
       *[other] { $count } Commits
    } von { $head } in { $base } zusammengeführt
azforge-page-merged-plain = { $author } hat Änderungen von { $head } in { $base } zusammengeführt
azforge-event-opened = hat dies { $when } geöffnet
azforge-event-commented = hat { $when } kommentiert
azforge-event-reviewed = hat { $when } geprüft
azforge-event-approved = { $author } hat die Änderungen { $when } genehmigt
azforge-event-changes = { $author } hat { $when } Änderungen angefordert
azforge-event-dismissed = Die Prüfung von { $author } wurde { $when } verworfen
azforge-event-merged = { $author } hat dies { $when } zusammengeführt
azforge-event-closed = { $when } geschlossen
azforge-field-reviewers = Prüfer
azforge-field-assignees = Zugewiesen
azforge-field-labels = Labels
azforge-field-milestone = Meilenstein
azforge-field-none = Keine
azforge-review-approved = genehmigt
azforge-review-changes = fordert Änderungen an
azforge-review-dismissed = verworfen
azforge-review-commented = kommentiert
azforge-review-requested = Prüfung angefordert
azforge-merge-approved =
    { $count ->
        [one] 1 Genehmigung
       *[other] { $count } Genehmigungen
    }
azforge-merge-required-met = Verlangt: { $required }. Erfüllt.
azforge-merge-required-short = Verlangt: { $required }. Noch nicht erfüllt.
azforge-merge-none-yet = Noch keine Genehmigung.
azforge-merge-review-needed = Eine Prüfung fehlt
azforge-merge-changes = Änderungen angefordert
azforge-merge-changes-sub =
    { $count ->
        [one] 1 Prüfer verlangt Änderungen.
       *[other] { $count } Prüfer verlangen Änderungen.
    }
azforge-merge-checks-none = Keine Prüfläufe
azforge-merge-checks-none-sub = Für diesen Commit lief keine Prüfung.
azforge-merge-checks-failed = Prüfläufe sind fehlgeschlagen
azforge-merge-checks-failed-sub = { $failed } von { $total } Prüfläufen sind fehlgeschlagen.
azforge-merge-checks-running = Prüfläufe laufen
azforge-merge-checks-running-sub = { $done } von { $total } sind fertig.
azforge-merge-checks-ok = Alle Prüfläufe waren erfolgreich
azforge-merge-checks-ok-sub =
    { $count ->
        [one] 1 erfolgreicher Prüflauf
       *[other] { $count } erfolgreiche Prüfläufe
    }
azforge-merge-draft = Dies ist ein Entwurf
azforge-merge-draft-sub = Geben Sie ihn vor dem Zusammenführen zur Prüfung frei.
azforge-merge-conflicts = Dieser Zweig hat Konflikte mit { $base }
azforge-merge-conflicts-sub = Lösen Sie die Konflikte vor dem Zusammenführen.
azforge-merge-behind = Dieser Zweig ist hinter { $base } zurück
azforge-merge-behind-sub = Aktualisieren Sie den Zweig vor dem Zusammenführen.
azforge-merge-unknown = Der Stand der Zusammenführung ist noch nicht bekannt
azforge-merge-unknown-sub = Prüfen Sie es gleich noch einmal.
azforge-merge-clean = Dieser Zweig hat keine Konflikte mit { $base }
azforge-merge-clean-sub = Das Zusammenführen geht automatisch.

## Der Abschnitt Konten
azforge-acct-title = Konten
azforge-acct-none = Noch kein Konto. Fügen Sie eines hinzu, um private Repositories zu sehen.
azforge-acct-add = Konto hinzufügen
azforge-acct-sign-out = Abmelden
azforge-acct-sign-in-again = Erneut anmelden
azforge-acct-how-browser = Anmeldung im Browser
azforge-acct-how-device = Anmeldung mit einem Gerätecode
azforge-acct-how-token = Token
azforge-acct-how-gh = Mit der gh-CLI angemeldet. Hier wird kein Token gespeichert.
azforge-acct-how-glab = Mit der glab-CLI angemeldet. Hier wird kein Token gespeichert.
azforge-acct-works = Funktioniert
azforge-acct-works-renews = Funktioniert, erneuert sich selbst
azforge-acct-expires =
    { $count ->
        [one] Läuft in 1 Tag ab
       *[other] Läuft in { $count } Tagen ab
    }
azforge-acct-expired = Token abgelaufen
azforge-acct-rejected = Abgelehnt. Melden Sie sich erneut an.
azforge-acct-signed-out = Abgemeldet
azforge-acct-desktop-only = Nur am Desktop angemeldet
azforge-acct-orgs = Organisationen: { $names }
azforge-acct-groups = Gruppen: { $names }
azforge-acct-personal = Inhaber: { $login } (persönlich)
azforge-acct-more =
    { $count ->
        [one] , und 1 weitere
       *[other] , und { $count } weitere
    }
azforge-acct-scopes = Berechtigungen: { $names }
azforge-acct-scopes-cli = Berechtigungen: von { $tool } verwaltet
azforge-acct-scopes-token = Berechtigungen: vom Token bestimmt
azforge-acct-reach = Verbindung: { $doors }
azforge-acct-reach-sign-in = Melden Sie sich an, um dieses Konto zu verwenden
azforge-acct-then = { ", dann " }
azforge-acct-door-token = Token
azforge-acct-door-gh = gh-CLI
azforge-acct-door-glab = glab-CLI
azforge-acct-door-read-only = nur lesen
azforge-acct-helper-title = Git im Terminal
azforge-acct-helper-what = git push, git pull und go get verwenden diese Konten.
azforge-acct-helper-phone = Auf diesem Gerät nicht verfügbar: Es hat kein git-Programm.
azforge-acct-helper-all = Eingerichtet für { $hosts }.
azforge-acct-helper-none = Noch nicht eingerichtet für { $hosts }.
azforge-acct-helper-no-accounts = Fügen Sie zuerst ein Konto hinzu.
azforge-acct-helper-some = Eingerichtet für { $set }. Noch nicht für { $missing }.
azforge-acct-helper-set-up = Für alle Server einrichten

## Der Dialog Konto hinzufügen
azforge-add-title = Konto hinzufügen
azforge-add-github = GitHub
azforge-add-github-sub = github.com
azforge-add-ghe = GitHub Enterprise
azforge-add-ghe-sub = Ein Firmenserver oder ghe.com
azforge-add-gitlab = GitLab
azforge-add-gitlab-sub = gitlab.com
azforge-add-gitlab-self = GitLab, selbst betrieben
azforge-add-gitlab-self-sub = Ein Firmenserver
azforge-add-codeberg = Codeberg
azforge-add-codeberg-sub = codeberg.org
azforge-add-forgejo = Forgejo oder Gitea
azforge-add-forgejo-sub = Ein eigener Server
azforge-add-found = Gefunden: { $tool } ist als { $login } angemeldet ({ $host })
azforge-add-found-sub = Azlin holt den Token von { $tool } und speichert keine Kopie.
azforge-add-use = Verwenden
azforge-add-browser-later = Die Anmeldung im Browser gibt es noch nicht. Verwenden Sie einen Token.
azforge-add-host = Server
azforge-add-host-hint = git.firma.example
azforge-add-token = Token
azforge-add-token-hint = Token einfügen
azforge-add-what-github = Der Token braucht Lesezugriff auf Repositories, Issues, Pull-Requests und Actions. Schreibzugriff ist nur zum Kommentieren und Zusammenführen nötig.
azforge-add-what-gitlab = Der Token braucht die Berechtigungen read_api und read_repository. write_repository ist nur zum Pushen nötig.
azforge-add-what-forgejo = Der Token braucht Lesezugriff auf repository, issue, user, organization und notification. Schreibzugriff ist nur zum Kommentieren, Zusammenführen und Pushen nötig.
azforge-add-submit = Konto hinzufügen
azforge-add-cancel = Abbrechen
azforge-add-close = Fertig
azforge-add-checking = Token wird bei { $host } geprüft ...
azforge-add-done = Angemeldet
azforge-add-done-sub = Token für { $host } im Schlüsselbund gespeichert.
azforge-add-orgs-found = Gefundene Organisationen
azforge-add-groups-found = Gefundene Gruppen
azforge-add-clones-title = Repositories auf diesem Computer
azforge-add-clones = { $matched } von { $total } Klonen gehören zu diesem Konto.
azforge-preview-options = Optionen

## Der Reiter Actions
azforge-actions-runs = Workflow-Läufe
azforge-actions-jobs = Jobs
azforge-actions-no-runs = Es lief noch kein Workflow.
azforge-actions-no-jobs = Dieser Lauf hat keine Jobs.
azforge-run-subline = { $name } - { $actor }, { $when }
azforge-run-passed = Bestanden
azforge-run-failed = Fehlgeschlagen
azforge-run-timed-out = Zeit überschritten
azforge-run-action-required = Aktion erforderlich
azforge-run-queued = Wartet
azforge-run-running = Läuft
azforge-run-skipped = Übersprungen
azforge-run-cancelled = Abgebrochen
azforge-log-none = Es ist kein Job gewählt.
azforge-log-expired = Das Protokoll dieses Jobs wurde auf dem Server gelöscht.
azforge-log-cut = Das Protokoll ist zu lang. Der Rest wird nicht angezeigt.

## Die Reiter eines Pull-Requests
azforge-pr-tab-conversation = Unterhaltung
azforge-pr-tab-commits = Commits
azforge-pr-tab-checks = Prüfungen
azforge-pr-tab-files = Geänderte Dateien
azforge-commits-by = { $author } hat { $when } committet
azforge-commits-none = Diese Änderung hat keine Commits.
azforge-commits-cut = Nur die ersten Commits werden gezeigt.
azforge-checks-none = Auf dem letzten Commit lief keine Prüfung.
azforge-files-none = Keine Datei geändert
azforge-files-summary =
    { $count ->
        [one] 1 Datei
       *[other] { $count } Dateien
    }  +{ $add } -{ $del }
azforge-files-viewed = Angesehen
azforge-files-renamed = { $from } nach { $to }
azforge-files-no-diff = Kein Diff für diese Datei. Sie ist vielleicht binär oder zu groß.
azforge-files-diff-cut = Der Diff ist zu lang. Der Rest wird nicht angezeigt.
azforge-files-cut = Nur die ersten { $count } Dateien werden gezeigt.
azforge-thread-outdated = Veraltet: Der Code hat sich geändert
azforge-thread-resolved = Erledigt

## Commits und ein Commit (Bilder 05 und 06)
azforge-date =
    { $month ->
        [1] { $day }. Jan. { $year }
        [2] { $day }. Feb. { $year }
        [3] { $day }. Mär. { $year }
        [4] { $day }. Apr. { $year }
        [5] { $day }. Mai { $year }
        [6] { $day }. Jun. { $year }
        [7] { $day }. Jul. { $year }
        [8] { $day }. Aug. { $year }
        [9] { $day }. Sep. { $year }
        [10] { $day }. Okt. { $year }
        [11] { $day }. Nov. { $year }
       *[12] { $day }. Dez. { $year }
    }
azforge-commits-title = Commits
azforge-commits-on = Commits am { $day }
azforge-commits-all-users = Alle Personen
azforge-commits-any-time = Gesamter Zeitraum
azforge-commits-last-day = Letzte 24 Stunden
azforge-commits-last-week = Letzte 7 Tage
azforge-commits-last-month = Letzte 30 Tage
azforge-commits-search = Nachrichten, Autoren, Hashes suchen
azforge-commits-search-go = Suchen
azforge-commits-copy = Commit-ID kopieren
azforge-commits-browse = Dateien ansehen
azforge-commits-empty = Dieser Branch hat keine Commits.
azforge-commits-no-match = Kein Commit passt zu den Filtern.
azforge-commit-title = Commit
azforge-commit-back = Zurück zu den Commits
azforge-commit-missing = Dieser Commit wurde nicht gefunden.
azforge-commit-authored = { $author } hat { $when } geschrieben
azforge-commit-parent = Eltern
azforge-commit-id = Commit
azforge-commit-checks-passed =
    { $count ->
        [one] 1 Prüfung bestanden
       *[other] { $count } Prüfungen bestanden
    }
azforge-commit-checks-failed =
    { $count ->
        [one] 1 Prüfung fehlgeschlagen
       *[other] { $count } Prüfungen fehlgeschlagen
    }
azforge-commit-checks-running =
    { $count ->
        [one] 1 Prüfung läuft
       *[other] { $count } Prüfungen laufen
    }
azforge-commit-summary =
    { $files ->
        [one] 1 geänderte Datei
       *[other] { $files } geänderte Dateien
    }, { $add ->
        [one] 1 Ergänzung
       *[other] { $add } Ergänzungen
    } und { $del ->
        [one] 1 Löschung
       *[other] { $del } Löschungen
    }
azforge-migrate-title = { $repo } importieren
azforge-migrate-intro = Kopiert Issues, Pull-Requests, Kommentare, Reviews und Labels in dieses Repository.
azforge-migrate-step-source = Quelle
azforge-migrate-step-check = Prüfen
azforge-migrate-step-copy = Kopieren
azforge-migrate-step-cutover = Umstellen
azforge-migrate-source-title = Quelle
azforge-migrate-from = Von { $host }/{ $repo } als { $login }.
azforge-migrate-source-note = Nur lesen
azforge-migrate-check-go = Vorschau
azforge-migrate-dry-title = Vorschau: Es wird noch nichts geschrieben
azforge-migrate-read = Von { $host }/{ $repo } als { $login }. Gelesen { $when }.
azforge-migrate-quota = Noch { $left } von { $limit } Anfragen in dieser Stunde.
azforge-migrate-issues = Issues
azforge-migrate-changes = Pull-Requests
azforge-migrate-comments = Kommentare
azforge-migrate-threads = Review-Threads
azforge-migrate-reactions = Reaktionen
azforge-migrate-labels = Labels, Meilensteine
azforge-migrate-people = Personen
azforge-migrate-releases = Releases
azforge-migrate-uploads = Links auf Dateien
azforge-migrate-state-issue = { $open } offen, { $closed } geschlossen
azforge-migrate-state-change = { $open } offen, { $merged } zusammengeführt, { $closed } geschlossen
azforge-migrate-on-both = an Issues und Pull-Requests
azforge-migrate-threads-note = werden beim Kopieren gezählt
azforge-migrate-reactions-note = nur Zahlen
azforge-migrate-labels-note = nur verwendete
azforge-migrate-people-note = nur Autoren
azforge-migrate-releases-note = mit { $files } Dateien, { $size }
azforge-migrate-uploads-note = Bilder und Dateien in den Beschreibungen
azforge-migrate-requests =
    { $count ->
        [one] 1 Anfrage
       *[other] { $count } Anfragen
    }
azforge-migrate-same-calls = in denselben Aufrufen
azforge-migrate-in-change-calls = in den Aufrufen der Pull-Requests
azforge-migrate-in-item-calls = in den Aufrufen der Einträge
azforge-migrate-stay-on = bleibt auf { $host }
azforge-migrate-total = Etwa { $requests } Anfragen, { $time }, { $size }.
azforge-migrate-over-quota = Benötigt mehr Anfragen als die { $left } in dieser Stunde verbleibenden. Der Abgleich pausiert bis zur nächsten Stunde und läuft dann automatisch weiter.
azforge-migrate-cut-pages = Die Vorschau wurde gekürzt. Die tatsächlichen Zahlen können höher sein.
azforge-migrate-minutes = { $count } Min.
azforge-migrate-hours = { $count } Std.
azforge-migrate-how = Gut zu wissen
azforge-migrate-rule-repeat = Sie können die Kopie wiederholen. Sie ergänzt und aktualisiert Einträge.
azforge-migrate-rule-numbers = Nummern bleiben: #412 bleibt #412.
azforge-migrate-rule-people = Es werden nur Login und Anzeigename kopiert, nie eine E-Mail-Adresse.
azforge-migrate-rule-links = Release-Dateien und hochgeladene Dateien bleiben Links auf { $host }.
azforge-migrate-rule-reactions = Es wird nur die Anzahl der Reaktionen kopiert.
azforge-migrate-start = Kopieren starten
azforge-migrate-copy-title = Kopie
azforge-migrate-copy-none = Noch keine Einträge kopiert.
azforge-migrate-copy-done = Kopie abgeschlossen
azforge-migrate-copy-stopped = Kopie gestoppt
azforge-migrate-copy-counts = { $items } Einträge gelesen, { $created } neue Datensätze.
azforge-migrate-copy-written = { $files } Dateien geschrieben, { $people } Personen gespeichert.
azforge-migrate-copy-saved = Gespeichert { $when }
azforge-migrate-copy-goes-on = Starten Sie die Kopie erneut, um fortzufahren.
azforge-migrate-failed =
    { $count ->
        [one] 1 Eintrag konnte nicht kopiert werden
       *[other] { $count } Einträge konnten nicht kopiert werden
    }
azforge-migrate-failed-more = ... und { $count } weitere.
azforge-migrate-again = Erneut kopieren
azforge-migrate-cutover-go = Umstellen
azforge-migrate-store-failed = Die Daten konnten nicht ins Repository geschrieben werden. Sie bleiben erhalten. Versuchen Sie es erneut.
azforge-migrate-cut-title = Nächste Schritte
azforge-migrate-cut-lists = Die Listen lesen jetzt die Kopie in diesem Repository, wie die Leiste oben zeigt:
azforge-migrate-cut-push = Kopie pushen: git push origin 'refs/azlin/*:refs/azlin/*'
azforge-migrate-cut-keep = Sie können die Kopie jederzeit wiederholen. Der Git-Verlauf bleibt unverändert.
azforge-map-title = Konten nach Repository
azforge-map-summary = { $total } Repositories in den Arbeitsordnern gefunden: { $matched } nach Organisation zugeordnet, { $pinned } von Hand festgelegt.
azforge-map-needs =
    { $count ->
        [0] Alle Repositories automatisch zugeordnet.
        [one] 1 Repository braucht eine Kontoauswahl.
       *[other] { $count } Repositories brauchen eine Kontoauswahl.
    }
azforge-map-col-repo = Repository
azforge-map-col-host = Server
azforge-map-col-account = Konto
azforge-map-col-decided = Entschieden durch
azforge-map-choose = Auswählen...
azforge-map-no-account = Kein Konto
azforge-map-why-pin = eigene Regel
azforge-map-why-probe = hat schon funktioniert
azforge-map-why-organisation = Organisation
azforge-map-why-personal = eigenes Repository
azforge-map-why-host-default = Standardkonto
azforge-map-why-only-account = einziges Konto auf diesem Server
azforge-map-why-choose =
    { $count ->
        [one] 1 Konto kann es sehen
       *[other] { $count } Konten können es sehen
    }
azforge-map-why-none = Fügen Sie ein Konto für diesen Server hinzu
azforge-map-show-others =
    { $count ->
        [one] Das andere Repository zeigen
       *[other] Die anderen { $count } Repositories zeigen
    }
azforge-map-show-fewer = Weniger Repositories anzeigen
azforge-map-rules = Eigene Regeln
azforge-map-rules-none = Keine Regeln. Wählen Sie ein Konto für einen Eigentümer, um eine zu erstellen.
azforge-map-uses = nutzt
azforge-map-remove = Entfernen
azforge-map-how = Reihenfolge der Konten
azforge-map-step-pin = Eigene Regel
azforge-map-step-pin-body = github.com/acme/* nutzt immer ein Konto.
azforge-map-step-probe = Konto, das schon funktioniert hat
azforge-map-step-probe-body = Azlin merkt sich, welches Konto ein Repository öffnen konnte.
azforge-map-step-org = Organisation
azforge-map-step-org-body = Das Konto, dessen Organisationen oder Gruppen den Eigentümer enthalten.
azforge-map-step-default = Standardkonto
azforge-map-step-default-body = Das einzige Konto auf dem Server oder das von Ihnen markierte.
azforge-map-terminal = Git im Terminal folgt derselben Reihenfolge.
azforge-place-ask-title = Repository öffnen mit
azforge-place-ask-body = Mehrere Konten können { $repo } öffnen. Wählen Sie eines.
azforge-place-ask-use = { $login } verwenden
azforge-ap-git = Git
azforge-ap-migrate-none = Öffnen Sie zuerst ein Repository.
azforge-write-comment = Kommentieren
azforge-write-comment-placeholder = Kommentar schreiben
azforge-write-close = Schließen
azforge-write-reopen = Wieder öffnen
azforge-write-ready = Bereit zum Review
azforge-write-approve = Freigeben
azforge-write-request-changes = Änderungen anfordern
azforge-write-merge = Zusammenführen
azforge-write-squash = Squash und zusammenführen
azforge-write-checkout = Auschecken
azforge-copy-use = Offline-Kopie verwenden
azforge-copy-leave = Live-Daten verwenden
azforge-run-rerun = Alle Jobs wiederholen
azforge-run-rerun-failed = Fehlgeschlagene Jobs wiederholen
azforge-run-cancel = Lauf abbrechen

## Das Formular für ein neues Issue oder einen neuen Pull-Request
azforge-compose-heading-issue = Neues Issue
azforge-compose-heading-change = Neuer Pull-Request
azforge-compose-title = Titel
azforge-compose-title-hint = Kurze Zusammenfassung
azforge-compose-head = Quell-Branch
azforge-compose-head-hint = Zum Beispiel mein-feature
azforge-compose-base = Ziel-Branch
azforge-compose-base-hint = Zum Beispiel main
azforge-compose-body = Beschreibung
azforge-compose-body-hint = Was und warum (Markdown)
azforge-compose-create-issue = Issue erstellen
azforge-compose-create-change = Pull-Request erstellen
azforge-compose-draft-off = Entwurf: nein
azforge-compose-draft-on = Entwurf: ja
azforge-compose-cancel = Abbrechen
azforge-compose-busy = Wird erstellt ...

## Das Feld unter den Eigenschaften eines Eintrags (Labels, Zuständige, Reviewer)
azforge-edit-heading = Felder bearbeiten
azforge-edit-hint = Name des Labels oder Login
azforge-edit-add-label = Label hinzufügen
azforge-edit-remove-label = Label entfernen
azforge-edit-assign = Zuweisen
azforge-edit-unassign = Zuweisung entfernen
azforge-edit-review = Prüfung anfordern
