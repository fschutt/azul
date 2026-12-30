//! The judgement of the end-to-end tests: each way in which a storage can lose or tear something has to be
//! called by its name, or a run with 50 kills would say nothing.

use super::*;

fn head(number: u64) -> Head {
    Head {
        number,
        hash: format!("{number:096x}"),
    }
}

fn read(head: Option<&Head>) -> Shown<'_> {
    Shown::Read(head)
}

/// A ledger of one client that sealed the pack 1 and heard `told` after it.
fn after(told: &[Told]) -> Ledger {
    let mut ledger = Ledger::default();
    let sealed = Told::Sealed {
        pack: 1,
        id: "ab".to_string(),
        bytes: 4,
    };
    for told in std::iter::once(&sealed).chain(told) {
        ledger.hear(told, Path::new("/kept")).unwrap();
    }
    ledger
}

const COMMITTED: Told = Told::Committed { pack: 1 };
const STORED: Told = Told::Stored { pack: 1 };

#[test]
fn a_confirmed_pack_has_to_be_there_byte_for_byte() {
    let differs = Found::Differs {
        at: 2,
        found: 4,
        sent: 4,
    };
    let unreadable = Found::Unreadable("retry_after".to_string());
    for found in [Found::NotThere, differs, unreadable] {
        let judged = after(&[STORED, COMMITTED]).judge_pack(1, &found, Up::All);
        assert!(
            matches!(judged, Err(Wrong::Lost(_))),
            "{found:?}: {judged:?}"
        );
        let judged = after(&[STORED]).judge_pack(1, &found, Up::All);
        match found {
            Found::NotThere => assert_eq!(judged, Ok(Outcome::NotThere)),
            _ => assert!(
                matches!(judged, Err(Wrong::Torn(_))),
                "{found:?}: {judged:?}"
            ),
        }
    }
    assert_eq!(
        after(&[COMMITTED]).judge_pack(1, &Found::Same, Up::All),
        Ok(Outcome::Kept)
    );
}

/// A pack that a reader has seen is there for everybody from then on, also when its writer never got the
/// answer. The same holds for a head.
#[test]
fn what_was_seen_once_may_not_be_gone_the_next_time() {
    let mut ledger = after(&[]);
    assert_eq!(
        ledger.judge_pack(1, &Found::Same, Up::All),
        Ok(Outcome::ThereUnconfirmed)
    );
    let judged = ledger.judge_pack(1, &Found::NotThere, Up::All);
    assert!(matches!(judged, Err(Wrong::Lost(_))), "{judged:?}");

    let mut ledger = after(&[Told::HeadAsked { head: head(1) }]);
    let mut judge = |found: Option<&Head>| ledger.judge_head(read(found), Up::All);
    assert_eq!(judge(None), Ok(HeadIs::Right));
    assert_eq!(judge(Some(&head(1))), Ok(HeadIs::Right));
    assert_eq!(judge(None), Ok(HeadIs::Late));
}

#[test]
fn the_head_is_the_confirmed_one_or_the_one_that_was_asked_for() {
    let moved = [
        Told::HeadAsked { head: head(1) },
        Told::HeadMoved { head: head(1) },
        Told::HeadAsked { head: head(2) },
    ];
    for may in [1, 2] {
        let judged = after(&moved).judge_head(read(Some(&head(may))), Up::All);
        assert_eq!(judged, Ok(HeadIs::Right));
    }
    let same_number = Head {
        number: 2,
        hash: "00".to_string(),
    };
    for never in [head(3), same_number] {
        let judged = after(&moved).judge_head(read(Some(&never)), Up::All);
        assert!(
            matches!(judged, Err(Wrong::Head(_))),
            "{never:?}: {judged:?}"
        );
    }
    // once the second one is confirmed, the first one is the past
    let mut ledger = after(&moved);
    ledger
        .hear(&Told::HeadMoved { head: head(2) }, Path::new("/kept"))
        .unwrap();
    let mut judge = |found: Option<&Head>| ledger.judge_head(read(found), Up::All);
    for past in [None, Some(&head(1))] {
        assert_eq!(judge(past), Ok(HeadIs::Late), "{past:?}");
    }
    assert_eq!(judge(Some(&head(2))), Ok(HeadIs::Right));
}

/// While a node is down the entry of a head may wait for it. The number may not: it is right, late or wrong as
/// ever. And once all nodes run, the entry has to be there.
#[test]
fn a_head_without_its_entry_is_excused_by_a_node_that_is_down_and_its_number_is_not() {
    let moved = [
        Told::HeadAsked { head: head(1) },
        Told::HeadMoved { head: head(1) },
        Told::HeadAsked { head: head(2) },
    ];
    let judge = |number, up| after(&moved).judge_head(Shown::Unread { number }, up);
    for may in [1, 2] {
        assert_eq!(judge(may, Up::AllButOne), Ok(HeadIs::Right));
        let judged = judge(may, Up::All);
        assert!(matches!(judged, Err(Wrong::Lost(_))), "{judged:?}");
    }
    let judged = judge(3, Up::AllButOne);
    assert!(matches!(judged, Err(Wrong::Head(_))), "{judged:?}");

    // the second one was seen, so the first one is the past from then on
    let mut ledger = after(&moved);
    let mut judge = |number| ledger.judge_head(Shown::Unread { number }, Up::AllButOne);
    assert_eq!(judge(2), Ok(HeadIs::Right));
    assert_eq!(judge(1), Ok(HeadIs::Late));
}

/// The client library says nothing of an older entry that it cannot open, so the line of the client is all that
/// the test hears of it.
#[test]
fn other_bytes_for_an_entry_of_the_log_are_a_loss() {
    let mut ledger = after(&[STORED, COMMITTED]);
    let told = Told::EntryDamaged {
        number: 3,
        why: "a byte has changed".to_string(),
    };
    let judged = ledger.hear(&told, Path::new("/kept"));
    assert!(matches!(judged, Err(Wrong::Lost(_))), "{judged:?}");
}

/// Only "not now" is excused by a node that is down. "Not there" and other bytes are not.
#[test]
fn a_node_that_is_down_excuses_a_pause_and_no_loss() {
    let unreadable = Found::Unreadable("retry_after".to_string());
    for told in [&[COMMITTED][..], &[]] {
        let judged = after(told).judge_pack(1, &unreadable, Up::AllButOne);
        assert_eq!(judged, Ok(Outcome::WaitsForItsNode));
    }
    let cut = Found::Differs {
        at: 1,
        found: 1,
        sent: 4,
    };
    for found in [Found::NotThere, cut] {
        let judged = after(&[COMMITTED]).judge_pack(1, &found, Up::AllButOne);
        assert!(
            matches!(judged, Err(Wrong::Lost(_))),
            "{found:?}: {judged:?}"
        );
    }
}

#[test]
fn a_second_process_that_hears_stored_again_takes_nothing_back() {
    let mut ledger = after(&[COMMITTED, STORED]);
    assert!(ledger.judge_pack(1, &Found::NotThere, Up::All).is_err());
    let other = Told::Sealed {
        pack: 1,
        id: "cd".to_string(),
        bytes: 4,
    };
    let judged = ledger.hear(&other, Path::new("/kept"));
    assert!(matches!(judged, Err(Wrong::Story(_))), "{judged:?}");
    let judged = ledger.hear(&Told::Committed { pack: 9 }, Path::new("/kept"));
    assert!(matches!(judged, Err(Wrong::Story(_))), "{judged:?}");
}

#[test]
fn two_files_are_compared_to_the_last_byte() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let sent = file("sent", b"0123456789");
    let with = |name, bytes: &[u8]| Found::compare(&sent, &file(name, bytes)).unwrap();
    assert_eq!(with("same", b"0123456789"), Found::Same);
    let last = Found::Differs {
        at: 9,
        found: 10,
        sent: 10,
    };
    assert_eq!(with("last", b"012345678X"), last);
    let cut = Found::Differs {
        at: 4,
        found: 4,
        sent: 10,
    };
    assert_eq!(with("cut", b"0123"), cut);
    let longer = Found::Differs {
        at: 10,
        found: 11,
        sent: 10,
    };
    assert_eq!(with("longer", b"0123456789a"), longer);
    assert!(Found::compare(&sent, &dir.path().join("none")).is_err());
}
