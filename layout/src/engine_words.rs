//! The words of the engine's OWN widgets: what a window control, a sidebar handle or a location bar tells assistive technology.
//!
//! A widget of the engine cannot ask the app for its words: an app may register no Fluent resources at all, and a screen reader
//! that reads the key itself ("azul-csd-close") is worse than one that reads English. So the widget declares a KEY
//! (`AzString::tr(key)` as an accessible name, a description, a tooltip title, a placeholder, an `aria-label`: the strings a node
//! DECLARES), and the window says it with the app's own message when the app's resources have one for the id (an app that wants
//! other words, or a language this table does not speak, defines the same id: its message wins), and with the word of this table
//! otherwise - English, or German for a `de` language ([`engine_word`]). A word may hold `{name}` places, which the node's arguments
//! (`Dom::with_fluent_args`) fill ([`engine_text`]): a count is written with the grouping of the language, `1,000` or `1.000`. Three readers say a key through the table, in this order:
//! the app's message of the id, the engine's row, the key: the accessibility tree and the element list of the phones (every
//! declared string: [`crate::window::LayoutWindow::update_a11y_tree`]), the DOM pass (a text node made with `AzString::tr`, in the
//! layout pass and again in place when the language changes, also in a window whose app registered no resources:
//! [`crate::fluent::translate_or_engine_word`]), and `CallbackInfo::translate` (the text a callback shows: a tooltip).
//!
//! # Adding a word
//!
//! One row of [`ENGINE_WORDS`]: `("azul-<widget>-<what>", "English", "Deutsch")`. The key names the widget and the part (`azul-csd-close`,
//! `azul-sidebar-collapse`), lower case and hyphens, always with the `azul-` prefix that an app's own keys do not carry. A row has both
//! languages by construction; the test beside this file goes red for an empty word, for a German word that is the English one left as it
//! was (name the key in its list of words both languages share when it is the same word), and for a key a widget says that has no row. A
//! widget that wants a per-instance override keeps a setter for it and passes the app's own words; this table is what it says otherwise.
//!
//! # A text made of several words
//!
//! A widget does not know the language when it builds its DOM, so a text such as "Tuesday, 23 June 2026" cannot be put together there.
//! It is written down instead ([`say`]): the text as it is, with the words of the table in its places ([`word`], [`word_with`]) and
//! whatever the app or the user wrote escaped ([`verbatim`]). The window puts it together when it says it, in every place that says a
//! key: a text node, a name, a description, `CallbackInfo::translate`. Each word of it is the app's own message of the id first.

/// `(key, English, German)`: every word of the engine's widgets.
static ENGINE_WORDS: &[(&str, &str, &str)] = &[
    ("azul-csd-close", "Close", "Schlie\u{00DF}en"),
    ("azul-csd-minimize", "Minimize", "Minimieren"),
    // the button's name does not know the window's frame (the glyph does, in its own view): both actions in one
    ("azul-csd-maximize-restore", "Maximize or restore", "Maximieren oder Wiederherstellen"),
    ("azul-csd-maximize", "Maximize", "Maximieren"),
    ("azul-csd-restore", "Restore", "Wiederherstellen"),
    // the window's one chevron at the left of the tab row: it names what a press does
    ("azul-tabs-content-show", "Show the tab content", "Tab-Inhalt anzeigen"),
    ("azul-tabs-content-hide", "Hide the tab content", "Tab-Inhalt ausblenden"),
    // the ribbon's chevron of a locked reveal: the band that opens on a hover stays open, or closes again
    ("azul-ribbon-reveal-close", "Close the tab content", "Tab-Inhalt schlie\u{00DF}en"),
    ("azul-ribbon-reveal-keep", "Keep the tab content open", "Tab-Inhalt offen halten"),
    // the sidebar, its rail and a phone's bar
    ("azul-sidebar-label", "Sidebar", "Seitenleiste"),
    ("azul-sidebar-menu", "Menu", "Men\u{00FC}"),
    ("azul-sidebar-show", "Show the sidebar", "Seitenleiste einblenden"),
    ("azul-sidebar-expand", "Expand the sidebar", "Seitenleiste ausklappen"),
    ("azul-sidebar-collapse", "Collapse sidebar", "Seitenleiste einklappen"),
    ("azul-sidebar-disclosure-expand", "Expand", "Aufklappen"),
    ("azul-sidebar-disclosure-collapse", "Collapse", "Zuklappen"),
    ("azul-sidebar-collaboration-off", "Activate collaboration", "Zusammenarbeit aktivieren"),
    ("azul-sidebar-collaboration-on", "Collaboration is on, turn it off", "Zusammenarbeit ist aktiv, ausschalten"),
    // the location block of the first tab
    ("azul-locbar-location", "Location", "Ort"),
    ("azul-locbar-edit", "Edit the location", "Ort bearbeiten"),
    ("azul-locbar-more", "More", "Mehr"),
    // the phone's quick-action sheet and the preview's grip
    ("azul-sheet-close", "Close", "Schlie\u{00DF}en"),
    ("azul-sheet-actions", "Actions", "Aktionen"),
    // the last line of a combobox list that holds more options than it builds
    (
        "azul-combobox-more-options",
        "The list is longer than shown. Type to narrow it.",
        "Die Liste ist l\u{00E4}nger als angezeigt. Zum Eingrenzen Text eingeben.",
    ),
    // the bubble of a marker on a cell of the cell grid, and what the grid says of a cell that has one
    ("azul-grid-marker-open", "Open", "\u{00D6}ffnen"),
    (
        "azul-grid-marker-hint",
        "This cell has an item attached. Press Alt and Down to open it.",
        "An dieser Zelle h\u{00E4}ngt ein Element. Mit Alt und Pfeil nach unten wird es ge\u{00F6}ffnet.",
    ),
    // the pen of a section of the thumbnail strip
    ("azul-thumbnails-section-rename", "Rename the section", "Abschnitt umbenennen"),
    // the node graph: the graph, a node's close button, and a port told as an input or an output
    ("azul-graph-label", "Node graph", "Knotendiagramm"),
    ("azul-graph-delete", "Delete the node", "Knoten l\u{00F6}schen"),
    ("azul-graph-input", "Input", "Eingang"),
    ("azul-graph-output", "Output", "Ausgang"),
    ("azul-preview-title", "Preview", "Vorschau"),
    ("azul-preview-resize", "Resize", "Gr\u{00F6}\u{00DF}e \u{00E4}ndern"),
    ("azul-preview-collapse", "Collapse", "Einklappen"),
    // the data table: a German word is a label, a noun or an infinitive, and needs no pronoun
    ("azul-table-filter", "Filter", "Filter"),
    ("azul-table-filter-of", "Filter {title}", "{title} filtern"),
    ("azul-table-sorting", "Sorting {rows} rows...", "{rows} Zeilen werden sortiert..."),
    ("azul-table-no-rows", "No rows", "Keine Zeilen"),
    ("azul-table-no-match", "No rows match the filters", "Keine Zeile passt zu den Filtern"),
    ("azul-table-copy-cut", "{copied} of {total} rows copied", "{copied} von {total} Zeilen kopiert"),
    ("azul-table-row-of", "Row {row} of {rows}", "Zeile {row} von {rows}"),
    ("azul-table-column-of", "Column {column} of {columns}", "Spalte {column} von {columns}"),
    ("azul-table-cursor", "Row {row} of {rows}, {title}", "Zeile {row} von {rows}, {title}"),
    ("azul-table-cursor-none", "{rows} rows", "{rows} Zeilen"),
    ("azul-table-select-row", "Select row {row}", "Zeile {row} ausw\u{00E4}hlen"),
    ("azul-table-select-all", "Select all rows", "Alle Zeilen ausw\u{00E4}hlen"),
    ("azul-table-select", "Select", "Auswahl"),
    ("azul-table-rows", "Rows", "Zeilen"),
    ("azul-table-columns", "Columns", "Spalten"),
    // the phones' element list: a box that covers other boxes and has some of them ticked (the header box of a table)
    ("azul-a11y-checked-mixed", "Partially checked", "Teilweise ausgew\u{00E4}hlt"),
    // the other states the phones' element list says in words: they have no flag on Android and no trait on iOS
    ("azul-a11y-expanded", "Expanded", "Aufgeklappt"),
    ("azul-a11y-collapsed", "Collapsed", "Zugeklappt"),
    ("azul-a11y-readonly", "Read only", "Schreibgesch\u{00FC}tzt"),
    ("azul-a11y-busy", "Busy", "Besch\u{00E4}ftigt"),
    ("azul-a11y-protected", "Protected", "Gesch\u{00FC}tzt"),
    ("azul-a11y-sorted-ascending", "Sorted ascending", "Aufsteigend sortiert"),
    ("azul-a11y-sorted-descending", "Sorted descending", "Absteigend sortiert"),
    ("azul-a11y-multiselectable", "Multiple selection", "Mehrfachauswahl"),
    // the sign of a message's kind (an alert, a toast, a strip)
    ("azul-kind-success", "Success", "Erfolg"),
    ("azul-kind-warning", "Warning", "Warnung"),
    ("azul-kind-danger", "Error", "Fehler"),
    // the words of the buttons more than one widget has
    ("azul-action-back", "Back", "Zur\u{00FC}ck"),
    ("azul-action-next", "Next", "Weiter"),
    ("azul-action-previous", "Prev", "Zur\u{00FC}ck"),
    ("azul-action-finish", "Finish", "Fertigstellen"),
    ("azul-action-close", "Close", "Schlie\u{00DF}en"),
    ("azul-action-close-of", "Close {name}", "{name} schlie\u{00DF}en"),
    ("azul-action-cancel", "Cancel", "Abbrechen"),
    ("azul-action-save", "Save", "Speichern"),
    ("azul-action-dont-save", "Don't Save", "Nicht speichern"),
    ("azul-action-apply", "Apply", "\u{00DC}bernehmen"),
    ("azul-action-browse", "Browse...", "Durchsuchen..."),
    ("azul-action-clear", "Clear", "Leeren"),
    ("azul-action-clear-search", "Clear search", "Suche leeren"),
    ("azul-action-menu-of", "{name} menu", "Men\u{00FC} {name}"),
    ("azul-action-options-of", "{name} options", "Optionen f\u{00FC}r {name}"),
    ("azul-action-remove-of", "Remove {name}", "{name} entfernen"),
    ("azul-action-refresh", "Refresh", "Aktualisieren"),
    ("azul-action-unpin", "Unpin", "L\u{00F6}sen"),
    ("azul-action-pin-of", "Pin {name}", "{name} anheften"),
    ("azul-action-unpin-of", "Unpin {name}", "{name} l\u{00F6}sen"),
    ("azul-action-more-options", "More options", "Weitere Optionen"),
    ("azul-action-choose-folder", "Choose a folder", "Ordner ausw\u{00E4}hlen"),
    ("azul-action-pick-color", "Pick color", "Farbe ausw\u{00E4}hlen"),
    ("azul-action-search-settings", "Search settings", "Einstellungen durchsuchen"),
    ("azul-action-press-shortcut", "Press a shortcut...", "Tastenkombination dr\u{00FC}cken..."),
    ("azul-state-none", "None", "Keine"),
    // the dialogs and the parts of a window
    ("azul-dialog-label", "Dialog", "Dialog"),
    ("azul-file-menu-label", "File", "Datei"),
    ("azul-address-label", "Address", "Adresse"),
    ("azul-address-hidden", "Hidden locations", "Ausgeblendete Orte"),
    ("azul-address-forward", "Forward", "Vorw\u{00E4}rts"),
    ("azul-address-recent", "Recent locations", "Zuletzt besuchte Orte"),
    ("azul-address-up", "Up", "Nach oben"),
    ("azul-backstage-info", "Info", "Informationen"),
    ("azul-backstage-new", "New", "Neu"),
    ("azul-backstage-open", "Open", "\u{00D6}ffnen"),
    ("azul-backstage-save-as", "Save As", "Speichern unter"),
    ("azul-backstage-print", "Print", "Drucken"),
    ("azul-backstage-share", "Share", "Freigeben"),
    ("azul-backstage-export", "Export", "Exportieren"),
    ("azul-backstage-account", "Account", "Konto"),
    ("azul-backstage-options", "Options", "Optionen"),
    ("azul-ribbon-gallery-previous", "Previous row", "Vorherige Zeile"),
    ("azul-ribbon-gallery-next", "Next row", "N\u{00E4}chste Zeile"),
    ("azul-ribbon-gallery-more", "More", "Mehr"),
    ("azul-split-divider", "Resize panes", "Bereichsgr\u{00F6}\u{00DF}e \u{00E4}ndern"),
    ("azul-toolbar-label", "Toolbar", "Symbolleiste"),
    ("azul-statusbar-zoom", "Zoom", "Zoom"),
    ("azul-sidebar-tools", "Tools", "Werkzeuge"),
    ("azul-tabs-overview", "Tabs", "Tabs"),
    ("azul-tabs-overview-count", "Tabs ({count})", "Tabs ({count})"),
    ("azul-tabs-new", "New tab", "Neuer Tab"),
    // the question before a window with unsaved changes closes
    ("azul-close-guard-question", "Save changes to \"{document}\"?", "\u{00C4}nderungen an \u{201E}{document}\u{201C} speichern?"),
    ("azul-close-guard-text", "Your changes will be lost if you don't save them.", "Nicht gespeicherte \u{00C4}nderungen gehen verloren."),
    // the same question before the window of a design closes
    ("azul-design-close-question", "Save your design?", "Entwurf speichern?"),
    ("azul-design-close-names", "Not saved: {names}", "Nicht gespeichert: {names}"),
    ("azul-design-close-different", "Not saved, changed elsewhere: {names}. Save in the editor.", "Nicht gespeichert, an anderer Stelle ge\u{00E4}ndert: {names}. Im Editor speichern."),
    ("azul-design-close-failed", "Could not be saved: {why}", "Speichern fehlgeschlagen: {why}"),
    ("azul-design-close-folder", "Choose a folder for the project", "Ordner f\u{00FC}r das Projekt ausw\u{00E4}hlen"),
    ("azul-design-close-no-folder", "Open a folder in the editor first.", "Zuerst im Editor einen Ordner \u{00F6}ffnen."),
    // the standard dialogs
    ("azul-about-credits", "Credits", "Mitwirkende"),
    ("azul-about-of", "About {name}", "\u{00DC}ber {name}"),
    ("azul-sign-in-user", "User name", "Benutzername"),
    ("azul-sign-in-password", "Password", "Passwort"),
    ("azul-sign-in-submit", "Sign in", "Anmelden"),
    ("azul-find-what", "Find what:", "Suchen nach:"),
    ("azul-find-replace-with", "Replace with:", "Ersetzen durch:"),
    ("azul-find-match-case", "Match case", "Gro\u{00DF}- und Kleinschreibung"),
    ("azul-find-whole-word", "Whole word", "Nur ganze W\u{00F6}rter"),
    ("azul-find-next", "Find next", "Weitersuchen"),
    ("azul-find-previous", "Find previous", "R\u{00FC}ckw\u{00E4}rts suchen"),
    ("azul-find-replace", "Replace", "Ersetzen"),
    ("azul-find-replace-all", "Replace all", "Alle ersetzen"),
    ("azul-find-label", "Find", "Suchen"),
    ("azul-find-and-replace-label", "Find and replace", "Suchen und ersetzen"),
    // the pages of a wizard
    ("azul-wizard-steps", "Steps", "Schritte"),
    ("azul-wizard-license-intro", "Please read the following license agreement.", "Lizenzvereinbarung:"),
    ("azul-wizard-license-accept", "I accept the terms of the license agreement", "Ich akzeptiere die Lizenzvereinbarung"),
    ("azul-wizard-license-label", "License agreement", "Lizenzvereinbarung"),
    (
        "azul-wizard-folder-intro",
        "Setup will install the program into the following folder.",
        "Das Programm wird in diesen Ordner installiert.",
    ),
    ("azul-wizard-folder-field", "Destination folder", "Zielordner"),
    ("azul-wizard-folder-title", "Choose the destination folder", "Zielordner ausw\u{00E4}hlen"),
    ("azul-wizard-space-short", "({needed} needed, {available} available)", "({needed} ben\u{00F6}tigt, {available} verf\u{00FC}gbar)"),
    ("azul-wizard-space-required", "Space required:", "Ben\u{00F6}tigter Speicherplatz:"),
    ("azul-wizard-space-available", "Space available:", "Verf\u{00FC}gbarer Speicherplatz:"),
    ("azul-wizard-components-intro", "Select the components to install.", "Zu installierende Komponenten ausw\u{00E4}hlen."),
    ("azul-wizard-components-label", "Components", "Komponenten"),
    ("azul-wizard-component-required", "Required", "Erforderlich"),
    (
        "azul-wizard-tasks-intro",
        "Select the additional tasks Setup should perform.",
        "Zus\u{00E4}tzliche Aufgaben f\u{00FC}r die Installation ausw\u{00E4}hlen.",
    ),
    (
        "azul-wizard-ready-intro",
        "Setup is ready to install. Review the settings, then click Install.",
        "Die Installation kann beginnen. Einstellungen pr\u{00FC}fen, dann auf Installieren klicken.",
    ),
    ("azul-wizard-summary-label", "Summary", "Zusammenfassung"),
    ("azul-wizard-installing", "Installing...", "Wird installiert..."),
    ("azul-wizard-details-show", "Show details", "Details anzeigen"),
    ("azul-wizard-details-hide", "Hide details", "Details ausblenden"),
    ("azul-wizard-details-label", "Details", "Details"),
    // the names of the widgets that show or take data
    ("azul-cell-grid-label", "Grid", "Raster"),
    ("azul-data-table-label", "Table", "Tabelle"),
    ("azul-canvas-label", "Canvas", "Zeichenfl\u{00E4}che"),
    ("azul-canvas-selected", "{selected} of {total} objects selected", "{selected} von {total} Objekten ausgew\u{00E4}hlt"),
    ("azul-code-label", "Code", "Code"),
    ("azul-code-lines", "Lines", "Zeilen"),
    ("azul-code-caret", "Line {line} of {lines}, byte {byte}", "Zeile {line} von {lines}, Byte {byte}"),
    ("azul-stepper-step", "step {step} of {steps}", "Schritt {step} von {steps}"),
    ("azul-data-table-unchecked", "The edit could not be checked.", "Die Eingabe konnte nicht gepr\u{00FC}ft werden."),
    ("azul-icon-grid-name", "Name", "Name"),
    ("azul-gauge-label", "Gauge", "Messanzeige"),
    ("azul-gauge-ok", "ok", "in Ordnung"),
    ("azul-gauge-warning", "warning", "Warnung"),
    ("azul-gauge-critical", "critical", "kritisch"),
    ("azul-icon-grid-selected", "{selected} of {total} selected", "{selected} von {total} ausgew\u{00E4}hlt"),
    ("azul-icon-grid-label", "Items", "Elemente"),
    ("azul-map-east", "E", "O"),
    ("azul-map-zoom-level", "zoom {zoom}", "Zoomstufe {zoom}"),
    ("azul-map-label", "Map", "Karte"),
    ("azul-terminal-label", "Terminal", "Terminal"),
    ("azul-terminal-follow", "Follow the output", "Der Ausgabe folgen"),
    ("azul-terminal-new-line", "1 new line", "1 neue Zeile"),
    ("azul-terminal-new-lines", "{count} new lines", "{count} neue Zeilen"),
    ("azul-thumbnails-label", "Thumbnails", "Miniaturansichten"),
    ("azul-tokens-label", "Tokens", "Eintr\u{00E4}ge"),
    ("azul-tokens-suggestions", "Suggestions", "Vorschl\u{00E4}ge"),
    ("azul-timeline-label", "Timeline", "Zeitleiste"),
    ("azul-timeline-show", "Show {name}", "{name} einblenden"),
    ("azul-timeline-hide", "Hide {name}", "{name} ausblenden"),
    ("azul-timeline-unmute", "Unmute {name}", "Ton von {name} einschalten"),
    ("azul-timeline-mute", "Mute {name}", "Ton von {name} ausschalten"),
    ("azul-timeline-unlock", "Unlock {name}", "{name} entsperren"),
    ("azul-timeline-lock", "Lock {name}", "{name} sperren"),
    ("azul-timeline-clip", "{clip}, {start} to {end}, {track}", "{clip}, {start} bis {end}, {track}"),
    ("azul-todo-label", "To-Do bar", "Aufgabenleiste"),
    ("azul-todo-empty", "No upcoming appointments.", "Keine anstehenden Termine."),
    ("azul-todo-calendar", "Calendar", "Kalender"),
    ("azul-list-arrange", "Arrange by:", "Anordnen nach:"),
    ("azul-list-date", "Date", "Datum"),
    ("azul-list-newest", "Newest on top", "Neueste oben"),
    ("azul-list-flag", "Flag", "Kennzeichnen"),
    ("azul-list-unflag", "Unflag", "Kennzeichnung entfernen"),
    ("azul-disk-free", "{free} free of {total}", "{free} von {total} frei"),
    // the fields
    ("azul-shortcut-label", "Shortcut", "Tastenkombination"),
    ("azul-path-label", "Folder", "Ordner"),
    ("azul-path-opens-folder", "Opens a folder picker", "\u{00D6}ffnet eine Ordnerauswahl"),
    ("azul-path-opens-file", "Opens a file picker", "\u{00D6}ffnet eine Dateiauswahl"),
    ("azul-file-select", "Select File...", "Datei ausw\u{00E4}hlen..."),
    ("azul-file-select-title", "Select File", "Datei ausw\u{00E4}hlen"),
    ("azul-file-count", "{count} files", "{count} Dateien"),
    ("azul-money-amount", "Amount ({currency})", "Betrag ({currency})"),
    ("azul-reference-searching", "Searching...", "Suche l\u{00E4}uft..."),
    ("azul-reference-none", "No matches", "Keine Treffer"),
    ("azul-reference-more", "{count} more - type to narrow", "{count} weitere - zum Eingrenzen Text eingeben"),
    ("azul-color-plane", "Saturation and brightness", "S\u{00E4}ttigung und Helligkeit"),
    ("azul-color-plane-value", "saturation {saturation}%, brightness {brightness}%", "S\u{00E4}ttigung {saturation} %, Helligkeit {brightness} %"),
    ("azul-color-hue", "Hue", "Farbton"),
    ("azul-color-opacity", "Opacity", "Deckkraft"),
    ("azul-color-current", "Current colour", "Aktuelle Farbe"),
    ("azul-color-hex", "Hex colour", "Hexadezimaler Farbwert"),
    ("azul-color-from-screen", "Pick a colour from the screen", "Farbe vom Bildschirm aufnehmen"),
    ("azul-color-red", "Red", "Rot"),
    ("azul-color-green", "Green", "Gr\u{00FC}n"),
    ("azul-color-blue", "Blue", "Blau"),
    ("azul-color-tear-off", "Drag to tear off", "Zum Abl\u{00F6}sen ziehen"),
    ("azul-color-label", "Colour picker", "Farbauswahl"),
    // the media controls
    ("azul-media-shuffle-on", "Shuffle on", "Zufallswiedergabe ein"),
    ("azul-media-shuffle-off", "Shuffle off", "Zufallswiedergabe aus"),
    ("azul-media-previous", "Previous", "Vorheriger Titel"),
    ("azul-media-next", "Next", "N\u{00E4}chster Titel"),
    ("azul-media-back", "Back 15 seconds", "15 Sekunden zur\u{00FC}ck"),
    ("azul-media-forward", "Forward 30 seconds", "30 Sekunden vor"),
    ("azul-media-play", "Play", "Wiedergabe"),
    ("azul-media-pause", "Pause", "Pause"),
    ("azul-media-repeat-off", "Repeat off", "Wiederholung aus"),
    ("azul-media-repeat-all", "Repeat all", "Alle wiederholen"),
    ("azul-media-repeat-one", "Repeat one", "Titel wiederholen"),
    ("azul-media-position", "{position} of {duration}", "{position} von {duration}"),
    ("azul-media-volume", "Volume", "Lautst\u{00E4}rke"),
    // the text editor
    ("azul-editor-label", "Text", "Text"),
    ("azul-editor-check", "Check", "Abhaken"),
    ("azul-editor-uncheck", "Uncheck", "Haken entfernen"),
    ("azul-editor-image", "Image", "Bild"),
    ("azul-editor-image-of", "Image: {name}", "Bild: {name}"),
    ("azul-editor-bold", "Bold", "Fett"),
    ("azul-editor-italic", "Italic", "Kursiv"),
    ("azul-editor-underline", "Underline", "Unterstrichen"),
    ("azul-editor-strike", "Strikethrough", "Durchgestrichen"),
    ("azul-editor-code", "Code", "Code"),
    ("azul-editor-bullets", "Bullets", "Aufz\u{00E4}hlung"),
    ("azul-editor-numbering", "Numbering", "Nummerierung"),
    ("azul-editor-checklist", "Checklist", "Checkliste"),
    ("azul-editor-quote", "Quote", "Zitat"),
    ("azul-editor-code-block", "Code block", "Codeblock"),
    ("azul-editor-rule", "Rule", "Trennlinie"),
    ("azul-editor-outdent", "Outdent", "Einzug verkleinern"),
    ("azul-editor-indent", "Indent", "Einzug vergr\u{00F6}\u{00DF}ern"),
    ("azul-editor-left", "Left", "Links"),
    ("azul-editor-center", "Center", "Zentriert"),
    ("azul-editor-right", "Right", "Rechts"),
    ("azul-editor-justify", "Justify", "Blocksatz"),
    ("azul-editor-undo", "Undo", "R\u{00FC}ckg\u{00E4}ngig"),
    ("azul-editor-redo", "Redo", "Wiederholen"),
    ("azul-editor-row", "Row", "Zeile"),
    ("azul-editor-row-resize", "Resize row", "Zeilenh\u{00F6}he \u{00E4}ndern"),
    ("azul-editor-column-resize", "Resize column", "Spaltenbreite \u{00E4}ndern"),
    ("azul-editor-column-add", "Add column", "Spalte hinzuf\u{00FC}gen"),
    ("azul-editor-row-add", "Add row", "Zeile hinzuf\u{00FC}gen"),
    // the regions of the window shells
    ("azul-shell-navigation", "Navigation", "Navigation"),
    ("azul-shell-content", "Content", "Inhalt"),
    ("azul-shell-preview", "Preview", "Vorschau"),
    ("azul-shell-details", "Details", "Details"),
    ("azul-shell-call-controls", "Call controls", "Anrufsteuerung"),
    ("azul-shell-participants", "Participants", "Teilnehmende"),
    ("azul-shell-panel", "Panel", "Bereich"),
    ("azul-shell-tool-options", "Tool options", "Werkzeugoptionen"),
    ("azul-shell-tools", "Tools", "Werkzeuge"),
    ("azul-shell-panels", "Panels", "Bereiche"),
    ("azul-shell-drawer", "Drawer", "Ablage"),
    ("azul-shell-activity-bar", "Activity bar", "Aktivit\u{00E4}tsleiste"),
    ("azul-shell-side-bar", "Side bar", "Seitenleiste"),
    ("azul-shell-editor", "Editor", "Editor"),
    ("azul-shell-document", "Document", "Dokument"),
    ("azul-shell-side-pane", "Side pane", "Seitenbereich"),
    ("azul-shell-library", "Library", "Bibliothek"),
    ("azul-shell-list", "List", "Liste"),
    ("azul-shell-reading-pane", "Reading pane", "Lesebereich"),
    ("azul-shell-records", "Records", "Datens\u{00E4}tze"),
    ("azul-shell-record", "Record", "Datensatz"),
    ("azul-shell-media", "Media", "Medien"),
    ("azul-shell-source", "Source", "Quelle"),
    ("azul-shell-program", "Program", "Programm"),
    ("azul-shell-inspector", "Inspector", "Eigenschaften"),
    ("azul-shell-modules", "Modules", "Module"),
    ("azul-shell-navigation-expand", "Expand the navigation pane", "Navigationsbereich ausklappen"),
    ("azul-shell-navigation-collapse", "Collapse the navigation pane", "Navigationsbereich einklappen"),
    ("azul-palette-label", "Command palette", "Befehlspalette"),
    ("azul-palette-field", "Command", "Befehl"),
    ("azul-palette-list", "Commands", "Befehle"),
    ("azul-palette-none", "No matching commands", "Keine passenden Befehle"),
    ("azul-palette-more", "{count} more matches: type to narrow the list", "{count} weitere Treffer: zum Eingrenzen Text eingeben"),
    ("azul-settings-restore", "Restore defaults", "Standardwerte wiederherstellen"),
    ("azul-settings-restart", "Requires restart", "Neustart erforderlich"),
    ("azul-settings-restart-notice", "Restart to apply some changes.", "Einige \u{00C4}nderungen gelten nach einem Neustart."),
    ("azul-settings-none", "No settings match the search.", "Keine Einstellung passt zur Suche."),
    ("azul-settings-modified", "Modified", "Ge\u{00E4}ndert"),
    ("azul-settings-categories", "Settings categories", "Einstellungskategorien"),
    // the dates: a German day has a dot behind it
    ("azul-date-month-1", "January", "Januar"),
    ("azul-date-month-2", "February", "Februar"),
    ("azul-date-month-3", "March", "M\u{00E4}rz"),
    ("azul-date-month-4", "April", "April"),
    ("azul-date-month-5", "May", "Mai"),
    ("azul-date-month-6", "June", "Juni"),
    ("azul-date-month-7", "July", "Juli"),
    ("azul-date-month-8", "August", "August"),
    ("azul-date-month-9", "September", "September"),
    ("azul-date-month-10", "October", "Oktober"),
    ("azul-date-month-11", "November", "November"),
    ("azul-date-month-12", "December", "Dezember"),
    ("azul-date-month-short-1", "Jan", "Jan"),
    ("azul-date-month-short-2", "Feb", "Feb"),
    ("azul-date-month-short-3", "Mar", "M\u{00E4}r"),
    ("azul-date-month-short-4", "Apr", "Apr"),
    ("azul-date-month-short-5", "May", "Mai"),
    ("azul-date-month-short-6", "Jun", "Jun"),
    ("azul-date-month-short-7", "Jul", "Jul"),
    ("azul-date-month-short-8", "Aug", "Aug"),
    ("azul-date-month-short-9", "Sep", "Sep"),
    ("azul-date-month-short-10", "Oct", "Okt"),
    ("azul-date-month-short-11", "Nov", "Nov"),
    ("azul-date-month-short-12", "Dec", "Dez"),
    ("azul-date-weekday-0", "Sunday", "Sonntag"),
    ("azul-date-weekday-1", "Monday", "Montag"),
    ("azul-date-weekday-2", "Tuesday", "Dienstag"),
    ("azul-date-weekday-3", "Wednesday", "Mittwoch"),
    ("azul-date-weekday-4", "Thursday", "Donnerstag"),
    ("azul-date-weekday-5", "Friday", "Freitag"),
    ("azul-date-weekday-6", "Saturday", "Samstag"),
    ("azul-date-weekday-short-0", "Su", "So"),
    ("azul-date-weekday-short-1", "Mo", "Mo"),
    ("azul-date-weekday-short-2", "Tu", "Di"),
    ("azul-date-weekday-short-3", "We", "Mi"),
    ("azul-date-weekday-short-4", "Th", "Do"),
    ("azul-date-weekday-short-5", "Fr", "Fr"),
    ("azul-date-weekday-short-6", "Sa", "Sa"),
    ("azul-date-day", "{day}", "{day}."),
    ("azul-date-is-today", ", today", ", heute"),
    ("azul-date-label", "Date", "Datum"),
    ("azul-time-label", "Time", "Uhrzeit"),
    ("azul-date-previous-month", "Previous month", "Vorheriger Monat"),
    ("azul-date-next-month", "Next month", "N\u{00E4}chster Monat"),
    ("azul-date-previous-year", "Previous year", "Vorheriges Jahr"),
    ("azul-date-next-year", "Next year", "N\u{00E4}chstes Jahr"),
    ("azul-range-presets", "Presets", "Zeitr\u{00E4}ume"),
    ("azul-range-today", "Today", "Heute"),
    ("azul-range-yesterday", "Yesterday", "Gestern"),
    ("azul-range-last-7-days", "Last 7 days", "Letzte 7 Tage"),
    ("azul-range-last-30-days", "Last 30 days", "Letzte 30 Tage"),
    ("azul-range-this-week", "This week", "Diese Woche"),
    ("azul-range-last-week", "Last week", "Letzte Woche"),
    ("azul-range-this-month", "This month", "Dieser Monat"),
    ("azul-range-last-month", "Last month", "Letzter Monat"),
    ("azul-range-this-year", "This year", "Dieses Jahr"),
    ("azul-range-last-year", "Last year", "Letztes Jahr"),
    // how often a date repeats
    ("azul-repeat-label", "Repeat", "Wiederholung"),
    ("azul-repeat-repeats", "Repeats", "Wiederholen"),
    ("azul-repeat-never", "Never", "Nie"),
    ("azul-repeat-daily", "Daily", "T\u{00E4}glich"),
    ("azul-repeat-weekly", "Weekly", "W\u{00F6}chentlich"),
    ("azul-repeat-monthly", "Monthly", "Monatlich"),
    ("azul-repeat-yearly", "Yearly", "J\u{00E4}hrlich"),
    ("azul-repeat-every", "Every", "Abstand"),
    ("azul-repeat-every-label", "Repeat every", "Intervall"),
    ("azul-repeat-day", "day", "Tag"),
    ("azul-repeat-days", "days", "Tage"),
    ("azul-repeat-week", "week", "Woche"),
    ("azul-repeat-weeks", "weeks", "Wochen"),
    ("azul-repeat-month", "month", "Monat"),
    ("azul-repeat-months", "months", "Monate"),
    ("azul-repeat-year", "year", "Jahr"),
    ("azul-repeat-years", "years", "Jahre"),
    ("azul-repeat-on-day-small", "on day {day}", "am {day}. Tag"),
    ("azul-repeat-on-day", "On day {day}", "Am {day}. Tag"),
    ("azul-repeat-first", "On the first", "Am ersten"),
    ("azul-repeat-second", "On the second", "Am zweiten"),
    ("azul-repeat-third", "On the third", "Am dritten"),
    ("azul-repeat-fourth", "On the fourth", "Am vierten"),
    ("azul-repeat-last", "On the last", "Am letzten"),
    ("azul-repeat-on", "On", "Am"),
    ("azul-repeat-ends", "Ends", "Endet"),
    ("azul-repeat-end-after", "After", "Nach"),
    ("azul-repeat-end-on", "On", "Am"),
    ("azul-repeat-count", "Number of times", "Anzahl der Wiederholungen"),
    ("azul-repeat-time", "time", "Mal"),
    ("azul-repeat-times", "times", "Mal"),
    ("azul-repeat-until", "Last date", "Letztes Datum"),
    ("azul-repeat-from-completion", "Repeat from the day it is completed", "Ab dem Tag der Erledigung wiederholen"),
    // the time picker
    ("azul-time-hour", "Hour", "Stunde"),
    ("azul-time-minute", "Minute", "Minute"),
    ("azul-time-more-hours", "Increase hour", "Stunde erh\u{00F6}hen"),
    ("azul-time-fewer-hours", "Decrease hour", "Stunde verringern"),
    ("azul-time-more-minutes", "Increase minute", "Minute erh\u{00F6}hen"),
    ("azul-time-fewer-minutes", "Decrease minute", "Minute verringern"),
    // the charts: what a screen reader hears of one, and its table
    ("azul-chart-label", "Chart", "Diagramm"),
    ("azul-chart-line", "line chart", "Liniendiagramm"),
    ("azul-chart-area", "area chart", "Fl\u{00E4}chendiagramm"),
    ("azul-chart-bar", "bar chart", "Balkendiagramm"),
    ("azul-chart-stacked-bar", "stacked bar chart", "Gestapeltes Balkendiagramm"),
    ("azul-chart-scatter", "scatter chart", "Punktdiagramm"),
    ("azul-chart-pie", "pie chart", "Kreisdiagramm"),
    ("azul-chart-donut", "donut chart", "Ringdiagramm"),
    ("azul-chart-of-categories", " of {count} categories", ", Kategorien: {count}"),
    ("azul-chart-of-series", " of {count} series", ", Datenreihen: {count}"),
    ("azul-chart-over-categories", " over {count} categories, {first} to {last}", ", Kategorien: {count}, {first} bis {last}"),
    ("azul-chart-x-range", ", x from {first} to {last}", ", x von {first} bis {last}"),
    ("azul-chart-hidden", " (hidden)", " (ausgeblendet)"),
    ("azul-chart-stats", "{count} points, lowest {low}, highest {high}", "Punkte: {count}, niedrigster {low}, h\u{00F6}chster {high}"),
    ("azul-chart-last", ", last {last}", ", letzter {last}"),
    ("azul-chart-no-values", "no values", "keine Werte"),
    ("azul-chart-more-series", ". And {count} more series", ". Weitere Datenreihen: {count}"),
    ("azul-chart-guide", ". guide {name} at {value}", ". Hilfslinie {name} bei {value}"),
    ("azul-chart-legend-shown", "{name}, shown", "{name}, eingeblendet"),
    ("azul-chart-legend-hidden", "{name}, hidden", "{name}, ausgeblendet"),
    ("azul-chart-other", "Other", "Sonstige"),
    ("azul-chart-data-label", "Chart data", "Diagrammdaten"),
    ("azul-chart-data-of", "{name} data", "Daten zu {name}"),
    ("azul-chart-category", "Category", "Kategorie"),
    ("azul-chart-value", "Value", "Wert"),
    ("azul-chart-share", "Share", "Anteil"),
    ("azul-chart-series", "Series", "Datenreihe"),
    ("azul-chart-points", "Points", "Punkte"),
    ("azul-chart-lowest", "Lowest", "Niedrigster"),
    ("azul-chart-highest", "Highest", "H\u{00F6}chster"),
    ("azul-chart-mean", "Mean", "Mittelwert"),
    ("azul-chart-series-last", "Last", "Letzter"),
    ("azul-preview-details-of", "Details: {name}", "Details: {name}"),
    // the place of an item in a long list that builds a window of its rows
    ("azul-a11y-position-in-set", "{position} of {total}", "{position} von {total}"),
];

/// The engine's word for `key` in `language` (a BCP 47 tag: `de-DE`): German for a `de` language, English for every other one;
/// `None` for a key the engine has no word for (an app's own key).
///
/// A pure function over the static table: no state, no lookup order beyond the row.
#[must_use]
pub(crate) fn engine_word(key: &str, language: &str) -> Option<&'static str> {
    let (_, english, german) = ENGINE_WORDS.iter().find(|(name, _, _)| *name == key)?;
    let primary = language.split(['-', '_']).next().unwrap_or_default();
    Some(if primary.eq_ignore_ascii_case("de") { *german } else { *english })
}

/// What a `{name}` place of a word stands for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum WordArg<'a> {
    /// A text, written as it is.
    Text(&'a str),
    /// A count, written with the grouping of the language.
    Number(i64),
    /// A fraction, written as Rust writes it.
    Float(f32),
}

/// The places of a node's arguments (`Dom::with_fluent_args`), as the words fill them.
#[must_use]
pub(crate) fn word_args(args: Option<&azul_core::dom::FluentArgKVVec>) -> Vec<(&str, WordArg<'_>)> {
    args.map_or_else(Vec::new, |args| {
        args.as_slice()
            .iter()
            .map(|arg| {
                let value = match &arg.value {
                    azul_core::dom::FluentArg::String(text) => WordArg::Text(text.as_str()),
                    azul_core::dom::FluentArg::I32(number) => WordArg::Number(i64::from(*number)),
                    azul_core::dom::FluentArg::F32(fraction) => WordArg::Float(*fraction),
                };
                (arg.key.as_str(), value)
            })
            .collect()
    })
}

/// Whether `language` (a BCP 47 tag) is German.
fn is_german(language: &str) -> bool {
    language.split(['-', '_']).next().unwrap_or_default().eq_ignore_ascii_case("de")
}

/// `number` with the grouping of `language`: a dot in German (`1.000`), a comma in every other language (`1,000`).
fn grouped(number: i64, language: &str) -> String {
    let digits = number.unsigned_abs().to_string();
    let separator = if is_german(language) { '.' } else { ',' };
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if number < 0 {
        out.push('-');
    }
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(digit);
    }
    out
}

/// What the key of a composed text begins with ([`say`]).
const COMPOSED: &str = "azul-say:";

/// `AzString::tr` of a key that is there at compile time, for the constructors that are `const`.
#[cfg(feature = "widgets")]
#[must_use]
pub(crate) const fn key(key: &'static str) -> azul_css::corety::AzString {
    let mut text = azul_css::corety::AzString::from_const_str(key);
    text.set_localizable(true);
    text
}

/// `text`, a text with words of the table in it ([`word`], [`word_with`]; what is no word goes through [`verbatim`]), as a string
/// the window says in its language.
#[cfg(feature = "widgets")]
#[must_use]
pub(crate) fn say(text: &str) -> azul_css::corety::AzString {
    azul_css::corety::AzString::tr(&alloc::format!("{COMPOSED}{text}"))
}

/// The word of `key` as a part of a composed text.
#[cfg(feature = "widgets")]
#[must_use]
pub(crate) fn word(key: &str) -> String {
    alloc::format!("[{key}]")
}

/// The word of `key` as a part of a composed text, its `{name}` places filled from `args`.
#[cfg(feature = "widgets")]
#[must_use]
pub(crate) fn word_with(key: &str, args: &[(&str, WordArg<'_>)]) -> String {
    use core::fmt::Write as _;

    let mut out = alloc::format!("[{key}");
    for (name, value) in args {
        let _ = match value {
            WordArg::Text(text) => write!(out, "|{name}={}", verbatim(text)),
            WordArg::Number(number) => write!(out, "|#{name}={number}"),
            WordArg::Float(fraction) => write!(out, "|{name}={fraction}"),
        };
    }
    out.push(']');
    out
}

/// `text` as a part of a composed text that is no word: what the app or the user wrote, kept as it is.
#[cfg(feature = "widgets")]
#[must_use]
pub(crate) fn verbatim(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '\\' | '[' | ']' | '|') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `text` as a part of a composed text, whoever wrote it: a word where it is a key (a label a widget has by default, or a message of
/// the app's own), else the text itself.
#[cfg(feature = "widgets")]
#[must_use]
pub(crate) fn part(text: &azul_css::corety::AzString) -> String {
    match text.as_str().strip_prefix(COMPOSED) {
        Some(composed) if text.is_localizable() => composed.to_string(),
        _ if text.is_localizable() => word(text.as_str()),
        _ => verbatim(text.as_str()),
    }
}

/// Puts a composed text together: each of its words is what `lookup` answers for the key and its arguments, or the key where it
/// answers nothing. `None` when `key` is no composed text.
pub(crate) fn compose(key: &str, mut lookup: impl FnMut(&str, &[(&str, WordArg<'_>)]) -> Option<String>) -> Option<String> {
    let mut rest = key.strip_prefix(COMPOSED)?.chars();
    let mut out = String::with_capacity(key.len());
    while let Some(c) = rest.next() {
        match c {
            '\\' => out.extend(rest.next()),
            '[' => {
                // the key, then `name=value` parts, up to the closing bracket (or the end of a text that lost it)
                let mut parts = alloc::vec![String::new()];
                while let Some(c) = rest.next() {
                    match c {
                        ']' => break,
                        '|' => parts.push(String::new()),
                        c => {
                            let c = if c == '\\' { rest.next() } else { Some(c) };
                            if let Some(part) = parts.last_mut() {
                                part.extend(c);
                            }
                        }
                    }
                }
                let args: Vec<(&str, WordArg<'_>)> = parts[1..]
                    .iter()
                    .filter_map(|part| part.split_once('='))
                    .map(|(name, value)| match (name.strip_prefix('#'), value.parse::<i64>()) {
                        (Some(name), Ok(number)) => (name, WordArg::Number(number)),
                        _ => (name, WordArg::Text(value)),
                    })
                    .collect();
                match lookup(&parts[0], &args) {
                    Some(said) => out.push_str(&said),
                    None => out.push_str(&parts[0]),
                }
            }
            c => out.push(c),
        }
    }
    Some(out)
}

/// `text` in English, as a window with no resources says it: for a function of the public API that answers a plain text, and for a
/// size that is worked out before the window says the text.
#[cfg(feature = "widgets")]
#[must_use]
pub(crate) fn in_english(text: &azul_css::corety::AzString) -> String {
    if text.is_localizable() {
        engine_text(text.as_str(), "en", &[]).unwrap_or_else(|| text.as_str().to_string())
    } else {
        text.as_str().to_string()
    }
}

/// The word of `key` in `language` with its `{name}` places filled from `args`, or the composed text `key` is ([`say`]). A place no
/// argument names stays as it is.
///
/// `None` for a key the engine has no word for (an app's own key).
#[must_use]
pub(crate) fn engine_text(key: &str, language: &str, args: &[(&str, WordArg<'_>)]) -> Option<String> {
    if let Some(said) = compose(key, |key, args| engine_text(key, language, args)) {
        return Some(said);
    }
    let template = engine_word(key, language)?;
    let mut out = String::with_capacity(template.len() + 8);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let named = after.find('}').and_then(|close| {
            let name = &after[..close];
            args.iter().find(|(arg, _)| *arg == name).map(|(_, value)| (close, *value))
        });
        if let Some((close, value)) = named {
            match value {
                WordArg::Text(text) => out.push_str(text),
                WordArg::Number(number) => out.push_str(&grouped(number, language)),
                WordArg::Float(fraction) => out.push_str(&fraction.to_string()),
            }
            rest = &after[close + 1..];
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    Some(out)
}

/// A build without the `fluent` feature has no localizer, and its DOM pass would leave the key of every word of the engine on the
/// screen. This pass says the engine's words in place of the keys: the text nodes made with `AzString::tr` whose key is a word of
/// [`ENGINE_WORDS`], with the arguments of the node or of its parent (the rule of the Fluent pass).
#[cfg(not(feature = "fluent"))]
pub(crate) fn say_engine_words_in_dom(dom: &mut azul_core::dom::Dom, language: &str) {
    say_in_subtree(dom, language, None);
}

#[cfg(not(feature = "fluent"))]
fn say_in_subtree(dom: &mut azul_core::dom::Dom, language: &str, parent_args: Option<&azul_core::dom::FluentArgKVVec>) {
    use azul_core::dom::NodeType;

    let own_args = dom.root.fluent_args.as_deref().or(parent_args).cloned();
    let said = match &dom.root.node_type {
        NodeType::Text(text) if text.as_ref().is_localizable() => {
            let key = text.as_ref().as_str().to_string();
            engine_text(&key, language, &word_args(own_args.as_ref())).map(|said| (key, said))
        }
        _ => None,
    };
    if let Some((key, said)) = said {
        let said = azul_css::input_chars::normalize_input_az_string(azul_css::corety::AzString::from(said));
        dom.root.set_node_type(NodeType::Text(azul_css::css::BoxOrStatic::heap(said)));
        dom.root.set_localization_key(Some(azul_css::corety::AzString::from(key)));
    }
    let args_for_children = dom.root.fluent_args.as_deref().cloned();
    for child in dom.children.as_mut() {
        say_in_subtree(child, language, args_for_children.as_ref());
    }
}

/// [`say_engine_words_in_dom`] for a DOM that is laid out already: the words of the engine are said again in `language`, in place, for
/// the text nodes that hold a key or remember the key an earlier pass said (what a change of the window's language runs, with no
/// `layout()` call). A text of another key is left as it is. Returns whether any text changed: the caller owes the relayout.
#[cfg(not(feature = "fluent"))]
pub(crate) fn say_engine_words_in_styled_dom(styled_dom: &mut azul_core::styled_dom::StyledDom, language: &str) -> bool {
    use azul_core::dom::NodeType;

    let parents: Vec<Option<usize>> = styled_dom
        .node_hierarchy
        .as_ref()
        .iter()
        .map(|item| item.parent_id().map(|parent| parent.index()))
        .collect();
    let nodes = styled_dom.node_data.as_mut();
    let mut changed = false;
    for at in 0..nodes.len() {
        let key = match nodes[at].get_node_type() {
            NodeType::Text(text) if text.as_ref().is_localizable() => text.as_ref().as_str().to_string(),
            NodeType::Text(_) => match nodes[at].get_localization_key() {
                Some(key) => key.as_str().to_string(),
                None => continue,
            },
            _ => continue,
        };
        let parent_args = parents
            .get(at)
            .copied()
            .flatten()
            .and_then(|parent| nodes.get(parent))
            .and_then(|parent| parent.fluent_args.as_deref());
        let Some(said) = engine_text(&key, language, &word_args(nodes[at].fluent_args.as_deref().or(parent_args))) else {
            continue;
        };
        let said = azul_css::input_chars::normalize_input_az_string(azul_css::corety::AzString::from(said));
        let node = &mut nodes[at];
        let unchanged = match node.get_node_type() {
            NodeType::Text(text) => !text.as_ref().is_localizable() && text.as_ref().as_str() == said.as_str(),
            _ => false,
        };
        node.set_localization_key(Some(azul_css::corety::AzString::from(key)));
        if !unchanged {
            node.set_node_type(NodeType::Text(azul_css::css::BoxOrStatic::heap(said)));
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
#[path = "engine_words_test.rs"]
mod engine_words_test;
