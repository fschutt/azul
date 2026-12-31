//! Two administrators sign an order, and meanwhile others have written into the log. So the device of one of them puts the order
//! into an entry of its own. Whoever knows the company only by proofs has to see all three signatures.

mod common;

use azlin_chain::{Signed, TeamHead};
use azlin_guest_proof::testkit::{
    answer, device, invitation, member, Company, NoSuchEntry, Servers, A_WEEK,
};
use azlin_guest_proof::{NoProof, NotShown, WhoIsWrong};
use azlin_known::Read;
use azlin_regbase::{CosignedBy, Place};
use azlin_seams::ChainSeq;
use azlin_spaces::{Moment, OtherTeam};
use azlin_teamlog::rows::{DeviceRow, Row, RowId, TeamRows};
use azlin_teamlog::{entry_hash, DecodedEntry, DeviceState, Op, Role};
use azlin_wire::values::List;
use azlin_wire::verbs::{MemberProof, TeamEntry};

use common::*;

const DAY: u64 = 24 * 3600;

/// Anna (1) owns the company, and Bob (2) is an administrator of it. Both have to sign what is important. Carol (3) and
/// Dave (4) work there.
fn company() -> Company {
    let mut theirs = Company::new(2);
    for n in [2, 3, 4] {
        theirs.lets_in(1, n, Role::Member, &[]);
    }
    theirs.gets_role(2, Role::Admin);
    theirs.asks_for(2);
    theirs
}

fn carol_becomes_an_admin() -> Op {
    Op::MemberRole {
        member: member(3),
        role: Role::Admin,
        admin_scope: None,
    }
}

fn a_trainee(n: u8) -> Op {
    invitation(n, Role::Member, [].into())
}

/// Anna signs at noon that Carol becomes an administrator. Before Bob signs it, somebody has invited a trainee. The laptop of
/// `by` puts the order in, its wait goes by, and the next entry comes.
fn with_a_carried_order(by: u8) -> (Company, ChainSeq) {
    let mut theirs = company();
    let order = theirs.order(1, carol_becomes_an_admin());
    theirs.adds(2, &[], a_trainee(5));
    theirs.carries(by, &order, &[2]);
    let place = theirs.place().seq;
    theirs.waits(A_WEEK + DAY);
    theirs.adds(2, &[], a_trainee(7));
    (theirs, place)
}

fn role_of(phone: &Phone<'_>, theirs: &Company, n: u8) -> Read<Role> {
    let now = Moment {
        place: theirs.place().seq,
        time: theirs.now(),
        now: theirs.now(),
    };
    phone.knows.rank(&member(n), &now)
}

/// The entry at this place, as an honest server sends it in its answer about somebody.
fn sent_at(theirs: &Company, n: u8, place: ChainSeq) -> TeamEntry {
    let proof = theirs.shows(&who(n)).expect("an answer");
    let whole = theirs.entry_at(place).expect("an entry").entry;
    let entries = proof.entries.as_slice().iter();
    let mut found = entries.filter(|sent| sent.entry == whole);
    found.next().expect("the order about her").clone()
}

/// A guest asks for Carol, and for Eve whom Carol lets in later. Both answers lead back to the first entry, and one of the entries
/// on the way is the carried one.
#[test]
fn an_order_that_two_have_signed_is_shown_with_both() {
    let servers = Servers::default();
    for by in [1, 2] {
        let (mut theirs, place) = with_a_carried_order(by);
        let mut phone = Phone::of(&servers, &theirs);
        phone.asks(&theirs, &who(3)).expect("a right answer");
        assert_eq!(role_of(&phone, &theirs, 3), Read::Known(Role::Admin));

        theirs.lets_in(3, 6, Role::Member, &[]);
        let mut phone = Phone::of(&servers, &theirs);
        phone.asks(&theirs, &whose(6)).expect("a right answer");
        assert_eq!(role_of(&phone, &theirs, 6), Read::Known(Role::Member));

        // Anna's signature is needed in any case, and Bob's only when his laptop has put the order in.
        let signers = sent_at(&theirs, 3, place).cosigners;
        let signers = signers.as_slice().iter().map(|cosigner| cosigner.by);
        let signers: Vec<CosignedBy> = signers.collect();
        let of = |n| CosignedBy::Device { device: device(n) };
        let needed = if by == 1 {
            vec![of(1)]
        } else {
            vec![of(1), of(2)]
        };
        assert_eq!(signers, needed);
    }
}

/// The node has lost the signatures beside the entry. It gives no answer, and none that every guest would call a lie.
#[test]
fn an_order_without_its_signatures_is_not_shown() {
    let (theirs, place) = with_a_carried_order(2);
    let team = theirs.settled();
    let rows = team.rows().expect("a tree");
    let mut read = |at: ChainSeq| -> Result<TeamEntry, NoSuchEntry> {
        let mut sent = theirs.entry_at(at)?;
        if at == place {
            sent.cosigners = List::new(Vec::new()).expect("none");
        }
        Ok(sent)
    };
    let shown = azlin_guest_proof::show(&team, &rows, &who(3), theirs.now(), &mut read);
    assert_eq!(shown, Err(NotShown::NotAnEntry { place }));
}

/// An answer in which the servers have put this entry behind the end of the log, and a row for the new device of Carol (33).
fn with_one_more(
    theirs: &Company,
    servers: &Servers,
    last: &TeamEntry,
) -> (Signed<TeamHead>, MemberProof) {
    let mut rows = theirs.each_row();
    rows.retain(|row| !matches!(row, Row::Device(row) if row.id == device(33)));
    rows.push(Row::Device(DeviceRow {
        id: device(33),
        member: member(3),
        key: theirs.signer(&device(33)).id(),
        state: DeviceState::Active,
        hold: None,
        taken_out: None,
        out_from: None,
    }));
    let tree = TeamRows::of(rows).expect("a tree");
    let mut ids: Vec<RowId> = Vec::new();
    for n in [1, 2, 3, 4] {
        ids.extend([RowId::Member(member(n)), RowId::Device(device(n))]);
    }
    ids.push(RowId::Device(device(33)));
    let mut entries: Vec<TeamEntry> = theirs.entries().cloned().collect();
    entries.push(last.clone());
    let mut says = theirs.head_with(tree.root());
    says.place = Place {
        seq: behind(theirs),
        hash: entry_hash(last.entry.as_bytes()),
        ..says.place
    };
    (servers.sign(says), answer(entries, &tree, &ids))
}

fn behind(theirs: &Company) -> ChainSeq {
    theirs.place().seq.next().expect("a short log")
}

/// What somebody says to that who hears of the company for the first time.
fn takes(theirs: &Company, last: &TeamEntry) -> Result<(), NoProof> {
    let servers = Servers::default();
    let (head, proof) = with_one_more(theirs, &servers, last);
    let mut phone = Phone::of(&servers, theirs);
    phone.takes(&whose(33), &head, &proof, theirs.now())
}

/// Anna has signed that Carol gets a second device, and then she gave it up. Somebody has broken into the servers, and he has the
/// text. He also has the laptop of Dave, who works there. That is not enough to put the order in.
#[test]
fn nobody_else_puts_an_order_in() {
    let mut theirs = company();
    let order = theirs.order(1, theirs.device_add(3, 33));
    theirs.adds(2, &[], a_trainee(5));
    let place = behind(&theirs);
    let no_right = Err(NoProof::NoRight { place });
    let not_signed = Err(NoProof::BadSignature { place });

    // Anna herself could.
    let honest = theirs.carried(1, &order, &[]);
    assert_eq!(takes(&theirs, &honest), Ok(()));
    // And so could Bob, when he has signed it too.
    assert_eq!(takes(&theirs, &theirs.carried(2, &order, &[2])), Ok(()));
    assert_eq!(takes(&theirs, &theirs.carried(2, &order, &[])), no_right);

    // Dave has not signed it. When he signs it now, that changes nothing: nobody needs his signature.
    let daves = theirs.carried(4, &order, &[]);
    assert_eq!(takes(&theirs, &daves), no_right);
    assert_eq!(takes(&theirs, &theirs.carried(4, &order, &[4])), no_right);
    // Bob's signature beside it does not make Dave one of the two.
    assert_eq!(takes(&theirs, &theirs.carried(4, &order, &[2])), no_right);

    // "Anna's laptop has put it in", with the signature of Dave's.
    let forged = TeamEntry {
        signatures: daves.signatures,
        ..honest.clone()
    };
    assert_eq!(takes(&theirs, &forged), not_signed);
    // "Anna has given it", without a signature of hers.
    let alone = TeamEntry {
        cosigners: List::new(Vec::new()).expect("none"),
        ..honest
    };
    assert_eq!(takes(&theirs, &alone), not_signed);
}

/// The same text cannot be used for something else either: not a week later, not a second time, and not in another company.
#[test]
fn an_order_counts_once_and_only_where_it_was_signed() {
    let mut theirs = company();
    theirs.adds(2, &[], a_trainee(7));
    let order = theirs.order(1, theirs.device_add(3, 33));
    theirs.adds(2, &[], a_trainee(5));
    let does_not_fit = |theirs: &Company| {
        let place = behind(theirs);
        Err(NoProof::DoesNotFit { place })
    };

    let mut later = theirs.clone();
    later.waits(A_WEEK);
    let place = behind(&later);
    let late = takes(&later, &later.carried(1, &order, &[]));
    assert_eq!(late, Err(NoProof::NoRight { place }));

    // Anna is also in another company, under the same numbers and with the same key.
    let others = DecodedEntry {
        account: Company::new(3).account(),
        ..order.clone()
    };
    let elsewhere = takes(&theirs, &theirs.carried(1, &others, &[]));
    assert_eq!(elsewhere, does_not_fit(&theirs));

    // It was signed behind an entry that the log does not have.
    let of_another_log = DecodedEntry {
        prev: Company::new(3).first_entry(),
        ..order.clone()
    };
    let another = takes(&theirs, &theirs.carried(1, &of_another_log, &[]));
    assert_eq!(another, does_not_fit(&theirs));

    let mut twice = theirs.clone();
    twice.carries(1, &order, &[2]);
    twice.adds(2, &[], a_trainee(6));
    let again = takes(&twice, &twice.carried(1, &order, &[]));
    assert_eq!(again, does_not_fit(&twice));
    let why = again.expect_err("it has counted");
    assert_eq!(why.who_is_wrong(), WhoIsWrong::TheStorage);
}
