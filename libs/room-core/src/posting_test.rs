use super::*;

#[test]
fn every_answer_to_a_post_has_one_end() {
    let taken = r#"{"ok":true,"seq":7,"key_id":"k1"}"#;
    let there = r#"{"ok":true,"seq":7,"key_id":"k1","duplicate":true}"#;
    let older = r#"{"ok":true,"seq":7,"duplicate":true}"#;
    let ends = [
        (Some(201), "", taken, PostEnd::Taken { seq: 7 }),
        (Some(200), "", there, PostEnd::There { seq: 7, key_id: Some(String::from("k1")) }),
        (Some(200), "", older, PostEnd::There { seq: 7, key_id: None }),
        // The service took something, and nobody knows what: it may be in the log.
        (Some(201), "", "<html>", PostEnd::NoAnswer),
        (None, "", "", PostEnd::NoAnswer),
        (Some(500), "", "", PostEnd::NoAnswer),
        (Some(503), "", "", PostEnd::NoAnswer),
        (Some(400), "invalid_message", "", PostEnd::Refused),
        (Some(401), "stale_request", "", PostEnd::Refused),
        (Some(429), "rate_limited", "", PostEnd::Refused),
        (Some(403), "not_a_member", "", PostEnd::NotAMember),
        (Some(404), "not_found", "", PostEnd::RoomClosed),
        (Some(409), "members_changed", "", PostEnd::MembersChanged),
        (Some(409), "id_taken", "", PostEnd::IdTaken),
        (Some(409), "unknown_key", "", PostEnd::KeyMissing),
        (Some(410), "messages_moved_to_peers", "", PostEnd::MovedToPeers),
        (Some(413), "message_too_large", "", PostEnd::TooLarge),
    ];
    for (status, error, body, end) in ends {
        assert_eq!(PostEnd::read(status, error, body), end, "{status:?} {error} {body}");
    }
}

#[test]
fn five_tries_with_a_growing_pause_and_then_none() {
    let mut tries = Tries::default();
    let pauses: Vec<u64> = (0..5)
        .map(|_| {
            tries.refuse(1000, NotTaken::MembersChanged);
            tries.again_at() - 1000
        })
        .collect();
    assert_eq!(pauses[..4], [0, 1000, 2000, 4000]);
    assert!(tries.is_over() && !tries.may_go(u64::MAX));
}

#[test]
fn a_message_stands_with_the_reason_of_its_last_try() {
    let mut tries = Tries::default();
    for _ in 0..4 {
        tries.refuse(1000, NotTaken::MembersChanged);
    }
    tries.refuse(1000, NotTaken::KeyMissing);
    assert_eq!(tries.why().stands(), NotSent::KeyNotKept);
    let texts: Vec<Text> = NotTaken::ALL.into_iter().map(|why| why.text(1)).collect();
    assert_ne!(texts[0], texts[1]);
}

#[test]
fn only_what_there_is_to_tell_has_a_line() {
    assert!(Unopened::default().texts().is_empty());
    let both = Unopened { on_their_way: 2, damaged: 1 }.texts();
    assert_eq!(both.len(), 2);
    assert!(both[0].phrase("azmeet-messages-on-their-way").is_some() && both[1].phrase("azmeet-messages-damaged").is_some());
}
