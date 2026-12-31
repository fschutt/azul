//! What the author of an order was, for a device that knows his company only by proofs. In a conversation only a
//! manager makes somebody an administrator of it, and a guest checks that as everybody else does.

mod common;

use azlin_guest_proof::testkit::{device, group, member, Company, Servers};
use azlin_known::{Read, Why};
use azlin_seams::ChainSeq;
use azlin_space_log::Position;
use azlin_spaces::{GrantRole, GrantTo, OtherTeam, RoleThen, SpaceRole, ToAsk};
use azlin_teamlog::Role;
use azlin_wire::verbs::WhoIs;

use common::*;

const NOT_SHOWN: Read<RoleThen> = Read::NotKnown(Why::NoAnswer);

fn was(role: Option<SpaceRole>, rank: Role) -> Read<RoleThen> {
    Read::Known(RoleThen { role, rank })
}

fn is_in_leads(n: u8) -> WhoIs {
    WhoIs::InGroup {
        member: member(n),
        group: group(2),
    }
}

/// Anna (5) and Bob (6) write in their own names, and "leads" (2) manages the conversation. Bob is in "leads".
/// Eve (1) opened the account and manages the conversation herself.
fn a_conversation() -> (Company, Folder) {
    let mut ours = Company::new(1);
    ours.makes_group(2, None);
    ours.lets_in(1, 5, Role::Member, &[]);
    ours.lets_in(1, 6, Role::Member, &[2]);
    let mut folder = Folder::of(&ours);
    for n in [5, 6] {
        folder.lets_in(&ours, GrantTo::Member(member(n)), GrantRole::Editor);
    }
    folder.lets_in(&ours, GrantTo::Group(group(2)), GrantRole::Manager);
    (ours, folder)
}

/// What Anna writes counts without a word about "leads". What she orders waits for it.
#[test]
fn a_group_that_would_make_somebody_a_manager_has_to_be_shown() {
    let servers = Servers::default();
    let (ours, folder) = a_conversation();
    let (at, now) = (folder.place(&ours), ours.now());
    let mut carols = Phone::of(&servers, &ours);
    let [anna, bob, eve] = [5, 6, 1].map(|n| colleague(&ours, n));
    let in_leads = |n| ToAsk::InGroup {
        account: ours.account(),
        member: member(n),
        group: group(2),
    };

    let her_device = ToAsk::Device {
        account: ours.account(),
        device: device(5),
    };
    let ask = folder.to_ask_for_standing(&[&carols.knows], &anna, &at, now);
    assert_eq!(ask, [her_device]);
    for n in [5, 6, 1] {
        carols.asks(&ours, &whose(n)).expect("a right answer");
    }

    let others: [&dyn OtherTeam; 1] = [&carols.knows];
    let says = |who| folder.standing(&[], &others, who, &at, now);
    let ask = |who| folder.to_ask_for_standing(&others, who, &at, now);
    assert!(may(&folder.writer(&[], &others, &anna, &at, now), &anna));
    assert!(folder.to_ask(&[], &others, &anna, &at, now).is_empty());
    for (who, n) in [(&anna, 5), (&bob, 6)] {
        assert_eq!(says(who), NOT_SHOWN);
        assert_eq!(ask(who), [in_leads(n)]);
    }
    // No group makes Eve more than she is.
    assert_eq!(says(&eve), was(Some(SpaceRole::Manager), Role::Owner));
    assert!(ask(&eve).is_empty());

    for n in [5, 6] {
        let answer = carols.asks(&ours, &is_in_leads(n));
        answer.expect("a right answer");
    }
    let others: [&dyn OtherTeam; 1] = [&carols.knows];
    let says = |who| folder.standing(&[], &others, who, &at, now);
    assert_eq!(says(&bob), was(Some(SpaceRole::Manager), Role::Member));
    // Rows show that somebody is in a group. That he is in no other way in it, they cannot show.
    assert_eq!(says(&anna), NOT_SHOWN);
}

/// A group that only reads makes nobody stronger who writes in his own name.
#[test]
fn a_group_that_adds_nothing_is_not_asked_about() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    ours.makes_group(2, None);
    ours.lets_in(1, 5, Role::Member, &[]);
    let mut folder = Folder::of(&ours);
    folder.lets_in(&ours, GrantTo::Member(member(5)), GrantRole::Editor);
    folder.lets_in(&ours, GrantTo::Group(group(2)), GrantRole::Viewer);
    let (at, now) = (folder.place(&ours), ours.now());
    let anna = colleague(&ours, 5);
    let mut carols = Phone::of(&servers, &ours);
    carols.asks(&ours, &whose(5)).expect("a right answer");
    let others: [&dyn OtherTeam; 1] = [&carols.knows];
    let says = folder.standing(&[], &others, &anna, &at, now);
    assert_eq!(says, was(Some(SpaceRole::Editor), Role::Member));
    let ask = folder.to_ask_for_standing(&others, &anna, &at, now);
    assert!(ask.is_empty());
}

/// Bob leaves the company. His orders from before go on to count, and one with a later place has no weight.
#[test]
fn an_order_of_somebody_who_left_counts_from_the_time_when_he_was_there() {
    let servers = Servers::default();
    let (mut ours, folder) = a_conversation();
    let within = ours.place().seq;
    ours.takes_out(6);
    let after = ours.place().seq;
    let mut carols = Phone::of(&servers, &ours);
    for who in [whose(6), is_in_leads(6)] {
        carols.asks(&ours, &who).expect("a right answer");
    }
    let bob = colleague(&ours, 6);
    let says = |team_log| {
        let at = Position {
            team_log: named(team_log),
            ..folder.place(&ours)
        };
        folder.standing(&[], &[&carols.knows], &bob, &at, ours.now())
    };
    assert_eq!(says(within), was(Some(SpaceRole::Manager), Role::Member));
    assert_eq!(says(after), Read::NotThere);
}

/// The owner of another company is an editor in our conversation. We have our own log and not his.
#[test]
fn a_guest_is_a_guest_whatever_he_is_at_home() {
    let servers = Servers::default();
    let (ours, mut folder) = a_conversation();
    let theirs = Company::new(2);
    folder.lets_in_guest(&ours, &theirs, 1);
    let (at, now) = (folder.place(&ours), ours.now().max(theirs.now()));
    let owner = guest(&theirs, 1, theirs.place().seq);
    let mut annas = Phone::of(&servers, &theirs);
    let logs = [ours.state()];
    let says = folder.standing(&logs, &[&annas.knows], &owner, &at, now);
    assert_eq!(says, NOT_SHOWN);
    annas.asks(&theirs, &whose(1)).expect("a right answer");
    let says = folder.standing(&logs, &[&annas.knows], &owner, &at, now);
    assert_eq!(says, was(Some(SpaceRole::Editor), Role::Guest));

    // He has his own log and not ours. As long as nobody has shown how far ours goes, a place in it is only a
    // number.
    let mut his = Phone::of(&servers, &ours);
    let logs = [theirs.state()];
    let says = folder.standing(&logs, &[&his.knows], &owner, &at, now);
    assert_eq!(says, NOT_SHOWN);
    his.asks(&ours, &whose(1)).expect("a right answer");
    let says = folder.standing(&logs, &[&his.knows], &owner, &at, now);
    assert_eq!(says, was(Some(SpaceRole::Editor), Role::Guest));
}

/// At every place of a log with changes: a proof says the same as the log, or that it does not know.
#[test]
fn a_proof_says_of_an_author_what_the_log_says() {
    let servers = Servers::default();
    let mut ours = Company::new(1);
    let mut folder = Folder::of(&ours);
    folder.lets_in(&ours, GrantTo::Member(member(5)), GrantRole::Viewer);
    folder.lets_in(&ours, GrantTo::Group(group(2)), GrantRole::Manager);
    ours.makes_group(2, None);
    ours.lets_in(1, 5, Role::Member, &[]);
    ours.lets_in(1, 6, Role::Member, &[2]);
    ours.puts(5, 2, true);
    ours.gets_role(5, Role::Admin);
    ours.puts(5, 2, false);
    ours.takes_out(6);
    ours.lets_in(1, 7, Role::Member, &[]);

    let mut carols = Phone::of(&servers, &ours);
    let people = [1, 5, 6, 7];
    for n in people {
        for who in [whose(n), is_in_leads(n)] {
            carols.asks(&ours, &who).expect("a right answer");
        }
    }
    let log = ours.settled();
    let last = ours.place().seq;
    let places = || {
        let from_the_first = std::iter::successors(Some(ChainSeq::MIN), |place| place.next());
        from_the_first.take_while(|place| *place <= last)
    };
    for n in people {
        let author = colleague(&ours, n);
        let mut is_open = 0;
        for team_log in places() {
            let at = Position {
                team_log: named(team_log),
                ..folder.place(&ours)
            };
            let by_the_log = folder.standing(&[&log], &[], &author, &at, ours.now());
            let by_proofs = folder.standing(&[], &[&carols.knows], &author, &at, ours.now());
            match by_proofs {
                Read::Known(_) | Read::NotThere => {
                    assert_eq!(by_proofs, by_the_log, "member {n} at {team_log:?}");
                }
                Read::NotKnown(_) => is_open += 1,
            }
        }
        // Eve needs no group, and Bob was in "leads" from his first day to his last.
        if n == 1 || n == 6 {
            assert_eq!(is_open, 0, "member {n}");
        }
    }
}
