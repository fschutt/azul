//! The endpoint's late bind: nothing is bound when the app starts, a platform that is not ready yet is waited for, and a changed
//! setting binds nothing.

use super::*;
use crate::reachable::reachable_test::{at, BEN, CARL};
use crate::{make_kit, room_at_start, rooms, MeetState};

#[test]
fn the_start_binds_nothing() {
    // `start_rooms` runs the app, so what is held is its text: the start screen needs no endpoint, and a bind there would put the
    // system's question about the local network (iOS, macOS) in front of the first screen and, on Android, run in the library's
    // constructor before the activity exists (the engine then refuses: "the Android context is not ready")
    let source = include_str!("lib.rs");
    let body = source.split("fn start_rooms(").nth(1).and_then(|rest| rest.split("\nfn run(").next()).expect("the body of start_rooms");
    let code: Vec<&str> = body.lines().filter(|line| !line.trim_start().starts_with("//")).collect();
    assert!(code.len() > 10, "the body was found");
    for word in ["bind_endpoint(", "IrohEndpoint::bind", "ensure_endpoint(", "rebind_endpoint("] {
        assert!(!code.iter().any(|line| line.contains(word)), "start_rooms must not use {word}: the endpoint is bound when the first thing that needs it starts");
    }
}

#[test]
fn a_platform_that_is_not_ready_is_waited_for_a_second_at_a_time_and_twenty_times() {
    assert!(not_ready("the Android context is not ready"));
    assert!(not_ready("The Android context is Not Ready yet"));
    assert!(!not_ready("this build has no iroh engine"));
    let mut late = LateBind::default();
    assert!(!late.due(10_000), "nothing is scheduled");
    assert!(late.failed("the Android context is not ready", 5_000));
    assert!(!late.due(5_999) && late.due(6_000), "a second later");
    for _ in 1..BIND_RETRIES {
        assert!(late.failed("the Android context is not ready", 7_000));
    }
    assert!(!late.failed("the Android context is not ready", 7_000), "twenty tries and no more");
    assert!(!late.due(u64::MAX), "and nothing is scheduled then");
    // a bound endpoint forgets the tries, and says whether it looks on the local network
    late.bound(true);
    assert!(late.lan);
    assert!(late.failed("the Android context is not ready", 9_000), "the count starts again");
}

#[test]
fn the_local_network_is_looked_at_when_a_feature_asks_and_always_with_no_relay() {
    use crate::{lan_for, rooms::Relay};
    assert!(!lan_for(&Relay::Default, false), "a room with a relay needs no announcement on the local network");
    assert!(!lan_for(&Relay::Custom("https://relay.example".to_string()), false));
    assert!(lan_for(&Relay::Default, true), "a direct call by id asks for it");
    assert!(lan_for(&Relay::Off, false), "with no relay at all it is the way peers find each other");
    assert!(lan_for(&Relay::Off, true));
}

#[test]
fn any_other_reason_is_final() {
    let mut late = LateBind::default();
    assert!(!late.failed("this build has no iroh engine", 1_000));
    assert!(!late.due(5_000), "no engine is not waited for");
    assert!(late.failed("the Android context is not ready", 1_000));
    assert!(!late.failed("no socket could be opened", 1_500), "a different reason ends the waiting");
    assert!(!late.due(5_000));
}

#[test]
fn a_changed_relay_setting_binds_nothing_while_no_endpoint_is_bound_and_the_bind_that_comes_uses_it() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(room_at_start("http://127.0.0.1:8790".to_string(), rooms::Relay::Default, "--worker"));
    rebind_endpoint(&mut s, rooms::Relay::Off);
    assert!(s.endpoint.is_none(), "nothing was bound");
    assert_eq!(s.room.as_ref().map(|room| room.relay.clone()), Some(rooms::Relay::Off), "the choice is kept for the bind that comes");
}

#[test]
fn with_no_room_session_there_is_nothing_to_bind_for_and_nothing_is_bound() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    s.room = None;
    assert!(!ensure_endpoint(&mut s, false));
    assert!(!s.late_bind.wanted, "nothing asked for the local network");
    assert!(!ensure_endpoint(&mut s, true));
    assert!(s.late_bind.wanted, "the wish is kept for the bind that comes");
    assert!(!ensure_endpoint(&mut s, false));
    assert!(s.late_bind.wanted, "and a later try that does not ask does not take it back");
    assert!(s.endpoint.is_none());
}

#[test]
fn an_endpoint_with_a_connection_is_in_use_and_one_without_is_not() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Ada", make_kit());
    assert!(!endpoint_in_use(&s));
    s.direct.in_call = true;
    assert!(endpoint_in_use(&s));
    s.direct.in_call = false;
    s.chat_pending.push((1, "peer".to_string()));
    assert!(endpoint_in_use(&s));
}

#[test]
fn a_service_that_answers_takes_the_no_service_notice_away_and_no_other() {
    let mut notice = crate::data_tree::no_server_notice();
    forget_no_server_notice(&mut notice);
    assert!(notice.is_empty(), "the line that said no service is set is gone once one answers");
    let mut other = Text::key("azmeet-timed-out");
    forget_no_server_notice(&mut other);
    assert_eq!(other, Text::key("azmeet-timed-out"), "another notice stays");
}

#[test]
fn a_second_connection_of_a_peer_that_has_one_is_a_duplicate_in_the_call_and_while_it_waits() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Pia", make_kit());
    assert!(!crate::has_another_connection(&s, 1, "node-ada"), "a peer with no connection has no other");

    s.pending.push(crate::Pending { handle: 1, node_id: String::from("node-ada"), polls: 0, held: Vec::new() });
    assert!(!crate::has_another_connection(&s, 1, "node-ada"), "the one that waits is not its own duplicate");
    assert!(crate::has_another_connection(&s, 2, "node-ada"), "a second connection while the first waits for the announcement");
    assert!(!crate::has_another_connection(&s, 2, "node-ben"), "another peer's connection is none");

    s.pending.clear();
    s.remotes.push(crate::Remote::new(1, String::from("node-ada")));
    assert!(crate::has_another_connection(&s, 2, "node-ada"), "a second connection of a peer in the call");
    assert!(!crate::has_another_connection(&s, 1, "node-ada"), "the one in the call is not its own duplicate");

    s.pending.push(crate::Pending { handle: 2, node_id: String::from("node-ada"), polls: 0, held: Vec::new() });
    s.pending.push(crate::Pending { handle: 3, node_id: String::from("node-ben"), polls: 0, held: Vec::new() });
    crate::settle_pending(&mut s, true);
    assert_eq!(s.remotes.len(), 1, "the call lists Ada once: her second connection does not join");
    assert!(s.pending.iter().all(|p| p.node_id != "node-ada"), "and it does not wait on");
}

/// Ada's goodbye was lost, she calls again and records; then the end of her first connection is noticed.
#[test]
fn a_peer_that_is_here_again_is_listed_once_and_the_end_of_the_old_connection_ends_nothing() {
    let _words = crate::l10n::in_english();
    let mut s = MeetState::new("Pia", make_kit());
    crate::accept_peer(&mut s, 1, String::from("node-ada"));
    crate::accept_peer(&mut s, 2, String::from("node-ada"));
    assert_eq!(s.remotes.iter().map(|r| r.handle).collect::<Vec<_>>(), [2]);
    let ada = s.remotes[0].key;
    s.recordings.heard(ada, crate::record::Word::Started(3), 0);
    assert!(crate::forget_peer(&mut s, 1).is_none(), "the old connection is forgotten already");
    assert_eq!(s.recordings.theirs().count(), 1, "the mark stays while she records");
}

/// Two relays that answer nothing (the discard port and the one after it): binding does not wait for them.
const RELAYS: [&str; 2] = ["http://127.0.0.1:9", "http://127.0.0.1:10"];

/// Ada with an endpoint and a room on the screen, whose chat goes over connection 1; connection 2 is somebody nobody knows yet.
fn with_a_room_open() -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(room_at_start("http://127.0.0.1:8790".to_string(), rooms::Relay::Custom(RELAYS[0].to_string()), "--worker"));
    assert!(ensure_endpoint(&mut s, false));
    chat_link::open(&mut s, "room-a");
    s.chat_known.insert(BEN.to_string(), "room-a".to_string());
    crate::peer_connected(&mut s, 1, BEN.to_string());
    crate::peer_connected(&mut s, 2, CARL.to_string());
    assert!(s.chat_conns.len() == 1 && s.chat_pending.len() == 1 && s.direct.knocks.len() == 1);
    s
}

/// The new endpoint numbers its connections from the start again: number 1 is somebody else, and would get the chat of the room.
#[test]
fn a_changed_relay_forgets_the_connections_of_the_endpoint_before() {
    let _words = crate::l10n::in_english();
    let mut s = with_a_room_open();
    let before = s.room.as_ref().map(|room| room.node_id.clone());
    rebind_endpoint(&mut s, rooms::Relay::Custom(RELAYS[1].to_string()));
    assert_ne!(s.room.as_ref().map(|room| room.node_id.clone()), before, "another endpoint");
    assert!(s.chat_conns.is_empty() && s.chat_pending.is_empty() && s.direct.knocks.is_empty());
    assert!(s.chat_link.as_ref().is_some_and(|link| link.room == "room-a"), "its people are connected anew");
}

#[test]
fn a_relay_that_is_chosen_while_somebody_calls_is_used_after_the_call() {
    let _words = crate::l10n::in_english();
    let mut s = with_a_room_open();
    let relay_of = |s: &MeetState| s.room.as_ref().map(|room| room.relay.clone());
    let (first, second) = (relay_of(&s), rooms::Relay::Custom(RELAYS[1].to_string()));
    s.direct.incoming = Some(crate::direct::Incoming { handle: 3, who: at(CARL), name: String::from("Carl"), words: String::new() });
    rebind_endpoint(&mut s, second.clone());
    retry_bind(&mut s);
    assert!(relay_of(&s) == first && s.chat_conns.len() == 1, "Carl can be answered");
    s.direct.incoming = None;
    retry_bind(&mut s);
    assert!(relay_of(&s) == Some(second) && s.chat_conns.is_empty());
}
