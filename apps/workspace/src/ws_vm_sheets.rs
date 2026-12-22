//! The sheets of "Get a server": what the (?) of a light says, and the confirmation of an order.
//!
//! One content for both forms: a phone draws it as a bottom sheet, a desktop as a dialog (the
//! frame puts it where the form wants it). The confirmation shows the provider, the place, the
//! size, the system, the price, the currency and the period in words of their own, and its one
//! button hands back exactly the texts that were drawn: the order engine refuses the press when
//! they are not what the order says.

use azul::prelude::*;
use azul_appkit::{
    l10n::{t, t_args, Arg},
    pieces,
};
use azworkspace_core::vm::{
    lights::{lights, Direction, Light, Shape},
    model::{ProviderId, Tax},
    unblock,
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_group_sheets::said,
    ws_look::{button, controls, heading, muted, plain, primary_text, say},
    ws_vm_picker::{VmAct, VmSheet},
};

/// The colour of a light. Never the only sign: the word and the shape stand beside it.
pub(crate) const fn light_colour(light: Light) -> &'static str {
    match light {
        Light::Open => "#2e9e4f",
        Light::ClosedAtFirst => "#d9a400",
        Light::Closed => "#d03a3a",
        Light::NotKnown => "#8a8a8a",
    }
}

/// The glyph of the shape of a light: a disc, a triangle, a square with a bar, a ring.
pub(crate) const fn shape_glyph(shape: Shape) -> &'static str {
    match shape {
        Shape::Disc => "circle",
        Shape::Triangle => "change_history",
        Shape::Square => "indeterminate_check_box",
        Shape::Ring => "radio_button_unchecked",
    }
}

/// The glyph of a light, in its colour.
pub(crate) fn light_glyph(light: Light) -> Dom {
    Dom::create_icon(azul::str::String::from(shape_glyph(light.shape()))).with_css(format!("font-size: 18px; flex-shrink: 0; width: 18px; color: {};", light_colour(light)))
}

/// The name the user knows the provider of a row of the table by.
pub(crate) fn name_of(entry: &str) -> String {
    ProviderId::parse(entry).map_or_else(|| unblock::of(entry).map_or_else(|| entry.to_string(), |row| row.name.to_string()), |provider| provider.display().to_string())
}

/// What the state op calls a sheet.
pub(crate) fn name(sheet: &VmSheet) -> &'static str {
    crate::ws_vm_picker::name(sheet)
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &VmSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        VmSheet::Light { entry, direction } => ("azworkspace-vmp-light-title", light(ws, app, entry, *direction)),
        VmSheet::Confirm => ("azworkspace-vmp-confirm-title", confirm(ws, app)),
        VmSheet::End { seq } => ("azworkspace-vmp-end", crate::ws_vm_delete::sheet(ws, app, *seq)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

// ---- what a light says ----

fn light(ws: &Ws, app: &RefAny, entry: &str, direction: Direction) -> Vec<Dom> {
    let close = controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::Vm(VmAct::Cancel))]);
    let Some(row) = unblock::of(entry) else { return vec![muted(&t("azworkspace-vmp-light-none")), close] };
    let provider = name_of(entry);
    let all = lights(row, ws.vm.role, &crate::ws_vm_measured::probe_of(ws, row.id));
    let popover = all.popover(direction, &provider);
    let mut rows = vec![
        heading(&format!("{}: {}", provider, say(&popover.title))),
        plain(&say(&popover.covers)),
        pieces::flex_row(
            "gap: 8px; align-items: center;",
            vec![light_glyph(all.view(direction).light), pieces::block("font-weight: bold; font-size: 14px;", pieces::text(say(&popover.light)))],
        ),
        plain(&say(&popover.why)),
    ];
    for part in &popover.parts {
        let mut line = format!("{}: {}", say(&part.channel), say(&part.state));
        if !part.sure {
            line.push_str("  ");
            line.push_str(&t("azworkspace-vmp-light-unsure"));
        }
        rows.push(plain(&line));
    }
    for note in &popover.notes {
        rows.push(muted(&say(note)));
    }
    rows.push(close);
    rows
}

// ---- the confirmation ----

/// A line of the confirmation: what it is, and what it says.
fn fact(label: &str, value: &str, id: &str) -> Dom {
    pieces::flex_row(
        "gap: 10px; align-items: baseline; min-width: 0px;",
        vec![
            pieces::block("font-size: 12px; opacity: 0.75; min-width: 84px; flex-shrink: 0;", pieces::text(t(label))),
            pieces::block("font-size: 14px; font-weight: bold; flex-grow: 1; min-width: 0px;", pieces::text(value)),
        ],
    )
    .with_id(id)
}

fn confirm(ws: &Ws, app: &RefAny) -> Vec<Dom> {
    let cancel = button(app, "azworkspace-cancel", "workspace-sheet-cancel", Act::Vm(VmAct::Cancel));
    let Some(order) = &ws.vm.confirm else {
        return vec![muted(&t("azworkspace-vmp-offer-gone")), controls(vec![cancel])];
    };
    let shown = order.shown();
    let price = t_args("azworkspace-vmp-price-month", &[("price", Arg::from(shown.price.as_str())), ("currency", Arg::from(shown.currency.as_str()))]);
    let mut rows: Vec<Dom> = said(ws).into_iter().collect();
    rows.push(plain(&say(&order.confirm_words())));
    rows.push(fact("azworkspace-vmp-label-provider", &shown.provider, "workspace-confirm-provider"));
    rows.push(fact("azworkspace-vmp-label-place", &shown.place, "workspace-confirm-place"));
    rows.push(fact("azworkspace-vmp-label-size", &shown.size, "workspace-confirm-size"));
    rows.push(fact("azworkspace-vmp-label-system", &shown.system, "workspace-confirm-system"));
    rows.push(fact("azworkspace-vmp-label-price", &price, "workspace-confirm-price"));
    let tax = match order.offer().price.tax {
        Tax::Excluded => "azworkspace-vm-tax-excluded",
        Tax::Included => "azworkspace-vm-tax-included",
        Tax::Unknown => "azworkspace-vm-tax-unknown",
    };
    rows.push(muted(&t(tax)));
    if let Some(cap) = ws.vm.settings.cap_for(&shown.currency) {
        let (one, all) = (cap.per_server.to_string(), cap.total.to_string());
        rows.push(muted(&t_args(
            "azworkspace-vmp-caps",
            &[("one", Arg::from(one.as_str())), ("all", Arg::from(all.as_str())), ("currency", Arg::from(shown.currency.as_str()))],
        )));
    }
    rows.push(muted(&t("azworkspace-vmp-confirm-delete")));
    let go = primary_text(app, &say(&order.button_words()), "workspace-order-confirm", Act::Vm(VmAct::Order(shown)));
    rows.push(controls(vec![cancel, go]));
    rows
}

#[cfg(test)]
#[path = "ws_vm_sheets_test.rs"]
mod tests;
