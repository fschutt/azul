use std::collections::BTreeMap;

use super::*;

fn row(title: &str, kind: SpaceKind, unread: usize, mentions: usize) -> SpaceRow {
    SpaceRow { id: title.to_string(), title: title.to_string(), kind, team: String::new(), request: false, unread, mentions, muted: false, pinned: false }
}

#[test]
fn a_channel_counts_its_mentions_and_a_direct_message_every_message() {
    assert_eq!(row("general", SpaceKind::Channel, 9, 2).count(), 2);
    assert!(row("general", SpaceKind::Channel, 9, 0).is_new());
    assert_eq!(row("Anna", SpaceKind::Direct, 9, 0).count(), 9);
    let quiet = SpaceRow { muted: true, ..row("Anna", SpaceKind::Direct, 9, 1) };
    assert_eq!((quiet.count(), quiet.is_new()), (1, false), "a muted one says only who named the person");
}

#[test]
fn the_jump_field_finds_by_any_word_and_lists_what_begins_with_it_first() {
    let rows = [row("the design room", SpaceKind::Channel, 0, 0), row("design", SpaceKind::Channel, 0, 0), row("Anna", SpaceKind::Direct, 1, 0)];
    let names = |q: &str| matching(&rows, q).iter().map(|r| r.title.clone()).collect::<Vec<_>>();
    assert_eq!(names("#des"), vec!["design", "the design room"]);
    assert_eq!(names("ROOM the"), vec!["the design room"]);
    assert_eq!(names("")[0], "Anna", "what is new comes first");
    assert!(names("nothing").is_empty());
}

fn people() -> Vec<Person> {
    ["Anna", "Anna Maria", "Ben"].iter().map(|n| Person { device: n.to_lowercase(), name: (*n).to_string() }).collect()
}

#[test]
fn a_text_is_cut_into_words_mentions_signs_and_links() {
    let people = people();
    assert_eq!(runs("hi @anna maria, ok", &people), vec![Run::Text("hi "), Run::At("@anna maria"), Run::Text(", ok")]);
    assert_eq!(runs("mail ben@anna.example", &people), vec![Run::Text("mail ben@anna.example")], "an address is no mention");
    assert_eq!(runs("@Benjamin", &people), vec![Run::Text("@Benjamin")]);
    assert_eq!(runs("tysm \u{2764}\u{fe0f}!", &people), vec![Run::Text("tysm "), Run::Mood(1), Run::Text("!")]);
    assert_eq!(runs("see https://azlin.io/x?y=1.", &people), vec![Run::Text("see "), Run::Link("https://azlin.io/x?y=1"), Run::Text(".")]);
    assert_eq!(runs("https://", &people), vec![Run::Text("https://")]);
    assert!(runs("", &people).is_empty());
    let many = "\u{2764}a".repeat(2_000);
    let parts = runs(&many, &people);
    assert!(parts.len() <= MAX_RUNS, "a wall of signs is capped: {}", parts.len());
    assert!(matches!(parts.last(), Some(Run::Text(t)) if t.len() > 1_000), "the rest is there as text");
}

#[test]
fn a_named_sign_is_sent_as_the_sign() {
    assert_eq!(with_signs("nice :heart: :nope: at 10:30"), "nice \u{2764} :nope: at 10:30");
    assert_eq!(with_signs("::fire::"), ":\u{1f525}:");
}

#[test]
fn a_length_is_said_as_a_clock_does() {
    assert_eq!(length_text(0), "0:00");
    assert_eq!(length_text(41_200), "0:42");
    assert_eq!(length_text(725_000), "12:05");
}

fn msg(id: &str, sender: &str, ts: u64) -> Message {
    Message {
        id: id.to_string(),
        sender: sender.to_string(),
        name: sender.to_string(),
        ts,
        text: String::from("x"),
        reply_to: None,
        quote: None,
        mentions: Vec::new(),
        files: Vec::new(),
        call: None,
        edited: None,
        deleted: false,
        reactions: BTreeMap::new(),
    }
}

const DAY: u64 = 86_400_000;
const MIN: u64 = 60_000;

#[test]
fn a_run_of_one_writer_shares_a_name_line_and_a_pause_or_another_writer_starts_one() {
    let a = msg("1", "ada", DAY);
    let b = msg("2", "ada", DAY + MIN);
    let c = msg("3", "ada", DAY + 10 * MIN);
    let d = msg("4", "ben", DAY + 11 * MIN);
    let list = [&a, &b, &c, &d];
    let plan = plan_rows(&list, &Marker::default(), "ada", |_| 0);
    assert_eq!(plan.iter().map(|p| p.head).collect::<Vec<_>>(), vec![true, false, true, true]);
}

#[test]
fn a_new_day_has_a_heading_in_the_local_time_zone() {
    // 23:30 UTC on day 1 is 00:30 on day 2 an hour east
    let late = msg("1", "ada", DAY + 23 * 60 * MIN + 30 * MIN);
    let next = msg("2", "ada", DAY + 23 * 60 * MIN + 40 * MIN);
    let list = [&late, &next];
    let utc = plan_rows(&list, &Marker::default(), "ben", |_| 0);
    assert_eq!(utc[0].day, Some(1));
    let east = plan_rows(&list, &Marker::default(), "ben", |_| 3600);
    assert_eq!(east[0].day, Some(2));
    assert_eq!(east[1].day, None);
    assert!(east[1].head, "ten minutes is more than the gap of five: the second starts a new name line");
}

#[test]
fn the_line_of_new_messages_stands_over_the_first_unread_of_someone_else() {
    let a = msg("1", "ben", DAY);
    let b = msg("2", "ada", DAY + MIN);
    let c = msg("3", "ben", DAY + 2 * MIN);
    let d = msg("4", "cleo", DAY + 3 * MIN);
    let list = [&a, &b, &c, &d];
    let marker = Marker { ts: DAY, id: String::from("1") };
    let plan = plan_rows(&list, &marker, "ada", |_| 0);
    assert_eq!(plan[2].unread_line, Some(2));
    assert!(plan[2].head, "the line also starts a name line");
    assert_eq!(plan.iter().filter(|p| p.unread_line.is_some()).count(), 1);
    let read = plan_rows(&list, &Marker { ts: DAY + 3 * MIN, id: String::from("4") }, "ada", |_| 0);
    assert!(read.iter().all(|p| p.unread_line.is_none()));
}

#[test]
fn a_call_is_never_in_a_run_and_the_reaction_set_is_fixed() {
    let a = msg("1", "ada", DAY);
    let mut b = msg("2", "ada", DAY + MIN);
    b.call = Some(String::from("azlin://meet/x"));
    let c = msg("3", "ada", DAY + 2 * MIN);
    let list = [&a, &b, &c];
    let plan = plan_rows(&list, &Marker::default(), "ben", |_| 0);
    assert_eq!(plan.iter().map(|p| p.head).collect::<Vec<_>>(), vec![true, true, true]);
    assert_eq!(reaction_look("thumb").icon, "thumb_up");
    assert_eq!(reaction_look("nonsense").words, "azchat-react-other");
    let first: Vec<&str> = MOODS.iter().take(8).map(|m| m.name).collect();
    assert_eq!(first, vec!["thumb", "heart", "smile", "party", "eyes", "check", "question", "fire"], "the names in the records of earlier versions");
}

#[test]
fn the_days_count_from_1970_east_or_west() {
    assert_eq!(day_of(0, 0), 0);
    assert_eq!(day_of(DAY - 1, 0), 0);
    assert_eq!(day_of(DAY, 0), 1);
    assert_eq!(day_of(0, -3600), -1);
}

#[test]
fn a_size_is_said_in_the_unit_a_person_reads() {
    assert_eq!(size_text(0), "0 B");
    assert_eq!(size_text(812), "812 B");
    assert_eq!(size_text(1024), "1 KB");
    assert_eq!(size_text(482_113), "471 KB");
    assert_eq!(size_text(3_670_016), "3.5 MB");
}

#[test]
fn the_space_beside_a_mention_stays() {
    assert_eq!(with_firm_edges(" a b ", true, true), "\u{a0}a b\u{a0}");
    assert_eq!(with_firm_edges(" a b ", false, false), " a b ");
    assert_eq!(with_firm_edges(" ", true, true), "\u{a0}");
    assert_eq!(with_firm_edges("", true, true), "");
}
