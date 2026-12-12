# Die Wörter des AzReview-Begleiters, Deutsch. Jeder Schlüssel steht auch in en.ftl (l10n_test.rs prüft das).
# Ein { $name } füllt der Bildschirm aus. Eine Zeile je Schlüssel.

app-name = AzReview-Begleiter

# ---- navigation
nav-back = Zurück
nav-close = Schließen
nav-settings = Einstellungen
tab-remote = Fernbedienung
tab-files = Dateien
tab-buttons = Tasten
tabs-name = Bildschirme

# ---- the connection
conn-connected = Verbunden
conn-searching = Suche läuft
conn-lost = Verbindung verloren
conn-offline = Nicht verbunden
conn-latency = { $ms } ms

# ---- pairing (screen A)
pair-title = Mit AzReview verbinden
pair-intro = Die Fernbedienung für AzReview auf dem Mac. Einmal koppeln: In AzReview "Telefon koppeln" wählen, den Kopplungscode kopieren und hier einfügen.
pair-permission-ios = Das iPhone fragt, ob die App Geräte im lokalen Netzwerk finden darf. Auf Erlauben tippen. Ohne das sieht die App den Mac nicht.
pair-permission-android = Telefon und Mac im selben WLAN halten.
pair-find = Meinen Mac suchen
pair-paste = Kopplungscode einfügen
pair-scan = QR-Code scannen
pair-cable = Telefon und Mac müssen im selben WLAN sein.
pair-searching-title = Suche nach AzReview
pair-searching-body = AzReview muss auf dem Mac geöffnet sein, und Telefon und Mac müssen im selben WLAN sein.
pair-attempt = Versuch { $n }
pair-cancel = Abbrechen
pair-found-title = { $mac } gefunden
pair-found-body = Prüfen, ob AzReview auf dem Mac dieselbe Zahl zeigt, und sie dort bestätigen.
pair-code-label = Kopplungscode
pair-waiting = Warte auf Bestätigung am Mac …
pair-connected-title = Mit { $mac } verbunden
pair-connected-body = Von hier aus lässt sich die Seite verschieben und zoomen, durch die Dateien blättern und die Schnelltasten nutzen.
pair-start = Los geht's
pair-back = Zurück
pair-scan-soon = Das Scannen des Codes kommt in der nächsten Version. Den Kopplungscode vorerst in AzReview kopieren und hier einfügen.
pair-demo = Ohne Mac ausprobieren
pair-paste-empty = Kein Kopplungscode in der Zwischenablage. Zuerst einen in AzReview kopieren.
pair-paste-not-offer = Das ist kein gültiger AzReview-Kopplungscode. Den Code in AzReview kopieren und erneut versuchen.
pair-paste-version = Dieser Kopplungscode stammt aus einer anderen Version. Begleiter oder AzReview aktualisieren.
pair-paste-damaged = Dieser Kopplungscode ist beschädigt. In AzReview erneut kopieren.
pair-paste-toolong = Das ist zu lang für einen Kopplungscode.
settings-leave-demo = Demo beenden
settings-demo-note = Demo-Modus: Es antwortet ein simulierter Mac. Es wird nichts an den echten Mac geschickt.

# ---- when it does not work
fail-retry = Erneut versuchen
fail-paste = Neuen Code einfügen
fail-settings = Einstellungen öffnen
fail-nopermission-title = Lokales Netzwerk ist aus
fail-nopermission-body = Die App muss den Mac im WLAN finden. In den Einstellungen diese App wählen und Lokales Netzwerk einschalten.
fail-notfound-title = AzReview nicht gefunden
fail-notfound-body = Prüfen, ob AzReview auf dem Mac läuft, ob der Mac wach ist und ob das Telefon im selben WLAN ist.
fail-updatecompanion-title = Begleiter aktualisieren
fail-updatecompanion-body = AzReview auf dem Mac ist neuer als diese App. In AzReview Einstellungen, Geräte öffnen und den Begleiter erneut über das Kabel installieren.
fail-updateazreview-title = AzReview aktualisieren
fail-updateazreview-body = Diese App ist neuer als AzReview auf dem Mac. AzReview aktualisieren und es dann erneut versuchen.
fail-declined-title = Kopplung abgelehnt
fail-declined-body = Die Kopplung wurde am Mac abgelehnt. Bei einem Versehen neu starten.
fail-wrongcode-title = Der Code hat nicht funktioniert
fail-wrongcode-body = Der Kopplungscode ist beschädigt oder wurde schon benutzt. In AzReview einen neuen Code anzeigen und erneut einfügen.
fail-expired-title = Der Code ist abgelaufen
fail-expired-body = Ein Kopplungscode gilt fünf Minuten. In AzReview einen neuen anzeigen und erneut einfügen.
fail-forgotten-title = AzReview hat dieses Telefon vergessen
fail-forgotten-body = Der Mac kennt dieses Telefon nicht mehr. In AzReview Einstellungen, Geräte, Telefon hinzufügen öffnen und erneut koppeln.
fail-busy-title = AzReview ist beschäftigt
fail-busy-body = Ein anderes Telefon wird gerade gekoppelt, oder es sind schon vier Telefone gekoppelt. In einer Minute erneut versuchen oder in AzReview eines entfernen.
fail-addresschanged-title = Mac nicht erreichbar
fail-addresschanged-body = AzReview hat unter der Adresse, die dieses Telefon gespeichert hat, nicht geantwortet. Entweder ist AzReview geschlossen, oder die Adresse des Macs im WLAN hat sich geändert. AzReview öffnen und dann erneut koppeln: seinen Code scannen oder das Kabel anschließen.
fail-pairagain = Erneut koppeln
fail-timeout-title = AzReview antwortet nicht mehr
fail-timeout-body = Der Mac hat nicht rechtzeitig geantwortet. Prüfen, ob er wach und im selben WLAN ist, und es erneut versuchen.

# ---- the remote (screen B)
remote-no-file = In AzReview ist keine Datei geöffnet
remote-page = Seite { $n } von { $m }
remote-line = Zeile { $n }
remote-pad = Touchfläche für die Seite in AzReview
remote-hint = Ziehen verschiebt. Zwei Finger zoomen um den Stift. Doppeltippen passt die Breite an.
remote-zoom = { $percent } %
remote-fit = Breite anpassen
remote-reset = Ansicht zurücksetzen
remote-prev = Vorherige Seite
remote-next = Nächste Seite
remote-picture = Die Seite in AzReview, der Teil auf dem Mac ist markiert
remote-page-strip = Wischen für die nächste oder vorherige Seite
remote-context-line = Die Tasten gelten für Zeile { $n }
remote-context-region = Die Tasten gelten für den markierten Bereich
remote-context-page = Die Tasten gelten für Seite { $n }
remote-context-board = Die Tasten gelten für das Whiteboard
remote-context-none = In AzReview eine Datei öffnen, um die Tasten zu nutzen
remote-lost = Verbindung verloren. Neuer Versuch
remote-hint-board = Ziehen verschiebt das Board. Zwei Finger zoomen. Doppeltippen passt das Board an.
remote-picture-board = Das Whiteboard in AzReview, der Teil auf dem Mac ist markiert
remote-overview = Übersicht des Whiteboards
surface-code = Code-Review
surface-board = Whiteboard
surface-board-named = Whiteboard { $name }
board-items = { $n } Elemente
board-item = 1 Element
board-empty = Leeres Board
return-back = Zurück zu { $where }
return-where = { $file } S{ $page } Z{ $line }
return-where-nolines = { $file } S{ $page }
return-continue = Weiter prüfen
return-name = Weiter prüfen: zurück zu { $where }
finished-done = Agent fertig: { $where }
finished-suggestion = Agent hat einen Vorschlag: { $where }
finished-noaction = Agent abgeschlossen; keine Änderungen nötig: { $where }
finished-failed = Agent konnte nicht antworten: { $where }

# ---- the four quick buttons
button-state-sending = Sendet
button-state-received = Gesendet
button-state-working = Arbeitet
button-state-suggested = Vorschlag wartet
button-state-done = Fertig
button-state-failed = Fehlgeschlagen
button-name = { $label }: schickt die Anweisung an AzReview

# ---- files (screen C)
files-root = Arbeitsbereich
files-empty = Dieser Ordner ist leer
files-loading = Lädt
files-more = Mehr laden
files-error = Der Ordner ließ sich nicht laden: { $why }
files-why-not-connected = das Telefon ist nicht mit dem Mac verbunden
files-why-no-answer = der Mac hat nicht geantwortet
files-why-connection-lost = die Verbindung wurde unterbrochen
files-why-outside-workspace = dieser Ordner liegt nicht im Arbeitsbereich
files-retry = Erneut versuchen
files-opened = In AzReview geöffnet
files-under-review = In Prüfung
files-folder = Ordner
files-file = Datei
files-state-clean = Keine offenen Punkte
files-state-unresolved = Offene Vorschläge
files-state-working = Ein Agent arbeitet
files-breadcrumb = Ordner

# ---- the buttons editor (screen D)
editor-title = Schnelltasten
editor-save = Sichern
editor-reset = Auf Standard zurücksetzen
editor-slot = Taste { $n }
editor-label = Beschriftung
editor-text = Anweisung
editor-count = { $n } / { $max }
editor-hint = Ein Tippen sendet die Anweisung mit dem Kontext am Stift an AzReview: erst den markierten Bereich, sonst die Zeile am Stift, sonst die ganze Seite. Die vier Tasten stehen in den Einstellungen von AzReview.
editor-capped = Auf { $max } Zeichen gekürzt
editor-saved = In AzReview gesichert
editor-label-name = Beschriftung der Taste { $n }
editor-text-name = Anweisung der Taste { $n }

# ---- settings and about (screen E)
settings-title = Einstellungen
settings-mac = Mein Mac
settings-connected = Verbunden, { $ms } ms
settings-not-connected = Nicht verbunden
settings-quick-buttons = Schnelltasten
settings-quick-buttons-hint = Eine Taste auf der Fernbedienung halten, um sie zu ändern
settings-forget = Diesen Mac vergessen
settings-forget-ask = { $mac } vergessen? Danach ist ein neues Koppeln nötig.
settings-forget-yes = Vergessen
settings-forget-no = Behalten
settings-about = Über
settings-log = Verbindungsprotokoll
settings-log-empty = Noch keine Einträge im Protokoll.
settings-version = Version { $v }
settings-protocol = Protokoll { $p }
settings-licence = MIT-Lizenz. Teil von AzReview.
settings-no-mac = Es ist kein Mac gekoppelt
