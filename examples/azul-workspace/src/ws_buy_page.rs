//! The cards of "Get a domain": the start (a name, who sells it, the key, the price), the purchase
//! that waits, the purchase that may or may not have gone through, the receipt, and the line that
//! says a domain runs out soon. On a phone the same cards are a column; the confirmation is a bottom
//! sheet there and a dialog on a desktop (`ws_buy_sheets`).
//!
//! The page decides nothing about money. Its one button that can start a charge is on the
//! confirmation sheet, which shows the name, the price, the currency and the period first. The
//! seller has the last word on a name: "Looks free" of the registry is no promise, so the price is
//! asked at the seller before anything is offered.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::{
    checks::Level,
    domain_facts::Verdict as NameVerdict,
    registrar::{Intent, IntentState, Price, Quote, Receipt, RegState, Verdict},
    registrar_epik,
    timing::iso_from_unix,
    words::Words,
};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_buy::{premium_words, state_words, BuyAct, BuyField, Following, KeyState, Seller, SELLERS},
    ws_look::{button, button_text, card, code, controls, dot, field, grey_dot, heading, muted, plain, primary, primary_text, say, secret_field},
    Manager,
};

fn act(press: BuyAct) -> Act {
    Act::Buy(press)
}

/// A button that is pressed or not (the choice among a few).
fn toggle(app: &RefAny, label: &str, id: &str, press: BuyAct, on: bool) -> Dom {
    if on {
        primary_text(app, label, id, act(press))
    } else {
        button_text(app, label, id, act(press))
    }
}

/// A line of a card: what it is, and what it says.
pub(crate) fn fact(label: &str, value: &str, id: &str) -> Dom {
    pieces::flex_row(
        "gap: 10px; align-items: baseline; min-width: 0px;",
        vec![
            pieces::block("font-size: 12px; opacity: 0.75; min-width: 84px; flex-shrink: 0;", pieces::text(t(label))),
            pieces::block("font-size: 14px; font-weight: bold; flex-grow: 1; min-width: 0px;", pieces::text(value)),
        ],
    )
    .with_id(id)
}

/// The price of the first year, in words.
pub(crate) fn price_text(price: &Price) -> String {
    t_args("azworkspace-buy-price-year", &[("price", Arg::from(price.registration.to_string())), ("currency", Arg::from(price.currency.as_str()))])
}

/// The words of what the seller said about a name.
fn verdict_words(seller: Seller, quote: &Quote) -> Words {
    match seller {
        Seller::Cloudflare => quote.verdict.words().arg("name", &quote.name),
        Seller::Epik => registrar_epik::verdict_words(&quote.verdict).arg("name", &quote.name),
    }
}

/// A line with a dot in front.
fn marked(mark: Dom, text: &str, id: &str) -> Dom {
    pieces::flex_row("gap: 8px; align-items: flex-start;", vec![mark, plain(text)]).with_id(id)
}

// ---- the start of the flow ----

/// The card of the Domains section that starts the flow: a name to check at the registry, and, for a
/// name that looks free, the offer of the sellers.
pub(crate) fn domains_card(m: &Manager, app: &RefAny) -> Vec<Dom> {
    let ws = &m.ws;
    let picker = &ws.onboard.picker;
    let mut inside = vec![
        heading(&t("azworkspace-buy-start-title")),
        muted(&t("azworkspace-buy-start-lead")),
        controls(vec![
            field(app, Field::Idea, &ws.drafts.idea, "azworkspace-name-field", "azworkspace-name-placeholder", "workspace-buy-idea", "gap: 3px; flex-grow: 1; min-width: 220px;"),
            button(app, "azworkspace-name-check", "workspace-buy-name-check", Act::CheckName),
        ]),
    ];
    if let Some(words) = &picker.failed_name {
        inside.push(marked(dot(Level::Warn), &say(words), "workspace-buy-name-failed"));
    }
    let chosen = picker.chosen_name.as_ref().and_then(|name| picker.names.iter().find(|found| &found.name == name));
    let mut after = Vec::new();
    if let Some(found) = chosen {
        let (mark, word) = crate::ws_picker::verdict_marks(found.verdict);
        inside.push(
            pieces::flex_row("gap: 10px; align-items: center;", vec![mark, pieces::block("flex-grow: 1; min-width: 0px;", code(&found.name)), muted(&t(word))]).with_id("workspace-buy-name-result"),
        );
        inside.push(plain(&say(&found.words())).with_id("workspace-buy-name-verdict"));
        for note in &found.notes {
            inside.push(muted(&say(note)));
        }
        if found.verdict != NameVerdict::Taken {
            after = offer(m, app, &found.name);
        }
    }
    let mut out = purchases(m, app);
    out.push(card("workspace-buy-start", inside));
    out.extend(after);
    out.push(limits_card(&m.ws, app));
    out
}

/// The limits of the spending: what one purchase and one day may cost. Azlin stops a purchase above
/// them. They are cut into a realistic range and kept in the folder of the workspace.
fn limits_card(ws: &Ws, app: &RefAny) -> Dom {
    let currency = ws.buy.settings.currency.as_str();
    let field_of = |which: BuyField, value: &str, label: &str, id: &str| field(app, Field::Buy(which), value, label, "azworkspace-buy-limit-placeholder", id, "gap: 3px; flex-grow: 1; min-width: 130px;");
    card(
        "workspace-buy-limits",
        vec![
            heading(&t("azworkspace-buy-limits-title")),
            muted(&t_args("azworkspace-buy-limits-lead", &[("currency", Arg::from(currency))])),
            controls(vec![
                field_of(BuyField::PerPurchase, &ws.drafts.buy.per_purchase, "azworkspace-buy-limit-one", "workspace-buy-limit-one"),
                field_of(BuyField::PerDay, &ws.drafts.buy.per_day, "azworkspace-buy-limit-day", "workspace-buy-limit-day"),
                button(app, "azworkspace-buy-limits-save", "workspace-buy-limits-save", act(BuyAct::LimitsSave)),
            ]),
        ],
    )
}

/// The title of the offer: it says which name is on offer.
fn offer_title(name: &str) -> String {
    t_args("azworkspace-buy-title", &[("name", Arg::from(name))])
}

/// "Buy it here": who sells the name, the key of the seller, and the price the seller gives. For a
/// name that looks free. The seller has the last word.
pub(crate) fn offer(m: &Manager, app: &RefAny, name: &str) -> Vec<Dom> {
    let ws = &m.ws;
    let seller = ws.buy.seller;
    let toggles: Vec<Dom> = SELLERS
        .iter()
        .map(|each| toggle(app, each.name(), &format!("workspace-buy-seller-{}", each.id()), BuyAct::Seller(*each), *each == seller))
        .collect();
    let mut inside = vec![heading(&offer_title(name)), muted(&t_args("azworkspace-buy-lead", &[("name", Arg::from(name))])), controls(toggles)];
    inside.extend(key_part(ws, app, seller, name));
    if let Some((quoted, quote)) = &ws.buy.quote {
        if *quoted == seller && quote.name == name {
            inside.extend(quote_part(app, seller, quote));
        }
    }
    vec![card("workspace-buy-offer", inside)]
}

/// The key of the seller: kept (the price can be asked), or to be typed.
fn key_part(ws: &Ws, app: &RefAny, seller: Seller, name: &str) -> Vec<Dom> {
    let who = [("seller", Arg::from(seller.name()))];
    match ws.buy.keys[seller.index()] {
        KeyState::Unknown => vec![muted(&t("azworkspace-buy-key-looking")).with_id("workspace-buy-key-looking")],
        KeyState::Kept => vec![
            muted(&t_args("azworkspace-buy-key-kept", &who)).with_id("workspace-buy-key-kept"),
            controls(vec![
                primary(app, "azworkspace-buy-check", "workspace-buy-check", act(BuyAct::Pick(name.to_string()))),
                button(app, "azworkspace-buy-key-forget", "workspace-buy-key-forget", act(BuyAct::KeyForget(seller))),
            ]),
        ],
        state => {
            let mut rows = Vec::new();
            if state == KeyState::DnsOnly {
                rows.push(plain(&t_args("azworkspace-buy-dns-only", &who)).with_id("workspace-buy-dns-only"));
            }
            let help = match seller {
                Seller::Cloudflare => "azworkspace-buy-key-help-cloudflare",
                Seller::Epik => "azworkspace-buy-key-help-epik",
            };
            rows.push(muted(&t(help)).with_id("workspace-buy-key-help"));
            rows.push(controls(vec![
                secret_field(app, Field::Buy(BuyField::Key), &ws.drafts.buy.key, "azworkspace-buy-key-field", "azworkspace-buy-key-placeholder", "workspace-buy-key", "gap: 3px; flex-grow: 1; min-width: 220px;"),
                primary(app, "azworkspace-buy-key-save", "workspace-buy-key-save", act(BuyAct::KeySave)),
            ]));
            rows.push(muted(&t("azworkspace-buy-key-note")));
            rows
        }
    }
}

/// What the seller said about the name: the state, the price, and the button that opens the
/// confirmation when the seller would sell it.
fn quote_part(app: &RefAny, seller: Seller, quote: &Quote) -> Vec<Dom> {
    let mark = match quote.verdict {
        Verdict::CanBuy => dot(Level::Ok),
        Verdict::Taken => dot(Level::Fail),
        Verdict::Premium | Verdict::NotViaApi | Verdict::NotSupported | Verdict::NotAllowed => dot(Level::Warn),
        Verdict::Other(_) => grey_dot(),
    };
    let mut rows = vec![marked(mark, &say(&verdict_words(seller, quote)), "workspace-buy-quote")];
    if let Some(price) = &quote.price {
        rows.push(plain(&price_text(price)).with_id("workspace-buy-price"));
    }
    let open_seller = || controls(vec![button_text(app, &t_args("azworkspace-buy-open-seller", &[("seller", Arg::from(seller.name()))]), "workspace-buy-open-seller", act(BuyAct::OpenSeller(seller)))]);
    match quote.verdict {
        Verdict::CanBuy => rows.push(controls(vec![primary(app, "azworkspace-buy-review", "workspace-buy-review", act(BuyAct::Review))])),
        Verdict::Premium => {
            rows.push(plain(&say(&premium_words(seller, &quote.name))).with_id("workspace-buy-premium"));
            rows.push(open_seller());
        }
        Verdict::NotViaApi => rows.push(open_seller()),
        Verdict::Taken | Verdict::NotSupported | Verdict::NotAllowed | Verdict::Other(_) => {}
    }
    rows
}

// ---- what is going on, what is not known, what is done ----

/// The cards of the purchases: the receipt, the purchase that is sent, the one that waits, the one
/// that is not known, and what the last try said. Nothing when there is nothing.
pub(crate) fn purchases(m: &Manager, app: &RefAny) -> Vec<Dom> {
    let buy = &m.ws.buy;
    let mut out = Vec::new();
    if let Some((seller, receipt)) = &buy.receipt {
        out.push(receipt_card(app, *seller, receipt));
    }
    if buy.sending {
        out.push(card("workspace-buy-sending", vec![plain(&t("azworkspace-buy-sending-lead"))]));
    }
    if let Some(following) = &buy.following {
        out.push(waiting_card(app, following));
    } else if let Some((seller, intent)) = buy.open_intent() {
        out.push(open_card(app, seller, intent, buy.said.as_ref()));
    } else if let Some(words) = &buy.said {
        out.push(marked(dot(Level::Warn), &say(words), "workspace-buy-said"));
    }
    out
}

/// The seller works on the purchase: what it says, and that the app only looks.
fn waiting_card(app: &RefAny, following: &Following) -> Dom {
    let state = state_words(following.seller, &RegState::InProgress, &following.name);
    card(
        "workspace-buy-waiting",
        vec![
            heading(&t_args("azworkspace-buy-waiting-title", &[("name", Arg::from(following.name.as_str()))])),
            marked(grey_dot(), &say(&state), "workspace-buy-waiting-state"),
            muted(&t("azworkspace-buy-waiting-note")),
            controls(vec![button(app, "azworkspace-buy-look-now", "workspace-buy-look", act(BuyAct::Poll))]),
        ],
    )
}

/// A purchase that is open and not looked at by the timer: the seller needs the user, or the answer
/// was lost. The app never buys again; the user looks at the account, and the app looks too.
fn open_card(app: &RefAny, seller: Seller, intent: &Intent, said: Option<&Words>) -> Dom {
    let title = if intent.state == IntentState::Pending { "azworkspace-buy-open-title" } else { "azworkspace-buy-unknown-title" };
    let who = [("name", Arg::from(intent.name.as_str())), ("seller", Arg::from(seller.name()))];
    let lead = said.map_or_else(|| t_args("azworkspace-buy-unknown-lead", &who), say);
    let mut buttons = vec![
        button_text(app, &t_args("azworkspace-buy-open-seller", &[("seller", Arg::from(seller.name()))]), "workspace-buy-open-seller", act(BuyAct::OpenSeller(seller))),
        button(app, "azworkspace-buy-look-again", "workspace-buy-look-again", act(BuyAct::LookAgain)),
    ];
    // only a purchase the seller does not know may be closed, after the user looked at the account
    if intent.state == IntentState::Unknown {
        buttons.push(button(app, "azworkspace-buy-dismiss", "workspace-buy-dismiss", act(BuyAct::Dismiss(seller, intent.name.clone()))));
    }
    card(
        "workspace-buy-open",
        vec![heading(&t_args(title, &who)), plain(&lead).with_id("workspace-buy-open-lead"), muted(&t("azworkspace-buy-unknown-note")), controls(buttons)],
    )
}

/// What stays after a purchase: the name, what it cost, when, until when, and who sold it.
fn receipt_card(app: &RefAny, seller: Seller, receipt: &Receipt) -> Dom {
    let paid = t_args("azworkspace-buy-paid", &[("price", Arg::from(receipt.price.to_string())), ("currency", Arg::from(receipt.currency.as_str()))]);
    let bought = iso_from_unix(receipt.bought_at);
    let mut rows = vec![
        heading(&t_args("azworkspace-buy-receipt-title", &[("name", Arg::from(receipt.name.as_str()))])),
        fact("azworkspace-buy-label-name", &receipt.name, "workspace-buy-receipt-name"),
        fact("azworkspace-buy-label-paid", &paid, "workspace-buy-receipt-paid"),
        fact("azworkspace-buy-label-bought", bought.get(..10).unwrap_or_default(), "workspace-buy-receipt-bought"),
    ];
    if let Some(expires) = &receipt.expires_at {
        rows.push(fact("azworkspace-buy-label-expires", expires.get(..10).unwrap_or_default(), "workspace-buy-receipt-expires"));
    }
    rows.push(fact("azworkspace-buy-label-seller", seller.name(), "workspace-buy-receipt-seller"));
    rows.push(controls(vec![
        primary_text(app, &t_args("azworkspace-buy-use", &[("name", Arg::from(receipt.name.as_str()))]), "workspace-buy-use", act(BuyAct::UseName(receipt.name.clone()))),
        button(app, "azworkspace-buy-close", "workspace-buy-receipt-close", act(BuyAct::CloseReceipt)),
    ]));
    card("workspace-buy-receipt", rows)
}

// ---- a domain that runs out ----

/// The line under a domain of the list that runs out in 60 days or less (or ran out), with its dot.
pub(crate) fn expiry_row(ws: &Ws, domain: &str, index: usize) -> Option<Dom> {
    let (level, words) = crate::ws_buy::expiry_of(ws, domain)?;
    let id = format!("workspace-buy-expiry-{index}");
    Some(pieces::flex_row("gap: 6px; align-items: center;", vec![dot(level), muted(&say(&words))]).with_id(id.as_str()))
}

#[cfg(test)]
#[path = "ws_buy_page_test.rs"]
mod tests;
