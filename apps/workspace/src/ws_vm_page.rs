//! The page "Get a server": the providers with their two lights, the offers of one provider, the
//! token step, the orders that were made, and the guided path of BuyVM. On a phone the same page is
//! a column; the (?) and the confirmation are bottom sheets there and dialogs on a desktop
//! (`ws_vm_sheets`).
//!
//! The page decides nothing about money. Its one button that can start a bill is on the
//! confirmation sheet, which shows provider, place, size, system, price, currency and period first.
//! A light is never told by its colour alone: it has a word and a shape. A provider the app does
//! not order from is in the list on purpose, with its lights, to compare.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::vm::{
    guided::{self, GuidedPlan},
    lights::{Direction, Role},
    list::{self, Line, OrderWay, StockBadge},
    model::{Offer, ProviderId, Tax},
    order::{VmIntent, VmState},
    picker::{pick, Badge, Row, Sort, Wish},
    stock::StockStatus,
    token::scope_words,
};

use crate::{
    ws::{Field, Ws},
    ws_actions::Act,
    ws_groups_ui::{icon_in, tag, GREEN, GREY, YELLOW},
    ws_look::{button, button_text, card, code, controls, danger, frame_page, heading, heading_help, idle_button, muted, plain, pressable, primary, say, secret_field, field},
    ws_vm_picker::{open_order, server_of, Step, VmAct},
    ws_vm_sheets::light_glyph,
    Manager,
};

fn act(a: VmAct) -> Act {
    Act::Vm(a)
}

/// The page of the open view.
pub(crate) fn page(m: &Manager, app: &RefAny) -> Dom {
    let ws = &m.ws;
    let mut children = vec![role_row(ws, app)];
    children.extend(orders(ws, app));
    match ws.vm.step.clone() {
        Step::List => children.extend(providers(ws, app)),
        Step::Offers(provider) => children.extend(offers(ws, app, provider)),
        Step::Token(provider) => children.extend(token(ws, app, provider)),
        Step::Guided => children.extend(guided_path(ws, app)),
    }
    frame_page("workspace-page-order", children)
}

/// A button that is pressed or not (the choice among a few).
fn toggle(app: &RefAny, label: &str, id: &str, press: VmAct, on: bool) -> Dom {
    if on {
        primary(app, label, id, act(press))
    } else {
        button(app, label, id, act(press))
    }
}

fn role_row(ws: &Ws, app: &RefAny) -> Dom {
    let roles = [(Role::Mail, "workspace-order-role-mail"), (Role::Pages, "workspace-order-role-pages"), (Role::Runner, "workspace-order-role-runner")];
    let buttons = roles.iter().map(|(role, id)| toggle(app, role.key(), id, VmAct::Role(*role), ws.vm.role == *role)).collect();
    pieces::column("gap: 6px;", vec![muted(&t("azworkspace-vmp-role-lead")), controls(buttons)])
}

fn back(app: &RefAny) -> Dom {
    button(app, "azworkspace-vmp-back", "workspace-order-back", act(VmAct::Back))
}

// ---- the providers ----

/// The stock badge of a row. BuyVM has no list of offers: its badge is what the look at its order
/// page found, when the user asked Azlin to look.
fn badge_of(ws: &Ws, line: &Line) -> StockBadge {
    if line.provider != Some(ProviderId::BuyVm) {
        return line.stock;
    }
    let Some(watcher) = &ws.vm.watcher else { return StockBadge::NotTold };
    let plans = watcher.status().plans;
    if plans.iter().any(|(_, item)| item.status == StockStatus::InStock) {
        StockBadge::InStock
    } else if !plans.is_empty() && plans.iter().all(|(_, item)| item.status == StockStatus::OutOfStock) {
        StockBadge::OutOfStock
    } else {
        StockBadge::NotTold
    }
}

fn badge_tag(badge: StockBadge) -> Dom {
    let tint = match badge {
        StockBadge::InStock => GREEN,
        StockBadge::OutOfStock => YELLOW,
        StockBadge::NotTold | StockBadge::NotOrderable => GREY,
    };
    tag(&t(badge.key()), tint)
}

fn way_tag(way: OrderWay) -> Dom {
    match way {
        OrderWay::Api => tag(&t("azworkspace-vmp-way-api"), GREEN),
        OrderWay::Guided => tag(&t("azworkspace-vmp-way-guided"), YELLOW),
        OrderWay::FactsOnly => tag(&t("azworkspace-vmp-way-facts"), GREY),
    }
}

/// One light of a row: its shape and its word, and the (?) that says what it rests on.
fn light_cell(app: &RefAny, line: &Line, direction: Direction) -> Dom {
    let view = line.lights.view(direction);
    let name = format!("{}: {}", t(direction.key()), t(view.light.key()));
    let help = pressable(app, icon_in("help_outline", "system:accent"), &t("azworkspace-vmp-light-help"), act(VmAct::Light { entry: line.entry.id, direction }))
        .with_id(format!("workspace-order-help-{}-{}", line.entry.id, if direction == Direction::Inbound { "in" } else { "out" }).as_str());
    pieces::flex_row(
        "gap: 6px; align-items: center; min-width: 0px;",
        vec![light_glyph(view.light), pieces::block("font-size: 13px; min-width: 0px;", pieces::text(name)), help],
    )
}

fn provider_card(ws: &Ws, app: &RefAny, line: &Line) -> Dom {
    let id = line.entry.id;
    let head = pieces::flex_row(
        "gap: 8px; align-items: center; flex-wrap: wrap; min-width: 0px;",
        vec![pieces::block("font-weight: bold; font-size: 15px;", pieces::text(line.name())), way_tag(line.order), badge_tag(badge_of(ws, line))],
    );
    let lights = pieces::flex_row("gap: 18px; flex-wrap: wrap; min-width: 0px;", vec![light_cell(app, line, Direction::Inbound), light_cell(app, line, Direction::Outbound)]);
    let mut rows = vec![head, lights];
    // how an order goes is on the tag; only what the tag leaves out is a line
    if line.order != OrderWay::Api {
        rows.push(muted(&t(line.order.key())));
    }
    if let Some((price, currency)) = &line.from {
        let price = price.to_string();
        rows.push(plain(&t_args("azworkspace-vmp-from", &[("price", Arg::from(price.as_str())), ("currency", Arg::from(currency.as_str()))])));
    }
    if let (true, Some(provider)) = (line.can_order(), line.provider) {
        let label = if line.order == OrderWay::Api { "azworkspace-vmp-see-offers" } else { "azworkspace-vmp-guided-open" };
        rows.push(controls(vec![primary(app, label, &format!("workspace-order-pick-{id}"), act(VmAct::Provider(provider)))]));
    }
    card(&format!("workspace-order-provider-{id}"), rows)
}

fn providers(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows = vec![heading(&t_args("azworkspace-vmp-list-title", &[("role", Arg::from(t(ws.vm.role.key()).as_str()))]))];
    rows.extend(list::lines_measured(ws.vm.role, &ws.vm.offers, &|entry| crate::ws_vm_measured::probe_of(ws, entry)).iter().map(|line| provider_card(ws, app, line)));
    rows
}

// ---- the offers of one provider ----

/// The memory in gigabytes, as a short number.
fn gigabytes(megabytes: u32) -> String {
    if megabytes.is_multiple_of(1024) {
        (megabytes / 1024).to_string()
    } else {
        format!("{:.1}", f64::from(megabytes) / 1024.0)
    }
}

fn size_words(offer: &Offer) -> String {
    let ram = gigabytes(offer.size.memory_mb);
    t_args(
        "azworkspace-vmp-size",
        &[("cpus", Arg::from(offer.size.cpus)), ("ram", Arg::from(ram.as_str())), ("disk", Arg::from(offer.size.disk_gb))],
    )
}

fn badge_words(badge: Badge) -> Dom {
    match badge {
        Badge::Cheapest => tag(&t("azworkspace-vmp-badge-cheapest"), GREEN),
        Badge::Recommended => tag(&t("azworkspace-vmp-badge-recommended"), GREEN),
        Badge::OutOfStock => tag(&t("azworkspace-vm-stock-out"), GREY),
        Badge::NoMail => tag(&t("azworkspace-vmp-badge-no-mail"), YELLOW),
    }
}

fn offer_row(app: &RefAny, row: &Row, index: usize) -> Dom {
    let offer = &row.offer;
    let price = offer.price.monthly.to_string();
    let price = t_args("azworkspace-vmp-price-month", &[("price", Arg::from(price.as_str())), ("currency", Arg::from(offer.price.currency.as_str()))]);
    let tax = match offer.price.tax {
        Tax::Excluded => "azworkspace-vm-tax-excluded",
        Tax::Included => "azworkspace-vm-tax-included",
        Tax::Unknown => "azworkspace-vm-tax-unknown",
    };
    let mut lines = vec![
        pieces::flex_row(
            "gap: 8px; align-items: center; flex-wrap: wrap; min-width: 0px;",
            std::iter::once(pieces::block("font-weight: bold; font-size: 14px;", pieces::text(offer.region.place()))).chain(row.badges.iter().map(|b| badge_words(*b))).collect(),
        ),
        plain(&size_words(offer)),
        plain(&price),
    ];
    // what is true of every offer of the provider stands once above the list
    if !row.facts.lines().iter().any(|words| words.key == tax) {
        lines.push(muted(&t(tax)));
    }
    let id = format!("workspace-order-choose-{index}");
    let go = if offer.stock == azworkspace_core::vm::model::Stock::OutOfStock {
        idle_button(app, "azworkspace-vmp-choose", &id, act(VmAct::Choose(offer.key())), "azworkspace-vm-stock-out")
    } else {
        primary(app, "azworkspace-vmp-choose", &id, act(VmAct::Choose(offer.key())))
    };
    let body = pieces::column("gap: 3px; flex-grow: 1; min-width: 0px;", lines);
    card(&format!("workspace-order-offer-{index}"), vec![pieces::flex_row("gap: 12px; align-items: flex-start; flex-wrap: wrap; min-width: 0px;", vec![body, go])])
}

fn offers(ws: &Ws, app: &RefAny, provider: ProviderId) -> Vec<Dom> {
    let mut rows = vec![controls(vec![back(app)]), heading(&t_args("azworkspace-vmp-offers-title", &[("provider", Arg::from(provider.display()))]))];
    let kept = if ws.vm.session.as_ref().is_some_and(|(id, _)| *id == provider) { "azworkspace-vmp-token-session" } else { "azworkspace-vmp-token-kept" };
    rows.push(controls(vec![
        pieces::block("font-size: 12px; opacity: 0.75;", pieces::text(t(kept))),
        button(app, "azworkspace-vmp-forget-token", "workspace-order-forget", act(VmAct::TokenForget(provider))),
        button(app, "azworkspace-vmp-reload", "workspace-order-reload", act(VmAct::Reload)),
    ]));
    let wish = Wish { providers: vec![provider], ..ws.vm.wish.clone() };
    rows.push(controls(vec![
        toggle(app, "azworkspace-vmp-hide-out", "workspace-order-hide-out", VmAct::HideOutOfStock(!wish.hide_out_of_stock), wish.hide_out_of_stock),
        toggle(app, "azworkspace-vmp-europe", "workspace-order-europe", VmAct::Europe(wish.countries.is_empty()), !wish.countries.is_empty()),
        toggle(app, "azworkspace-vmp-sort-cheapest", "workspace-order-sort-cheapest", VmAct::SortBy(Sort::Cheapest), wish.sort == Sort::Cheapest),
        toggle(app, "azworkspace-vmp-sort-place", "workspace-order-sort-place", VmAct::SortBy(Sort::Place), wish.sort == Sort::Place),
    ]));
    let picked = pick(&ws.vm.offers, &wish);
    if picked.rows.is_empty() {
        let words = if ws.running > 0 { "azworkspace-vmp-busy-open" } else { "azworkspace-vmp-no-offers" };
        rows.push(muted(&t(words)).with_id("workspace-order-no-offers"));
    }
    if let Some(first) = picked.rows.first() {
        let facts = first.facts.lines().iter().map(|words| muted(&say(words))).collect();
        rows.push(pieces::column("gap: 3px; min-width: 0px;", facts).with_id("workspace-order-facts"));
    }
    rows.extend(picked.rows.iter().enumerate().map(|(i, row)| offer_row(app, row, i)));
    if picked.hidden > 0 {
        rows.push(muted(&t_args("azworkspace-vmp-hidden", &[("count", Arg::from(picked.hidden))])));
    }
    rows
}

// ---- the token ----

fn token(ws: &Ws, app: &RefAny, provider: ProviderId) -> Vec<Dom> {
    vec![
        controls(vec![back(app)]),
        heading(&t_args("azworkspace-vmp-token-title", &[("provider", Arg::from(provider.display()))])),
        plain(&say(&scope_words(provider))),
        secret_field(app, Field::VmToken, &ws.drafts.vm_token, "azworkspace-vmp-token-label", "azworkspace-vmp-token-placeholder", "workspace-order-token", "gap: 3px; max-width: 520px;"),
        controls(vec![primary(app, "azworkspace-vmp-token-go", "workspace-order-token-go", act(VmAct::TokenSave))]),
    ]
}

// ---- the orders ----

fn state_words(state: VmState) -> &'static str {
    match state {
        VmState::Sent => "azworkspace-vmp-state-sent",
        VmState::Pending => "azworkspace-vmp-state-pending",
        VmState::Unknown => "azworkspace-vmp-state-unknown",
        VmState::Ready => "azworkspace-vmp-state-ready",
        VmState::Failed => "azworkspace-vmp-state-failed",
        VmState::Dismissed => "azworkspace-vmp-state-dismissed",
        VmState::Deleting => "azworkspace-vmp-state-deleting",
        VmState::Deleted => "azworkspace-vmp-state-deleted",
    }
}

fn order_row(ws: &Ws, app: &RefAny, intent: &VmIntent) -> Dom {
    let price = intent.price.to_string();
    let price = t_args("azworkspace-vmp-price-month", &[("price", Arg::from(price.as_str())), ("currency", Arg::from(intent.currency.as_str()))]);
    let mut lines = vec![
        pieces::flex_row(
            "gap: 8px; align-items: center; flex-wrap: wrap;",
            vec![pieces::block("font-weight: bold; font-size: 14px;", pieces::text(intent.provider.display())), tag(&t(state_words(intent.state)), if intent.state.open() { YELLOW } else { GREEN })],
        ),
        code(&format!("{}  ({}, {})", intent.name, intent.region, intent.size)),
        plain(&price),
    ];
    if let Some(address) = &intent.ipv4 {
        lines.push(code(address));
    }
    let seq = intent.seq;
    let mut buttons = Vec::new();
    if intent.state.open() {
        if ws.vm.following == Some(seq) {
            lines.push(muted(&t("azworkspace-vmp-following")));
        } else {
            buttons.push(button(app, "azworkspace-vmp-look-again", "workspace-order-look", act(VmAct::Load)));
        }
        if intent.server_id.is_none() && ws.vm.following != Some(seq) {
            lines.push(muted(&t("azworkspace-vmp-dismiss-note")));
            buttons.push(danger(app, "azworkspace-vmp-dismiss", "workspace-order-dismiss", act(VmAct::Dismiss(seq))));
        }
        if let Some(words) = &ws.vm.said {
            lines.push(muted(&say(words)));
        }
    } else if intent.state.bills() {
        match server_of(ws, intent) {
            Some(server) => buttons.push(button(app, "azworkspace-vmp-open-server", "workspace-order-open-server", act(VmAct::OpenServer(server.id.clone())))),
            None if intent.ipv4.is_some() => buttons.push(primary(app, "azworkspace-vmp-set-up", "workspace-order-set-up", act(VmAct::SetUp(seq)))),
            None => {}
        }
    }
    // a server costs money until it is ended at its provider, whatever its state here
    buttons.extend(crate::ws_vm_delete::end_button(ws, app, intent));
    if intent.server_id.is_some() && intent.state.bills() && !crate::ws_vm_delete::endable(intent) {
        let words = t_args("azworkspace-vmp-cancel-at", &[("provider", Arg::from(intent.provider.display()))]);
        buttons.push(button_text(app, &words, "workspace-order-cancel-at", Act::OpenUrl(intent.provider.console().to_string())));
    }
    if !buttons.is_empty() {
        lines.push(controls(buttons));
    }
    card(&format!("workspace-order-made-{seq}"), lines)
}

/// The orders of the page: every server that may cost money, then the last five that are over.
pub(crate) fn shown_orders(ws: &Ws) -> Vec<&VmIntent> {
    let newest = || ws.vm.made.iter().rev();
    newest().filter(|i| i.state.bills()).chain(newest().filter(|i| !i.state.bills() && i.server_id.is_some()).take(5)).collect()
}

fn orders(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows: Vec<Dom> = Vec::new();
    if ws.vm.sending {
        rows.push(card("workspace-order-sending", vec![plain(&t("azworkspace-vmp-order-sending"))]));
    }
    let shown = shown_orders(ws);
    rows.extend(shown.iter().map(|intent| order_row(ws, app, intent)));
    if rows.is_empty() {
        return Vec::new();
    }
    let mut all = vec![heading(&t("azworkspace-vmp-orders-title"))];
    if open_order(ws).is_some() {
        all.push(muted(&t("azworkspace-vmp-orders-open")));
    }
    all.extend(rows);
    all
}

// ---- BuyVM ----

fn plan_row(ws: &Ws, app: &RefAny, plan: &GuidedPlan) -> Dom {
    let stock = ws.vm.watcher.as_ref().and_then(|w| w.status().plans.into_iter().find(|(_, item)| item.pid == plan.pid)).map(|(_, item)| item.status);
    let badge = match stock {
        Some(StockStatus::InStock) => tag(&t("azworkspace-vm-stock-in"), GREEN),
        Some(StockStatus::OutOfStock) => tag(&t("azworkspace-vm-stock-out"), YELLOW),
        Some(StockStatus::Unknown) | None => tag(&t("azworkspace-vm-stock-unknown"), GREY),
    };
    let ram = gigabytes(plan.memory_mb);
    let size = t_args("azworkspace-vmp-size", &[("cpus", Arg::from(1_u32)), ("ram", Arg::from(ram.as_str())), ("disk", Arg::from(plan.disk_gb))]);
    let price = t_args("azworkspace-vmp-price-month", &[("price", Arg::from(plan.price_usd)), ("currency", Arg::from("USD"))]);
    let body = pieces::column("gap: 3px; flex-grow: 1; min-width: 0px;", vec![pieces::flex_row("gap: 8px; align-items: center; flex-wrap: wrap;", vec![plain(&size), badge]), plain(&price)]);
    let go = primary(app, "azworkspace-vmp-open-shop", &format!("workspace-order-shop-{}", plan.pid), act(VmAct::OpenShop(plan.pid)));
    card(&format!("workspace-order-plan-{}", plan.pid), vec![pieces::flex_row("gap: 12px; align-items: center; flex-wrap: wrap; min-width: 0px;", vec![body, go])])
}

fn guided_path(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let mut rows = vec![
        controls(vec![back(app)]),
        heading(&t_args("azworkspace-vmp-guided-title", &[("provider", Arg::from(ProviderId::BuyVm.display()))])),
        heading(&t("azworkspace-vmp-guided-step-place")),
    ];
    let places = guided::BUYVM_REGIONS.iter().map(|r| toggle_text(app, &format!("{} ({})", r.city, r.country), &format!("workspace-order-region-{}", r.id), VmAct::Region(r.id.to_string()), ws.vm.region == r.id)).collect();
    rows.push(controls(places));
    rows.push(heading(&t("azworkspace-vmp-guided-step-key")));
    match ws.vm.key.as_ref().and_then(|p| p.key.public_line.clone()) {
        Some(line) => {
            rows.push(code(&line).with_id("workspace-order-public-key"));
            rows.push(controls(vec![button(app, "azworkspace-vmp-copy-key", "workspace-order-copy-key", Act::CopyText(line))]));
        }
        None => rows.push(muted(&t("azworkspace-vmp-guided-key-wait"))),
    }
    rows.push(heading(&t("azworkspace-vmp-guided-step-order")));
    rows.push(muted(&t("azworkspace-vmp-guided-key-paste")));
    rows.extend(guided::BUYVM_PLANS.iter().filter(|p| p.region == ws.vm.region).map(|plan| plan_row(ws, app, plan)));
    rows.push(heading(&t("azworkspace-vmp-guided-step-address")));
    rows.push(field(app, Field::VmAddress, &ws.drafts.vm_address, "azworkspace-vmp-address-label", "azworkspace-vmp-address-placeholder", "workspace-order-address", "gap: 3px; max-width: 360px;"));
    rows.push(controls(vec![primary(app, "azworkspace-vmp-address-go", "workspace-order-address-go", act(VmAct::Paste))]));
    rows.push(heading_help(&t("azworkspace-vmp-guided-step-watch"), &t("azworkspace-vmp-watch-info")));
    rows.push(controls(vec![toggle(app, "azworkspace-vmp-watch", "workspace-order-watch", VmAct::Watch(!ws.vm.watching), ws.vm.watching)]));
    if let Some(words) = &ws.vm.watch_said {
        rows.push(muted(&say(words)));
    }
    rows
}

/// A button with words already made that is pressed or not.
fn toggle_text(app: &RefAny, text: &str, id: &str, press: VmAct, on: bool) -> Dom {
    if on {
        crate::ws_look::primary_text(app, text, id, act(press))
    } else {
        button_text(app, text, id, act(press))
    }
}

#[cfg(test)]
#[path = "ws_vm_page_test.rs"]
mod tests;
