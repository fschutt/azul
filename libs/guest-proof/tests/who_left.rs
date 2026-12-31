//! People who left, and what they and the storage try after that.

mod common;

use azlin_chain::{NotFresh, PinVerdict, TeamHead};
use azlin_guest_proof::testkit::{answer, device, invitation, member, Company, Servers, A_WEEK};
use azlin_guest_proof::{compare, NoProof, OwnRoot, WhoIsWrong};
use azlin_known::{Read, Why};
use azlin_seams::{ChainSeq, Epoch, Stamp};
use azlin_space_log::Writer;
use azlin_spaces::{Belongs, DueReason, OtherTeam, Stood};
use azlin_teamlog::rows::{seal_id, KeyIs, MemberKeyRow, Row, RowId, TeamRows};
use azlin_teamlog::{Away, DecodedEntry, DeviceState, LogMoment, MemberState, Op, Role, Signer};
use azlin_wire::verbs::TeamEntry;

use common::*;

const MINUTE: u64 = 60;

/// Carol works at another company and writes in a folder of ours. Her company lets her go. From then on her
/// laptop writes in our folder no more, and the folder needs a new key.
#[test]
fn a_guest_who_left_his_company_is_out() {
    let servers = Servers::default();
    let ours = Company::new(1);
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    let mut folder = Folder::of(&ours);
    folder.lets_in_guest(&ours, &theirs, 3);
    let at = folder.place(&ours);
    let logs = [ours.state()];
    let mut anna = Phone::of(&servers, &theirs);

    let working = theirs.place().seq;
    let carol = guest(&theirs, 3, working);
    let says = |anna: &Phone, author, now| folder.writer(&logs, &[&anna.knows], author, &at, now);
    // Nobody has shown anything yet. That is no "yes" and no "no".
    let before = says(&anna, &carol, theirs.now());
    assert_eq!(before, Read::NotKnown(Why::NoAnswer));

    anna.asks(&theirs, &whose(3)).expect("she belongs to them");
    assert!(may(&says(&anna, &carol, theirs.now()), &carol));

    theirs.takes_out(3);
    anna.asks(&theirs, &whose(3)).expect("a right answer");
    let left = theirs.place().seq;
    let after = guest(&theirs, 3, left);
    let now = theirs.now();
    assert_eq!(says(&anna, &after, now), Read::Known(Writer::MayNot));
    // What she wrote before that stays.
    assert!(may(&says(&anna, &carol, now), &carol));
    // The newest key was made when she was there.
    let who = folder.who_left(&logs, &[&anna.knows], &[(&theirs, working)], now);
    assert!(who.not_known.is_empty());
    let reasons: Vec<DueReason> = who.due.iter().map(|due| due.reason).collect();
    let carol_left = DueReason::Member {
        account: theirs.account(),
        member: member(3),
    };
    assert_eq!(reasons, [carol_left]);
    // And after a key whose author knew it, no other one is due.
    let who = folder.who_left(&logs, &[&anna.knows], &[(&theirs, left)], now);
    assert!(who.due.is_empty() && who.not_known.is_empty());
}

/// Carol and Dora are guests of one company. Carol was asked about first, and then she leaves. The next answer is
/// about Dora and brings a newer head. Until somebody asks again nobody knows whether Carol is still there, and she
/// gets no new key meanwhile.
#[test]
fn an_answer_about_somebody_else_does_not_keep_a_guest_in() {
    let servers = Servers::default();
    let ours = Company::new(1);
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    theirs.lets_in(1, 4, Role::Member, &[]);
    let mut folder = Folder::of(&ours);
    folder.lets_in_guest(&ours, &theirs, 3);
    folder.lets_in_guest(&ours, &theirs, 4);
    let logs = [ours.state()];
    let mut anna = Phone::of(&servers, &theirs);
    anna.asks(&theirs, &whose(3)).expect("a right answer");
    assert_eq!(anna.knows.member(&member(3)), Read::Known(Belongs::Yes));
    let nobody = who(9);
    anna.asks(&theirs, &nobody).expect("a right answer");
    assert_eq!(anna.knows.member(&member(9)), Read::NotThere);

    let working = theirs.place().seq;
    theirs.takes_out(3);
    anna.asks(&theirs, &whose(4)).expect("a right answer");
    let not_known = Read::NotKnown(Why::NoAnswer);
    assert_eq!(anna.knows.member(&member(3)), not_known);
    assert_eq!(anna.knows.member(&member(9)), not_known);
    assert_eq!(anna.knows.member(&member(4)), Read::Known(Belongs::Yes));
    let named = [(&theirs, working)];
    let who = folder.who_left(&logs, &[&anna.knows], &named, theirs.now());
    assert_eq!(who.not_known, [(theirs.account(), member(3))]);
    assert!(who.due.is_empty());

    anna.asks(&theirs, &whose(3)).expect("a right answer");
    let who = folder.who_left(&logs, &[&anna.knows], &named, theirs.now());
    assert_eq!(who.due.len(), 1);
}

/// The same without a new entry: the order that takes Carol out waited for two days and counts since a minute ago.
#[test]
fn somebody_who_was_there_eleven_minutes_ago_is_not_known() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    theirs.lets_in(1, 4, Role::Member, &[]);
    let mut anna = Phone::of(&servers, &theirs);
    anna.asks(&theirs, &whose(3)).expect("a right answer");
    theirs.waits(9 * MINUTE);
    anna.asks(&theirs, &whose(4)).expect("a right answer");
    assert_eq!(anna.knows.member(&member(3)), Read::Known(Belongs::Yes));
    theirs.waits(2 * MINUTE);
    anna.asks(&theirs, &whose(4)).expect("a right answer");
    let not_known = Read::NotKnown(Why::NoAnswer);
    assert_eq!(anna.knows.member(&member(3)), not_known);
}

/// A storage that somebody has broken into keeps the answer from yesterday, in which Carol is still there.
#[test]
fn an_old_answer_brings_nobody_back() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    let (old_head, old_answer) = theirs.answers(&servers, &whose(3));
    let then = theirs.now();
    theirs.adds(1, &[], Op::MemberRemove { member: member(3) });

    // Somebody who has seen a later head.
    let mut anna = Phone::of(&servers, &theirs);
    anna.asks(&theirs, &whose(3)).expect("a right answer");
    let refused = anna.takes(&whose(3), &old_head, &old_answer, then);
    let newest = theirs.place().seq;
    assert_eq!(
        refused,
        Err(NoProof::Head(PinVerdict::RefusedOlder { newest }))
    );
    assert_is_out(&anna, 3);

    // Somebody who has seen the old head himself, and then reads in the folder that the log of that company goes on.
    let mut erin = Phone::of(&servers, &theirs);
    let taken = erin.takes(&whose(3), &old_head, &old_answer, then);
    taken.expect("nobody has told him more");
    assert_eq!(erin.knows.member(&member(3)), Read::Known(Belongs::Yes));
    erin.knows.must_reach(theirs.place());
    assert_eq!(erin.knows.member(&member(3)), Read::NotKnown(Why::NoAnswer));
    erin.asks(&theirs, &whose(3)).expect("a right answer");
    assert_is_out(&erin, 3);

    // Somebody who has seen none, and has read in an entry of the folder that the log of that company goes on.
    let mut bob = Phone::of(&servers, &theirs);
    bob.knows.must_reach(theirs.place());
    assert!(bob.knows.is_behind());
    let refused = bob.takes(&whose(3), &old_head, &old_answer, then);
    let early = NoProof::TooEarly {
        named: theirs.place(),
        shown: old_head.told().place,
    };
    assert_eq!(refused, Err(early.clone()));
    assert_eq!(early.who_is_wrong(), WhoIsWrong::AskAgain);
    assert_eq!(bob.knows.member(&member(3)), Read::NotKnown(Why::NoAnswer));

    // A new phone, eleven minutes later.
    let mut dave = Phone::of(&servers, &theirs);
    let later = Stamp::from_secs(then.as_secs() + 11 * MINUTE);
    let refused = dave.takes(&whose(3), &old_head, &old_answer, later);
    assert!(matches!(
        refused,
        Err(NoProof::NotFresh(NotFresh::TooOld { .. }))
    ));
}

fn assert_is_out(phone: &Phone, n: u8) {
    let belongs = phone.knows.member(&member(n));
    assert!(
        matches!(belongs, Read::Known(Belongs::NoMore { .. })),
        "{belongs:?}"
    );
}

/// The servers sign a head in which Carol is there again. Whoever has seen her leave does not take it.
#[test]
fn nobody_comes_back_under_the_same_number() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    let entries: Vec<TeamEntry> = theirs.entries().cloned().collect();
    theirs.takes_out(3);
    let mut anna = Phone::of(&servers, &theirs);
    anna.asks(&theirs, &whose(3)).expect("a right answer");
    theirs.waits(MINUTE);
    let rows = theirs.each_row().into_iter().map(|row| match row {
        Row::Member(mut row) if row.id == member(3) => {
            row.state = MemberState::Active;
            row.out_from = None;
            row.out_at = None;
            Row::Member(row)
        }
        Row::Device(mut row) if row.id == device(3) => {
            row.state = DeviceState::Active;
            row.taken_out = None;
            row.out_from = None;
            Row::Device(row)
        }
        other => other,
    });
    let tree = TeamRows::of(rows).expect("a tree");
    let proof = answer(entries, &tree, &people(&[1, 3]));
    let head = servers.sign(theirs.head_with(tree.root()));
    let refused = anna.takes(&whose(3), &head, &proof, theirs.now());
    assert_eq!(refused, Err(NoProof::CameBack));
    assert_eq!(NoProof::CameBack.who_is_wrong(), WhoIsWrong::TheStorage);
    assert_is_out(&anna, 3);
    // Everybody in her company sees that the servers have signed something else than the log says.
    let compared = compare(theirs.state(), &head).expect("a tree");
    assert_eq!(compared, OwnRoot::Lie);
    let right = compare(theirs.state(), &theirs.head(&servers)).expect("a tree");
    assert_eq!(right, OwnRoot::Right);
}

/// Carol's laptop is stolen, and her company suspends her. A week later she has it back and is let in again. What was
/// signed with it in that week counts for nobody, also after her return.
#[test]
fn what_he_signed_while_suspended_counts_for_nobody() {
    let servers = Servers::default();
    let ours = Company::new(1);
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    let mut folder = Folder::of(&ours);
    folder.lets_in_guest(&ours, &theirs, 3);
    let at = folder.place(&ours);
    let logs = [ours.state()];
    let mut anna = Phone::of(&servers, &theirs);
    let says = |anna: &Phone, log, now| {
        let author = guest(&theirs, 3, log);
        let says = folder.writer(&logs, &[&anna.knows], &author, &at, now);
        says.and_then(|writer| Read::Known(may(&Read::Known(writer), &author)))
    };
    let working = theirs.place().seq;
    let mut company = theirs.clone();
    company.adds(1, &[], Op::MemberSuspend { member: member(3) });
    let without = company.place().seq;
    anna.asks(&company, &whose(3)).expect("a right answer");
    assert_is_out(&anna, 3);
    let stolen = company.now();
    assert_eq!(says(&anna, without, stolen), Read::Known(false));
    assert_eq!(says(&anna, working, stolen), Read::Known(true));

    company.waits(A_WEEK);
    let thief = company.now();
    company.adds(1, &[], Op::MemberResume { member: member(3) });
    let ordered = company.place().seq;
    // Whoever ordered it has no passkey, so it counts a day later.
    anna.asks(&company, &whose(3)).expect("a right answer");
    assert_is_out(&anna, 3);
    company.waits(A_WEEK);
    company.makes_group(9, None);
    let back = company.place().seq;
    anna.asks(&company, &whose(3)).expect("she is back");
    let now = company.now();
    assert_eq!(anna.knows.member(&member(3)), Read::Known(Belongs::Yes));
    assert_eq!(says(&anna, back, now), Read::Known(true));
    assert_eq!(says(&anna, working, now), Read::Known(true));
    // The member list of the folder is from before all this, so it does not say on which day these were signed.
    let not_known = Read::NotKnown(Why::NoAnswer);
    assert_eq!(says(&anna, without, now), not_known);
    assert_eq!(says(&anna, ordered, now), not_known);
    // An entry of a list has the time of the servers, and that says it.
    let by_time = |time| anna.knows.at_time(&device(3), &member(3), time);
    assert!(matches!(by_time(thief), Read::Known(Stood::Out { .. })));
    assert!(matches!(by_time(stolen), Read::Known(Stood::Is(_))));
    assert!(matches!(by_time(now), Read::Known(Stood::Is(_))));
}

/// An administrator was suspended and came back. The servers show an invitation that his laptop signed in between.
#[test]
fn whom_a_suspended_administrator_brought_in_stays_out_after_his_return() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 4, Role::Member, &[]);
    theirs.gets_role(4, Role::Admin);
    theirs.adds(1, &[], Op::MemberSuspend { member: member(4) });
    theirs.waits(A_WEEK);
    let mut entries: Vec<TeamEntry> = theirs.entries().cloned().collect();
    let (place, mallory) = brings_in(&theirs, 4, 5);
    entries.extend(mallory.entries);
    let dave = |row: &Row| matches!(row, Row::Member(row) if row.id == member(4));
    let rows = theirs.each_row().into_iter().chain(mallory.rows);
    let mut rows: Vec<Row> = rows.collect();
    let found = rows.iter_mut().find(|row| dave(row));
    let Some(Row::Member(row)) = found else {
        panic!("a row");
    };
    let from = LogMoment {
        place: row.out_from.take().expect("he is suspended"),
        at: row.out_at.take().expect("he is suspended"),
    };
    let to = LogMoment {
        place: mallory.head.seq,
        at: theirs.now(),
    };
    row.away.push(Away { from, to });
    row.state = MemberState::Active;
    let tree = TeamRows::of(rows).expect("a tree");
    let mut says = theirs.head_with(tree.root());
    says.place = mallory.head;
    let proof = answer(entries, &tree, &people(&[1, 4, 5]));
    let mut anna = Phone::of(&servers, &theirs);
    let refused = anna.takes(&whose(5), &servers.sign(says), &proof, theirs.now());
    assert_eq!(refused, Err(NoProof::SignerWasOut { place }));
}

/// Somebody who is suspended comes back, and later he is suspended again and removed. Each answer goes on from the one
/// before, and an answer that was late on its way does not change what is known.
#[test]
fn a_person_who_came_back_is_no_false_history() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    let mut anna = Phone::of(&servers, &theirs);
    anna.asks(&theirs, &whose(3)).expect("she is there");
    for _ in 0..2 {
        theirs.adds(1, &[], Op::MemberSuspend { member: member(3) });
        anna.asks(&theirs, &whose(3)).expect("a right answer");
        assert_is_out(&anna, 3);
        theirs.adds(1, &[], Op::MemberResume { member: member(3) });
        theirs.waits(A_WEEK);
        anna.asks(&theirs, &whose(3)).expect("she is back");
        assert_eq!(anna.knows.member(&member(3)), Read::Known(Belongs::Yes));
    }
    theirs.adds(1, &[], Op::MemberSuspend { member: member(3) });
    anna.asks(&theirs, &whose(3)).expect("a right answer");
    theirs.takes_out(3);
    anna.asks(&theirs, &whose(3)).expect("a right answer");
    assert_is_out(&anna, 3);
    // Somebody who has seen none of this takes the newest answer as well.
    let mut bob = Phone::of(&servers, &theirs);
    bob.asks(&theirs, &whose(3)).expect("a right answer");
    assert_is_out(&bob, 3);
}

/// The servers sign a head in which Carol is there and was never suspended. Then what a thief signed would count.
#[test]
fn a_newer_row_that_forgets_a_suspension_is_refused() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    theirs.adds(1, &[], Op::MemberSuspend { member: member(3) });
    let mut early = Phone::of(&servers, &theirs);
    early.asks(&theirs, &whose(3)).expect("a right answer");
    theirs.adds(1, &[], Op::MemberResume { member: member(3) });
    theirs.waits(A_WEEK);
    let mut late = Phone::of(&servers, &theirs);
    late.asks(&theirs, &whose(3)).expect("she is back");
    theirs.waits(MINUTE);
    let entries: Vec<TeamEntry> = theirs.entries().cloned().collect();
    let without_it = |row: Row| match row {
        Row::Member(mut row) if row.id == member(3) => {
            assert_eq!(row.away.len(), 1);
            row.away.clear();
            Row::Member(row)
        }
        other => other,
    };
    let rows = theirs.each_row().into_iter().map(without_it);
    let tree = TeamRows::of(rows).expect("a tree");
    let proof = answer(entries, &tree, &people(&[1, 3]));
    let head = servers.sign(theirs.head_with(tree.root()));
    for phone in [&mut early, &mut late] {
        let refused = phone.takes(&whose(3), &head, &proof, theirs.now());
        assert_eq!(refused, Err(NoProof::CameBack));
    }
}

/// The servers let an entry come at a later time than the head that covers it. Orders that wait for two days would
/// count at once with such a time.
#[test]
fn an_entry_from_after_its_own_head_is_noticed() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    let before = theirs.now();
    theirs.lets_in(1, 3, Role::Member, &[]);
    let root = theirs.settled().rows().expect("a tree").root();
    let head = servers.sign(TeamHead {
        signed: before,
        ..theirs.head_with(root)
    });
    let compared = compare(theirs.state(), &head).expect("a tree");
    assert!(
        matches!(compared, OwnRoot::LaterThanTheHead(_)),
        "{compared:?}"
    );
}

/// The entries and the team are the same, and the group has signed other times than those with which this device has read
/// the log.
#[test]
fn a_head_with_other_times_is_compared_too() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    let right = *theirs.head(&servers).told();
    let read = |times| {
        let head = servers.sign(TeamHead { times, ..right });
        compare(theirs.state(), &head).expect("a tree")
    };
    assert_eq!(read(right.times), OwnRoot::Right);
    let other = read(theirs.first_entry());
    assert!(matches!(other, OwnRoot::OtherTimes(_)), "{other:?}");
}

/// The rows of these members and of their first devices.
fn people(numbers: &[u8]) -> Vec<RowId> {
    let each = numbers.iter().flat_map(|n| {
        let (member, device) = (member(*n), device(*n));
        [RowId::Member(member), RowId::Device(device)]
    });
    each.collect()
}

/// Dave was an administrator and was let go. He has his old laptop, and he has the servers. He signs an
/// invitation with it and lets Mallory in.
#[test]
fn an_administrator_who_left_brings_nobody_in() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 4, Role::Member, &[]);
    theirs.gets_role(4, Role::Admin);
    theirs.takes_out(4);
    // An order against an administrator waits, and it counts without an entry of its own.
    let dave = theirs.settled().member_row(&member(4)).expect("a row");
    assert!(dave.out_from.is_some());

    let mut entries: Vec<TeamEntry> = theirs.entries().cloned().collect();
    let (_, mallory) = brings_in(&theirs, 4, 5);
    let place = theirs.place().seq.next().expect("a short log");
    entries.extend(mallory.entries);
    let rows = theirs.each_row().into_iter().chain(mallory.rows);
    let tree = TeamRows::of(rows).expect("a tree");
    let mut says = theirs.head_with(tree.root());
    says.place = mallory.head;
    let head = servers.sign(says);
    let proof = answer(entries, &tree, &people(&[1, 4, 5]));
    let mut anna = Phone::of(&servers, &theirs);
    let refused = anna.takes(&whose(5), &head, &proof, theirs.now());
    assert_eq!(refused, Err(NoProof::SignerWasOut { place }));
    let who = NoProof::SignerWasOut { place }.who_is_wrong();
    assert_eq!(who, WhoIsWrong::TheStorage);
    let unknown = anna.knows.member(&member(5));
    assert_eq!(unknown, Read::NotKnown(Why::NoAnswer));
}

/// Somebody whom a member brings in behind the end of the log, and the rows that the servers make of it.
struct Forged {
    entries: Vec<TeamEntry>,
    rows: Vec<Row>,
    head: azlin_regbase::Place,
}

fn brings_in(company: &Company, by: u8, n: u8) -> (ChainSeq, Forged) {
    let last = company.place();
    let entry = |seq, prev, signer: u8, op| DecodedEntry {
        account: company.account(),
        seq,
        prev,
        at: company.now(),
        epoch: last.restores,
        signer: Signer::Device(device(signer)),
        op,
        names: None,
    };
    let first = last.seq.next().expect("a short log");
    let invites = entry(first, last.hash, by, invitation(n, Role::Member, [].into()));
    let invites = company.signed(&invites, &device(by), &[]);
    let second = first.next().expect("a short log");
    let joins = entry(second, hash_of(&invites), n, company.join(n, n));
    let joins = company.signed(&joins, &device(n), &[device(by)]);
    let head = azlin_regbase::Place {
        seq: second,
        hash: hash_of(&joins),
        restores: last.restores,
    };
    let rows = vec![
        Row::Member(azlin_teamlog::rows::MemberRow {
            id: member(n),
            kind: azlin_seams::MemberKind::Person,
            role: Role::Member,
            role_from: first,
            state: MemberState::Active,
            ends: None,
            out_from: None,
            out_at: None,
            away: Vec::new(),
            key: Some(MemberKeyRow {
                from: second,
                id: seal_id(&company.member_keys(n, Epoch::FIRST)),
                state: KeyIs::Good,
            }),
        }),
        Row::Device(azlin_teamlog::rows::DeviceRow {
            id: device(n),
            member: member(n),
            key: company.signer(&device(n)).id(),
            state: DeviceState::Active,
            hold: None,
            taken_out: None,
            out_from: None,
        }),
    ];
    let forged = Forged {
        entries: vec![invites, joins],
        rows,
        head,
    };
    (first, forged)
}

fn hash_of(entry: &TeamEntry) -> azlin_seams::Hash48 {
    azlin_teamlog::entry_hash(entry.entry.as_bytes())
}

/// The same two entries by somebody who is there are taken, so the test above refuses him for having left.
#[test]
fn an_administrator_who_is_there_brings_somebody_in() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 4, Role::Member, &[]);
    theirs.gets_role(4, Role::Admin);
    let mut entries: Vec<TeamEntry> = theirs.entries().cloned().collect();
    let (_, bob) = brings_in(&theirs, 4, 5);
    entries.extend(bob.entries);
    let tree = TeamRows::of(theirs.each_row().into_iter().chain(bob.rows)).expect("a tree");
    let mut says = theirs.head_with(tree.root());
    says.place = bob.head;
    let proof = answer(entries, &tree, &people(&[1, 4, 5]));
    let mut anna = Phone::of(&servers, &theirs);
    let taken = anna.takes(&whose(5), &servers.sign(says), &proof, theirs.now());
    assert_eq!(taken, Ok(()));
    let belongs = anna.knows.member(&member(5));
    assert_eq!(belongs, Read::Known(Belongs::Yes));
}

/// Dave lets Bob in and leaves after that. Bob stays.
#[test]
fn whom_somebody_brought_in_stays_when_he_leaves() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 4, Role::Member, &[]);
    theirs.gets_role(4, Role::Admin);
    theirs.lets_in(4, 5, Role::Member, &[]);
    theirs.takes_out(4);
    let mut anna = Phone::of(&servers, &theirs);
    anna.asks(&theirs, &whose(5)).expect("Bob is there");
    let belongs = anna.knows.member(&member(5));
    assert_eq!(belongs, Read::Known(Belongs::Yes));
    assert_is_out(&anna, 4);
}

/// The company asks an administrator to go. For a day he can still work, and whom he lets in on this day is
/// let in.
#[test]
fn an_order_that_waits_takes_nobody_out_yet() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 4, Role::Member, &[]);
    theirs.gets_role(4, Role::Admin);
    theirs.adds(1, &[], Op::MemberRemove { member: member(4) });
    theirs.lets_in(4, 5, Role::Member, &[]);
    let mut anna = Phone::of(&servers, &theirs);
    anna.asks(&theirs, &whose(4)).expect("he is there");
    let belongs = anna.knows.member(&member(4));
    assert_eq!(belongs, Read::Known(Belongs::Yes));

    theirs.waits(A_WEEK);
    anna.asks(&theirs, &whose(4)).expect("a right answer");
    assert_is_out(&anna, 4);
    let mut bob = Phone::of(&servers, &theirs);
    bob.asks(&theirs, &whose(5)).expect("he came in time");
    let belongs = bob.knows.member(&member(5));
    assert_eq!(belongs, Read::Known(Belongs::Yes));
}

/// Dave is an administrator no more, and still an employee. An entry of his that lets somebody in is refused.
#[test]
fn an_administrator_of_yesterday_has_no_right() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 4, Role::Member, &[]);
    theirs.gets_role(4, Role::Admin);
    theirs.lets_in(4, 6, Role::Member, &[]);
    theirs.gets_role(4, Role::Member);
    let mut entries: Vec<TeamEntry> = theirs.entries().cloned().collect();
    let (place, mallory) = brings_in(&theirs, 4, 5);
    entries.extend(mallory.entries);
    let rows = theirs.each_row().into_iter().chain(mallory.rows);
    let tree = TeamRows::of(rows).expect("a tree");
    let mut says = theirs.head_with(tree.root());
    says.place = mallory.head;
    let proof = answer(entries, &tree, &people(&[1, 4, 5, 6]));
    let mut anna = Phone::of(&servers, &theirs);
    let refused = anna.takes(&whose(5), &servers.sign(says), &proof, theirs.now());
    assert_eq!(refused, Err(NoProof::NoRight { place }));
    // Whom he let in when he was one is there.
    anna.asks(&theirs, &whose(6)).expect("a right answer");
    let belongs = anna.knows.member(&member(6));
    assert_eq!(belongs, Read::Known(Belongs::Yes));
}

/// Carol's old laptop is stolen and she takes it out. What it signed until then counts, and from the entry on
/// that took it out it signs for nobody.
#[test]
fn a_removed_device_does_not_count_after_the_next_entry() {
    let servers = Servers::default();
    let ours = Company::new(1);
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    theirs.gets_a_device(3, 33);
    let mut folder = Folder::of(&ours);
    folder.lets_in_guest(&ours, &theirs, 3);
    let at = folder.place(&ours);
    let with_it = theirs.place().seq;
    theirs.takes_out_device(3, 33);
    let without = theirs.place().seq;
    let mut anna = Phone::of(&servers, &theirs);
    for n in [3, 33] {
        anna.asks(&theirs, &whose(n)).expect("a right answer");
    }
    let by = |device_number: u8, log| {
        let mut author = guest(&theirs, 3, log);
        author.device = device(device_number);
        author.signer = theirs.signer(&device(device_number)).id();
        let logs = [ours.state()];
        let says = folder.writer(&logs, &[&anna.knows], &author, &at, theirs.now());
        may(&says, &author)
    };
    assert!(by(33, with_it));
    assert!(!by(33, without));
    // Her other device is not touched by it.
    assert!(by(3, without));
}

/// A new device waits for a day, so that somebody can say no. When it is taken out in this time, what it signed
/// never counts, at no place.
#[test]
fn a_device_that_was_taken_out_in_its_hold_never_counts() {
    let servers = Servers::default();
    let mut theirs = Company::new(2);
    theirs.lets_in(1, 3, Role::Member, &[]);
    theirs.adds(3, &[], theirs.device_add(3, 33));
    let came = theirs.place().seq;
    let mut anna = Phone::of(&servers, &theirs);
    anna.asks(&theirs, &whose(33)).expect("a right answer");
    let time = theirs.now();
    let stood = |phone: &Phone, now| {
        let at = azlin_spaces::Moment {
            place: came,
            time,
            now,
        };
        phone.knows.device(&device(33), &member(3), &at)
    };
    let hold = theirs.settled().device(&device(33)).expect("a device").hold;
    let until = hold.expect("without a passkey it waits");
    let waits = stood(&anna, time);
    assert_eq!(waits, Read::Known(Stood::NotYet { until }));

    let mut company = theirs.clone();
    company.takes_out_device(3, 33);
    let mut bob = Phone::of(&servers, &company);
    bob.asks(&company, &whose(33)).expect("a right answer");
    let long_after = Stamp::from_secs(until.as_secs() + A_WEEK);
    let gone = stood(&bob, long_after);
    assert!(matches!(gone, Read::Known(Stood::Out { .. })), "{gone:?}");
    // Anna's phone was told on the first day that it waits. A week later that says no more whether somebody took it out.
    let old = stood(&anna, long_after);
    assert!(matches!(old, Read::NotKnown(_)), "{old:?}");
    // One that nobody took out counts from the end of its hold on, once the servers have said so.
    theirs.waits(A_WEEK);
    anna.asks(&theirs, &whose(33)).expect("a right answer");
    let there = stood(&anna, long_after);
    assert!(matches!(there, Read::Known(Stood::Is(_))), "{there:?}");
}
