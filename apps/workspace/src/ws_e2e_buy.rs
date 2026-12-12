//! The scenes of "Get a domain" (the Domains section and the page "I do not have a domain yet" of
//! the first setup): the start with no key, the key that cannot buy, the price, a name that is
//! taken, premium or not sold through the API, the same on the first setup, the second seller, the
//! three states of the confirmation, the receipt of an answer that came at once, the purchase that
//! waits and what it comes to, the refusals (no funds), a lost answer (looked at, never bought
//! again), the purchase that is not known after a restart, and the line about a domain that runs out.
//! The scenes of the other sections are in `ws_e2e`.
//!
//! **No scene reaches a real registrar.** The window of a scene has the simulators of the testbeds
//! at the host names of the registrars (a Cloudflare account that can pay and an Epik account with
//! 20 dollars), a key store and the journals in memory, and a clock that only counts
//! (`Services::sample`). The text a scene types as a key is the made-up key of the simulators. Only
//! the ledgers of the simulators "bill".

use azworkspace_core::{
    admin_model::{self, Goal, Onboarding, Page, Workspace},
    registrar::{Shown, Verdict},
};
use azworkspace_testbeds::registrar_sim::{Plan, Terminal};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_buy::{BuyAct, Seller},
    ws_buy_fakes::{BuyWorld, NAME_EPIK, NAME_FREE, NAME_NOT_API, NAME_PREMIUM, NAME_TAKEN, SAMPLE_BUY_TOKEN, SAMPLE_DNS_ONLY_TOKEN, SAMPLE_EPIK_KEY},
    ws_e2e::{press, reset, scratch},
    ws_nav::Section,
    ws_vm_fakes::Lose,
};

/// The scenes this file makes.
static SCENES: [&str; 25] = [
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
    "sheet-buy-price-changed",
    "buy-receipt",
    "buy-waiting",
    "buy-waiting-done",
    "buy-action-needed",
    "buy-no-funds",
    "buy-no-funds-epik",
    "buy-lost-after",
    "buy-unknown",
    "buy-unknown-restart",
    "buy-dismissed",
    "buy-limits",
    "buy-over-limit",
    "buy-expiry",
];

/// Whether `name` is one of them.
pub(crate) fn is_scene(name: &str) -> bool {
    SCENES.contains(&name)
}

/// What the state op calls what the seller said about a name.
fn verdict_name(verdict: &Verdict) -> &'static str {
    match verdict {
        Verdict::CanBuy => "can-buy",
        Verdict::Premium => "premium",
        Verdict::Taken => "taken",
        Verdict::NotViaApi => "not-via-api",
        Verdict::NotSupported => "not-supported",
        Verdict::NotAllowed => "not-allowed",
        Verdict::Other(_) => "other",
    }
}

/// The keys "Get a domain" adds to the state op. The ledgers of the simulators are in it, so that a
/// scenario can say what was charged and how many times a call that buys was sent; a run for users
/// has none (`null`).
pub(crate) fn add_state(state: &mut serde_json::Value, ws: &Ws) {
    let buy = &ws.buy;
    let world = ws.services.buy.world.as_ref();
    let mut keys = serde_json::Map::new();
    let mut put = |name: &str, value: serde_json::Value| {
        keys.insert(name.to_string(), value);
    };
    put("buy_seller", buy.seller.id().into());
    put("buy_key", buy.keys[buy.seller.index()].name().into());
    put("buy_name", buy.name.clone().into());
    put("buy_quote", buy.quote.as_ref().map(|(_, quote)| verdict_name(&quote.verdict)).into());
    put("buy_price", buy.quote.as_ref().and_then(|(_, quote)| quote.price.as_ref()).map(|price| format!("{} {}", price.registration, price.currency)).into());
    put("buy_confirm", buy.confirm.is_some().into());
    put("buy_sending", buy.sending.into());
    put("buy_following", buy.following.as_ref().map(|following| following.name.clone()).into());
    put("buy_open", buy.open_count().into());
    put("buy_receipts", buy.receipts().len().into());
    put("buy_receipt", buy.receipt.as_ref().map(|(_, receipt)| receipt.name.clone()).into());
    put("buy_said", buy.said.as_ref().map(|words| words.key.clone()).into());
    put("buy_expiry", buy.expiry.len().into());
    put("buy_limit_one", buy.settings.per_purchase.to_string().into());
    put("buy_limit_day", buy.settings.per_day.to_string().into());
    put("buy_register_calls", world.map(|world| world.account().registrar.register_calls().len()).into());
    put("buy_charges", world.map(|world| world.account().registrar.ledger().len()).into());
    put("buy_epik_creates", world.map(|world| world.epik().epik_create_calls().len()).into());
    put("buy_epik_charges", world.map(|world| world.epik().epik_ledger().len()).into());
    if let Some(into) = state.as_object_mut() {
        into.extend(keys);
    }
}

/// The window on `workspace`, with the keys looked for and the journals read, as a window that just started.
pub(crate) fn begin(ws: &mut Ws, name: &str, workspace: Workspace) {
    reset(ws, workspace);
    ws.dir = scratch().join(format!("buy-{name}"));
    press(ws, Act::Buy(BuyAct::Load));
    press(ws, Act::Buy(BuyAct::ReadKeys));
}

/// The Domains section of a workspace with no domain yet: the person who has none and wants one.
pub(crate) fn start(ws: &mut Ws, name: &str) {
    begin(ws, name, Workspace::default());
    ws.open_section(Section::Domains);
}

/// The Domains section of the sample workspace, which has a domain and a few servers.
pub(crate) fn start_with_domains(ws: &mut Ws, name: &str) {
    begin(ws, name, admin_model::sample());
    ws.open_section(Section::Domains);
}

/// Page 4 of the first setup, "I do not have a domain yet".
pub(crate) fn start_setup(ws: &mut Ws, name: &str) {
    let onboarding = Onboarding { page: Page::WebAddress, furthest: Page::WebAddress, goal: Some(Goal::Mail), ..Onboarding::default() };
    begin(ws, name, Workspace { onboarding, ..Workspace::default() });
    ws.onboarding_open = true;
    press(ws, Act::NoDomain);
}

/// The name is typed and checked at the registry, as the page does when the button is pressed, and
/// then asked at the seller (which needs a key; without one the page asks for it).
pub(crate) fn look_for(ws: &mut Ws, name: &str) {
    ws.drafts.idea = name.to_string();
    press(ws, Act::CheckName);
    press(ws, Act::Buy(BuyAct::Pick(name.to_string())));
}

/// A key is typed as a user types it, and checked and kept.
pub(crate) fn type_key(ws: &mut Ws, seller: Seller, key: &str) {
    press(ws, Act::Buy(BuyAct::Seller(seller)));
    ws.drafts.buy.key = key.to_string();
    press(ws, Act::Buy(BuyAct::KeySave));
}

/// The name is checked, the key of the seller is typed, and the seller has said what it costs.
pub(crate) fn priced(ws: &mut Ws, seller: Seller, name: &str) {
    press(ws, Act::Buy(BuyAct::Seller(seller)));
    look_for(ws, name);
    type_key(ws, seller, if seller == Seller::Epik { SAMPLE_EPIK_KEY } else { SAMPLE_BUY_TOKEN });
}

/// The confirmation is open for the price on the page.
pub(crate) fn confirmation(ws: &mut Ws, seller: Seller, name: &str) {
    priced(ws, seller, name);
    press(ws, Act::Buy(BuyAct::Review));
}

/// What the confirmation shows.
pub(crate) fn shown_of(ws: &Ws) -> Option<Shown> {
    ws.buy.confirm.as_ref().map(|(_, order)| order.shown())
}

/// The button of the confirmation, as the window handles it.
pub(crate) fn buy_now(ws: &mut Ws) {
    if let Some(shown) = shown_of(ws) {
        press(ws, Act::Buy(BuyAct::Buy(shown)));
    }
}

/// The simulators of the window's web.
pub(crate) fn world_of(ws: &Ws) -> Option<BuyWorld> {
    ws.services.buy.world.clone()
}

/// The limits are typed as a user types them, and kept.
pub(crate) fn set_limits(ws: &mut Ws, per_purchase: &str, per_day: &str) {
    ws.drafts.buy.per_purchase = per_purchase.to_string();
    ws.drafts.buy.per_day = per_day.to_string();
    press(ws, Act::Buy(BuyAct::LimitsSave));
}

/// The next registration of the Cloudflare simulator follows `how`.
pub(crate) fn plan(ws: &Ws, how: Plan) {
    if let Some(world) = world_of(ws) {
        world.account().registrar.plan(how);
    }
}

/// A domain is added to the workspace, as the page of the domains does it.
pub(crate) fn add_domain(ws: &mut Ws, name: &str) {
    let limits = ws.limits.clone();
    if ws.workspace.add_domain(name, &limits).is_ok() {
        ws.domain_view(name);
    }
}

/// Puts the window into the scene `name`.
pub(crate) fn scene(ws: &mut Ws, name: &str) -> Result<(), String> {
    match name {
        "buy" => start(ws, name),
        "buy-key" => {
            start(ws, name);
            look_for(ws, NAME_FREE);
        }
        "buy-dns-only" => {
            start(ws, name);
            look_for(ws, NAME_FREE);
            type_key(ws, Seller::Cloudflare, SAMPLE_DNS_ONLY_TOKEN);
        }
        "buy-quote" => {
            start(ws, name);
            priced(ws, Seller::Cloudflare, NAME_FREE);
        }
        "buy-taken" => {
            start(ws, name);
            priced(ws, Seller::Cloudflare, NAME_TAKEN);
        }
        "buy-premium" => {
            start(ws, name);
            priced(ws, Seller::Cloudflare, NAME_PREMIUM);
        }
        "buy-not-api" => {
            start(ws, name);
            priced(ws, Seller::Cloudflare, NAME_NOT_API);
        }
        "buy-first-setup" => {
            start_setup(ws, name);
            priced(ws, Seller::Cloudflare, NAME_FREE);
        }
        "buy-epik" => {
            start(ws, name);
            priced(ws, Seller::Epik, NAME_EPIK);
        }
        "sheet-buy-confirm" => {
            start(ws, name);
            confirmation(ws, Seller::Cloudflare, NAME_FREE);
        }
        "sheet-buy-confirm-epik" => {
            start(ws, name);
            confirmation(ws, Seller::Epik, NAME_EPIK);
        }
        "sheet-buy-price-changed" => {
            // the seller raised the price after the page showed it: nothing is bought, and the
            // confirmation opens again with the new price
            start(ws, name);
            confirmation(ws, Seller::Cloudflare, NAME_FREE);
            if let Some(world) = world_of(ws) {
                world.account().registrar.reprice(NAME_FREE, "12.99");
            }
            buy_now(ws);
        }
        "buy-receipt" => {
            // the seller answers `201`: the name is registered at once
            start(ws, name);
            plan(ws, Plan { polls_until_done: 0, ignore_prefer: true, ..Plan::default() });
            confirmation(ws, Seller::Cloudflare, NAME_FREE);
            buy_now(ws);
        }
        "buy-waiting" => {
            // the seller answers `202`: it works on it, and the app only looks
            start(ws, name);
            confirmation(ws, Seller::Cloudflare, NAME_FREE);
            buy_now(ws);
        }
        "buy-waiting-done" => {
            // three looks, one after the other: the seller works, works, and is done
            start(ws, name);
            confirmation(ws, Seller::Cloudflare, NAME_FREE);
            buy_now(ws);
            for _ in 0..3 {
                press(ws, Act::Buy(BuyAct::Poll));
            }
        }
        "buy-action-needed" => {
            // the seller wants something from the user: the app stops looking and says where
            start(ws, name);
            plan(ws, Plan { polls_until_done: 1, terminal: Terminal::ActionRequired, ..Plan::default() });
            confirmation(ws, Seller::Cloudflare, NAME_FREE);
            buy_now(ws);
            for _ in 0..2 {
                press(ws, Act::Buy(BuyAct::Poll));
            }
        }
        "buy-no-funds" => {
            // the account cannot pay: nothing was bought, and the page says so in plain words
            start(ws, name);
            if let Some(world) = world_of(ws) {
                world.account().registrar.limit_balance(1);
            }
            confirmation(ws, Seller::Cloudflare, NAME_FREE);
            buy_now(ws);
        }
        "buy-no-funds-epik" => {
            // the balance of the Epik account is too low
            start(ws, name);
            if let Some(world) = world_of(ws) {
                world.epik().epik_balance("5.00");
            }
            confirmation(ws, Seller::Epik, NAME_EPIK);
            buy_now(ws);
        }
        "buy-lost-after" => {
            // the call went through and the answer was lost: the name is looked for, and nothing is sent again
            start(ws, name);
            if let Some(world) = world_of(ws) {
                world.lose_next_purchase(Lose::After);
            }
            confirmation(ws, Seller::Cloudflare, NAME_FREE);
            buy_now(ws);
        }
        "buy-unknown" => {
            // the call never reached the seller: the name is not there, and the app does not know it for sure
            start(ws, name);
            if let Some(world) = world_of(ws) {
                world.lose_next_purchase(Lose::Before);
            }
            confirmation(ws, Seller::Cloudflare, NAME_FREE);
            buy_now(ws);
        }
        "buy-unknown-restart" => {
            // the same, and the app was closed and opened again: the journal is read and the seller is asked, nothing is bought
            start(ws, name);
            if let Some(world) = world_of(ws) {
                world.lose_next_purchase(Lose::Before);
            }
            confirmation(ws, Seller::Cloudflare, NAME_FREE);
            buy_now(ws);
            ws.buy = crate::ws_buy::BuyUi::default();
            press(ws, Act::Buy(BuyAct::Load));
            press(ws, Act::Buy(BuyAct::ReadKeys));
        }
        "buy-dismissed" => {
            // the user looked at the account, found no such name, and closed the purchase
            start(ws, name);
            if let Some(world) = world_of(ws) {
                world.lose_next_purchase(Lose::Before);
            }
            confirmation(ws, Seller::Cloudflare, NAME_FREE);
            buy_now(ws);
            press(ws, Act::Buy(BuyAct::Dismiss(Seller::Cloudflare, NAME_FREE.to_string())));
        }
        "buy-limits" => {
            // the limits are typed, cut into their range and kept: 80 for one name and 150 for a day
            start(ws, name);
            set_limits(ws, "80", "150");
        }
        "buy-over-limit" => {
            // a limit below the price: the purchase is stopped before anything is sent
            start(ws, name);
            set_limits(ws, "5", "10");
            confirmation(ws, Seller::Cloudflare, NAME_FREE);
            buy_now(ws);
        }
        "buy-expiry" => {
            // three names of the workspace: one that runs out in 40 days, one in 9, one that ran out
            start_with_domains(ws, name);
            add_domain(ws, "my-pages.net");
            add_domain(ws, "old-name.org");
            if let Some(world) = world_of(ws) {
                world.expire_in("example.org", 40);
                world.expire_in("my-pages.net", 9);
                world.expire_in("old-name.org", -3);
            }
            press(ws, Act::Buy(BuyAct::LookExpiry));
        }
        other => return Err(format!("no scene named {other} in Get a domain")),
    }
    Ok(())
}

#[cfg(test)]
#[path = "ws_e2e_buy_test.rs"]
mod tests;
