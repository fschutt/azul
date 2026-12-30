use azlin_content::PackName;

use super::*;
use crate::testkit::{at, drop_id, request, request_for, request_id, sender, sent, signatures};

const NOW: u64 = 2_000;

fn known(request: &RequestRow, counted: Counted) -> Known<'_> {
    Known {
        request: Some(request),
        counted,
        same_id: None,
        first: None,
    }
}

fn whole(sent: Sent) -> Coming {
    Coming { sent, first: None }
}

/// The row and the numbers of a file that has to come in.
fn taken(received: Received) -> (DropRow, Counted) {
    match received {
        Received::Now { row, counted } => (row, counted),
        other => panic!("the file should come in, not {other:?}"),
    }
}

/// Forty tenants send, and the request is for three files.
#[test]
fn a_request_takes_no_more_files_and_no_more_bytes_than_its_manager_said() {
    let row = request();
    let mut counted = Counted::default();
    for file in 1..=3 {
        let coming = whole(sent(file, 100));
        counted = taken(receive(known(&row, counted), coming, None, at(NOW))).1;
    }
    let all = Counted {
        files: 3,
        bytes: ByteCount::new(300),
    };
    assert_eq!(counted, all);
    let fourth = receive(known(&row, counted), whole(sent(4, 1)), None, at(NOW));
    assert_eq!(fourth, Received::Refused(Refused::Full(Full::Files)));

    let one = Counted {
        files: 1,
        bytes: ByteCount::new(100),
    };
    let fits = receive(known(&row, one), whole(sent(2, 900)), None, at(NOW));
    assert_eq!(taken(fits).1.bytes, row.request.most_bytes);
    let over = receive(known(&row, one), whole(sent(2, 901)), None, at(NOW));
    assert_eq!(over, Received::Refused(Refused::Full(Full::Bytes)));
    let gigantic = receive(known(&row, one), whole(sent(2, u64::MAX)), None, at(NOW));
    assert_eq!(gigantic, Received::Refused(Refused::Full(Full::Bytes)));
}

/// The manager lowers the limit to one file while two are there.
#[test]
fn a_limit_that_was_lowered_counts_at_once() {
    let mut row = request();
    row.request.most_files = core::num::NonZeroU32::MIN;
    let two = Counted {
        files: 2,
        bytes: ByteCount::new(10),
    };
    let answer = receive(known(&row, two), whole(sent(3, 1)), None, at(NOW));
    assert_eq!(answer, Received::Refused(Refused::Full(Full::Files)));
}

/// The answer was lost. The sender asks again, and in between the request has ended.
#[test]
fn a_file_that_is_sent_twice_is_counted_once() {
    let mut row = request();
    let coming = whole(sent(1, 100));
    let (first, counted) = taken(receive(
        known(&row, Counted::default()),
        coming,
        None,
        at(NOW),
    ));
    row.ended_at = Some(at(NOW + 1));
    let again = Known {
        same_id: Some(&first),
        ..known(&row, counted)
    };
    assert_eq!(
        receive(again, coming, None, at(9_000)),
        Received::Already { row: first }
    );
}

/// Somebody saw the id of a file and sends another file under it.
#[test]
fn the_id_of_a_file_belongs_to_one_file() {
    let row = request();
    let there = DropRow {
        what: whole(sent(1, 100)),
        at: at(NOW),
        counts: Counts::ForGood,
    };
    let others = [
        Sent {
            length: 101,
            ..sent(1, 100)
        },
        Sent {
            hash: PackName::from_bytes([8; 32]),
            ..sent(1, 100)
        },
    ];
    let later = Coming {
        sent: sent(1, 100),
        first: Some(drop_id(7)),
    };
    for coming in others.map(whole).into_iter().chain([later]) {
        let asked = Known {
            same_id: Some(&there),
            ..known(&row, Counted::default())
        };
        assert_eq!(
            receive(asked, coming, None, at(NOW)),
            Received::Refused(Refused::IdTaken)
        );
    }
}

#[test]
fn a_file_after_the_end_stays_outside() {
    let mut row = request();
    let coming = whole(sent(1, 100));
    let ask =
        |row: &RequestRow, now| receive(known(row, Counted::default()), coming, None, at(now));
    taken(ask(&row, 4_999));
    assert_eq!(ask(&row, 5_000), Received::Refused(Refused::Over));
    row.request.expires = None;
    taken(ask(&row, u64::MAX));
    row.ended_at = Some(at(1_500));
    assert_eq!(ask(&row, NOW), Received::Refused(Refused::Over));
    let nowhere = Known {
        request: None,
        ..known(&row, Counted::default())
    };
    assert_eq!(
        receive(nowhere, coming, None, at(NOW)),
        Received::Refused(Refused::NoRequest)
    );
}

/// Only the mail server of the company may drop files into "Inbox".
#[test]
fn a_file_from_another_key_stays_outside() {
    let (mail_server, stranger) = (sender(1), sender(2));
    let row = request_for(&mail_server);
    let file = sent(1, 100);
    let ask = |signed: Option<&SignatureSet>| {
        receive(
            known(&row, Counted::default()),
            whole(file),
            signed,
            at(NOW),
        )
    };
    taken(ask(Some(&signatures(&file, &mail_server))));
    let refused = Received::Refused(Refused::NotFromTheSender);
    assert_eq!(ask(None), refused);
    assert_eq!(ask(Some(&signatures(&file, &stranger))), refused);
    // his own signature, under another file of his: longer, with other bytes, or for another request
    for other in [
        sent(1, 101),
        sent(2, 100),
        Sent {
            hash: PackName::from_bytes([8; 32]),
            ..file
        },
        Sent {
            request: request_id(2),
            ..file
        },
    ] {
        assert_eq!(ask(Some(&signatures(&other, &mail_server))), refused);
    }
}

/// A film in three pieces is one file. A piece whose first one nobody has seen stays outside.
#[test]
fn a_file_of_several_pieces_is_one_file() {
    let mut row = request();
    row.request.most_bytes = ByteCount::mib(100);
    let two_files = Counted {
        files: 2,
        bytes: ByteCount::mib(1),
    };
    let long = 4 * 1024 * 1024;
    let film = receive(known(&row, two_files), whole(sent(1, long)), None, at(NOW));
    let (first, counted) = taken(film);
    assert_eq!(
        counted,
        Counted {
            files: 3,
            bytes: ByteCount::mib(5)
        }
    );
    let later = Coming {
        sent: sent(2, long),
        first: Some(drop_id(1)),
    };
    let asked = Known {
        first: Some(&first),
        ..known(&row, counted)
    };
    let (second, counted) = taken(receive(asked, later, None, at(NOW)));
    assert_eq!(
        counted,
        Counted {
            files: 3,
            bytes: ByteCount::mib(9)
        }
    );

    let no_first = Received::Refused(Refused::NoFirst);
    assert_eq!(
        receive(known(&row, counted), later, None, at(NOW)),
        no_first
    );
    // a later piece is no first one, and neither is the first one of another request
    let third = Coming {
        sent: sent(3, 1),
        first: Some(drop_id(2)),
    };
    let asked = Known {
        first: Some(&second),
        ..known(&row, counted)
    };
    assert_eq!(receive(asked, third, None, at(NOW)), no_first);
    let elsewhere = Sent {
        request: request_id(2),
        ..first.what.sent
    };
    let elsewhere = DropRow {
        what: whole(elsewhere),
        ..first
    };
    let asked = Known {
        first: Some(&elsewhere),
        ..known(&row, counted)
    };
    assert_eq!(receive(asked, later, None, at(NOW)), no_first);
}

/// Somebody puts one file into a request and then pieces of one byte, which are no files.
#[test]
fn millions_of_tiny_pieces_do_not_fit_into_a_request() {
    let mut row = request();
    row.request.most_bytes = ByteCount::mib(100);
    let (first, mut counted) = taken(receive(
        known(&row, Counted::default()),
        whole(sent(1, 1)),
        None,
        at(NOW),
    ));
    let mut came = 0;
    loop {
        let tiny = Coming {
            sent: sent(2, 1),
            first: Some(drop_id(1)),
        };
        let asked = Known {
            first: Some(&first),
            ..known(&row, counted)
        };
        match receive(asked, tiny, None, at(NOW)) {
            Received::Now { counted: more, .. } => counted = more,
            other => {
                assert_eq!(other, Received::Refused(Refused::Full(Full::Bytes)));
                break;
            }
        }
        came += 1;
        assert!(
            came < 100,
            "a request for 100 MiB takes more than 99 tiny pieces"
        );
    }
    assert_eq!(came, 99);
}

/// The mail server fills the request of a mailbox. A device takes the mails out, and the next ones come in.
#[test]
fn a_mailbox_that_is_emptied_takes_mail_again() {
    let mail_server = sender(1);
    let row = request_for(&mail_server);
    let ask = |mail: u8, counted| {
        let mail = sent(mail, 300);
        let signed = signatures(&mail, &mail_server);
        receive(known(&row, counted), whole(mail), Some(&signed), at(NOW))
    };
    let mut counted = Counted::default();
    let mut mails = Vec::new();
    for mail in 1..=3 {
        let (row, more) = taken(ask(mail, counted));
        mails.push(row);
        counted = more;
    }
    assert_eq!(
        ask(4, counted),
        Received::Refused(Refused::Full(Full::Files))
    );
    let emptied = mails
        .iter()
        .fold(counted, |counted, mail| mail.taken_out(counted));
    assert_eq!(emptied, Counted::default());
    assert_eq!(taken(ask(4, mails[0].taken_out(counted))).1, counted);
}

/// Somebody with the address fills a request, a device empties it, and he waits for that.
#[test]
fn a_stranger_does_not_get_the_space_back_by_waiting() {
    let row = request();
    let (file, counted) = taken(receive(
        known(&row, Counted::default()),
        whole(sent(1, 1_000)),
        None,
        at(NOW),
    ));
    let emptied = file.taken_out(counted);
    assert_eq!(emptied, counted);
    let again = receive(known(&row, emptied), whole(sent(2, 1)), None, at(NOW + 9));
    assert_eq!(again, Received::Refused(Refused::Full(Full::Bytes)));
}
