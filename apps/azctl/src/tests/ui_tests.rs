//! No azul calls here: the words of a plan's confirm.

use super::*;
use crate::model::{self, ActionDoc, Body, Document, Parsed};

fn plan_of(json: &str) -> ActionDoc {
    match model::parse(json, Some(0)) {
        Parsed::Doc(Document {
            body: Body::Action(a),
            ..
        }) => a,
        other => panic!("not a plan: {other:?}"),
    }
}

#[test]
fn a_paid_plan_says_it_costs_money_and_its_red_confirm_tells_a_screen_reader_why() {
    let _words = crate::l10n::in_english();
    let order = plan_of(include_str!("../../fixtures/block-order-plan.json"));
    assert_eq!(
        confirm_text(&order, false),
        "It will cost money.\n\nBefore you confirm: dc1 bills from the order on: 3 x EUR 104.00 \
         a month and the setup fee\n\nWhat happens:"
    );
    assert_eq!(confirm_warning(&order, false).as_deref(), Some("This costs money."));
    assert!(
        confirm_text(&order, true)
            .starts_with("It runs against the LIVE environment. It will cost money."),
        "LIVE first"
    );
    assert_eq!(
        confirm_warning(&order, true).as_deref(),
        Some("This costs money and runs against the LIVE environment.")
    );
}

#[test]
fn a_destructive_plan_cannot_be_undone_and_a_harmless_one_keeps_a_plain_confirm() {
    let _words = crate::l10n::in_english();
    let provision = plan_of(include_str!("../../fixtures/node-provision-plan.json"));
    assert_eq!(
        confirm_warning(&provision, false).as_deref(),
        Some("This cannot be undone.")
    );
    let mut both = provision.clone();
    both.costs_money = true;
    assert_eq!(
        confirm_warning(&both, true).as_deref(),
        Some("This costs money, cannot be undone and runs against the LIVE environment.")
    );
    let mut harmless = provision;
    harmless.destructive = false;
    harmless.warnings.clear();
    assert_eq!(confirm_warning(&harmless, false), None, "a plain primary Confirm");
    assert_eq!(confirm_text(&harmless, false), "What happens:");
    harmless.steps.clear();
    assert_eq!(confirm_text(&harmless, false), "", "nothing to say over no steps");
}

/// The confirm names where the action runs, never the command line it would be in a terminal.
#[test]
fn the_confirm_names_the_environment_and_no_command_line() {
    let _words = crate::l10n::in_english();
    let detail = confirm_detail("trial");
    assert_eq!(detail, "Runs on the trial environment.");
    assert!(!detail.contains("azctl") && !detail.contains("--yes"), "{detail}");
}

/// The labels of the buttons AzCtl's source names (`button`, `primary`, `icon_button` with a
/// key of the resources), each with the file it is in.
fn button_labels() -> Vec<(String, String)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut out = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("src").flatten() {
        let path = entry.path();
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if !name.ends_with(".rs") {
            continue;
        }
        let src = std::fs::read_to_string(&path).expect("a source file");
        for call in ["button(", "primary(", "icon_button("] {
            let mut rest = src.as_str();
            while let Some(at) = rest.find(call) {
                let before = rest[..at].chars().last();
                rest = &rest[at + call.len()..];
                if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                if let Some(label) = rest.trim_start().strip_prefix("\"azctl-").and_then(|r| r.split('"').next()) {
                    out.push((name.clone(), format!("azctl-{label}")));
                }
            }
        }
    }
    out
}

/// The value of `key` in a resource, when it has one.
fn message<'a>(source: &'a str, key: &str) -> Option<&'a str> {
    let head = format!("{key} = ");
    source.lines().find_map(|l| l.strip_prefix(head.as_str()))
}

/// A button's tooltip, where it has one, is `<label>-tip` in English and German without
/// placeables (a button's tooltip is shown without arguments).
#[test]
fn a_buttons_tooltip_where_it_has_one_takes_no_arguments() {
    // a tooltip only where the label alone is not clear (the resources' text rules): a button
    // without a `-tip` has none
    let labels = button_labels();
    assert!(labels.len() > 50, "the scan found the buttons: {}", labels.len());
    for (lang, source) in [("en", crate::l10n::EN), ("de", crate::l10n::DE)] {
        for (file, label) in &labels {
            let key = format!("{label}-tip");
            let Some(words) = message(source, &key) else {
                continue;
            };
            assert!(!words.contains("{ $"), "{lang}: {file}: {key} needs no arguments: {words}");
        }
    }
}

/// A button's tooltip is its label's `-tip` message; a name, or a key without a tip, has none.
#[test]
fn a_buttons_tooltip_is_its_labels_tip_message() {
    let _words = crate::l10n::in_english();
    assert_eq!(
        button_tip("azctl-trouble-rebuild").as_deref(),
        Some("Makes the local environment anew for this version and starts it; its test data and test drives go.")
    );
    assert_eq!(button_tip("azctl-frame-refresh"), None, "a label that says it all has none");
    assert_eq!(button_tip("azctl-word-yes"), None, "a key without a tip");
    assert_eq!(button_tip("Refresh"), None, "a name");
}

/// A tooltip waits for the hover delay, like a title in a browser: AzCtl gives the words to
/// azul as the node's title and never opens the tooltip window itself when the pointer enters.
#[test]
fn a_tooltip_is_the_nodes_title_and_waits_for_the_hover_delay() {
    let ui = include_str!("../ui.rs");
    assert!(ui.contains("AttributeType::Title"), "tooltips are titles");
    assert!(!ui.contains("HoverEventFilter::MouseEnter"), "no tooltip opens on MouseEnter");
}

/// Every action's label (`ActionKind::label`, the changes submitted without a confirm): azctl's
/// command path, which the window never shows.
fn action_labels() -> Vec<String> {
    let mut out: Vec<String> = include_str!("../actions.rs")
        .lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("ActionKind::")?;
            let (_, label) = rest.split_once(" => \"")?;
            Some(label.strip_suffix("\",")?.to_string())
        })
        .collect();
    out.extend(
        [
            "dev up", "dev down", "dev disk add", "dev node add", "dev drive create",
            "dev open-azdrive", "alerts mute", "alerts unmute", "alerts test",
            "alerts silence expire", "config set", "disk compact --abort", "image import-ci",
            "image reproduce", "image sign", "image upload", "image verify", "repair now",
            "repair pause", "repair resume", "scrub start", "server confirm", "reports add",
            "authority add",
        ]
        .map(String::from),
    );
    out
}

/// A confirm's title, the status bar, a progress panel and a notice name an action in words,
/// never by the command a terminal would run.
#[test]
fn an_action_is_named_in_words_never_by_its_command() {
    let _words = crate::l10n::in_english();
    assert_eq!(action_words("disk evacuate"), "Move data off a disk");
    assert_eq!(action_words("disk compact --abort"), "Stop cleaning up a disk");
    assert_eq!(confirm_title("map apply"), "Publish the cluster map: check the plan");
    let labels = action_labels();
    assert!(labels.len() > 70, "{}", labels.len());
    for label in labels {
        assert_ne!(action_words(&label), label, "{label} has no words");
    }
    assert_eq!(action_words("something new"), "something new", "an unknown label stays");
}
