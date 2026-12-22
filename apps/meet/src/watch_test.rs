//! When AzMeet asks the service, for what, and what it says about a message before it is on the disk.

use super::*;

const SERVER: &str = "http://meet.test";
const NOW: u64 = 1_790_000_000_000;

fn peer(node: &str, chat_only: bool) -> PeerRecord {
    PeerRecord { node_id: node.to_string(), ticket: format!("ticket-{node}"), name: String::from("P"), device: Some(format!("device-{node}")), sig: None, chat_only }
}

/// Ada, a member of three rooms on one service, with an endpoint.
fn state() -> MeetState {
    let mut s = MeetState::new("Ada", make_kit());
    s.identity = Some(crypto::Identity::from_seed([7u8; 32]));
    let mut room = RoomSession::new(SERVER.to_string(), rooms::Relay::Default);
    (room.node_id, room.ticket) = (String::from("node-m"), String::from("ticket-m"));
    s.room = Some(room);
    for id in ["room-a", "room-b", "room-c"] {
        let mut chat = chatroom::ChatRoom::new(SERVER, id, "", chatroom::RoomKind::Meeting, None, "Ada");
        chat.state = chatroom::Membership::Member;
        s.chats.insert(id.to_string(), chat);
    }
    s
}

fn call(s: &mut MeetState, id: &str) {
    if let Some(room) = s.room.as_mut() {
        room.stage = Stage::InRoom;
        room.room_id = id.to_string();
    }
}

fn body(job: &HttpJob) -> serde_json::Value {
    serde_json::from_slice(&job.body).unwrap()
}

/// Nothing is new: the service's answer to the request on its way.
fn nothing_new(s: &mut MeetState, job: &HttpJob, now: u64) {
    let (server, id) = job.watch.clone().unwrap();
    let text = serde_json::json!({ "now": now, "rooms": [], "refused": {}, "more": false }).to_string();
    let answer = s.watch.services.get_mut(&server).unwrap().on_answer(id, Some(200), &text, now);
    assert!(!answer.rooms.is_empty(), "it was the request on its way");
}

#[test]
fn one_request_names_every_room_and_lists_the_endpoint_only_in_the_call() {
    let mut s = state();
    call(&mut s, "room-b");
    let jobs = jobs_at(&mut s, true, NOW);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].url, format!("{SERVER}/sync"));
    assert_eq!(jobs[0].headers.len(), 3, "signed, because it lists the endpoint");
    let asked = body(&jobs[0]);
    let rooms = asked["rooms"].as_array().unwrap();
    let names: Vec<&str> = rooms.iter().map(|r| r["room"].as_str().unwrap()).collect();
    assert_eq!(names, ["room-b", "room-a", "room-c"], "the call's first");
    assert!(rooms[0]["announce"].is_string() && rooms[0]["chat_only"] == false);
    assert!(rooms[1].get("announce").is_none());
    assert_eq!(asked["stay"], 0, "an app that crashes in a call is off its list soon");
    assert!(jobs[0].timeout_secs > asked["wait"].as_u64().unwrap());
    assert!(jobs_at(&mut s, true, NOW + 2_000).is_empty(), "the service holds it");
    assert!(chat_jobs(&mut s).is_empty(), "no room asks for itself");
}

#[test]
fn an_hour_in_a_call_takes_few_requests() {
    let mut s = state();
    call(&mut s, "room-a");
    let mut sent = 0;
    let mut held: Option<(HttpJob, u64)> = None;
    for now in (NOW..NOW + 3_600_000).step_by(250) {
        if held.as_ref().is_some_and(|(_, until)| now >= *until) {
            let (job, _) = held.take().unwrap();
            nothing_new(&mut s, &job, now);
        }
        for job in jobs_at(&mut s, true, now) {
            sent += 1;
            let wait = body(&job)["wait"].as_u64().unwrap();
            held = Some((job, now + wait * 1000));
        }
    }
    println!("DAY an hour in a call: {sent} requests");
    assert!(sent <= 25, "{sent}");
}

#[test]
fn a_service_without_the_request_is_asked_room_by_room() {
    let mut s = state();
    let job = jobs_at(&mut s, true, wall_ms()).remove(0);
    let (server, id) = job.watch.clone().unwrap();
    assert!(s.watch.covers(SERVER, wall_ms()));
    let _ = s.watch.services.get_mut(&server).unwrap().on_answer(id, Some(404), "{}", wall_ms());
    assert!(!s.watch.covers(SERVER, wall_ms()));
    assert_eq!(chat_jobs(&mut s).len(), 3);
}

#[test]
fn the_service_is_asked_twice_at_most_for_a_connection_nobody_announced() {
    let mut w = RoomsWatch::default();
    let asks: Vec<bool> = (0..10).map(|i| w.ask_for(&[5], NOW + i * 3_000)).collect();
    assert_eq!(asks.iter().filter(|a| **a).count(), 2, "{asks:?}");
    assert!(w.ask_for(&[5, 6], NOW + 60_000), "a new one");
}

#[test]
fn a_record_is_confirmed_only_once_the_file_that_holds_it_is_written() {
    let mut kept = Kept::default();
    let (done, first) = kept.write(4);
    assert!(kept.owe("ben", "m5"));
    assert!(!kept.owe("ben", "m5"), "the same record again changes nothing");
    done.fetch_max(first, Ordering::AcqRel);
    assert_eq!(kept.settled(), (Some(4), BTreeMap::new()), "that file was written before the record came");
    let (done, second) = kept.write(5);
    assert_eq!(kept.settled(), (None, BTreeMap::new()), "on its way to the disk");
    done.fetch_max(second, Ordering::AcqRel);
    assert_eq!(kept.settled(), (Some(5), BTreeMap::from([(String::from("ben"), vec![String::from("m5")])])));
    assert_eq!(kept.settled(), (None, BTreeMap::new()), "said once");
}

#[test]
fn a_device_counts_as_connected_once_its_announcement_was_read() {
    let mut s = state();
    call(&mut s, "room-a");
    s.remotes.push(Remote::new(3, String::from("node-b")));
    assert!(linked(&s, "room-a").is_empty(), "nobody knows whose endpoint it is");
    s.watch.know("room-b", &[peer("node-b", false)]);
    assert!(linked(&s, "room-a").is_empty(), "what it signed in another room says nothing here");
    s.watch.know("room-a", &[peer("node-b", false)]);
    assert_eq!(linked(&s, "room-a"), BTreeSet::from([String::from("device-node-b")]));
    assert!(linked(&s, "room-b").is_empty(), "a call's connection carries the call's room");
    assert_eq!(device_of(&s, "room-b", 3), None);
    assert_eq!(device_of(&s, "room-a", 3), Some(String::from("device-node-b")));
}

#[test]
fn who_comes_dials_the_others_and_dials_less_often_whoever_does_not_answer() {
    let mut dials = LateDials::default();
    let listed = [peer("node-a", true), peer("node-z", true), peer("node-m", true)];
    let nobody = BTreeSet::new();
    let names = |plan: Vec<PeerRecord>| plan.into_iter().map(|p| p.node_id).collect::<Vec<_>>();
    assert_eq!(names(dials.plan("node-m", &listed, &nobody)), ["node-z"], "the lower id dials at once");
    assert!(dials.plan("node-m", &listed, &nobody).is_empty());
    assert_eq!(names(dials.plan("node-m", &listed, &nobody)), ["node-a"], "the other side had its time");
    let later: usize = (0..200).map(|_| dials.plan("node-m", &listed, &nobody).len()).sum();
    assert!((6..=14).contains(&later), "{later}");
    let connected = BTreeSet::from([String::from("node-a"), String::from("node-z")]);
    assert!((0..50).all(|_| dials.plan("node-m", &listed, &connected).is_empty()));
}

#[test]
fn the_list_says_who_asked_a_moment_ago() {
    let text = serde_json::json!({ "peers": [{ "device": "d1", "recent": true }, { "device": "d2", "recent": false }, { "device": "d3" }] }).to_string();
    assert_eq!(recent_devices(&text), BTreeSet::from([String::from("d1")]));
    assert!(recent_devices("nonsense").is_empty());
}

/// Ada sits in a call with Ben, whose device id is lower and who says that he asks.
#[test]
fn in_a_call_with_somebody_who_asks_this_side_does_not() {
    let mut s = state();
    call(&mut s, "room-a");
    let me = s.identity.as_ref().unwrap().device().to_string();
    let mut room = chatroom::ChatRoom::sample("room-a", "", chatroom::RoomKind::Meeting, &me, &[(me.as_str(), "Ada"), ("0", "Ben")], &[], 0);
    room.server = SERVER.to_string();
    s.chats.insert(String::from("room-a"), room);
    s.remotes.push(Remote::new(3, String::from("node-b")));
    let ben = String::from("0");
    s.watch.know("room-a", &[PeerRecord { device: Some(ben), ..peer("node-b", false) }]);
    let job = jobs_at(&mut s, true, NOW).remove(0);
    assert_eq!(body(&job)["wait"], 240, "nobody has said a word yet");
    nothing_new(&mut s, &job, NOW + 1_000);
    s.watch.duty.answered("room-a", &Read { sent_at: NOW, whole: true, rev: Some(1), here: "" }, NOW + 1_000);
    let word = Word { room: String::from("room-a"), host: String::from("meet.test"), covers: 3, rev: 1, ..Word::default() };
    s.watch.duty.heard("0", word.clone(), NOW + 1_000);
    assert!(jobs_at(&mut s, true, NOW + 3_000).is_empty(), "Ben asks");
    assert!(!duty_out(&mut s, NOW + 3_000).is_empty(), "and hears how this side stands");
    // He hears of a knock: this side looks for itself.
    s.watch.duty.heard("0", Word { rev: 2, ..word.clone() }, NOW + 4_000);
    let look = jobs_at(&mut s, true, NOW + 4_000).remove(0);
    assert_eq!((body(&look)["wait"].as_u64(), body(&look)["stay"].as_u64()), (Some(0), Some(2700)));
    nothing_new(&mut s, &look, NOW + 5_000);
    assert_eq!(body(&look)["wait"], 0, "a look is answered at once");
    // His connection ends: this side asks.
    s.remotes.clear();
    assert_eq!(body(&jobs_at(&mut s, true, NOW + 6_000).remove(0))["wait"], 240);
    // A word over a connection that does not carry the room is not heard.
    on_words(&mut s, 77, vec![Word { rev: 9, ..word }]);
    assert!(s.watch.duty.word("room-a", NOW).is_some_and(|w| w.rev == 1));
}

/// The waiting room of somebody the service gives no tickets: it says who is there all the same, each person once.
#[test]
fn somebody_without_a_ticket_is_shown_in_the_waiting_room_and_not_dialed() {
    let members = [("me", "Ada"), ("d-ben", "Ben"), ("d-cleo", "Cleo")];
    let chat = chatroom::ChatRoom::sample("room-a", "", chatroom::RoomKind::Meeting, "me", &members, &[], 0);
    let ben = PeerRecord { device: Some(String::from("d-ben")), name: String::from("Ben"), ..peer("node-b", false) };
    let viewer = PeerRecord { device: Some(String::from("d-dora")), name: String::from("Dora"), ..peer("node-d", true) };
    let shown = ["d-cleo", "d-ben", "me", "d-stranger"].map(String::from);
    assert_eq!(names_in_call(Some(&chat), &[ben, viewer], &shown, "me"), ["Ben", "Cleo"]);
    assert!(names_in_call(None, &[], &shown, "me").is_empty(), "nobody can say who that is");
    let text = r#"{"peers":[{"name":"Guest","device":"d-cleo","chat_only":false},{"node_id":"n","ticket":"t","device":"d-ben","chat_only":false}]}"#;
    let json = Json::parse(AzString::from(text)).into_result().expect("json");
    assert_eq!(devices_without_ticket(&json), ["d-cleo"]);
    assert_eq!(peers_from(&json).iter().map(|p| p.node_id.as_str()).collect::<Vec<_>>(), ["n"], "only one of them can be dialed");
}

/// The word AzChat puts in a link.
const WORD: &str = "0123456789abcdef01234567";

/// `s` with the words of a link that was opened for `room`.
fn opened_for(s: &mut MeetState, room: &str, entry: rooms::LinkEntry) {
    s.room.as_mut().unwrap().entry = Some((room.to_string(), entry));
}

/// AzChat names the people in a voice channel by the word its link gave them.
#[test]
fn the_word_of_the_link_is_announced_in_its_call_and_nowhere_else() {
    let word = || rooms::LinkEntry { alias: String::from(WORD), ..rooms::LinkEntry::default() };
    let named = |s: &mut MeetState| -> Vec<serde_json::Value> {
        let jobs = jobs_at(s, true, NOW);
        let rooms = body(&jobs[0])["rooms"].as_array().cloned().unwrap_or_default();
        rooms.iter().filter(|room| room.to_string().contains(WORD)).map(|room| room["room"].clone()).collect()
    };
    let mut s = state();
    call(&mut s, "room-b");
    opened_for(&mut s, "room-b", word());
    assert_eq!(named(&mut s), vec![serde_json::json!("room-b")]);
    // the link was for another room: the call the person is in now does not get its word, in neither way of announcing
    let mut s = state();
    call(&mut s, "room-b");
    opened_for(&mut s, "room-a", word());
    assert!(named(&mut s).is_empty());
    let me = crypto::Identity::from_seed([7u8; 32]);
    let name = |s: &MeetState| body(&HttpJob::announce(s.room.as_ref().unwrap(), &me, NOW))["name"].clone();
    assert_eq!(name(&s), "");
    opened_for(&mut s, "room-b", word());
    assert_eq!(name(&s), WORD);
}

/// Any page can hold a link: its words switch the sound off for that meeting, and the next one has it again.
#[test]
fn the_sound_a_link_switched_off_is_back_in_the_next_meeting() {
    let off = || rooms::LinkEntry { sound: Some(false), ..rooms::LinkEntry::default() };
    let mut s = state();
    opened_for(&mut s, "room-a", off());
    apply_join_defaults(&mut s, "room-a");
    assert!(s.deafened);
    apply_join_defaults(&mut s, "room-b");
    assert!(!s.deafened, "the words are for room-a");
    // a direct call has no link
    s.room.as_mut().unwrap().direct = true;
    apply_join_defaults(&mut s, "");
    assert!(!s.deafened);
    s.room.as_mut().unwrap().direct = false;
    // the person's own choice stays
    s.deafened = true;
    apply_join_defaults(&mut s, "room-a");
    apply_join_defaults(&mut s, "room-b");
    assert!(s.deafened);
}

#[test]
fn a_link_replaces_the_words_of_the_one_before_and_a_code_has_none() {
    let mut s = state();
    let room = s.room.as_mut().unwrap();
    let id = "a2h859hyqkfaa11nhzxfh3gd7f";
    room.keep_entry(&rooms::read_room_link(&format!("azlin://meet/{id}?as={WORD}&mic=off")).unwrap());
    assert_eq!((room.entry_for(id).alias.as_str(), room.entry_for(id).microphone), (WORD, Some(false)));
    assert_eq!(room.entry_for("another"), rooms::LinkEntry::default());
    room.keep_entry(&rooms::read_room_link(&format!("azlin://meet/{id}")).unwrap());
    assert_eq!(room.entry_for(id), rooms::LinkEntry::default());
}

/// Ada has the room on the screen and is alone in it, as far as she knows. Ben joined a moment ago and connects to her.
#[test]
fn a_stranger_who_connects_is_asked_for_and_stays_when_the_service_knows_him() {
    let mut s = state();
    s.open_room = Some(String::from("room-a"));
    chat_link::open(&mut s, "room-a");
    let first = jobs_at(&mut s, true, NOW).remove(0);
    nothing_new(&mut s, &first, NOW + 100);
    peer_connected(&mut s, 5, String::from("node-ben"));
    let look = jobs_at(&mut s, true, NOW + 2_000).remove(0);
    assert_eq!(body(&look)["wait"], 0, "the service is asked at once who that is");
    nothing_new(&mut s, &look, NOW + 2_100);
    assert!(s.chat_conns.is_empty(), "nothing goes to him before that");
    // What `look_at` does with the answer that lists him.
    chat_link::view_peers(&mut s, &[peer("node-ben", true)]);
    assert_eq!(s.chat_conns.iter().map(|c| (c.handle, c.room.as_str())).collect::<Vec<_>>(), [(5, "room-a")]);
    // He never says the hello of a direct call: his connection stays all the same.
    s.direct.knocks.iter_mut().for_each(|k| k.since_ms = 0);
    s.clock = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(60)).unwrap_or(s.clock);
    direct_call::tick(&mut s);
    assert!(s.direct.knocks.is_empty() && s.chat_conns.len() == 1);
    // His next connection is the chat's at once, and no call.
    peer_connected(&mut s, 6, String::from("node-ben"));
    assert!(s.direct.knocks.is_empty() && s.chat_conns.len() == 2);
}

#[test]
fn a_stranger_nobody_knows_goes_and_one_who_calls_is_no_chat() {
    let mut s = state();
    s.open_room = Some(String::from("room-a"));
    chat_link::open(&mut s, "room-a");
    peer_connected(&mut s, 7, String::from("node-x"));
    assert!(s.chat_pending.len() == 1 && s.direct.knocks.len() == 1, "a member or a caller");
    s.direct.knocks.iter_mut().for_each(|k| k.since_ms = 0);
    s.clock = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(60)).unwrap_or(s.clock);
    direct_call::tick(&mut s);
    assert!(s.chat_pending.is_empty() && s.direct.knocks.is_empty() && s.chat_conns.is_empty());
    // Somebody of the room calls directly: that connection is the call's.
    chat_link::view_peers(&mut s, &[peer("node-ben", true)]);
    peer_connected(&mut s, 8, String::from("node-ben"));
    assert_eq!(s.chat_conns.len(), 1);
    direct_call::on_message(&mut s, 8, direct::DirectMsg::Hello { name: String::from("Ben"), ticket: String::from("t"), safety: direct::SAFETY_V2 });
    assert!(s.chat_conns.is_empty());
}
