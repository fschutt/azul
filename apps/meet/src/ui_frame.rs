//! The window: which page it shows, what it is laid out for, and the events of the whole window (the keys, the keyring's answer, a
//! refused device, an incoming direct call).
//!
//! No page has a ribbon or a sidebar. A call fills the window (`ui_call`); the start page, the lobby, a room's page, the direct call
//! and the settings have one row at the top (`ui_home`). The OS's window controls stand over that row, so it keeps their room.

use azul::{
    callbacks::ModalOnCloseCallbackType,
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope},
    widgets::{FormFactor, Modal, ModalState},
};
use azul_appkit::{insets::Insets, l10n::label};

use crate::{
    ids,
    ui::{self, Actions, CallView, UiScreen},
    ui_call::{self, Geometry, Window},
    ui_home, ui_parts as parts, ui_record,
};

/// The environment variable that asks for the phone's layout (`phone`) or the desktop's
/// (`desktop`) whatever the window is: what the scenarios and the pictures of a desktop window use
/// for the phone preset.
pub(crate) const FORM_VAR: &str = "AZMEET_FORM";

/// The widest a window is that is a phone's, px: the line the widgets draw (`Auto`'s).
pub(crate) const PHONE_MAX_WIDTH: f32 = 600.0;

/// The size of a phone's window on a desktop (the `phone` form): Pixel 8's logical size.
pub(crate) const PHONE_WINDOW: (f32, f32) = (411.0, 760.0);

/// The form `AZMEET_FORM` asks for: `phone`, `desktop` (any case), else the window decides.
#[must_use]
pub(crate) fn form_of(value: Option<&str>) -> FormFactor {
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("phone") => FormFactor::Phone,
        Some("desktop") => FormFactor::Desktop,
        _ => FormFactor::Auto,
    }
}

/// Whether this build runs on a touch platform.
#[must_use]
pub(crate) const fn touch_platform() -> bool {
    cfg!(any(target_os = "android", target_os = "ios"))
}

/// Whether a window `width` wide is built as a phone's: `Phone` always, `Desktop` never, `Auto`
/// where the platform is a touch one and the window is narrower than [`PHONE_MAX_WIDTH`] (a
/// desktop window narrowed stays a desktop's, a tablet at 600 dp and more is a desktop's).
#[must_use]
pub(crate) fn is_phone(form: FormFactor, width: f32, touch: bool) -> bool {
    match form {
        FormFactor::Phone => true,
        FormFactor::Desktop => false,
        FormFactor::Auto => touch && width > 0.0 && width < PHONE_MAX_WIDTH,
    }
}

/// Whether the window is a phone's now (what an event handler asks: the width is the last layout's).
#[must_use]
pub(crate) fn phone_now(form: FormFactor, window_width: f32) -> bool {
    is_phone(form, window_width, touch_platform())
}

/// Leaves the settings page: the frame stays clickable beside it, so an action that goes to another
/// screen (a new meeting, a room, a call) shuts the page first, else the screen would stay the settings.
pub(crate) fn leave_settings(data: &mut RefAny) {
    let kit_ref = data.downcast_ref::<crate::MeetState>().map(|s| s.kit.clone());
    if let Some(kit_ref) = kit_ref {
        azul_appkit::ui::close_settings(&kit_ref);
    }
}

/// "New meeting": the settings page is left first.
pub(crate) extern "C" fn go_new_meeting(mut data: RefAny, info: CallbackInfo) -> Update {
    leave_settings(&mut data);
    crate::on_new_meeting(data, info)
}

/// "New chat room".
pub(crate) extern "C" fn go_new_chat_room(mut data: RefAny, info: CallbackInfo) -> Update {
    leave_settings(&mut data);
    crate::on_new_chat_room(data, info)
}

/// "Join call".
pub(crate) extern "C" fn go_room_call(mut data: RefAny, info: CallbackInfo) -> Update {
    leave_settings(&mut data);
    crate::on_room_call(data, info)
}

/// "Direct call".
pub(crate) extern "C" fn go_direct_call(mut data: RefAny, info: CallbackInfo) -> Update {
    leave_settings(&mut data);
    crate::direct_call::on_open(data, info)
}

/// Back on the settings page: what was changed there and not kept is as it was, as with its Cancel.
pub(crate) extern "C" fn on_settings_back(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let kit_ref = data.downcast_ref::<crate::MeetState>().map(|s| s.kit.clone());
    if let Some(kit_ref) = kit_ref {
        let _ = azul_appkit::ui::cancel_settings(&kit_ref, &mut info);
        azul_appkit::ui::close_settings(&kit_ref);
    }
    Update::RefreshDom
}

/// What the system's BACK does in the app on a phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackStep {
    /// The open menu, or the panel over the call, shuts.
    Sheet,
    /// A room's view leads back to the start screen.
    Room,
    /// The waiting room leads back to the start screen.
    Waiting,
    /// The direct-call page leads back to the start screen.
    Direct,
}

/// The step BACK takes (the engine presses Escape for the system's BACK: the app hears no other
/// word): what lies over the page shuts first, then a screen leads back to the one before, one step at a
/// time. A call is left with Leave, never with BACK, and the settings are the kit's (it closes them
/// on Escape first). `None`: the app has no step to take and the system does as it does. A desktop's
/// Escape only shuts an open menu: else it is the text field's.
#[must_use]
pub(crate) const fn back_step_of(phone: bool, sheet_open: bool, screen: UiScreen) -> Option<BackStep> {
    if sheet_open {
        return Some(BackStep::Sheet);
    }
    if !phone {
        return None;
    }
    match screen {
        UiScreen::Room => Some(BackStep::Room),
        UiScreen::Waiting => Some(BackStep::Waiting),
        UiScreen::Direct => Some(BackStep::Direct),
        UiScreen::Lobby | UiScreen::Settings | UiScreen::Call => None,
    }
}

/// The step BACK takes in the app now.
pub(crate) fn back_step(data: &mut RefAny) -> Option<BackStep> {
    let s = data.downcast_ref::<crate::MeetState>()?;
    let phone = phone_now(s.form, s.window_width);
    let screen = crate::ui_screen(&s);
    let sheet_open = match screen {
        UiScreen::Call => s.call.popup.is_some() || (phone && s.panel != crate::SidePanel::Closed),
        // the lists of the devices
        UiScreen::Waiting => s.call.popup.is_some(),
        _ => false,
    };
    back_step_of(phone, sheet_open, screen)
}

/// The window this pass lays out.
#[must_use]
pub(crate) fn window_of(form: FormFactor, info: &LayoutCallbackInfo) -> Window {
    let w = info.get_window_width();
    let phone = is_phone(form, w, touch_platform());
    let bars = Insets::of(info);
    let (root_w, root_h) = bars.root_size((w, info.get_window_height()));
    let insets = azul_appkit::ui::title_insets_on(azul_appkit::ui::title_insets(info), phone);
    Window {
        // the engine insets the root by the bars of a phone: everything here is placed in the root
        w: root_w,
        h: root_h,
        phone,
        left: insets.left,
        right: insets.right,
        // The engine keeps the root clear of the bars; a keyboard lies over its lower edge.
        keyboard: bars.inside_root().keyboard,
        text: info.get_accessibility_preferences().text_scale.into_option().filter(|scale| scale.is_finite()).map_or(1.0, |scale| scale.max(1.0)),
    }
}

/// The window: the page of the screen the view asks for, inside the app theme's scope (its ground, ink, font and accent).
/// `kit_ref` is the participant's azlin-appkit kit (the settings page), `window` the whole window, `geometry` where a call's tiles stand in the
/// part of it that a recording's strip leaves ([`ui_record::below`]).
pub(crate) fn window(
    view: &CallView,
    data: &RefAny,
    kit_ref: &RefAny,
    actions: &Actions,
    window: &Window,
    geometry: &Geometry,
) -> Dom {
    let call = view.screen == UiScreen::Call;
    let mut column = Dom::create_div()
        .with_id(ids::FRAME)
        .with_css("display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;");
    // Nobody is recorded by surprise: whatever page shows, this stands above it.
    if let Some(strip) = ui_record::strip(&view.recording, data, window) {
        column.add_child(strip);
    }
    let window = &ui_record::below(&view.recording, window);
    if call {
        column.add_child(ui_call::call(view, data, actions, window, geometry));
    } else {
        column.add_child(ui_home::page(view, data, kit_ref, actions, window));
    }
    // The settings stand over a call: its microphone, camera and screen share go on behind them.
    for media in ui::media_behind(view, data) {
        column.add_child(media);
    }
    // A direct call coming in rings over whatever shows: a dialog (a sheet on a phone).
    if let Some(incoming) = &view.incoming {
        column.add_child(incoming_dialog(incoming, data, actions));
    }
    // The body's ink is the ink of the window controls the engine lays over it: light on the stage.
    let (ground, ink) = if call { (parts::STAGE, parts::INK) } else { ("system:window-background", "system:text") };
    let body = format!("{} background: {ground}; color: {ink};", ui::BODY);
    let body = Dom::create_body()
        .with_css(body.as_str())
        .with_child(ShellThemeScope::create(column).with_accent(ShellThemeAccent::Blue).dom())
        // This device's identity comes from the keyring: its answer is a window event.
        .with_callback(
            EventFilter::Window(WindowEventFilter::KeyringResult),
            data.clone(),
            actions.keyring,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            data.clone(),
            actions.key,
        )
        // A refusal of the camera or the microphone is a window event: it is told where it hides.
        .with_callback(
            EventFilter::Window(WindowEventFilter::PermissionChanged),
            data.clone(),
            actions.permission,
        )
        .with_callback(EventFilter::Window(WindowEventFilter::CopyAnswered), data.clone(), crate::share::on_copy_answer)
        .with_callback(EventFilter::Window(WindowEventFilter::CloseRequested), data.clone(), crate::closing::on_close_requested);
    // Ctrl / Cmd + F, the one key of the search and command bar, from anywhere in the window.
    azul_appkit::command_bar::attach_shortcut::<crate::MeetState>(body, data)
}

/// What the incoming call's dialog hands its close: the question it asks and the Decline callback.
struct IncomingClose {
    answer: RefAny,
    decline: azul::callbacks::ButtonOnClickCallbackType,
}

/// A direct call coming in: azul's `Modal` with the caller's name and the safety words, Accept and
/// Decline. The close box and Escape decline.
fn incoming_dialog(call: &ui::IncomingView, data: &RefAny, actions: &Actions) -> Dom {
    Modal::create(ui::incoming_prompt(call, data, actions))
        .with_title(label(call.title()).as_str())
        .with_open(true)
        .with_on_close(
            RefAny::new(IncomingClose {
                answer: crate::direct_call::answer_data(data, &call.question),
                decline: actions.direct_decline,
            }),
            on_incoming_close as ModalOnCloseCallbackType,
        )
        .dom()
}

/// The close box or Escape on the prompt: the call is declined.
extern "C" fn on_incoming_close(mut data: RefAny, info: CallbackInfo, _state: ModalState) -> Update {
    let Some((answer, decline)) = data
        .downcast_ref::<IncomingClose>()
        .map(|c| (c.answer.clone(), c.decline))
    else {
        return Update::DoNothing;
    };
    decline(answer, info)
}

#[cfg(test)]
#[path = "ui_frame_test.rs"]
mod ui_frame_test;
