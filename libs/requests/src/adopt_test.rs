use super::*;
use crate::testkit::{at, drop_id, request, request_for, sender, sent, signatures};

fn listed(drop: u8, length: u64, came: u64) -> Listed {
    Listed {
        sent: sent(drop, length),
        first: None,
        at: at(came),
    }
}

fn ask(row: &RequestRow, listed: &Listed) -> Adopted {
    adopt(Some(row), Counted::default(), Noted::No, listed, None)
}

/// A server that was taken over takes files from somebody else and lists them as mail of the company.
#[test]
fn a_server_slips_no_file_into_the_inbox() {
    let mail_server = sender(1);
    let row = request_for(&mail_server);
    let file = listed(1, 100, 2_000);
    let ask = |signed: Option<&SignatureSet>| {
        adopt(Some(&row), Counted::default(), Noted::No, &file, signed)
    };
    let one = Counted {
        files: 1,
        bytes: ByteCount::new(100),
    };
    assert_eq!(
        ask(Some(&signatures(&file.sent, &mail_server))),
        Adopted::TakeIn(one)
    );
    assert_eq!(ask(None), Adopted::ByHand(WhyByHand::NotSigned));
    let another = signatures(&file.sent, &sender(2));
    assert_eq!(
        ask(Some(&another)),
        Adopted::ByHand(WhyByHand::SignedByAnother)
    );
}

/// The end of a request is in the list. When a file came, only a server says: one that was taken over says
/// "the day before".
#[test]
fn nothing_comes_in_by_itself_after_the_end() {
    let mut row = request();
    row.ended_at = Some(at(3_000));
    let day_before = listed(1, 100, 2_999);
    assert_eq!(ask(&row, &day_before), Adopted::ByHand(WhyByHand::Ended));
}

/// Forty tenants had until Friday, and the landlord looks on Monday.
#[test]
fn a_file_that_came_in_time_is_taken_in_later() {
    let row = request();
    let one = Counted {
        files: 1,
        bytes: ByteCount::new(100),
    };
    assert_eq!(ask(&row, &listed(1, 100, 4_999)), Adopted::TakeIn(one));
    assert_eq!(
        ask(&row, &listed(1, 100, 5_000)),
        Adopted::ByHand(WhyByHand::TooLate)
    );
}

#[test]
fn a_request_that_the_list_does_not_name_brings_nothing_in() {
    let file = listed(1, 100, 2_000);
    let ask = |row: Option<&RequestRow>| adopt(row, Counted::default(), Noted::No, &file, None);
    assert_eq!(ask(None), Adopted::ByHand(WhyByHand::NoRequest));
    let mut another = request();
    another.request.request = crate::testkit::request_id(2);
    assert_eq!(ask(Some(&another)), Adopted::ByHand(WhyByHand::NoRequest));
}

/// A device took the file in and deleted it. Then somebody brings back an old disk of a server.
#[test]
fn a_file_that_was_taken_in_once_does_not_come_again() {
    let mut row = request();
    let file = listed(1, 100, 2_000);
    let again = |row: &RequestRow| adopt(Some(row), Counted::default(), Noted::Done, &file, None);
    assert_eq!(again(&row), Adopted::DeleteAgain);
    // nobody is asked about it, whatever became of the request
    row.ended_at = Some(at(3_000));
    assert_eq!(again(&row), Adopted::DeleteAgain);
}

/// The servers let five files into a request for three.
#[test]
fn a_device_counts_for_itself() {
    let mut row = request();
    row.request.most_bytes = ByteCount::mib(2);
    let mut before = Counted::default();
    for file in 1..=3 {
        match adopt(
            Some(&row),
            before,
            Noted::No,
            &listed(file, 10, 2_000),
            None,
        ) {
            Adopted::TakeIn(counted) => before = counted,
            other => panic!("file {file} should come in, not {other:?}"),
        }
    }
    let fourth = adopt(Some(&row), before, Noted::No, &listed(4, 10, 2_000), None);
    assert_eq!(fourth, Adopted::ByHand(WhyByHand::Full(Full::Files)));
    let piece = Listed {
        first: Some(drop_id(3)),
        ..listed(5, 10, 2_000)
    };
    let more = adopt(Some(&row), before, Noted::No, &piece, None);
    let counted = Counted {
        files: 3,
        bytes: ByteCount::new(30 + 1024 * 1024),
    };
    assert_eq!(more, Adopted::TakeIn(counted));
}
