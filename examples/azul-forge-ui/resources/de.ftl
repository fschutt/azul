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
azforge-page-opened-issue = { $author } hat dieses Issue { $when } geöffnet - { $count -> [one] 1 Kommentar *[other] { $count } Kommentare }
azforge-page-wants = { $author } möchte { $count -> [one] 1 Commit *[other] { $count } Commits } von { $head } in { $base } zusammenführen
azforge-page-wants-plain = { $author } möchte Änderungen von { $head } in { $base } zusammenführen
azforge-page-merged = { $author } hat { $count -> [one] 1 Commit *[other] { $count } Commits } von { $head } in { $base } zusammengeführt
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
azforge-merge-approved = { $count -> [one] 1 Genehmigung *[other] { $count } Genehmigungen }
azforge-merge-required-met = Verlangt: { $required }. Erfüllt.
azforge-merge-required-short = Verlangt: { $required }. Noch nicht erfüllt.
azforge-merge-none-yet = Noch keine Genehmigung.
azforge-merge-review-needed = Eine Prüfung fehlt
azforge-merge-changes = Änderungen wurden verlangt
azforge-merge-changes-sub = { $count -> [one] 1 Prüfer verlangt Änderungen. *[other] { $count } Prüfer verlangen Änderungen. }
azforge-merge-checks-none = Keine Prüfläufe
azforge-merge-checks-none-sub = Für diesen Commit lief keine Prüfung.
azforge-merge-checks-failed = Prüfläufe sind fehlgeschlagen
azforge-merge-checks-failed-sub = { $failed } von { $total } Prüfläufen sind fehlgeschlagen.
azforge-merge-checks-running = Prüfläufe laufen
azforge-merge-checks-running-sub = { $done } von { $total } sind fertig.
azforge-merge-checks-ok = Alle Prüfläufe waren erfolgreich
azforge-merge-checks-ok-sub = { $count -> [one] 1 erfolgreicher Prüflauf *[other] { $count } erfolgreiche Prüfläufe }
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
