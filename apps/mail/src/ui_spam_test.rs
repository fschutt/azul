//! File > Info > Spam check: what the page does with a look, and with the person's decisions.

use super::*;
use crate::{spam::Reason, spam_run::Scanned};

fn row(folder: &str, uid: u32, address: &str, suggestion: Suggestion) -> Row {
    Row {
        folder: folder.to_string(),
        uid,
        address: address.to_string(),
        from: format!("Someone <{address}>"),
        subject: format!("Message {uid}"),
        suggestion,
        reasons: vec![Reason::ServerMarked],
    }
}

fn page_with(rows: Vec<Row>) -> Page {
    Page {
        rows,
        ..Page::new("ada@example.org")
    }
}

#[test]
fn what_a_look_found_is_the_pages_and_the_look_is_over() {
    let _words = crate::l10n::in_english();
    let mut page = Page {
        looking: true,
        ..Page::new("ada@example.org")
    };
    let mut learned = Learned::default();
    learned.moved("pill@spam.example", true);
    page.found(Looked {
        learned: Ok(learned.clone()),
        rows: Ok(Scanned { rows: vec![row("inbox", 2, "pill@spam.example", Suggestion::ToJunk)], left_out: vec![LeftOut::Older, LeftOut::NotHere(2)] }),
    });
    assert!(!page.looking);
    assert_eq!(page.learned, learned);
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.left_out, [LeftOut::Older, LeftOut::NotHere(2)]);
    assert!(page.unreadable.is_none() && page.notice.is_empty());
}

#[test]
fn a_list_of_senders_that_cannot_be_used_is_said_and_keeps_the_page_empty() {
    let _words = crate::l10n::in_english();
    let mut page = page_with(vec![row("inbox", 2, "pill@spam.example", Suggestion::ToJunk)]);
    page.found(Looked {
        learned: Err(String::from("not a list of senders")),
        rows: Ok(Scanned::default()),
    });
    assert_eq!(page.unreadable.as_deref(), Some("not a list of senders"));
    assert!(page.rows.is_empty());
    // The next look finds the file mended.
    page.found(Looked {
        learned: Ok(Learned::default()),
        rows: Ok(Scanned::default()),
    });
    assert!(page.unreadable.is_none());
}

#[test]
fn a_look_that_failed_says_why_and_lists_nothing() {
    let _words = crate::l10n::in_english();
    let mut page = page_with(vec![row("inbox", 2, "pill@spam.example", Suggestion::ToJunk)]);
    page.found(Looked {
        learned: Ok(Learned::default()),
        rows: Err(String::from("an index cannot be read")),
    });
    assert!(page.rows.is_empty());
    assert_eq!(page.notice, "The mail could not be checked: an index cannot be read");
}

#[test]
fn a_decided_suggestion_leaves_the_list_once_and_only_that_one() {
    let mut page = page_with(vec![
        row("inbox", 2, "a@spam.example", Suggestion::ToJunk),
        row("spam", 2, "b@example.net", Suggestion::ToInbox),
        row("inbox", 3, "c@spam.example", Suggestion::ToJunk),
    ]);
    assert_eq!(page.take("spam", 2).map(|r| r.address), Some(String::from("b@example.net")), "uid 2 of Junk, not of the Inbox");
    assert!(page.take("spam", 2).is_none(), "it is gone");
    assert_eq!(page.rows.iter().map(|r| (r.folder.as_str(), r.uid)).collect::<Vec<_>>(), [("inbox", 2), ("inbox", 3)]);
}

#[test]
fn following_a_suggestion_remembers_the_sender_either_way() {
    let mut page = page_with(Vec::new());
    let json = page.remember(&row("inbox", 2, "pill@spam.example", Suggestion::ToJunk));
    assert!(page.learned.block.contains("pill@spam.example") && page.learned.allow.is_empty());
    assert!(json.contains("pill@spam.example"), "{json}");
    page.remember(&row("spam", 1, "ada@example.net", Suggestion::ToInbox));
    assert!(page.learned.allow.contains("ada@example.net"));
    // A sender moved out of Junk after being moved into it is mail from then on.
    page.remember(&row("spam", 3, "pill@spam.example", Suggestion::ToInbox));
    assert!(page.learned.allow.contains("pill@spam.example") && !page.learned.block.contains("pill@spam.example"));
}

#[test]
fn every_reason_the_page_can_show_is_a_key_of_the_resources() {
    let _words = crate::l10n::in_english();
    for reason in [
        Reason::SenderAllowed,
        Reason::SenderBlocked,
        Reason::ServerMarked,
        Reason::ScoreVeryHigh,
        Reason::ScoreHigh,
        Reason::ScoreLow,
        Reason::DmarcFail,
        Reason::SpfFail,
        Reason::DkimFail,
        Reason::Pretends,
        Reason::Odd(crate::phish::Sign::Resembles),
        Reason::Odd(crate::phish::Sign::Model),
    ] {
        let said = t(reason.key());
        assert!(!said.is_empty() && said != reason.key(), "{reason:?} has no words");
    }
}
