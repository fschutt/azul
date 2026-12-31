# azul-appkits eigene Texte: die Einstellungsseite aller Azlin-Apps, das Info-Fenster.
# Dieselben Schlüssel wie resources/en.ftl.

## Schaltflächen
kit-button-ok = OK
kit-button-cancel = Abbrechen
kit-close-question = Änderungen an „{ $document }“ speichern?
kit-close-text = Ihre Änderungen gehen verloren, wenn Sie sie nicht speichern.
kit-close-save = Speichern
kit-close-discard = Nicht speichern

## Die offenen Dokumente einer Dokument-App (Zeilen der Seitenleiste: das Sync-Kuchendiagramm und das Zusammenarbeits-Symbol)
kit-doc-saved = Gespeichert
kit-doc-saving = Wird gespeichert ...
kit-doc-unsaved = Ungespeicherte Änderungen
kit-doc-failed = Nicht gespeichert
kit-doc-saved-detail = Das Dokument ist auf diesem Gerät gespeichert.
kit-doc-saving-detail = Das Dokument wird gerade auf dieses Gerät geschrieben.
kit-doc-unsaved-detail = Die Änderungen werden geschrieben, wenn Sie speichern, zu einem anderen Dokument wechseln oder die App verlassen.
kit-doc-failed-detail = Das Dokument konnte nicht gespeichert werden. Es bleibt mit seinen Änderungen geöffnet.
kit-doc-collab-on = Die Zusammenarbeit ist für dieses Dokument eingeschaltet
kit-doc-collab-off = Zusammenarbeit für dieses Dokument einschalten
kit-doc-collab-note = Gemeinsam bearbeiten geht in dieser Version noch nicht.
kit-doc-new = Neu oder öffnen
kit-doc-section = Offene Dokumente
kit-doc-too-many = Höchstens { $count } Dokumente können geöffnet sein. Zuerst eines schließen.
kit-own-version = von { $device }, { $time }
kit-file-open = Datei öffnen …
kit-file-changed = Noch nicht gespeichert
kit-exported = Exportiert nach { $path }
kit-open-too-big = Diese Datei ist { $size } MiB groß. Mehr als { $cap } MiB öffnet diese App nicht.
kit-copy-saved = Kopie als { $name } gespeichert.
kit-copy-failed = Die Kopie ließ sich nicht speichern: { $why }
kit-copy-no-answer = das System hat nicht geantwortet
kit-received-no-mark = Als { $name } gespeichert. Dieser Datenträger kann empfangene Dateien nicht kennzeichnen. Ihr Computer fragt deshalb nicht nach, bevor er sie ausführt.
kit-dialog-failed = Der Dialog ist nicht erschienen: { $why }
kit-place-without-path = Dieser Ort hat keinen Pfad auf diesem Computer.
kit-clip-refused = Nicht kopiert: Die Zwischenablage hat es nicht angenommen. Versuchen Sie es noch einmal.
kit-clip-cannot = Nicht kopiert: Das passt nicht in die Zwischenablage.
kit-clip-unmarked = Kopiert, aber der Verlauf der Zwischenablage auf diesem Gerät kann es behalten.
kit-clip-not-known = Dieses Gerät meldet nicht, ob es kopiert wurde. Fügen Sie es zur Probe ein.
kit-share-failed = Die Datei wurde unter { $path } gespeichert, konnte aber nicht geteilt werden: { $why }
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
kit-flow-paste = Einfügen
kit-flow-cut = Ausschneiden
kit-flow-copy = Kopieren
kit-flow-heading-1 = Überschrift 1
kit-flow-heading-2 = Überschrift 2
kit-flow-heading-3 = Überschrift 3
kit-flow-align-left = Linksbündig
kit-flow-align-center = Zentriert
kit-flow-align-right = Rechtsbündig
kit-flow-align-justify = Blocksatz
kit-flow-code-block = Codeblock
kit-flow-rule = Linie
kit-flow-more = Weitere Formatierung
kit-flow-formatting = Formatierung
kit-flow-nothing-to-undo = Nichts rückgängig zu machen
kit-flow-nothing-to-redo = Nichts zu wiederholen
kit-flow-group-clipboard = Zwischenablage
kit-flow-group-font = Schriftart
kit-flow-group-paragraph = Absatz
kit-flow-group-styles = Formatvorlagen
kit-flow-group-editing = Bearbeiten

## Die Kategorien der Einstellungsseite und die Zeile darüber
kit-category-general = Allgemein
kit-category-data = Daten
kit-category-shortcuts = Tastenkombinationen
kit-category-about = Info

## Allgemein: Darstellung und Sprache
kit-section-appearance = Sprache und Darstellung
kit-general-theme = Design
kit-general-stone = Farbe
kit-general-mode = Erscheinungsbild
kit-general-language = Sprache
kit-section-start = Start
kit-general-at-login = Mit dem Computer starten
kit-general-text-size = Textgröße
kit-text-size-system = System
kit-text-size-100 = 100 %
kit-text-size-115 = 115 %
kit-text-size-130 = 130 %
kit-text-size-150 = 150 %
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

## What an app does while it is not on the screen of a phone (background.rs): the setting, and the notification Android shows
kit-background = Im Hintergrund
kit-background-off = Aus
kit-background-checks = Alle 15 Minuten
kit-background-always = Immer
kit-background-until = Bis { $app } geschlossen wird.
kit-background-connected = Verbunden
kit-background-stop = Beenden
kit-background-ended = Das Telefon hat { $app } beendet. Öffnen Sie { $app }, um wieder Benachrichtigungen zu erhalten.

## Daten
kit-section-data = Daten
kit-data-folder = Datenordner
kit-data-note = Einfache Dateien in diesem Ordner, ein Ordner pro App.

## Die Einstellungsdatei
kit-settings-read-partly = Die Einstellungsdatei konnte nicht vollständig gelesen werden ({ $problem }).
kit-settings-kept-beside = Die Einstellungsdatei war beschädigt und liegt jetzt unter { $name }.
kit-settings-unreadable = Die Einstellungsdatei konnte nicht gelesen werden: { $detail }
kit-config-broken = Die gemeinsame Einstellungsdatei ist nicht lesbar ({ $problem }). Bis sie repariert ist, baut die App keine Verbindungen auf. Die Datei wurde nicht geändert.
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
kit-about-data = Daten
kit-about-look = Aussehen geändert von

## Tastenkombinationen: die eigenen des Kits und die Namen der Tasten
kit-shortcut-group-window = Fenster
kit-shortcut-settings = Einstellungen öffnen
kit-shortcut-shortcuts = Tastenkombinationen anzeigen
kit-shortcut-cancel-settings = Einstellungen abbrechen (schließen, Änderungen verwerfen)
kit-shortcut-group-text = Text
kit-shortcut-undo = Rückgängig / wiederholen
kit-shortcut-bold = Fett / kursiv / unterstrichen
kit-shortcut-headings = Normaler Text / Überschrift 1 - 3
kit-shortcut-lists = Nummerierte / Aufzählungs- / Checkliste
kit-shortcut-tick = Checklisteneintrag abhaken
kit-shortcut-indent = Listeneintrag einrücken / ausrücken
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

## Links und Dateien, die sich nicht öffnen ließen (files::open_link, files::open_file)
kit-link-refused = „{ $address }“ wurde nicht geöffnet: Nur Web-, E-Mail- und Telefonlinks werden geöffnet.
kit-link-no-program = Auf diesem Computer öffnet kein Programm „{ $address }“.
kit-file-not-opened = „{ $path }“ ließ sich nicht öffnen.

## Der Update-Hinweis (update::app)
kit-update-banner = Eine neue Version von { $app } ist verfügbar ({ $version }). Jetzt aktualisieren?
kit-update-banner-fix = { $app } { $version } schließt eine Sicherheitslücke. Jetzt aktualisieren?
kit-update-banner-fix-elsewhere = { $app } { $version } schließt eine Sicherheitslücke. Sie erhalten die Version über Ihre Paketverwaltung.
kit-update-now = Jetzt aktualisieren
kit-update-later = Später
kit-update-skip = Diese Version überspringen
kit-update-failed = Das Update konnte nicht gestartet werden: { $reason }
kit-update-no-manager = Azlin Workspace wurde nicht gefunden. Die App schließen und Azlin Workspace öffnen, um das Update abzuschließen.
kit-update-banner-elsewhere = { $app } { $version } gibt es über Ihre Paketverwaltung.

## Warum ein Update abgelehnt wird (update::engine)
kit-update-refused-no-key = Diese Version kann keine Updates prüfen. Die App neu von azlin.io laden.
kit-update-refused-unreadable = Die Antwort des Update-Servers war nicht lesbar.
kit-update-refused-newer = Diese Updates brauchen ein neueres Azlin Workspace von azlin.io.
kit-update-refused-unsigned = Die Updates sind nicht von Azlin signiert. Es wurde nichts installiert.
kit-update-refused-retired-key = Die Updates sind mit einem Schlüssel signiert, den Azlin ersetzt hat. Es wurde nichts installiert.
kit-update-refused-ran-out = Die Liste der Updates ist abgelaufen. Das Datum dieses Computers prüfen oder es später noch einmal versuchen.
kit-update-refused-clock = Das Datum dieses Computers ist falsch. Das Datum einstellen und erneut nach Updates suchen.
kit-update-refused-older = Der Update-Server bietet eine ältere Version an, als dieser Computer schon hatte. Es wurde nichts installiert.
kit-update-refused-wrong-channel = Der Update-Server hat die Liste eines anderen Kanals geschickt.
kit-update-refused-no-build = Für dieses System gibt es noch keine Version.
kit-update-refused-damaged = Der Download ist beschädigt. Den Download wiederholen.
kit-update-refused-bad-package = Das Paket lässt sich nicht entpacken. Es wurde nichts installiert.
kit-update-refused-offline = Der Update-Server ist nicht erreichbar.
kit-update-refused-record = Die Aufzeichnung früherer Updates lässt sich nicht lesen.
kit-update-refused-busy = Ein anderes Update dieser App läuft gerade.
kit-update-refused-in-use = Die App ist noch geöffnet. Die App schließen und es noch einmal versuchen.
kit-update-refused-not-writable = In den Installationsordner kann nicht geschrieben werden. Einen anderen Ordner wählen.
kit-update-refused-disk-full = Der Speicher dieses Computers ist voll.
kit-update-refused-changed = Die vorherige Version wurde auf diesem Computer verändert und wird nicht wiederhergestellt.
kit-update-refused-no-previous = Es gibt keine vorherige Version.

## Office-Dateien (office.rs: was die Apps sagen, wenn eine Word-, Excel- oder PowerPoint-Datei hereinkommt)
kit-office-refuse-empty = Die Datei ist leer.
kit-office-refuse-ole = Das ist kein Word-, Excel- oder PowerPoint-Dokument.
kit-office-refuse-encrypted = Diese Datei ist mit einem Passwort geschützt. Das Passwort in Office entfernen und die Datei dann öffnen.
kit-office-refuse-password = Dieses Passwort öffnet die Datei nicht.
kit-office-refuse-unsupported = Diese Datei ist { $what }. Diese App öffnet diese Art noch nicht.
kit-office-refuse-not-zip = Das ist keine Office-Datei.
kit-office-refuse-unreadable = Die Datei ist beschädigt und ließ sich nicht lesen: { $why }
kit-office-refuse-file-large = Die Datei ist { $size } MiB groß. Mehr als { $max } MiB öffnet diese App nicht.
kit-office-refuse-entries = Diese Datei enthält { $count } Teile; unterstützt werden höchstens { $max }.
kit-office-refuse-part-large = Ein Teil der Datei ({ $part }) ist größer als die { $max } MiB, die diese App öffnet.
kit-office-refuse-total-large = Entpackt ist die Datei größer als die { $max } MiB, die diese App öffnet.
kit-office-refuse-bomb = Ein Teil der Datei ({ $part }) wird beim Entpacken viel zu groß. Die Datei wurde nicht geöffnet.
kit-office-refuse-wrong-kind = Das ist eine { $found }-Datei, nicht die Art, die diese App öffnet.
kit-office-refuse-sheet-missing = Ein Blatt dieser Arbeitsmappe verweist auf einen fehlenden Teil; die Datei ist beschädigt.
kit-office-refuse-cells = Die Arbeitsmappe hat { $count } Zellen. Mehr als { $max } öffnet diese App nicht.
kit-office-refuse-formulas = Die Arbeitsmappe hat { $count } Formeln. Mehr als { $max } öffnet diese App nicht.
kit-office-refuse-sheet-size = Diese alte Arbeitsmappe gibt ein Blatt mit { $rows } Zeilen und { $columns } Spalten an, mehr als die { $max } Zellen, die diese App öffnet. Die Datei ist wohl beschädigt und wurde nicht geöffnet.
kit-office-refuse-work = Diese Arbeitsmappe zu berechnen würde zu lange dauern: Ihre Formeln lesen rund { $reads } Millionen Zellen. Die Grenze liegt bei { $max } Millionen.
kit-office-lost-intro = Aus dieser Datei nicht übernommen: { $list }.
kit-office-kept-intro = Hier nicht angezeigt: { $list }. Sie bleiben in der Datei, solange Sie nur Zellinhalte ändern.
kit-office-legacy-note = Diese Datei hat ein altes Format und wurde umgewandelt. Text, Tabellen, Werte und Formeln bleiben, die Formatierung nur zum Teil. Andere Dokumente in der Datei werden nicht übernommen.
kit-office-recovered-note = Das Ende dieser Datei fehlt. Der lesbare Teil wurde geöffnet, die Datei selbst wurde nicht geändert.
kit-office-password-title = Passwort
kit-office-password-ask = { $name } ist mit einem Passwort geschützt. Passwort eingeben, um die Datei zu öffnen.
kit-office-password-field = Passwort
kit-office-password-too-long = Ein Passwort darf höchstens { $max } Zeichen haben. Der Rest wurde abgeschnitten.
kit-office-password-busy = { $name } ist auch mit einem Passwort geschützt. Zuerst die Frage zur anderen Datei beantworten und diese danach noch einmal öffnen.
kit-passkey-confirm = Mit Passkey bestätigen
kit-passkey-try-again = Noch einmal versuchen
kit-passkey-without = Ohne Passkey
kit-passkey-without-when = Ohne Passkey gilt das ab { $when }.
kit-passkey-show-again = Neu anzeigen
kit-passkey-waits = Wartet auf Ihren Passkey
kit-passkey-said-no = Nicht bestätigt. Wenn Ihr Passkey auf einem anderen Gerät ist, nehmen Sie dieses Gerät.
kit-passkey-timed-out = Niemand hat rechtzeitig bestätigt.
kit-passkey-none-here = Auf diesem Gerät ist keiner Ihrer Passkeys. Nehmen Sie das Gerät, auf dem er ist.
kit-passkey-has-one = Auf diesem Gerät ist schon einer Ihrer Passkeys.
kit-passkey-cannot-ask = Dieses Gerät kann nicht nach einem Passkey fragen. Nehmen Sie ein anderes Gerät.
kit-passkey-not-let-through = Das System lässt diese App nicht an Ihre Passkeys. Ein neuer Versuch hilft nicht.
kit-passkey-failed = Das System konnte nicht nach einem Passkey fragen.
kit-passkey-another = Dieser Passkey gehört nicht zu Ihrem Konto. Wählen Sie einen anderen.
kit-passkey-changed = Inzwischen hat sich etwas geändert.
kit-passkey-too-old = Sie haben das vor mehr als einem Tag signiert.
kit-passkey-came-back = Der Speicher wurde seitdem wiederhergestellt.
kit-passkey-too-late = Das hat zu lange gedauert.
kit-office-cut = Die Datei ist zu lang. Die ersten { $max } Absätze wurden geöffnet, { $count } weggelassen.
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
kit-office-lost-macros = Makros (werden nie ausgeführt)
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
kit-office-lost-unseen-words = { $count ->
    [one] 1 nicht angezeigtes Wort
   *[other] { $count } nicht angezeigte Wörter
 }


## Eine Datei kommt an (azul_appkit::arrive): warum sie abgelehnt wurde
kit-bar-field = Suchen oder Befehl
kit-bar-placeholder = { $scope } oder / für Befehle
kit-settings-search = Einstellungen durchsuchen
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
kit-help = Hilfe
kit-commands-more = Mehr
kit-commands-more-of = Mehr: { $name }
kit-this-mac = Dieser Mac
kit-this-pc = Dieser PC
kit-this-device = Dieses Gerät
kit-this-computer = Dieser Computer
kit-bar-help-title = Befehle auflisten
kit-bar-shortcuts-title = Tastenkombinationen anzeigen
kit-arrive-too-large = { $name } ist zu groß ({ $size } MiB; erlaubt sind { $limit } MiB)
kit-arrive-not-text = { $name } ist keine Textdatei
kit-arrive-missing = { $name } gibt es nicht mehr
kit-arrive-not-a-file = { $name } ist ein Ordner, keine Datei
kit-arrive-unreadable = { $name } konnte nicht gelesen werden: { $why }
kit-edit-line-edit = Bearbeiten
kit-edit-line-edit-named = { $name } bearbeiten
kit-job-opening = Öffne { $name } ...
kit-job-calculating = Berechne { $name } ...
kit-job-saving = Speichere { $name } ...
kit-job-exporting = Exportiere { $name } ...
kit-job-importing = Importiere { $name } ...
kit-job-cancel = Abbrechen
kit-job-cancelled = Abgebrochen.
kit-job-out-of-time = Das hat zu lange gedauert und wurde abgebrochen.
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
ai-page-intro = Diese Modelle laufen auf diesem Gerät. Sie sortieren E-Mails und schreiben Besprechungsnotizen.
ai-page-intro-notes = Diese Modelle laufen auf diesem Gerät. Sie schreiben Besprechungsnotizen.
ai-model-unused = Wird nicht mehr verwendet und kann gelöscht werden.
ai-page-nothing-leaves = Mit diesen Modellen bleiben Ihre E-Mails und Besprechungen auf diesem Gerät.
ai-page-uses-disk = Die Modelle belegen { $size } auf diesem Gerät.
ai-page-time-phones = Die Zeiten unten gelten für einen Desktop-Computer. Auf einem Telefon dauert es länger, und große Modelle passen möglicherweise nicht in den Speicher.
ai-time-short = Zeit: 5 bis 15 Minuten für eine Besprechung von einer Stunde auf einem Computer mit 4 Kernen. Es läuft nach der Besprechung im Hintergrund.
ai-time-minutes = Zeit: 10 bis 30 Minuten für eine Besprechung von einer Stunde auf einem Computer mit 4 Kernen. Es läuft nach der Besprechung im Hintergrund.
ai-time-long = Besser, aber langsamer. Zeit: 20 bis 50 Minuten für eine Besprechung von einer Stunde auf einem Computer mit 4 Kernen. Es läuft nach der Besprechung im Hintergrund. Es braucht viel Speicher.
ai-setting-idle = Speicher nach so vielen Minuten ohne Nutzung freigeben
ai-setting-charging = Lange Aufgaben nur beim Laden ausführen
ai-role-classifier = Sortiert E-Mails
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
ai-download-ask = { $name } ({ $size }) herunterladen?
ai-unit-b = B
ai-unit-kb = KB
ai-unit-mb = MB
ai-unit-gb = GB
ai-error-no-consent = Dieser Download wurde nicht angefordert.
ai-error-not-installed = Das Modell ist nicht installiert.
ai-error-no-space = Nicht genug freier Speicherplatz auf dem Datenträger für dieses Modell.
ai-error-cancelled = Angehalten. Der geladene Teil bleibt erhalten.
ai-error-fetch = Der Download ist fehlgeschlagen. Später noch einmal versuchen.
ai-error-mismatch = Eine Datei des Modells ist beschädigt. Das Modell löschen und neu laden.
ai-error-catalog = Diese Version der App führt dieses Modell falsch auf. Diesen Fehler melden.
ai-error-disk = Das Modell konnte nicht auf dem Datenträger gespeichert werden.
ai-limit-idle = Auf { $used } statt { $asked } Minuten gesetzt.
ai-limit-ram = Kann auf diesem Gerät langsam laufen oder abbrechen. Gerade frei: { $used } MB Speicher.
ai-ram-needs = Braucht etwa { $size } freien Speicher.
ai-limit-mail = Eine lange E-Mail wurde nur bis zu den ersten { $used } von { $asked } Zeichen gelesen.
ai-limit-questions = Es wurden nur die ersten { $used } von { $asked } Fragen gestellt.
ai-limit-question-long = Eine Regel ist für das Modell zu lang ({ $asked } statt maximal { $used } Token).
ai-limit-text-tokens = Das Modell hat die ersten { $used } von { $asked } Token der E-Mail gelesen.
ai-limit-rules = Es werden nur die ersten { $used } von { $asked } Regeln benutzt.
ai-limit-rule-text = Eine Regel wurde auf { $used } ihrer { $asked } Zeichen gekürzt.
ai-limit-cache = Nur { $used } von { $asked } früheren Antworten bleiben gespeichert.
ai-limit-transcript = Es wurden nur die ersten { $used } von { $asked } Zeilen des Transkripts gelesen.
ai-limit-utterance = Ein Satz des Transkripts wurde auf { $used } seiner { $asked } Zeichen gekürzt.
ai-limit-speaker = Ein Name im Transkript wurde auf { $used } seiner { $asked } Zeichen gekürzt.
ai-limit-voices = Nur { $used } Stimmen dieses Anrufs können transkribiert werden ({ $asked } angefragt).
ai-limit-chunks = Die Besprechung ist lang. Nur die ersten { $used } von { $asked } Teilen wurden zusammengefasst.
ai-limit-input-chars = Der Text wurde auf die ersten { $used } Zeichen gekürzt. Er hatte { $asked }.
ai-job-downloading = Lade { $name } herunter ...
ai-job-checking = Prüfe { $name } ...
ai-note-checked = Alle Dateien sind vollständig und unbeschädigt.
ai-note-one-download = Warten, bis der laufende Download fertig ist.
ai-error-no-model = Zuerst ein Modell installieren, auf der Seite „KI auf diesem Gerät“.
ai-error-too-large = Der Text ist für das Modell zu groß ({ $asked } statt maximal { $used } Token).
ai-error-backend = Das Modell wurde mit einem Fehler beendet. Details stehen im Protokoll.
ai-error-runtime-missing = Die Datei { $file } für die KI auf diesem Gerät fehlt. Laden Sie die App erneut herunter. Gesucht wurde in: { $places }
ai-digest-malformed = Die Prüfsumme einer Datei ist ungültig.
ai-digest-unknown-algorithm = Die Dateiprüfsumme nutzt ein Verfahren, das diese Version nicht unterstützt.
ai-why-list-header = Die E-Mail hat einen { $name }-Header.
ai-why-calendar-part = Die E-Mail enthält eine Kalendereinladung.
ai-why-subject-word = Der Betreff enthält das Wort „{ $word }“.
ai-why-body-word = Der Text enthält das Wort „{ $word }“.
ai-why-no-cue = Nichts in dieser E-Mail passt zur Regel.
ai-why-automated = Ein Programm oder eine Mailingliste hat diese E-Mail gesendet, keine Person.
ai-why-model = Das Modell gab dem eine Wahrscheinlichkeit von { $p } Prozent. Die Regel verlangt { $needed } Prozent.
ai-why-no-model = Es ist kein Modell installiert, darum haben nur die Wörter entschieden.
ai-model-kev-0-6b = E-Mail-Sortierung (Kev 0.6B)
ai-model-qwen3-0-6b = Qwen3 0.6B (zu klein für gute Zusammenfassungen)
ai-model-qwen3-1-7b = Zusammenfassungen (Qwen3 1.7B)
ai-model-qwen3-4b = Bessere Zusammenfassungen (Qwen3 4B)
ai-summary-heading-summary = Zusammenfassung
ai-summary-heading-decisions = Entscheidungen
ai-summary-heading-actions = Aufgaben
ai-summary-heading-open = Offene Fragen
ai-summary-heading-links = Links aus dem Chat
ai-summary-heading-unverified = Diese Namen und Zahlen prüfen
ai-summary-footer-model = Auf diesem Gerät von { $model } geschrieben. Namen und Zahlen am Transkript prüfen.
ai-summary-footer-extractive = Diese Sätze stammen aus dem Transkript, ohne KI.
ai-summary-nothing = Noch keine Zusammenfassung vorhanden.
ai-language-english = Für englische E-Mails gemacht. Deutsche E-Mails werden nach Regeln und Wörtern sortiert.
ai-quality-kev-0-6b = Zuverlässig bei Rechnungen, Newslettern und Einladungen zu Besprechungen. Schwächer bei E-Mails, die eine Antwort brauchen, und bei persönlichen E-Mails.
ai-quality-qwen3-0-6b = Seine Notizen sind schlechter als eine Liste von Kernsätzen. Ein größeres Modell nehmen.
ai-quality-qwen3-1-7b = Findet etwa die Hälfte der Beschlüsse und ein Drittel der Aufgaben einer Besprechung. Es kann Personen nennen, die nicht im Transkript stehen. Die Notizen markieren sie als ungeprüft.
ai-quality-qwen3-4b = Findet mehr Aufgaben, etwa die Hälfte, und nennt weniger Personen, die nicht im Transkript stehen. Langsamer.
ai-remote-title = Andere Anbieter
ai-remote-intro = Einen externen KI-Anbieter mit eigenem API-Schlüssel verwenden. Text verlässt dieses Gerät, sobald unten Anbieter und Funktion aktiviert sind.
ai-remote-provider = Anbieter
ai-remote-custom = Anderer (OpenAI-kompatibel)
ai-remote-url = Adresse
ai-remote-model = Modell
ai-remote-key = Schlüssel
ai-remote-key-note = Der Schlüssel liegt im Schlüsselbund.
ai-remote-key-saved = Ein Schlüssel ist gespeichert.
ai-remote-key-none = Es ist kein Schlüssel gespeichert.
ai-remote-key-not-needed = Dieser Server braucht keinen Schlüssel. Nur auf diesem Computer verwenden.
ai-remote-need-key-first = Zuerst einen Schlüssel speichern.
ai-remote-use-mail = Meine E-Mails mit diesem Anbieter sortieren
ai-remote-use-meet = Meine Besprechungsnotizen mit diesem Anbieter schreiben
ai-remote-consent-mail = Wenn Sie das einschalten, wird der Text Ihrer E-Mails zum Sortieren an { $provider } gesendet. Er verlässt dieses Gerät. Es gelten die Bedingungen von { $provider }.
ai-remote-consent-meet = Wenn Sie das einschalten, wird das Transkript Ihrer Besprechungen zum Schreiben der Notizen an { $provider } gesendet. Es verlässt dieses Gerät. Es gelten die Bedingungen von { $provider }.
ai-remote-sent-to = Gesendet an { $provider }
ai-remote-test-ok = Die Verbindung funktioniert
ai-remote-error-no-key = Für diesen Anbieter ist kein Schlüssel gespeichert.
ai-remote-error-bad-url = Die Adresse ist keine Webadresse.
ai-remote-error-insecure = Ein Server auf einem anderen Computer muss mit https erreicht werden.
ai-remote-error-network = Der Anbieter war nicht erreichbar.
ai-remote-error-rejected = Der Anbieter hat den Schlüssel nicht angenommen.
ai-remote-error-limit = Der Anbieter meldet zu viele Anfragen oder kein Guthaben mehr.
ai-remote-error-status = Der Anbieter hat mit Status { $code } geantwortet.
ai-remote-error-format = Die Antwort des Anbieters konnte nicht gelesen werden. Modellnamen prüfen.
ai-remote-error-keyring = Der Schlüssel konnte im Schlüsselbund nicht gespeichert oder gelesen werden.
ai-button-save-key = Schlüssel speichern
ai-button-remove-key = Schlüssel entfernen
ai-button-test = Verbindung testen
ai-job-testing = Teste { $name } ...
ai-job-saving-key = Speichere den Schlüssel für { $name } ...
ai-job-removing-key = Entferne den Schlüssel für { $name } ...
ai-summary-footer-remote = Geschrieben von { $model } bei { $provider }. Das Transkript wurde dorthin gesendet. Namen und Zahlen am Transkript prüfen.

# ---- Rechtschreibung (spelling.rs), in jeder App dieselben Wörter ----
spell-title = Rechtschreibung
spell-check = Rechtschreibung prüfen
spell-language = Sprache
spell-language-all = Alle installierten
spell-language-de-de = Deutsch
spell-language-en-us = Englisch (USA)
spell-language-en-gb = Englisch (Großbritannien)
spell-download = Herunterladen
spell-stop = Abbrechen
spell-remove = Entfernen
spell-licence = Lizenz
spell-learn = Zum Wörterbuch hinzufügen
spell-ignore = Ignorieren
spell-menu-download = { $name } herunterladen ({ $size }, { $licence })
spell-menu-stop = { $name } abbrechen ({ $percent } %)
spell-job-loading = Lädt das Wörterbuch
spell-job-downloading = Lädt { $name } herunter
spell-error-dictionary = Das Wörterbuch kann nicht verwendet werden.
spell-error-damaged = Das Wörterbuch ist beschädigt. Laden Sie es erneut herunter.
spell-error-not-installed = Das Wörterbuch ist nicht installiert.
spell-error-mismatch = Der Download ist nicht die erwartete Datei.
spell-error-cancelled = Abgebrochen
spell-error-fetch = Download fehlgeschlagen
spell-error-busy = Eine andere App verwendet das Wörterbuch. Versuchen Sie es erneut.
spell-error-word = Dieses Wort kann nicht hinzugefügt werden.
spell-error-disk = Der Datenträger konnte nicht gelesen oder beschrieben werden.

## A report of abuse (AzChat, AzMeet)

kit-abuse-opened = Die Meldung steht in Ihrem Mailprogramm. Senden Sie sie dort an { $address }.
kit-abuse-no-mail = Kein Mailprogramm wurde geöffnet. Die Adresse ist { $address }.

## Die App wird ein zweites Mal gestartet (one_program)
kit-open-and-hangs = { $app } ist schon offen, antwortet aber nicht. Beenden Sie es zuerst und öffnen Sie es dann neu.
