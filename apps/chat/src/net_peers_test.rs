use super::*;
use azul_chat_core::space::{chat_link, Space, SpaceKind};
use azul_chat_core::limits::MAX_LIVE_ROOMS;
use azul_room_core::crypto::{random_id, Invite};
use azul_room_core::{chatroom::Handed, crypto, strong};

const SERVER: &str = "https://meet.example";
const NOW: u64 = 1_800_000_000_000;

fn identity() -> Identity {
    Identity::generate().expect("identity")
}

fn space() -> Space {
    let room = random_id().expect("random");
    let invite = Invite::generate(&room).expect("invite");
    let mut space = Space::new(&room, SpaceKind::Channel, "general");
    space.link = chat_link(&room, invite.secret());
    space
}

/// A net with one conversation this device is a member of and an endpoint that is ready.
fn member_net() -> (Net, Space, Identity) {
    let mut net = Net::new(SERVER);
    let sp = space();
    net.track(&sp, "Ada", false, NOW);
    net.slots.get_mut(&sp.id).expect("slot").chat.state = Membership::Member;
    net.peer_bound("node-me");
    net.peer_ready("ticket-me");
    (net, sp, identity())
}

fn verified(node: &str, device: &str) -> Verified {
    Verified { node_id: node.to_string(), ticket: format!("ticket-{node}"), device: device.to_string() }
}

#[test]
fn the_peers_of_an_answer_are_read_and_what_is_no_peer_is_left_out() {
    let body = r#"{"peers":[
        {"node_id":"n1","ticket":"t1","device":"d1","sig":"s1","chat_only":true},
        {"node_id":"n2","ticket":"t2"},
        {"node_id":"","ticket":"t3"},
        {"ticket":"t4"},
        {"node_id":"n5"}
    ]}"#;
    let listed = parse_peers(body);
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0], Listed { node_id: "n1".into(), ticket: "t1".into(), device: Some("d1".into()), sig: Some("s1".into()), chat_only: true, recent: true });
    assert!(!listed[1].chat_only && listed[1].device.is_none(), "a device without the flag does not keep the chat only");
    assert!(parse_peers("not json").is_empty());
    assert!(parse_peers("{}").is_empty());
    assert!(parse_peers(r#"{"peers":"x"}"#).is_empty());
}

#[test]
fn an_answer_that_lists_thousands_of_devices_is_cut() {
    let entries: Vec<String> = (0..MAX_LISTED * 2).map(|i| format!(r#"{{"node_id":"n{i}","ticket":"t{i}"}}"#)).collect();
    let body = format!(r#"{{"peers":[{}]}}"#, entries.join(","));
    assert_eq!(parse_peers(&body).len(), MAX_LISTED);
}

#[test]
fn the_lower_node_id_dials_and_a_device_without_an_id_dials_nobody() {
    assert!(dials("aaa", "bbb"));
    assert!(!dials("bbb", "aaa"));
    assert!(!dials("aaa", "aaa"));
    assert!(!dials("", "aaa"));
}

#[test]
fn a_device_is_dialed_when_new_moved_or_silent_and_not_while_connected() {
    let peers = [verified("n2", "d2"), verified("n2", "d2"), verified("n3", "d3"), verified("n0", "d0")];
    let nobody = BTreeMap::new();
    let mut dialed = BTreeMap::new();
    let names = |plan: Vec<Verified>| plan.into_iter().map(|p| p.node_id).collect::<Vec<_>>();
    let plan = plan_dials("n1", &peers, &BTreeSet::new(), &dialed, &nobody, NOW);
    assert_eq!(names(plan), vec!["n2", "n3"], "once each, and not the lower one");
    let tried = |ticket: &str, tries| Dialed { ticket: ticket.to_string(), at: NOW, tries };
    dialed.insert(String::from("n2"), tried("ticket-n2", 0));
    dialed.insert(String::from("n3"), tried("old-ticket", 5));
    assert_eq!(names(plan_dials("n1", &peers, &BTreeSet::new(), &dialed, &nobody, NOW + 1)), vec!["n3"], "a new ticket is dialed at once");
    dialed.insert(String::from("n3"), tried("ticket-n3", 2));
    assert_eq!(names(plan_dials("n1", &peers, &BTreeSet::new(), &dialed, &nobody, NOW + REDIAL_MS)), vec!["n2"], "one that did not answer is dialed again");
    assert_eq!(names(plan_dials("n1", &peers, &BTreeSet::new(), &dialed, &nobody, NOW + 4 * REDIAL_MS)), vec!["n2", "n3"], "after a longer wait each time");
    let connected: BTreeSet<String> = ["n2", "n3"].iter().map(|s| s.to_string()).collect();
    assert!(plan_dials("n1", &peers, &connected, &dialed, &nobody, NOW + 4 * REDIAL_MS).is_empty());
}

#[test]
fn a_lower_device_that_does_not_dial_is_dialed_after_a_moment() {
    let mut links = Links::default();
    links.bound("n5");
    links.ready("t");
    links.next("r", NOW, true, false);
    links.listed("r", &[verified("n1", "d1")], NOW);
    links.look_again(NOW + LET_DIAL_MS - 1);
    assert!(links.take_dials().is_empty(), "it may be about to dial");
    links.look_again(NOW + LET_DIAL_MS);
    assert_eq!(links.take_dials().len(), 1, "it asks nobody who is new, so the one who came dials");
    links.look_again(NOW + LET_DIAL_MS + 1_000);
    assert!(links.take_dials().is_empty());
}

#[test]
fn the_host_of_an_address_is_found_with_a_port_a_path_or_a_user() {
    assert_eq!(host_of("https://meet.example"), "meet.example");
    assert_eq!(host_of("https://meet.example:8443/rooms?x=1"), "meet.example");
    assert_eq!(host_of("http://user:pw@127.0.0.1:3340/"), "127.0.0.1");
    assert_eq!(host_of("http://[::1]:3340/a"), "::1");
    assert_eq!(host_of("localhost:3000"), "localhost");
}

#[test]
fn a_meeting_service_on_this_computer_gets_no_relay_and_any_other_the_public_ones() {
    assert_eq!(relay_for(None, "http://127.0.0.1:3340"), Relay::Off);
    assert_eq!(relay_for(None, "http://localhost:3340"), Relay::Off);
    assert_eq!(relay_for(None, "http://[::1]:3340"), Relay::Off);
    assert_eq!(relay_for(None, "https://meet.azlin.io"), Relay::Default);
    assert_eq!(relay_for(Some("  "), "https://meet.azlin.io"), Relay::Default, "blank counts as unset");
    assert_eq!(relay_for(Some("OFF"), "https://meet.azlin.io"), Relay::Off);
    assert_eq!(relay_for(Some("1"), "http://127.0.0.1:3340"), Relay::Default);
    assert_eq!(relay_for(Some("https://relay.example"), "http://127.0.0.1"), Relay::Custom(String::from("https://relay.example")));
}

#[test]
fn a_profiles_plain_default_does_not_count_but_a_files_or_a_named_relay_does() {
    assert_eq!(shared_relay(Some("default"), true), None);
    assert_eq!(shared_relay(Some(" Default "), true), None);
    assert_eq!(shared_relay(Some("default"), false), Some("default"));
    assert_eq!(shared_relay(Some("https://relay.example"), true), Some("https://relay.example"));
    assert_eq!(shared_relay(None, false), None);
}

#[test]
fn nothing_is_announced_before_the_endpoint_is_ready_and_one_request_goes_out_at_a_time() {
    let mut links = Links::default();
    assert_eq!(links.next("r", NOW, true, false), None, "no endpoint");
    links.bound("node-me");
    assert_eq!(links.next("r", NOW, true, false), None, "no ticket yet");
    links.ready("ticket-me");
    assert_eq!(links.next("r", NOW, true, false), Some(Step::Announce));
    assert_eq!(links.next("r", NOW + 1, true, false), None, "the announcement is on its way");
    links.announced("r", true, NOW + 50);
    assert_eq!(links.next("r", NOW + 60, true, false), Some(Step::Poll), "who is there is read at once");
    assert_eq!(links.next("r", NOW + 61, true, false), None, "one at a time");
}

#[test]
fn the_rendezvous_is_read_every_three_seconds_open_every_fifteen_otherwise_and_every_thirty_when_all_are_connected() {
    let mut links = Links::default();
    links.bound("n");
    links.ready("t");
    assert_eq!(links.next("r", NOW, true, false), Some(Step::Announce));
    links.announced("r", true, NOW);
    assert_eq!(links.next("r", NOW, true, false), Some(Step::Poll));
    links.unread("r");
    assert_eq!(links.next("r", NOW + POLL_OPEN_MS - 1, true, false), None);
    assert_eq!(links.next("r", NOW + POLL_OPEN_MS, true, false), Some(Step::Poll));
    links.unread("r");
    // The same conversation, shown in the background.
    assert_eq!(links.next("r", NOW + POLL_OPEN_MS + POLL_IDLE_MS - 1, false, false), None);
    let idle = NOW + POLL_OPEN_MS + POLL_IDLE_MS;
    assert_eq!(links.next("r", idle, false, false), Some(Step::Poll));
    links.unread("r");
    // Every member connected: the announcement is kept fresh meanwhile, and the rendezvous waits for its slow time.
    for at in [idle + POLL_IDLE_MS, idle + LINKED_SYNC_MS - 1] {
        links.announced("r", true, at);
        assert_eq!(links.next("r", at, false, true), None, "every member is connected");
    }
    links.announced("r", true, idle + LINKED_SYNC_MS);
    assert_eq!(links.next("r", idle + LINKED_SYNC_MS, false, true), Some(Step::Poll));
}

#[test]
fn the_ticket_is_announced_again_after_twenty_seconds_and_a_failed_announcement_after_five() {
    let mut links = Links::default();
    links.bound("n");
    links.ready("t");
    assert_eq!(links.next("r", NOW, false, false), Some(Step::Announce));
    links.announced("r", false, NOW + 10);
    assert_eq!(links.next("r", NOW + 4_000, false, false), None, "not at once");
    assert_eq!(links.next("r", NOW + 10 + 5_000, false, false), Some(Step::Announce));
    links.announced("r", true, NOW + 6_000);
    assert_eq!(links.next("r", NOW + 6_000 + ANNOUNCE_EVERY_MS, false, false), Some(Step::Announce), "again, before the service forgets it");
}

#[test]
fn a_new_ticket_is_announced_at_once() {
    let mut links = Links::default();
    links.bound("n");
    links.ready("t1");
    links.next("r", NOW, true, false);
    links.announced("r", true, NOW);
    links.next("r", NOW, true, false);
    links.unread("r");
    links.ready("t2");
    assert_eq!(links.next("r", NOW + 1, true, false), Some(Step::Announce));
}

#[test]
fn a_connection_of_a_device_that_announced_itself_carries_its_conversation() {
    let mut links = Links::default();
    links.bound("n1");
    links.ready("t");
    links.next("room-a", NOW, true, false);
    links.listed("room-a", &[verified("n2", "d2"), verified("n1", "d1")], NOW);
    assert_eq!(links.connected(7, "n2", NOW), Arrived::Chat(String::from("room-a")));
    assert_eq!(links.count(), 1);
    assert_eq!(links.devices_of("room-a").into_iter().collect::<Vec<_>>(), vec!["d2"]);
    assert_eq!(links.connected(7, "n2", NOW), Arrived::Chat(String::from("room-a")), "once");
    assert_eq!(links.count(), 1);
}

#[test]
fn this_device_does_not_dial_the_higher_ones_and_never_itself() {
    let mut links = Links::default();
    links.bound("n5");
    links.ready("t");
    links.next("r", NOW, true, false);
    links.listed("r", &[verified("n1", "d1"), verified("n5", "d5"), verified("n9", "d9")], NOW);
    assert_eq!(links.take_dials(), vec![Dial { node_id: String::from("n9"), ticket: String::from("ticket-n9") }]);
    assert!(links.take_dials().is_empty(), "each dial once");
    links.listed("r", &[verified("n9", "d9")], NOW + 1_000);
    assert!(links.take_dials().is_empty(), "not again before the wait is over");
    links.listed("r", &[verified("n9", "d9")], NOW + REDIAL_MS);
    assert_eq!(links.take_dials().len(), 1);
}

#[test]
fn a_connection_that_comes_before_its_announcement_is_read_waits_and_then_joins_or_is_let_go() {
    let mut links = Links::default();
    links.bound("n1");
    links.ready("t");
    links.next("room-a", NOW, true, false);
    assert_eq!(links.connected(4, "n2", NOW), Arrived::Waiting);
    assert_eq!(links.connected(5, "n3", NOW), Arrived::Waiting);
    assert_eq!(links.count(), 0, "nothing goes to it until it is read");
    assert!(links.take_arrived().is_empty());
    links.listed("room-a", &[verified("n2", "d2")], NOW + 1_000);
    assert_eq!(links.count(), 1);
    assert_eq!(links.take_arrived(), vec![(String::from("n2"), String::from("room-a"))], "said once, when it is known");
    assert!(links.take_arrived().is_empty());
    assert_eq!(links.conns_of("room-a").next().map(|c| c.handle), Some(4));
    links.expire(NOW + PENDING_MS - 1);
    assert!(links.take_hangups().is_empty());
    links.expire(NOW + PENDING_MS);
    assert_eq!(links.take_hangups(), vec![5], "a stranger is let go after the wait");
}

#[test]
fn nobody_is_expected_while_no_conversation_is_kept_up_to_date_and_waiting_ones_are_few() {
    let mut links = Links::default();
    assert_eq!(links.connected(1, "n2", NOW), Arrived::Refused);
    links.bound("n1");
    links.ready("t");
    links.next("r", NOW, true, false);
    for handle in 0..MAX_PENDING as u64 {
        assert_eq!(links.connected(handle, &format!("x{handle}"), NOW), Arrived::Waiting);
    }
    assert_eq!(links.connected(99, "x-more", NOW), Arrived::Refused);
}

#[test]
fn at_the_limit_a_device_is_refused_once_and_told_once() {
    let mut links = Links::default();
    links.bound("n0");
    links.ready("t");
    links.next("r", NOW, true, false);
    let all: Vec<Verified> = (0..=MAX_PEER_CONNECTIONS).map(|i| verified(&format!("n{}", i + 1), &format!("d{}", i + 1))).collect();
    links.listed("r", &all, NOW);
    for (i, p) in all.iter().enumerate().take(MAX_PEER_CONNECTIONS) {
        assert_eq!(links.connected(i as u64 + 1, &p.node_id, NOW), Arrived::Chat(String::from("r")));
    }
    let last = &all[MAX_PEER_CONNECTIONS];
    assert_eq!(links.connected(1_000, &last.node_id, NOW), Arrived::Refused);
    assert!(links.take_capped());
    assert!(!links.take_capped(), "told once");
    assert_eq!(links.count(), MAX_PEER_CONNECTIONS);
}

#[test]
fn a_connection_that_goes_is_dialed_again_when_its_device_is_still_listed() {
    let mut links = Links::default();
    links.bound("n1");
    links.ready("t");
    links.next("r", NOW, true, false);
    links.listed("r", &[verified("n2", "d2")], NOW);
    assert_eq!(links.take_dials().len(), 1);
    assert_eq!(links.connected(3, "n2", NOW + 10), Arrived::Chat(String::from("r")));
    assert_eq!(links.disconnected(3).map(|c| c.room), Some(String::from("r")));
    assert_eq!(links.disconnected(3), None);
    links.listed("r", &[verified("n2", "d2")], NOW + 20);
    assert_eq!(links.take_dials().len(), 1, "the next read dials it again");
}

#[test]
fn a_device_that_is_no_longer_listed_is_not_expected_and_a_connected_one_stays() {
    let mut links = Links::default();
    links.bound("n1");
    links.ready("t");
    links.next("a", NOW, true, false);
    links.next("b", NOW, true, false);
    links.listed("a", &[verified("n2", "d2"), verified("n3", "d3")], NOW);
    links.listed("b", &[verified("n3", "d3")], NOW);
    links.connected(1, "n2", NOW);
    links.listed("a", &[], NOW + 1);
    assert_eq!(links.devices_of("a").into_iter().collect::<Vec<_>>(), vec!["d2"], "the service forgot it, the connection is there");
    assert_eq!(links.connected(2, "n3", NOW + 2), Arrived::Chat(String::from("b")), "still listed for b, and only for b");
    assert_eq!(links.devices_of("a").len(), 1);
    links.listed("b", &[], NOW + 3);
    assert_eq!(links.devices_of("b").into_iter().collect::<Vec<_>>(), vec!["d3"], "connected is connected, whatever the service lists");
}

#[test]
fn the_connection_of_a_device_that_is_no_member_no_longer_carries_the_conversation() {
    let mut links = Links::default();
    links.bound("n1");
    links.ready("t");
    for room in ["a", "b"] {
        links.next(room, NOW, true, false);
        links.listed(room, &[verified("n2", "d2"), verified("n3", "d3")], NOW);
    }
    links.connected(1, "n2", NOW);
    links.connected(2, "n3", NOW);
    links.only_members("a", &BTreeSet::from(["d1", "d2"]));
    assert_eq!(links.devices_of("a").into_iter().collect::<Vec<_>>(), vec!["d2"]);
    assert!(links.take_hangups().is_empty(), "it still carries b");
    links.only_members("b", &BTreeSet::from(["d1", "d2"]));
    assert_eq!(links.take_hangups(), vec![2]);
    assert_eq!(links.connected(3, "n3", NOW), Arrived::Waiting, "not expected before a member signs for it again");
}

#[test]
fn a_conversation_let_go_ends_its_connections_and_nobody_connects_for_it() {
    let mut links = Links::default();
    links.bound("n1");
    links.ready("t");
    links.next("a", NOW, true, false);
    links.next("b", NOW, true, false);
    links.listed("a", &[verified("n2", "d2")], NOW);
    links.listed("b", &[verified("n3", "d3")], NOW);
    links.connected(1, "n2", NOW);
    links.connected(2, "n3", NOW);
    links.forget("a");
    assert_eq!(links.take_hangups(), vec![1]);
    assert_eq!(links.count(), 1);
    assert_eq!(links.connected(9, "n2", NOW), Arrived::Waiting, "no longer known for a");
}

#[test]
fn the_announcement_is_signed_chat_only_and_names_this_endpoint() {
    let (mut net, sp, me) = member_net();
    let jobs = net.peer_jobs(&me, NOW, Some(&sp.id));
    assert_eq!(jobs.len(), 1);
    let job = &jobs[0];
    assert_eq!((job.method, job.what.clone()), ("POST", What::Announce));
    assert_eq!(job.url, format!("{SERVER}/rooms/{}/peers", sp.id));
    assert_eq!(job.headers.len(), 3, "device, time, signature of the request");
    let body: serde_json::Value = serde_json::from_slice(&job.body).expect("json");
    assert_eq!(body["chat_only"], serde_json::json!(true));
    assert_eq!(body["node_id"], serde_json::json!("node-me"));
    assert_eq!(body["ticket"], serde_json::json!("ticket-me"));
    assert_eq!(body["device"], serde_json::json!(me.device()));
    let sig = body["sig"].as_str().expect("sig");
    assert!(
        crypto::verify_member(me.device(), me.sig_pk(), sig, &strong::peer_input(&sp.id, "node-me", "ticket-me")),
        "a member of version 2 signs it with its signature set, as a call's is"
    );
    assert!(net.peer_jobs(&me, NOW + 1, Some(&sp.id)).is_empty(), "one at a time");
}

#[test]
fn a_member_of_version_1_signs_the_announcement_bare() {
    let (mut net, sp, _) = member_net();
    let me = Identity::from_seed([7u8; 32]);
    assert!(!me.is_v2());
    let jobs = net.peer_jobs(&me, NOW, Some(&sp.id));
    let body: serde_json::Value = serde_json::from_slice(&jobs[0].body).expect("json");
    let sig = body["sig"].as_str().expect("sig");
    assert!(crypto::verify(me.device(), sig, &crypto::peer_input(&sp.id, "node-me", "ticket-me")), "the bare Ed25519 signature of version 1");
}

#[test]
fn after_the_announcement_the_rendezvous_is_read_without_the_own_node() {
    let (mut net, sp, me) = member_net();
    let jobs = net.peer_jobs(&me, NOW, None);
    net.answer(&me, &sp.id, &jobs[0].what, Some(201), "{}", NOW + 20);
    let next = net.peer_jobs(&me, NOW + 30, None);
    assert_eq!(next.len(), 1);
    assert_eq!((next[0].method, next[0].what.clone()), ("GET", What::Peers));
    assert_eq!(next[0].url, format!("{SERVER}/rooms/{}/peers?except=node-me", sp.id));
    assert!(next[0].headers.is_empty() && next[0].body.is_empty());
}

#[test]
fn a_conversation_that_is_not_joined_or_not_registered_is_not_announced() {
    let me = identity();
    let mut net = Net::new(SERVER);
    let joining = space();
    net.track(&joining, "Ada", false, NOW);
    let made = space();
    net.track(&made, "Ada", true, NOW);
    net.slots.get_mut(&made.id).expect("slot").chat.state = Membership::Member;
    net.peer_bound("node-me");
    net.peer_ready("ticket-me");
    let jobs = net.peer_jobs(&me, NOW, None);
    assert!(jobs.is_empty(), "joining: the others would not accept the signature; made here: the service does not know the room yet");
}

#[test]
fn a_device_that_no_member_signed_is_not_connected_to() {
    let (mut net, sp, me) = member_net();
    let jobs = net.peer_jobs(&me, NOW, None);
    net.answer(&me, &sp.id, &jobs[0].what, Some(200), "{}", NOW + 1);
    let body = r#"{"peers":[{"node_id":"node-zz","ticket":"t","device":"d","sig":"s","chat_only":true}]}"#;
    net.answer(&me, &sp.id, &What::Peers, Some(200), body, NOW + 2);
    assert!(net.take_dials().is_empty());
    assert_eq!(net.peer_connected(5, "node-zz", NOW + 3), Arrived::Waiting, "it stays out until a member signs for it");
    assert_eq!(net.peer_count(), 0);
}

#[test]
fn an_answer_that_failed_or_that_is_for_a_conversation_let_go_changes_nothing() {
    let (mut net, sp, me) = member_net();
    let jobs = net.peer_jobs(&me, NOW, None);
    net.answer(&me, &sp.id, &jobs[0].what, Some(201), "{}", NOW + 1);
    let poll = net.peer_jobs(&me, NOW + 2, None);
    net.answer(&me, &sp.id, &poll[0].what, Some(500), "", NOW + 3);
    assert!(net.take_dials().is_empty());
    assert!(net.peer_jobs(&me, NOW + 4, None).is_empty(), "the next read waits its time");
    net.answer(&me, "gone", &What::Peers, Some(200), "{}", NOW + 5);
    assert_eq!(net.peer_count(), 0);
}

/// A net with a connection for the conversation, as a read that listed `n2` and its connection leave it.
fn linked_net() -> (Net, Space, Identity) {
    let (mut net, sp, me) = member_net();
    net.links.next(&sp.id, NOW, true, false);
    net.links.listed(&sp.id, &[verified("node-z1", "dev-1"), verified("node-z2", "dev-2")], NOW);
    assert_eq!(net.peer_connected(1, "node-z1", NOW), Arrived::Chat(sp.id.clone()));
    assert_eq!(net.peer_connected(2, "node-z2", NOW), Arrived::Chat(sp.id.clone()));
    (net, sp, me)
}

#[test]
fn a_device_new_to_a_conversation_is_told_what_this_one_holds_once() {
    let (mut net, sp, me) = linked_net();
    // Who this device is goes first, then what it holds.
    let said = net.peer_flush(&me);
    assert!(said[..2].iter().all(|o| Hello::decode(&o.bytes).is_some()));
    let out: Vec<Out> = said.into_iter().filter(|o| Hello::decode(&o.bytes).is_none()).collect();
    assert_eq!(out.iter().map(|o| o.handle).collect::<Vec<_>>(), vec![1, 2]);
    let have = ChatHave::decode(&out[0].bytes).expect("a list of what is held");
    assert_eq!(have.room, sp.id);
    assert!(net.peer_flush(&me).is_empty(), "not again");
    assert_eq!(net.peer_devices(&sp.id), vec!["dev-1", "dev-2"]);
}

/// A record of `room` written by `author`, signed, that no key of this device opens.
fn record_of(room: &str, author: &Identity, id: &str) -> ChatRecord {
    let (key_id, body) = (String::from("k1"), String::from("sealed-body"));
    let sig = author.sign(&crypto::message_input(room, id, &key_id, &body));
    ChatRecord { room: room.to_string(), id: id.to_string(), sender: author.device().to_string(), key_id, body, sig, handed: Handed::New }
}

#[test]
fn a_record_that_was_new_is_passed_on_to_the_other_devices_and_not_back() {
    let (mut net, sp, me) = linked_net();
    let author = identity();
    let record = record_of(&sp.id, &author, "m1");
    let incoming = net.peer_message(&me, 1, &record.encode());
    assert_eq!(incoming.out.iter().map(|o| o.handle).collect::<Vec<_>>(), vec![2], "to the other one, not back to where it came from");
    assert_eq!(ChatRecord::decode(&incoming.out[0].bytes), Some(record.clone()));
    assert_eq!(incoming.took, 1, "the record was taken in, though no key opens it yet");
    let again = net.peer_message(&me, 2, &record.encode());
    assert!(again.out.is_empty(), "a record already known is not passed on a second time");
    assert_eq!(again.took, 0, "and not taken a second time");
}

#[test]
fn what_a_connection_has_no_business_sending_is_not_taken() {
    let (mut net, sp, me) = linked_net();
    let author = identity();
    assert!(net.peer_message(&me, 77, &record_of(&sp.id, &author, "m1").encode()).out.is_empty(), "a handle that carries no conversation");
    assert!(net.peer_message(&me, 1, &record_of("another-room", &author, "m2").encode()).out.is_empty(), "a record of another conversation");
    let mut forged = record_of(&sp.id, &author, "m3");
    forged.sig = String::from("forged");
    assert!(net.peer_message(&me, 1, &forged.encode()).out.is_empty(), "a signature that does not hold");
    assert!(net.peer_message(&me, 1, b"nonsense").out.is_empty());
    assert!(net.peer_message(&me, 1, &[]).out.is_empty());
    let other_have = ChatHave { room: String::from("another-room"), ids: Vec::new(), since_ts: 0 };
    assert!(net.peer_message(&me, 1, &other_have.encode()).out.is_empty(), "a list for another conversation");
}

#[test]
fn leaving_takes_the_ticket_off_the_rendezvous_and_ends_the_connections() {
    let (mut net, sp, me) = linked_net();
    net.links.announced(&sp.id, true, NOW + 1);
    net.leave(&sp.id, NOW + 2);
    assert_eq!(net.peer_count(), 0);
    assert_eq!(net.take_hangups(), vec![1, 2]);
    let jobs = net.peer_jobs(&me, NOW + 3, None);
    let leave = jobs.iter().find(|j| j.what == What::Unannounce).expect("the ticket leaves");
    assert_eq!(leave.method, "DELETE");
    assert_eq!(leave.url, format!("{SERVER}/rooms/{}/peers/node-me", sp.id));
    assert_eq!(leave.headers.len(), 3, "signed");
}

#[test]
fn a_conversation_never_announced_has_nothing_to_take_off() {
    let (mut net, sp, me) = member_net();
    net.leave(&sp.id, NOW);
    assert!(net.peer_jobs(&me, NOW + 1, None).iter().all(|j| j.what != What::Unannounce));
}

#[test]
fn a_conversation_let_go_for_a_new_one_loses_its_connections() {
    let mut net = Net::new(SERVER);
    net.peer_bound("node-me");
    net.peer_ready("t");
    let spaces: Vec<Space> = (0..MAX_LIVE_ROOMS + 1).map(|_| space()).collect();
    for (i, sp) in spaces.iter().take(MAX_LIVE_ROOMS).enumerate() {
        net.track(sp, "Ada", false, NOW + i as u64);
    }
    net.links.next(&spaces[0].id, NOW, true, false);
    net.links.listed(&spaces[0].id, &[verified("node-z1", "dev-1")], NOW);
    assert_eq!(net.peer_connected(1, "node-z1", NOW), Arrived::Chat(spaces[0].id.clone()));
    net.track(&spaces[MAX_LIVE_ROOMS], "Ada", false, NOW + 1_000);
    assert_eq!(net.peer_count(), 0, "the least touched conversation is let go, and its connection with it");
    assert_eq!(net.take_hangups(), vec![1]);
}

#[test]
fn two_people_with_two_channels_have_one_connection_that_carries_both() {
    let mut links = Links::default();
    links.bound("n1");
    links.ready("t");
    links.next("a", NOW, true, false);
    links.next("b", NOW, false, false);
    links.listed("a", &[verified("n2", "d2")], NOW);
    assert_eq!(links.take_dials().len(), 1);
    assert_eq!(links.connected(1, "n2", NOW), Arrived::Chat(String::from("a")));
    links.listed("b", &[verified("n2", "d2")], NOW + 5);
    assert!(links.take_dials().is_empty(), "the connection that is there is used");
    assert_eq!(links.count(), 1, "one connection");
    assert_eq!(links.devices_of("b").into_iter().collect::<Vec<_>>(), vec!["d2"]);
    links.forget("a");
    assert!(links.take_hangups().is_empty(), "it still carries b");
    assert!(links.devices_of("a").is_empty());
    links.forget("b");
    assert_eq!(links.take_hangups(), vec![1]);
    assert_eq!(links.count(), 0);
}

#[test]
fn a_connection_is_heard_only_in_the_conversations_a_member_signed_for_it() {
    let (mut net, sp, me) = linked_net();
    let other = space();
    net.track(&other, "Ada", false, NOW);
    let author = identity();
    let record = record_of(&other.id, &author, "m1");
    let refused = net.peer_message(&me, 1, &record.encode());
    assert_eq!((refused.took, refused.out.len()), (0, 0), "node-z1 did not announce itself for this one");
    assert_eq!(net.peer_message(&me, 1, &super::super::typing_bytes(&other.id)).typing, None);
    net.links.next(&other.id, NOW, true, false);
    net.links.listed(&other.id, &[verified("node-z1", "dev-1")], NOW + 1);
    assert_eq!(net.peer_message(&me, 1, &record.encode()).took, 1, "now it did");
    assert_eq!(net.peer_message(&me, 1, &super::super::typing_bytes(&other.id)).typing, Some((other.id.clone(), String::from("dev-1"))));
    assert_eq!(net.peer_message(&me, 2, &super::super::typing_bytes(&other.id)).typing, None, "node-z2 still did not");
    assert_eq!(net.typing_out(&sp.id).len(), 2);
    assert_eq!(net.typing_out(&other.id).len(), 1);
}

#[test]
fn a_list_that_came_too_early_is_sent_once_more() {
    let (mut net, sp, me) = linked_net();
    net.peer_flush(&me);
    let have = ChatHave { room: sp.id.clone(), ids: vec![String::from("only-there")], since_ts: 0 };
    net.peer_message(&me, 1, &have.encode());
    let again = net.peer_flush(&me);
    assert_eq!(again.iter().map(|o| o.handle).collect::<Vec<_>>(), vec![1], "to the device that holds more");
    net.peer_message(&me, 1, &have.encode());
    assert!(net.peer_flush(&me).is_empty(), "once: a record nobody can send does not make the two talk for ever");
}

#[test]
fn a_person_is_here_while_connected_and_for_a_while_after_being_listed() {
    let (net, _, _) = linked_net();
    let here = net.present(NOW + 10);
    assert!(here.contains("dev-1") && here.contains("dev-2"));
    let mut links = Links::default();
    links.bound("n1");
    links.ready("t");
    links.next("r", NOW, true, false);
    links.listed("r", &[verified("n2", "d2"), verified("n3", "d3")], NOW);
    links.set_recent("r", BTreeSet::from([String::from("d2")]));
    assert_eq!(links.present(NOW + 100, 200), BTreeSet::from([String::from("d2")]), "d3 is listed, and did nothing for a while");
    assert!(links.present(NOW + 200, 200).is_empty());
}
