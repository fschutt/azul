//! What the leader remembers of the pieces that went out. That the counts reach the log is tested with the visitors.

use azlin_registry::dispatch::links::sent::Limits;

use super::*;

const ACCOUNT: AccountId = AccountId::from_bytes([1; 16]);

fn at(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(seconds)
}

fn link(n: u8) -> PublicLinkId {
    PublicLinkId::from_bytes([1, 2, 3, 4, 5, 6, 7, n]).unwrap()
}

fn credential(n: u8) -> CredentialNonce {
    CredentialNonce::from_bytes([n; 16])
}

/// A link with three files, and a piece with the ends of some of them.
fn ends(ends: &[usize]) -> Shows {
    Shows {
        limits: Limits {
            downloads: Downloads::Numbered,
            bytes: None,
        },
        stands: Stands::Open,
        changed: 1,
        things: 3,
        ends: ends.to_vec(),
    }
}

fn piece(n: u8) -> Told {
    Told {
        object: vec![n],
        from: 0,
        to: 10,
        whole: 10,
    }
}

fn some_bytes(bytes: u64) -> Tally {
    Tally {
        bytes: ByteCount::new(bytes),
        downloads: 0,
    }
}

/// RED when a visitor who reads one file three times has "downloaded" the link, or when one who began at the end never has.
#[test]
fn a_download_is_complete_when_each_file_was_had_in_any_order() {
    let mut sent = Sent::new();
    let him = credential(1);
    let mut gets = |n: u8, now| sent.step(him, &ends(&[usize::from(n)]), &piece(n), at(now));
    assert_eq!(gets(2, 10), Step::GoesOn);
    assert_eq!(gets(2, 11), Step::GoesOn);
    assert_eq!(gets(0, 12), Step::GoesOn);
    assert_eq!(gets(1, 13), Step::Complete);
}

/// RED when two people who have half of the files each are one download.
#[test]
fn what_one_visitor_has_had_is_nothing_that_another_one_has() {
    let mut sent = Sent::new();
    let step = sent.step(credential(1), &ends(&[0, 1]), &piece(0), at(10));
    assert_eq!(step, Step::GoesOn);
    let step = sent.step(credential(2), &ends(&[2]), &piece(2), at(10));
    assert_eq!(step, Step::GoesOn);
}

/// The last piece gets lost on its way, and he asks for it once more. RED when that costs him a second download, or when his next one is free.
#[test]
fn the_last_piece_that_comes_twice_is_one_download() {
    let mut sent = Sent::new();
    let him = credential(1);
    let all = ends(&[0, 1, 2]);
    assert_eq!(sent.step(him, &all, &piece(1), at(10)), Step::Complete);
    sent.had_all(him, &all, &piece(1), at(10));
    assert_eq!(sent.step(him, &all, &piece(1), at(11)), Step::Again);
    // he begins anew with something else
    let step = sent.step(him, &ends(&[0]), &piece(0), at(12));
    assert_eq!(step, Step::GoesOn);
    let step = sent.step(him, &ends(&[1, 2]), &piece(2), at(13));
    assert_eq!(step, Step::Complete);
}

/// Ten gigabytes take longer than a quarter of an hour, and for each further one he gets a new credential. RED when his download is forgotten with
/// the old one: then a link for one download is never used up by a large file.
#[test]
fn a_new_credential_goes_on_with_the_same_download() {
    let mut sent = Sent::new();
    let step = sent.step(credential(1), &ends(&[0]), &piece(0), at(10));
    assert_eq!(step, Step::GoesOn);
    let quarter = CREDENTIAL_TTL.as_secs();
    for n in 1..5 {
        let now = at(u64::from(n) * (quarter - 1));
        sent.goes_on(&credential(n), credential(n + 1), now);
    }
    let now = at(5 * (quarter - 1));
    let step = sent.step(credential(5), &ends(&[1, 2]), &piece(2), now);
    assert_eq!(step, Step::Complete);
}

/// The maker shows other files under the same link. RED when somebody who has had the old ones has "had" the new ones too.
#[test]
fn a_link_that_shows_other_files_begins_anew() {
    let mut sent = Sent::new();
    let him = credential(1);
    sent.step(him, &ends(&[0, 1]), &piece(0), at(10));
    let other = Shows {
        changed: 2,
        ..ends(&[2])
    };
    assert_eq!(sent.step(him, &other, &piece(2), at(11)), Step::GoesOn);
}

/// RED when each visitor of a public picture costs an entry of the log, or when what waited is written by nobody.
#[test]
fn the_links_of_an_account_wait_for_one_entry() {
    let mut sent = Sent::new();
    let went = |sum: &[(u8, u64)]| {
        let went = sum.iter().map(|(n, bytes)| some_bytes(*bytes).of(link(*n)));
        went.collect::<Vec<_>>()
    };
    let mut tells = |n: u8, now: u64| {
        let (left, due) = sent.waits(ACCOUNT, link(n), some_bytes(7), None, at(now));
        assert_eq!(left, Left::Some);
        due
    };
    // the first one waits for no other one: somebody looks at the list of his links a moment later
    assert_eq!(tells(1, 100), Due::Now(went(&[(1, 7)])));
    assert_eq!(tells(1, 103), Due::In(7));
    assert_eq!(tells(1, 104), Due::WithAnother);
    assert_eq!(tells(2, 105), Due::WithAnother);
    // the server that was asked to come back has stopped, and the next visitor does it
    assert_eq!(tells(2, 110), Due::Now(went(&[(1, 14), (2, 14)])));
    assert_eq!(tells(1, 111), Due::In(9));
    assert_eq!(sent.all_that_waits(&ACCOUNT, at(120)), went(&[(1, 7)]));
    assert_eq!(sent.all_that_waits(&ACCOUNT, at(120)), Vec::new());
}

/// RED when a link gives more bytes than its maker has allowed because the other pieces wait for their entry.
#[test]
fn what_waits_counts_against_the_limit_of_a_link() {
    let mut sent = Sent::new();
    let left = Some(ByteCount::new(100));
    let mut tells = |bytes, now| sent.waits(ACCOUNT, link(1), some_bytes(bytes), left, at(now));
    let (first, _) = tells(30, 100);
    assert_eq!(first, Left::Some);
    // that one was written, and the row that was read now does not say it yet: the limit is looked at with what waits
    let (second, due) = tells(60, 101);
    assert_eq!((second, due), (Left::Some, Due::In(9)));
    let (third, due) = tells(60, 102);
    assert_eq!(third, Left::TooLittle);
    // from then on the row says it to every server
    assert_eq!(due, Due::Now(vec![some_bytes(120).of(link(1))]));
}

/// RED when somebody with ten thousand links fills the memory of the leader.
#[test]
fn only_some_links_of_an_account_wait() {
    let mut sent = Sent::new();
    sent.waits(ACCOUNT, link(255), some_bytes(1), None, at(100));
    let mut written = 0;
    for n in 0..=LINKS_WAIT {
        let n = u8::try_from(n).unwrap();
        let (_, due) = sent.waits(ACCOUNT, link(n), some_bytes(1), None, at(101));
        if let Due::Now(went) = due {
            written += went.len();
        }
    }
    assert_eq!(written, LINKS_WAIT + 1);
}
