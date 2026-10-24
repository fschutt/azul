//! No azul calls here: the words of a plan's confirm.

use super::*;
use crate::model::{self, ActionDoc, Body, Document, Parsed};

fn plan_of(json: &str) -> ActionDoc {
    crate::l10n::in_english();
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
    let order = plan_of(include_str!("../../fixtures/block-order-plan.json"));
    assert_eq!(
        confirm_text(&order, false),
        "It costs money.\n\nBefore you confirm: Hetzner bills from the order on: 3 x EUR 104.00 \
         a month and the setup fee\n\nWhat happens:"
    );
    assert_eq!(confirm_warning(&order, false).as_deref(), Some("This costs money."));
    assert!(
        confirm_text(&order, true)
            .starts_with("It runs against the LIVE environment. It costs money."),
        "LIVE first"
    );
    assert_eq!(
        confirm_warning(&order, true).as_deref(),
        Some("This costs money and runs against the LIVE environment.")
    );
}

#[test]
fn a_destructive_plan_cannot_be_undone_and_a_harmless_one_keeps_a_plain_confirm() {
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
    crate::l10n::in_english();
    let detail = confirm_detail("trial");
    assert_eq!(detail, "Runs on the trial environment.");
    assert!(!detail.contains("azctl") && !detail.contains("--yes"), "{detail}");
}
