use super::*;

const ROOM: &str = "00000000000000000000000031";
const SERVER: &str = "http://meet.test";

#[test]
fn a_device_says_that_its_person_writes_and_nothing_else_is_taken_for_it() {
    assert_eq!(read_typing(&typing_bytes(ROOM)), Some(ROOM));
    assert_eq!(read_typing(&typing_bytes("not a room")), None);
    assert_eq!(read_typing(&[1, 1, b'x']), None);
    assert_eq!(read_typing(&[]), None);
}

#[test]
fn a_link_says_how_the_person_enters_and_keeps_its_secret_last() {
    let link = entry_link("azlin://meet/abc#secret", "dev", false, true, Some(true));
    assert_eq!(link, format!("azlin://meet/abc?as={}&mic=off&cam=on#secret", alias_of("abc", "secret", "dev")));
    assert_eq!(entry_link("azlin://meet/abc", "dev", true, true, None), format!("azlin://meet/abc?as={}", alias_of("abc", "", "dev")));
    assert_ne!(alias_of("abc", "s", "dev"), alias_of("abd", "s", "dev"), "another word in every meeting");
    assert_ne!(alias_of("abc", "s", "dev"), alias_of("abc", "t", "dev"), "who has no secret cannot work it out");
    assert_eq!(alias_of("abc", "s", "dev").len(), ALIAS_LEN);
}

#[test]
fn a_voice_channel_lists_the_people_the_conversation_knows_and_counts_the_others() {
    let mut net = Net::new(SERVER);
    net.watch_voice(&[(ROOM.to_string(), format!("azlin://meet/{ROOM}#secret"))]);
    let jobs = net.voice_jobs(10);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].url, format!("{SERVER}/rooms/{ROOM}/peers"));
    assert!(net.voice_jobs(20_000).is_empty(), "one read at a time");
    let body = format!(
        r#"{{"peers":[{{"node_id":"a","ticket":"t","name":"{}"}},{{"node_id":"b","ticket":"t","name":""}},{{"node_id":"c","ticket":"t","chat_only":true}}]}}"#,
        alias_of(ROOM, "secret", "dev-anna")
    );
    net.voice_answer(ROOM, Some(200), &body);
    let here = net.in_voice(&[String::from("dev-ben"), String::from("dev-anna")]);
    assert_eq!(here[ROOM], vec![String::from("dev-anna"), String::new()]);
    assert_eq!(net.voice_jobs(20_000).len(), 1, "read again when it is due");
    net.voice_answer(ROOM, None, "");
    assert_eq!(net.in_voice(&[]).len(), 1, "a service that does not answer says nothing about who is there");
    net.voice_jobs(40_000);
    net.voice_answer(ROOM, Some(404), "");
    assert!(net.in_voice(&[]).is_empty());
    net.watch_voice(&[]);
    assert!(net.voice_jobs(90_000).is_empty(), "a channel that is not shown is not read");
}

/// Whoever only looks at a voice channel gets no ticket of most people in it: they count, and are known by their pseudonyms.
#[test]
fn somebody_without_a_ticket_is_in_the_voice_channel_and_is_not_dialed() {
    let alias = "ab12".repeat(6);
    let body = format!(r#"{{"peers":[{{"name":"{alias}","device":"d1","chat_only":false}},{{"name":"Guest","device":"d2","chat_only":false,"recent":false}}]}}"#);
    assert_eq!(in_call(&body), [alias, String::new()]);
    assert!(super::super::peers::parse_peers(&body).is_empty());
}
