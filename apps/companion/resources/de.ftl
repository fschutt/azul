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
pair-intro = Drücken Sie in AzReview "Telefon koppeln". Scannen Sie dann den Code oder fügen Sie ihn hier ein.
pair-permission-ios = Ihr iPhone fragt, ob die App Geräte im lokalen Netzwerk finden darf. Tippen Sie auf Erlauben, sonst findet die App Ihren Mac nicht.
pair-permission-android = Telefon und Mac müssen im selben WLAN sein.
pair-find = Mac suchen
pair-paste = Kopplungscode einfügen
pair-scan = QR-Code scannen
pair-cable = Telefon und Mac müssen im selben WLAN sein.
pair-searching-title = Suche nach AzReview
pair-searching-body = AzReview muss auf dem Mac geöffnet sein, und Telefon und Mac müssen im selben WLAN sein.
pair-attempt = Versuch { $n }
pair-cancel = Abbrechen
pair-found-title = { $mac } gefunden
pair-replace-title = Mit { $mac } verbinden?
pair-replace-body = Dieses Telefon vergisst dann { $old }.
pair-replace = Ersetzen
pair-found-body = Vergleichen Sie die Zahl mit der in AzReview auf Ihrem Mac und bestätigen Sie dort.
pair-code-label = Kopplungscode
pair-waiting = Warten auf Bestätigung am Mac
pair-connected-title = Mit { $mac } verbunden
pair-connected-body = Sie können jetzt verschieben und zoomen, Dateien durchsehen und die Schnelltasten nutzen.
pair-start = Start
pair-back = Zurück
pair-scan-title = Code in AzReview scannen
pair-demo = Ohne Mac ausprobieren
pair-paste-empty = Kein Kopplungscode in der Zwischenablage. Kopieren Sie zuerst einen in AzReview.
pair-paste-not-offer = Das ist kein Kopplungscode von AzReview.
pair-paste-version = Dieser Kopplungscode stammt aus einer anderen Version. Aktualisieren Sie diese App oder AzReview.
pair-paste-damaged = Dieser Kopplungscode ist beschädigt. Lassen Sie in AzReview einen anderen anzeigen.
pair-paste-toolong = Das ist zu lang für einen Kopplungscode.
settings-leave-demo = Demo beenden
settings-demo-note = Demo-Modus: Es antwortet ein simulierter Mac.

# ---- when it does not work
fail-retry = Erneut versuchen
fail-paste = Anderen Code einfügen
fail-settings = Einstellungen öffnen
fail-nopermission-title = Kein Zugriff auf das lokale Netzwerk
fail-nopermission-body = Öffnen Sie die Einstellungen, wählen Sie diese App und schalten Sie Lokales Netzwerk ein.
fail-camera-title = Kein Zugriff auf die Kamera
fail-camera-body = Öffnen Sie die Einstellungen, wählen Sie diese App und erlauben Sie die Kamera.
fail-notfound-title = AzReview nicht gefunden
fail-notfound-body = Öffnen Sie AzReview auf dem Mac und verbinden Sie das Telefon mit demselben WLAN.
fail-updatecompanion-title = Diese App aktualisieren
fail-updatecompanion-body = AzReview auf dem Mac ist neuer. Öffnen Sie in AzReview Einstellungen, Geräte und installieren Sie diese App erneut über das Kabel.
fail-updateazreview-title = AzReview aktualisieren
fail-updateazreview-body = AzReview auf dem Mac ist zu alt für diese App. Aktualisieren Sie AzReview und versuchen Sie es erneut.
fail-declined-title = Kopplung abgelehnt
fail-declined-body = Die Kopplung wurde am Mac abgelehnt. Versuchen Sie es erneut, wenn das ein Versehen war.
fail-wrongcode-title = Code nicht gültig
fail-wrongcode-body = Der Code ist beschädigt oder schon verwendet. Lassen Sie in AzReview einen anderen anzeigen.
fail-expired-title = Code abgelaufen
fail-expired-body = Ein Kopplungscode gilt fünf Minuten. Lassen Sie in AzReview einen anderen anzeigen.
fail-forgotten-title = Telefon nicht mehr gekoppelt
fail-forgotten-body = Dieses Telefon wurde in AzReview entfernt. Koppeln Sie es erneut.
fail-busy-title = AzReview ist beschäftigt
fail-busy-body = Ein anderes Telefon wird gerade gekoppelt, oder es sind schon vier gekoppelt. Versuchen Sie es in einer Minute erneut oder entfernen Sie in AzReview ein Telefon.
fail-addresschanged-title = Mac nicht erreichbar
fail-addresschanged-body = Öffnen Sie AzReview auf dem Mac. Hilft das nicht, hat der Mac jetzt eine andere Adresse: Koppeln Sie erneut.
fail-pairagain = Erneut koppeln
fail-timeout-title = AzReview antwortet nicht
fail-timeout-body = Prüfen Sie, ob der Mac wach und im selben WLAN ist, und versuchen Sie es erneut.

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
remote-picture = Seite in AzReview, sichtbarer Teil markiert
remote-page-strip = Wischen für die nächste oder vorherige Seite
remote-context-line = Tasten verwenden Zeile { $n }
remote-context-region = Tasten verwenden den markierten Bereich
remote-context-page = Tasten verwenden Seite { $n }
remote-context-board = Tasten verwenden das Whiteboard
remote-context-none = Öffnen Sie in AzReview eine Datei, um die Tasten zu verwenden
remote-lost = Verbindung verloren. Wird neu verbunden
remote-hint-board = Ziehen verschiebt das Board. Zwei Finger zoomen. Doppeltippen passt das Board an.
remote-picture-board = Whiteboard in AzReview, sichtbarer Teil markiert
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
finished-noaction = Agent fertig, nichts zu ändern: { $where }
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
files-state-working = Agent arbeitet
files-breadcrumb = Ordner

# ---- the buttons editor (screen D)
editor-title = Schnelltasten
editor-save = Speichern
editor-reset = Auf Standard zurücksetzen
editor-slot = Taste { $n }
editor-label = Beschriftung
editor-text = Anweisung
editor-count = { $n } / { $max }
editor-hint = Eine Taste sendet ihre Anweisung an AzReview, mit dem markierten Bereich, der Zeile oder der Seite.
editor-capped = Auf { $max } Zeichen gekürzt
editor-saved = In AzReview gespeichert
editor-label-name = Beschriftung der Taste { $n }
editor-text-name = Anweisung der Taste { $n }

# ---- settings and about (screen E)
settings-title = Einstellungen
settings-mac = Mac
settings-connected = Verbunden, { $ms } ms
settings-not-connected = Nicht verbunden
settings-quick-buttons = Schnelltasten
settings-quick-buttons-hint = Zum Bearbeiten eine Taste auf der Fernbedienung halten
settings-forget = Mac vergessen
settings-forget-ask = { $mac } vergessen? Danach ist ein neues Koppeln nötig.
settings-forget-yes = Vergessen
settings-forget-no = Behalten
settings-about = Über
settings-log = Verbindungsprotokoll
settings-log-empty = Noch keine Einträge im Protokoll.
settings-version = Version { $v }
settings-protocol = Protokoll { $p }
settings-licence = MIT-Lizenz. Teil von AzReview.
settings-no-mac = Kein Mac gekoppelt
