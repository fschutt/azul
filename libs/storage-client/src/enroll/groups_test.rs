//! Groups are made and changed, and the keys go along. The servers have what a real device sends them, and each person opens
//! with her own keys what is sealed to her.

use azlin_keys::strong::{hierarchy::open_group_key, KeyBundle, StrongEnvelope, StrongKeys};
use azlin_policy::PolicyPatch;
use azlin_regbase::ClientVersion;
use azlin_seams::{AccountKind, Epoch, GroupId, KeyId, MemberId, Stamp};
use azlin_teamlog::{GroupKind, GroupRole, GroupState, PolicyScope, TeamState, A_DAY};
use azlin_wire::{
    values::Setting,
    verbs::{KeyOf, WrappedKey},
};
use azul_crypto::{kem::KemPublic, policy::Policy};

use super::{
    end_project, make_group, move_group, people_in, people_out, rename_group, set_group_role,
    set_group_state, GroupChange, NewGroup, NoGroupOrder,
};
use crate::{
    enroll::{
        company_test::{at, drawn, Company, DAY, HOUR, LATER},
        set_rules, Needs, Sooner, Until,
    },
    new_keys::{
        names::{Name, Names},
        Outcome, TeamJustRead,
    },
    signed_in::OpensWith,
};

const FIRST: Epoch = Epoch::FIRST;

fn second() -> Epoch {
    FIRST.next().unwrap()
}

fn name(text: &str) -> Name {
    Name::new(text).unwrap()
}

fn department(called: &str, people: Vec<MemberId>) -> NewGroup {
    NewGroup {
        name: name(called),
        within: None,
        kind: GroupKind::Department,
        people,
    }
}

impl Company {
    /// Anna's phone reads the log, and does something with the groups at once.
    fn with_groups<T>(&self, now: Stamp, does: impl FnOnce(&TeamJustRead<'_>) -> T) -> T {
        does(&TeamJustRead::of(&self.servers.log(now), self.phone(), now).unwrap())
    }

    /// The names that Anna reads.
    fn names(&self, now: Stamp) -> Names {
        let anna = OpensWith::new(self.anna.member(), [self.anna.person()]).unwrap();
        Names::read(&self.servers.log(now), &anna, &self.servers.wraps, now)
    }

    fn make(&self, new: &NewGroup, seed: u64, now: Stamp) -> GroupChange {
        let names = self.names(now);
        self.with_groups(now, |lists| {
            make_group(lists, &names, new, &mut drawn(seed)).unwrap()
        })
    }

    /// The servers take it, and Anna sees it in the log.
    fn sends(&mut self, change: &GroupChange, now: Stamp) {
        let send = change.send();
        assert_eq!(send.outcome(&self.servers.log(now)), Outcome::NotThere);
        self.servers.take(send.change(), now);
        assert_eq!(send.outcome(&self.servers.log(now)), Outcome::Counts);
    }

    fn has(&mut self, new: &NewGroup, seed: u64, now: Stamp) -> GroupId {
        let made = self.make(new, seed, now);
        self.sends(&made, now);
        made.group()
    }

    fn team_at(&self, now: Stamp) -> TeamState {
        self.servers.log(now).at(now)
    }

    /// The number of the newest key of the group, when this person opens it with one of the envelopes that the servers have.
    fn opens(&self, person: &KeyBundle, group: GroupId, now: Stamp) -> Option<Epoch> {
        let team = self.team_at(now);
        let newest = team.group_key(&group)?;
        let named = KemPublic {
            suite: newest.public.suite(),
            bytes: newest.public.keys().to_vec(),
        };
        let person = StrongKeys::from_bundle(person).unwrap();
        let mine = KeyId::of_kem(&person.public().unwrap().kem);
        let policy = Policy::strongest().at(now.as_secs());
        let is_for_her = |wrap: &&WrappedKey| {
            (wrap.of, wrap.epoch, wrap.recipient) == (KeyOf::Group { group }, newest.epoch, mine)
        };
        let wrap = self.servers.wraps.iter().find(is_for_her)?;
        let envelope = StrongEnvelope::from_bytes(&policy, wrap.envelope.as_bytes()).unwrap();
        let secret = person.kem_secret();
        open_group_key(&policy, &envelope, &group, newest.epoch, &named, secret).unwrap();
        Some(newest.epoch)
    }

    fn bob_opens(&self, group: GroupId, now: Stamp) -> Option<Epoch> {
        self.opens(self.bob.person(), group, now)
    }

    fn carol_opens(&self, group: GroupId, now: Stamp) -> Option<Epoch> {
        self.opens(self.carol.person(), group, now)
    }

    fn bobs_id(&self) -> MemberId {
        self.bob.invitation().member
    }

    fn carols_id(&self) -> MemberId {
        self.carol.invitation().member
    }

    fn no_key_is_due(&self, now: Stamp) -> bool {
        self.with_groups(now, |lists| lists.next_groups().unwrap().is_empty())
    }
}

/// How many entries the change has.
fn entries(change: &GroupChange) -> usize {
    change.send().change().entries.as_slice().len()
}

#[test]
fn a_new_group_gets_its_key_with_the_same_order() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let made = company.make(&department("Berlin", vec![company.bobs_id()]), 50, now);
    let berlin = made.group();
    assert_eq!(entries(&made), 3, "the group, Bob, and the key");
    assert_eq!(made.send().keys(), [(berlin, FIRST)]);
    assert!(made.left().is_empty() && made.send().later().is_empty());

    company.sends(&made, now);
    assert!(company.no_key_is_due(now));
    assert_eq!(company.bob_opens(berlin, now), Some(FIRST));
    // Anna has made the key and is not in the group. She has no envelope with it.
    let anna = company.anna.person();
    assert_eq!(company.opens(anna, berlin, now), None);
    // Everybody in the account reads the name. A server has only the sealed one.
    assert_eq!(company.names(now).group(&berlin), Some(&name("Berlin")));
    let first = made.send().change().entries.as_slice().first().unwrap();
    assert!(matches!(first.names, Setting::Is(_)));
}

#[test]
fn a_group_with_nobody_in_it_gets_its_key_with_the_first_person() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let made = company.make(&department("Berlin", Vec::new()), 50, now);
    let berlin = made.group();
    assert_eq!((entries(&made), made.send().keys()), (1, [].as_slice()));
    company.sends(&made, now);
    assert!(company.no_key_is_due(now), "nobody could open one");

    let both = [company.bobs_id(), company.carols_id()];
    let come = company.with_groups(now, |lists| {
        people_in(lists, berlin, &both, &mut drawn(51)).unwrap()
    });
    assert_eq!(come.send().keys(), [(berlin, FIRST)]);
    company.sends(&come, now);
    assert_eq!(company.bob_opens(berlin, now), Some(FIRST));
    assert_eq!(company.carol_opens(berlin, now), Some(FIRST));
}

#[test]
fn whoever_leaves_a_group_has_no_key_of_it_from_then_on() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let both = vec![company.bobs_id(), company.carols_id()];
    let berlin = company.has(&department("Berlin", both), 50, now);
    assert_eq!(company.carol_opens(berlin, now), Some(FIRST));

    let now = at(LATER + HOUR);
    let carol = [company.carols_id()];
    let out = |company: &Company| {
        company.with_groups(now, |lists| {
            people_out(lists, berlin, &carol, &mut drawn(51))
        })
    };
    let goes = out(&company).unwrap();
    assert_eq!(goes.send().keys(), [(berlin, second())]);
    company.sends(&goes, now);
    assert_eq!(company.bob_opens(berlin, now), Some(second()));
    assert_eq!(company.carol_opens(berlin, now), None);
    assert!(company.no_key_is_due(now));
    // The same order once more would say something that is so already.
    assert_eq!(out(&company).err(), Some(NoGroupOrder::Nobody));
}

/// The key of a group stays when somebody comes. She gets it from a device of the group.
#[test]
fn whoever_comes_later_is_in_the_group_and_brings_no_new_key() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let berlin = company.has(&department("Berlin", vec![company.bobs_id()]), 50, now);
    let carol = [company.carols_id()];
    let comes = company.with_groups(now, |lists| {
        people_in(lists, berlin, &carol, &mut drawn(51)).unwrap()
    });
    assert_eq!((entries(&comes), comes.send().keys()), (1, [].as_slice()));
    company.sends(&comes, now);
    let role = company
        .team_at(now)
        .groups()
        .role_in(&berlin, &carol[0], now);
    assert_eq!(role, Some(GroupRole::Member));
    assert!(company.no_key_is_due(now));

    let again = company.with_groups(now, |lists| {
        people_in(lists, berlin, &carol, &mut drawn(52)).err()
    });
    assert_eq!(again, Some(NoGroupOrder::Nobody));
    let nowhere = GroupId::from_bytes([9; 16]);
    let again = company.with_groups(now, |lists| {
        people_in(lists, nowhere, &carol, &mut drawn(52)).err()
    });
    assert_eq!(again, Some(NoGroupOrder::NoSuchGroup));
}

#[test]
fn people_for_whom_a_change_has_no_room_are_named() {
    let company = Company::of(AccountKind::Team);
    let everybody = vec![
        company.anna.member(),
        company.bobs_id(),
        company.carols_id(),
    ];
    let fair = NewGroup {
        kind: GroupKind::Project,
        ..department("Fair", everybody.clone())
    };
    let made = company.make(&fair, 50, at(LATER));
    assert_eq!(entries(&made), 4, "the group, its kind, Anna, and the key");
    assert_eq!(made.left(), &everybody[1..]);
}

#[test]
fn without_the_key_of_the_names_no_group_is_made_and_none_gets_another_name() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let none = Names::default();
    let new = department("Berlin", Vec::new());
    let made = company.with_groups(now, |lists| {
        make_group(lists, &none, &new, &mut drawn(50)).err()
    });
    assert_eq!(made, Some(NoGroupOrder::NoKeyOfNames));

    let berlin = company.has(&new, 50, now);
    let other = name("Berlin and Potsdam");
    let renamed = |names: &Names| {
        company.with_groups(now, |lists| {
            rename_group(lists, names, berlin, &other, &mut drawn(51))
        })
    };
    assert_eq!(renamed(&none).err(), Some(NoGroupOrder::NoKeyOfNames));
    let renamed = renamed(&company.names(now)).unwrap();
    company.sends(&renamed, now);
    assert_eq!(company.names(now).group(&berlin), Some(&other));
}

/// Carol helps for an hour. Afterwards the log still lists her, and to put her in once more has to change something.
#[test]
fn somebody_whose_time_in_a_group_is_over_comes_back() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let carol = company.carols_id();
    let berlin = company.has(
        &department("Berlin", vec![company.bobs_id(), carol]),
        50,
        now,
    );
    let until = Until::Time(at(LATER + HOUR));
    let helps = company.with_groups(now, |lists| {
        let role = GroupRole::Admin;
        set_group_role(lists, berlin, carol, role, until, &mut drawn(51)).unwrap()
    });
    company.sends(&helps, now);
    let role =
        |company: &Company, now: Stamp| company.team_at(now).groups().role_in(&berlin, &carol, now);
    assert_eq!(role(&company, now), Some(GroupRole::Admin));

    let now = at(LATER + 2 * HOUR);
    assert_eq!(role(&company, now), None);
    let back = company.with_groups(now, |lists| {
        people_in(lists, berlin, &[carol], &mut drawn(52)).unwrap()
    });
    company.sends(&back, now);
    assert_eq!(role(&company, now), Some(GroupRole::Member));
    assert_eq!(role(&company, at(LATER + DAY)), Some(GroupRole::Member));
}

/// The project is over since yesterday. To put it away must not open it again for the people who were in it.
#[test]
fn a_project_that_is_put_away_keeps_its_last_day() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let carol = company.carols_id();
    let fair = NewGroup {
        kind: GroupKind::Project,
        ..department("Fair", vec![carol])
    };
    let fair = company.has(&fair, 50, now);
    let day = at(LATER + DAY);
    let ends = company.with_groups(now, |lists| {
        end_project(lists, fair, Until::Time(day), &mut drawn(51)).unwrap()
    });
    company.sends(&ends, now);

    let now = at(LATER + 2 * DAY);
    let away = company.with_groups(now, |lists| {
        set_group_state(lists, fair, GroupState::Archived, &mut drawn(52)).unwrap()
    });
    company.sends(&away, now);
    let team = company.team_at(now);
    let facts = team.groups().facts_of(&fair);
    assert_eq!(
        (facts.state, facts.end_to_show()),
        (GroupState::Archived, Some(day))
    );
    assert_eq!(team.groups().role_in(&fair, &carol, now), None);
}

/// "Finance" lets nobody in with a browser, and "Sales" has no such rule.
#[test]
fn a_move_that_makes_a_rule_looser_waits_and_the_other_direction_does_not() {
    let mut company = Company::of(AccountKind::Team);
    let now = at(LATER);
    let finance = company.has(&department("Finance", Vec::new()), 50, now);
    let sales = company.has(&department("Sales", Vec::new()), 51, now);
    let inside = |group: GroupId, called: &str| NewGroup {
        within: Some(group),
        ..department(called, Vec::new())
    };
    let payroll = company.has(&inside(finance, "Payroll"), 52, now);
    let shop = company.has(&inside(sales, "Shop"), 53, now);
    let stricter = company.on_the_phone(now, |inside| {
        let patch = PolicyPatch {
            browser_devices: Some(false),
            ..PolicyPatch::none()
        };
        let mine = ClientVersion::new(2, 1, 0);
        let scope = PolicyScope::Group(finance);
        set_rules(inside, scope, patch, mine, &mut drawn(54)).unwrap()
    });
    company.takes(&stricter, now);

    let needs = |group: GroupId, to: GroupId| {
        company.on_the_phone(now, |inside| {
            let order = move_group(inside, group, to, &mut drawn(55)).unwrap();
            order.needs(inside).unwrap()
        })
    };
    let in_a_day = Needs::Time {
        until: now.checked_add(A_DAY).unwrap(),
        sooner: Sooner::WithPasskeys,
    };
    assert_eq!(needs(payroll, sales), in_a_day);
    assert_eq!(needs(shop, finance), Needs::OnlySending);
}
