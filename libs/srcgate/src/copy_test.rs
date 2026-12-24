use std::collections::BTreeSet;

use super::*;

/// No rule is broken.
static NONE: [&str; 0] = [];

/// The rules a text breaks, by name, when its key is `key` and it is a button or not.
fn broken(key: &str, value: &str, lang: Lang, is_button: bool) -> Vec<&'static str> {
    let entry = Entry {
        key: key.to_string(),
        value: value.to_string(),
        line: 1,
    };
    let mut buttons = BTreeSet::new();
    if is_button {
        buttons.insert(key.to_string());
    }
    check(&[entry], lang, &buttons)
        .iter()
        .map(|f| f.rule)
        .collect()
}

#[test]
fn a_catalog_is_read_as_keys_with_their_values() {
    let text = "# A comment\nazapp-send = Send\n\nazapp-files =\n    { $n ->\n        [one] One file\n       *[other] { $n } files\n    }\n-brand = Azlin\n## A group\nazapp-empty =\nnot a message\nazapp-last=Last";
    let read = entries(text);
    let keys: Vec<&str> = read.iter().map(|e| e.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "azapp-send",
            "azapp-files",
            "-brand",
            "azapp-empty",
            "azapp-last"
        ]
    );
    assert_eq!(read[0].value, "Send");
    assert_eq!(read[0].line, 2);
    assert_eq!(read[1].line, 4);
    assert_eq!(
        read[1].value,
        "\n    { $n ->\n        [one] One file\n       *[other] { $n } files\n    }"
    );
    assert_eq!(read[2].value, "Azlin");
    assert_eq!(read[3].value, "");
    assert_eq!(read[4].value, "Last");
}

#[test]
fn an_empty_line_does_not_end_a_message_and_a_comment_does() {
    let read = entries("a-b = One\n\n    two\n# note\n    three\n");
    assert_eq!(read.len(), 1);
    assert_eq!(read[0].value, "One\n    two");
}

#[test]
fn filler_phrases_are_found_as_whole_words_in_any_case() {
    for (value, phrase) in [
        ("Create New Account", "create new"),
        ("Create a new drive", "create a new"),
        ("Add new person", "add new"),
        (
            "You stay signed in on this device until you sign out.",
            "until you sign out",
        ),
        ("Simply pick a file", "simply"),
        ("Welcome to AzMail", "welcome to"),
        ("Please wait", "please"),
        ("Don't worry, nothing is lost.", "don't worry"),
    ] {
        assert_eq!(banned_phrase(value, Lang::En), Some(phrase), "{value}");
    }
    for (value, phrase) in [
        ("Neues Konto erstellen", "neues konto erstellen"),
        ("Einfach eine Datei wählen", "einfach"),
        ("Bitte warten", "bitte"),
        ("Willkommen zurück", "willkommen zurück"),
    ] {
        assert_eq!(banned_phrase(value, Lang::De), Some(phrase), "{value}");
    }
}

#[test]
fn words_that_only_hold_a_phrase_are_none() {
    for value in [
        "Create Account",
        "New key",
        "Sign out",
        "Displeased",
        "Created newly",
        "Pleased to meet",
    ] {
        assert_eq!(banned_phrase(value, Lang::En), None, "{value}");
    }
    for value in [
        "Konto erstellen",
        "Einfache Linie",
        "Vereinfachen",
        "Erbitten",
    ] {
        assert_eq!(banned_phrase(value, Lang::De), None, "{value}");
    }
    // each language has its own list
    assert_eq!(banned_phrase("Bitte warten", Lang::En), None);
}

#[test]
fn a_key_names_a_label_or_a_line_under_one_by_its_last_part() {
    for key in [
        "azapp-send-button",
        "azapp-list-title",
        "azapp-name-placeholder",
        "azapp-copy-tooltip",
        "azapp-view-menu",
    ] {
        assert!(is_label_key(key), "{key}");
        assert!(!is_explainer_key(key), "{key}");
    }
    for key in [
        "azapp-lobby-intro",
        "azapp-devices-note",
        "azapp-login-lead",
        "azapp-drive-hint",
        "azapp-card-desc",
        "azapp-title-sub",
        "azapp-drive-why",
    ] {
        assert!(is_explainer_key(key), "{key}");
        assert!(!is_label_key(key), "{key}");
    }
    for key in [
        "azapp-send",
        "azapp-title-missing",
        "azapp-notes",
        "azapp-drive-info",
        "azapp-table",
    ] {
        assert!(!is_label_key(key) && !is_explainer_key(key), "{key}");
    }
    let read = entries("a-note = One\na-b = Two\na-intro = Three\n");
    assert_eq!(explainers(&read), 2);
}

#[test]
fn a_label_has_no_full_stop() {
    assert_eq!(
        broken("azapp-list-title", "Files.", Lang::En, false),
        [LABEL_STOP]
    );
    assert_eq!(
        broken(
            "azapp-list-title",
            "Dateien dieses Laufwerks.",
            Lang::De,
            false
        ),
        [LABEL_STOP]
    );
    assert_eq!(broken("azapp-list-title", "Files", Lang::En, false), NONE);
    // an ellipsis is no full stop, and a text of several lines is not judged
    assert_eq!(
        broken("azapp-busy-label", "Loading...", Lang::En, false),
        NONE
    );
    assert_eq!(
        broken("azapp-busy-label", "\n    One.\n    Two.", Lang::En, false),
        NONE
    );
}

#[test]
fn at_most_three_words_are_a_label_too() {
    for value in [
        "Not found.",
        "Signed out.",
        "Saved { $name }.",
        "{ $count } files moved.",
    ] {
        assert!(is_short_with_stop(value), "{value}");
        assert_eq!(
            broken("azapp-state", value, Lang::En, false),
            [SHORT_STOP],
            "{value}"
        );
    }
    for value in [
        "Not found",
        "The file is not here.",
        "Done. Saved.",
        "Saved: { $name }.",
        "{ $a } { $b } { $c } moved.",
        ".",
        "Loading...",
    ] {
        assert!(!is_short_with_stop(value), "{value}");
    }
    // the German value follows its English one: it is not judged by its own word count
    assert_eq!(
        broken("azapp-state", "Nicht gefunden.", Lang::De, false),
        NONE
    );
}

#[test]
fn a_button_is_short() {
    assert_eq!(
        broken("azapp-go", "Pick up a paid drive here", Lang::En, true),
        [BUTTON_LENGTH]
    );
    assert_eq!(
        broken("azapp-go", "Pick up a paid drive", Lang::En, true),
        NONE
    );
    assert_eq!(
        broken("azapp-go", "Pick up a paid drive here", Lang::En, false),
        NONE
    );
    // German has more room, and a placeable takes none
    assert_eq!(
        broken("azapp-go", "Bezahltes Laufwerk abholen", Lang::De, true),
        NONE
    );
    assert_eq!(
        broken(
            "azapp-go",
            "Fehlgeschlagene Jobs erneut ausführen",
            Lang::De,
            true
        ),
        [BUTTON_LENGTH]
    );
    assert_eq!(shown_len("Open { $name }"), 4);
    assert_eq!(shown_len("Speichern für später"), 20);
}

#[test]
fn an_article_in_a_button_or_a_title_is_seen() {
    for text in [
        "Add the lines",
        "Pick up a paid drive",
        "The Azlin apps are installed",
        "Take it out",
        "Send\n    { $n ->\n        [one] One ticket\n       *[other] All the tickets\n    }",
    ] {
        assert!(has_article(text, Lang::En), "{text}");
    }
    for text in ["Add DNS records", "Thereafter", "Plan A-1", "Remove { $the }", "Add A record", "Edit items"] {
        assert!(!has_article(text, Lang::En), "{text}");
    }
    for text in ["Den Server löschen", "Ein Ticket senden", "Jetzt die Einträge prüfen", "Der Server"] {
        assert!(has_article(text, Lang::De), "{text}");
    }
    // what a preposition or a comma asks for, and what joins two nouns, is no such article
    for text in [
        "Zurück zu den Domains",
        "Aus der Liste entfernen",
        "Agenten, die Läufe senden dürfen",
        "Adresse des Servers",
        "Adresse der Seite",
        "Seit dem Update",
        "Entfernen (aus der Liste)",
        "Server löschen",
    ] {
        assert!(!has_article(text, Lang::De), "{text}");
    }
    // only a button, a title and another label are asked
    let read = entries("a-x-title = The end\na-go = Add the page\na-text = The page is gone.\n");
    let buttons = std::iter::once("a-go".to_string()).collect();
    assert_eq!(
        with_article(&read, Lang::En, &buttons),
        ["a-x-title", "a-go"]
    );
}

#[test]
fn a_selector_is_as_long_as_its_longest_variant() {
    let value = "\n    { $n ->\n        [one] Import one asset\n       *[other] Import { $n } assets\n    }";
    assert_eq!(shown(value), ["Import one asset", "Import  assets"]);
    assert_eq!(shown_len(value), 16);
}

#[test]
fn the_code_names_the_keys_of_its_buttons() {
    let source = r#"
        let a = Button::create(label("azapp-send"));
        let b = Button::with_type(label("azapp-delete"), ButtonType::Danger);
        row.push(primary(app, "azapp-create", "app-create-id", act));
        row.push(idle_button(app, "azapp-sign-in", "app-sign-in", act, "azapp-busy"));
        row.push(button(app, if on { "azapp-on" } else { "azapp-off" }, id, act));
    "#;
    assert_eq!(
        button_keys(source),
        [
            "azapp-send",
            "azapp-delete",
            "azapp-create",
            "azapp-sign-in",
            "azapp-on"
        ]
    );
}

#[test]
fn an_id_a_reason_a_method_and_a_definition_name_no_button() {
    for source in [
        // the label is a variable: the id and the reason that follow are no label
        r#"button(app, label, "app-some-id", act);"#,
        r#"idle_button(app, role_words(role), &id, act(x), "azapp-not-allowed");"#,
        // the call is over before the key
        r#"Button::create(text).with_id("app-some-id");"#,
        r#"let b = button(app, name); let k = "azapp-other";"#,
        // other names
        r#"event.button("azapp-left");"#,
        r#"gbutton(app, "azapp-rename", id, act);"#,
        r#"fn button(app: &RefAny, label: &str) { t("azapp-x") }"#,
        // words, not a key
        r#"Button::create("Send it");"#,
    ] {
        assert_eq!(button_keys(source), Vec::<String>::new(), "{source}");
    }
}

#[test]
fn a_key_is_lowercase_words_joined_by_dashes() {
    for key in ["azapp-send", "kit-month-january", "a-1"] {
        assert!(is_key(key), "{key}");
    }
    for not in [
        "azapp",
        "Send",
        "azapp-Send",
        "azapp--send",
        "-azapp-send",
        "azapp send",
        "",
    ] {
        assert!(!is_key(not), "{not}");
    }
}

#[test]
fn one_value_can_break_more_than_one_rule() {
    assert_eq!(
        broken("azapp-new-button", "Create New Account.", Lang::En, true),
        [PHRASE, LABEL_STOP]
    );
    assert_eq!(
        broken(
            "azapp-new-button",
            "Simply create a new account here.",
            Lang::En,
            true
        ),
        [PHRASE, LABEL_STOP, BUTTON_LENGTH]
    );
}

/// The owner's word about the first two, 24 December: "absolutely horrible garbage fluff AI wording". Every text here was in the tree,
/// and passed: short, polite, no article, no full stop.
#[test]
fn a_text_that_fits_every_program_is_found() {
    for value in [
        "One thing needs a look",
        "{ $count ->\n    [one] 1 item needs attention\n   *[other] { $count } items need attention\n}",
        "Action required",
        "Action items",
        "Everything looks good",
        "Everything is fine",
        "Something went wrong while this was being read.",
        "Mail needs attention",
        "The drive's credentials need attention: { $what }.",
        "Let's start",
    ] {
        assert!(vague_phrase(value, Lang::En).is_some(), "{value}");
        assert!(broken("azworkspace-status-look", value, Lang::En, false).contains(&VAGUE), "{value}");
    }
    for value in [
        "Eine Sache braucht einen Blick",
        "{ $count ->\n    [one] Eine Sache braucht einen Blick\n   *[other] { $count } Sachen brauchen einen Blick\n}",
        "Zum Ansehen",
        "Handlungsbedarf",
        "Aktion erforderlich",
        "Alles in Ordnung",
        "Mail: Aktion erforderlich",
        "Los geht's",
    ] {
        assert!(vague_phrase(value, Lang::De).is_some(), "{value}");
        assert!(broken("azworkspace-status-look", value, Lang::De, false).contains(&VAGUE), "{value}");
    }
    // the thing itself
    for (value, lang) in [
        ("No recovery code", Lang::En),
        ("{ $count } DNS records are missing or wrong.", Lang::En),
        ("The mail server is stopped", Lang::En),
        ("Look inside archives", Lang::En),
        ("Kein Wiederherstellungscode", Lang::De),
        ("Der Mailserver hat einen Fehler", Lang::De),
        ("Tatsache", Lang::De),
    ] {
        assert_eq!(vague_phrase(value, lang), None, "{value}");
    }
}

#[test]
fn a_button_names_what_it_does() {
    for (value, lang) in [("Look", Lang::En), ("Do it", Lang::En), ("Ansehen", Lang::De), ("Los", Lang::De)] {
        assert_eq!(broken("azworkspace-look", value, lang, true), [VAGUE], "{value}");
        // the same word elsewhere is judged by a person
        assert_eq!(broken("azworkspace-look", value, lang, false), NONE, "{value}");
    }
    for (value, lang) in [("Open server", Lang::En), ("Save", Lang::En), ("Server öffnen", Lang::De), ("Löschen", Lang::De)] {
        assert_eq!(broken("azworkspace-open-server", value, lang, true), NONE, "{value}");
    }
}

/// "Noch kein Wiederherstellun...": a state in the Help row of the sidebar, cut off.
#[test]
fn a_state_in_the_help_row_of_a_sidebar_is_seen() {
    let plan = |help: &str| format!("use azul_appkit::sidebar_rules::Plan;\nPlan {{\n    statuses,\n    help: {help},\n    user,\n}}\n");
    assert_eq!(sidebar_help(&plan("ws.recovery_line().unwrap_or_default().to_string()")), [HelpRow::Computed("ws.recovery_line().unwrap_or_default().to_string()".to_string())]);
    assert_eq!(sidebar_help(&plan("\"azmail-file-help\".to_string()")), [HelpRow::Key("azmail-file-help".to_string())]);
    assert_eq!(sidebar_help(&plan("if s.phone { String::new() } else { \"aznotes-help\".to_string() }")), [HelpRow::Key("aznotes-help".to_string())]);
    assert_eq!(sidebar_help(&plan("String::new()")), []);
    // another `help:` of a file without a sidebar
    assert_eq!(sidebar_help("    help: &str,\n"), []);
}
