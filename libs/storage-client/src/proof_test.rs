//! What this device adds to the check in `azlin-guest-proof`: the key of the metadata group, the time, and the lists that it has read.
//!
//! In every test the entries are real ones of a company. Carl (3) is an administrator, Anna (4) and Dora (5) are plain members.

use azlin_guest_proof::{
    show_out, show_out_of_a_space, show_request,
    testkit::{device, member, seal_key, Company, Space},
    RightEntries, RowSays,
};
use azlin_seams::Stamp;
use azlin_spaces::{Authority, FileRequest, GrantRole, GrantTo, Payer, SpaceOp};
use azlin_teamlog::{Op, Role, TrustedKeys, Which, Wipe};
use azlin_wire::verbs::{SpaceRow, TeamRow};

use super::*;
use crate::{
    clock::tests::told_now,
    group::tests::{changed, Group, GROUP, NOW},
};

const INVOICES: RequestId = RequestId::from_bytes([0x71; 16]);

fn anna() -> Me {
    Me {
        device: device(4),
        member: member(4),
    }
}

/// The company as it was a day ago.
fn company() -> Company {
    let mut company = Company::new(1);
    company.waits(NOW.as_secs() - company.now().as_secs() - 10 * 24 * 3600);
    for n in [3, 4, 5] {
        company.lets_in(1, n, Role::Member, &[]);
    }
    company.gets_role(3, Role::Admin);
    company.waits(24 * 3600);
    company
}

/// What a device has that reads the log now for the last time.
fn read(company: &Company) -> TeamLog {
    let mut log = TeamLog::new(company.account(), TrustedKeys::none());
    let rows = company.log().map(|(sent, entry)| TeamRow {
        seq: entry.seq,
        time: entry.at,
        entry: sent.clone(),
    });
    let rows: Vec<TeamRow> = rows.collect();
    log.take(&rows, company.now()).unwrap();
    log
}

fn takes_the_laptop() -> Op {
    Op::DeviceRemove {
        which: Which::One { device: device(4) },
        wipe: Wipe::Keep,
    }
}

/// The proof that an honest server sends to Anna's laptop, with a head that `group` signs at `signed`.
fn out(company: &Company, group: &Group, signed: Stamp) -> RightProof {
    let signatures = document_verifier();
    let entries = show_out(
        &company.settled(),
        &anna(),
        RowSays::Keep,
        (&signatures, company.now()),
        &mut |place| company.entry_at(place),
    );
    entries
        .unwrap()
        .with_heads(
            group.sign(team_head_at(company, signed)),
            None,
            group.certificate(),
        )
        .unwrap()
}

fn team_head_at(company: &Company, signed: Stamp) -> TeamHead {
    let root = company.settled().rows().unwrap().root();
    TeamHead {
        signed,
        ..company.head_with(root)
    }
}

/// Carl takes Anna's laptop out while it lies in a drawer. It is switched on days later, and hears nothing else than `revoked`, so it cannot know how
/// old the head is. It says that it was Carl, with what it has read before and without it.
#[test]
fn a_laptop_says_who_took_it_out_and_needs_no_time_for_it() {
    let group = Group::new(GROUP, 3);
    let mut company = company();
    let before = read(&company);
    company.adds(3, &[], takes_the_laptop());
    let nothing_read = TeamLog::new(company.account(), TrustedKeys::none());
    let old = company.now();
    let proof = out(&company, &group, old);
    for log in [&before, &nothing_read] {
        let out = out_of_the_account(&group.key(), &anna(), &proof, log).unwrap();
        assert_eq!(out.entry, company.place());
        assert_eq!(out.by, OrderedBy::Member(member(3)));
        assert_eq!(out.at, company.now());
        assert_eq!(out.what, What::Device { disk: Disk::Keep });
    }
}

/// A server that somebody has broken into has the entries of the company and no key of the metadata group. And the head of the group alone, with no
/// order about the laptop, ends nothing either.
#[test]
fn a_server_alone_ends_nothing() {
    let group = Group::new(GROUP, 3);
    let mut company = company();
    let log = read(&company);
    let quiet = team_head_at(&company, company.now());
    let entries: Vec<_> = company.entries().cloned().collect();
    company.adds(3, &[], takes_the_laptop());
    let proof = out(&company, &group, company.now());
    let says = |proof: &RightProof| out_of_the_account(&group.key(), &anna(), proof, &log);
    assert!(says(&proof).is_ok());

    let other = Group::new(GROUP, 4);
    let of_another_group = out(&company, &other, company.now());
    let why = says(&of_another_group).unwrap_err();
    assert_eq!(why, NotShown::from(NoWord::OtherKey));
    assert!(!why.is_alarm());

    // The signature is the one under another head.
    let forged = RightProof {
        team_head: changed(&group.sign(quiet), *proof.team_head.told()),
        ..proof.clone()
    };
    let why = says(&forged).unwrap_err();
    let is_refused = matches!(why, NotShown::Asked(NotDone::NoWord(NoWord::Refused(_))));
    assert!(is_refused, "{why:?}");

    let without_an_order = RightProof {
        team: azlin_wire::values::List::new(entries).unwrap(),
        team_head: group.sign(quiet),
        ..proof
    };
    let why = says(&without_an_order).unwrap_err();
    assert_eq!(why, NotShown::Entries(NoProof::NotAsked));
}

/// The laptop has read the entry with which Carl was let go. A server leaves it out and shows an order that Carl signed afterwards.
#[test]
fn what_the_laptop_has_read_counts_against_a_server() {
    let group = Group::new(GROUP, 3);
    let mut company = company();
    let mut with_carl = company.clone();
    company.takes_out(3);
    let log = read(&company);
    with_carl.adds(3, &[], takes_the_laptop());
    let proof = out(&with_carl, &group, company.now());
    let why = out_of_the_account(&group.key(), &anna(), &proof, &log).unwrap_err();
    let why_not = match why {
        NotShown::Entries(ref why) => why,
        NotShown::OnlyAWord | NotShown::Asked(_) | NotShown::OwnList(_) => panic!("{why:?}"),
    };
    // Its log has another entry at this place than the server, or it goes further.
    assert!(
        matches!(
            why_not,
            NoProof::TwoHistories { .. } | NoProof::TooEarly { .. }
        ),
        "{why:?}"
    );
}

// ---- a space ----

fn grants(n: u8, role: GrantRole) -> SpaceOp {
    SpaceOp::Grant {
        to: GrantTo::Member(member(n)),
        role,
        cap_bytes: None,
        payer: Payer::Owner,
    }
}

fn request() -> SpaceOp {
    SpaceOp::RequestSet(FileRequest {
        request: INVOICES,
        key: seal_key(1),
        writer: None,
        expires: None,
        most_files: FileRequest::START_FILES,
        most_bytes: FileRequest::START_SIZE,
    })
}

/// The proof with heads that `group` signs at `signed`.
fn of_space(
    (company, space): (&Company, &Space),
    group: &Group,
    entries: RightEntries,
    signed: Stamp,
) -> RightProof {
    // Any servers: their signature is not used.
    let head = space.head(company, &azlin_guest_proof::testkit::Servers::default());
    let list = SpaceHead {
        signed,
        ..*head.told()
    };
    let team = group.sign(team_head_at(company, signed));
    let heads = (team, Some(group.sign(list)));
    let proof = entries.with_heads(heads.0, heads.1, group.certificate());
    proof.unwrap()
}

/// Bob may only send files. The key counts when the metadata group has signed both heads a moment ago, and when this device knows how late it is.
#[test]
fn the_key_of_a_request_needs_two_heads_of_now() {
    let group = Group::new(GROUP, 3);
    let company = company();
    let mut space = Space::new(&company, 1, 7);
    space.adds(&company, 1, Authority::Manager, request());
    let signatures = document_verifier();
    let entries = show_request(
        &company.settled(),
        space.state(),
        &INVOICES,
        (&signatures, company.now()),
        &mut |place| company.entry_at(place),
        &mut |place| space.entry_at(place),
    );
    let entries = entries.unwrap();
    let of = |signed| of_space((&company, &space), &group, entries.clone(), signed);
    let now = Some(told_now(&group, NOW));
    let about = (company.account(), space.id());
    let checked = |now, proof: &RightProof| -> Result<MadeBy, NotShown> {
        let heads = heads(&group.key(), now, about, proof)?;
        let reader = Reader {
            account: company.account(),
            signatures: &signatures,
            own: None,
            list: None,
            passkeys: None,
        };
        reader
            .who_made(space.id(), &INVOICES, proof, &heads)
            .map_err(NotShown::from)
    };
    let made = checked(now, &of(NOW)).unwrap();
    assert_eq!(made.request.key, seal_key(1));
    assert_eq!(made.by, member(1));

    let yesterday = Stamp::from_secs(NOW.as_secs() - 24 * 3600);
    let why = checked(now, &of(yesterday)).unwrap_err();
    let is_old = matches!(why, NotShown::Asked(NotDone::NoWord(NoWord::NotFresh(_))));
    assert!(is_old, "{why:?}");
    let why = checked(None, &of(NOW)).unwrap_err();
    assert_eq!(why, NotShown::from(NoWord::NoTime));
    let one_head = RightProof {
        space_head: Setting::Unset,
        ..of(NOW)
    };
    let why = checked(now, &one_head).unwrap_err();
    assert_eq!(why, NotShown::from(NoWord::NotSigned));
}

/// Anna's right in the space is taken back. Her laptop has read both lists before.
#[test]
fn whoever_is_out_of_a_space_hears_who_ended_it() {
    let group = Group::new(GROUP, 3);
    let mut company = company();
    let mut space = Space::new(&company, 1, 7);
    let mut times = vec![company.now()];
    space.adds(
        &company,
        1,
        Authority::Manager,
        grants(4, GrantRole::Editor),
    );
    times.push(company.now());
    let log = read(&company);
    let mut list = MemberList::new(space.id(), &log);
    let rows = times.iter().enumerate().map(|(place, time)| {
        let seq = azlin_seams::ChainSeq::new(place as u64);
        SpaceRow {
            seq,
            time: *time,
            entry: space.entry_at(seq).unwrap(),
        }
    });
    let rows: Vec<SpaceRow> = rows.collect();
    list.take(&rows, &log, company.now()).unwrap();

    company.waits(3600);
    let me = Grantee::Member(member(4));
    space.adds(
        &company,
        1,
        Authority::Manager,
        SpaceOp::Revoke { grantee: me },
    );
    let signatures = document_verifier();
    let entries = show_out_of_a_space(
        &company.settled(),
        space.state(),
        &me,
        (&signatures, company.now()),
        &mut |place| company.entry_at(place),
        &mut |place| space.entry_at(place),
    );
    let proof = of_space((&company, &space), &group, entries.unwrap(), NOW);
    let now = Some(told_now(&group, NOW));
    let both = (&log, &list);
    let out = out_of_a_space(&group.key(), now, &me, &proof, both).unwrap();
    assert_eq!(out.entry.seq, azlin_seams::ChainSeq::new(2));
    assert_eq!(out.by, member(1));
    // Dora never had a right there.
    let dora = Grantee::Member(member(5));
    let why = out_of_a_space(&group.key(), now, &dora, &proof, both).unwrap_err();
    assert_eq!(why, NotShown::Entries(NoProof::NotAsked));
    // A laptop that has never read the list has no file of the space.
    let empty = MemberList::new(space.id(), &log);
    let why = out_of_a_space(&group.key(), now, &me, &proof, (&log, &empty)).unwrap_err();
    assert_eq!(why, NotShown::Entries(NoProof::OwnLogNotRead));
}
