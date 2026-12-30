//! The day on which a project ends: who is in it from then on, who may move it, who hears of it, and the same in the signed list.

use azul_directory::Directory;

use crate::{
    access::{
        model::{Binding, Entry, Place, Ref, RefKind, Seen},
        plan::{plan_change, wanted, Looks},
    },
    admin_model::{Id, Role, Workspace},
    groups::{Closure, GroupAction, GroupCtx, GroupKind, GroupRole, GroupState},
    groups_end::{EndStands, EndToTell, TOLD_DAYS},
    limits::Limits,
};

const TODAY: u32 = 20_000;
const END: u32 = TODAY + 30;

fn ctx<'a>(actor: &'a str, today: u32, limits: &'a Limits) -> GroupCtx<'a> {
    GroupCtx { actor, today, limits }
}

/// The people of a project that ends on [`END`], and the project.
struct Made {
    ws: Workspace,
    limits: Limits,
    project: Id,
    team: Id,
    /// Owns the workspace, and is in no group.
    anna: Id,
    /// Owns the project.
    clara: Id,
    /// An admin of the project.
    ben: Id,
    /// A guest in the project.
    emil: Id,
}

fn made() -> Made {
    let limits = Limits::default();
    let mut ws = Workspace::default();
    let mut person = |name: &str, role: Role| ws.add_person(name, role, &limits).expect("a person").id;
    let (anna, clara, ben, emil) = (person("Anna", Role::Owner), person("Clara", Role::Member), person("Ben", Role::Member), person("Emil", Role::Guest));
    let c = ctx(&anna, TODAY, &limits);
    let team = ws.create_group(&c, "Docs team", GroupKind::Team, None).expect("a team").id;
    let project = ws.create_group(&c, "Release 2.0", GroupKind::Project, Some(&team)).expect("a project").id;
    for (person, role) in [(&clara, GroupRole::Owner), (&ben, GroupRole::Admin), (&emil, GroupRole::Member)] {
        ws.add_member(&c, &project, person, role, None).expect("a member");
    }
    ws.set_project_end(&c, &project, Some(END)).expect("a day");
    Made { ws, limits, project, team, anna, clara, ben, emil }
}

fn names(ws: &Workspace, group: &str, today: u32) -> Vec<Id> {
    ws.members_of(group, Closure::Effective, today).into_iter().map(|one| one.person).collect()
}

fn key<T: std::fmt::Debug>(outcome: Result<T, crate::words::Words>) -> String {
    outcome.expect_err("a refusal").key
}

#[test]
fn from_its_end_day_a_project_gives_access_to_its_owner_only() {
    let made = made();
    let ws = &made.ws;
    assert_eq!(names(ws, &made.project, END - 1), [made.clara.clone(), made.ben.clone(), made.emil.clone()], "the day before everybody is in");
    assert_eq!(names(ws, &made.project, END), [made.clara.clone()]);
    assert_eq!(names(ws, &made.team, END), [made.clara.clone()], "and nobody else is in the team above through it");
    for person in [&made.ben, &made.emil] {
        assert!(!ws.is_member(person, &made.project, END));
        assert!(ws.administers(person, END).is_empty(), "an admin of the project is none any more");
    }
    // An app that reads the directory sees the same.
    let directory = ws.directory(END).expect("a directory");
    assert!(directory.is_member(&made.clara, &made.project) && !directory.is_member(&made.ben, &made.project) && !directory.is_member(&made.emil, &made.project));
    // The place of the project lets nobody else in, and whoever is there is taken out.
    let site = Place::Site { host: "release.example.org".into(), network: "n".into() };
    let mut with_site = ws.clone();
    with_site.access.bindings.push(Binding { place: site.clone(), group: made.project.clone() });
    assert!(wanted(&with_site, &with_site.access, &made.emil, &site, END - 1) && !wanted(&with_site, &with_site.access, &made.emil, &site, END));
    let entry = |person: &Id| Entry { item: Ref::new(RefKind::SiteMember, person.as_str(), person.as_str()), person: Some(person.clone()), made_at: None };
    let seen = Seen { entries: vec![entry(&made.clara), entry(&made.emil)], ..Seen::default() };
    let looks: Looks = [(site.clone(), Ok(seen))].into();
    let gone: Vec<Id> = plan_change((&with_site, END - 1), (&with_site, END), &looks, &[site]).into_iter().map(|(person, _)| person).collect();
    assert_eq!(gone.iter().filter(|person| **person == made.emil).count(), 1);
    assert!(!gone.contains(&made.clara));
}

#[test]
fn a_later_day_gives_the_access_back() {
    let mut made = made();
    let held: Vec<Id> = made.ws.held_out_of(&made.project, END).into_iter().map(|one| one.person).collect();
    assert_eq!(held, [made.ben.clone(), made.emil.clone()], "whoever moves the day sees whom it lets in");
    assert!(made.ws.held_out_of(&made.project, END - 1).is_empty());
    // The project is over, and its owner moves the day.
    let clara = made.clara.clone();
    made.ws.set_project_end(&ctx(&clara, END + 3, &made.limits), &made.project, Some(END + 20)).expect("the owner may");
    assert_eq!(names(&made.ws, &made.project, END + 3), [made.clara.clone(), made.ben.clone(), made.emil.clone()]);
    made.ws.set_project_end(&ctx(&clara, END + 3, &made.limits), &made.project, None).expect("the owner may");
    assert_eq!(names(&made.ws, &made.project, END + 5000).len(), 3, "without a day it does not end");
}

#[test]
fn an_admin_of_a_project_cannot_take_its_day_away() {
    let mut made = made();
    let ben = made.ben.clone();
    for today in [TODAY, END] {
        let c = ctx(&ben, today, &made.limits);
        for day in [None, Some(END + 300)] {
            assert_eq!(key(made.ws.set_project_end(&c, &made.project, day)), "azworkspace-groups-not-allowed", "{today}: {day:?}");
        }
        assert!(!made.ws.allowed_actions(&c, Some(&made.project)).contains(&GroupAction::EndProject));
    }
    let c = ctx(&ben, END, &made.limits);
    assert!(made.ws.allowed_actions(&c, Some(&made.project)).is_empty(), "from the day on he changes nothing in it");
    let anna = made.anna.clone();
    made.ws.set_project_end(&ctx(&anna, END, &made.limits), &made.project, Some(END + 1)).expect("the owner of the workspace may");
}

#[test]
fn nobody_new_comes_into_a_project_that_is_over() {
    let mut made = made();
    let anna = made.anna.clone();
    let c = ctx(&anna, END, &made.limits);
    assert_eq!(key(made.ws.add_member(&c, &made.project, &anna, GroupRole::Member, None)), "azworkspace-groups-project-over");
    // The role of somebody who is in the list can change: without an owner nobody but the admins of the workspace could move the day.
    made.ws.set_member_role(&c, &made.project, &made.ben, GroupRole::Owner).expect("a role");
    assert!(made.ws.is_member(&made.ben, &made.project, END));
    made.ws.remove_member(&c, &made.project, &made.emil).expect("whoever has no access any more can be taken out for good");
    assert!(made.ws.held_out_of(&made.project, END).is_empty());
}

#[test]
fn a_project_that_is_archived_and_brought_back_keeps_its_day() {
    let mut made = made();
    let anna = made.anna.clone();
    let c = ctx(&anna, END, &made.limits);
    for state in [GroupState::Archived, GroupState::Active] {
        made.ws.set_group_state(&c, &made.project, state).expect("the state");
        assert_eq!(made.ws.groups.get(&made.project).and_then(|group| group.ends_on), Some(END));
        assert!(!made.ws.is_member(&made.emil, &made.project, END), "{state:?}");
    }
}

#[test]
fn the_owner_of_a_project_hears_of_its_end_a_week_before() {
    let mut made = made();
    let told = |ws: &Workspace, person: &str, today: u32| ws.ends_to_tell(&ctx(person, today, &Limits::default()));
    let says = |stands: EndStands| vec![EndToTell { group: made.project.clone(), day: END, stands, people: 2 }];
    let (coming, passed) = (says(EndStands::Coming), says(EndStands::Passed));
    assert!(told(&made.ws, &made.clara, END - TOLD_DAYS - 1).is_empty());
    for today in [END - TOLD_DAYS, END - 1] {
        assert_eq!(told(&made.ws, &made.clara, today), coming, "{today}");
    }
    for today in [END, END + TOLD_DAYS - 1] {
        assert_eq!(told(&made.ws, &made.clara, today), passed, "{today}");
    }
    assert!(told(&made.ws, &made.clara, END + TOLD_DAYS).is_empty(), "she read it for two weeks");
    // The project has an owner, so nobody else hears of it.
    for person in [&made.anna, &made.ben, &made.emil] {
        assert!(told(&made.ws, person, END - 1).is_empty());
    }
    // Without an owner of its own everybody hears of it who can move the day.
    let anna = made.anna.clone();
    made.ws.remove_member(&ctx(&anna, TODAY, &made.limits), &made.project, &made.clara).expect("the owner goes");
    assert_eq!(told(&made.ws, &anna, END - 1), coming);
    assert!(told(&made.ws, &made.ben, END - 1).is_empty());
    // Nobody loses anything: there is nothing to say.
    for person in [&made.ben, &made.emil] {
        made.ws.remove_member(&ctx(&anna, TODAY, &made.limits), &made.project, person).expect("a member goes");
    }
    assert!(told(&made.ws, &anna, END - 1).is_empty());
}
