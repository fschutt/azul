//! People of the company that a folder belongs to, as one of its guests sees them, and their groups.

mod common;

use std::collections::BTreeSet;

use azlin_guest_proof::testkit::{device, group, member, Company, Servers, A_WEEK};
use azlin_guest_proof::NotShown;
use azlin_known::{Read, Why};
use azlin_seams::ChainSeq;
use azlin_space_log::{Position, Writer};
use azlin_spaces::{GrantRole, GrantTo, InGroup, Moment, OtherTeam, ToAsk};
use azlin_teamlog::rows::{is_in, is_in_everyone, open, GroupRow, NoRow, Row, RowWay};
use azlin_teamlog::{read_entry, GroupKind, GroupRole, Op, Role, SentEntry, TeamState};
use azlin_wire::values::Setting;
use azlin_wire::verbs::{ProvenRow, WhoIs};

use common::*;

fn is_in_group(n: u8, of: u8) -> WhoIs {
    WhoIs::InGroup {
        member: member(n),
        group: group(of),
    }
}

/// Our folder has a guest, Carol of another company, and two of us write in it: Anna in her own name and Bob
/// through the group "sales". Carol checks what we write, and we check what she writes.
#[test]
fn a_guest_takes_an_entry_of_a_member_and_a_member_one_of_a_guest() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    let mut theirs = Company::new(2);
    ours.lets_in(1, 5, Role::Member, &[]);
    // "Sales" (2) stands below "the company" (1), and the grant names the upper one.
    ours.makes_group(1, None);
    ours.makes_group(2, Some(1));
    ours.lets_in(1, 6, Role::Member, &[2]);
    theirs.lets_in(1, 3, Role::Member, &[]);
    let mut folder = Folder::of(&ours);
    folder.lets_in(&ours, GrantTo::Member(member(5)), GrantRole::Editor);
    folder.lets_in(&ours, GrantTo::Group(group(1)), GrantRole::Editor);
    folder.lets_in_guest(&ours, &theirs, 3);
    let at = folder.place(&ours);
    let now = ours.now().max(theirs.now());

    // One of us has our log.
    let mut anna = Phone::of(&servers, &theirs);
    let carol = guest(&theirs, 3, theirs.place().seq);
    let logs = [ours.state()];
    let ask = folder.to_ask(&logs, &[&anna.knows], &carol, &at, now);
    let her_phone = ToAsk::Device {
        account: theirs.account(),
        device: device(3),
    };
    assert_eq!(ask, [her_phone]);
    anna.asks(&theirs, &whose(3)).expect("a right answer");
    let says = folder.writer(&logs, &[&anna.knows], &carol, &at, now);
    assert!(may(&says, &carol));

    // Carol has hers and not ours.
    let mut carols = Phone::of(&servers, &ours);
    let logs = [theirs.state()];
    let [anna, bob, eve] = [5, 6, 1].map(|n| colleague(&ours, n));
    for author in [&anna, &bob, &eve] {
        let says = folder.writer(&logs, &[&carols.knows], author, &at, now);
        assert_eq!(says, Read::NotKnown(Why::NoAnswer));
    }
    for n in [5, 6, 1] {
        carols.asks(&ours, &whose(n)).expect("a right answer");
    }
    let says = folder.writer(&logs, &[&carols.knows], &anna, &at, now);
    assert!(may(&says, &anna));
    // Of Bob she knows who he is, and not yet that he is in the group.
    let ask = folder.to_ask(&logs, &[&carols.knows], &bob, &at, now);
    let in_group = ToAsk::InGroup {
        account: ours.account(),
        member: member(6),
        group: group(1),
    };
    assert_eq!(ask, [in_group]);
    carols
        .asks(&ours, &is_in_group(6, 1))
        .expect("a right answer");
    let says = folder.writer(&logs, &[&carols.knows], &bob, &at, now);
    assert!(may(&says, &bob));
    assert!(folder
        .to_ask(&logs, &[&carols.knows], &bob, &at, now)
        .is_empty());
}

/// Bob was in "sales" from entry 5 to entry 41. His entries from that time count on a phone that Carol bought
/// today, and later ones do not.
#[test]
fn an_entry_of_somebody_who_left_the_group_still_counts_on_a_new_device() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.makes_group(2, None);
    ours.lets_in(1, 6, Role::Member, &[]);
    let mut folder = Folder::of(&ours);
    folder.lets_in(&ours, GrantTo::Group(group(2)), GrantRole::Editor);
    let before = ours.place().seq;
    ours.puts(6, 2, true);
    let within = ours.place().seq;
    ours.puts(6, 2, false);
    let after = ours.place().seq;
    let mut carols = Phone::of(&servers, &ours);
    let who = is_in_group(6, 2);
    carols.asks(&ours, &whose(6)).expect("a right answer");
    carols.asks(&ours, &who).expect("a right answer");
    let bob = colleague(&ours, 6);
    let says = |team_log| {
        let at = Position {
            team_log: named(team_log),
            ..folder.place(&ours)
        };
        folder.writer(&[], &[&carols.knows], &bob, &at, ours.now())
    };
    assert!(may(&says(within), &bob));
    for place in [before, after] {
        let says = says(place);
        assert!(!matches!(says, Read::Known(Writer::May(_))), "{says:?}");
    }
}

/// The same when he left the company.
#[test]
fn an_entry_of_somebody_who_left_the_company_still_counts_on_a_new_device() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.makes_group(2, None);
    ours.lets_in(1, 6, Role::Member, &[2]);
    let mut folder = Folder::of(&ours);
    folder.lets_in(&ours, GrantTo::Group(group(2)), GrantRole::Editor);
    let within = ours.place().seq;
    ours.takes_out(6);
    let after = ours.place().seq;
    let mut carols = Phone::of(&servers, &ours);
    carols.asks(&ours, &whose(6)).expect("a right answer");
    carols
        .asks(&ours, &is_in_group(6, 2))
        .expect("a right answer");
    let bob = colleague(&ours, 6);
    let says = |team_log| {
        let at = Position {
            team_log: named(team_log),
            ..folder.place(&ours)
        };
        folder.writer(&[], &[&carols.knows], &bob, &at, ours.now())
    };
    assert!(may(&says(within), &bob));
    assert_eq!(says(after), Read::Known(Writer::MayNot));
}

/// The answer has the entries of the one who was asked about and of those who let him in, and no name.
#[test]
fn an_answer_names_nobody_else() {
    let mut ours = Company::new(1);
    ours.lets_in(1, 4, Role::Member, &[]);
    ours.gets_role(4, Role::Admin);
    for n in [5, 6, 7] {
        ours.lets_in(4, n, Role::Member, &[]);
    }
    let proof = ours.shows(&whose(6)).expect("an answer");
    let mut people = BTreeSet::new();
    for sent in proof.entries.as_slice() {
        assert_eq!(sent.names, Setting::Unset);
        assert!(sent.passkeys.as_slice().is_empty());
        let entry = read_entry(SentEntry {
            entry: sent.entry.as_bytes().to_vec(),
            signatures: sent.signatures.as_bytes().to_vec(),
            cosigners: Vec::new(),
            passkeys: Vec::new(),
            names: None,
        });
        match entry.expect("an entry").op {
            Op::Genesis { owner: member, .. }
            | Op::MemberInvite { member, .. }
            | Op::MemberJoin { member, .. }
            | Op::MemberRole { member, .. } => {
                people.insert(member);
            }
            other => panic!("nobody needs {other:?}"),
        }
    }
    assert_eq!(people, [member(1), member(4), member(6)].into());
    // Three members with one device each.
    assert_eq!(proof.rows.as_slice().len(), 6);
}

/// Twelve administrators, each let in by the one before. That is more than an answer holds, and it says so.
#[test]
fn a_way_back_that_is_too_long_is_said() {
    let mut ours = Company::new(1);
    for n in 2..14 {
        ours.lets_in(n - 1, n, Role::Member, &[]);
        ours.gets_role(n, Role::Admin);
    }
    assert!(ours.shows(&whose(4)).is_ok());
    assert_eq!(ours.shows(&whose(13)), Err(NotShown::TooLong));
}

/// Every member and every group of a company: the rows say the same as the state that has read the log.
#[test]
fn the_rows_say_who_is_in_a_group_as_the_log_does() {
    let mut ours = Company::new(1);
    ours.makes_group(1, None);
    ours.makes_group(2, Some(1));
    ours.makes_group(3, Some(2));
    ours.makes_group(4, None);
    ours.lets_in(1, 5, Role::Member, &[3]);
    ours.lets_in(1, 6, Role::Guest, &[3]);
    ours.lets_in(1, 7, Role::Member, &[2, 4]);
    let project = Op::GroupKind {
        group: group(4),
        kind: GroupKind::Project,
    };
    ours.adds(1, &[], project);
    let until = azlin_seams::Stamp::from_secs(ours.now().as_secs() + A_WEEK);
    let ends = Op::GroupRole {
        group: group(4),
        member: member(7),
        role: GroupRole::Member,
        ends: Some(until),
    };
    ours.adds(1, &[], ends);
    ours.lets_in(1, 8, Role::Member, &[]);
    ours.takes_out(5);
    let state = ours.settled();
    for now in [ours.now(), until] {
        for n in [1, 5, 6, 7, 8] {
            for of in [1, 2, 3, 4] {
                let by_the_rows = rows_say(&state, n, of, now);
                let by_the_log = state.is_effective_member(&member(n), &group(of), now);
                assert_eq!(
                    by_the_rows, by_the_log,
                    "member {n} in group {of} at {now:?}"
                );
            }
        }
    }
}

fn rows_say(state: &TeamState, n: u8, of: u8, now: azlin_seams::Stamp) -> bool {
    let who = state.member_row(&member(n)).expect("a member");
    let whole = state.group_row(&group(of)).expect("a group");
    if is_in_everyone(&who, &whole, now) {
        return true;
    }
    [1, 2, 3, 4].into_iter().any(|direct| {
        let Some(row) = state.in_group_row(&group(direct), &member(n)) else {
            return false;
        };
        let mut way: Vec<GroupRow> = vec![state.group_row(&group(direct)).expect("a group")];
        while let Some(above) = way.last().and_then(|highest| highest.parent) {
            if way.last().is_some_and(|highest| highest.id == group(of)) {
                break;
            }
            way.push(state.group_row(&above).expect("a group"));
        }
        way.last().is_some_and(|highest| highest.id == group(of)) && is_in(&who, &row, &way, now)
    })
}

/// Somebody asks for people who are there, who have left, and who never were. The open rows are those of the one
/// who was asked for and of member 1, who let in all of them. What stands beside a missing row comes closed.
#[test]
fn a_guest_sees_no_row_of_somebody_else() {
    let mut ours = Company::new(1);
    ours.makes_group(2, None);
    for n in 5..12 {
        ours.lets_in(1, n, Role::Member, &[2]);
    }
    ours.puts(6, 2, false);
    ours.takes_out(7);
    let root = ours.settled().rows().expect("a tree").root();
    for n in [5, 6, 7, 100, 101, 102] {
        for who in [whose(n), who(n), is_in_group(n, 2)] {
            let proof = ours.shows(&who).expect("an answer");
            let size = proof.size.get();
            for row in proof.rows.as_slice() {
                let row = open(&way_of(row), size, &root).expect("a right row");
                let is_about = match &row {
                    Row::Member(row) => [member(1), member(n)].contains(&row.id),
                    Row::Device(row) => [member(1), member(n)].contains(&row.member),
                    Row::InGroup(row) => row.member == member(n),
                    Row::Group(row) => row.id == group(2),
                    Row::State(_) => false,
                };
                assert!(is_about, "{who:?} brought {row:?}");
            }
            let Setting::Is(beside) = &proof.neighbours else {
                continue;
            };
            for beside in [&beside.before, &beside.after] {
                if let Setting::Is(row) = beside {
                    let opened = open(&way_of(row), size, &root);
                    assert_eq!(opened, Err(NoRow::Closed), "{who:?}");
                }
            }
        }
    }
}

fn way_of(row: &ProvenRow) -> RowWay {
    RowWay {
        row: row.row.as_bytes().to_vec(),
        place: row.place.get(),
        path: row.path.as_slice().to_vec(),
    }
}

/// A folder in which everybody of the company writes. Bob wrote in it until he left. His entries from that time
/// count on a phone that Carol bought today.
#[test]
fn somebody_who_wrote_because_everybody_may_still_counts_after_he_left() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.makes_group(2, None);
    let everybody = Op::GroupKind {
        group: group(2),
        kind: GroupKind::Everyone,
    };
    ours.adds(1, &[], everybody);
    ours.lets_in(1, 5, Role::Member, &[]);
    ours.lets_in(1, 6, Role::Member, &[]);
    let mut folder = Folder::of(&ours);
    folder.lets_in(&ours, GrantTo::Group(group(2)), GrantRole::Editor);
    let within = ours.place().seq;
    ours.takes_out(6);
    let after = ours.place().seq;
    let mut carols = Phone::of(&servers, &ours);
    for n in [5, 6] {
        carols.asks(&ours, &whose(n)).expect("a right answer");
        let answer = carols.asks(&ours, &is_in_group(n, 2));
        answer.expect("a right answer");
    }
    let says = |n, team_log| {
        let at = Position {
            team_log: named(team_log),
            ..folder.place(&ours)
        };
        let author = colleague(&ours, n);
        let says = folder.writer(&[], &[&carols.knows], &author, &at, ours.now());
        may(&says, &author)
    };
    assert!(says(6, within));
    assert!(!says(6, after));
    assert!(says(5, after));
}

/// The whole way back through a proof says the same.
#[test]
fn a_proof_says_who_is_in_a_group() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.makes_group(1, None);
    ours.makes_group(2, Some(1));
    ours.lets_in(1, 5, Role::Member, &[2]);
    ours.lets_in(1, 6, Role::Member, &[]);
    let at = Moment {
        place: ours.place().seq,
        time: ours.now(),
        now: ours.now(),
    };
    let mut phone = Phone::of(&servers, &ours);
    for (n, of) in [(5, 1), (5, 2), (6, 2)] {
        phone.asks(&ours, &is_in_group(n, of)).expect("an answer");
        let says = phone.knows.in_group(&member(n), &group(of), &at);
        let expected = if n == 5 {
            Read::Known(InGroup::Yes)
        } else {
            // The rows do not show that he is in no group, so this is no "no". It only says that somebody has asked.
            Read::Known(InGroup::NotShown)
        };
        assert_eq!(says, expected, "member {n} in group {of}");
    }
    let says = phone.knows.in_group(&member(6), &group(1), &at);
    assert_eq!(says, Read::NotKnown(Why::NoAnswer), "nobody has asked");
    // At the first entry nobody was in a group.
    let first = Moment {
        place: ChainSeq::MIN,
        ..at
    };
    let says = phone.knows.in_group(&member(5), &group(2), &first);
    assert_eq!(says, Read::NotKnown(Why::NoAnswer));
}
