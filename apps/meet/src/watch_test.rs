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
