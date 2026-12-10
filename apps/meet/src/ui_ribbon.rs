//! The window's ribbon: File (the location, `ui_location.rs`), Home (New meeting, New chat room, the
//! open room's Join call, Copy link and Leave room, the settings, the direct call), Call (the
//! microphone, the camera, sharing, deafening, the sound check, the gallery or the speaker view,
//! the transcript, Leave) and View (what the Preview shows in a call, the sidebar, the Preview). The tab strip is the
//! window's title bar.
//!
//! A button shows its words OR its icon, never both (Apple's rule, as the wireframe has it): words
//! on a desktop, icons on a phone, the label being the name and the tooltip of an icon. A button that
//! has nothing to act on says why (the tooltip of a greyed one).

use super::*;

use azul::{
    callbacks::{ButtonOnClickCallbackType, RibbonOnTabClickCallbackType},
    widgets::{
        Ribbon, RibbonButton, RibbonButtonFace, RibbonGroup, RibbonItem, RibbonTab, SidebarState, TabLabels,
        TabStyle,
    },
};
use azul_appkit::{l10n::label, ribbon::callback_button};

use crate::{
    ui::{can_share_screen, Actions, CallView, PanelView, UiScreen},
    ui_frame, ui_location,
};

/// A large button running `callback`.
fn large(button: RibbonButton) -> RibbonItem {
    RibbonItem::LargeButton(button)
}

/// A button of `callback`, greyed with the reason `why` (a key of the resources) unless `enabled`.
fn button(
    app: &RefAny,
    icon: &str,
    text: &str,
    callback: ButtonOnClickCallbackType,
    enabled: bool,
    why: &str,
) -> RibbonButton {
    let b = callback_button(icon, text, app.clone(), callback);
    if enabled {
        b
    } else {
        b.with_disabled(label(why))
    }
}

/// "Share screen": only in a call, and only where the system can capture a screen.
fn share_button(app: &RefAny, callback: ButtonOnClickCallbackType, call: bool) -> RibbonButton {
    let why = if !call {
        "azmeet-needs-call"
    } else {
        "azmeet-share-unavailable"
    };
    button(app, "screen_share", "azmeet-share-screen", callback, call && can_share_screen(), why)
}

/// The groups after the band on a desktop's Home tab (a phone has none): New, the open room's actions and the connection.
fn home_groups(home: RibbonTab, app: &RefAny, actions: &Actions, room_open: bool, can_call: bool) -> RibbonTab {
    home.with_group(
        RibbonGroup::create(label("azmeet-group-new"))
            .with_item(large(callback_button("video_call", "azmeet-new-meeting", app.clone(), ui_frame::go_new_meeting)))
            .with_item(large(callback_button("chat", "azmeet-new-chat-room", app.clone(), ui_frame::go_new_chat_room))),
    )
    .with_group(
        RibbonGroup::create(label("azmeet-group-room"))
            .with_item(large(button(app, "arrow_back", "azmeet-back", actions.room_back, room_open, "azmeet-needs-room")))
            .with_item(large(button(app, "call", "azmeet-join-call", ui_frame::go_room_call, can_call, "azmeet-needs-room")))
            .with_item(large(button(
                app,
                "link",
                crate::share::link_button_key(false, false),
                actions.room_copy,
                room_open,
                "azmeet-needs-room",
            )))
            .with_item(large(button(app, "logout", "azmeet-leave-room", actions.room_leave, room_open, "azmeet-needs-room"))),
    )
    .with_group(
        RibbonGroup::create(label("azmeet-group-connection"))
            .with_item(large(callback_button("settings", "azmeet-settings", app.clone(), actions.settings)))
            .with_item(large(callback_button("phone_in_talk", "azmeet-direct-title", app.clone(), ui_frame::go_direct_call)))
            .with_item(large(callback_button(
                "cloud",
                "azmeet-connection-settings",
                app.clone(),
                actions.connection_settings,
            ))),
    )
}

/// File (the location), Home, Call and View; `strip`: the room the OS's window controls take, a
/// phone's icon squares.
pub(crate) fn ribbon(view: &CallView, app: &RefAny, actions: &Actions, strip: &ui_frame::Strip) -> Dom {
    let call = view.screen == UiScreen::Call;
    let room_open = view.screen == UiScreen::Room;
    let can_call = room_open && view.room_page.as_ref().is_some_and(|p| p.can_call);

    let file = RibbonTab::create(label("azmeet-tab-file"))
        .with_icon("folder")
        .with_location(ui_location::location(view, app));

    // A phone's Home is the band alone: the room's actions are the rail's and the search bar's `/commands`.
    let home = RibbonTab::create(label("azmeet-tab-home")).with_icon("home");
    let home = if strip.phone { home } else { home_groups(home, app, actions, room_open, can_call) };
    let home = home.with_location(ui_location::band(view, app, actions, strip.phone, strip.width));

    let mic_icon = if view.mic { "mic" } else { "mic_off" };
    let cam_icon = if view.cam { "videocam" } else { "videocam_off" };
    let calling = |icon: &str, text: &str, cb: ButtonOnClickCallbackType| button(app, icon, text, cb, call, "azmeet-needs-call");
    let call_tab = RibbonTab::create(label("azmeet-tab-call"))
        .with_icon("call")
        .with_group(
            RibbonGroup::create(label("azmeet-group-devices"))
                .with_item(large(calling(mic_icon, "azmeet-microphone", actions.mic).with_toggled(view.mic)))
                .with_item(large(calling(cam_icon, "azmeet-camera", actions.cam).with_toggled(view.cam)))
                .with_item(large(share_button(app, actions.share, call).with_toggled(view.screen_on))),
        )
        .with_group(
            RibbonGroup::create(label("azmeet-group-sound"))
                .with_item(large(calling("volume_off", "azmeet-deafen", actions.deafen).with_toggled(view.deafened)))
                .with_item(large(callback_button("volume_up", "azmeet-test-speakers", app.clone(), actions.test_speakers)))
                .with_item(large(callback_button("mic", "azmeet-test-mic", app.clone(), actions.test_mic))),
        )
        .with_group(
            RibbonGroup::create(label("azmeet-group-call"))
                .with_item(large(calling(
                    if view.speaker_view { "grid_view" } else { "person" },
                    if view.speaker_view { "azmeet-gallery-view" } else { "azmeet-speaker-view" },
                    actions.view,
                )))
                .with_item(large(
                    calling(
                        "subtitles",
                        if view.transcribe.on { "azmeet-transcribe-stop" } else { "azmeet-transcribe-start" },
                        actions.transcribe,
                    )
                    .with_toggled(view.transcribe.on),
                ))
                .with_item(large(calling("call_end", "azmeet-leave", actions.leave))),
        );

    let shown = |panel: PanelView| view.panel == panel;
    // the unread messages of the call's chat are counted on its button while the pane shows something else
    let chat_text = if view.chat_unread > 0 {
        t_args("azmeet-tab-chat-unread", &[("count", Arg::from(view.chat_unread.to_string()))])
    } else {
        t("azmeet-tab-chat")
    };
    let view_tab = RibbonTab::create(label("azmeet-tab-view"))
        .with_icon("visibility")
        .with_group(
            RibbonGroup::create(label("azmeet-group-preview"))
                .with_item(large(
                    callback_button("forum", &chat_text, app.clone(), on_panel_chat).with_toggled(shown(PanelView::Chat)),
                ))
                .with_item(large(
                    callback_button("group", "azmeet-tab-people", app.clone(), on_panel_people).with_toggled(shown(PanelView::People)),
                ))
                .with_item(large(
                    callback_button("query_stats", "azmeet-tab-statistics", app.clone(), on_panel_statistics)
                        .with_toggled(shown(PanelView::Statistics)),
                )),
        )
        .with_group(
            RibbonGroup::create(label("azmeet-group-layout"))
                .with_item(large(
                    callback_button("view_sidebar", "azmeet-sidebar-label", app.clone(), on_toggle_sidebar)
                        .with_toggled(view.frame.sidebar == SidebarState::Expanded),
                ))
                .with_item(large(
                    callback_button("chrome_reader_mode", "azmeet-preview-pane", app.clone(), on_toggle_preview)
                        .with_toggled(view.frame.show_preview),
                )),
        );

    let phone = strip.phone;
    Ribbon::create(vec![file, home, call_tab, view_tab])
        .with_active_tab(view.frame.ribbon_tab)
        .with_on_tab_click(app.clone(), on_ribbon_tab as RibbonOnTabClickCallbackType)
        // No title row over the ribbon: its tabs are the title bar.
        .with_tabs_in_titlebar(ui_frame::strip_offsets(strip))
        // The tabs are buttons on the leather: a finger's size and ONE ICON each on a phone, text on
        // a desktop.
        .with_tab_style(if phone { TabStyle::TouchPills } else { TabStyle::Pills })
        .with_labels(TabLabels::Auto)
        .with_button_face(if phone { RibbonButtonFace::Icon } else { RibbonButtonFace::Text })
        // the phone's 18 px rail stands beside the band, under the tab row: the band keeps clear
        .with_content_inset(strip.content_inset)
        // the window's ONE chevron at the left end of a phone's tab row folds the band away
        .with_content_toggle(phone)
        .with_available_width(strip.width)
        .dom_desktop()
        .with_id(ids::RIBBON)
}

/// A ribbon tab: shown.
extern "C" fn on_ribbon_tab(mut data: RefAny, _info: CallbackInfo, index: usize) -> Update {
    let Some(mut s) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    s.ribbon_tab = index;
    Update::RefreshDom
}

/// What the Preview shows in a call.
fn show_panel(data: &mut RefAny, panel: SidePanel) -> Update {
    let Some(mut s) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    set_panel(&mut s, panel);
    Update::RefreshDom
}

extern "C" fn on_panel_chat(mut data: RefAny, _info: CallbackInfo) -> Update {
    show_panel(&mut data, SidePanel::Chat)
}

extern "C" fn on_panel_people(mut data: RefAny, _info: CallbackInfo) -> Update {
    show_panel(&mut data, SidePanel::People)
}

extern "C" fn on_panel_statistics(mut data: RefAny, _info: CallbackInfo) -> Update {
    show_panel(&mut data, SidePanel::Statistics)
}

/// The sidebar open or folded to the rail.
extern "C" fn on_toggle_sidebar(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    s.sidebar = if s.sidebar == SidebarState::Expanded { SidebarState::Rail } else { SidebarState::Expanded };
    Update::RefreshDom
}

/// The Preview shown or hidden.
extern "C" fn on_toggle_preview(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(mut s) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    s.show_preview = !s.show_preview;
    Update::RefreshDom
}
