use super::*;
use crate::space::{Mark, Space, SpaceKind};
use azul_room_core::entry::Entry;

fn rec(id: &str, sender: &str, mut entry: Entry, ts: u64) -> Record {
    entry.ts = ts;
    entry.name = sender.to_uppercase();
    Record { id: id.to_string(), sender: sender.to_string(), entry }
}

#[test]
fn a_default_log_keeps_as_many_messages_as_a_new_one() {
    assert_eq!(Log::default().kept, Log::new().kept);
    assert_eq!(Log::new().kept, MAX_KEPT);
    assert_eq!(Log::with_kept(0).kept, 1, "a log keeps at least one message");
}

fn msg(id: &str, sender: &str, text: &str, ts: u64) -> Record {
    rec(id, sender, Entry::message(text, None, 0), ts)
}

fn texts(log: &Log) -> Vec<String> {
    log.messages().map(|m| m.text.clone()).collect()
}

#[test]
fn messages_are_listed_by_time_whatever_order_they_arrive_in() {
    let mut a = Log::new();
    let mut b = Log::new();
    let all = [msg("m1", "ada", "one", 10), msg("m2", "ben", "two", 20), msg("m3", "ada", "three", 20)];
    for r in &all {
        a.apply(r);
    }
    for r in all.iter().rev() {
        b.apply(r);
    }
    assert_eq!(texts(&a), vec!["one", "two", "three"]);
    assert_eq!(texts(&a), texts(&b), "equal times are ordered by id");
}

#[test]
fn a_record_applied_twice_counts_once() {
    let mut log = Log::new();
    let r = msg("m1", "ada", "hi", 1);
    assert_eq!(log.apply(&r), Applied::New);
    assert_eq!(log.apply(&r), Applied::Duplicate);
    assert_eq!(log.len(), 1);
}

#[test]
fn only_the_writer_edits_or_deletes_and_the_later_edit_wins() {
    let mut log = Log::new();
    log.apply(&msg("m1", "ada", "first", 1));
    let stranger = rec("e0", "ben", Entry::edit("m1", "hacked", 0), 2);
    assert_eq!(log.apply(&stranger), Applied::Ignored);
    assert_eq!(log.apply(&rec("e2", "ada", Entry::edit("m1", "second", 0), 5)), Applied::Changed);
    // an older edit that arrives late does not win
    assert_eq!(log.apply(&rec("e1", "ada", Entry::edit("m1", "older", 0), 3)), Applied::Ignored);
    let m = log.get("m1").unwrap();
    assert_eq!((m.text.as_str(), m.edited), ("second", Some(5)));
    assert_eq!(log.apply(&rec("d0", "ben", Entry::delete("m1", 0), 6)), Applied::Ignored);
    assert_eq!(log.apply(&rec("d1", "ada", Entry::delete("m1", 0), 7)), Applied::Changed);
    let m = log.get("m1").unwrap();
    assert!(m.deleted && m.text.is_empty() && m.files.is_empty());
    // nothing is edited or reacted to once it is gone
    assert_eq!(log.apply(&rec("e3", "ada", Entry::edit("m1", "back", 0), 9)), Applied::Ignored);
    assert!(log.search("second").is_empty(), "a deleted message is not found");
}

#[test]
fn an_edit_that_arrives_before_its_message_waits_for_it() {
    let mut log = Log::new();
    assert_eq!(log.apply(&rec("e1", "ada", Entry::edit("m1", "fixed", 0), 5)), Applied::Waiting);
    assert_eq!(log.apply(&rec("r1", "ben", Entry::react("m1", "thumb", true, 0), 6)), Applied::Waiting);
    assert_eq!(log.apply(&msg("m1", "ada", "typo", 1)), Applied::New);
    let m = log.get("m1").unwrap();
    assert_eq!(m.text, "fixed");
    assert_eq!(m.reactions.get("thumb").map(|s| s.len()), Some(1));
}

#[test]
fn a_reaction_is_one_choice_per_person_and_the_later_record_wins() {
    let mut log = Log::new();
    log.apply(&msg("m1", "ada", "hi", 1));
    log.apply(&rec("r1", "ben", Entry::react("m1", "heart", true, 0), 2));
    log.apply(&rec("r2", "cleo", Entry::react("m1", "heart", true, 0), 3));
    log.apply(&rec("r3", "ben", Entry::react("m1", "heart", true, 0), 4));
    assert_eq!(log.get("m1").unwrap().reactions["heart"].len(), 2, "Ben counts once");
    // taken back, and an older put-on arriving late does not bring it back
    log.apply(&rec("r5", "ben", Entry::react("m1", "heart", false, 0), 8));
    log.apply(&rec("r4", "ben", Entry::react("m1", "heart", true, 0), 6));
    let who: Vec<&String> = log.get("m1").unwrap().reactions["heart"].iter().collect();
    assert_eq!(who, vec!["cleo"]);
    log.apply(&rec("r6", "cleo", Entry::react("m1", "heart", false, 0), 9));
    assert!(log.get("m1").unwrap().reactions.is_empty(), "the last one leaves, the name goes");
}

#[test]
fn answers_make_a_thread_of_one_level_and_the_list_shows_the_top_level_only() {
    let mut log = Log::new();
    log.apply(&msg("m1", "ada", "question", 1));
    log.apply(&rec("m2", "ben", Entry::message("answer", Some("m1"), 0), 2));
    log.apply(&rec("m3", "ada", Entry::message("answer to the answer", Some("m2"), 0), 3));
    log.apply(&msg("m4", "cleo", "other", 4));
    let top: Vec<&str> = log.top_level(10).iter().map(|m| m.id.as_str()).collect();
    assert_eq!(top, vec!["m1", "m4"]);
    let thread: Vec<&str> = log.thread("m1").iter().map(|m| m.id.as_str()).collect();
    assert_eq!(thread, vec!["m2", "m3"], "one level: the second answer is in the first's thread");
    assert_eq!(log.reply_count("m1"), 2);
    assert_eq!(log.last_reply("m1").map(|m| m.id.as_str()), Some("m3"));
    assert_eq!(log.reply_count("m4"), 0);
}

#[test]
fn an_answer_whose_message_is_gone_is_listed_on_its_own() {
    let mut log = Log::new();
    log.apply(&rec("m2", "ben", Entry::message("answer", Some("m1"), 0), 2));
    assert_eq!(log.top_level(10).len(), 1);
    log.apply(&msg("m1", "ada", "question", 1));
    assert_eq!(log.top_level(10).len(), 1, "now it is in the thread of m1");
}

#[test]
fn unread_counts_the_messages_of_others_after_the_marker_and_their_mentions() {
    let mut log = Log::new();
    log.apply(&msg("m1", "ada", "old", 1));
    log.apply(&msg("m2", "ben", "new one", 2));
    let mut mention = Entry::message("@ada look", None, 0);
    mention.mentions = vec![String::from("ada")];
    log.apply(&rec("m3", "ben", mention, 3));
    log.apply(&msg("m4", "ada", "mine", 4));
    log.apply(&msg("m5", "ben", "gone soon", 5));
    log.apply(&rec("d5", "ben", Entry::delete("m5", 0), 6));
    let marker = Marker { ts: 1, id: String::from("m1") };
    assert_eq!(log.unread(&marker, "ada"), Unread { count: 2, mentions: 1 });
    assert_eq!(log.unread(&log.marker_at_end(7), "ada"), Unread::default());
    assert_eq!(log.unread(&Marker::default(), "ben"), Unread { count: 2, mentions: 0 });
}

#[test]
fn a_message_from_the_future_does_not_make_later_ones_read() {
    let now = 1_760_000_000_000;
    let mut log = Log::new();
    log.apply(&msg("m1", "ben", "now", now));
    // written by this device while its clock was ten years ahead
    log.apply(&msg("m2", "ada", "from the future", now + 315_360_000_000));
    let mut space = Space::new("r", SpaceKind::Group, "Harbour");
    assert_eq!(space.read_to(log.marker_at_end(now), now), Mark::Moved);
    assert_eq!(space.read, Marker { ts: now, id: String::from("m1") });
    log.apply(&msg("m3", "ben", "a minute later", now + 60_000));
    assert_eq!(log.unread(&space.read, "ada").count, 1);
    // a marker that an earlier version left in the future comes back
    space.read = Marker { ts: u64::MAX, id: String::from("m2") };
    assert_eq!(space.read_to(log.marker_at_end(now + 60_000), now + 60_000), Mark::Moved);
    assert_eq!(space.read.id, "m3");
    assert_eq!(space.read_to(Marker::default(), now + 60_000), Mark::Stays, "never back otherwise");
}

#[test]
fn a_search_finds_text_and_names_in_any_case_newest_first() {
    let mut log = Log::new();
    log.apply(&msg("m1", "ada", "Meet at the Gate", 1));
    log.apply(&msg("m2", "ben", "nothing", 2));
    log.apply(&msg("m3", "cleo", "the gate is green", 3));
    let hits: Vec<&str> = log.search("GATE").iter().map(|m| m.id.as_str()).collect();
    assert_eq!(hits, vec!["m3", "m1"]);
    let by_name: Vec<&str> = log.search("ben").iter().map(|m| m.id.as_str()).collect();
    assert_eq!(by_name, vec!["m2"]);
    assert!(log.search("   ").is_empty());
}

#[test]
fn a_log_keeps_the_newest_messages_up_to_its_limit() {
    let mut log = Log::with_kept(3);
    for n in 1..=5u64 {
        log.apply(&msg(&format!("m{n}"), "ada", &format!("t{n}"), n));
    }
    assert_eq!(texts(&log), vec!["t3", "t4", "t5"]);
    assert!(log.get("m1").is_none());
    assert!(log.has("m1"), "a record applied once is not applied again");
}

#[test]
fn a_call_is_listed_as_a_message_with_its_link() {
    let mut log = Log::new();
    log.apply(&rec("c1", "ada", Entry::call("azlin://meet/room#secret", 0), 5));
    let m = log.get("c1").unwrap();
    assert_eq!(m.call.as_deref(), Some("azlin://meet/room#secret"));
    assert_eq!(log.apply(&rec("e9", "ada", Entry::edit("c1", "x", 0), 6)), Applied::Ignored);
}

#[test]
fn a_kind_of_a_later_version_is_ignored() {
    let mut log = Log::new();
    let mut other = Entry::message("x", None, 0);
    other.kind = Kind::Other;
    assert_eq!(log.apply(&rec("o1", "ada", other, 1)), Applied::Ignored);
    assert!(log.is_empty());
}

#[test]
fn the_later_name_of_a_team_and_a_topic_wins_whatever_order_they_arrive_in() {
    let first = rec("a", "ada", Entry::place(place::TEAM, "Old", "", None, true, 0), 10);
    let later = rec("b", "ben", Entry::place(place::TEAM, "New", "", None, true, 0), 20);
    let mut log = Log::new();
    assert_eq!(log.apply(&later), Applied::Changed);
    assert_eq!(log.apply(&first), Applied::Ignored);
    assert_eq!(log.places().team(), Some("New"));
    assert!(log.is_empty(), "a place is no message");
    assert_eq!(log.unread(&Marker::default(), "me").count, 0);
}

#[test]
fn a_channel_told_again_keeps_its_place_and_its_newer_secret() {
    let channel = |id: &str, name: &str, link: &str, ts: u64| rec(id, "ada", Entry::place(place::TEXT, name, "", Some(link), true, 0), ts);
    let mut log = Log::new();
    log.apply(&channel("a", "general", "azlin://chat/x#1", 10));
    log.apply(&channel("b", "design", "azlin://chat/y#1", 20));
    log.apply(&channel("c", "general", "azlin://chat/x#1", 30));
    let names: Vec<&str> = log.places().channels().iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, vec!["general", "design"]);
}

#[test]
fn a_pinned_message_is_listed_until_it_is_unpinned_or_deleted() {
    let mut log = Log::new();
    log.apply(&msg("m1", "ada", "one", 10));
    log.apply(&msg("m2", "ada", "two", 11));
    log.apply(&rec("p1", "ben", Entry::pin("m1", true, 0), 20));
    log.apply(&rec("p2", "ben", Entry::pin("m2", true, 0), 21));
    let ids: Vec<&str> = log.pinned().iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["m2", "m1"]);
    log.apply(&rec("p3", "ada", Entry::pin("m2", false, 0), 22));
    assert!(!log.is_pinned("m2") && log.is_pinned("m1"));
    log.apply(&rec("d", "ada", Entry::delete("m1", 0), 30));
    assert!(log.pinned().is_empty());
}

#[test]
fn a_quoting_answer_stands_in_the_list_and_the_newest_thread_is_named_first() {
    let mut log = Log::new();
    log.apply(&msg("m1", "ada", "one", 10));
    log.apply(&msg("m2", "ben", "two", 11));
    let mut quoting = Entry::message("yes", None, 0);
    quoting.re = Some(String::from("m1"));
    log.apply(&rec("m3", "ben", quoting, 12));
    assert_eq!(log.top_level(10).len(), 3);
    assert_eq!(log.get("m3").and_then(|m| m.quote.clone()).as_deref(), Some("m1"));
    log.apply(&rec("a1", "ben", Entry::message("t", Some("m2"), 0), 20));
    log.apply(&rec("a2", "ben", Entry::message("t", Some("m1"), 0), 30));
    let roots: Vec<&str> = log.threads(5).iter().map(|m| m.id.as_str()).collect();
    assert_eq!(roots, vec!["m1", "m2"]);
    assert_eq!(log.threads(1).len(), 1);
    assert_eq!(log.last_own("ben").map(|m| m.id.as_str()), Some("m3"));
}

#[test]
fn what_a_blocked_person_writes_is_not_shown_counted_or_found_and_is_there_again_unblocked() {
    let mut log = Log::new();
    log.apply(&msg("m1", "ada", "hello", 10));
    log.apply(&msg("m2", "ben", "hello", 11));
    log.apply(&rec("a1", "ben", Entry::message("in the thread", Some("m1"), 0), 12));
    let blocked: BTreeSet<String> = [String::from("ben")].into();
    log.hide(&blocked);
    assert_eq!(log.top_level(10).len(), 1);
    assert_eq!(log.search("hello").len(), 1);
    assert_eq!(log.unread(&Marker::default(), "me").count, 1);
    assert_eq!((log.reply_count("m1"), log.thread("m1").len()), (0, 0));
    log.hide(&BTreeSet::new());
    assert_eq!((log.top_level(10).len(), log.reply_count("m1")), (2, 1));
}

/// Channels that were taken away counted for ever: after a hundred, nobody saw a new one but the person who made it.
#[test]
fn the_limit_of_channels_is_for_the_ones_a_team_has() {
    use azul_room_core::entry::place;
    let mut log = Log::new();
    let mut ts = 0;
    let mut say = |log: &mut Log, n: usize, on: bool| {
        ts += 1;
        let entry = Entry::place(place::TEXT, "channel", "", Some(&format!("azlin://chat/{n}#secret")), on, ts);
        log.apply(&Record { id: format!("p{ts}"), sender: String::from("ada"), entry });
    };
    for n in 0..MAX_TEAM_CHANNELS + 1 {
        say(&mut log, n, true);
    }
    assert_eq!(log.places().channels().len(), MAX_TEAM_CHANNELS);
    say(&mut log, 0, false);
    say(&mut log, 1_000, true);
    assert_eq!(log.places().channels().len(), MAX_TEAM_CHANNELS, "one went, one came");
    assert_eq!(log.places().gone().count(), 1);
    for n in 2_000..2_000 + crate::limits::MAX_PLACES {
        say(&mut log, n, false);
    }
    assert!(log.places().gone().count() < crate::limits::MAX_PLACES);
}
