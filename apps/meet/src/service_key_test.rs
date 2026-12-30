//! A new room key as a request of the service thread (CRYPTO-43c): the job carries no body and
//! no signature, the thread that sends it seals the copies and signs for the body it made. Test
//! seeds only.

use super::*;

const NOW: u64 = 1_760_000_000_000;

fn identity(first: u8) -> crypto::Identity {
    let mut seed = [0u8; 32];
    seed[0] = first;
    seed[31] = 0x4d;
    crypto::Identity::from_seed_v2(seed).expect("an identity")
}

fn recipients(count: usize, keys: &[crypto::Identity]) -> Vec<chatroom::KeyRecipient> {
    (0..count)
        .map(|i| chatroom::KeyRecipient {
            device: format!("{:064x}", i + 1),
            kem: keys[i % keys.len()].kem().to_string(),
            dh: String::new(),
        })
        .collect()
}

fn room_of(me: &crypto::Identity) -> (chatroom::ChatRoom, chatroom::KeyJob) {
    let room = crypto::random_id().expect("a room id");
    let invite = crypto::Invite::generate(&room).expect("an invite");
    let secret = invite.secret().to_string();
    let chat = chatroom::ChatRoom::new("http://meet.test", &room, "", chatroom::RoomKind::Chat, Some(invite), "Ada");
    let keys = [identity(2), identity(3), identity(4)];
    let job = chatroom::KeyJob::new(&room, me, &secret, 1, recipients(100, &keys), format!("/rooms/{room}/keys"))
        .expect("a key job");
    (chat, job)
}

#[test]
fn a_key_job_is_a_request_without_body_or_signature_until_its_thread_makes_them() {
    let me = identity(1);
    let (chat, job) = room_of(&me);
    let path = job.path.clone();
    let what = job.what.clone();
    let queued = std::time::Instant::now();
    let http = HttpJob::chat_key(&chat, &me, job, NOW);
    let queued = queued.elapsed();
    assert_eq!(http.verb, Verb::Post);
    assert_eq!(http.url, format!("http://meet.test{path}"));
    assert!(http.body.is_empty() && http.headers.is_empty());
    assert!(http.build.is_some());
    assert_eq!(http.chat, Some((chat.room.clone(), what)));
    assert!(queued < std::time::Duration::from_millis(50), "making the job took {queued:?}: it seals");
}

#[test]
fn the_thread_that_sends_a_key_seals_100_copies_and_signs_the_body_it_made() {
    let me = identity(1);
    let (chat, job) = room_of(&me);
    let mut http = HttpJob::chat_key(&chat, &me, job, NOW);
    let deferred = http.build.take().expect("a key to build");
    let caller = std::thread::current().id();
    let (ran_on, finished) = std::thread::spawn(move || (std::thread::current().id(), deferred.finish()))
        .join()
        .expect("the thread");
    assert_ne!(ran_on, caller, "the copies are not sealed on the caller's thread");
    let (body, headers) = finished.expect("sealed and signed");
    let parsed: serde_json::Value = serde_json::from_slice(&body).expect("JSON");
    assert_eq!(parsed["envelopes"].as_array().map(Vec::len), Some(100));
    assert_eq!(parsed["members"].as_array().map(Vec::len), Some(100));
    assert_eq!(headers.len(), 3);
    let value = |name: &str| headers.iter().find(|(n, _)| *n == name).map(|(_, v)| v.as_str()).expect("a header");
    assert_eq!(value("x-azmeet-device"), me.device());
    assert_eq!(value("x-azmeet-ts"), chat.server_now(NOW).to_string());
    let path = format!("/rooms/{}/keys", chat.room);
    let text = crypto::SignedRequest { server: "http://meet.test", method: "POST", path: &path, ts: chat.server_now(NOW), body: &body }.text();
    assert!(crypto::verify(me.device(), value("x-azmeet-sig"), &text), "the signature is for the body of the thread");
}

/// An invitation can name any service. What a device asks of that one must not count at the service where it is a member.
#[test]
fn an_endpoint_is_announced_and_taken_off_for_the_service_of_the_request_and_no_other() {
    let me = identity(1);
    let mut room = RoomSession::new(String::from("https://meet.evil.example"), rooms::Relay::Default);
    (room.room_id, room.node_id, room.ticket) = (String::from("room-a"), String::from("node-a"), String::from("ticket-a"));
    let list = "/rooms/room-a/peers";
    let own = "/rooms/room-a/peers/node-a";
    let jobs = [
        ("call, announce", "POST", list, HttpJob::announce(&room, &me, NOW)),
        ("call, take off", "DELETE", own, HttpJob::leave(&room, &me, NOW)),
        ("chat, announce", "POST", list, chat_link::announce_job(&room.worker, "room-a", "node-a", "ticket-a", &me, NOW, 1)),
        ("chat, take off", "DELETE", own, chat_link::leave_job(&room.worker, "room-a", "node-a", &me, NOW)),
    ];
    for (kind, method, path, job) in &jobs {
        assert_eq!(job.url, format!("https://meet.evil.example{path}"), "{kind}");
        let counts_at = |server: &str| {
            let text = crypto::SignedRequest { server, method, path, ts: NOW, body: &job.body }.text();
            crypto::verify(me.device(), &job.headers[2].1, &text)
        };
        assert!(counts_at("https://meet.evil.example"), "{kind}");
        assert!(!counts_at("https://meet.example"), "{kind}");
    }
}
