use super::{merge, same, Merged};

fn card(lines: &[&str]) -> String {
    format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:u1\r\n{}\r\nEND:VCARD\r\n", lines.join("\r\n"))
}

fn event(master: &[&str], more: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:x\r\nBEGIN:VEVENT\r\nUID:e1\r\n{}\r\nEND:VEVENT\r\n{more}END:VCALENDAR\r\n",
        master.join("\r\n")
    )
}

fn both(merged: Merged) -> String {
    match merged {
        Merged::Both(text) => text,
        other => panic!("{other:?}"),
    }
}

const ROBIN: [&str; 4] = ["FN:Robin Weber", "N:Weber;Robin;;;", "TEL;TYPE=CELL:1", "X-UNKNOWN;P=1:kept"];

#[test]
fn spelling_order_and_bookkeeping_are_no_difference() {
    let a = card(&["FN:Robin", "TEL;TYPE=CELL,VOICE:1", "NOTE:a\\, b", "REV:20260101T000000Z"]);
    let b = card(&["REV:20261221T000000Z", "note:a, b", "tel;type=voice;type=cell:1", "FN:Robin"]);
    assert!(same(&a, &b));
    assert!(!same(&a, &card(&["FN:Robin", "TEL;TYPE=CELL,VOICE:2", "NOTE:a\\, b"])));
    assert!(!same(&a, "not a card"));
    // an escaped separator is no separator
    assert!(!same(&card(&["N:We\\;ber;Robin"]), &card(&["N:We;ber;Robin"])));
    assert!(same(&card(&["N:Weber;Robin"]), &card(&["N:Weber;Robin;;;"])));
}

#[test]
fn changes_of_different_fields_are_put_together_and_unknown_lines_stay() {
    let base = card(&ROBIN);
    let mine = base.replace("TEL;TYPE=CELL:1", "TEL;TYPE=CELL:1\r\nTEL;TYPE=WORK:2");
    let theirs = base
        .replace("Robin Weber", "Robin A. Weber")
        .replace("Weber;Robin", "Weber;Robin;A.")
        .replace("X-UNKNOWN;P=1:kept", "X-UNKNOWN;P=1:kept\r\nX-NEW:there");
    let merged = both(merge(Some(&base), &mine, &theirs));
    for line in ["FN:Robin A. Weber\r\n", "TEL;TYPE=CELL:1\r\n", "TEL;TYPE=WORK:2\r\n", "X-UNKNOWN;P=1:kept\r\n", "X-NEW:there\r\n"] {
        assert_eq!(merged.matches(line).count(), 1, "{line:?} in {merged}");
    }
}

#[test]
fn a_phone_added_on_each_side_and_one_taken_out_on_each_side() {
    let base = card(&["FN:R", "TEL:1", "TEL:2", "TEL:3"]);
    let mine = card(&["FN:R", "TEL:2", "TEL:3", "TEL:4"]);
    let theirs = card(&["FN:R", "TEL:1", "TEL:3", "TEL:5"]);
    let merged = both(merge(Some(&base), &mine, &theirs));
    let phones: Vec<&str> = merged.lines().filter(|l| l.starts_with("TEL")).collect();
    assert_eq!(phones.len(), 3, "{merged}");
    for phone in ["TEL:3", "TEL:4", "TEL:5"] {
        assert!(phones.contains(&phone), "{merged}");
    }
}

#[test]
fn one_field_changed_to_two_values_is_a_conflict() {
    let base = card(&ROBIN);
    let mine = base.replace("Robin Weber", "Robin M.");
    let theirs = base.replace("Robin Weber", "Robin T.");
    assert_eq!(merge(Some(&base), &mine, &theirs), Merged::Conflict);
    assert_eq!(merge(Some(&base), &mine, &mine), Merged::Theirs);
    assert_eq!(merge(Some(&base), &base, &theirs), Merged::Theirs);
    // the same phone with two labels
    let mine = base.replace("TEL;TYPE=CELL:1", "TEL;TYPE=HOME:1");
    let theirs = base.replace("TEL;TYPE=CELL:1", "TEL;TYPE=WORK:1");
    assert_eq!(merge(Some(&base), &mine, &theirs), Merged::Conflict);
}

#[test]
fn apples_labels_go_with_their_line_and_groups_do_not_clash() {
    let base = card(&["FN:R"]);
    let mine = card(&["FN:R", "item1.URL:https://mine.example", "item1.X-ABLabel:Blog"]);
    let theirs = card(&["FN:R", "item1.TEL:7", "item1.X-ABLabel:Boat"]);
    let merged = both(merge(Some(&base), &mine, &theirs));
    assert!(merged.contains("item1.TEL:7\r\nitem1.X-ABLabel:Boat\r\n"), "{merged}");
    assert!(merged.contains("item2.URL:https://mine.example\r\nitem2.X-ABLABEL:Blog\r\n"), "{merged}");
    // taken out here: its label goes too
    let gone = both(merge(Some(&theirs), &base, &theirs.replace("FN:R", "FN:R\r\nNOTE:n")));
    assert!(!gone.contains("Boat") && !gone.contains("TEL") && gone.contains("NOTE:n"), "{gone}");
}

#[test]
fn without_a_base_what_differs_is_a_conflict() {
    let a = card(&["FN:R", "TEL:1"]);
    let b = card(&["FN:R", "TEL:2"]);
    let merged = both(merge(None, &a, &b));
    assert!(merged.contains("TEL:1") && merged.contains("TEL:2"));
    assert_eq!(merge(None, &a, &card(&["FN:Somebody else"])), Merged::Conflict);
}

const TIMES: [&str; 3] = ["DTSTART:20261221T090000Z", "DTEND:20261221T100000Z", "RRULE:FREQ=DAILY"];

#[test]
fn an_events_times_are_one_thing() {
    let base = event(&[&TIMES[..], &["SUMMARY:Tea"]].concat(), "");
    let mine = base.replace("20261221T090000Z", "20261221T083000Z");
    let theirs = base.replace("20261221T100000Z", "20261221T110000Z");
    assert_eq!(merge(Some(&base), &mine, &theirs), Merged::Conflict);
    let renamed = base.replace("SUMMARY:Tea", "SUMMARY:Coffee");
    let merged = both(merge(Some(&base), &mine, &renamed));
    assert!(merged.contains("083000Z") && merged.contains("SUMMARY:Coffee"), "{merged}");
}

const MOVED: &str = "BEGIN:VEVENT\r\nUID:e1\r\nRECURRENCE-ID:20261223T090000Z\r\nDTSTART:20261223T120000Z\r\nDTEND:20261223T130000Z\r\nSUMMARY:Tea\r\nEND:VEVENT\r\n";

#[test]
fn single_dates_changed_on_both_sides_are_both_kept() {
    let base = event(&[&TIMES[..], &["SUMMARY:Tea"]].concat(), "");
    let mine = base.replace("SUMMARY:Tea", "SUMMARY:Tea\r\nEXDATE:20261224T090000Z");
    let theirs = event(&[&TIMES[..], &["SUMMARY:Tea", "EXDATE:20261225T090000Z,20261226T090000Z"]].concat(), MOVED);
    let merged = both(merge(Some(&base), &mine, &theirs));
    for text in ["20261224T090000Z", "20261225T090000Z", "20261226T090000Z", "RECURRENCE-ID:20261223T090000Z"] {
        assert_eq!(merged.matches(text).count(), 1, "{text} in {merged}");
    }
}

#[test]
fn a_series_moved_here_and_a_date_of_it_changed_there_is_a_conflict() {
    let base = event(&[&TIMES[..], &["SUMMARY:Tea"]].concat(), "");
    let mine = base.replace("T090000Z", "T080000Z");
    let theirs = event(&[&TIMES[..], &["SUMMARY:Tea"]].concat(), MOVED);
    assert_eq!(merge(Some(&base), &mine, &theirs), Merged::Conflict);
    assert_eq!(merge(Some(&base), &theirs, &mine), Merged::Conflict);
}

#[test]
fn an_answer_of_an_attendee_stands_and_a_person_taken_off_is_off() {
    let base = event(&["SUMMARY:Tea", "ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:ben@example.org", "ATTENDEE:mailto:cem@example.org"], "");
    let theirs = base.replace("NEEDS-ACTION", "ACCEPTED");
    let mine = base.replace("ATTENDEE:mailto:cem@example.org\r\n", "").replace("SUMMARY:Tea", "SUMMARY:Coffee");
    let merged = both(merge(Some(&base), &mine, &theirs));
    assert!(merged.contains("PARTSTAT=ACCEPTED") && !merged.contains("cem@") && merged.contains("Coffee"), "{merged}");
    let without_ben = base.replace("ATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:ben@example.org\r\n", "");
    let merged = both(merge(Some(&base), &without_ben, &theirs));
    assert!(!merged.contains("ben@"), "{merged}");
}

#[test]
fn an_alarm_changed_here_and_a_title_changed_there() {
    let alarm = |t: &str| format!("SUMMARY:Tea\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:{t}\r\nEND:VALARM");
    let base = event(&[&alarm("-PT15M")], "");
    let mine = event(&[&alarm("-PT30M")], "");
    let theirs = base.replace("SUMMARY:Tea", "SUMMARY:Coffee");
    let merged = both(merge(Some(&base), &mine, &theirs));
    assert!(merged.contains("Coffee") && merged.contains("-PT30M") && !merged.contains("-PT15M"), "{merged}");
}

#[test]
fn a_text_that_cannot_be_read_is_never_merged() {
    let good = card(&ROBIN);
    assert_eq!(merge(Some(&good), &good, "BEGIN:VCARD\r\nFN:cut"), Merged::Conflict);
    assert_eq!(merge(Some("BEGIN:VCARD\r\n"), &good, &good.replace("Robin", "R")), Merged::Conflict);
}

/// As Stalwart gives a vCard 3.0 back: as 4.0, with the dates and pictures of 4.0; and a rule with its parts in
/// another order.
#[test]
fn one_value_written_in_two_versions_is_one_value() {
    let old = card(&["FN:R", "BDAY:1987-03-14", "PHOTO;ENCODING=b;TYPE=JPEG:AAAA\r\n BBBB"]);
    let new = card(&["FN:R", "BDAY:19870314", "PHOTO:data:image/jpeg;base64,AAAABBBB"]).replace("3.0", "4.0");
    assert!(same(&old, &new));
    assert!(same(&card(&["BDAY:--03-14"]), &card(&["BDAY:--0314"])));
    assert!(!same(&card(&["BDAY:--03-14"]), &card(&["BDAY:1987-03-14"])));
    assert!(!same(&old, &new.replace("BBBB", "BBBC")));
    let a = event(&["DTSTART:20260101T090000Z", "RRULE:FREQ=YEARLY;BYDAY=-1SU;BYMONTH=3"], "");
    assert!(same(&a, &a.replace("BYDAY=-1SU;BYMONTH=3", "BYMONTH=3;BYDAY=-1SU")));
    assert!(!same(&a, &a.replace("BYMONTH=3", "BYMONTH=4")));
    // so a card whose answer was lost is known again
    assert_eq!(merge(None, &old, &new), Merged::Theirs);
}
