//! The sheets of "Add server": what the (?) of a light says, and the end of a server that an earlier version ordered. One content for both
//! forms: a phone draws it as a bottom sheet, a desktop as a dialog (the frame puts it where the form wants it).

use azul::prelude::*;
use azul_appkit::{l10n::t, pieces};
use azworkspace_core::vm::{
    lights::{lights, Direction, Light, Shape},
    unblock,
};

use crate::{
    ws::Ws,
    ws_actions::Act,
    ws_look::{button, controls, heading, muted, plain, say},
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

/// What the state op calls a sheet.
pub(crate) fn name(sheet: &VmSheet) -> &'static str {
    crate::ws_vm_picker::name(sheet)
}

/// The title (a key) and the content of a sheet.
pub(crate) fn sheet(ws: &Ws, app: &RefAny, sheet: &VmSheet) -> (&'static str, Dom) {
    let (title, rows) = match sheet {
        VmSheet::Light { entry, direction } => ("azworkspace-vmp-light-title", light(ws, app, entry, *direction)),
        VmSheet::End { seq } => ("azworkspace-vmp-end", crate::ws_vm_delete::sheet(ws, app, *seq)),
    };
    (title, pieces::column("gap: 10px; padding: 4px 4px 12px 4px; min-width: 0px;", rows))
}

// ---- what a light says ----

fn light(ws: &Ws, app: &RefAny, entry: &str, direction: Direction) -> Vec<Dom> {
    let close = controls(vec![button(app, "azworkspace-close", "workspace-sheet-close", Act::Vm(VmAct::CloseSheet))]);
    let Some(row) = unblock::of(entry) else { return vec![muted(&t("azworkspace-vmp-light-none")), close] };
    let provider = row.name;
    let all = lights(row, ws.vm.role, &crate::ws_vm_measured::probe_of(ws, row.id));
    let popover = all.popover(direction, provider);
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

#[cfg(test)]
#[path = "ws_vm_sheets_test.rs"]
mod tests;
