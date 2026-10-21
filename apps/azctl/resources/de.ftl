# AzCtls Texte. Dieselben Schlüssel wie en.ftl (src/tests/l10n_tests.rs).

## Die Seiten (Seitenleiste, Fenstertitel)
azctl-page-overview = Übersicht
azctl-page-connections = Verbindungen
azctl-page-capacity = Kapazität & Bestellungen
azctl-page-logs = Protokolle
azctl-page-disks = Festplatten
azctl-page-servers = Server & Festplatten
azctl-page-health = Zustand
azctl-page-network = Netzwerk
azctl-page-selftest = Selbsttest
azctl-page-keys = Schlüssel & Geheimnisse
azctl-page-customers = Kunden
azctl-page-releases = Releases
azctl-page-alerts = Alarme
azctl-page-local = Lokale Umgebung
azctl-page-finance = Finanzen
azctl-page-prices = Preise
azctl-page-settings = Einstellungen
azctl-page-help = Hilfe

## Die Seitenleiste
azctl-sidebar-pages = Seiten
azctl-sidebar-shown = { $page } (angezeigt)
azctl-sidebar-env = Umgebung { $env }
azctl-sidebar-env-live = Umgebung
azctl-sidebar-live = LIVE
azctl-sidebar-drives = steuert { $azctl }
azctl-sidebar-no-azctl = kein azctl
azctl-light-caption = Lokale Umgebung
azctl-light-opens = { $text }. Öffnet die Seite „Lokale Umgebung“.
azctl-light-opens-detail = { $text }: { $detail }. Öffnet die Seite „Lokale Umgebung“.
azctl-light-find-azctl = azctl suchen
azctl-light-start = Starten
azctl-light-stop = Stoppen
azctl-light-busy = Ein Start oder Stopp läuft.
azctl-light-use-local = Überall lokal
azctl-light-default = Zurück zum Standard

## Die Ampel der lokalen Umgebung (Statusleiste, Seite „Lokale Umgebung“)
azctl-light-checking = Prüfe…
azctl-light-none = Kein azctl
azctl-light-stopped = Gestoppt
azctl-light-starting = Startet…
azctl-light-stopping = Stoppt…
azctl-light-running = Läuft, { $up } von { $total } Knoten
azctl-light-degraded = { $up } von { $total } Knoten laufen
azctl-light-failed = Fehlgeschlagen
azctl-light-text-checking = Lokale Umgebung: prüfe…
azctl-light-text-none = Lokale Umgebung: kein azctl
azctl-light-text-stopped = Lokale Umgebung: gestoppt
azctl-light-text-starting = Lokale Umgebung: startet…
azctl-light-text-stopping = Lokale Umgebung: stoppt…
azctl-light-text-running = Lokale Umgebung: läuft ({ $up } von { $total } Knoten)
azctl-light-text-degraded = Lokale Umgebung: { $up } von { $total } Knoten laufen
azctl-light-text-failed = Lokale Umgebung: fehlgeschlagen
azctl-light-no-azctl-detail = Kein azctl zum Starten (Einstellungen).
azctl-light-down-one = { $name } ist aus
azctl-light-down-many = { $names } und { $last } sind aus
azctl-light-down-some = ein Prozess ist aus
azctl-service-sqld = die Steuerung (sqld)
azctl-service-lb = der Load Balancer
azctl-service-token = der Token-Server
azctl-service-proxy = der Fehler-Proxy

## Fenstertitel und Statusleiste
azctl-title = AzCtl - { $page } ({ $env })
azctl-status-live = LIVE-Umgebung
azctl-status-env = Umgebung { $env } ({ $source })
azctl-status-env-asking = Umgebung: frage azctl…
azctl-status-azctl = azctl: { $path }
azctl-status-azctl-none = azctl: nicht gefunden
azctl-status-idle = Bereit
azctl-status-running = Läuft: { $jobs }
azctl-env-source-flag = Schalter
azctl-env-source-setting = Einstellung
azctl-env-source-fallback = Standard

## Der Rahmen jeder Seite: Titelzeile, was vor den Daten steht, die Banner
azctl-frame-refresh = Aktualisieren
azctl-frame-fetched = geholt { $time } UTC, { $ago }
azctl-frame-fetched-again = { $fetched }; hole erneut…
azctl-frame-fetching = hole…
azctl-frame-no-data = keine Daten
azctl-frame-not-fetched = noch nicht geholt
azctl-frame-waiting-env = warte auf azctls Umgebung
azctl-frame-on-buttons = läuft auf Knopfdruck
azctl-frame-no-azctl = Kein azctl gefunden
azctl-frame-no-azctl-detail = { $rule }. Gesucht in: { $tried }
azctl-frame-set-path = Pfad zu azctl setzen
azctl-frame-fetching-what = Hole { $what }…
azctl-frame-fetching-bg = azctl läuft im Hintergrund.
azctl-frame-none = Keine Daten: { $what }
azctl-frame-none-why = Der Fehler oben sagt warum. Aktualisieren versucht es erneut.
azctl-frame-none-yet = Noch keine Daten: { $what }
azctl-frame-refresh-fetches = Aktualisieren holt sie.
azctl-frame-findings = { $what }: azctl hat Probleme gefunden
azctl-frame-findings-detail = Der Befehl endete mit 1; der Befund steht unten.
azctl-frame-halfway = Vor dem Abbruch erledigt:
azctl-frame-finishes = Was es abschließt: { $next }
azctl-frame-dismiss = Schließen
azctl-frame-running = Läuft: { $label } ({ $duration })
azctl-frame-running-name = { $label } läuft
azctl-frame-cancel = Abbrechen

## Was die Art eines Fehlers bedeutet, und der Hinweis darunter
azctl-err-usage = azctl hat es nicht verstanden
azctl-err-needs-confirmation = Braucht eine Bestätigung
azctl-err-no-environment = Keine Dev-Umgebung
azctl-err-not-configured = Nicht eingerichtet
azctl-err-not-found = Nicht gefunden
azctl-err-refused = Abgelehnt
azctl-err-unreachable = Nicht erreichbar
azctl-err-denied = Verweigert
azctl-err-failed = Fehlgeschlagen
azctl-hint-usage = azctl kennt die Argumente nicht: ist es älter als AzCtl? (Einstellungen)
azctl-hint-needs-confirmation = Erst planen, dann bestätigen.
azctl-hint-no-environment = Die lokale Umgebung ist gestoppt: Starten in der Seitenleiste, oder eine andere Umgebung wählen (Einstellungen).
azctl-hint-not-configured = Etwas, das azctl braucht, ist nicht eingerichtet; die Meldung sagt was.
azctl-hint-not-found = Gibt es nicht; den Namen prüfen.
azctl-hint-refused = azctl hat die Aktion zurückgehalten; die Meldung sagt warum.
azctl-hint-unreachable = Turso, ein Knoten oder ein Anbieter hat nicht geantwortet (Netzwerk).
azctl-hint-denied = Turso oder ein Anbieter hat die Zugangsdaten abgelehnt (Schlüssel & Geheimnisse).
azctl-hint-failed = azctl ist fehlgeschlagen; die Meldung sagt warum.

## Die Bestätigung eines Plans
azctl-confirm-cancel = Abbrechen
azctl-confirm-confirm = Bestätigen
azctl-confirm-title = { $label } - Plan
azctl-confirm-live-title = LIVE: { $summary }
azctl-confirm-live = Läuft gegen die LIVE-Umgebung.
azctl-confirm-costs = Kostet Geld.
azctl-confirm-destructive = Lässt sich nicht rückgängig machen.
azctl-confirm-before = Vor dem Bestätigen: { $warning }
azctl-confirm-steps = Was passiert:
azctl-confirm-command = azctl { $args } --yes (Umgebung { $env })
azctl-confirm-warn-costs = kostet Geld
azctl-confirm-warn-destructive = lässt sich nicht rückgängig machen
azctl-confirm-warn-live = läuft gegen die LIVE-Umgebung
azctl-confirm-warn-one = Das { $what }.
azctl-confirm-warn-many = Das { $rest } und { $last }.

## Das Ergebnis einer Aktion
azctl-outcome-done = Erledigt: { $summary }
azctl-outcome-not-done = Nicht erledigt: { $summary }
azctl-outcome-failed = { $label } fehlgeschlagen
azctl-outcome-form = Formular prüfen

## Wörter
azctl-word-yes = ja
azctl-word-no = nein
azctl-word-none = keine
azctl-word-ok = ok
azctl-word-fail = Fehler
azctl-word-failed = FEHLER
azctl-word-up = läuft
azctl-word-down = AUS
azctl-word-never = nie
azctl-word-just-now = gerade eben
azctl-word-ago = vor { $duration }
azctl-word-not-found = nicht gefunden
azctl-word-unknown = unbekannt
azctl-word-all-ok = alles ok
azctl-word-problems = Probleme
azctl-word-passed = bestanden
azctl-word-pending = ausstehend
azctl-word-missing = fehlt
azctl-word-fetching = wird geholt
azctl-word-on = an
azctl-word-off = aus
azctl-word-toggle-name = { $label }: { $state }

## Die Hinweise der Statusleiste
azctl-notice-no-azctl = Kein azctl ({ $rule }): --azctl übergeben, AZCTL_BIN setzen oder azctl bauen
azctl-notice-form = Formular prüfen: { $why }
azctl-notice-not-done = Nicht erledigt: { $label }
azctl-notice-cancelled = Abgebrochen: { $label }
azctl-notice-copied = Kopiert: { $what }
azctl-notice-azctl = azctl: { $found } ({ $rule })
azctl-notice-trace-id = Erst eine Anfrage-ID (n1-4711) eingeben.
azctl-notice-pick-disk = Erst eine Festplatte in der Tabelle wählen oder einen Knoten eingeben.
azctl-notice-drive-id = Erst eine Laufwerks-ID (d_…) eingeben.
azctl-outcome-halfway = Vor dem Abbruch erledigt: { $step }

## Wie das azctl-Programm gefunden wurde
azctl-rule-flag = der Schalter --azctl
azctl-rule-env-var = die Variable AZCTL_BIN
azctl-rule-setting = der Pfad aus den Einstellungen
azctl-rule-beside = neben AzCtl
azctl-rule-path = azctl auf dem PATH
azctl-rule-repo = der Build des Repositories (iso/target)
azctl-rule-none = nicht gefunden: AzCtl hat neben sich, auf dem PATH und im Build des Repositories gesucht

## Die Zelle einer Prüfung (Netzwerk, Übersicht)
azctl-probe-status = { $status } in { $ms }
azctl-probe-ok = ok in { $ms }
azctl-probe-failed = FEHLER: { $error }

## Die Unterseiten von Kunden, Finanzen und Preise (Seitenleiste)
azctl-customers-reports = Meldungen
azctl-customers-incidents = Vorfälle
azctl-customers-links = Links
azctl-customers-payments = Zahlungen
azctl-customers-authority = Behörden
azctl-customers-cash = Bargeld per Post
azctl-customers-vouchers = Gutscheine
azctl-customers-bans = Sperren
azctl-finance-overview = Übersicht
azctl-finance-returns = Erklärungen
azctl-finance-evidence = Nachweise
azctl-finance-projection = Prognose
azctl-finance-costs = Kosten & Anlagen
azctl-finance-books = Bücher
azctl-finance-abroad = Ausland
azctl-prices-ladder = Preisleiter
azctl-prices-compute = Berechnen
azctl-prices-changes = Änderungen

## Übersicht
azctl-overview-status = Status
azctl-overview-control = Steuerung { $url }
azctl-overview-open-pages = Offene Alarmrufe
azctl-overview-open-pages-tip = Was der Wächter gerufen hat und noch niemand gelöst hat.
azctl-overview-col-kind = Art
azctl-overview-col-message = Meldung
azctl-overview-col-since = Seit
azctl-overview-no-blocks = Noch keine Blöcke.
azctl-overview-no-blocks-tip = Server unter „Kapazität & Bestellungen“ bestellen, oder die lokale Umgebung mit der Ampel in der Seitenleiste starten.
azctl-overview-order = Server bestellen
azctl-overview-block = Block { $name }
azctl-overview-block-tip = Ein Block ist eine Gruppe von Knoten hinter einem S3-Endpunkt, erasure-codiert k+m. Der Balken ist seine Füllung gegen das Ziel; die Striche markieren 40, 50 und 85 %.
azctl-overview-healthy = gesund
azctl-overview-degraded = eingeschränkt
azctl-overview-cannot-serve = KANN NICHT BEDIENEN
azctl-overview-not-ready = nicht bereit
azctl-overview-endpoint = Endpunkt
azctl-overview-layout = Layout
azctl-overview-fill = Füllung
azctl-overview-fill-value = { $fill } des Ziels ({ $used } von { $total } roh)
azctl-overview-fill-of = Füllung von { $block }
azctl-overview-page = ALARMRUF: { $page }
azctl-overview-col-node = Knoten
azctl-overview-col-slot = Slot
azctl-overview-col-state = Zustand
azctl-overview-col-role = Rolle
azctl-overview-col-term = Term
azctl-overview-col-applied = Angewandt
azctl-overview-col-release = Release
azctl-overview-col-seen = Gesehen
azctl-overview-col-disk = Platte
azctl-overview-col-repair = Reparatur
azctl-overview-repair = { $pieces } Teile, { $left } übrig, ETA { $eta }
azctl-overview-failed-disks = DEFEKT { $disks }
azctl-overview-live = Live-Zahlen
azctl-overview-live-tip = Fragt jeden Knoten des Blocks nach seinen Zählern: Laufzeit, Objekte, gespeicherte und Müll-Bytes, Anfragen, Fehler, S3-Verbindungen.
azctl-overview-col-uptime = Laufzeit
azctl-overview-col-objects = Objekte
azctl-overview-col-stored = Gespeichert
azctl-overview-col-garbage = Müll
azctl-overview-col-requests = Anfragen
azctl-overview-col-errors = Fehler
azctl-overview-col-s3 = S3
azctl-overview-col-control = Steuerung aktuell
azctl-overview-no-answer = keine Antwort
azctl-overview-no-firewall = keine Firewall
azctl-overview-no-firewall-count = { $count } ohne Firewall
azctl-overview-placement = Platzierung
azctl-overview-placement-tip = Die Knoten jedes Blocks nach Rechenzentrum. Eine Warnung nennt einen Block, der den Ausfall eines Rechenzentrums nicht überstehen würde.
azctl-overview-placement-old = Dieses azctl kennt `block placement` noch nicht.
azctl-overview-placement-failed = block placement fehlgeschlagen: { $message }
azctl-overview-placement-ok = jeder Block übersteht ein ausgefallenes Rechenzentrum
azctl-overview-placement-warnings = { $count ->
    [one] 1 Warnung
   *[other] { $count } Warnungen
    }
azctl-overview-not-known = unbekannt
azctl-overview-col-block = Block
azctl-overview-col-datacenter = Rechenzentrum
azctl-overview-col-site = Standort
azctl-overview-col-location = Ort
azctl-placement-unknown-block = { $block }: Platzierung unbekannt
azctl-placement-unknown-node = { $block }: das Rechenzentrum von { $node } ist unbekannt
azctl-placement-cannot-survive = { $block } übersteht den Ausfall von { $dc } nicht: { $held } seiner { $pieces } Teile liegen dort, es darf { $m } verlieren

## Zustand
azctl-health-check = Ist alles in Ordnung?
azctl-health-check-tip = Ein Klick prüft jeden Server: eine Stichprobe von Chunks wird dort gelesen und geprüft, wo sie liegt, dazu die Redundanz jeder Placement Group, die Konfiguration, SMART, die Map-Epochen und die externe Kopie. Es liest von jeder Platte, darum läuft es nur auf Anfrage.
azctl-health-check-slot = Prüfung
azctl-health-run = Prüfen
azctl-health-run-tip = Führt `azctl check` auf jedem Server aus. Keine Daten verlassen die Server.
azctl-health-running = Eine Prüfung läuft.
azctl-health-checking = Prüfe: jeder Server liest seine Stichprobe und meldet seine Placement Groups…
azctl-health-checked = { $chunks } Chunks geprüft auf { $servers ->
    [one] 1 Server
   *[other] { $servers } Servern
    }, Map-Epoche { $epoch }.
azctl-health-green = Alles in Ordnung
azctl-health-amber = Läuft, mit etwas im Blick zu behalten
azctl-health-red = Braucht dich jetzt
azctl-health-groups = Placement Groups
azctl-health-groups-tip = Eine Placement Group verteilt ihre Chunks über 6 Platten. Mit 5 oder 4 Shards liest sie noch; unter 4 sind Daten verloren. „Bei 4 von 6 seit“ ist die älteste gefährdete Gruppe.
azctl-health-groups-whole = { $whole } von { $total } Placement Groups bei 6 von 6
azctl-health-6-of-6 = 6 von 6
azctl-health-5-of-6 = 5 von 6
azctl-health-4-of-6 = 4 von 6
azctl-health-below-4 = Unter 4
azctl-health-lost = Hier verlorene Chunks
azctl-health-at-risk-since = Bei 4 von 6 seit
azctl-health-disks = Festplatten
azctl-health-disks-tip = Die verdächtigen Platten zuerst: defekt, fehlend, in Verdichtung, Scrub-Befunde, SMART-Warnungen, Gruppen, die auf sie neu aufgebaut werden. Verdichten legt die lebenden Daten einer Platte beiseite und liest sie solange über die Parität; Tiefen-Scrub liest jeden Shard.
azctl-health-fine = { $fine } von { $total } in Ordnung
azctl-health-col-disk = Platte
azctl-health-col-state = Zustand
azctl-health-col-scrub = Scrub
azctl-health-col-findings = Befunde
azctl-health-col-smart = SMART
azctl-health-compacting = Verdichtung: { $percent } % - vorübergehend über Parität gelesen
azctl-health-last-compaction = Letzte Verdichtung: { $status }
azctl-health-days-ago = vor { $n } Tagen
azctl-health-hours-ago = vor { $n } h
azctl-health-minutes-ago = vor { $n } min
azctl-health-deep = tief { $ago }
azctl-health-deep-running = tief { $ago }, läuft { $percent } %
azctl-health-findings = { $findings } Befunde, { $rebuilding } Gruppen im Aufbau
azctl-health-smart = { $state }: { $pending } ausstehend, { $reallocated } neu zugewiesen, { $errors } E/A-Fehler
azctl-health-abort = Abbrechen
azctl-health-abort-tip = Beendet die Verdichtung; die Platte bedient sofort wieder.
azctl-health-compact = Verdichten
azctl-health-compact-tip = Plant `disk compact`: die lebenden Daten der Platte wandern beiseite und werden solange über die Parität gelesen. Bestätigen startet es.
azctl-health-scrub = Tiefen-Scrub
azctl-health-scrub-tip = Liest jeden Shard der Platte und meldet, was nicht stimmt. Startet sofort.
azctl-health-repair = Reparatur & Ausgleich
azctl-health-repair-tip = Was der Speicher kopiert oder neu aufbaut, nach Priorität. Home und Backfill sind der Ausgleich nach einer Map-Änderung: Shards von Ersatzplatten gehen heim, verschobene Positionen ziehen um.
azctl-health-repair-slot = Reparaturstatus
azctl-health-settled = ruhig
azctl-health-paused = pausiert
azctl-health-working = arbeitet
azctl-health-to-copy = Zu kopieren oder aufzubauen
azctl-health-rate = Rate
azctl-health-done-in = Fertig in
azctl-health-paused-on = Pausiert auf
azctl-health-col-priority = Priorität
azctl-health-col-waiting = Wartend
azctl-health-groups-waiting = { $n } Gruppen
azctl-health-no-answer = { $node }: keine Antwort ({ $error })
azctl-health-repair-now = Jetzt reparieren
azctl-health-repair-now-tip = Jeder Server arbeitet seinen Rückstand mit voller Geschwindigkeit ab.
azctl-health-pause = 4 h pausieren
azctl-health-pause-tip = Jeder Server pausiert seine Reparaturen vier Stunden lang und macht dann von selbst weiter.
azctl-health-resume = Fortsetzen
