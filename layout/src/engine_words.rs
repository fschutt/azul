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
    // the sidebar and its rail
    ("azul-sidebar-label", "Sidebar", "Seitenleiste"),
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

/// The word of `key` in `language` with its `{name}` places filled from `args`. A place no argument names stays as it is.
///
/// `None` for a key the engine has no word for (an app's own key).
#[must_use]
pub(crate) fn engine_text(key: &str, language: &str, args: &[(&str, WordArg<'_>)]) -> Option<String> {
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
