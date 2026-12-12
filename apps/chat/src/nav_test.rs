use super::*;
use azul_chat_core::log::Message;
use std::collections::BTreeMap;

fn row(id: &str, title: &str, kind: SpaceKind, unread: usize, mentions: usize, muted: bool) -> SpaceRow {
    SpaceRow { id: id.to_string(), title: title.to_string(), kind, unread, mentions, muted }
}

fn words() -> Words {
    Words { requests: String::from("Requests"), channels: String::from("Channels"), direct: String::from("Direct messages") }
}

#[test]
fn a_tag_names_its_group_and_row_and_nothing_else_does() {
    for group in GROUPS {
        for i in [0, 1, 7, MAX_ROWS - 1] {
            assert_eq!(target_of(tag_of(group, i)), Some((group, i)));
        }
    }
    assert_eq!(target_of(0), None);
    assert_eq!(target_of(999), None);
    assert_eq!(target_of(4_000), None);
    assert_eq!(target_of(1_000 + MAX_ROWS), None);
    assert_eq!(tag_of(Group::Channels, 10_000), tag_of(Group::Channels, MAX_ROWS - 1), "a row past the limit is held to it");
}

#[test]
fn the_sidebar_has_a_section_per_group_and_the_requests_only_when_there_are_some() {
    let channels = [row("c1", "general", SpaceKind::Channel, 3, 1, false), row("c2", "random", SpaceKind::Channel, 0, 0, false)];
    let direct = [row("d1", "Anna", SpaceKind::Direct, 2, 0, false), row("d2", "Chiara, Dmitri", SpaceKind::Group, 5, 0, true)];
    let w = words();
    let input = NavInput { words: &w, requests: &[], channels: &channels, direct: &direct, selected: Some("c2"), open: [true; 3] };
    let plan_a = plan(&input);
    assert_eq!(plan_a.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), vec!["Channels", "Direct messages"]);
    assert_eq!(plan_a[0].rows[0].badge, "@1");
    assert_eq!(plan_a[0].rows[0].icon, "tag");
    assert!(plan_a[0].rows[1].selected && plan_a[0].rows[1].in_rail, "the selected one is in the rail");
    assert!(!plan_a[0].rows[0].selected && plan_a[0].rows[0].in_rail, "an unread one is in the rail");
    assert_eq!(plan_a[1].rows[0].badge, "2");
    assert_eq!(plan_a[1].rows[1].badge, "", "a muted conversation shows no count");
    assert!(!plan_a[1].rows[1].in_rail, "and does not call from the rail");
    assert_eq!(plan_a[1].rows[1].icon, "group");
    let requests = [row("r1", "Mika", SpaceKind::Direct, 1, 0, false)];
    let with = plan(&NavInput { requests: &requests, ..input });
    assert_eq!(with.len(), 3);
    assert_eq!(with[0].rows[0].icon, "mark_email_unread");
    assert!(with[0].rows[0].in_rail, "a request wants an answer");
}

#[test]
fn a_badge_counts_to_ninety_nine() {
    assert_eq!(badge(0, 0, false), "");
    assert_eq!(badge(5, 0, true), "");
    assert_eq!(badge(7, 0, false), "7");
    assert_eq!(badge(100, 0, false), "99+");
    assert_eq!(badge(100, 2, false), "@2");
}

#[test]
fn the_quick_buttons_are_found_by_their_tags() {
    for q in QUICK {
        assert_eq!(quick_of(quick_tag(q)), Some(q));
    }
    assert_eq!(quick_of(0), None);
    assert_eq!(quick_of(3), None);
    assert_eq!(quick_plan().len(), QUICK.len());
    assert_eq!(QUICK.last(), Some(&Quick::New), "New is nearest the thumb");
}

fn msg(id: &str, sender: &str, ts: u64) -> Message {
    Message {
        id: id.to_string(),
        sender: sender.to_string(),
        name: sender.to_string(),
        ts,
        text: String::from("x"),
        reply_to: None,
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
    let plan = plan_rows(&list, &Marker::default(), "ada", 0);
    assert_eq!(plan.iter().map(|p| p.head).collect::<Vec<_>>(), vec![true, false, true, true]);
}

#[test]
fn a_new_day_has_a_heading_in_the_local_time_zone() {
    // 23:30 UTC on day 1 is 00:30 on day 2 an hour east
    let late = msg("1", "ada", DAY + 23 * 60 * MIN + 30 * MIN);
    let next = msg("2", "ada", DAY + 23 * 60 * MIN + 40 * MIN);
    let list = [&late, &next];
    let utc = plan_rows(&list, &Marker::default(), "ben", 0);
    assert_eq!(utc[0].day, Some(1));
    let east = plan_rows(&list, &Marker::default(), "ben", 3600);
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
    let plan = plan_rows(&list, &marker, "ada", 0);
    assert_eq!(plan[2].unread_line, Some(2));
    assert!(plan[2].head, "the line also starts a name line");
    assert_eq!(plan.iter().filter(|p| p.unread_line.is_some()).count(), 1);
    let read = plan_rows(&list, &Marker { ts: DAY + 3 * MIN, id: String::from("4") }, "ada", 0);
    assert!(read.iter().all(|p| p.unread_line.is_none()));
}

#[test]
fn a_call_is_never_in_a_run_and_the_reaction_set_is_fixed() {
    let a = msg("1", "ada", DAY);
    let mut b = msg("2", "ada", DAY + MIN);
    b.call = Some(String::from("azlin://meet/x"));
    let c = msg("3", "ada", DAY + 2 * MIN);
    let list = [&a, &b, &c];
    let plan = plan_rows(&list, &Marker::default(), "ben", 0);
    assert_eq!(plan.iter().map(|p| p.head).collect::<Vec<_>>(), vec![true, true, true]);
    assert_eq!(reaction_look("thumb").0, "thumb_up");
    assert_eq!(reaction_look("nonsense").1, "azchat-react-other");
    assert_eq!(REACTIONS.len(), 8);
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
