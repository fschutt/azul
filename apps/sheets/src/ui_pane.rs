//! The pane that opens on demand (azul's `Preview`): no standing Preview in AzSheets, but a quick action or Insert > Chart opens it
//! with all the options of that action: the function catalogue, the names, Find and Replace, the chart, conditional formatting.
//! It is a split at the right of the grid on a desktop and a pane at the bottom on a phone (the widget decides by the frame's form);
//! the app owns whether it is open (`AppState::panel`) and where the person left its size (`AppState::pane_size`).

use azul::{
    callbacks::{ButtonOnClickCallbackType, CallbackInfo, PreviewOnEventCallbackType, RefAny, Update},
    dom::Dom,
    str::String as AzString,
    widgets::{Preview, PreviewEvent, PreviewEventKind},
};
use azul_appkit::l10n::label;

use crate::{ids, ui_chart, AppState, Panel};

/// The pane for the panel that is asked for; `None` while none is.
#[must_use]
pub(crate) fn pane(s: &AppState, app: &RefAny) -> Option<Preview> {
    let (title, content) = crate::panel_content(s, app)?;
    // the pane never closes itself: the cross is the app's
    let close = azul_appkit::drawer::close_button("azsheets-close", app.clone(), crate::on_panel_close as ButtonOnClickCallbackType, s.phone);
    // the drawer of a chart has the chart's types in the place of its title, and its own cross
    let (title, header_end) = if s.panel == Panel::Chart {
        (AzString::from(""), ui_chart::header(s, app).unwrap_or(close))
    } else {
        (label(title), close)
    };
    Some(
        Preview::create(Dom::create_div(), content)
            .with_title(title)
            .with_header_end(header_end)
            .with_dom_id(ids::PREVIEW)
            .with_size(s.pane_size)
            .with_open(true)
            .with_on_event(app.clone(), on_preview as PreviewOnEventCallbackType),
    )
}

/// The pane was dragged or let go: its size is kept (the pane owns nothing). Its foot row "Collapse" closes it as the cross does.
extern "C" fn on_preview(mut data: RefAny, mut info: CallbackInfo, event: PreviewEvent) -> Update {
    crate::with_app(&mut data, &mut info, |_, _, s| {
        if event.kind == PreviewEventKind::Collapsed {
            collapse(s);
        } else {
            s.pane_size = event.size;
        }
    })
}

/// Closes the pane: the chart's view as its cross closes it, any other panel by leaving it.
pub(crate) fn collapse(s: &mut AppState) {
    match s.chart_open.filter(|_| s.panel == Panel::Chart) {
        Some(id) => ui_chart::apply(s, id, ui_chart::Change::Close),
        None => s.panel = Panel::None,
    }
}
