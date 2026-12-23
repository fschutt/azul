//! The showcase mail of the sample account: it reads as mail, it is dated from today, and nothing
//! in it is real.

use super::*;
use crate::{
    listing::{date_group, local_day, DateGroup},
    message,
};
use chrono::{FixedOffset, Utc};

/// 2026-12-05, a Saturday, in a zone two hours east of UTC.
fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 5).expect("a day")
}

fn zone() -> FixedOffset {
    FixedOffset::east_opt(2 * 3600).expect("a zone")
}

fn all() -> Vec<Mail> {
    mails(today(), &zone(), "en")
}

#[test]
fn every_message_reads_as_mail() {
    for (i, mail) in all().iter().enumerate() {
        let view = message::parse_view(&mail.bytes).unwrap_or_else(|| panic!("message {i} is no message"));
        assert!(!view.subject.is_empty() && !view.from.is_empty(), "message {i}");
        assert!(view.to.contains("ada@example.org"), "message {i}: {}", view.to);
        assert!(!view.text.trim().is_empty(), "message {i} has no text");
        assert!(!view.date.is_empty(), "message {i} has no date");
    }
}

#[test]
fn the_ids_are_all_different() {
    let ids: Vec<String> = all()
        .iter()
        .map(|mail| message::parse_view(&mail.bytes).expect("a message").message_id)
        .collect();
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "{ids:?}");
}

#[test]
fn the_list_starts_with_today_then_yesterday_and_is_newest_first() {
    let days: Vec<NaiveDate> = all()
        .iter()
        .map(|mail| {
            let view = message::parse_view(&mail.bytes).expect("a message");
            local_day(&view.date, &zone()).expect("a date")
        })
        .collect();
    let groups: Vec<DateGroup> = days.iter().map(|day| date_group(*day, today())).collect();
    assert_eq!(&groups[..3], &[DateGroup::Today; 3], "three messages today");
    assert_eq!(&groups[3..6], &[DateGroup::Yesterday; 3], "three messages yesterday");
    let seconds: Vec<i64> = all()
        .iter()
        .map(|mail| {
            let view = message::parse_view(&mail.bytes).expect("a message");
            chrono::DateTime::parse_from_rfc3339(&view.date).expect("a date").timestamp()
        })
        .collect();
    assert!(seconds.windows(2).all(|pair| pair[0] > pair[1]), "newest first: {seconds:?}");
}

#[test]
fn the_dates_follow_today_not_a_fixed_day() {
    let later = NaiveDate::from_ymd_opt(2027, 3, 14).expect("a day");
    let view = message::parse_view(&mails(later, &Utc, "en").first().expect("a message").bytes).expect("a message");
    assert!(view.date.starts_with("2027-03-14"), "{}", view.date);
}

#[test]
fn some_are_read_some_flagged_and_three_carry_an_attachment() {
    let mails = all();
    let read = mails.iter().filter(|m| m.flags.iter().any(|f| f == "\\Seen")).count();
    let flagged = mails.iter().filter(|m| m.flags.iter().any(|f| f == "\\Flagged")).count();
    assert!(read > 0 && read < mails.len(), "a mixed inbox: {read} of {} read", mails.len());
    assert_eq!(flagged, 2);
    let with_attachment: Vec<String> = mails
        .iter()
        .filter_map(|m| message::parse_view(&m.bytes).expect("a message").attachments.first().map(|a| a.name.clone()))
        .collect();
    assert_eq!(
        with_attachment,
        vec!["invoice-2026-11.pdf", "catalogue-proof.pdf", "lake-photos.txt"]
    );
}

#[test]
fn a_thread_answers_itself() {
    let subjects: Vec<String> = all()
        .iter()
        .map(|m| message::parse_view(&m.bytes).expect("a message").subject)
        .collect();
    let thread = subjects.iter().filter(|s| s.contains("Spring catalogue")).count();
    assert_eq!(thread, 2, "{subjects:?}");
}

#[test]
fn every_address_is_in_a_domain_kept_for_examples() {
    for mail in all() {
        let view = message::parse_view(&mail.bytes).expect("a message");
        for line in [&view.from, &view.to] {
            let address = line.rsplit('<').next().unwrap_or("").trim_end_matches('>');
            let domain = address.rsplit('@').next().unwrap_or("");
            assert!(
                ["example.org", "example.com", "example.net"]
                    .iter()
                    .any(|kept| domain == *kept || domain.ends_with(&format!(".{kept}"))),
                "{line}"
            );
        }
    }
}

#[test]
fn the_attachment_decodes_to_its_text() {
    let mail = all().into_iter().nth(2).expect("the invoice");
    let parts = message::attachment_parts(&mail.bytes);
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].name, "invoice-2026-11.pdf");
    assert_eq!(parts[0].mime_type, "application/pdf");
    assert_eq!(
        String::from_utf8(parts[0].bytes.clone()).expect("text"),
        "invoice-2026-11.pdf: a file of the sample mailbox. It holds nothing.\n"
    );
}

#[test]
fn the_inbox_is_there_in_german_too_and_reads_as_mail() {
    let german = mails(today(), &zone(), "de-DE");
    assert_eq!(german.len(), all().len());
    for (mail, english) in german.iter().zip(all()) {
        let view = message::parse_view(&mail.bytes).expect("a message");
        let other = message::parse_view(&english.bytes).expect("a message");
        assert!(view.subject != other.subject && view.text != other.text, "{}", view.subject);
        assert!(!view.subject.contains("=?") && !view.from.contains("=?"), "{}: {}", view.from, view.subject);
        assert_eq!((view.date, mail.flags.clone()), (other.date, english.flags), "{}", view.subject);
    }
    let offer = message::parse_view(&german[0].bytes).expect("a message");
    assert_eq!(offer.subject, "Angebot f\u{fc}r Q4");
}
