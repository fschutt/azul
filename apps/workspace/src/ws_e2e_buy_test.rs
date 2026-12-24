use azworkspace_core::{admin_model::Workspace, checks::Level, limits::Limits};

use super::*;
use crate::ws::{Services, Sheet};

fn window() -> Ws {
    Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None)
}

fn state(ws: &Ws) -> serde_json::Value {
    serde_json::from_str(&crate::ws_e2e::state_json(ws)).expect("the state is JSON")
}

/// The window in the scene `name`, and its state op.
fn shown(name: &str) -> (Ws, serde_json::Value) {
    let mut ws = window();
    assert_eq!(scene(&mut ws, name), Ok(()), "{name}");
    let found = state(&ws);
    (ws, found)
}

#[test]
fn every_scene_of_get_a_domain_is_in_the_list_of_all_scenes_once_and_can_be_shown() {
    for &name in SCENES {
        assert!(is_scene(name), "{name}");
        assert_eq!(crate::ws_e2e::SCENES.iter().filter(|known| **known == name).count(), 1, "{name} is in the list of all scenes once");
        let mut ws = window();
        assert_eq!(crate::ws_e2e::scene(&mut ws, name), Ok(()), "{name}");
    }
    assert!(!is_scene("servers"));
    assert!(scene(&mut window(), "servers").is_err());
}

#[test]
fn the_scenes_cover_what_the_brief_asks_for() {
    for name in [
        "sheet-buy-confirm",
        "sheet-buy-price-changed",
        "buy-premium",
        "buy-no-funds",
        "buy-receipt",
        "buy-waiting",
        "buy-unknown-restart",
        "buy-expiry",
    ] {
        assert!(is_scene(name), "{name}");
    }
}

#[test]
fn no_scene_before_the_confirmation_has_sent_a_call_that_buys_or_charged_anything() {
    for name in [
        "buy",
        "buy-key",
        "buy-dns-only",
        "buy-quote",
        "buy-taken",
        "buy-premium",
        "buy-not-api",
        "buy-first-setup",
        "buy-epik",
        "sheet-buy-confirm",
        "sheet-buy-confirm-epik",
        "buy-expiry",
    ] {
        let (_, found) = shown(name);
        for key in ["buy_register_calls", "buy_charges", "buy_epik_creates", "buy_epik_charges"] {
            assert_eq!(found[key], 0, "{name}: {key}");
        }
    }
}

#[test]
fn a_purchase_that_is_sent_is_sent_once_whatever_came_back() {
    for name in ["buy-receipt", "buy-waiting", "buy-waiting-done", "buy-action-needed", "buy-lost-after", "sheet-buy-price-changed", "buy-no-funds"] {
        let (_, found) = shown(name);
        let calls = found["buy_register_calls"].as_u64().unwrap_or(99);
        // a price that changed or an account without funds stops the purchase before the register call
        let expected = u64::from(!matches!(name, "sheet-buy-price-changed"));
        assert_eq!(calls, expected, "{name}");
    }
}

#[test]
fn a_call_that_never_left_the_computer_is_looked_at_by_name_and_never_sent_again() {
    for name in ["buy-unknown", "buy-unknown-restart"] {
        let (ws, found) = shown(name);
        assert_eq!(found["buy_register_calls"], 0, "{name}");
        assert_eq!(found["buy_charges"], 0, "{name}");
        assert_eq!(found["buy_open"], 1, "{name}");
        assert!(found["buy_following"].is_null(), "{name}");
        assert!(found["buy_said"].is_string(), "{name}: the page says what is not known");
        assert_eq!(ws.buy.open_count(), 1, "{name}");
    }
}

#[test]
fn the_start_asks_for_a_key_and_a_key_that_cannot_buy_is_not_kept() {
    let (_, found) = shown("buy");
    assert_eq!(found["buy_key"], "missing");
    assert_eq!(found["section"], "domains");
    let (_, found) = shown("buy-key");
    assert_eq!(found["buy_key"], "missing");
    assert_eq!(found["buy_name"], NAME_FREE);
    assert!(found["buy_quote"].is_null());
    let (_, found) = shown("buy-dns-only");
    assert_eq!(found["buy_key"], "dns-only");
    assert!(found["buy_quote"].is_null());
}

#[test]
fn the_scenes_of_the_price_say_what_the_seller_said() {
    for (name, verdict, price) in [
        ("buy-quote", "can-buy", Some("10.46 USD")),
        ("buy-taken", "taken", None),
        ("buy-premium", "premium", Some("2400.00 USD")),
        ("buy-not-api", "not-via-api", None),
        ("buy-first-setup", "can-buy", Some("10.46 USD")),
        ("buy-epik", "can-buy", Some("12.99 USD")),
    ] {
        let (_, found) = shown(name);
        assert_eq!(found["buy_quote"], verdict, "{name}");
        match price {
            Some(price) => assert_eq!(found["buy_price"], price, "{name}"),
            None => assert!(found["buy_price"].is_null(), "{name}"),
        }
    }
}

#[test]
fn the_first_setup_scene_is_the_page_of_a_person_with_no_domain() {
    let (ws, found) = shown("buy-first-setup");
    assert!(crate::ws_email::shows(&ws, azworkspace_core::admin_model::Page::Domain));
    assert_eq!(found["buy_seller"], "cloudflare");
    assert_eq!(found["buy_key"], "kept");
}

#[test]
fn the_second_seller_is_epik_with_its_own_key_and_its_own_ledger() {
    let (_, found) = shown("buy-epik");
    assert_eq!(found["buy_seller"], "epik");
    assert_eq!(found["buy_key"], "kept");
    let (_, found) = shown("sheet-buy-confirm-epik");
    assert_eq!(found["buy_seller"], "epik");
    assert_eq!(found["buy_confirm"], true);
}

#[test]
fn the_confirmation_scenes_have_the_sheet_open_and_nothing_sent() {
    for name in ["sheet-buy-confirm", "sheet-buy-confirm-epik"] {
        let (ws, found) = shown(name);
        assert_eq!(found["buy_confirm"], true, "{name}");
        assert_eq!(found["sheet"], "buy-confirm", "{name}");
        assert_eq!(ws.sheet, Sheet::Buy(crate::ws_buy::BuySheet::Confirm), "{name}");
        assert_eq!(found["buy_sending"], false, "{name}");
    }
}

#[test]
fn a_price_that_changed_stops_the_purchase_and_asks_again_with_the_new_price() {
    let (ws, found) = shown("sheet-buy-price-changed");
    assert_eq!(found["buy_register_calls"], 0);
    assert_eq!(found["buy_charges"], 0);
    assert_eq!(found["buy_confirm"], true);
    assert_eq!(found["buy_price"], "12.99 USD");
    assert_eq!(found["sheet"], "buy-confirm");
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-buy-price-changed"));
    let shown = shown_of(&ws).expect("the confirmation shows the new price");
    assert_eq!(shown.price, "12.99");
}

#[test]
fn an_answer_that_came_at_once_is_a_receipt_and_the_name_was_charged_once() {
    let (_, found) = shown("buy-receipt");
    assert_eq!(found["buy_receipt"], NAME_FREE);
    assert_eq!(found["buy_receipts"], 1);
    assert_eq!(found["buy_charges"], 1);
    assert_eq!(found["buy_register_calls"], 1);
    assert!(found["buy_following"].is_null());
    assert_eq!(found["buy_open"], 0);
}

#[test]
fn an_answer_that_asks_to_wait_is_only_looked_at_until_it_is_done() {
    let (_, found) = shown("buy-waiting");
    assert_eq!(found["buy_following"], NAME_FREE);
    assert_eq!(found["buy_charges"], 0);
    assert_eq!(found["buy_open"], 1);
    assert!(found["buy_receipt"].is_null());
    let (_, found) = shown("buy-waiting-done");
    assert_eq!(found["buy_receipt"], NAME_FREE);
    assert_eq!(found["buy_charges"], 1);
    assert_eq!(found["buy_register_calls"], 1, "looking is a GET: nothing was registered twice");
    assert_eq!(found["buy_open"], 0);
    assert!(found["buy_following"].is_null());
}

#[test]
fn a_purchase_that_needs_the_user_stops_the_looking_and_says_where_to_go() {
    let (ws, found) = shown("buy-action-needed");
    assert!(found["buy_following"].is_null());
    assert_eq!(found["buy_said"], "azworkspace-reg-state-action");
    assert_eq!(found["buy_charges"], 0);
    // the purchase is still open: it is not bought a second time while it is
    assert_eq!(ws.buy.open_count(), 1);
}

#[test]
fn an_account_without_funds_is_told_in_plain_words_and_nothing_is_open() {
    let (_, found) = shown("buy-no-funds");
    assert_eq!(found["buy_said"], "azworkspace-reg-no-funds");
    assert_eq!(found["buy_charges"], 0);
    assert_eq!(found["buy_open"], 0);
    assert_eq!(found["buy_receipts"], 0);
    let (_, found) = shown("buy-no-funds-epik");
    assert_eq!(found["buy_said"], "azworkspace-epik-balance-low");
    assert_eq!(found["buy_epik_creates"], 0, "the balance is read before the order is sent");
    assert_eq!(found["buy_epik_charges"], 0);
    assert_eq!(found["buy_open"], 0);
}

#[test]
fn a_lost_answer_is_looked_at_and_finds_the_registration_that_was_made() {
    let (ws, found) = shown("buy-lost-after");
    assert_eq!(found["buy_register_calls"], 1);
    assert_eq!(found["buy_following"], NAME_FREE);
    assert_eq!(ws.buy.open_count(), 1);
}

#[test]
fn a_purchase_that_is_closed_by_the_user_is_not_open_any_more() {
    let (ws, found) = shown("buy-dismissed");
    assert_eq!(found["buy_open"], 0);
    assert_eq!(found["buy_register_calls"], 0);
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-buy-dismissed"));
}

#[test]
fn the_restart_scene_has_a_new_window_and_the_same_journal() {
    let (ws, found) = shown("buy-unknown-restart");
    assert!(ws.buy.loaded);
    assert!(!ws.buy.books[Seller::Cloudflare.index()].intents.is_empty());
    assert_eq!(found["buy_open"], 1);
    assert_eq!(found["buy_confirm"], false);
}

#[test]
fn the_expiry_scene_has_three_names_of_the_workspace_that_run_out() {
    let (ws, found) = shown("buy-expiry");
    assert_eq!(found["buy_expiry"], 3);
    let lines = crate::ws_buy::lines(&ws);
    assert_eq!(lines.len(), 3);
    for (name, level) in [("example.org", Level::Warn), ("my-pages.net", Level::Fail), ("old-name.org", Level::Fail)] {
        let line = lines.iter().find(|line| line.source == name).unwrap_or_else(|| panic!("a line for {name}"));
        assert_eq!(line.level, level, "{name}");
    }
    let keys: Vec<&str> = lines.iter().map(|line| line.words.key.as_str()).collect();
    assert!(keys.contains(&"azworkspace-buy-expires-yellow"));
    assert!(keys.contains(&"azworkspace-buy-expires-red"));
    assert!(keys.contains(&"azworkspace-buy-expired"));
}

#[test]
fn a_run_for_users_has_no_simulator_ledgers_in_its_state() {
    let ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::real(), None);
    let found = state(&ws);
    for key in ["buy_register_calls", "buy_charges", "buy_epik_creates", "buy_epik_charges"] {
        assert!(found[key].is_null(), "{key}");
    }
}

#[test]
fn the_limits_scene_has_the_limits_that_were_typed_and_the_over_limit_scene_stops_the_purchase() {
    let (_, found) = shown("buy-limits");
    assert_eq!(found["buy_limit_one"], "80.00");
    assert_eq!(found["buy_limit_day"], "150.00");
    assert_eq!(found["notice"], "azworkspace-buy-limits-saved");
    let (_, found) = shown("buy-over-limit");
    assert_eq!(found["buy_limit_one"], "5.00");
    assert_eq!(found["buy_said"], "azworkspace-reg-over-cap");
    assert_eq!(found["buy_register_calls"], 0);
    assert_eq!(found["buy_charges"], 0);
    assert_eq!(found["buy_open"], 0);
}
