use super::*;
use azul_chat_core::space::{chat_link, SpaceKind};
use azul_room_core::crypto::{new_message_id, random_id};

const SERVER: &str = "https://meet.example";
const NOW: u64 = 1_800_000_000_000;

/// A conversation with a link of its own.
fn space() -> Space {
    let room = random_id().expect("random");
    let invite = Invite::generate(&room).expect("invite");
    let mut space = Space::new(&room, SpaceKind::Channel, "general");
    space.link = chat_link(&room, invite.secret());
    space
}

fn identity() -> Identity {
    Identity::generate().expect("identity")
}

fn opened(id: &str, sender: &str, entry: Entry) -> RoomEntry {
    RoomEntry { id: id.to_string(), seq: None, sender: sender.to_string(), mine: false, entry }
}

fn changes(entries: Vec<RoomEntry>) -> Changes {
    Changes { entries, ..Changes::default() }
}

#[test]
fn a_conversation_is_kept_up_to_date_only_with_a_server_and_a_link_with_its_secret() {
    let mut none = Net::new("");
    assert_eq!(none.track(&space(), "Ada", false, NOW), (Tracking::NoServer, false));
    let mut net = Net::new(SERVER);
    let local = Space::new("abc", SpaceKind::Channel, "local");
    assert_eq!(net.track(&local, "Ada", false, NOW).0, Tracking::Local);
    let mut broken = space();
    broken.link = String::from("https://example.com/not-a-chat");
    assert_eq!(net.track(&broken, "Ada", false, NOW).0, Tracking::NoLink);
    let mut knock = space();
    knock.link = knock.link.split('#').next().unwrap_or_default().to_string();
    assert_eq!(net.track(&knock, "Ada", false, NOW).0, Tracking::NoSecret);
    assert_eq!(net.live_count(), 0);
    let good = space();
    assert_eq!(net.track(&good, "Ada", false, NOW), (Tracking::Live, false));
    assert!(net.is_live(&good.id));
    assert_eq!(net.track(&good, "Ada", false, NOW + 1), (Tracking::Live, false), "a second time changes nothing");
    assert_eq!(net.live_count(), 1);
}

#[test]
fn the_server_address_loses_its_trailing_slashes_and_spaces() {
    assert_eq!(Net::new("  https://meet.example/// ").server(), "https://meet.example");
    assert!(!Net::new("   ").enabled());
}

#[test]
fn a_conversation_made_here_is_registered_with_its_invite_key_and_never_its_secret() {
    let me = identity();
    let mut net = Net::new(SERVER);
    let made = space();
    net.track(&made, "Ada", true, NOW);
    let jobs = net.jobs(&me, NOW, Some(&made.id));
    assert_eq!(jobs.len(), 1);
    let job = &jobs[0];
    assert_eq!((job.method, job.what.clone()), ("POST", What::Register));
    assert_eq!(job.url, "https://meet.example/rooms");
    assert!(job.headers.is_empty(), "the registration is not signed");
    let body = String::from_utf8(job.body.clone()).expect("text");
    let secret = read_chat_link(&made.link).and_then(|(_, s)| s).expect("secret");
    assert!(body.contains(&made.id) && body.contains("invite_key") && body.contains("\"chat\""), "{body}");
    assert!(!body.contains(&secret), "the service never sees the secret: {body}");
    assert!(net.jobs(&me, NOW + 1, Some(&made.id)).is_empty(), "one request at a time while it is on its way");
}

#[test]
fn nothing_but_the_registration_goes_out_until_it_is_answered_then_the_room_joins() {
    let me = identity();
    let mut net = Net::new(SERVER);
    let made = space();
    net.track(&made, "Ada", true, NOW);
    let first = net.jobs(&me, NOW, None);
    assert_eq!(first.len(), 1);
    let changes = net.answer(&me, &made.id, &first[0].what, Some(201), "{}", NOW + 10);
    assert!(changes.problem.is_none());
    let next = net.jobs(&me, NOW + 20, None);
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].what, What::Call(CallKind::Join));
    assert_eq!(next[0].method, "PUT");
    assert_eq!(next[0].headers.len(), 3, "the join is signed: device, time, signature");
    assert!(next[0].url.starts_with("https://meet.example/rooms/"), "{}", next[0].url);
}

#[test]
fn a_registration_that_fails_is_told_once_and_tried_again_after_ten_seconds() {
    let me = identity();
    let mut net = Net::new(SERVER);
    let made = space();
    net.track(&made, "Ada", true, NOW);
    let first = net.jobs(&me, NOW, None);
    let down = net.answer(&me, &made.id, &first[0].what, None, "", NOW + 5);
    assert!(down.problem.is_some() && down.shown);
    assert!(net.jobs(&me, NOW + 6_000, None).is_empty(), "not before the wait is over");
    let again = net.jobs(&me, NOW + 10_500, None);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].what, What::Register);
    let still = net.answer(&me, &made.id, &again[0].what, Some(500), "", NOW + 10_600);
    assert!(still.problem.is_none() && !still.shown, "the notice is not repeated");
}

#[test]
fn what_is_written_before_the_registration_lands_is_listed_and_waits() {
    let me = identity();
    let mut net = Net::new(SERVER);
    let made = space();
    assert!(net.send(&made.id, &me, Entry::message("early", None, 0), NOW).is_none(), "not kept up to date yet");
    net.track(&made, "Ada", true, NOW);
    let listed = net.send(&made.id, &me, Entry::message("early", None, 0), NOW + 1).expect("listed");
    assert_eq!(listed.entry.text, "early");
    assert_eq!(listed.sender, me.device());
    assert!(listed.mine);
    assert!(net.send(&made.id, &me, Entry::message("", None, 0), NOW + 2).is_none(), "an empty message is not sent");
}

#[test]
fn at_the_limit_the_conversation_least_touched_makes_room() {
    let mut net = Net::new(SERVER);
    let spaces: Vec<Space> = (0..MAX_LIVE_ROOMS + 1).map(|_| space()).collect();
    for (i, sp) in spaces.iter().take(MAX_LIVE_ROOMS).enumerate() {
        assert_eq!(net.track(sp, "Ada", false, NOW + i as u64), (Tracking::Live, false));
    }
    assert_eq!(net.live_count(), MAX_LIVE_ROOMS);
    net.touch(&spaces[0].id, NOW + 1_000);
    let last = &spaces[MAX_LIVE_ROOMS];
    assert_eq!(net.track(last, "Ada", false, NOW + 2_000), (Tracking::Live, true));
    assert_eq!(net.live_count(), MAX_LIVE_ROOMS);
    assert!(net.is_live(&spaces[0].id), "the one just touched stays");
    assert!(!net.is_live(&spaces[1].id), "the one touched longest ago goes");
    assert!(net.is_live(&last.id));
}

#[test]
fn a_left_conversation_is_let_go_once_its_leave_went_out() {
    let me = identity();
    let mut net = Net::new(SERVER);
    let sp = space();
    net.track(&sp, "Ada", false, NOW);
    net.leave(&sp.id, NOW + 1);
    assert_eq!(net.state(&sp.id), Some(Membership::Leaving));
    net.reap();
    assert!(net.is_live(&sp.id), "still leaving");
    let jobs = net.jobs(&me, NOW + 1, None);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].what, What::Call(CallKind::Leave));
    net.answer(&me, &sp.id, &jobs[0].what, Some(200), "{}", NOW + 2);
    net.reap();
    assert!(!net.is_live(&sp.id));
}

#[test]
fn the_records_of_an_answer_land_in_the_log_once_and_the_messages_of_others_are_fresh() {
    let mut log = Log::new();
    let mut hello = Entry::message("hello @dev-me", None, 1_000);
    hello.name = String::from("Anna");
    hello.mentions = vec![String::from("dev-me")];
    let mine = Entry::message("my own", None, 1_100);
    let react = {
        let mut e = Entry::message("", None, 1_200);
        e.kind = Kind::React;
        e.to = Some(String::from("m1"));
        e.r = Some(String::from("thumb"));
        e
    };
    let answer = changes(vec![
        opened("m1", "dev-anna", hello),
        opened("m2", "dev-me", mine),
        opened("r1", "dev-bernd", react),
    ]);
    let landed = land(&mut log, &answer, "dev-me");
    assert_eq!(landed.records.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["m1", "m2", "r1"]);
    assert_eq!(landed.fresh.len(), 1, "only the message of someone else");
    assert_eq!(landed.fresh[0].name, "Anna");
    assert!(landed.fresh[0].mentions_me);
    assert_eq!(landed.newest, 1_200);
    assert_eq!(log.len(), 2);
    let again = land(&mut log, &answer, "dev-me");
    assert_eq!(again, Landed::default(), "read again after a restart: nothing changes, nothing is kept twice");
}

#[test]
fn an_own_message_listed_before_is_not_kept_again_when_the_service_gives_it_back() {
    let mut log = Log::new();
    let id = new_message_id().expect("id");
    let entry = Entry::message("sent", None, 5_000);
    log.apply(&Record { id: id.clone(), sender: String::from("dev-me"), entry: entry.clone() });
    let landed = land(&mut log, &changes(vec![opened(&id, "dev-me", entry)]), "dev-me");
    assert!(landed.records.is_empty() && landed.fresh.is_empty());
}

#[test]
fn an_edit_whose_message_has_not_arrived_is_kept_and_a_stranger_s_edit_is_not() {
    let mut log = Log::new();
    let edit = Entry::edit("later", "new text", 2_000);
    let landed = land(&mut log, &changes(vec![opened("e1", "dev-anna", edit.clone())]), "dev-me");
    assert_eq!(landed.records.len(), 1, "it waits for its message");
    let original = Entry::message("old", None, 1_000);
    let landed = land(&mut log, &changes(vec![opened("later", "dev-bernd", original)]), "dev-me");
    assert_eq!(landed.records.len(), 1);
    assert_eq!(log.get("later").map(|m| m.text.as_str()), Some("old"), "bernd's message, anna's edit: not hers to make");
}

fn person(device: &str, name: &str) -> Person {
    Person { device: device.to_string(), name: name.to_string() }
}

#[test]
fn the_members_a_room_lists_join_the_people_a_space_knew() {
    let known = vec![person("dev-me", "Ada"), person("dev-anna", "Anna (directory)")];
    let listed = vec![person("dev-anna", "Anna"), person("dev-bernd", "Bernd"), person("dev-me", "")];
    let merged = merged_people(&known, listed);
    assert_eq!(merged, vec![person("dev-me", "Ada"), person("dev-anna", "Anna"), person("dev-bernd", "Bernd")]);
    assert_eq!(merged_people(&merged, vec![person("dev-anna", "Anna")]), merged, "nothing new: nothing changes");
}

#[test]
fn a_notification_is_for_a_conversation_not_open_not_muted_and_not_a_request() {
    let mut sp = Space::new("c1", SpaceKind::Channel, "general");
    assert!(should_notify(&sp, true, false, false));
    assert!(!should_notify(&sp, true, true, false), "the person is reading it");
    assert!(!should_notify(&sp, false, false, true), "the notifications are off");
    sp.muted = true;
    assert!(!should_notify(&sp, true, false, false));
    assert!(should_notify(&sp, true, false, true), "a mention comes through a mute");
    sp.muted = false;
    sp.state = SpaceState::Request;
    assert!(!should_notify(&sp, true, false, true), "a request is not announced");
}

#[test]
fn a_notification_shows_who_wrote_the_start_of_the_text_and_how_many_more() {
    assert_eq!(notification_body("Anna", "see you\n  at ten", 1), "Anna: see you at ten");
    assert_eq!(notification_body("", "hi", 1), "hi");
    assert_eq!(notification_body("Anna", "hi", 3), "Anna: hi (+2)");
    let long = "x".repeat(300);
    let body = notification_body("A", &long, 1);
    assert_eq!(body.chars().count(), "A: ".len() + NOTIFICATION_CHARS + 1);
    assert!(body.ends_with('…'));
}

#[test]
fn a_conversation_counts_as_registered_once_the_service_has_it_also_when_it_had_it_before() {
    let me = identity();
    for status in [201, 409] {
        let mut net = Net::new(SERVER);
        let made = space();
        assert_eq!(made.registered, "", "nobody asked a service yet");
        net.track(&made, "Ada", true, NOW);
        assert!(!net.registered(&made.id));
        let job = net.jobs(&me, NOW, Some(&made.id)).remove(0);
        net.answer(&me, &made.id, &job.what, Some(503), "", NOW);
        assert!(!net.registered(&made.id), "refused: it is tried again");
        net.answer(&me, &made.id, &job.what, Some(status), "{}", NOW);
        assert!(net.registered(&made.id), "{status}");
    }
}

#[test]
fn a_meeting_of_a_call_card_is_registered_as_a_meeting_and_tried_again_until_the_service_takes_it() {
    let me = identity();
    let mut net = Net::new(SERVER);
    net.register_meeting("meet1", "keykeykey");
    assert_eq!(net.meetings_waiting(), 1);
    let jobs = net.jobs(&me, NOW, None);
    assert_eq!(jobs.len(), 1);
    assert_eq!((jobs[0].what.clone(), jobs[0].method, jobs[0].room.as_str()), (What::Meeting, "POST", "meet1"));
    let body = String::from_utf8(jobs[0].body.clone()).expect("text");
    assert!(body.contains("\"kind\":\"meeting\"") && body.contains("\"invite_key\":\"keykeykey\""), "{body}");
    assert!(net.jobs(&me, NOW + 1, None).is_empty(), "one at a time");
    let down = net.answer(&me, "meet1", &What::Meeting, None, "", NOW + 2);
    assert!(down.problem.is_some());
    assert!(net.jobs(&me, NOW + 5_000, None).is_empty(), "not before the wait is over");
    let again = net.jobs(&me, NOW + 10_500, None);
    assert_eq!(again.len(), 1);
    net.answer(&me, "meet1", &What::Meeting, Some(201), "{}", NOW + 10_600);
    assert_eq!(net.meetings_waiting(), 0);
    assert!(net.jobs(&me, NOW + 30_000, None).is_empty());
}

#[test]
fn a_message_written_offline_is_still_to_be_sent_after_a_restart() {
    let me = identity();
    let sp = space();
    let mut before = Net::new(SERVER);
    before.track(&sp, "Ada", false, NOW);
    let written = before.send(&sp.id, &me, Entry::message("offline", None, 0), NOW).expect("listed");
    assert!(before.is_waiting(&sp.id, &written.id));
    let mut after = Net::new(SERVER);
    assert!(after.is_waiting(&sp.id, &written.id), "a conversation that is not kept up to date has sent nothing");
    after.track(&sp, "Ada", false, NOW + 1);
    assert!(!after.is_waiting(&sp.id, &written.id));
    after.requeue(&sp.id, &Record::of(&written));
    assert!(after.is_waiting(&sp.id, &written.id));
}

/// The room starts empty after a restart, so the copy of an id is the first there or the second. In the log both messages stand.
#[test]
fn a_message_whose_id_another_member_used_before_the_restart_lands_too() {
    let mut log = Log::new();
    land(&mut log, &changes(vec![opened("m1", "dev-mallory", Entry::message("a copy", None, 1_000))]), "dev-me");
    let real = changes(vec![opened("m1", "dev-anna", Entry::message("the real one", None, 1_100))]);
    let landed = land(&mut log, &real, "dev-me");
    assert_eq!((landed.records.len(), log.len()), (1, 2));
    assert_eq!(land(&mut log, &real, "dev-me"), Landed::default(), "once");
}

/// A record that could not be written is in the log in memory: the conversation is let go and opened again, everything is read again and
/// nothing is new, and still it is not on the disk.
#[test]
fn a_conversation_with_an_unwritten_record_never_says_that_it_is_stored() {
    let mut net = Net::new(SERVER);
    let sp = space();
    net.track(&sp, "Ada", false, NOW);
    assert!(net.keeps(&sp.id));
    net.stored(&sp.id, false);
    net.stored(&sp.id, true);
    assert!(!net.keeps(&sp.id));
    let mut net = net.moved_to(SERVER);
    net.track(&sp, "Ada", false, NOW + 1);
    assert!(!net.keeps(&sp.id));
}

#[test]
fn many_conversations_of_before_are_registered_a_few_at_a_time_and_the_one_on_screen_at_once() {
    let me = identity();
    let mut net = Net::new(SERVER);
    let spaces: Vec<Space> = (0..20).map(|_| space()).collect();
    for s in &spaces {
        net.track(s, "Ada", true, NOW);
    }
    let sent = |jobs: &[Job]| jobs.iter().filter(|j| j.what == What::Register).map(|j| j.room.clone()).collect::<Vec<_>>();
    let first = sent(&net.jobs(&me, NOW, None));
    assert_eq!(first.len(), REGISTER_AT_MOST);
    let late = spaces.iter().find(|s| !first.contains(&s.id)).expect("one that waits");
    assert_eq!(sent(&net.jobs(&me, NOW + 1, Some(&late.id))), [late.id.clone()]);
    assert!(sent(&net.jobs(&me, NOW + 2, None)).is_empty());
    assert_eq!(sent(&net.jobs(&me, NOW + REGISTER_WINDOW_MS + 1, None)).len(), 20 - REGISTER_AT_MOST - 1);
}

#[test]
fn a_start_without_a_network_uses_up_nothing_and_what_fails_holds_nobody_back() {
    let me = identity();
    let mut net = Net::new(SERVER);
    let spaces: Vec<Space> = (0..20).map(|_| space()).collect();
    for s in &spaces {
        net.track(s, "Ada", true, NOW);
    }
    let sent = |jobs: &[Job]| jobs.iter().filter(|j| j.what == What::Register).map(|j| j.room.clone()).collect::<Vec<_>>();
    let first = sent(&net.jobs(&me, NOW, None));
    for room in &first {
        net.answer(&me, room, &What::Register, None, "", NOW);
    }
    let second = sent(&net.jobs(&me, NOW + REGISTER_RETRY_MS, None));
    assert_eq!(second.len(), REGISTER_AT_MOST, "no answer: they do not count");
    for s in spaces.iter().filter(|s| !first.contains(&s.id)) {
        assert!(second.contains(&s.id), "the ones that were not tried come first");
    }
}
