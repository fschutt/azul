//! Which code signs somebody in, over a real team log: a new paper that waits, one that was stopped, and the paper of
//! somebody who was taken out. (What a code is good for is in `recovery_tests`.)

use azlin_erasure::Journal;
use azlin_keys::strong::{sign_of, KeyBundle, STRONG_SUITE};
use azlin_regbase::{AsksFrom, DocumentKey, Way};
use azlin_teamlog::Op;
use azlin_wire::verbs::WrapKind;

use crate::apply::Applied;
use crate::dispatch::team_log::bed::{
    at, member, says, Bed, ALICE, ALICES_LAPTOP, ALICES_NEW_PAPER, ALICES_PAPER, A_DAY, BOB,
    BOBS_PAPER, PROGRAM,
};
use crate::dispatch::team_log::AddsAs;
use crate::restore::bed::comes_back;
use crate::restore::out::{keep_out, list};
use crate::session::{
    apply_refresh, Reaches, RefreshCmd, RefreshOutcome, RefreshRefusal, RefreshSubject,
};
use crate::testkit::key_proof;

use super::support::{grant_of, memory, nonce, refusal_of, settles};

/// The key that comes out of the code on a paper, as [`Bed`] makes it.
fn key_on(paper: u8) -> DocumentKey {
    let seeds = KeyBundle::from_plaintext(&[paper; 128]).unwrap();
    let signs = sign_of(&seeds.signer()).unwrap();
    let mut secret = STRONG_SUITE.0.to_be_bytes().to_vec();
    secret.extend_from_slice(&signs.to_bytes());
    DocumentKey::from_secret(&secret).unwrap()
}

/// Somebody types the code from this paper and says that he is `who`.
fn types_the_code(bed: &Bed, who: u8, paper: u8, now: u64) -> Applied<RefreshOutcome> {
    let member = member(who);
    let from = AsksFrom::Recovery(member);
    let cmd = RefreshCmd {
        account: bed.account,
        subject: RefreshSubject::Recovering {
            member,
            way: Way::Code,
            proof: key_proof(&from, &bed.account, 9, &key_on(paper)),
        },
        nonce: nonce(1),
        client: PROGRAM,
        restores: bed.restores,
        sso: None,
        attestation: None,
    };
    let ctx = bed.fx.ctx(7, at(now).as_secs());
    apply_refresh(&bed.fx.reg, &memory(), &ctx, &cmd).unwrap()
}

fn signs_in(bed: &Bed, who: u8, paper: u8, now: u64) {
    let applied = types_the_code(bed, who, paper, now);
    let facts = &grant_of(&applied).facts;
    assert_eq!(facts.member, member(who));
    assert_eq!(facts.reaches, Reaches::Recovering);
    assert_eq!(facts.expires_at, at(now + 600));
}

fn stays_out(bed: &Bed, who: u8, paper: u8, now: u64) {
    let applied = types_the_code(bed, who, paper, now);
    assert_eq!(refusal_of(&applied), RefreshRefusal::Unauthorized);
    assert!(applied.changes.is_empty());
}

/// Alice has a laptop and a phone. Whoever sits at the laptop has written a new paper with it, at 20.
fn with_a_new_paper() -> Bed {
    let mut bed = Bed::open();
    let phone = bed.phone_comes(10);
    bed.must(AddsAs::Member, phone, 10);
    let other_ways = bed.ways_numbered(2, ALICE, ALICES_NEW_PAPER);
    let for_it = bed.wrap(
        ALICES_LAPTOP,
        ALICE,
        WrapKind::Recovery,
        1,
        ALICES_NEW_PAPER,
    );
    let change = bed.change(vec![says(ALICES_LAPTOP, other_ways)], vec![for_it], 20);
    bed.must(AddsAs::Member, change, 20);
    bed
}

/// One device alone changes the ways back, so that waits for 30 days. Until then the code on the new paper signs nobody
/// in, and the one on the old paper still does. From the entry on that makes the new set count it is the other way
/// round.
#[test]
fn a_new_paper_signs_nobody_in_before_it_counts() {
    let mut bed = with_a_new_paper();
    let counts = 20 + 30 * A_DAY;
    for now in [21, A_DAY, counts - 1] {
        settles(&mut bed, now);
        stays_out(&bed, ALICE, ALICES_NEW_PAPER, now);
        signs_in(&bed, ALICE, ALICES_PAPER, now);
    }
    settles(&mut bed, counts);
    signs_in(&bed, ALICE, ALICES_NEW_PAPER, counts);
    stays_out(&bed, ALICE, ALICES_PAPER, counts);
}

/// It was a thief who sat at the laptop. Alice takes it out with her phone, and that ends what the laptop has ordered:
/// his paper never signs in, and hers goes on.
#[test]
fn the_paper_of_a_thief_never_counts_when_the_device_goes() {
    let mut bed = with_a_new_paper();
    let laptop = bed.laptop_goes(30);
    bed.must(AddsAs::Member, laptop, 30);
    for now in [31, 40 * A_DAY] {
        settles(&mut bed, now);
        stays_out(&bed, ALICE, ALICES_NEW_PAPER, now);
        signs_in(&bed, ALICE, ALICES_PAPER, now);
    }
}

/// Bob leaves the team. The paper in his drawer is worth nothing from then on. It never was one for Alice.
#[test]
fn a_paper_ends_with_its_person() {
    let mut bed = Bed::with_bob();
    signs_in(&bed, BOB, BOBS_PAPER, 20);
    stays_out(&bed, ALICE, BOBS_PAPER, 20);
    let out = Op::MemberRemove {
        member: member(BOB),
    };
    let change = bed.change(vec![says(ALICES_LAPTOP, out)], Vec::new(), 30);
    bed.must(AddsAs::Member, change, 30);
    stays_out(&bed, BOB, BOBS_PAPER, 31);
    signs_in(&bed, ALICE, ALICES_PAPER, 31);
}

/// Alice has printed a new code, and the servers come back from a copy that knows only the old one. The old code does not sign her in any more. The
/// list beside the copies says so.
#[test]
fn a_replaced_code_signs_nobody_in_after_a_restore() {
    let mut bed = Bed::open();
    let (noon, end) = (bed.fx.reg.clone(), bed.end);
    let another = bed.alice_prints_another_paper(&[ALICES_PAPER], 100);
    bed.must(AddsAs::Member, another, 100);
    let counts = 100 + 2 * A_DAY;
    settles(&mut bed, counts);
    stays_out(&bed, ALICE, ALICES_PAPER, counts);
    let beside = list(&bed.fx.reg).unwrap();

    let back = 5 * A_DAY;
    let (mut store, restore) = comes_back(&noon, at(back).as_secs());
    keep_out(&mut store, &Journal::default()).unwrap();
    (bed.fx.reg, bed.end, bed.restores) = (store.clone(), end, restore);
    signs_in(&bed, ALICE, ALICES_PAPER, back + 10);
    keep_out(&mut store, &beside).unwrap();
    bed.fx.reg = store;
    stays_out(&bed, ALICE, ALICES_PAPER, back + 10);
}
