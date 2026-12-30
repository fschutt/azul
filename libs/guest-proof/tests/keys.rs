//! To which key something may be sealed for somebody of another account. The servers say which entry named it, and only a
//! device of the person herself can have signed that entry.

mod common;

use azlin_chain::{Signed, TeamHead};
use azlin_guest_proof::testkit::{answer, device, member, Company, Servers, A_WEEK};
use azlin_guest_proof::{KeyNow, NoProof, WhoIsWrong};
use azlin_known::{Read, Why};
use azlin_seams::{ChainSeq, Epoch, Stamp};
use azlin_teamlog::rows::{seal_id, KeyIs, MemberKeyRow, Row, RowId, TeamRows};
use azlin_teamlog::{DecodedEntry, NextMemberKeys, Op, Role, Signer, Which, Wipe};
use azlin_wire::values::Setting;
use azlin_wire::verbs::{MemberProof, TeamEntry};

use common::*;

const NOT_KNOWN: Read<KeyNow<'static>> = Read::NotKnown(Why::NoAnswer);

/// Carol (3) works here. She has a laptop (3) and a phone (33).
fn company() -> Company {
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    theirs.gets_a_device(3, 33);
    theirs
}

/// The phone was stolen, and Carol takes it out with her laptop.
fn without_the_phone() -> Company {
    let mut theirs = company();
    theirs.takes_out_device(3, 33);
    theirs
}

fn second() -> Epoch {
    Epoch::FIRST.next().expect("a second number")
}

/// What a server says that shows every entry, and names this key in the row of Carol.
fn with_the_key(
    theirs: &Company,
    servers: &Servers,
    entries: Vec<TeamEntry>,
    key: Option<MemberKeyRow>,
) -> (Signed<TeamHead>, MemberProof) {
    let ids = [1, 3].map(|n| [RowId::Member(member(n)), RowId::Device(device(n))]);
    with_these_rows(theirs, servers, entries, key, &ids.concat())
}

fn with_these_rows(
    theirs: &Company,
    servers: &Servers,
    entries: Vec<TeamEntry>,
    key: Option<MemberKeyRow>,
    ids: &[RowId],
) -> (Signed<TeamHead>, MemberProof) {
    let mut rows = theirs.each_row();
    for row in &mut rows {
        if let Row::Member(row) = row {
            if row.id == member(3) {
                row.key = key;
            }
        }
    }
    let tree = TeamRows::of(rows).expect("a tree");
    let proof = answer(entries, &tree, ids);
    (servers.sign(theirs.head_with(tree.root())), proof)
}

fn entries_of(company: &Company) -> Vec<TeamEntry> {
    company.entries().cloned().collect()
}

fn key_of(theirs: &Company) -> MemberKeyRow {
    let row = theirs.settled().member_row(&member(3)).expect("a row");
    row.key.expect("Carol has joined")
}

/// Anna's laptop asks for Carol, and gets the key that Carol's own laptop has signed.
#[test]
fn a_guest_has_the_key_that_she_has_signed() {
    let servers = Servers::default();
    let theirs = company();
    let mut anna = Phone::of(&servers, &theirs);
    assert_eq!(anna.knows.key_now(&member(3), theirs.now()), NOT_KNOWN);

    anna.asks(&theirs, &who(3)).expect("a right answer");
    let keys = theirs.member_keys(3, Epoch::FIRST);
    let from = key_of(&theirs).from;
    let good = Read::Known(KeyNow::Good { keys: &keys, from });
    assert_eq!(anna.knows.key_now(&member(3), theirs.now()), good);
    // The owner has the ones of the first entry.
    let owners = theirs.member_keys(1, Epoch::FIRST);
    anna.asks(&theirs, &who(1)).expect("a right answer");
    let good = Read::Known(KeyNow::Good {
        keys: &owners,
        from: ChainSeq::MIN,
    });
    assert_eq!(anna.knows.key_now(&member(1), theirs.now()), good);
    // And there is nobody with the number 9.
    anna.asks(&theirs, &who(9)).expect("a right answer");
    let nobody = anna.knows.key_now(&member(9), theirs.now());
    assert_eq!(nobody, Read::NotThere);
}

/// The thief has Carol's old key. Until her laptop has made the next one, nobody seals anything to her.
#[test]
fn a_guest_whose_phone_was_stolen_gets_a_new_key_first() {
    let servers = Servers::default();
    let mut theirs = without_the_phone();
    let mut anna = Phone::of(&servers, &theirs);
    anna.asks(&theirs, &who(3)).expect("a right answer");
    let due = Read::Known(KeyNow::Due);
    assert_eq!(anna.knows.key_now(&member(3), theirs.now()), due);

    theirs.adds(3, &[], theirs.member_rekey(3));
    let mut dora = Phone::of(&servers, &theirs);
    let keys = theirs.member_keys(3, second());
    let from = theirs.place().seq;
    for phone in [&mut anna, &mut dora] {
        phone.asks(&theirs, &who(3)).expect("a right answer");
        let good = Read::Known(KeyNow::Good { keys: &keys, from });
        assert_eq!(phone.knows.key_now(&member(3), theirs.now()), good);
    }
    // An answer about one of her devices does not bring the entry. So the key is not known, and nobody takes the old one.
    let mut eve = Phone::of(&servers, &theirs);
    eve.asks(&theirs, &whose(3)).expect("a right answer");
    assert_eq!(eve.knows.key_now(&member(3), theirs.now()), NOT_KNOWN);
}

/// Whoever has the servers signs the rows, and he would like others to seal to a key of his own.
#[test]
fn a_key_that_only_the_servers_name_gets_nothing_sealed() {
    let servers = Servers::default();
    let mut theirs = company();
    // Something else happens after the entry that has her key.
    theirs.makes_group(7, None);
    let hers = key_of(&theirs);
    let of_the_thief = seal_id(&theirs.member_keys(66, Epoch::FIRST));
    // Each time a laptop that has heard of nobody there.
    let takes = |key| {
        let (head, proof) = with_the_key(&theirs, &servers, entries_of(&theirs), key);
        let mut anna = Phone::of(&servers, &theirs);
        let taken = anna.takes(&who(3), &head, &proof, theirs.now());
        assert_eq!(anna.knows.key_now(&member(3), theirs.now()), NOT_KNOWN);
        taken
    };

    let instead = MemberKeyRow {
        id: of_the_thief,
        ..hers
    };
    let refused = takes(Some(instead)).expect_err("she has signed another one");
    assert_eq!(refused, NoProof::AnotherKey(member(3)));
    assert_eq!(refused.who_is_wrong(), WhoIsWrong::TheStorage);
    // An entry behind the head, or none at all for somebody who has joined.
    let behind = MemberKeyRow {
        from: theirs.place().seq.next().expect("a short log"),
        ..instead
    };
    for key in [Some(behind), None] {
        assert_eq!(takes(key), Err(NoProof::AnotherKey(member(3))));
    }
    // It names a place at which there is no key of hers. That can be an entry that was only left out, so nobody can show that
    // it is a lie. It gives no key either.
    let newer = MemberKeyRow {
        from: theirs.place().seq,
        ..instead
    };
    assert_eq!(takes(Some(newer)), Ok(()));
}

/// The owner of Carol's company, or whoever has his laptop, signs new keys for her.
#[test]
fn nobody_else_signs_the_key_of_a_guest() {
    let servers = Servers::default();
    let theirs = company();
    let last = theirs.place();
    let keys = NextMemberKeys {
        epoch: second(),
        keys: theirs.member_keys(66, Epoch::FIRST),
    };
    let place = last.seq.next().expect("a short log");
    let key = MemberKeyRow {
        from: place,
        id: seal_id(&keys.keys),
        state: KeyIs::Good,
    };
    // Device 66 is one that nobody has let in.
    for (by, why) in [
        (1, NoProof::NoRight { place }),
        (66, NoProof::SignerNotShown { place }),
    ] {
        let entry = DecodedEntry {
            account: theirs.account(),
            seq: place,
            prev: last.hash,
            at: theirs.now(),
            epoch: last.restores,
            signer: Signer::Device(device(by)),
            op: Op::MemberRekey {
                member: member(3),
                keys: keys.clone(),
            },
            names: None,
        };
        let signed = theirs.signed(&entry, &device(by), &[]);
        let hash = azlin_teamlog::entry_hash(signed.entry.as_bytes());
        let entries = [entries_of(&theirs), vec![signed]].concat();
        let (head, proof) = with_the_key(&theirs, &servers, entries, Some(key));
        let mut says = *head.told();
        says.place.seq = place;
        says.place.hash = hash;
        let mut anna = Phone::of(&servers, &theirs);
        let taken = anna.takes(&who(3), &servers.sign(says), &proof, theirs.now());
        assert_eq!(taken, Err(why), "device {by}");
        assert_eq!(anna.knows.key_now(&member(3), theirs.now()), NOT_KNOWN);
    }
}

/// Anna has heard that Carol's key is due, or has seen the new one. A server that shows the old key again as a good one works
/// for the thief.
#[test]
fn an_old_key_is_not_good_again() {
    let servers = Servers::default();
    let good_again = |theirs: &Company, old: MemberKeyRow, anna: &mut Phone| {
        let key = MemberKeyRow {
            state: KeyIs::Good,
            ..old
        };
        // Only the entries that the honest answer has shown before.
        let (head, proof) = with_the_key(theirs, &servers, entries_of(theirs), Some(key));
        anna.takes(&who(3), &head, &proof, theirs.now())
    };
    let mut theirs = without_the_phone();
    let old = key_of(&theirs);
    assert_eq!(old.state, KeyIs::Due);
    let mut anna = Phone::of(&servers, &theirs);
    anna.asks(&theirs, &who(3)).expect("a right answer");
    theirs.makes_group(7, None);
    let refused = Err(NoProof::AnotherKey(member(3)));
    assert_eq!(good_again(&theirs, old, &mut anna), refused);
    let due = Read::Known(KeyNow::Due);
    assert_eq!(anna.knows.key_now(&member(3), theirs.now()), due);

    theirs.adds(3, &[], theirs.member_rekey(3));
    anna.asks(&theirs, &who(3)).expect("a right answer");
    assert_eq!(good_again(&theirs, old, &mut anna), refused);
    // Also for somebody who sees Carol for the first time, because the entry with her new key is in the answer.
    let mut dora = Phone::of(&servers, &theirs);
    assert_eq!(good_again(&theirs, old, &mut dora), refused);
}

/// The servers say in one and the same head that Carol's phone is out and that her key of before is good. Whoever sees both goes by
/// the phone.
#[test]
fn a_key_is_not_good_when_a_later_removal_is_known() {
    let servers = Servers::default();
    let theirs = without_the_phone();
    let good = MemberKeyRow {
        state: KeyIs::Good,
        ..key_of(&theirs)
    };
    let of_the_phone = RowId::Device(device(33));
    let hers = [1, 3].map(|n| [RowId::Member(member(n)), RowId::Device(device(n))]);
    let hers = hers.concat();
    let both = [hers.clone(), vec![of_the_phone]].concat();
    for (ids, who, is_good) in [(&hers, who(3), true), (&both, whose(33), false)] {
        let (head, proof) =
            with_these_rows(&theirs, &servers, entries_of(&theirs), Some(good), ids);
        let mut anna = Phone::of(&servers, &theirs);
        anna.takes(&who, &head, &proof, theirs.now())
            .expect("nobody can say more");
        let key = anna.knows.key_now(&member(3), theirs.now());
        let keys = theirs.member_keys(3, Epoch::FIRST);
        let from = good.from;
        let wanted = if is_good {
            // So long the group can hold the removal back.
            Read::Known(KeyNow::Good { keys: &keys, from })
        } else {
            NOT_KNOWN
        };
        assert_eq!(key, wanted, "{who:?}");
    }
}

/// Carol is asked about at twelve, and somebody else of her company nine minutes later. The second answer brings a newer head and
/// says no word about Carol.
#[test]
fn an_answer_about_somebody_else_makes_a_key_no_newer() {
    let servers = Servers::default();
    let mut theirs = company();
    let mut anna = Phone::of(&servers, &theirs);
    anna.asks(&theirs, &who(3)).expect("a right answer");
    let noon = theirs.now().as_secs();
    theirs.waits(9 * 60);
    anna.asks(&theirs, &who(1)).expect("a right answer");
    let at = |minutes: u64| Stamp::from_secs(noon + 60 * minutes);
    let key = anna.knows.key_now(&member(3), at(10));
    assert!(matches!(key, Read::Known(KeyNow::Good { .. })), "{key:?}");
    assert_eq!(anna.knows.key_now(&member(3), at(11)), NOT_KNOWN);
}

/// Carol can have left since the servers have signed the last head, or have a new key.
#[test]
fn a_key_is_good_only_with_a_head_of_now() {
    let servers = Servers::default();
    let mut theirs = company();
    let mut anna = Phone::of(&servers, &theirs);
    anna.asks(&theirs, &who(3)).expect("a right answer");
    let signed = theirs.now();
    let after = |minutes: u64| Stamp::from_secs(signed.as_secs() + 60 * minutes);
    let is_good = |phone: &Phone, now| {
        let key = phone.knows.key_now(&member(3), now);
        matches!(key, Read::Known(KeyNow::Good { .. }))
    };
    assert!(is_good(&anna, after(10)));
    assert_eq!(anna.knows.key_now(&member(3), after(11)), NOT_KNOWN);

    // An entry of the folder names a later place of her company's log.
    theirs.makes_group(7, None);
    anna.knows.must_reach(theirs.place());
    assert_eq!(anna.knows.key_now(&member(3), theirs.now()), NOT_KNOWN);
    anna.asks(&theirs, &who(3)).expect("a right answer");
    assert!(is_good(&anna, theirs.now()));

    theirs.takes_out(3);
    anna.asks(&theirs, &who(3)).expect("a right answer");
    let gone = anna.knows.key_now(&member(3), theirs.now());
    assert_eq!(gone, Read::NotThere);
}

/// Carol has got a new device thirty times, each let in by the one before it, and the last one signs her new key. The way back from there has more
/// entries than one answer holds. She is still shown as somebody who works there.
#[test]
fn a_key_that_does_not_fit_is_left_out_and_the_answer_stays() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    let mut newest = 3;
    for next in 100..130 {
        theirs.adds(newest, &[], theirs.device_add(3, next));
        theirs.waits(A_WEEK);
        let old = Op::DeviceRemove {
            which: Which::One {
                device: device(newest),
            },
            wipe: Wipe::Keep,
        };
        theirs.adds(next, &[], old);
        newest = next;
    }
    theirs.adds(newest, &[], theirs.member_rekey(3));

    let mut anna = Phone::of(&servers, &theirs);
    anna.asks(&theirs, &who(3))
        .expect("an answer without the key");
    assert_eq!(anna.knows.key_now(&member(3), theirs.now()), NOT_KNOWN);
    let (_, proof) = theirs.answers(&servers, &who(3));
    assert_eq!(proof.neighbours, Setting::Unset);
    let newest = theirs.entries().last().expect("the one with her new key");
    let mut entries = proof.entries.as_slice().iter();
    assert!(entries.all(|sent| sent.entry != newest.entry));
}
