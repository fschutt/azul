# azul-appkits eigene Texte: die Einstellungsseite aller Azlin-Apps, das Info-Fenster.
# Dieselben Schlüssel wie resources/en.ftl.

## Schaltflächen
kit-button-ok = OK
kit-button-cancel = Abbrechen
kit-close-question = Änderungen an „{ $document }“ speichern?
kit-close-text = Deine Änderungen gehen verloren, wenn du sie nicht speicherst.
kit-close-save = Speichern
kit-close-discard = Nicht speichern

## Die offenen Dokumente einer Dokument-App (Zeilen der Seitenleiste: das Sync-Kuchendiagramm und das Zusammenarbeits-Symbol)
kit-doc-sync = Sync
kit-doc-saved = Gespeichert
kit-doc-saving = Wird gespeichert
kit-doc-unsaved = Ungespeicherte Änderungen
kit-doc-failed = Nicht gespeichert
kit-doc-saved-detail = Das Dokument ist auf diesem Gerät gespeichert.
kit-doc-saving-detail = Das Dokument wird gerade auf dieses Gerät geschrieben.
kit-doc-unsaved-detail = Die Änderungen werden geschrieben, wenn du speicherst, zu einem anderen Dokument wechselst oder die App verlässt.
kit-doc-failed-detail = Das letzte Speichern hat nicht geklappt. Das Dokument bleibt mit seinen Änderungen geöffnet.
kit-doc-collab-on = Die Zusammenarbeit ist für dieses Dokument eingeschaltet
kit-doc-collab-off = Zusammenarbeit für dieses Dokument einschalten
kit-doc-collab-note = Gemeinsam an einem Dokument zu arbeiten braucht das Sync-Kit, das in dieser Version noch nicht enthalten ist.
kit-doc-new = Neu oder öffnen
kit-doc-section = Offene Dokumente
kit-doc-too-many = { $count } Dokumente sind geöffnet, mehr geht nicht. Schließe zuerst eines.
kit-exported = Exportiert nach { $path }
kit-open-too-big = Diese Datei ist { $size } MiB groß. Mehr als { $cap } MiB öffnet diese App nicht.
kit-copy-saved = Kopie als { $name } gespeichert.
kit-copy-failed = Die Kopie ließ sich nicht speichern: { $why }
kit-share-failed = Die Datei liegt in { $path }, ließ sich aber nicht teilen: { $why }
kit-open-failed = { $name } ließ sich nicht öffnen: { $why }

## Die Schnellzugriffe des Fließtext-Editors (die Formatierungs-Knöpfe der eingeklappten Leiste einer Schreib-App)
kit-flow-undo = Rückgängig
kit-flow-redo = Wiederholen
kit-flow-bold = Fett
kit-flow-italic = Kursiv
kit-flow-underline = Unterstrichen
kit-flow-strike = Durchgestrichen
kit-flow-code = Code
kit-flow-size-down = Kleinerer Text
kit-flow-size-up = Größerer Text
kit-flow-bullets = Aufzählung
kit-flow-numbers = Nummerierte Liste
kit-flow-checklist = Checkliste
kit-flow-heading = Überschrift
kit-flow-quote = Zitat
kit-flow-outdent = Einzug verkleinern
kit-flow-indent = Einzug vergrößern
kit-flow-font-color = Textfarbe
kit-flow-highlight = Hervorheben

## Die Kategorien der Einstellungsseite und die Zeile darüber
kit-category-general = Allgemein
kit-category-data = Daten
kit-category-shortcuts = Tastenkombinationen
kit-category-about = Info
kit-header-app = Optionen für „{ $category }“ in { $app }.
kit-header-general = Allgemeine Optionen für die Arbeit mit { $app }.
kit-header-data = Wo { $app } deine Daten speichert.
kit-header-shortcuts = Die Tastenkombinationen von { $app }.
kit-header-about = Version, Lizenz und Datenordner von { $app }.

## Allgemein: Darstellung und Sprache
kit-section-appearance = Darstellung
kit-general-theme = Design
kit-general-theme-pinned = { $app } verwendet immer { $theme }. Der Modus darunter gilt für alle Azlin-Apps.
kit-general-stone = Stein
kit-general-mode = Modus
kit-general-language = Sprache
kit-general-switch-overrides = Ein Schalter --theme, --mode oder --language setzt diese Einstellungen bis zum Neustart der App außer Kraft.
kit-general-az-theme = AZ_THEME={ $value } legt das Design jeder App fest, die damit gestartet wird.
kit-mode-system = System
kit-mode-light = Hell
kit-mode-dark = Dunkel
kit-language-system = System
kit-language-english = English
kit-language-german = Deutsch
kit-theme-flat = Flat
kit-theme-flora = Flora
kit-theme-flora-green = Flora, Grün
kit-theme-flora-red = Flora, Rot
kit-theme-flora-purple = Flora, Lila
kit-theme-flora-gold = Flora, Gold
kit-theme-flora-rose = Flora, Rosé
kit-stone-blue = Blau
kit-stone-green = Grün
kit-stone-red = Rot
kit-stone-purple = Lila
kit-stone-gold = Gold
kit-stone-rose = Rosé

## Daten
kit-section-data = Deine Daten
kit-data-folder = Datenordner
kit-data-note = Deine Daten sind einfache Dateien in diesem Ordner, ein Ordner pro App. Ein S3-Laufwerk kann später an die Stelle des Ordners treten, ohne dass sich an ihnen etwas ändert.

## Die Einstellungsdatei
kit-settings-read-partly = Die Einstellungsdatei konnte nicht vollständig gelesen werden ({ $problem }).
kit-settings-unreadable = Die Einstellungsdatei konnte nicht gelesen werden: { $detail }
kit-config-broken = Die gemeinsame Konfiguration kann nicht gelesen werden ({ $problem }). Alle Verbindungen werden verweigert, bis sie repariert ist; nichts überschreibt sie.
kit-settings-not-saved = Die Einstellungen konnten nicht gespeichert werden: { $detail }

## Info
kit-about-title = Info zu { $app }
kit-about-open = Info zu { $app }…
kit-about-version = Version
kit-about-license = Lizenz
kit-about-data-folder = Datenordner
kit-about-built-with = Erstellt mit
kit-about-icons = Symbole
kit-about-fonts = Schriften

## Tastenkombinationen: die eigenen des Kits und die Namen der Tasten
kit-shortcut-group-window = Fenster
kit-shortcut-settings = Einstellungen öffnen
kit-shortcut-shortcuts = Tastenkombinationen anzeigen
kit-shortcut-cancel-settings = Einstellungen abbrechen (schließen, Änderungen verwerfen)
kit-key-ctrl = Strg
kit-key-cmd = Befehl
kit-key-shift = Umschalt
kit-key-alt = Alt
kit-key-option = Wahl
kit-key-escape = Esc
kit-key-enter = Eingabe
kit-key-space = Leertaste
kit-key-tab = Tab
kit-key-delete = Entf
kit-key-backspace = Rücktaste
kit-key-insert = Einfg
kit-key-home = Pos1
kit-key-end = Ende
kit-key-pageup = Bild auf
kit-key-pagedown = Bild ab
kit-key-up = Nach oben
kit-key-down = Nach unten
kit-key-left = Nach links
kit-key-right = Nach rechts
kit-key-arrows = Pfeiltasten

## Numbers

# The separator of a big number's groups of three digits.
kit-number-group-separator = .
# The mark between a number's whole part and its decimals.
kit-number-decimal-separator = ,
# An amount of money: the currency's code (EUR) and the amount with its decimals.
kit-money = { $amount } { $currency }

## Dates: a list's date groups, the weekdays (long and short) and the months (azul-pim
## names them by these ids)

kit-date-today = Heute
kit-date-yesterday = Gestern
kit-date-tomorrow = Morgen
kit-date-last-week = Letzte Woche
kit-date-two-weeks-ago = Vor zwei Wochen
kit-date-three-weeks-ago = Vor drei Wochen
kit-date-last-month = Letzter Monat
kit-date-older = Älter
kit-weekday-monday = Montag
kit-weekday-tuesday = Dienstag
kit-weekday-wednesday = Mittwoch
kit-weekday-thursday = Donnerstag
kit-weekday-friday = Freitag
kit-weekday-saturday = Samstag
kit-weekday-sunday = Sonntag
kit-weekday-short-mon = Mo
kit-weekday-short-tue = Di
kit-weekday-short-wed = Mi
kit-weekday-short-thu = Do
kit-weekday-short-fri = Fr
kit-weekday-short-sat = Sa
kit-weekday-short-sun = So
kit-month-january = Januar
kit-month-february = Februar
kit-month-march = März
kit-month-april = April
kit-month-may = Mai
kit-month-june = Juni
kit-month-july = Juli
kit-month-august = August
kit-month-september = September
kit-month-october = Oktober
kit-month-november = November
kit-month-december = Dezember
kit-month-short-jan = Jan.
kit-month-short-feb = Feb.
kit-month-short-mar = März
kit-month-short-apr = Apr.
kit-month-short-may = Mai
kit-month-short-jun = Juni
kit-month-short-jul = Juli
kit-month-short-aug = Aug.
kit-month-short-sep = Sept.
kit-month-short-oct = Okt.
kit-month-short-nov = Nov.
kit-month-short-dec = Dez.
# The date styles of l10n::date_text: the names are the words above, the numbers as they are.
kit-date-style-day-long = { $weekday }, { $day }. { $month } { $year }
kit-date-style-month-year = { $month } { $year }
kit-date-style-date = { $day }. { $month } { $year }
kit-date-style-day-month = { $day }. { $month }
kit-date-style-weekday-day-month = { $weekday }, { $day }. { $month }
kit-date-style-weekday = { $weekday }
kit-date-style-short-weekday-day = { $wd }. { $day }.
kit-date-style-short-date = { $wd }. { $day }. { $mon }
kit-date-style-day-short-month = { $day }. { $mon }
kit-date-style-day-only = { $day }.
# A list: l10n::and_list.
kit-list-and = { $first } und { $last }
# What a repeat rule does (azul-pim's Rule::description, l10n::t_said): "Alle 2 Wochen am Montag
# und Freitag, 10-mal".
kit-rule-every-weekday = Jeden Werktag
kit-rule-daily = { $n ->
    [one] Täglich
   *[other] Alle { $n } Tage
 }
kit-rule-weekly = { $n ->
    [one] Wöchentlich
   *[other] Alle { $n } Wochen
 }
kit-rule-monthly = { $n ->
    [one] Monatlich
   *[other] Alle { $n } Monate
 }
kit-rule-yearly = { $n ->
    [one] Jährlich
   *[other] Alle { $n } Jahre
 }
kit-rule-on = { $every } am { $on }
kit-rule-nth-weekday = { $nth } { $day }
kit-rule-ordinal = { $n ->
    [1] ersten
    [2] zweiten
    [3] dritten
    [4] vierten
    [5] fünften
   *[other] { $n }.
 }
kit-rule-ordinal-last = { $n ->
    [1] letzten
    [2] vorletzten
   *[other] { $n }.-letzten
 }
kit-rule-month-day = { $day }.
kit-rule-last-day = letzten Tag
kit-rule-day-from-end = { $nth } Tag vor Monatsende
kit-rule-days-of-month = { $days } im { $month }
kit-rule-day-of-months = { $day }. { $months }
kit-rule-times = { $count ->
    [one] { $rule }, einmal
   *[other] { $rule }, { $count }-mal
 }
kit-rule-until = { $rule }, bis { $date }
kit-date-style-short-date-year = { $wd }. { $day }. { $mon } { $year }
kit-date-style-weekday-date = { $weekday }, { $day }. { $month } { $year }
kit-date-style-day-short-month-year = { $day }. { $mon } { $year }
kit-date-style-weekday-day = { $weekday }, { $day }.
# A task's words (azul-pim's task and repeat, AzTasks).
kit-task-priority-none = Keine
kit-task-priority-low = Niedrig
kit-task-priority-medium = Mittel
kit-task-priority-high = Hoch
kit-task-color-blue = Blau
kit-task-color-green = Grün
kit-task-color-red = Rot
kit-task-color-orange = Orange
kit-task-color-purple = Lila
kit-task-color-teal = Türkis
kit-task-color-gray = Grau
kit-task-color-pink = Rosa
kit-task-sort-manual = Manuell
kit-task-sort-due = Fälligkeitsdatum
kit-task-sort-priority = Priorität
kit-task-sort-title = Titel
kit-task-sort-created = Erstellt
kit-repeat-weekdays = Werktags
kit-repeat-month-day = { $day }.
kit-repeat-after-completion = { $rule } nach Erledigung

## Der Update-Hinweis (update::app)
kit-update-banner = Eine neue Version von { $app } ist verfügbar ({ $version }). Jetzt aktualisieren?
kit-update-now = Jetzt aktualisieren
kit-update-later = Später
kit-update-skip = Diese Version überspringen
kit-update-failed = Das Update konnte nicht gestartet werden: { $reason }
kit-update-no-manager = Azlin Workspace wurde nicht gefunden. Schließen Sie die App und öffnen Sie Azlin Workspace, um das Update abzuschließen.

## Office-Dateien (office.rs: was die Apps sagen, wenn eine Word-, Excel- oder PowerPoint-Datei hereinkommt)
kit-office-refuse-empty = Die Datei ist leer.
kit-office-refuse-ole = Das ist eine Containerdatei, aber kein Word-, Excel- oder PowerPoint-Dokument.
kit-office-refuse-encrypted = Diese Datei ist mit einem Passwort geschützt. Entferne das Passwort in Office und öffne die Datei dann.
kit-office-refuse-password = Dieses Passwort öffnet die Datei nicht.
kit-office-refuse-unsupported = Diese Datei ist { $what }. Diese App öffnet diese Art noch nicht.
kit-office-refuse-not-zip = Das ist keine Office-Datei.
kit-office-refuse-unreadable = Die Datei ist beschädigt und ließ sich nicht lesen: { $why }
kit-office-refuse-file-large = Die Datei ist { $size } MiB groß. Mehr als { $max } MiB öffnet diese App nicht.
kit-office-refuse-entries = Die Datei besteht aus { $count } Teilen. Mehr als { $max } öffnet diese App nicht.
kit-office-refuse-part-large = Ein Teil der Datei ({ $part }) ist größer als die { $max } MiB, die diese App öffnet.
kit-office-refuse-total-large = Entpackt ist die Datei größer als die { $max } MiB, die diese App öffnet.
kit-office-refuse-bomb = Ein Teil der Datei ({ $part }) wird unvernünftig groß, wenn man ihn entpackt. Die App hat sie nicht geöffnet.
kit-office-refuse-wrong-kind = Das ist eine { $found }-Datei, nicht die Art, die diese App öffnet.
kit-office-refuse-sheet-missing = Ein Blatt dieser Arbeitsmappe verweist auf einen Teil, der nicht in der Datei ist. Die Datei ist beschädigt.
kit-office-refuse-cells = Die Arbeitsmappe hat { $count } Zellen. Mehr als { $max } öffnet diese App nicht.
kit-office-refuse-formulas = Die Arbeitsmappe hat { $count } Formeln. Mehr als { $max } öffnet diese App nicht.
kit-office-refuse-sheet-size = Diese alte Arbeitsmappe behauptet, ihr Blatt habe { $rows } Zeilen und { $columns } Spalten. Das ist mehr, als diese App aufnehmen kann ({ $max } Zellen), also ist die Datei beschädigt. Sie wurde nicht geöffnet.
kit-office-refuse-work = Diese Arbeitsmappe zu berechnen würde viel zu lange dauern: ihre Formeln lesen etwa { $reads } Millionen Zellen, und diese App berechnet höchstens { $max } Millionen.
kit-office-lost-intro = Aus dieser Datei nicht übernommen: { $list }.
kit-office-kept-intro = Hier nicht angezeigt: { $list }. Sie bleiben in der Datei, solange du nur den Inhalt von Zellen änderst.
kit-office-legacy-note = Diese Datei wurde über eine Umwandlung gelesen. Text, Tabellen, Werte und Formeln bleiben, die Formatierung nur zum Teil.
kit-office-recovered-note = Das Ende dieser Datei fehlt, deshalb wurde sie geöffnet, soweit sie sich lesen ließ. Die Datei selbst bleibt unverändert.
kit-office-password-title = Passwort
kit-office-password-ask = { $name } ist mit einem Passwort geschützt. Gib das Passwort ein, um die Datei zu öffnen.
kit-office-password-field = Passwort
kit-office-password-too-long = Ein Passwort hat höchstens { $max } Zeichen. Der Rest wurde weggelassen.
kit-office-password-busy = { $name } ist auch mit einem Passwort geschützt. Beantworte zuerst die Frage zur anderen Datei und öffne diese danach noch einmal.
kit-office-cut = Die Datei hat mehr Absätze, als hineinpassen: die ersten { $max } wurden geöffnet, { $count } blieben weg.
kit-office-lost-notes = { $count ->
    [one] 1 Fuß- oder Endnote
   *[other] { $count } Fuß- und Endnoten
 }
kit-office-lost-comments = { $count ->
    [one] 1 Kommentar
   *[other] { $count } Kommentare
 }
kit-office-lost-tracked-changes = { $count ->
    [one] 1 nachverfolgte Änderung (der endgültige Text wird gezeigt)
   *[other] { $count } nachverfolgte Änderungen (der endgültige Text wird gezeigt)
 }
kit-office-lost-headers-footers = { $count ->
    [one] 1 Kopf- oder Fußzeile
   *[other] { $count } Kopf- und Fußzeilen
 }
kit-office-lost-text-boxes = { $count ->
    [one] 1 Textfeld
   *[other] { $count } Textfelder
 }
kit-office-lost-charts = { $count ->
    [one] 1 Diagramm
   *[other] { $count } Diagramme
 }
kit-office-lost-diagrams = { $count ->
    [one] 1 SmartArt-Grafik
   *[other] { $count } SmartArt-Grafiken
 }
kit-office-lost-equations = { $count ->
    [one] 1 Formel
   *[other] { $count } Formeln
 }
kit-office-lost-embedded-objects = { $count ->
    [one] 1 eingebettetes Objekt
   *[other] { $count } eingebettete Objekte
 }
kit-office-lost-macros = Makros (werden nie ausgeführt und nie behalten)
kit-office-lost-fields = { $count ->
    [one] 1 Feld (sein angezeigter Text bleibt)
   *[other] { $count } Felder (ihr angezeigter Text bleibt)
 }
kit-office-lost-content-controls = { $count ->
    [one] 1 Formularfeld (sein Text bleibt)
   *[other] { $count } Formularfelder (ihr Text bleibt)
 }
kit-office-lost-pictures = { $count ->
    [one] 1 Bild
   *[other] { $count } Bilder
 }
kit-office-lost-pivot-tables = { $count ->
    [one] 1 Pivot-Tabelle
   *[other] { $count } Pivot-Tabellen
 }
kit-office-lost-cell-notes = { $count ->
    [one] 1 Zellnotiz
   *[other] { $count } Zellnotizen
 }
kit-office-lost-drawings = { $count ->
    [one] 1 Bild oder Zeichnung auf dem Blatt
   *[other] { $count } Bilder und Zeichnungen auf den Blättern
 }
kit-office-lost-slicers = { $count ->
    [one] 1 Datenschnitt
   *[other] { $count } Datenschnitte
 }
kit-office-lost-external-links = { $count ->
    [one] 1 Verknüpfung zu einer anderen Arbeitsmappe
   *[other] { $count } Verknüpfungen zu anderen Arbeitsmappen
 }
kit-office-lost-tables = { $count ->
    [one] 1 Tabelle
   *[other] { $count } Tabellen
 }
kit-office-lost-data-validation = { $count ->
    [one] 1 Gültigkeitsregel
   *[other] { $count } Gültigkeitsregeln
 }
kit-office-lost-filters = { $count ->
    [one] 1 Filter
   *[other] { $count } Filter
 }
kit-office-lost-animations = { $count ->
    [one] Animationen auf 1 Folie
   *[other] Animationen auf { $count } Folien
 }
kit-office-lost-transitions = { $count ->
    [one] ein Übergang auf 1 Folie
   *[other] Übergänge auf { $count } Folien
 }
kit-office-lost-media = { $count ->
    [one] 1 Ton oder Video
   *[other] { $count } Töne und Videos
 }
kit-office-lost-masters = { $count ->
    [one] der Folienmaster (sein Aussehen wird angewendet)
   *[other] { $count } Folienmaster (ihr Aussehen wird angewendet)
 }

## Eine Datei kommt an (azul_appkit::arrive): warum sie abgelehnt wurde
kit-bar-field = Suchen oder Befehl
kit-bar-placeholder = { $scope } oder / für Befehle
kit-bar-commands = Befehle
kit-bar-no-command = Kein Befehl /{ $name }
kit-bar-no-matches = Keine Treffer
kit-bar-previous = Vorheriger Treffer
kit-bar-next = Nächster Treffer
kit-bar-announce-commands = { $count ->
    [one] 1 Befehl
   *[other] { $count } Befehle
 }
kit-bar-results = Ergebnisse
kit-bar-searching = Suche läuft ...
kit-bar-show-all = { $count ->
    [one] Das Ergebnis in der Liste zeigen
   *[other] Alle { $count } Ergebnisse in der Liste zeigen
 }
kit-bar-announce-results = { $count ->
    [one] 1 Ergebnis
   *[other] { $count } Ergebnisse
 }
kit-bar-help-title = Die Befehle auflisten
kit-bar-shortcuts-title = Die Tastenkürzel zeigen
kit-arrive-too-large = { $name } ist zu groß ({ $size } MiB; erlaubt sind { $limit } MiB)
kit-arrive-not-text = { $name } ist keine Textdatei
kit-arrive-missing = { $name } gibt es nicht mehr
kit-arrive-not-a-file = { $name } ist ein Ordner, keine Datei
kit-arrive-unreadable = { $name } konnte nicht gelesen werden: { $why }
kit-edit-line-edit = Bearbeiten
kit-job-opening = { $name } wird geöffnet
kit-job-calculating = { $name } wird berechnet
kit-job-saving = { $name } wird gespeichert
kit-job-exporting = { $name } wird exportiert
kit-job-importing = { $name } wird importiert
kit-job-cancel = Abbrechen
kit-job-cancelled = Abgebrochen.
kit-job-out-of-time = Das dauerte zu lange und wurde angehalten.
kit-job-panicked = Die Datei konnte nicht verarbeitet werden: { $why }
kit-job-more = { $count } weitere
kit-job-word-reading = Lesen
kit-job-word-unpacking = Entpacken
kit-job-word-checking = Prüfen
kit-job-word-parsing = Einlesen
kit-job-word-calculating = Berechnen
kit-job-word-writing = Schreiben
kit-job-word-packing = Packen

# Die KI-Seite des Geräts und die Wörter der Notizen, die sie schreibt (azul-localai: page.rs, sorter.rs, summary.rs).
ai-page-title = KI auf diesem Gerät
ai-page-intro = Diese Modelle laufen auf diesem Gerät. Sie sortieren Mails und schreiben Besprechungsnotizen. Ein Modell wird nur geladen, wenn Du es willst.
ai-page-nothing-leaves = Nichts verlässt dieses Gerät. Deine Mails und Besprechungen werden nirgendwohin gesendet.
ai-page-uses-disk = Die Modelle belegen { $size } auf diesem Gerät.
ai-page-time-phones = Die Zeiten unten gelten für einen Computer. Auf einem Telefon können sie viel länger dauern, und ein großes Modell passt vielleicht nicht in den Speicher. Für Telefone gibt es kein Versprechen.
ai-time-short = Zeit: 5 bis 15 Minuten für eine Besprechung von einer Stunde auf einem Computer mit 4 Kernen. Es läuft nach der Besprechung im Hintergrund.
ai-time-minutes = Zeit: 10 bis 30 Minuten für eine Besprechung von einer Stunde auf einem Computer mit 4 Kernen. Es läuft nach der Besprechung im Hintergrund.
ai-time-long = Besser, aber langsamer. Zeit: 20 bis 50 Minuten für eine Besprechung von einer Stunde auf einem Computer mit 4 Kernen. Es läuft nach der Besprechung im Hintergrund. Es braucht viel Speicher.
ai-setting-idle = Ein Modell nach so vielen Minuten Leerlauf entladen
ai-setting-charging = Lange Aufgaben nur beim Laden ausführen
ai-role-classifier = Sortiert Mails
ai-role-generator = Schreibt Besprechungsnotizen
ai-state-not-installed = Nicht installiert
ai-state-downloading = Lädt herunter
ai-state-paused = Angehalten
ai-state-partial = Teilweise geladen
ai-state-installed = Installiert
ai-state-damaged = Eine Datei ist beschädigt
ai-button-download = Herunterladen
ai-button-pause = Anhalten
ai-button-resume = Fortsetzen
ai-button-cancel = Abbrechen
ai-button-check = Dateien prüfen
ai-button-delete = Löschen
ai-download-ask = { $name } herunterladen? Es sind { $size }. Nichts verlässt dieses Gerät.
ai-unit-b = B
ai-unit-kb = KB
ai-unit-mb = MB
ai-unit-gb = GB
ai-error-no-consent = Dieser Download wurde nicht angefordert.
ai-error-not-installed = Das Modell ist nicht installiert.
ai-error-no-space = Auf dem Datenträger ist nicht genug Platz für dieses Modell.
ai-error-cancelled = Angehalten. Der geladene Teil bleibt erhalten.
ai-error-fetch = Der Download ist fehlgeschlagen. Versuche es später noch einmal.
ai-error-mismatch = Eine Datei ist nicht die, die diese Version erwartet. Lösche das Modell und lade es neu.
ai-error-catalog = Diese Version der App führt das Modell falsch auf. Bitte melde das.
ai-error-disk = Der Datenträger hat das Schreiben des Modells abgelehnt.
ai-limit-idle = Die Leerlaufzeit wurde auf { $used } Minuten gesetzt. Gewünscht waren { $asked }.
ai-limit-ram = Kann auf diesem Gerät langsam laufen oder abbrechen. Gerade frei: { $used } MB Speicher.
ai-ram-needs = Braucht etwa { $size } freien Speicher.
ai-limit-mail = Eine lange Mail wurde nur bis zu den ersten { $used } Zeichen gelesen. Sie hat { $asked }.
ai-limit-questions = Es wurden nur die ersten { $used } von { $asked } Fragen gestellt.
ai-limit-question-long = Eine Regel ist für das Modell zu lang. Sie hat { $asked } Token, erlaubt sind { $used }.
ai-limit-text-tokens = Das Modell hat die ersten { $used } von { $asked } Token der Mail gelesen.
ai-limit-rules = Es werden nur die ersten { $used } von { $asked } Regeln benutzt.
ai-limit-rule-text = Eine Regel wurde auf { $used } ihrer { $asked } Zeichen gekürzt.
ai-limit-cache = Das Gedächtnis früherer Antworten wurde auf { $used } Einträge gekürzt. Es hatte { $asked }.
ai-limit-transcript = Es wurden nur die ersten { $used } von { $asked } Zeilen des Transkripts gelesen.
ai-limit-utterance = Ein Satz des Transkripts wurde auf { $used } seiner { $asked } Zeichen gekürzt.
ai-limit-speaker = Ein Name im Transkript wurde auf { $used } seiner { $asked } Zeichen gekürzt.
ai-limit-voices = Nur { $used } Stimmen dieses Anrufs können transkribiert werden. { $asked } wurden angefragt.
ai-limit-chunks = Die Besprechung ist lang. Nur die ersten { $used } von { $asked } Teilen wurden zusammengefasst.
ai-limit-input-chars = Der Text wurde auf die ersten { $used } Zeichen gekürzt. Er hatte { $asked }.
ai-job-downloading = { $name } wird heruntergeladen
ai-job-checking = { $name } wird geprüft
ai-note-checked = Alle Dateien sind so, wie sie sein sollen.
ai-note-one-download = Es läuft nur ein Download auf einmal. Warte, bis der erste fertig ist.
ai-error-no-model = Installiere zuerst ein Modell, auf der Seite „KI auf diesem Gerät“.
ai-error-too-large = Der Text ist für das Modell zu groß: { $asked } Token. Erlaubt sind { $used }.
ai-error-backend = Das Modell wurde mit einem Fehler beendet. Der Text dazu steht im Protokoll.
ai-digest-malformed = Eine Dateiprüfsumme hat die falsche Form.
ai-digest-unknown-algorithm = Eine Dateiprüfsumme nutzt ein Verfahren, das diese Version nicht kennt.
ai-why-list-header = Die Mail hat einen { $name }-Header.
ai-why-calendar-part = Die Mail enthält eine Kalendereinladung.
ai-why-subject-word = Der Betreff enthält das Wort „{ $word }“.
ai-why-body-word = Der Text enthält das Wort „{ $word }“.
ai-why-no-cue = Nichts in der Mail deutet auf diese Regel hin.
ai-why-automated = Ein Automat oder eine Liste hat die Mail gesendet, keine Person.
ai-why-model = Das Modell gab dem eine Wahrscheinlichkeit von { $p } Prozent. Die Regel verlangt { $needed } Prozent.
ai-why-no-model = Es ist kein Modell installiert, darum haben nur die Wörter entschieden.
ai-model-kev-0-6b = Mail-Sortierung (Kev 0.6B)
ai-model-qwen3-0-6b = Qwen3 0.6B (zu klein für gute Zusammenfassungen)
ai-model-qwen3-1-7b = Zusammenfassungen (Qwen3 1.7B)
ai-model-qwen3-4b = Bessere Zusammenfassungen (Qwen3 4B)
ai-summary-heading-summary = Zusammenfassung
ai-summary-heading-decisions = Entscheidungen
ai-summary-heading-actions = Aufgaben
ai-summary-heading-open = Offene Fragen
ai-summary-heading-links = Links aus dem Chat
ai-summary-heading-unverified = Bitte diese Namen und Zahlen prüfen
ai-summary-footer-model = Auf diesem Gerät von { $model } geschrieben. Prüfe Namen und Zahlen am Transkript.
ai-summary-footer-extractive = Wichtige Sätze, ohne Modell ausgewählt. Nichts wurde geschrieben oder erfunden.
ai-summary-nothing = Es gibt noch nichts zusammenzufassen.
ai-quality-kev-0-6b = Zuverlässig bei Rechnungen, Newslettern und Einladungen zu Besprechungen. Schwächer bei Mails, die eine Antwort brauchen, und bei persönlichen Mails.
ai-quality-qwen3-0-6b = Seine Notizen sind schlechter als eine Liste von Kernsätzen. Nimm ein größeres Modell.
ai-quality-qwen3-1-7b = Findet etwa die Hälfte der Beschlüsse und ein Drittel der Aufgaben einer Besprechung. Es kann Personen nennen, die nicht im Transkript stehen. Die Notizen markieren sie als ungeprüft.
ai-quality-qwen3-4b = Findet mehr Aufgaben, etwa die Hälfte, und nennt weniger Personen, die nicht im Transkript stehen. Langsamer, und es braucht etwa 3,5 GB freien Speicher.
ai-remote-title = Andere Anbieter
ai-remote-intro = Nutze einen Anbieter, für den du einen eigenen Schlüssel hast. Der Text, den du sendest, verlässt dann dieses Gerät und geht an diesen Anbieter. Es wird nichts gesendet, bis du es unten erlaubst, für jeden Anbieter und jede Verwendung.
ai-remote-provider = Anbieter
ai-remote-custom = Anderer (OpenAI-kompatibel)
ai-remote-url = Adresse
ai-remote-model = Modell
ai-remote-key = Schlüssel
ai-remote-key-note = Dein Schlüssel liegt im Schlüsselbund dieses Geräts. Er wird nie in eine Datei oder ein Protokoll geschrieben.
ai-remote-key-saved = Ein Schlüssel ist gespeichert.
ai-remote-key-none = Es ist kein Schlüssel gespeichert.
ai-remote-key-not-needed = Dieser Server braucht keinen Schlüssel. Nutze ihn nur auf diesem Computer.
ai-remote-need-key-first = Speichere zuerst einen Schlüssel.
ai-remote-use-mail = Meine Mails mit diesem Anbieter sortieren
ai-remote-use-meet = Meine Besprechungsnotizen mit diesem Anbieter schreiben
ai-remote-consent-mail = Wenn du das einschaltest, wird der Text deiner Mails zum Sortieren an { $provider } gesendet. Er verlässt dieses Gerät. Es gelten die Bedingungen von { $provider }.
ai-remote-consent-meet = Wenn du das einschaltest, wird das Transkript deiner Besprechungen zum Schreiben der Notizen an { $provider } gesendet. Es verlässt dieses Gerät. Es gelten die Bedingungen von { $provider }.
ai-remote-sent-to = Gesendet an { $provider }
ai-remote-test-ok = Die Verbindung funktioniert.
ai-remote-error-no-key = Für diesen Anbieter ist kein Schlüssel gespeichert.
ai-remote-error-bad-url = Die Adresse ist keine Webadresse.
ai-remote-error-insecure = Ein Server auf einem anderen Computer muss mit https erreicht werden.
ai-remote-error-network = Der Anbieter war nicht erreichbar.
ai-remote-error-rejected = Der Anbieter hat den Schlüssel nicht angenommen.
ai-remote-error-limit = Der Anbieter meldet zu viele Anfragen oder kein Guthaben mehr.
ai-remote-error-status = Der Anbieter hat mit dem Status { $code } geantwortet.
ai-remote-error-format = Die Antwort des Anbieters konnte nicht gelesen werden. Prüfe den Modellnamen.
ai-remote-error-keyring = Der Schlüssel konnte im Schlüsselbund dieses Geräts nicht gespeichert oder gelesen werden.
ai-button-save-key = Schlüssel speichern
ai-button-remove-key = Schlüssel entfernen
ai-button-test = Verbindung testen
ai-job-testing = { $name } wird getestet
ai-job-saving-key = Der Schlüssel für { $name } wird gespeichert
ai-job-removing-key = Der Schlüssel für { $name } wird entfernt
ai-summary-footer-remote = Geschrieben von { $model } bei { $provider }. Das Transkript wurde dorthin gesendet. Prüfe Namen und Zahlen am Transkript.
