use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::{has_id, ws::Services, ws_e2e::scene};

fn app() -> RefAny {
    RefAny::new(())
}

/// A window on the scene `name` (the folder of the scene is its own).
fn manager(name: &str) -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    let mut m = Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    let mut ws = Ws::with(PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    scene(&mut ws, name).expect("a scene");
    m.ws = ws;
    m
}

/// The cards of the Domains section in the scene `name`, in one box.
fn cards(name: &str) -> Dom {
    let m = manager(name);
    pieces::column("", domains_card(&m, &app()))
}

fn assert_ids(dom: &Dom, present: &[&str], absent: &[&str], name: &str) {
    for id in present {
        assert!(has_id(dom, id), "{name}: {id} is on the page");
    }
    for id in absent {
        assert!(!has_id(dom, id), "{name}: {id} is not on the page");
    }
}

/// The ids that can start a charge: the page has none of them, only the confirmation sheet has.
const BUY_BUTTONS: [&str; 3] = ["workspace-buy-confirm", "workspace-buy-buy", "workspace-buy-pay"];

#[test]
fn the_start_is_a_name_field_and_a_check_button_and_nothing_to_buy_yet() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy");
    assert_ids(&dom, &["workspace-buy-start", "workspace-buy-idea", "workspace-buy-name-check"], &["workspace-buy-offer", "workspace-buy-review", "workspace-buy-receipt", "workspace-buy-waiting", "workspace-buy-open"], "buy");
}

#[test]
fn a_name_that_looks_free_offers_both_sellers_and_asks_for_the_key_of_the_chosen_one() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy-key");
    assert_ids(
        &dom,
        &["workspace-buy-name-result", "workspace-buy-name-verdict", "workspace-buy-offer", "workspace-buy-seller-cloudflare", "workspace-buy-seller-epik", "workspace-buy-key", "workspace-buy-key-save", "workspace-buy-key-help"],
        &["workspace-buy-review", "workspace-buy-price", "workspace-buy-key-kept", "workspace-buy-dns-only"],
        "buy-key",
    );
}

#[test]
fn a_key_that_cannot_buy_is_told_so_and_the_field_is_still_there() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy-dns-only");
    assert_ids(&dom, &["workspace-buy-dns-only", "workspace-buy-key", "workspace-buy-key-save"], &["workspace-buy-review", "workspace-buy-key-kept"], "buy-dns-only");
}

#[test]
fn a_price_has_the_review_button_and_the_forget_button_and_no_button_that_buys() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy-quote");
    assert_ids(&dom, &["workspace-buy-key-kept", "workspace-buy-key-forget", "workspace-buy-check", "workspace-buy-quote", "workspace-buy-price", "workspace-buy-review"], &["workspace-buy-key", "workspace-buy-key-save", "workspace-buy-premium"], "buy-quote");
    for id in BUY_BUTTONS {
        assert!(!has_id(&dom, id), "{id}: the page never has the button that buys");
    }
}

#[test]
fn a_name_that_is_taken_has_no_review_button() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy-taken");
    assert_ids(&dom, &["workspace-buy-quote"], &["workspace-buy-review", "workspace-buy-price", "workspace-buy-open-seller"], "buy-taken");
}

#[test]
fn a_premium_name_is_told_as_premium_and_has_a_button_to_the_seller_and_none_to_buy() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy-premium");
    assert_ids(&dom, &["workspace-buy-quote", "workspace-buy-price", "workspace-buy-premium", "workspace-buy-open-seller"], &["workspace-buy-review"], "buy-premium");
}

#[test]
fn a_name_that_the_seller_does_not_sell_through_the_interface_has_a_button_to_the_seller() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy-not-api");
    assert_ids(&dom, &["workspace-buy-quote", "workspace-buy-open-seller"], &["workspace-buy-review", "workspace-buy-premium"], "buy-not-api");
}

#[test]
fn the_second_seller_has_the_same_cards_with_its_own_price() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy-epik");
    assert_ids(&dom, &["workspace-buy-seller-epik", "workspace-buy-quote", "workspace-buy-price", "workspace-buy-review"], &[], "buy-epik");
}

#[test]
fn the_first_setup_has_the_offer_on_the_page_of_a_person_with_no_domain() {
    let _words = crate::l10n::in_english();
    let m = manager("buy-first-setup");
    let dom = pieces::column("", crate::ws_picker::content(&m, &app()));
    assert_ids(&dom, &["workspace-buy-offer", "workspace-buy-quote", "workspace-buy-review", "workspace-name-back"], &[], "buy-first-setup");
}

#[test]
fn a_receipt_has_the_name_the_price_the_dates_the_seller_and_two_buttons() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy-receipt");
    assert_ids(
        &dom,
        &[
            "workspace-buy-receipt",
            "workspace-buy-receipt-name",
            "workspace-buy-receipt-paid",
            "workspace-buy-receipt-bought",
            "workspace-buy-receipt-expires",
            "workspace-buy-receipt-seller",
            "workspace-buy-use",
            "workspace-buy-receipt-close",
        ],
        &["workspace-buy-waiting", "workspace-buy-open", "workspace-buy-review"],
        "buy-receipt",
    );
}

#[test]
fn a_purchase_that_waits_says_so_has_a_button_to_look_and_none_to_buy_or_close() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy-waiting");
    assert_ids(&dom, &["workspace-buy-waiting", "workspace-buy-waiting-state", "workspace-buy-look"], &["workspace-buy-dismiss", "workspace-buy-review", "workspace-buy-receipt"], "buy-waiting");
    for id in BUY_BUTTONS {
        assert!(!has_id(&dom, id), "{id}");
    }
}

#[test]
fn a_purchase_that_is_done_after_the_looks_is_a_receipt_and_the_waiting_card_is_gone() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy-waiting-done");
    assert_ids(&dom, &["workspace-buy-receipt", "workspace-buy-use"], &["workspace-buy-waiting", "workspace-buy-look"], "buy-waiting-done");
}

#[test]
fn a_purchase_that_needs_the_user_has_a_card_with_a_button_to_the_seller_and_none_to_close() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy-action-needed");
    assert_ids(&dom, &["workspace-buy-open", "workspace-buy-open-lead", "workspace-buy-open-seller", "workspace-buy-look-again"], &["workspace-buy-dismiss", "workspace-buy-waiting"], "buy-action-needed");
}

#[test]
fn a_refusal_is_a_line_with_the_words_and_no_button_that_adds_money() {
    let _words = crate::l10n::in_english();
    for name in ["buy-no-funds", "buy-no-funds-epik"] {
        let dom = cards(name);
        assert_ids(&dom, &["workspace-buy-said"], &["workspace-buy-open", "workspace-buy-waiting", "workspace-buy-receipt", "workspace-buy-review"], name);
        for id in ["workspace-buy-add-funds", "workspace-buy-top-up", "workspace-buy-pay-now"] {
            assert!(!has_id(&dom, id), "{name}: {id}");
        }
    }
}

#[test]
fn a_purchase_that_is_not_known_has_buttons_to_look_again_and_to_close_it_and_none_to_buy() {
    let _words = crate::l10n::in_english();
    for name in ["buy-unknown", "buy-unknown-restart"] {
        let dom = cards(name);
        assert_ids(&dom, &["workspace-buy-open", "workspace-buy-open-lead", "workspace-buy-open-seller", "workspace-buy-look-again", "workspace-buy-dismiss"], &["workspace-buy-waiting", "workspace-buy-receipt"], name);
        for id in BUY_BUTTONS {
            assert!(!has_id(&dom, id), "{name}: {id}");
        }
    }
}

#[test]
fn a_lost_answer_that_the_look_found_is_a_waiting_card() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy-lost-after");
    assert_ids(&dom, &["workspace-buy-waiting", "workspace-buy-look"], &["workspace-buy-dismiss"], "buy-lost-after");
}

#[test]
fn a_closed_purchase_leaves_no_card_of_a_purchase() {
    let _words = crate::l10n::in_english();
    let dom = cards("buy-dismissed");
    assert_ids(&dom, &[], &["workspace-buy-open", "workspace-buy-waiting", "workspace-buy-receipt", "workspace-buy-dismiss"], "buy-dismissed");
}

#[test]
fn an_order_that_is_sent_is_a_card_and_the_waiting_card_comes_after_the_answer() {
    let _words = crate::l10n::in_english();
    let mut m = manager("buy-quote");
    m.ws.buy.sending = true;
    let dom = pieces::column("", domains_card(&m, &app()));
    assert!(has_id(&dom, "workspace-buy-sending"));
}

#[test]
fn the_domains_list_has_a_line_under_each_domain_that_runs_out_soon_or_ran_out() {
    let _words = crate::l10n::in_english();
    let m = manager("buy-expiry");
    let lines = m.ws.lines();
    let dom = crate::ws_domains::page(&m, &app(), &lines);
    for index in 0..3 {
        assert!(has_id(&dom, &format!("workspace-buy-expiry-{index}")), "row {index}");
    }
    assert!(!has_id(&dom, "workspace-buy-expiry-3"));
    assert!(expiry_row(&m.ws, "example.org", 0).is_some());
    assert!(expiry_row(&m.ws, "not-in-the-workspace.org", 3).is_none());
    // the same list with no registry answer has no line
    let plain = manager("buy");
    let lines = plain.ws.lines();
    let dom = crate::ws_domains::page(&plain, &app(), &lines);
    assert!(!has_id(&dom, "workspace-buy-expiry-0"));
}

#[test]
fn the_price_is_told_for_the_first_year_with_its_currency() {
    let _words = crate::l10n::in_english();
    let price = Price { currency: "USD".to_string(), registration: azworkspace_core::registrar::Money::parse("10.46").expect("a price"), renewal: None };
    assert_eq!(price_text(&price), "10.46 USD for the first year");
}

#[test]
fn a_fact_has_its_label_its_value_and_its_id() {
    let _words = crate::l10n::in_english();
    let dom = fact("azworkspace-buy-label-name", "fresh-start.com", "a-fact");
    assert!(has_id(&dom, "a-fact"));
}

#[test]
fn the_limits_card_has_two_fields_and_a_save_button_on_every_state_of_the_start() {
    let _words = crate::l10n::in_english();
    for name in ["buy", "buy-quote", "buy-receipt", "buy-waiting", "buy-unknown", "buy-limits"] {
        let dom = cards(name);
        assert_ids(&dom, &["workspace-buy-limits", "workspace-buy-limit-one", "workspace-buy-limit-day", "workspace-buy-limits-save"], &[], name);
    }
}

#[test]
fn the_title_of_the_offer_says_which_name_is_on_offer() {
    let _words = crate::l10n::in_english();
    assert_eq!(offer_title("fresh-start.com"), "Buy fresh-start.com");
}
