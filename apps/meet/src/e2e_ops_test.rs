use super::*;

fn state() -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(room_at_start(String::new(), rooms::Relay::Default, "a test"));
    s
}

#[test]
fn every_op_has_the_apps_prefix_a_summary_and_a_name_of_its_own() {
    let mut seen = std::collections::BTreeSet::new();
    for (name, summary) in OPS {
        assert!(name.starts_with("azmeet_"), "{name}");
        assert!(!summary.is_empty(), "{name}");
        assert!(seen.insert(name), "{name} is listed twice");
    }
    assert_eq!(seen.len(), OPS.len());
}

#[test]
fn an_ops_description_is_a_json_object_with_its_name() {
    let def: serde_json::Value = serde_json::from_str(&op_def(OP_OPEN_ROOM, "open a room")).unwrap();
    assert_eq!(def["name"], OP_OPEN_ROOM);
}

#[test]
fn the_sample_has_the_card_s_rooms_with_two_unread_messages_in_the_meeting() {
    let ids: Vec<&str> = SAMPLE.iter().map(|r| r.id).collect();
    assert_eq!(ids, vec!["release-night", "design", "support", "engineering", "all-hands"]);
    assert_eq!(SAMPLE[0].unread, 2);
    assert_eq!(SAMPLE[0].kind, chatroom::RoomKind::Meeting);
    assert!(SAMPLE[1..4].iter().all(|r| r.kind == chatroom::RoomKind::Chat && r.unread == 0));
    assert!(SAMPLE[1..].iter().all(|r| r.unread == 0));
    for room in &SAMPLE {
        // every line is written by this device (0) or one of the room's people (1..)
        assert!(room.lines.iter().all(|(who, _)| *who <= room.people.len()), "{}", room.id);
        assert!(sample_of(room.id).is_some());
    }
    assert!(sample_of("nobody").is_none());
}

#[test]
fn the_sample_waits_for_the_identity_and_then_fills_the_rooms_of_this_device_once() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    assert_eq!(load_sample(&mut s), None, "no identity yet: asked again next turn");
    s.identity = Some(crypto::Identity::from_seed([7u8; 32]));
    assert_eq!(load_sample(&mut s), Some(5));
    assert_eq!(load_sample(&mut s), Some(0), "twice adds nothing");
    let view = snapshot(&s);
    let lobby = view.lobby.expect("the start screen's rooms");
    assert_eq!(lobby.rooms.len(), 5);
    assert_eq!(lobby.rooms[0].unread, 2, "the newest first: Release night with its two unread messages");
    assert!(!lobby.rooms[0].chat && lobby.rooms[1].chat && lobby.rooms[2].chat);
}

#[test]
fn a_sample_room_opens_without_the_network_and_its_view_names_it() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    s.identity = Some(crypto::Identity::from_seed([7u8; 32]));
    assert!(!open_room(&mut s, "design"), "not loaded yet");
    load_sample(&mut s);
    assert!(open_room(&mut s, "design"));
    assert!(s.endpoint.is_none(), "no endpoint is bound for a look at a room");
    let view = snapshot(&s);
    assert!(matches!(view.screen, ui::UiScreen::Room));
    assert_eq!(active_room_id(&s).as_deref(), Some("design"));
    let page = view.room_page.expect("the room's page");
    assert_eq!(page.members.len(), 4, "this device and Anna, Carla and Elif");
    assert!(page.can_call);
    assert_eq!(view.room_title.as_deref(), Some(page.title.as_str()));
}

#[test]
fn the_demo_call_is_the_call_screen_with_the_people_as_participants_and_a_direct_link() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    s.identity = Some(crypto::Identity::from_seed([7u8; 32]));
    load_sample(&mut s);
    assert!(demo_call(&mut s, &SAMPLE[0]));
    let view = snapshot(&s);
    assert!(matches!(view.screen, ui::UiScreen::Call));
    // this side and the four people
    assert_eq!(view.tiles.len(), 5, "{:?}", view.tiles);
    let names: Vec<&str> = view.people.iter().map(|p| p.name.as_str()).collect();
    assert!(names.contains(&"Anna") && names.contains(&"Bernd") && names.contains(&"Dario"), "{names:?}");
    assert!(view.people.iter().all(|p| p.presence.is_some()));
    assert_eq!((view.link_strength.percent, view.link_strength.tone), (100, nav::Tone::Good));
    assert_eq!(active_room_id(&s).as_deref(), Some("release-night"));
}

#[test]
fn the_stage_op_puts_people_pictures_a_screen_and_menus_into_the_demo_call() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    s.identity = Some(crypto::Identity::from_seed([7u8; 32]));
    load_sample(&mut s);
    assert!(demo_call(&mut s, &SAMPLE[0]));
    let args = serde_json::json!({
        "people": 11, "cameras": ["Anna"], "screen": "Bernd", "speaking": ["Anna", "me"], "muted": ["Carla"], "hands": ["Dario", "me"],
        "menu": "more", "react": ["Anna", 1], "captions": [["Anna", "Hello"]], "knock": "Cleo", "denied": ["microphone"],
    });
    assert_eq!(stage(&mut s, &args), Ok(11));
    let view = snapshot(&s);
    assert_eq!(view.people.len(), 12);
    assert_eq!(view.stage.as_ref().map(|t| (t.kind(), t.name.as_str())), Some((tiles::TileKind::Screen, "Bernd")));
    let tile = |name: &str| view.tiles.iter().find(|t| t.name == name).expect("a tile").clone();
    assert!(tile("Anna").speaking && tile("Anna").still.is_some() && tile("Carla").muted && tile("Dario").hand);
    assert!(view.call.hand && view.microphone == crate::device_state::DeviceState::NotAllowed && view.call.popup.is_some());
    assert_eq!((view.call.reactions.len(), view.call.captions.len(), view.knocks.len()), (1, 1, 1));
    assert!(stage(&mut s, &serde_json::json!({ "pinned": "Nobody" })).is_err());
    assert_eq!(stage(&mut s, &serde_json::json!({ "people": 100_000 })), Ok(MAX_PEOPLE), "capped");
}

/// `e2e/meet_names_*.json` make pictures of this: the names of a direct call wherever they show.
#[test]
fn the_demo_direct_call_shows_the_ids_that_tell_names_apart_and_the_recent_calls_keep_them() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    let names = ["Carl", "C\u{430}rl", "Carl\u{2800}x", "Zo\u{eb}"].map(String::from);
    assert_eq!(demo_direct(&mut s, &names, true), Some(4));
    assert!(s.endpoint.is_none(), "no endpoint is bound for a look at a call");
    let mut shown: Vec<String> = names.iter().zip(IDS).map(|(name, id)| direct::with_id(name, id)).collect();
    shown[3] = names[3].clone();
    let view = snapshot(&s);
    assert!(matches!(view.screen, ui::UiScreen::Call));
    for name in &shown {
        assert!(view.tiles.iter().any(|t| t.name == *name), "{name}");
        assert!(view.people.iter().any(|p| p.name == *name && p.words.is_some()), "{name}");
    }
    assert_eq!(view.recording.mark, shown);
    show_recent(&mut s);
    let view = snapshot(&s);
    assert!(matches!(view.screen, ui::UiScreen::Direct) && !view.recording.runs && s.direct.people.is_empty());
    shown.reverse();
    assert_eq!(view.direct.recents.iter().map(|call| call.name.clone()).collect::<Vec<_>>(), shown, "the newest first");
    show_relay_question(&mut s, "https://relay.example.com/");
    let asked = snapshot(&s).incoming.expect("the question").headline();
    assert_eq!(asked, format!("{} uses the relay relay.example.com. Its operator will see your IP address.", direct::with_id("Carl", IDS[0])));
    reset(&mut s);
    assert!(snapshot(&s).incoming.is_none());
}

#[test]
fn a_panel_is_named_by_its_word_and_nothing_else_is_a_panel() {
    assert_eq!(panel_of("chat"), Some(SidePanel::Chat));
    assert_eq!(panel_of("people"), Some(SidePanel::People));
    assert_eq!(panel_of("statistics"), Some(SidePanel::Statistics));
    assert_eq!(panel_of("tools"), Some(SidePanel::Tools));
    assert_eq!(panel_of("closed"), Some(SidePanel::Closed));
    assert_eq!(panel_of("Chat"), None);
    assert_eq!(panel_of(""), None);
}

#[test]
fn a_reset_leaves_the_call_the_room_and_the_menu_but_keeps_the_rooms() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    s.identity = Some(crypto::Identity::from_seed([7u8; 32]));
    load_sample(&mut s);
    assert!(demo_call(&mut s, &SAMPLE[0]));
    s.call.popup = Some(call_ui::Popup::More);
    s.panel = SidePanel::Statistics;
    assert!(matches!(snapshot(&s).screen, ui::UiScreen::Call));
    reset(&mut s);
    let view = snapshot(&s);
    assert!(matches!(view.screen, ui::UiScreen::Lobby), "the start screen again");
    assert!(s.call.popup.is_none() && s.open_room.is_none() && s.remotes.is_empty());
    assert_eq!(s.panel, SidePanel::Closed);
    assert_eq!(view.lobby.expect("the lobby").rooms.len(), 5, "the rooms stay");
}
