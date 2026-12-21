//! The window's frame: azul's `AppFrame`, the one every heavy app shares.
//!
//! ```text
//! desktop                                         phone (the rail; the drawer pushes it all aside)
//! +----+-----------------------------------+      +--------------------------+
//! | ●●●| File | Home | Call | View         |      | [File][Home][Call][View] |
//! |    +----------------------+------------+      +-+------------------------+
//! |the | the conversation, the| Preview:   |      |r| the conversation, the  |
//! |side| call's tiles, the    | the room   |      |a| call's tiles, the page |
//! |bar | waiting room, the    | (?) banner |      |i+------------------------+
//! |    | start page           | (the chat  |      |l| Preview (bottom pane)  |
//! |    |                      |  in a call)|      +-+------------------------+
//! +----+----------------------+------------+
//! ```
//!
//! - The LEFT sidebar (`ui_sidebar`) is the rooms (a chat room's or a meeting's row, its unread count)
//!   and under them the people of the open room or the call; collapsed it is the 18 px rail with the
//!   quick-access buttons of where the user is (New chat room and New meeting; Join call in a room;
//!   the camera and the microphone while waiting; Leave, Share, the camera and the microphone in a
//!   call), the status slot (how strong the link is, the battery) and the toggle.
//! - The tab strip is the title bar: File is the first tab and shows the LOCATION (`ui_location`:
//!   Rooms / the room's name; `...` opens File's old items), then Home, Call and View
//!   (`ui_ribbon`).
//! - The body is the screen: the conversation of the open room, the call's tiles, the waiting room,
//!   the start page, the direct-call page or the settings (`ui.rs`); the PREVIEW (`ui_preview`) shows
//!   the room itself - in a call its chat - and nothing else (the participants, the security and the
//!   people are behind (?) buttons, the devices asking to join are the banner).
//! - A phone's quick-action sheet (`ui_sheet`) lies over it all. An incoming direct call is a dialog
//!   (azul's `Modal`, a sheet on a phone) over it.

use azul::{
    callbacks::ModalOnCloseCallbackType,
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope},
    widgets::{AppFrame, FormFactor, Modal, ModalState, SidebarState, TabsInTitlebar},
};
use azul_appkit::l10n::label;

use crate::{
    ids,
    ui::{self, Actions, CallView, UiScreen},
    ui_preview, ui_ribbon, ui_sheet, ui_sidebar,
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

/// "New meeting" from the rail or the ribbon: the settings page is left first.
pub(crate) extern "C" fn go_new_meeting(mut data: RefAny, info: CallbackInfo) -> Update {
    leave_settings(&mut data);
    crate::on_new_meeting(data, info)
}

/// "New chat room" from the rail or the ribbon.
pub(crate) extern "C" fn go_new_chat_room(mut data: RefAny, info: CallbackInfo) -> Update {
    leave_settings(&mut data);
    crate::on_new_chat_room(data, info)
}

/// "Join call" from the rail, the ribbon or a room's sheet.
pub(crate) extern "C" fn go_room_call(mut data: RefAny, info: CallbackInfo) -> Update {
    leave_settings(&mut data);
    crate::on_room_call(data, info)
}

/// Settings > Meetings > "Direct call..." from the ribbon or File's items.
pub(crate) extern "C" fn go_direct_call(mut data: RefAny, info: CallbackInfo) -> Update {
    leave_settings(&mut data);
    crate::direct_call::on_open(data, info)
}

/// What the system's BACK does in the app on a phone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackStep {
    /// The open drawer folds to the rail.
    Drawer,
    /// A room's view leads back to the start screen.
    Room,
    /// The waiting room leads back to the start screen.
    Waiting,
    /// The direct-call page leads back to the start screen.
    Direct,
}

/// The step BACK takes (the engine presses Escape for the system's BACK: the app hears no other
/// word): the open drawer folds first, then a screen leads back to the one before, one step at a
/// time. A call is left with Leave, never with BACK, and the settings are the kit's (it closes them
/// on Escape first). `None`: the app has no step to take and the system does as it does - always
/// on a desktop, whose Escape is the text field's.
#[must_use]
pub(crate) const fn back_step_of(phone: bool, drawer_open: bool, screen: UiScreen) -> Option<BackStep> {
    if !phone {
        return None;
    }
    if drawer_open {
        return Some(BackStep::Drawer);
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
    back_step_of(
        phone_now(s.form, s.window_width),
        s.sidebar == SidebarState::Expanded,
        crate::ui_screen(&s),
    )
}

/// The sidebar's state at the start: a phone starts with the drawer shut (the rail), a desktop with
/// the sidebar open (the widget's default being the rail for an app that remembers nothing).
#[must_use]
pub(crate) fn initial_sidebar(form: FormFactor, touch: bool) -> SidebarState {
    match form {
        FormFactor::Phone => SidebarState::Rail,
        FormFactor::Desktop => SidebarState::Expanded,
        FormFactor::Auto => {
            if touch {
                SidebarState::Rail
            } else {
                SidebarState::Expanded
            }
        }
    }
}

/// The sidebar's state after a choice on a phone: choosing something closes the drawer.
#[must_use]
pub(crate) const fn after_choice(state: SidebarState, phone: bool) -> SidebarState {
    match (state, phone) {
        (SidebarState::Expanded, true) => SidebarState::Rail,
        (other, _) => other,
    }
}

/// The room the tab strip keeps at the window's edges for the OS's window controls the sidebar does
/// not cover, and the width it is laid out in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Strip {
    /// Room before the first tab (macOS's traffic lights, as far as the sidebar leaves them).
    pub left: f32,
    /// Room after the last tab (Linux's and Windows's controls over the strip).
    pub right: f32,
    /// The width the ribbon is laid out in, px.
    pub width: f32,
    /// Whether the window is a phone's: the tabs are icon squares.
    pub phone: bool,
    /// How far the ribbon's content band keeps from the window's left edge: 0, the ribbon spans the
    /// window and the phone's rail stands under its gold line.
    pub content_inset: f32,
}

/// The tab strip's offsets: the platform's row of tab buttons that IS the title bar, with the room
/// before the first tab the sidebar leaves of the window's controls.
#[must_use]
pub(crate) fn strip_offsets(strip: &Strip) -> TabsInTitlebar {
    let platform = azul_appkit::ui::tabs_in_titlebar();
    TabsInTitlebar::create(platform.top, strip.left.max(0.0), strip.right.max(platform.right))
}

/// The window: the frame of the screen the view asks for, inside the app theme's scope (its ground,
/// ink, font and accent). `kit_ref` is the participant's azlin-appkit kit (the settings page).
pub(crate) fn window(
    view: &CallView,
    data: &RefAny,
    kit_ref: &RefAny,
    actions: &Actions,
    info: &LayoutCallbackInfo,
) -> Dom {
    let mut column = Dom::create_div()
        .with_css("display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0px;")
        .with_child(frame(view, data, kit_ref, actions, info));
    // The settings stand over a call: its microphone, camera and screen share go on behind them.
    for media in ui::media_behind(view, data) {
        column.add_child(media);
    }
    // A direct call coming in rings over whatever shows: a dialog (a sheet on a phone).
    if let Some(call) = &view.incoming {
        column.add_child(incoming_dialog(call, data, actions));
    }
    Dom::create_body()
        .with_css(ui::BODY)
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
}

/// The frame of a screen: the sidebar, the tab strip, the screen with its notice, the Preview.
fn frame(
    view: &CallView,
    data: &RefAny,
    kit_ref: &RefAny,
    actions: &Actions,
    info: &LayoutCallbackInfo,
) -> Dom {
    let width = info.get_window_width();
    let insets = azul_appkit::ui::title_insets(info);
    let phone = is_phone(view.frame.form, width, touch_platform());
    // The sidebar first: the tab strip starts where it leaves off and clears what it leaves of the
    // window's controls.
    let sidebar = azul_appkit::frame::sidebar_in_window(ui_sidebar::sidebar(view, data), info);
    let strip = Strip {
        left: azul_appkit::frame::tab_row_left_pad(&sidebar),
        right: insets.right,
        width: (width - sidebar.column().in_frame(width) + sidebar.phone_content_inset()).max(1.0),
        phone,
        content_inset: 0.0,
    };
    let header = ui_ribbon::ribbon(view, data, actions, &strip);
    let mut body = Dom::create_div()
        .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; min-width: 0px;");
    if let Some(bar) = ui::notice_bar(view, data, actions) {
        body.add_child(bar);
    }
    body.add_child(screen(view, data, kit_ref, actions, phone));
    let mut frame = AppFrame::create(header, body)
        .with_sidebar(sidebar)
        .with_dom_id(ids::FRAME)
        .with_form(view.frame.form);
    if let Some(preview) = ui_preview::preview(view, data, actions, phone) {
        frame = frame.with_preview(preview);
    }
    if let Some(sheet) = ui_sheet::sheet(view, data, phone) {
        frame = frame.with_sheet(sheet);
    }
    // Ctrl / Cmd + F, the one key of the search and command bar, from anywhere in the window.
    azul_appkit::command_bar::attach_shortcut::<crate::MeetState>(frame.dom(), data)
}

/// The screen the view asks for, the body of the frame.
fn screen(view: &CallView, data: &RefAny, kit_ref: &RefAny, actions: &Actions, phone: bool) -> Dom {
    match view.screen {
        UiScreen::Lobby => ui::start_page(view, data, actions, phone),
        UiScreen::Room => ui::conversation(view, data, actions),
        UiScreen::Waiting => ui::waiting_room(view, data, actions),
        UiScreen::Call => ui::call(view, data, actions),
        UiScreen::Direct => ui::direct_screen(view, data, actions),
        UiScreen::Settings => ui::settings(view, data, kit_ref, actions),
    }
}

/// What the incoming call's dialog hands its close: the app and the Decline callback.
struct IncomingClose {
    app: RefAny,
    decline: azul::callbacks::ButtonOnClickCallbackType,
}

/// A direct call coming in: azul's `Modal` with the caller's name and the safety words, Accept and
/// Decline. The close box and Escape decline.
fn incoming_dialog(call: &ui::IncomingView, data: &RefAny, actions: &Actions) -> Dom {
    Modal::create(ui::incoming_prompt(call, data, actions))
        .with_title(label("azmeet-incoming-title").as_str())
        .with_open(true)
        .with_on_close(
            RefAny::new(IncomingClose {
                app: data.clone(),
                decline: actions.direct_decline,
            }),
            on_incoming_close as ModalOnCloseCallbackType,
        )
        .dom()
}

/// The close box or Escape on the prompt: the call is declined.
extern "C" fn on_incoming_close(mut data: RefAny, info: CallbackInfo, _state: ModalState) -> Update {
    let Some((app, decline)) = data
        .downcast_ref::<IncomingClose>()
        .map(|c| (c.app.clone(), c.decline))
    else {
        return Update::DoNothing;
    };
    decline(app, info)
}

#[cfg(test)]
#[path = "ui_frame_test.rs"]
mod ui_frame_test;
