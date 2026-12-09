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
