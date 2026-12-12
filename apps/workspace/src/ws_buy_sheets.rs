//! The sheet of "Get a domain": the confirmation of a purchase.
//!
//! One content for both forms: a phone draws it as a bottom sheet, a desktop as a dialog (the frame
//! puts it where the form wants it). The confirmation shows the exact name, the price with its
//! currency, the period, and whose account is charged, in words of their own, and its one button
//! hands back exactly the texts that were drawn: the core refuses the press when they are not what
//! the order says. Nothing is bought before that press.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::registrar_epik;

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_buy::{BuyAct, BuySheet, Seller},
    ws_buy_page::fact,
    ws_group_sheets::said,
    ws_look::{button, controls, muted, plain, primary_text, say},
};

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &BuySheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        BuySheet::Confirm => ("azworkspace-buy-confirm-title", confirm(ws, app)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

/// What is charged, in words: the card or the balance of the account of the seller.
fn charged(seller: Seller) -> String {
    t(match seller {
        Seller::Cloudflare => "azworkspace-buy-charged-cloudflare",
        Seller::Epik => "azworkspace-buy-charged-epik",
    })
}

fn confirm(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let cancel = button(app, "azworkspace-cancel", "workspace-sheet-cancel", Act::Buy(BuyAct::Cancel));
    let Some((seller, order)) = &ws.buy.confirm else {
        return vec![muted(&t("azworkspace-buy-gone-sheet")), controls(vec![cancel])];
    };
    let shown = order.shown();
    let price = t_args("azworkspace-buy-price", &[("price", Arg::from(shown.price.as_str())), ("currency", Arg::from(shown.currency.as_str()))]);
    let words = match seller {
        Seller::Cloudflare => order.confirm_words(),
        Seller::Epik => registrar_epik::confirm_words(order.price()),
    };
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    rows.push(plain(&say(&words)).with_id("workspace-buy-confirm-words"));
    rows.push(fact("azworkspace-buy-label-name", &shown.name, "workspace-confirm-name"));
    rows.push(fact("azworkspace-buy-label-price", &price, "workspace-confirm-price"));
    rows.push(fact("azworkspace-buy-label-period", &t_args("azworkspace-buy-period", &[("years", Arg::from(usize::from(shown.years)))]), "workspace-confirm-period"));
    rows.push(fact("azworkspace-buy-label-charged", &charged(*seller), "workspace-confirm-charged"));
    if order.is_premium() {
        rows.push(plain(&t("azworkspace-buy-premium-line")).with_id("workspace-confirm-premium"));
    }
    let settings = &ws.buy.settings;
    rows.push(muted(&t_args(
        "azworkspace-buy-caps",
        &[
            ("one", Arg::from(settings.per_purchase.to_string())),
            ("day", Arg::from(settings.per_day.to_string())),
            ("currency", Arg::from(settings.currency.as_str())),
        ],
    )));
    let go = primary_text(app, &say(&order.button_words()), "workspace-buy-confirm", Act::Buy(BuyAct::Buy(shown)));
    rows.push(controls(vec![cancel, go]));
    rows
}

#[cfg(test)]
#[path = "ws_buy_sheets_test.rs"]
mod tests;
