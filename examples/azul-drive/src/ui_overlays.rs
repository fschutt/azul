//! What shows over the window on a grey scrim: Quick Look (Space: the focused item's preview, large; the arrows step through the
//! files, Space or Escape closes it). It is part of the window's own DOM, so the window's keyboard reaches it; a press on the scrim
//! closes it.
//!
//! On stdout, for scripts: `AZDRIVE_QUICK_LOOK open <key>|closed`.

use azul::{prelude::*, str::String as AzString};

use crate::{
    actions::{self, Action},
    ids, look, ui_panes, DriveState,
};

/// A scrim over the window; a press on it (not on what lies on it) runs `close`.
fn scrim(app: &RefAny, id: AzString, close: Action) -> Dom {
    Dom::create_div()
        .with_id(id)
        .with_css(look::SCRIM)
        .with_callback(
            EventFilter::Hover(HoverEventFilter::Click),
            actions::action_ref(app, close),
            actions::on_action,
        )
}

/// What lies on a scrim: a press on it does not reach the scrim.
fn panel(css: &str) -> Dom {
    Dom::create_div()
        .with_css(css)
        .with_callback(
            EventFilter::Hover(HoverEventFilter::Click),
            RefAny::new(()),
            on_panel_click,
        )
}

extern "C" fn on_panel_click(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.stop_propagation();
    Update::DoNothing
}

// ==== Quick Look ====

/// Space: Quick Look opens on the focused item (selecting it when nothing is), or closes.
pub(crate) fn toggle_quick_look(info: &mut CallbackInfo, app: &RefAny, s: &mut DriveState) {
    if s.quick_look {
        close_quick_look(s);
        return;
    }
    if s.selection.is_empty() {
        if let Some(focus) = s.selection.focus().map(str::to_string) {
            s.selection.click(&focus);
        }
    }
    let Some(key) = s.selection.single().map(str::to_string) else {
        return;
    };
    s.quick_look = true;
    actions::request_preview(info, app, s);
    println!("AZDRIVE_QUICK_LOOK open {key}");
}

pub(crate) fn close_quick_look(s: &mut DriveState) {
    if s.quick_look {
        s.quick_look = false;
        println!("AZDRIVE_QUICK_LOOK closed");
    }
}

/// Quick Look over the window while it is open: the preview of the selected item, large.
pub(crate) fn quick_look(s: &DriveState, app: &RefAny, dark: bool) -> Option<Dom> {
    if !s.quick_look {
        return None;
    }
    let name = s
        .single_selected()
        .map(|e| e.display_name(s.settings.show_extensions))
        .unwrap_or_default();
    Some(
        scrim(app, ids::QUICK_LOOK, Action::CloseQuickLook).with_child(
            panel(look::QUICK_LOOK)
                .with_child(
                    Dom::create_div()
                        .with_css(look::QUICK_LOOK_HEAD)
                        .with_child(Dom::create_span_with_text(AzString::from(name))),
                )
                .with_child(ui_panes::preview_pane(s, app, dark)),
        ),
    )
}
