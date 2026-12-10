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
azforge-strip-sign-in-for-more = Melde dich an für mehr.
azforge-strip-offline = Offline-Kopie aus diesem Repository (refs/azlin). Zuletzt von { $host } am { $date } übernommen.
azforge-strip-offline-never = Offline-Kopie aus diesem Repository (refs/azlin). Noch nie von { $host } übernommen.
azforge-strip-attention = Die Anmeldung von { $login } bei { $host } braucht deine Aufmerksamkeit.
azforge-strip-limited = Das Anfragelimit von { $host } ist erreicht.
azforge-strip-limited-reset =
    { $minutes ->
        [one] Das Anfragelimit von { $host } ist erreicht. Es wird in 1 Minute zurückgesetzt.
       *[other] Das Anfragelimit von { $host } ist erreicht. Es wird in { $minutes } Minuten zurückgesetzt.
    }
azforge-strip-unreachable = { $host } ist nicht erreichbar.
azforge-strip-unreachable-since = { $host } ist nicht erreichbar. Gezeigt wird, was { $when } geladen wurde.

## Was schiefging
azforge-error-transport = Der Server ist nicht erreichbar. Prüfe die Netzwerkverbindung.
azforge-error-unauthorized = Die Anmeldung wurde abgelehnt. Melde dich neu an.
azforge-error-sso-required = Die Organisation muss diese Anmeldung zuerst freigeben. Öffne die Einstellungen der Organisation.
azforge-error-rate-limited = Das Anfragelimit ist erreicht. Versuche es später noch einmal.
azforge-error-forbidden = Diese Anmeldung darf das nicht. Ihr fehlt eine Berechtigung.
azforge-error-not-found = Nicht gefunden, oder für dieses Konto nicht sichtbar.
azforge-error-status = Der Server hat mit einem Fehler geantwortet. Versuche es später noch einmal.
azforge-error-parse = Der Server hat eine Antwort geschickt, die nicht gelesen werden konnte.
azforge-error-limit = Eine Grenze wurde erreicht. Ein Teil der Daten fehlt.
azforge-error-door-unavailable = Das Kommandozeilenprogramm konnte nicht gestartet werden.
azforge-error-door-not-installed = Das Kommandozeilenprogramm ist nicht installiert.
azforge-error-door-too-old = Das Kommandozeilenprogramm ist zu alt. Aktualisiere es.
azforge-error-door-not-signed-in = Das Kommandozeilenprogramm ist nicht angemeldet. Melde dich dort zuerst an.
azforge-error-door-wrong-account = Das Kommandozeilenprogramm ist mit einem anderen Konto angemeldet.
azforge-error-door-login-rejected = Die Anmeldung des Kommandozeilenprogramms wurde abgelehnt. Melde dich dort neu an.
azforge-error-door-wanted-input = Das Kommandozeilenprogramm wollte eine Eingabe. Starte es einmal von Hand.
azforge-error-door-failed = Das Kommandozeilenprogramm ist fehlgeschlagen.
azforge-error-keyring = Der Schlüsselbund des Systems hat die Anmeldung nicht herausgegeben. Entsperre ihn und versuche es noch einmal.
azforge-error-store = Die Kontodatei konnte nicht gelesen oder geschrieben werden.
azforge-error-cancelled = Abgebrochen.

## Der Code-Reiter
azforge-retry = Noch einmal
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
azforge-code-open-commits = Commits zeigen
azforge-code-up = Zum Ordner darüber
azforge-code-empty-folder = Dieser Ordner ist leer.
azforge-code-about = Info
azforge-code-no-description = Keine Beschreibung.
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
azforge-code-no-releases = Noch keine Releases.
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
azforge-items-none-issues = Keine passenden Issues.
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
azforge-page-no-description = Keine Beschreibung angegeben.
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
azforge-event-changes = { $author } hat { $when } Änderungen verlangt
azforge-event-dismissed = Die Prüfung von { $author } wurde { $when } verworfen
azforge-event-merged = { $author } hat dies { $when } zusammengeführt
azforge-event-closed = { $when } geschlossen
azforge-field-reviewers = Prüfer
azforge-field-assignees = Zugewiesen
azforge-field-labels = Labels
azforge-field-milestone = Meilenstein
azforge-field-none = Keine
azforge-review-approved = genehmigt
azforge-review-changes = verlangt Änderungen
azforge-review-dismissed = verworfen
azforge-review-commented = kommentiert
azforge-review-requested = zur Prüfung gebeten
azforge-merge-approved =
    { $count ->
        [one] 1 Genehmigung
       *[other] { $count } Genehmigungen
    }
azforge-merge-required-met = Verlangt: { $required }. Erfüllt.
azforge-merge-required-short = Verlangt: { $required }. Noch nicht erfüllt.
azforge-merge-none-yet = Noch keine Genehmigung.
azforge-merge-review-needed = Eine Prüfung fehlt
azforge-merge-changes = Änderungen wurden verlangt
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
azforge-merge-draft-sub = Zum Zusammenführen muss er zur Prüfung freigegeben werden.
azforge-merge-conflicts = Dieser Zweig hat Konflikte mit { $base }
azforge-merge-conflicts-sub = Löse sie vor dem Zusammenführen.
azforge-merge-behind = Dieser Zweig ist hinter { $base } zurück
azforge-merge-behind-sub = Aktualisiere ihn vor dem Zusammenführen.
azforge-merge-unknown = Der Stand der Zusammenführung ist noch nicht bekannt
azforge-merge-unknown-sub = Schau gleich noch einmal nach.
azforge-merge-clean = Dieser Zweig hat keine Konflikte mit { $base }
azforge-merge-clean-sub = Das Zusammenführen geht automatisch.

## Der Abschnitt Konten
azforge-acct-title = Konten
azforge-acct-intro = Melde dich an den Orten an, an denen dein Code liegt. Deine Apps teilen sich diese Konten. Tokens liegen im Schlüsselbund des Systems, nie in einer Datei.
azforge-acct-none = Noch kein Konto. Füge eines hinzu, um private Repositories zu sehen und zu schreiben.
azforge-acct-add = Konto hinzufügen
azforge-acct-sign-out = Abmelden
azforge-acct-sign-in-again = Erneut anmelden
azforge-acct-how-browser = Anmeldung im Browser
azforge-acct-how-device = Anmeldung mit einem Gerätecode
azforge-acct-how-token = Token, den du eingefügt hast
azforge-acct-how-gh = Mit der gh-CLI angemeldet. Hier wird kein Token gespeichert.
azforge-acct-how-glab = Mit der glab-CLI angemeldet. Hier wird kein Token gespeichert.
azforge-acct-works = Funktioniert
azforge-acct-works-renews = Funktioniert, erneuert sich selbst
azforge-acct-expires =
    { $count ->
        [one] Läuft in 1 Tag ab
       *[other] Läuft in { $count } Tagen ab
    }
azforge-acct-expired = Der Token ist abgelaufen
azforge-acct-rejected = Abgelehnt: melde dich erneut an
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
azforge-acct-scopes-cli = Berechtigungen: wie { $tool } sie hält
azforge-acct-scopes-token = Berechtigungen: vom Token selbst bestimmt
azforge-acct-reach = Erreicht den Server über: { $doors }
azforge-acct-reach-sign-in = Erreicht den Server: hier anmelden, um es zu nutzen
azforge-acct-then = { ", dann " }
azforge-acct-door-token = Token
azforge-acct-door-gh = gh-CLI
azforge-acct-door-glab = glab-CLI
azforge-acct-door-read-only = nur lesen
azforge-acct-helper-title = Git im Terminal und für go get
azforge-acct-helper-what = git push, git pull und go get privater Module nutzen diese Konten über den Azlin-Zugangshelfer.
azforge-acct-helper-phone = Nur am Desktop. Dieses Gerät hat kein git-Programm, und die CLIs gh und glab gibt es hier nicht.
azforge-acct-helper-all = Eingerichtet für { $hosts }.
azforge-acct-helper-none = Noch nicht eingerichtet für { $hosts }.
azforge-acct-helper-no-accounts = Noch kein Konto. Füge eines hinzu, dann kannst du git für seinen Server einrichten.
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
azforge-add-found = Gefunden: { $tool } ist als { $login } angemeldet ({ $host })
azforge-add-found-sub = Azlin fragt { $tool }, wenn es den Token braucht. Es wird keine Kopie gespeichert.
azforge-add-use = Verwenden
azforge-add-browser-later = Die Anmeldung im Browser ist noch nicht eingerichtet. Nimm vorerst einen Token.
azforge-add-host = Server
azforge-add-host-hint = git.firma.example
azforge-add-token = Token
azforge-add-token-hint = Token hier einfügen
azforge-add-keyring = Der Token liegt im Schlüsselbund des Systems. Er wird nie in eine Datei geschrieben.
azforge-add-what-github = Gib dem Token Lesezugriff auf die Repositories, Issues, Pull-Requests und Actions, die du sehen willst. Schreibzugriff nur, um zu kommentieren oder zusammenzuführen.
azforge-add-what-gitlab = Gib dem Token die Berechtigungen read_api und read_repository. write_repository nur zum Hochladen.
azforge-add-submit = Konto hinzufügen
azforge-add-cancel = Abbrechen
azforge-add-close = Fertig
azforge-add-checking = Der Token wird bei { $host } geprüft ...
azforge-add-done = Angemeldet
azforge-add-done-sub = { $host }. Funktioniert. Der Token liegt im Schlüsselbund des Systems.
azforge-add-orgs-found = Gefundene Organisationen
azforge-add-groups-found = Gefundene Gruppen
azforge-add-clones-title = Deine Repositories auf diesem Computer
azforge-add-clones = { $matched } von { $total } Klonen passten über ihre Remote-URL zu diesem Konto.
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
azforge-run-action-required = Braucht dich
azforge-run-queued = Wartet
azforge-run-running = Läuft
azforge-run-skipped = Übersprungen
azforge-run-cancelled = Abgebrochen
azforge-log-none = Es ist kein Job gewählt.
azforge-log-expired = Der Server hält das Protokoll dieses Jobs nicht mehr vor.
azforge-log-cut = Das Protokoll ist länger als das, was hier steht. Der Rest fehlt.

## Die Reiter eines Pull-Requests
azforge-pr-tab-conversation = Unterhaltung
azforge-pr-tab-commits = Commits
azforge-pr-tab-checks = Prüfungen
azforge-pr-tab-files = Geänderte Dateien
azforge-commits-by = { $author } hat { $when } committet
azforge-commits-none = Diese Änderung hat keine Commits.
azforge-commits-cut = Nur die ersten Commits werden gezeigt.
azforge-checks-none = Auf dem letzten Commit lief keine Prüfung.
azforge-files-none = Keine Datei geändert.
azforge-files-summary =
    { $count ->
        [one] 1 Datei
       *[other] { $count } Dateien
    }  +{ $add } -{ $del }
azforge-files-viewed = Angesehen
azforge-files-renamed = { $from } nach { $to }
azforge-files-no-diff = Für diese Datei wird kein Diff gezeigt. Sie ist vielleicht binär oder zu groß.
azforge-files-diff-cut = Der Diff dieser Datei ist länger als das, was hier steht. Der Rest fehlt.
azforge-files-cut = Nur die ersten { $count } Dateien werden gezeigt.
azforge-thread-outdated = Veraltet: der Code, um den es geht, hat sich geändert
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
azforge-migrate-title = { $repo } ins Repository holen
azforge-migrate-intro = Azlin kopiert, was die Plattform außerhalb von Git aufbewahrt: Issues, Pull-Requests, Kommentare, Reviews und Labels. Es schreibt sie als Refs in dieses Repository. Du kannst sie offline lesen, und sie wandern mit dem Repository zu jedem Host.
azforge-migrate-step-source = Quelle
azforge-migrate-step-check = Prüfen
azforge-migrate-step-copy = Kopieren
azforge-migrate-step-cutover = Umziehen
azforge-migrate-source-title = Woher die Kopie kommt
azforge-migrate-from = Von { $host }/{ $repo } als { $login }.
azforge-migrate-source-note = Azlin liest nur von der Plattform. Dort ändert sich nichts.
azforge-migrate-check-go = Prüfen, was kopiert wird
azforge-migrate-dry-title = Probelauf: was kopiert wird (es wurde nichts geschrieben)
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
azforge-migrate-threads-note = werden beim Kopieren gezählt, mit ihren Zeilenankern
azforge-migrate-reactions-note = nur Zahlen, nicht wer reagiert hat
azforge-migrate-labels-note = die, die die Einträge benutzen
azforge-migrate-people-note = wer einen Eintrag geschrieben hat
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
azforge-migrate-total = Etwa { $requests } Anfragen, { $time }. Etwa { $size } von der Plattform gelesen.
azforge-migrate-over-quota = Das sind mehr als die { $left } Anfragen, die in dieser Stunde bleiben. Die Kopie wartet auf die nächste Stunde und macht dann weiter.
azforge-migrate-cut-pages = Die Listen waren länger als die Seiten, die der Probelauf liest. Die Zahlen sind eine Untergrenze.
azforge-migrate-minutes = { $count } Min.
azforge-migrate-hours = { $count } Std.
azforge-migrate-how = So läuft es
azforge-migrate-rule-repeat = Die Kopie lässt sich gefahrlos wiederholen: Sie fügt Neues hinzu und ändert, was bearbeitet wurde.
azforge-migrate-rule-numbers = Nummern bleiben: #412 bleibt #412.
azforge-migrate-rule-people = Personen behalten die Namen der Plattform: Login und Anzeigename, nie eine E-Mail.
azforge-migrate-rule-links = Release-Dateien und hochgeladene Dateien bleiben Links auf { $host }.
azforge-migrate-rule-reactions = Reaktionen bleiben als Zahlen erhalten.
azforge-migrate-start = Kopieren starten
azforge-migrate-copy-title = Kopie
azforge-migrate-copy-none = Es wurde noch nichts kopiert.
azforge-migrate-copy-done = Die Kopie ist fertig
azforge-migrate-copy-stopped = Die Kopie hat angehalten
azforge-migrate-copy-counts = { $items } Einträge gelesen, { $created } neue Datensätze.
azforge-migrate-copy-written = { $files } Dateien geschrieben, { $people } Personen gespeichert.
azforge-migrate-copy-saved = Gespeichert { $when }.
azforge-migrate-copy-goes-on = Starte die Kopie erneut, um dort weiterzumachen, wo sie angehalten hat.
azforge-migrate-failed =
    { $count ->
        [one] 1 Eintrag konnte nicht kopiert werden
       *[other] { $count } Einträge konnten nicht kopiert werden
    }
azforge-migrate-failed-more = ... und { $count } weitere.
azforge-migrate-again = Erneut kopieren
azforge-migrate-cutover-go = Umziehen
azforge-migrate-store-failed = Das Repository hat die Kopie nicht angenommen. Was die Plattform gesagt hat, ist nicht verloren. Versuche es noch einmal.
azforge-migrate-cut-title = Nach der Kopie
azforge-migrate-cut-lists = Die Repository-Seite und die Listen lesen die Refs des Klons. Die Quellenzeile sagt es:
azforge-migrate-cut-push = Schiebe die Refs zu jedem Remote mit: git push origin 'refs/azlin/*:refs/azlin/*'
azforge-migrate-cut-keep = Du kannst erneut kopieren, bis du die Plattform verlässt. Dann hörst du auf. Sonst ändert sich nichts.
azforge-map-title = Git: welches Konto für welches Repository
azforge-map-summary = { $total } Repositories in deinen Arbeitsordnern gefunden: { $matched } nach Organisation zugeordnet, { $pinned } von dir festgelegt.
azforge-map-needs =
    { $count ->
        [0] Nichts braucht eine Wahl. Pro Repository ist nichts einzurichten.
        [one] 1 braucht eine Wahl. Pro Repository ist nichts einzurichten.
       *[other] { $count } brauchen eine Wahl. Pro Repository ist nichts einzurichten.
    }
azforge-map-col-repo = Repository
azforge-map-col-host = Host
azforge-map-col-account = Konto
azforge-map-col-decided = Entschieden durch
azforge-map-choose = Auswählen...
azforge-map-no-account = Kein Konto
azforge-map-why-pin = deine Regel
azforge-map-why-probe = hat schon funktioniert
azforge-map-why-organisation = Organisation
azforge-map-why-personal = eigenes Repository
azforge-map-why-host-default = Standard des Hosts
azforge-map-why-only-account = das einzige Konto auf diesem Host
azforge-map-why-choose =
    { $count ->
        [one] 1 Konto kann es sehen
       *[other] { $count } Konten können es sehen
    }
azforge-map-why-none = füge ein Konto für diesen Host hinzu
azforge-map-show-others =
    { $count ->
        [one] Das andere Repository zeigen
       *[other] Die anderen { $count } Repositories zeigen
    }
azforge-map-show-fewer = Weniger Repositories zeigen
azforge-map-rules = Deine Regeln
azforge-map-rules-none = Du hast keine Regeln gemacht. Eine Regel entsteht, wenn du für einen Eigentümer ein Konto auswählst.
azforge-map-uses = nutzt
azforge-map-remove = Entfernen
azforge-map-how = So wählt Azlin ein Konto
azforge-map-step-pin = Eine Regel von dir
azforge-map-step-pin-body = github.com/acme/* nutzt immer ein Konto.
azforge-map-step-probe = Ein Konto, das schon funktioniert hat
azforge-map-step-probe-body = Einmal probiert, gemerkt. Ein 404 bei einem privaten Repository heißt „falsches Konto“, nicht „weg“.
azforge-map-step-org = Die Organisation
azforge-map-step-org-body = Das Konto, dessen Organisationen oder Gruppen den Eigentümer enthalten.
azforge-map-step-default = Der Standard des Hosts
azforge-map-step-default-body = Das einzige Konto auf dem Host oder das, das du markiert hast.
azforge-map-terminal = Git im Terminal stellt dieselbe Frage, mit dem Pfad der URL.
azforge-place-ask-title = Mit welchem Konto soll dieses Repository geöffnet werden?
azforge-place-ask-body = Mehrere deiner Konten passen zu { $repo }. Wähle eines. Auf der Git-Seite kannst du daraus eine Regel machen.
azforge-place-ask-use = { $login } verwenden
azforge-ap-git = Git
azforge-ap-migrate-none = Öffne zuerst ein Repository. Von dort werden seine Issues und Pull Requests übernommen.
azforge-write-comment = Kommentieren
azforge-write-comment-placeholder = Schreiben Sie einen Kommentar
azforge-write-close = Schließen
azforge-write-reopen = Wieder öffnen
azforge-write-ready = Bereit zum Review
azforge-write-approve = Freigeben
azforge-write-request-changes = Änderungen anfordern
azforge-write-merge = Zusammenführen
azforge-write-squash = Squash und zusammenführen
azforge-write-checkout = Auschecken
azforge-copy-use = Die Kopie in diesem Repository lesen
azforge-copy-leave = Vom Anbieter lesen
azforge-run-rerun = Alle Jobs erneut ausführen
azforge-run-rerun-failed = Fehlgeschlagene Jobs erneut ausführen
azforge-run-cancel = Lauf abbrechen

## Das Formular für ein neues Issue oder einen neuen Pull-Request
azforge-compose-heading-issue = Neues Issue
azforge-compose-heading-change = Neuer Pull-Request
azforge-compose-title = Titel
azforge-compose-title-hint = Eine kurze Zusammenfassung
azforge-compose-head = Branch mit den Änderungen
azforge-compose-head-hint = Zum Beispiel mein-feature
azforge-compose-base = Branch, in den er geht
azforge-compose-base-hint = Zum Beispiel main
azforge-compose-body = Beschreibung
azforge-compose-body-hint = Was und warum (Markdown)
azforge-compose-create-issue = Issue erstellen
azforge-compose-create-change = Pull-Request erstellen
azforge-compose-draft-off = Als Entwurf: nein
azforge-compose-draft-on = Als Entwurf: ja
azforge-compose-cancel = Abbrechen
azforge-compose-busy = Wird erstellt ...

## Das Feld unter den Eigenschaften eines Eintrags (Labels, Zuständige, Reviewer)
azforge-edit-heading = Eigenschaften ändern
azforge-edit-hint = Name des Labels oder Login
azforge-edit-add-label = Label hinzufügen
azforge-edit-remove-label = Label entfernen
azforge-edit-assign = Zuweisen
azforge-edit-unassign = Zuweisung entfernen
azforge-edit-review = Review anfordern
