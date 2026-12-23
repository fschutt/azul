//! The window's other controls: the side panel, the chat field, the settings' devices, quality and
//! switches, the keyboard shortcuts.

use super::*;

/// What the panel at the side of a call shows.
/// Opening the chat reads it; opening the statistics shows them as they are now.
pub(crate) fn set_panel(s: &mut MeetState, panel: SidePanel) {
    s.panel = panel;
    if s.panel == SidePanel::Chat {
        s.call.to_newest = true;
        if let Some(id) = call_room_id(s) {
            if s.chats.get_mut(&id).is_some_and(chatroom::ChatRoom::mark_read) {
                remember_room(s, &id);
            }
        }
    }
    if s.panel == SidePanel::Statistics {
        s.stats_shown = stats_lines(s);
    }
}

/// What is typed for the room on the screen and not sent yet.
pub(crate) fn chat_draft(s: &MeetState) -> String {
    active_room_id(s).and_then(|id| s.chat_drafts.get(&id).cloned()).unwrap_or_default()
}

/// Keeps what is typed with the room on the screen: another room's field never holds it.
pub(crate) fn keep_chat_draft(s: &mut MeetState, text: &str) {
    let Some(id) = active_room_id(s) else {
        return;
    };
    if text.is_empty() {
        s.chat_drafts.remove(&id);
    } else {
        s.chat_drafts.insert(id, text.to_string());
    }
}

/// Another room is on the screen than the one whose draft the live field holds: the draft to set the field to.
pub(crate) fn chat_field_change(s: &mut MeetState) -> Option<String> {
    let room = active_room_id(s);
    if room == s.chat_field_room {
        return None;
    }
    s.chat_field_room = room;
    Some(chat_draft(s))
}

/// How far over its end the chat still counts as read to the end.
const NEAR_THE_END: f32 = 40.0;

/// Whether the newest line, `height` high, comes into view with `below` px of the list under what is shown: a chat that was just
/// opened, a line of this side, a list that showed its end before the line came. Who reads further up stays there.
pub(crate) fn follows(opened: bool, mine: bool, below: f32, height: f32) -> bool {
    opened || mine || below <= height + NEAR_THE_END
}

/// The newest line of the chat was put into the list ([`follows`]).
pub(crate) extern "C" fn on_newest_line(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let line = info.get_hit_node();
    let list = info.get_node_id_by_id_attribute(line.dom, ids::CHAT_MESSAGES);
    // 0 is no node; a node's raw id is its index + 1
    let Some(index) = list.into_raw().checked_sub(1) else {
        return Update::DoNothing;
    };
    let (opened, mine) = data.downcast_mut::<MeetState>().map_or((false, false), |mut s| {
        let opened = std::mem::take(&mut s.call.to_newest);
        let last = active_room_id(&s).and_then(|id| s.chats.get(&id)?.messages().last().map(|m| m.mine));
        (opened, last == Some(true))
    });
    let height = info.get_node_rect(line).into_option().map_or(0.0, |r| r.size.height);
    let below = info
        .get_scroll_node_info(line.dom, NodeId::create(index))
        .into_option()
        .map_or(0.0, |at| at.max_scroll_y - at.current_offset.y);
    if follows(opened, mine, below, height) {
        // past the end: the engine stops at it
        info.scroll_to(line.dom, list, LogicalPosition::create(0.0, 1.0e7));
    }
    Update::DoNothing
}

/// The chat field as typed.
pub(crate) extern "C" fn on_chat_text(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        keep_chat_draft(&mut s, state.get_text().as_str());
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

/// Enter in the chat field sends the message.
pub(crate) extern "C" fn on_chat_key(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let key = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option();
    let update = match key {
        Some(VirtualKeyCode::Return | VirtualKeyCode::NumpadEnter) => {
            let text = state.get_text().as_str().to_string();
            let field = info.get_hit_node();
            send_draft(&mut data, &mut info, Some(field), &text)
        }
        _ => Update::DoNothing,
    };
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

/// The chat's Send button (the field beside it, `ui::chat`, lost the focus first and handed
/// over its text: `on_chat_blur`).
pub(crate) extern "C" fn on_chat_send(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let text = data
        .downcast_ref::<MeetState>()
        .map(|s| chat_draft(&s))
        .unwrap_or_default();
    let field = info.get_previous_sibling(info.get_hit_node()).into_option();
    send_draft(&mut data, &mut info, field, &text)
}

/// The chat field lost the focus: the draft as the field holds it (deletions included).
pub(crate) extern "C" fn on_chat_blur(mut data: RefAny, _info: CallbackInfo, state: TextInputState) -> Update {
    if let Some(mut s) = data.downcast_mut::<MeetState>() {
        keep_chat_draft(&mut s, state.get_text().as_str());
    }
    Update::DoNothing
}

/// Sends `text` to the chat and empties the field (`field`: the chat field, when known);
/// nothing for an empty message. The meeting's `chat.jsonl` is written again.
pub(crate) fn send_draft(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    field: Option<DomNodeId>,
    text: &str,
) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<MeetState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    if !send_chat(s, text) {
        return Update::DoNothing;
    }
    keep_chat_draft(s, "");
    flush_files(s, info, &app);
    // Re-rendering the field with an empty draft is not enough: what the user typed outranks
    // the DOM until the app SETS the text.
    if let Some(field) = field {
        TextInput::set_text_in(*info, field, AzString::from(""));
    }
    Update::RefreshDom
}

/// The name field (the waiting room, the settings' Meetings): the name others see (each room's
/// member record carries it, sealed, once the field is left: `on_name_blur`), remembered - and
/// written when the field is left or the meeting is entered, not with every key.
pub(crate) extern "C" fn on_name_text(
    mut data: RefAny,
    _info: CallbackInfo,
    state: TextInputState,
) -> OnTextInputReturn {
    let text = state.get_text().as_str().trim().to_string();
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        if !text.is_empty() {
            s.name = text.clone();
            remember(s, |prefs| prefs.name = Some(text));
        }
    }
    OnTextInputReturn {
        update: Update::DoNothing,
        valid: TextInputValid::Yes,
    }
}

/// The name field was left: the name typed is written into `meet/settings.json`, and every room
/// gets this device's record again with it (sealed with each room's link).
pub(crate) extern "C" fn on_name_blur(
    mut data: RefAny,
    mut info: CallbackInfo,
    _state: TextInputState,
) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        for chat in s.chats.values_mut() {
            chat.set_name(&s.name);
        }
        save_prefs(s, &mut info);
    }
    Update::DoNothing
}

/// The gear (and Mod+, through the kit's keys): azlin-appkit's settings page.
pub(crate) extern "C" fn on_settings_open(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(kit_ref) = data.downcast_ref::<MeetState>().map(|s| s.kit.clone()) else {
        return Update::DoNothing;
    };
    kit::open_settings(&kit_ref, None);
    Update::RefreshDom
}

/// The start screen's "Connection settings": the settings page at Meetings, where the
/// meetings service's field is.
pub(crate) extern "C" fn on_connection_settings(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some(kit_ref) = data.downcast_ref::<MeetState>().map(|s| s.kit.clone()) else {
        return Update::DoNothing;
    };
    kit::open_settings(&kit_ref, Some(ui::APP_CATEGORIES[1]));
    Update::RefreshDom
}

/// The start screen's "Unlock this device's key": the person asks for it, the gate opens and the keyring is
/// asked (its answer is the window's `KeyringResult` event).
pub(crate) extern "C" fn on_unlock_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    load_identity_asked(&mut data, &mut info);
    Update::RefreshDom
}

/// The microphone picked (the waiting room, the settings), remembered by its name: the capture starts anew on it
/// (`ui::microphone`). A phone lists none, its system chooses.
pub(crate) extern "C" fn on_mic_choice(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        s.mic_choice = index;
        s.mic_name = device_name(&s.mics, index);
        let name = s.mic_name.clone();
        remember(s, |prefs| prefs.microphone = name);
        save_prefs(s, &mut info);
    }
    Update::RefreshDom
}

/// The speaker picked (see `on_mic_choice`).
pub(crate) extern "C" fn on_speaker_choice(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        s.speaker_choice = index;
        s.speaker_name = device_name(&s.speakers, index);
        if let Some(playout) = s.playout.as_ref() {
            lock(playout).speaker.clone_from(&s.speaker_name);
        }
        let name = s.speaker_name.clone();
        remember(s, |prefs| prefs.speaker = name);
        save_prefs(s, &mut info);
    }
    Update::RefreshDom
}

/// The camera picked: the camera widget opens the one facing that way; remembered.
pub(crate) extern "C" fn on_camera_choice(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        s.camera_choice = index.min(CAMERAS.len() - 1);
        let camera = s.camera_choice;
        remember(s, |prefs| prefs.camera = camera);
        save_prefs(s, &mut info);
    }
    Update::RefreshDom
}

/// The highest rendition this side asks for, by the quality picked in the settings.
pub(crate) const QUALITY_CAPS: [u32; 3] = [720, 360, 180];

/// The video quality picked in the settings: what this side asks for changes at once, and it is
/// remembered.
pub(crate) extern "C" fn on_quality(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        s.quality = index.min(QUALITY_CAPS.len() - 1);
        let quality = s.quality;
        remember(s, |prefs| prefs.quality = quality);
        save_prefs(s, &mut info);
        network_changed(s, false);
    }
    Update::RefreshDom
}

/// "Mirror my video": this side's own picture turned as a mirror shows it, or not; remembered.
pub(crate) extern "C" fn on_mirror(mut data: RefAny, mut info: CallbackInfo, state: CheckBoxState) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        s.mirror = state.checked;
        remember(s, |prefs| prefs.mirror = state.checked);
        save_prefs(s, &mut info);
    }
    Update::RefreshDom
}

/// "Join with the microphone off": how the waiting room's switch starts; remembered.
pub(crate) extern "C" fn on_join_muted(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: CheckBoxState,
) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        s.join_muted = state.checked;
        remember(s, |prefs| prefs.join_muted = state.checked);
        save_prefs(s, &mut info);
    }
    Update::DoNothing
}

/// "Notifications": calls, people asking to join and messages while the window is behind another; remembered.
pub(crate) extern "C" fn on_notifications(mut data: RefAny, mut info: CallbackInfo, state: CheckBoxState) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        s.notifications = state.checked;
        remember(s, |prefs| prefs.notifications = state.checked);
        save_prefs(s, &mut info);
        if state.checked {
            info.request_notification_permission();
        }
    }
    Update::DoNothing
}

/// "Join with the camera off": how the waiting room's switch starts; remembered.
pub(crate) extern "C" fn on_join_camera_off(
    mut data: RefAny,
    mut info: CallbackInfo,
    state: CheckBoxState,
) -> Update {
    if let Some(mut guard) = data.downcast_mut::<MeetState>() {
        let s = &mut *guard;
        s.join_camera_off = state.checked;
        remember(s, |prefs| prefs.join_camera_off = state.checked);
        save_prefs(s, &mut info);
    }
    Update::DoNothing
}

/// The mode at `index` (`azul_appkit::ModePref` order: system, light, dark) as azul takes it.
pub(crate) fn mode_option(index: usize) -> OptionDarkLightMode {
    match index {
        1 => OptionDarkLightMode::Some(DarkLightMode::Light),
        2 => OptionDarkLightMode::Some(DarkLightMode::Dark),
        _ => OptionDarkLightMode::None,
    }
}

/// The letters of AzMeet's shortcuts (`keys::SHORTCUTS`).
pub(crate) static LETTERS: [(VirtualKeyCode, char); 12] = [
    (VirtualKeyCode::C, 'C'),
    (VirtualKeyCode::D, 'D'),
    (VirtualKeyCode::E, 'E'),
    (VirtualKeyCode::G, 'G'),
    (VirtualKeyCode::H, 'H'),
    (VirtualKeyCode::I, 'I'),
    (VirtualKeyCode::L, 'L'),
    (VirtualKeyCode::O, 'O'),
    (VirtualKeyCode::P, 'P'),
    (VirtualKeyCode::R, 'R'),
    (VirtualKeyCode::S, 'S'),
    (VirtualKeyCode::T, 'T'),
];

fn letter_of(key: VirtualKeyCode) -> Option<char> {
    LETTERS.iter().find(|(code, _)| *code == key).map(|(_, letter)| *letter)
}

/// The window's keys. In a call each of them brings the faded controls back: what it changes is seen.
pub(crate) extern "C" fn on_key(mut data: RefAny, info: CallbackInfo) -> Update {
    let tab = info.get_current_keyboard_state().current_virtual_keycode.into_option() == Some(VirtualKeyCode::Tab);
    let woke = data.downcast_mut::<MeetState>().is_some_and(|mut s| {
        let now = now_ms(&s);
        ui_screen(&s) == ui::UiScreen::Call && s.call.key(now, tab)
    });
    let update = key_pressed(data, info);
    if woke {
        update.max(Update::RefreshDom)
    } else {
        update
    }
}

/// The kit's keys first (Mod+, the settings, F1 the shortcuts, Escape closes them), then AzMeet's (`keys::SHORTCUTS`, the rule in
/// `keys::command_for`).
fn key_pressed(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let kit_ref = data.downcast_ref::<MeetState>().map(|s| s.kit.clone());
    if let Some(update) = kit_ref.and_then(|k| kit::handle_key(&k, &mut info)) {
        return update;
    }
    let pressed = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option();
    // the system's BACK on a phone arrives as Escape: a step back, when there is one
    if pressed == Some(VirtualKeyCode::Escape) {
        if let Some(step) = crate::ui_frame::back_step(&mut data) {
            info.prevent_default();
            return match step {
                crate::ui_frame::BackStep::Sheet => {
                    let menu = data.downcast_ref::<MeetState>().is_some_and(|s| s.call.popup.is_some());
                    if menu {
                        call_ui::on_shut_menu(data, info)
                    } else {
                        call_ui::on_shut_panel(data, info)
                    }
                }
                crate::ui_frame::BackStep::Room => on_room_back(data, info),
                crate::ui_frame::BackStep::Waiting => on_waiting_back(data, info),
                crate::ui_frame::BackStep::Direct => crate::direct_call::on_back(data, info),
            };
        }
    }
    let modifiers = info.get_key_modifiers();
    let Some(command) = pressed
        .and_then(letter_of)
        .and_then(|letter| keys::command_for(letter, modifiers.primary_down(), modifiers.shift))
    else {
        return Update::DoNothing;
    };
    let in_call = data.downcast_ref::<MeetState>().is_some_and(|s| ui_screen(&s) == ui::UiScreen::Call);
    match command {
        keys::Command::ToggleMic => mic_toggle(data, info),
        keys::Command::ToggleCamera => cam_toggle(data, info),
        _ if !in_call => Update::DoNothing,
        keys::Command::ToggleShare => call_ui::on_share(data, info),
        keys::Command::Reactions => call_ui::on_react_menu(data, info),
        keys::Command::ToggleCaptions => transcribe::on_toggle(data, info),
        keys::Command::ToggleHand => call_ui::on_hand(data, info),
        keys::Command::ToggleView => view_toggle(data, info),
        keys::Command::Chat => call_ui::on_chat_panel(data, info),
        keys::Command::People => call_ui::on_people_panel(data, info),
        keys::Command::Tools => call_ui::on_tools_panel(data, info),
        keys::Command::Details => call_ui::on_details(data, info),
        keys::Command::Leave => on_leave(data, info),
    }
}
