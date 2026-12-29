//! The engine's own words: both languages for every key, the language chosen by its primary tag, and every key a
//! widget says is a word of the table (and every word is said by a widget).

use super::*;

/// The sources of the widgets, and of the parts of a window the engine draws itself.
fn widget_sources() -> Vec<(String, String)> {
    fn walk(dir: &std::path::Path, out: &mut Vec<(String, String)>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir).expect("a folder of sources").flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let name = path.strip_prefix(env!("CARGO_MANIFEST_DIR")).expect("a file of this crate").display().to_string();
                if !name.ends_with("_test.rs") && !name.ends_with("_tests.rs") {
                    out.push((name, std::fs::read_to_string(&path).expect("a source file")));
                }
            }
        }
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut out = Vec::new();
    walk(&src.join("widgets"), &mut out);
    for file in ["managers/a11y_snapshot.rs", "transient_overlay.rs", "view_bar.rs", "e2e/close_question.rs"] {
        out.push((file.to_string(), std::fs::read_to_string(src.join(file)).expect("a source file")));
    }
    out
}

/// A string literal of a source that is part of the crate as it is shipped (no comment, no test).
struct Literal {
    line: usize,
    text: String,
    /// The code in front of it, without blanks; a literal in it is `"`.
    before: String,
}

/// The string literals of `source` outside comments and tests.
fn literals(source: &str) -> Vec<Literal> {
    let chars: Vec<char> = source.chars().collect();
    let mut code = String::new(); // the code without comments and blanks, a literal as `"`
    let mut found: Vec<(usize, Literal)> = Vec::new(); // with the place in `code`
    let (mut i, mut line) = (0, 1);
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    while i < chars.len() {
        let c = chars[i];
        if c == '/' && at(i + 1) == '/' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && at(i + 1) == '*' {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && at(i + 1) == '/') {
                line += usize::from(chars[i] == '\n');
                i += 1;
            }
            i += 2;
            continue;
        }
        // a char literal, not a lifetime
        if c == '\'' && (at(i + 1) == '\\' || at(i + 2) == '\'') {
            i += if at(i + 1) == '\\' { 3 } else { 2 };
            while i < chars.len() && chars[i] != '\'' {
                i += 1;
            }
            i += 1;
            continue;
        }
        let hashes = (c == 'r' && !code.ends_with(|p: char| p.is_alphanumeric() || p == '_'))
            .then(|| (i + 1..).take_while(|k| at(*k) == '#').count())
            .filter(|n| at(i + 1 + n) == '"');
        if c == '"' || hashes.is_some() {
            let first = line;
            let mut text = String::new();
            i += hashes.map_or(1, |n| n + 2);
            while i < chars.len() {
                let end = chars[i] == '"' && hashes.is_none_or(|n| (1..=n).all(|k| at(i + k) == '#'));
                if end {
                    break;
                }
                line += usize::from(chars[i] == '\n');
                if hashes.is_none() && chars[i] == '\\' {
                    text.push(chars[i]);
                    i += 1;
                    line += usize::from(at(i) == '\n');
                }
                text.push(at(i));
                i += 1;
            }
            i += 1 + hashes.unwrap_or(0);
            let before = code.chars().rev().take(60).collect::<Vec<_>>().into_iter().rev().collect();
            code.push('"');
            found.push((code.len(), Literal { line: first, text, before }));
            continue;
        }
        line += usize::from(c == '\n');
        if !c.is_whitespace() {
            code.push(c);
        }
        i += 1;
    }

    // the items that are only there in a test build: from the attribute to the end of the item
    let mut tests: Vec<(usize, usize)> = Vec::new();
    for marker in ["#[cfg(test)]", "#[cfg(all(test,", "#[test]"] {
        for (start, _) in code.match_indices(marker) {
            let (mut depth, mut end) = (0_i32, code.len());
            for (k, c) in code[start..].char_indices() {
                match c {
                    '{' | '(' | '[' => depth += 1,
                    '}' | ')' | ']' => {
                        depth -= 1;
                        if depth == 0 && c == '}' {
                            end = start + k + 1;
                            break;
                        }
                    }
                    ';' if depth == 0 => {
                        end = start + k + 1;
                        break;
                    }
                    _ => {}
                }
            }
            tests.push((start, end));
        }
    }
    found
        .into_iter()
        .filter(|(place, _)| !tests.iter().any(|(start, end)| place > start && place <= end))
        .map(|(_, literal)| literal)
        .collect()
}

/// Whether a widget says a key here: a literal of a word, in the hands of `AzString::tr`, of the helpers of a composed text, or of
/// a table or a `match` that hands it to them. The other `azul-` literals are names of classes, of ids and of keys of nodes.
fn is_key(text: &str) -> bool {
    // the names of parts whose family has words too
    const NAMES_OF_PARTS: [&str; 5] = ["azul-ribbon-body", "azul-map-tile", "azul-map-ground", "azul-map-marker", "azul-map-popup"];
    if NAMES_OF_PARTS.contains(&text) {
        return false;
    }
    let family = |key: &str| key.split('-').take(2).collect::<Vec<_>>().join("-");
    text.starts_with("azul-")
        && text.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && ENGINE_WORDS.iter().any(|(key, _, _)| family(key) == family(text))
}

/// The keys whose word is the same in both languages (a name, a loan word): the placeholder of an empty filter.
const SAME_IN_BOTH: &[&str] = &[
    "azul-table-filter",
    "azul-dialog-label",
    "azul-statusbar-zoom",
    "azul-tabs-overview",
    "azul-tabs-overview-count",
    "azul-wizard-details-label",
    "azul-code-label",
    "azul-icon-grid-name",
    "azul-terminal-label",
    "azul-media-pause",
    "azul-editor-label",
    "azul-editor-code",
    "azul-shell-navigation",
    "azul-shell-details",
    "azul-shell-editor",
    "azul-date-month-4",
    "azul-date-month-8",
    "azul-date-month-9",
    "azul-date-month-11",
    "azul-date-month-short-1",
    "azul-date-month-short-2",
    "azul-date-month-short-4",
    "azul-date-month-short-6",
    "azul-date-month-short-7",
    "azul-date-month-short-8",
    "azul-date-month-short-9",
    "azul-date-month-short-11",
    "azul-date-weekday-short-1",
    "azul-date-weekday-short-5",
    "azul-date-weekday-short-6",
    "azul-time-minute",
    "azul-preview-details-of",
];

#[test]
fn every_word_is_said_in_english_and_in_german() {
    for (key, english, german) in ENGINE_WORDS {
        assert!(key.starts_with("azul-"), "{key}: the engine's keys carry the azul- prefix");
        assert!(
            key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "{key}: lower case and hyphens"
        );
        assert!(!english.trim().is_empty(), "{key}: no English word");
        assert!(!german.trim().is_empty(), "{key}: a key that exists in English has no German word");
        if !SAME_IN_BOTH.contains(key) {
            assert_ne!(english, german, "{key}: the German is the English left as it was (name it in SAME_IN_BOTH if it is one word)");
        }
    }
    let mut keys: Vec<&str> = ENGINE_WORDS.iter().map(|(key, _, _)| *key).collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), ENGINE_WORDS.len(), "a key is said once");
}

#[test]
fn german_is_said_for_a_german_language_and_english_for_every_other() {
    assert_eq!(engine_word("azul-csd-close", "de-DE"), Some("Schlie\u{00DF}en"));
    assert_eq!(engine_word("azul-csd-close", "de"), Some("Schlie\u{00DF}en"));
    assert_eq!(engine_word("azul-csd-close", "de_AT"), Some("Schlie\u{00DF}en"));
    assert_eq!(engine_word("azul-csd-close", "DE-ch"), Some("Schlie\u{00DF}en"));
    assert_eq!(engine_word("azul-csd-close", "en-US"), Some("Close"));
    assert_eq!(engine_word("azul-csd-close", "fr-FR"), Some("Close"), "a language the table does not speak: English");
    assert_eq!(engine_word("azul-csd-close", ""), Some("Close"));
    // a language that only STARTS with the letters is not German
    assert_eq!(engine_word("azul-csd-close", "deu-DE"), Some("Close"));
    assert_eq!(engine_word("azul-csd-minimize", "de-DE"), Some("Minimieren"));
}

#[test]
fn the_chevrons_of_the_tab_row_are_named_in_german_and_in_english() {
    for (key, english, german) in [
        ("azul-tabs-content-show", "Show the tab content", "Tab-Inhalt anzeigen"),
        ("azul-tabs-content-hide", "Hide the tab content", "Tab-Inhalt ausblenden"),
        ("azul-ribbon-reveal-close", "Close the tab content", "Tab-Inhalt schlie\u{00DF}en"),
        ("azul-ribbon-reveal-keep", "Keep the tab content open", "Tab-Inhalt offen halten"),
    ] {
        assert_eq!(engine_word(key, "en-US"), Some(english), "{key} in English: the words the chevrons had before they were keys");
        assert_eq!(engine_word(key, "de-DE"), Some(german), "{key} in German");
    }
}

#[test]
fn a_key_the_engine_has_no_word_for_is_an_apps_own() {
    assert_eq!(engine_word("kit-close", "de-DE"), None);
    assert_eq!(engine_word("", "de-DE"), None);
}

#[test]
fn every_key_a_widget_says_is_a_word_of_the_table_and_every_word_is_said() {
    let said: Vec<(String, Literal)> = widget_sources()
        .into_iter()
        .flat_map(|(file, source)| literals(&source).into_iter().map(move |literal| (file.clone(), literal)))
        .collect();
    let mut keys = 0;
    for (file, literal) in &said {
        let declared = literal.before.ends_with("AzString::tr(");
        if declared || is_key(&literal.text) {
            keys += 1;
            assert!(
                engine_word(&literal.text, "en").is_some(),
                "{file}:{}: a widget says `{}`, which the table has no word for",
                literal.line,
                literal.text
            );
        }
    }
    assert!(keys > 0, "the widgets say their words by key");
    for (key, _, _) in ENGINE_WORDS {
        assert!(said.iter().any(|(_, literal)| literal.text == *key), "`{key}` is a word of the table that no widget says");
    }
}

/// The literals of the widgets that read like words and are none a window shows: `(the file, how the literal begins)`.
static NO_WORDS: &[(&str, &str)] = &[
    // what the diagnostics say to the developer
    ("widgets/action_sheet.rs", "ActionSheet: "),
    ("widgets/capture_common.rs", "the bundle id "),
    ("widgets/capture_common.rs", "more than {MAX_EXCLUDED_APPS}"),
    // the reasons why a camera or microphone cannot be opened (`DeviceClosed`), printed for the developer; the user
    // sees the translated text of the tile
    ("widgets/capture_common.rs", "it is not allowed"),
    ("widgets/capture_common.rs", "there is none"),
    ("widgets/capture_common.rs", "this run has no devices"),
    ("widgets/capture_common.rs", "a picture of no size"),
    ("widgets/combobox.rs", "ComboBox: "),
    ("widgets/location_bar.rs", "LocationBar: "),
    ("widgets/preview.rs", "Preview: "),
    ("widgets/sidebar.rs", "Sidebar: "),
    ("widgets/summary_list.rs", "SummaryList: "),
    ("widgets/map.rs", "Ready"),
    ("widgets/map.rs", "Failed"),
    ("widgets/node_graph.rs", "Invalid node"),
    ("widgets/node_graph.rs", "No root node found"),
    ("widgets/map/disk_cache.rs", "{name}.tile"),
    // names: a font, two currencies, the head of a sound file, the makers of the map styles; the ends of a gradient
    ("widgets/node_graph.rs", "Material Icons"),
    ("widgets/money_input.rs", "Ft"),
    ("widgets/money_input.rs", "Rp"),
    ("widgets/waveform.rs", "WAVEfmt "),
    ("widgets/map.rs", "Style: "),
    ("widgets/ribbon.rs", "to right"),
    ("widgets/ribbon.rs", "to left"),
    // functions of the public API that answer an English text; the widget itself says the word by its key
    ("widgets/date_range_picker.rs", "Today"),
    ("widgets/date_range_picker.rs", "Yesterday"),
    ("widgets/date_range_picker.rs", "Last "),
    ("widgets/date_range_picker.rs", "This "),
    ("widgets/summary_list.rs", "Unflag"),
    ("widgets/summary_list.rs", "Flag"),
    ("widgets/summary_list.rs", "Unpin"),
    ("widgets/shells/settings_dialog.rs", "On"),
    ("widgets/shells/settings_dialog.rs", "Off"),
    ("widgets/shells/settings_dialog.rs", "None"),
    // the default a label is compared with
    ("widgets/sidebar.rs", "Sidebar"),
    // the prompt of an empty field and the title of a popup's window: the painter of the prompt (`solver3/display_list.rs`) and the
    // window's title (`transient_reconcile.rs`) write the string as it is, so these become words when those two say a key
    ("widgets/address_bar.rs", "Search"),
    ("widgets/summary_list.rs", "Search"),
    ("widgets/todo_bar.rs", "Type a new task"),
    ("widgets/shells/command_palette.rs", "Type a command"),
    ("widgets/shells/settings_dialog.rs", "Search settings"),
    ("widgets/shells/settings_layout.rs", "Search settings"),
    ("widgets/color_input.rs", "Colour"),
    // why a button is disabled, and the name of the toolbar's overflow: the button's tooltip writes them as they are, so they become
    // words with the button that says a key (`widgets/button.rs`, `show_disabled_reason`)
    ("widgets/dialog_kit.rs", "Not available right now."),
    ("widgets/shells/settings_dialog.rs", "There are no changes to apply."),
    ("widgets/standard_dialogs.rs", "This cannot be undone."),
    ("widgets/standard_dialogs.rs", "This task cannot be cancelled now."),
    ("widgets/standard_dialogs.rs", "Enter your user name and password."),
    ("widgets/standard_dialogs.rs", "Type the text to find."),
    ("widgets/toolbar.rs", "More"),
    ("widgets/wizard_layout.rs", "Complete this page to continue."),
    ("widgets/wizard_layout.rs", "This is the first step."),
    ("widgets/wizard_layout.rs", "You cannot go back from this step."),
    ("widgets/wizard_pages.rs", "Accept the license agreement to continue."),
    ("widgets/wizard_pages.rs", "Choose a folder to install into."),
    ("widgets/wizard_pages.rs", "There is not enough free space on the drive."),
    ("widgets/wizard_pages.rs", "Choose at least one component."),
];

/// No widget holds a text in English that a person reads or a screen reader says: it is a word of the table, so a German window says
/// it in German. A literal reads like one when it begins with a capital and goes on in small letters, or is made of several words.
#[test]
fn no_widget_holds_an_english_text_outside_the_table() {
    let reads_like_words = |text: &str| {
        let mut chars = text.chars();
        let capital = chars.next().is_some_and(char::is_uppercase) && chars.next().is_some_and(char::is_lowercase);
        let name = capital && text.chars().skip(1).all(|c| c.is_lowercase());
        let sentence = text.split(' ').count() > 1
            && text.chars().next().is_some_and(char::is_alphabetic)
            && text.split(' ').take(2).all(|word| word.starts_with('{') || word.chars().all(|c| c.is_alphabetic() || ",.:'?!".contains(c)));
        // a place, then a word: "{} menu", "{name}, today", "{} ({} needed"
        // (the names of the places themselves are none a person reads)
        let mut in_a_place = false;
        let outside: String = text
            .chars()
            .map(|c| {
                in_a_place = (in_a_place || c == '{') && c != '}';
                if in_a_place || c == '}' { ' ' } else { c }
            })
            .collect();
        let after_a_place = text.starts_with('{')
            && outside.split([' ', ',', '(', ')', ':', '.', '/']).any(|word| word.len() > 2 && word.chars().all(char::is_lowercase));
        let style = text.contains(';') || text.starts_with("color: ") || text.starts_with("etag ") || text.contains('<') || text.contains("px") || text.contains("rgb");
        (name || sentence || after_a_place || (capital && text.contains(['.', '?']))) && !style
    };
    // what a panic, a check or an attribute of the code says is the developer's
    let of_the_code = ["expect(", "assert", "panic!(", "unreachable!(", "eprintln!(", "reason=", "write!(f,"];
    let mut left = Vec::new();
    for (file, source) in widget_sources() {
        if file.contains("/themes/") {
            continue;
        }
        for literal in literals(&source) {
            let known = NO_WORDS.iter().any(|(name, start)| file.ends_with(name) && literal.text.starts_with(start));
            let call = literal.before.rfind(';').map_or(literal.before.as_str(), |k| &literal.before[k..]);
            if reads_like_words(&literal.text) && !known && !of_the_code.iter().any(|macro_name| call.contains(macro_name)) {
                left.push(format!("{file}:{}: {:?}", literal.line, literal.text));
            }
        }
    }
    assert!(
        left.is_empty(),
        "an English text of a widget belongs into ENGINE_WORDS, with its German (see the head of engine_words.rs):\n{}",
        left.join("\n")
    );
}

/// The strings a node shows or declares: its text, its accessible name, description and value, and its string attributes.
#[cfg(feature = "widgets")]
fn strings_of(node: &azul_core::dom::NodeData) -> Vec<azul_css::corety::AzString> {
    use azul_core::dom::{AttributeType, NodeType};

    let mut out = Vec::new();
    if let NodeType::Text(text) = node.get_node_type() {
        out.push(text.as_ref().clone());
    }
    if let Some(info) = node.get_accessibility_info() {
        out.extend(info.accessibility_name.as_ref().cloned());
        out.extend(info.description.as_ref().cloned());
        out.extend(info.accessibility_value.as_ref().cloned());
    }
    for attribute in node.attributes().as_ref() {
        if let AttributeType::AriaLabel(text) | AttributeType::Alt(text) | AttributeType::Title(text) | AttributeType::Placeholder(text) = attribute {
            out.push(text.clone());
        }
    }
    out
}

/// The strings of a node that no part of the engine translates: the prompt of an empty field (`solver3/display_list.rs` paints it) and
/// the title of a transient window (`transient_reconcile.rs`).
#[cfg(feature = "widgets")]
fn written_as_it_is(node: &azul_core::dom::NodeData) -> Vec<azul_css::corety::AzString> {
    use azul_core::dom::{AttributeType, NodeType};

    let window = matches!(node.get_node_type(), NodeType::TransientWindow(_));
    node.attributes()
        .as_ref()
        .iter()
        .filter_map(|attribute| match attribute {
            AttributeType::Placeholder(text) => Some(text.clone()),
            AttributeType::Title(text) | AttributeType::AriaLabel(text) if window => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// A key is a word only while the string is marked as one (`AzString::tr`): glued to another text, or read with `as_str` on its way
/// into the DOM, it is shown and read out as it stands ("azul-wizard-space-required 600 MB"). Every widget is built and every string of
/// it asked, and each of its words is said in German without a key left over.
#[cfg(feature = "widgets")]
#[test]
fn no_widget_shows_a_key_in_place_of_its_word() {
    fn walk(widget: &str, dom: &azul_core::dom::Dom, words: &mut usize, wrong: &mut Vec<String>) {
        for text in strings_of(&dom.root) {
            let holds_a_key = |text: &str| text.contains(COMPOSED) || ENGINE_WORDS.iter().any(|(key, _, _)| text.contains(key));
            if !holds_a_key(text.as_str()) {
                continue;
            }
            *words += 1;
            // nobody translates the prompt of a field and the title of a popup's window: no key belongs there, marked or not
            if written_as_it_is(&dom.root).iter().any(|written| written.as_str() == text.as_str()) {
                wrong.push(format!("{widget}: {:?} is a prompt or a window's title, which are written as they are", text.as_str()));
                continue;
            }
            let args = word_args(dom.root.fluent_args.as_deref());
            let german = text.is_localizable().then(|| engine_text(text.as_str(), "de-DE", &args)).flatten();
            if german.as_deref().is_none_or(holds_a_key) {
                wrong.push(format!("{widget}: {:?} (a key: {}) is said {german:?}", text.as_str(), text.is_localizable()));
            }
        }
        for child in dom.children.as_ref() {
            walk(widget, child, words, wrong);
        }
    }
    let (mut words, mut wrong) = (0, Vec::new());
    for (widget, dom) in crate::widgets::all_widget_doms_for_lint() {
        walk(widget, &dom, &mut words, &mut wrong);
    }
    assert!(words > 100, "the widgets say their words by key: {words}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

// ---- a text made of several words -------------------------------------------------------------------

#[test]
fn a_composed_text_is_put_together_in_the_language_of_the_window() {
    let day = say(&format!(
        "{}, {} {} 2026",
        word("azul-date-weekday-2"),
        word_with("azul-date-day", &[("day", WordArg::Number(23))]),
        word("azul-date-month-6")
    ));
    assert!(day.is_localizable(), "the window says it");
    assert_eq!(engine_text(day.as_str(), "en-US", &[]).as_deref(), Some("Tuesday, 23 June 2026"));
    assert_eq!(engine_text(day.as_str(), "de-DE", &[]).as_deref(), Some("Dienstag, 23. Juni 2026"));
    assert_eq!(in_english(&day), "Tuesday, 23 June 2026");
    assert_eq!(in_english(&azul_css::corety::AzString::from("azul-csd-close")), "azul-csd-close", "a text that is no key is itself");
}

#[test]
fn what_the_app_wrote_stays_as_it_is_in_a_composed_text() {
    for name in ["Q1 [draft]", "a|b=c", "\\", "]", "[azul-csd-close]", "\u{1F600} \u{645}", "", "=", "azul-say:[x"] {
        let inside = say(&word_with("azul-action-close-of", &[("name", WordArg::Text(name))]));
        assert_eq!(in_english(&inside), format!("Close {name}"), "in a word");
        assert_eq!(in_english(&say(&verbatim(name))), name, "beside a word");
    }
}

#[test]
fn a_broken_composed_text_is_no_panic() {
    for text in ["azul-say:", "azul-say:[", "azul-say:[azul-csd-close", "azul-say:\\", "azul-say:[a|", "azul-say:[a|=", "azul-say:]|["] {
        let _ = engine_text(text, "de", &[]);
    }
    assert_eq!(engine_text("azul-say:[azul-csd-close", "de", &[]).as_deref(), Some("Schlie\u{DF}en"), "a word whose bracket is gone is said");
    assert_eq!(engine_text("azul-say:[no-word] x", "de", &[]).as_deref(), Some("no-word x"), "a key without a word is itself");
}

#[cfg(feature = "fluent")]
#[test]
fn a_word_of_a_composed_text_is_the_apps_message_of_the_id_first() {
    let localizer = FluentLocalizerHandle::default();
    assert!(localizer.add_resource("de", "azul-action-close-of = { $name } zumachen\n"));
    let close = say(&word_with("azul-action-close-of", &[("name", WordArg::Text("Bericht"))]));
    let said = localizer.translate("de-DE".into(), close.clone(), Vec::new().into());
    // Fluent isolates the argument (FSI, PDI) where the bundle asks for it
    let plain: String = said.as_str().chars().filter(|c| !matches!(c, '\u{2068}' | '\u{2069}')).collect();
    assert_eq!(plain, "Bericht zumachen");
    let none = FluentLocalizerHandle::default();
    assert_eq!(none.translate("de-DE".into(), close, Vec::new().into()).as_str(), "Bericht schlie\u{DF}en");
}

// ---- the DOM pass says the engine's words too -------------------------------------------------------

#[cfg(feature = "fluent")]
use azul_core::{
    dom::{Dom, NodeType},
    styled_dom::StyledDom,
};
#[cfg(feature = "fluent")]
use azul_css::corety::AzString;

#[cfg(feature = "fluent")]
use crate::fluent::{localize_styled_dom, translate_texts_in_dom, FluentLocalizerHandle};

/// The text of the one text child of `dom` (a `<p>` made with `Dom::create_p_with_text`).
#[cfg(feature = "fluent")]
fn said_by(dom: &Dom) -> String {
    match &dom.children.as_ref()[0].root.node_type {
        NodeType::Text(text) => text.as_ref().as_str().to_string(),
        other => panic!("expected the text child, got {other:?}"),
    }
}

/// `key` as a text node, through the layout pass's translation into `locale`, with `localizer`.
#[cfg(feature = "fluent")]
fn pass(localizer: &FluentLocalizerHandle, locale: &str, key: &str) -> String {
    let mut dom = Dom::create_p_with_text(AzString::tr(key));
    translate_texts_in_dom(&mut dom, localizer, locale);
    said_by(&dom)
}

#[cfg(feature = "fluent")]
#[test]
fn a_text_node_made_with_a_key_of_the_engine_says_its_word_without_any_resource() {
    // the localizer a window with no resources is given: it has no message at all
    let none = FluentLocalizerHandle::default();
    assert_eq!(pass(&none, "en-US", "azul-csd-close"), "Close");
    assert_eq!(pass(&none, "de-DE", "azul-csd-close"), "Schlie\u{00DF}en");
    assert_eq!(pass(&none, "fr-FR", "azul-csd-minimize"), "Minimize", "a language the table does not speak: English");
    // a key nobody has a word for stays what it is
    assert_eq!(pass(&none, "de-DE", "kit-nothing-says-this"), "kit-nothing-says-this");
}

#[cfg(feature = "fluent")]
#[test]
fn an_apps_message_of_the_same_id_wins_in_the_dom_pass() {
    let localizer = FluentLocalizerHandle::default();
    assert!(localizer.add_resource("en", "azul-csd-close = Shut\n"));
    assert!(localizer.add_resource("de", "azul-csd-close = Zumachen\n"));
    assert_eq!(pass(&localizer, "de-DE", "azul-csd-close"), "Zumachen");
    assert_eq!(pass(&localizer, "en-US", "azul-csd-close"), "Shut");
    // an id the app does not define keeps the engine's word
    assert_eq!(pass(&localizer, "de-DE", "azul-csd-minimize"), "Minimieren");
}

#[cfg(feature = "fluent")]
#[test]
fn the_engines_words_follow_a_language_change_in_place() {
    let none = FluentLocalizerHandle::default();
    let mut dom = Dom::create_body().with_child(Dom::create_p_with_text(AzString::tr("azul-csd-close")));
    translate_texts_in_dom(&mut dom, &none, "en-US");
    let mut styled = StyledDom::create_from_dom(dom);
    let text_of = |styled: &StyledDom| {
        styled
            .node_data
            .as_ref()
            .iter()
            .find_map(|node| match node.get_node_type() {
                NodeType::Text(text) => Some(text.as_ref().as_str().to_string()),
                _ => None,
            })
            .expect("the DOM holds a text node")
    };
    assert_eq!(text_of(&styled), "Close");
    assert!(localize_styled_dom(&mut styled, &none, "de-DE"), "the text changed");
    assert_eq!(text_of(&styled), "Schlie\u{00DF}en");
    assert!(localize_styled_dom(&mut styled, &none, "en-US"));
    assert_eq!(text_of(&styled), "Close");
    assert!(!localize_styled_dom(&mut styled, &none, "en-US"), "nothing moved the second time");
}

// ---- the places of a word ---------------------------------------------------------------------------

use azul_core::dom::{FluentArg, FluentArgKV, FluentArgKVVec};

fn number(name: &str, n: i32) -> FluentArgKV {
    FluentArgKV { key: name.into(), value: FluentArg::I32(n) }
}

fn said(key: &str, language: &str, args: Vec<FluentArgKV>) -> Option<String> {
    let args = FluentArgKVVec::from_vec(args);
    engine_text(key, language, &word_args(Some(&args)))
}

#[test]
fn the_places_of_a_word_are_filled_and_a_count_is_grouped_by_the_language() {
    let args = || vec![number("copied", 50_000), number("total", 500_000)];
    assert_eq!(said("azul-table-copy-cut", "en-US", args()).as_deref(), Some("50,000 of 500,000 rows copied"));
    assert_eq!(said("azul-table-copy-cut", "de-DE", args()).as_deref(), Some("50.000 von 500.000 Zeilen kopiert"));
    assert_eq!(said("azul-table-rows", "de", vec![]).as_deref(), Some("Zeilen"), "a word with no place needs no argument");
    let small = vec![number("copied", 1), number("total", 999)];
    assert_eq!(said("azul-table-copy-cut", "en", small).as_deref(), Some("1 of 999 rows copied"), "no separator under a thousand");
    let big = vec![number("copied", 1_234_567), number("total", -1000)];
    assert_eq!(said("azul-table-copy-cut", "de", big).as_deref(), Some("1.234.567 von -1.000 Zeilen kopiert"));
}

#[test]
fn a_text_argument_is_written_as_it_is_and_a_place_without_an_argument_stays() {
    let title = FluentArgKV { key: "title".into(), value: FluentArg::String("{rows} City".into()) };
    assert_eq!(said("azul-table-filter-of", "en-US", vec![title.clone()]).as_deref(), Some("Filter {rows} City"));
    assert_eq!(said("azul-table-filter-of", "de-DE", vec![title]).as_deref(), Some("{rows} City filtern"));
    assert_eq!(
        said("azul-table-filter-of", "en-US", vec![]).as_deref(),
        Some("Filter {title}"),
        "a place no argument names is kept: the word is still readable"
    );
    assert_eq!(said("kit-nothing", "en-US", vec![]), None, "an app's own key has no word here");
}

// ---- the words of the data table ---------------------------------------------------------------------

/// The keys of the words that speak to the user directly (a German sentence in the polite `Sie`, capitalised): none. The words are
/// labels, nouns and infinitives, and need no pronoun.
const ADDRESS_THE_USER: [&str; 0] = [];

/// The words a German label must not hold: the familiar forms of "you", and the polite forms written with a small first letter.
const FORBIDDEN_GERMAN: [&str; 14] = [
    "du", "dir", "dich", "dein", "deine", "deinen", "deiner", "deinem", "deines", "sie", "ihnen", "ihr", "ihre", "ihren",
];

/// The words of `text`, split where a letter ends.
fn words_of(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphabetic()).filter(|word| !word.is_empty()).collect()
}

#[test]
fn no_german_word_of_the_engine_says_du_and_the_polite_form_is_written_with_a_capital() {
    for (key, _, german) in ENGINE_WORDS {
        for word in words_of(german) {
            assert!(
                !FORBIDDEN_GERMAN.contains(&word),
                "{key}: the German `{german}` holds `{word}`: a label needs no pronoun, and where it speaks to the user it is `Sie`, `Ihnen`, `Ihr`, capitalised"
            );
        }
        let capitalised = words_of(german).iter().any(|word| matches!(*word, "Sie" | "Ihnen" | "Ihr" | "Ihre" | "Ihren"));
        assert_eq!(
            capitalised,
            ADDRESS_THE_USER.contains(key),
            "{key}: a word that addresses the user is named in ADDRESS_THE_USER, and no other word does"
        );
    }
}

#[test]
fn every_word_of_the_data_table_has_a_german_text_that_is_not_the_english() {
    let table: Vec<&(&str, &str, &str)> = ENGINE_WORDS.iter().filter(|(key, _, _)| key.starts_with("azul-table-")).collect();
    assert_eq!(table.len(), 15, "the words the table says: a new one is a row here and a test of its German");
    for (key, english, german) in table {
        assert!(!german.trim().is_empty(), "{key}: no German text");
        if !SAME_IN_BOTH.contains(key) {
            assert_ne!(english, german, "{key}: the German is the English left as it was");
        }
        // the places of both languages are the same: an argument one language leaves out is a word that says less
        let places = |text: &str| {
            let mut found: Vec<String> = text.split('{').skip(1).filter_map(|rest| rest.split('}').next()).map(str::to_string).collect();
            found.sort();
            found
        };
        assert_eq!(places(english), places(german), "{key}: both languages fill the same places");
    }
}

#[test]
fn the_german_of_the_data_table_is_worded_as_labels() {
    for (key, german) in [
        ("azul-table-select-row", "Zeile {row} ausw\u{e4}hlen"),
        ("azul-table-select-all", "Alle Zeilen ausw\u{e4}hlen"),
        ("azul-table-select", "Auswahl"),
        ("azul-table-filter", "Filter"),
        ("azul-table-filter-of", "{title} filtern"),
        ("azul-table-sorting", "{rows} Zeilen werden sortiert..."),
        ("azul-table-no-rows", "Keine Zeilen"),
        ("azul-table-no-match", "Keine Zeile passt zu den Filtern"),
        ("azul-table-rows", "Zeilen"),
        ("azul-table-columns", "Spalten"),
        ("azul-table-copy-cut", "{copied} von {total} Zeilen kopiert"),
        ("azul-table-row-of", "Zeile {row} von {rows}"),
        ("azul-table-column-of", "Spalte {column} von {columns}"),
    ] {
        assert_eq!(engine_word(key, "de-DE"), Some(german), "{key}");
    }
}

#[cfg(not(feature = "fluent"))]
#[test]
fn a_build_without_fluent_says_the_engines_words_in_place_of_their_keys() {
    use azul_core::dom::{Dom, NodeType};
    use azul_css::corety::AzString;

    let args = FluentArgKVVec::from_vec(vec![number("rows", 100_000)]);
    let mut dom = Dom::create_body().with_child(Dom::create_p_with_text(AzString::tr("azul-table-sorting")).with_fluent_args(args));
    say_engine_words_in_dom(&mut dom, "de-DE");
    let text = match &dom.children.as_ref()[0].children.as_ref()[0].root.node_type {
        NodeType::Text(text) => text.as_ref().as_str().to_string(),
        other => panic!("expected the text, got {other:?}"),
    };
    assert_eq!(text, "100.000 Zeilen werden sortiert...", "the places of the parent are filled, the count grouped as German writes it");
}

#[cfg(not(feature = "fluent"))]
#[test]
fn a_change_of_language_says_the_words_of_a_laid_out_dom_again_in_place() {
    use azul_core::{
        dom::{Dom, NodeType},
        styled_dom::StyledDom,
    };
    use azul_css::corety::AzString;

    let args = FluentArgKVVec::from_vec(vec![number("rows", 100_000)]);
    let mut dom = Dom::create_body()
        .with_child(Dom::create_p_with_text(AzString::tr("azul-table-sorting")).with_fluent_args(args))
        .with_child(Dom::create_p_with_text(AzString::tr("an-apps-own-key")));
    let (css, _) = azul_css::parser2::new_from_str("");
    let mut styled = StyledDom::create(&mut dom, css);
    let texts = |styled: &StyledDom| -> Vec<String> {
        styled
            .node_data
            .as_ref()
            .iter()
            .filter_map(|node| match node.get_node_type() {
                NodeType::Text(text) => Some(text.as_ref().as_str().to_string()),
                _ => None,
            })
            .collect()
    };
    assert!(say_engine_words_in_styled_dom(&mut styled, "en-US"));
    assert_eq!(texts(&styled), ["Sorting 100,000 rows...", "an-apps-own-key"], "a word of the engine is said, a key of the app is left");
    assert!(say_engine_words_in_styled_dom(&mut styled, "de-DE"), "the language moved: the text is said again");
    assert_eq!(texts(&styled), ["100.000 Zeilen werden sortiert...", "an-apps-own-key"]);
    assert!(!say_engine_words_in_styled_dom(&mut styled, "de-AT"), "the same language again changes nothing");
    assert!(say_engine_words_in_styled_dom(&mut styled, "fr-FR"));
    assert_eq!(texts(&styled), ["Sorting 100,000 rows...", "an-apps-own-key"], "a language the table does not speak says English");
}
