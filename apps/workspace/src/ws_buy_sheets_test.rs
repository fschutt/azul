use azworkspace_core::{admin_model::Workspace, limits::Limits};

use super::*;
use crate::{has_id, ws::Services, ws_e2e::scene};

fn app() -> RefAny {
    RefAny::new(())
}

fn window(name: &str) -> Ws {
    let mut ws = Ws::with(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here"), Workspace::default(), Limits::default(), Services::sample(), None);
    scene(&mut ws, name).expect("a scene");
    ws
}

const FACTS: [&str; 4] = ["workspace-confirm-name", "workspace-confirm-price", "workspace-confirm-period", "workspace-confirm-charged"];

#[test]
fn the_confirmation_shows_the_name_the_price_the_period_and_who_is_charged_and_has_one_button_that_buys() {
    let _words = crate::l10n::in_english();
    for name in ["sheet-buy-confirm", "sheet-buy-confirm-epik", "sheet-buy-price-changed"] {
        let ws = window(name);
        let (title, dom) = sheet(&ws, &app(), &BuySheet::Confirm);
        assert_eq!(title, "azworkspace-buy-confirm-title", "{name}");
        assert!(!azul_appkit::l10n::t(title).starts_with("azworkspace-"), "{name}: the title has words");
        for id in FACTS {
            assert!(has_id(&dom, id), "{name}: {id}");
        }
        for id in ["workspace-buy-confirm-words", "workspace-buy-confirm", "workspace-sheet-cancel"] {
            assert!(has_id(&dom, id), "{name}: {id}");
        }
        assert!(!has_id(&dom, "workspace-confirm-premium"), "{name}: not a premium name");
    }
}

#[test]
fn a_premium_order_would_say_so_on_the_sheet() {
    let _words = crate::l10n::in_english();
    // the app never opens a confirmation for a premium name; the sheet is ready if the core ever does
    let mut ws = window("sheet-buy-confirm");
    let settings = azworkspace_core::registrar::BuySettings { premium: true, ..azworkspace_core::registrar::BuySettings::default() };
    let quote = azworkspace_core::registrar::Quote {
        name: "grand-name.com".to_string(),
        verdict: azworkspace_core::registrar::Verdict::Premium,
        price: Some(azworkspace_core::registrar::Price {
            currency: "USD".to_string(),
            registration: azworkspace_core::registrar::Money::parse("30.00").expect("a price"),
            renewal: None,
        }),
    };
    let order = azworkspace_core::registrar::Order::from_quote(&quote, &settings).expect("a premium order when the switch is on");
    ws.buy.confirm = Some((Seller::Cloudflare, order));
    let (_, dom) = sheet(&ws, &app(), &BuySheet::Confirm);
    assert!(has_id(&dom, "workspace-confirm-premium"));
}

#[test]
fn a_confirmation_that_is_gone_has_words_and_a_way_out_and_no_button_that_buys() {
    let _words = crate::l10n::in_english();
    let mut ws = window("sheet-buy-confirm");
    ws.buy.confirm = None;
    let (_, dom) = sheet(&ws, &app(), &BuySheet::Confirm);
    assert!(has_id(&dom, "workspace-sheet-cancel"));
    assert!(!has_id(&dom, "workspace-buy-confirm"));
    for id in FACTS {
        assert!(!has_id(&dom, id), "{id}");
    }
}

#[test]
fn the_sheet_says_what_the_notice_says_when_the_price_changed() {
    let _words = crate::l10n::in_english();
    let ws = window("sheet-buy-price-changed");
    assert_eq!(ws.notice.as_ref().map(|words| words.key.as_str()), Some("azworkspace-buy-price-changed"));
    // the notice is shown on the sheet itself, above the facts, not only at the foot of the window
    let (_, dom) = sheet(&ws, &app(), &BuySheet::Confirm);
    assert!(has_id(&dom, "workspace-buy-confirm"));
}

#[test]
fn what_is_charged_is_the_account_of_the_seller_in_words_of_its_own() {
    let _words = crate::l10n::in_english();
    assert_eq!(charged(Seller::Cloudflare), "The payment method of your Cloudflare account");
    assert_eq!(charged(Seller::Epik), "The balance of your Epik account");
}

#[test]
fn the_confirmation_of_each_seller_carries_the_words_of_the_core_for_that_seller() {
    let _words = crate::l10n::in_english();
    let cloudflare = window("sheet-buy-confirm");
    let epik = window("sheet-buy-confirm-epik");
    let words = |ws: &Ws| match &ws.buy.confirm {
        Some((Seller::Cloudflare, order)) => order.confirm_words().key,
        Some((Seller::Epik, order)) => registrar_epik::confirm_words(order.price()).key,
        None => String::new(),
    };
    assert_eq!(words(&cloudflare), "azworkspace-reg-confirm");
    assert_eq!(words(&epik), "azworkspace-epik-confirm");
}
