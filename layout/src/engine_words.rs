//! The words of the engine's OWN widgets: what a window control, a sidebar handle or a location bar tells assistive technology.
//!
//! A widget of the engine cannot ask the app for its words: an app may register no Fluent resources at all, and a screen reader
//! that reads the key itself ("azul-csd-close") is worse than one that reads English. So the widget declares a KEY
//! (`AzString::tr(key)` as an accessible name, a description, a tooltip title, a placeholder, an `aria-label`: the strings a node
//! DECLARES), and the window says it with the app's own message when the app's resources have one for the id (an app that wants
//! other words, or a language this table does not speak, defines the same id: its message wins), and with the word of this table
//! otherwise - English, or German for a `de` language ([`engine_word`]). Three readers say a key through the table, in this order:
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
    ("azul-sidebar-collapse", "Collapse the sidebar", "Seitenleiste einklappen"),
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
    ("azul-preview-title", "Preview", "Vorschau"),
    ("azul-preview-resize", "Resize", "Gr\u{00F6}\u{00DF}e \u{00E4}ndern"),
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

#[cfg(test)]
#[path = "engine_words_test.rs"]
mod engine_words_test;
