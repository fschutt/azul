//! The removed person against the systems: every old password, key, token and device is tried again
//! after each step, also after a server came back with old data.

use std::collections::BTreeSet;

use super::*;
use crate::{
    access::{fake::FakeSystems, seam::AccessSystems},
    groups_ops::sample_with_groups,
    limits::Limits,
};

const TODAY: u32 = 20_833;
const NOW: u64 = 1_800_000_000;

struct World {
    ws: Workspace,
    systems: FakeSystems,
    places: Vec<Place>,
    limits: Limits,
    now: u64,
    /// The people of the sample, also those who left since: the id and the address.
    people: Vec<(String, String)>,
}

fn mail() -> Place {
    Place::Mail { server: "srv-mail".into() }
}
fn shell(n: u8) -> Place {
    Place::Shell { server: format!("srv-{n}") }
}
fn site() -> Place {
    Place::Site { host: "team.example".into(), network: "n".into() }
}
fn drive() -> Place {
    Place::Drive { id: "drive".into() }
}

impl World {
    /// Clara has something everywhere, Ben too.
    fn new() -> World {
        let mut ws = sample_with_groups();
        let limits = Limits::default();
        let domain = ws.domains[0].name.clone();
        for server in ["srv-mail", "srv-1", "srv-2"] {
            let mut made = ws.servers.first().cloned().unwrap_or_else(|| panic!("the sample has a server"));
            made.id = server.into();
            ws.servers.push(made);
        }
        ws.domain_mut(&domain).unwrap().mail_server = Some("srv-mail".into());
        for person in &mut ws.people {
            person.mail.as_mut().unwrap().mailbox = Mailbox::Yes;
        }
        let people: Vec<(String, String)> = ws.people.iter().map(|person| (person.id.clone(), person.address().unwrap())).collect();
        let systems = FakeSystems::new();
        for local in ["clara", "ben"] {
            let who = format!("{local}@{domain}");
            let id = ws.key_of(&who);
            systems.door(&mail(), Ref::new(RefKind::Mailbox, who.as_str(), "first"), Some(&who), &format!("{local} password"));
            systems.door(&mail(), Ref::new(RefKind::AppPassword, format!("{local}/1"), "phone"), Some(&who), &format!("{local} app password"));
            systems.door(&site(), Ref::new(RefKind::SiteMember, who.as_str(), ""), Some(&who), &format!("{local} session"));
            for n in [1, 2] {
                let key = Ref::new(RefKind::SshKey, format!("SHA256:{local}"), "");
                systems.door(&shell(n), key.clone(), None, &format!("{local} key"));
                ws.access.assign(&shell(n), key, &id, "Laptop", "", NOW).unwrap();
            }
            for (place, kind) in [(Place::Mesh, RefKind::Machine), (drive(), RefKind::DriveMember), (Place::Pages, RefKind::PageSender)] {
                let item = Ref::new(kind, format!("{local}-pc"), "");
                systems.door(&place, item.clone(), None, &format!("{local} device"));
                ws.access.assign(&place, item, &id, "Laptop", "", NOW).unwrap();
            }
        }
        World { ws, systems, places: vec![mail(), site(), shell(1), shell(2), Place::Mesh, drive(), Place::Pages], limits, now: NOW, people }
    }

    /// The id of a person of the sample.
    fn who(&self, local: &str) -> String {
        let of = self.people.iter().find(|(_, address)| address.split('@').next() == Some(local));
        of.map(|(id, _)| id.clone()).unwrap()
    }

    /// The mail address of `local`, whoever that is.
    fn mail_of(&self, local: &str) -> String {
        format!("{local}@{}", self.ws.domains[0].name)
    }

    fn looks(&self) -> Looks {
        self.places.iter().map(|p| (p.clone(), self.systems.look(p))).collect()
    }

    fn remove(&mut self, local: &str) -> Outcome<Option<Id>> {
        let (anna, looks) = (self.who("anna"), self.looks());
        let removal = Removal { person: self.who(local), successor: Some(anna.clone()), choice: Choice::default() };
        let c = GroupCtx { actor: &anna, today: TODAY, limits: &self.limits };
        self.ws.remove_with_access(&c, &removal, &looks, &self.places, self.now)
    }

    /// Does what a worker does with one start.
    fn work(&mut self, start: &Start) {
        let came = match &start.what {
            StartWhat::Take(take) => Came::Take(self.systems.take(take)),
            StartWhat::Look { place } => Came::Look(self.systems.look(place)),
            StartWhat::Hours { place, hours } => Came::Hours(self.systems.limit_hours(place, *hours)),
            StartWhat::Read { number, places } => Came::Read { number: *number, seen: places.iter().map(|place| (place.clone(), self.systems.look(place))).collect() },
        };
        self.ws.finish_access(&start.job, start.step, came, self.now);
    }

    /// One round of the workers.
    fn round(&mut self) -> usize {
        let started = self.ws.next_access(&self.places, TODAY, self.now);
        for start in &started {
            self.work(start);
        }
        started.len()
    }

    /// Works until `is_it` starts. That one has begun, and nobody has done it yet.
    fn until(&mut self, is_it: impl Fn(&StartWhat) -> bool) -> Start {
        loop {
            let started = self.ws.next_access(&self.places, TODAY, self.now);
            assert!(!started.is_empty(), "it never started");
            let mut found = None;
            for start in started {
                if found.is_none() && is_it(&start.what) {
                    found = Some(start);
                } else {
                    self.work(&start);
                }
            }
            if let Some(found) = found {
                return found;
            }
        }
    }

    /// Works until the places are read at the end of the job.
    fn until_the_reading(&mut self) -> Start {
        self.until(|what| matches!(what, StartWhat::Read { .. }))
    }

    fn settle(&mut self) {
        while self.round() > 0 {}
    }

    /// Every place that still opens for something the person has.
    fn still_in(&self, local: &str) -> Vec<Place> {
        let tries = ["password", "app password", "session", "key", "device"].map(|w| format!("{local} {w}"));
        self.places.iter().filter(|p| tries.iter().any(|t| self.systems.opens(p, t))).cloned().collect()
    }

    fn open_places(&self) -> Vec<Place> {
        self.ws.access.jobs.iter().flat_map(Job::open).filter_map(|s| if let Work::Take { place, .. } | Work::Look { place, .. } = &s.work { Some(place.clone()) } else { None }).collect()
    }
}

#[test]
fn a_removed_person_gets_in_nowhere_and_the_others_everywhere() {
    let mut world = World::new();
    assert_eq!(world.still_in("clara").len(), 7);
    world.remove("clara").unwrap().unwrap();
    assert!(world.ws.person(&world.who("clara")).is_none());
    world.settle();
    assert_eq!(world.still_in("clara"), []);
    assert_eq!(world.still_in("ben").len(), 7, "nothing of Ben was touched");
    assert_eq!(world.open_places(), []);
    assert!(world.ws.access.held_by(&world.who("clara")).next().is_none());
}

#[test]
fn sessions_go_first_then_keys_then_memberships() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    world.settle();
    let label = |p: &Place| format!("take {}", p.label());
    let calls = world.systems.calls();
    let at = |p: &Place| calls.iter().position(|c| *c == label(p)).unwrap();
    assert!(at(&mail()) < at(&shell(1)) && at(&site()) < at(&shell(1)));
    assert!(at(&shell(1)) < at(&Place::Mesh) && at(&shell(1)) < at(&drive()));
}

#[test]
fn a_server_that_is_off_stays_on_the_list_until_it_was_done_there() {
    let mut world = World::new();
    world.systems.switch(&shell(2), false);
    world.remove("clara").unwrap();
    world.settle();
    assert_eq!(world.open_places(), [shell(2)], "the others were not held up");
    // it comes back with the old key in it
    world.systems.switch(&shell(2), true);
    assert_eq!(world.still_in("clara"), [shell(2)]);
    let due = world.ws.access.due_at().unwrap();
    assert!(due > world.now);
    assert_eq!(world.round(), 0, "not before its time");
    world.now = due;
    world.settle();
    assert_eq!(world.still_in("clara"), []);
    assert_eq!(world.open_places(), []);
}

#[test]
fn the_key_for_orders_goes_with_the_person_and_again_when_an_old_copy_brings_it_back() {
    let mut world = World::new();
    let (key, clara) = (Ref::new(RefKind::OrderKey, "0c1a", "Clara, laptop"), world.who("clara"));
    world.systems.door(&shell(1), key.clone(), None, "clara signs orders");
    world.ws.access.hold(&shell(1), key.clone(), &clara);
    let old = world.systems.copy(&shell(1));
    world.remove("clara").unwrap();
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara signs orders"));
    assert!(world.ws.access.holdings.iter().all(|held| !held.item.same(&key)));
    world.systems.bring_back(&shell(1), old);
    let seen = world.systems.look(&shell(1)).unwrap();
    assert!(world.ws.access.recheck(&|_, _| false, &|_| false, &shell(1), &seen, world.now));
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara signs orders"));
}

/// Only an owner may change who gives orders to a server. The page says so, tries again, and nobody can say by hand that it is done.
#[test]
fn a_step_says_why_something_stays_and_goes_on_trying() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    world.systems.switch(&shell(1), false);
    world.settle();
    world.now = world.ws.access.due_at().unwrap();
    let start = world.ws.next_access(&world.places, TODAY, world.now).remove(0);
    assert!(matches!(&start.what, StartWhat::Take(take) if take.place == shell(1)), "{start:?}");
    let left = vec![Ref::new(RefKind::OrderKey, "0c1a", "Clara, laptop")];
    let owner = Words::new("azworkspace-orders-only-owner").arg("host", "x");
    let mut taken = Taken::default();
    // what waits for a person, what a next try can change, and what the server simply still has
    taken.stuck_with([], Off::refused(Words::new("azworkspace-access-shell-own")));
    taken.stuck_with(left, Off::unreachable(owner.clone()));
    taken.left.push(Ref::new(RefKind::SshKey, "SHA256:x", "root: Clara"));
    world.ws.finish_access(&start.job, start.step, Came::Take(Ok(taken)), world.now);
    let step = world.ws.access.job(&start.job).unwrap().steps.iter().find(|step| step.id == start.step).unwrap();
    let names = Words::new("azworkspace-access-open-left").arg("count", 2).arg("names", "root: Clara, Clara, laptop");
    let others = [Words::new("azworkspace-access-shell-own"), names];
    assert!(matches!(&step.state, StepState::Open { why, also, next_at, .. } if *why == owner && *also == others && *next_at > world.now), "{:?}", step.state);
    assert_eq!(world.ws.access.confirm(&start.job, start.step, "person-1", world.now).unwrap_err().key, "azworkspace-access-not-by-hand");
}

/// What no next try can change waits until a person changed something and asks. Nobody can say that it is closed: the key is still in the file.
#[test]
fn a_refusal_waits_for_check_again_and_nobody_closes_it_by_hand() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    let start = world.ws.next_access(&world.places, TODAY, world.now).remove(0);
    let mut taken = Taken::default();
    taken.stuck_with([Ref::new(RefKind::SshKey, "SHA256:x", "root: Anna")], Off::refused(Words::new("azworkspace-access-shell-own")));
    world.ws.finish_access(&start.job, start.step, Came::Take(Ok(taken)), world.now);
    let step = world.ws.access.job(&start.job).unwrap().steps.iter().find(|step| step.id == start.step).unwrap();
    assert!(matches!(&step.state, StepState::Open { next_at: 0, .. }), "{:?}", step.state);
    assert_eq!(world.ws.access.confirm(&start.job, start.step, "person-1", world.now).unwrap_err().key, "azworkspace-access-not-by-hand");
    let again = |world: &mut World| world.ws.next_access(&world.places, TODAY, world.now).iter().any(|one| one.step == start.step);
    world.now += 30 * 86_400;
    assert!(!again(&mut world), "not by itself");
    world.ws.access.again(&start.job);
    assert!(again(&mut world));
}

#[test]
fn a_server_off_for_a_week_is_tried_each_hour_and_logged_once() {
    let mut world = World::new();
    world.systems.switch(&shell(2), false);
    world.remove("clara").unwrap();
    let mut tries = 0;
    let end = world.now + 7 * 86_400;
    while world.now < end {
        tries += world.round();
        world.now = world.ws.access.due_at().unwrap().max(world.now + 1);
    }
    assert!((160..200).contains(&tries), "{tries}");
    let logged = world.ws.access.log.iter().filter(|e| e.act == Act::StillOpen).count();
    assert_eq!(logged, 1);
}

#[test]
fn a_machine_that_missed_the_change_keeps_the_step_open() {
    let mut world = World::new();
    world.systems.behind(&site(), "web2", true);
    world.remove("clara").unwrap();
    world.settle();
    assert_eq!(world.still_in("clara"), [site()], "web2 still takes the session");
    assert_eq!(world.open_places(), [site()]);
    let why = world.ws.access.jobs[0].steps.iter().find_map(|s| if let StepState::Open { why, .. } = &s.state { Some(why.clone()) } else { None }).unwrap();
    assert_eq!(why.get("names"), Some("web2"));
    world.systems.behind(&site(), "web2", false);
    world.now = world.ws.access.due_at().unwrap();
    world.settle();
    assert_eq!((world.still_in("clara"), world.open_places()), (vec![], vec![]));
}

#[test]
fn a_server_from_an_old_copy_is_noticed_and_closed_again() {
    for place in [mail(), shell(1), site(), Place::Mesh, drive(), Place::Pages] {
        let mut world = World::new();
        let old = world.systems.copy(&place);
        world.remove("clara").unwrap();
        world.settle();
        world.systems.bring_back(&place, old);
        assert_eq!(world.still_in("clara"), [place.clone()]);
        let seen = world.systems.look(&place).unwrap();
        let ws = world.ws.clone();
        assert!(world.ws.access.recheck(&|p, at| ws.person_who(p).is_some_and(|p| plan::wanted(&ws, &ws.access, &p.id, at, TODAY)), &|p| ws.person_who(p).is_some(), &place, &seen, world.now), "{place:?}");
        world.settle();
        if place == Place::Mesh {
            // another machine may have the name now: it is asked about
            assert_eq!(world.still_in("clara"), [Place::Mesh]);
            let job = world.ws.access.jobs.last().unwrap().id.clone();
            world.ws.take_foreign(&job, 1);
            world.settle();
        }
        assert_eq!(world.still_in("clara"), [], "{place:?}");
        assert!(world.ws.access.log.iter().any(|e| e.act == Act::CameBack));
        // a look that finds nothing new opens nothing
        let seen = world.systems.look(&place).unwrap();
        assert!(!world.ws.access.recheck(&|_, _| false, &|_| false, &place, &seen, world.now));
    }
}

#[test]
fn a_crash_in_the_middle_goes_on_after_the_start() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    let started = world.ws.access.next(world.now);
    assert!(!started.is_empty());
    // the app ends here: what is on the disk is read again
    let json = serde_json::to_vec(&world.ws).unwrap();
    world.ws = serde_json::from_slice(&json).unwrap();
    assert_eq!(world.round(), 0, "what was running is not started twice");
    world.ws.heal_access();
    world.settle();
    assert_eq!(world.still_in("clara"), []);
}

#[test]
fn the_same_step_twice_is_the_same_as_once() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    for start in world.ws.access.next(world.now) {
        if let StartWhat::Take(take) = &start.what {
            // done, but the answer was lost
            world.systems.take(take).unwrap();
        }
    }
    world.ws.heal_access();
    world.settle();
    assert_eq!((world.still_in("clara"), world.open_places()), (vec![], vec![]));
}

#[test]
fn one_lost_device_is_closed_and_the_rest_of_the_person_goes_on() {
    let mut world = World::new();
    let (anna, clara) = (world.who("anna"), world.who("clara"));
    for held in &mut world.ws.access.holdings {
        if held.place == shell(1) {
            held.device = "Phone".into();
        }
    }
    let limits = world.limits.clone();
    let c = GroupCtx { actor: &anna, today: TODAY, limits: &limits };
    world.ws.lose_device(&c, &clara, "Phone", world.now).unwrap().unwrap();
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara key"));
    assert!(world.systems.opens(&mail(), "clara password") && world.systems.opens(&shell(2), "clara key") && world.systems.opens(&drive(), "clara device"));
    assert!(world.ws.person(&clara).is_some());
    // the mail server does not say on which device a sign-in is: that is asked about for any device
    let job = world.ws.lose_device(&c, &clara, "Fridge", world.now).unwrap().unwrap();
    assert_eq!(world.ws.access.job(&job).unwrap().steps[0].work, Work::Hand(Hand::DeviceMail { address: "clara@example.org".to_string() }));
    world.ws.people.iter_mut().for_each(|p| p.mail = None);
    assert_eq!(world.ws.lose_device(&c, &clara, "Fridge", world.now).unwrap_err().key, "azworkspace-access-device-empty");
}

#[test]
fn the_last_admin_and_oneself_stay() {
    let mut world = World::new();
    let anna = world.who("anna");
    for person in &mut world.ws.people {
        if person.id != anna && person.role >= Role::Admin {
            person.role = Role::Member;
        }
    }
    let before = world.ws.clone();
    assert_eq!(world.remove("anna").unwrap_err().key, "azworkspace-access-last-admin");
    let ben = world.who("ben");
    world.ws.set_role(&ben, Role::Owner).unwrap();
    assert_eq!(world.remove("anna").unwrap_err().key, "azworkspace-access-not-yourself");
    // an admin does not remove an owner
    let clara = world.who("clara");
    world.ws.set_role(&clara, Role::Admin).unwrap();
    let c = GroupCtx { actor: &clara, today: TODAY, limits: &world.limits };
    assert_eq!(world.ws.check_removal(&c, &ben).unwrap_err().key, "azworkspace-groups-not-allowed");
    assert_eq!(world.ws.people.len(), before.people.len());
}

#[test]
fn what_the_person_owned_goes_to_the_successor_and_a_refusal_changes_nothing() {
    let mut world = World::new();
    let (anna, ben, dora) = (world.who("anna"), world.who("ben"), world.who("dora"));
    let before = world.ws.clone();
    let looks = world.looks();
    let places = world.places.clone();
    let c = GroupCtx { actor: &anna, today: TODAY, limits: &world.limits };
    let ask = |successor: Option<&str>| Removal { person: dora.clone(), successor: successor.map(str::to_string), choice: Choice::default() };
    for (successor, key) in [(None, "successor-needed"), (Some(dora.as_str()), "successor-wrong"), (Some("nobody@x.example"), "successor-wrong")] {
        let refused = world.ws.remove_with_access(&c, &ask(successor), &looks, &places, NOW).unwrap_err();
        assert_eq!(refused.key, format!("azworkspace-access-{key}"));
        assert_eq!(world.ws, before);
    }
    let sales = world.ws.groups.groups.iter().find(|g| g.name == "Sales").unwrap().id.clone();
    world.ws.remove_with_access(&c, &ask(Some(&ben)), &looks, &places, NOW).unwrap();
    assert_eq!(world.ws.groups.membership(&sales, &ben).unwrap().role, plan::SUCCESSOR_ROLE);
    let kept = world.ws.access.kept(&world.mail_of("dora")).unwrap();
    assert_eq!((kept.successor.as_str(), kept.server.as_str()), (ben.as_str(), "srv-mail"));
}

#[test]
fn the_address_of_somebody_who_left_is_not_given_away_with_the_mail() {
    let mut world = World::new();
    let domain = world.ws.domains[0].name.clone();
    world.remove("clara").unwrap();
    let add = |ws: &mut Workspace, limits: &Limits| ws.add_person_with_mail("Clara New", "clara", &domain, Role::Member, limits);
    assert_eq!(add(&mut world.ws, &world.limits).unwrap_err().key, "azworkspace-access-address-kept");
    world.ws.access.release(&world.mail_of("clara"), "", NOW);
    assert_eq!(add(&mut world.ws, &world.limits).unwrap_err().key, "azworkspace-access-address-leaving", "her access is still being taken away");
    world.settle();
    let new = add(&mut world.ws, &world.limits).unwrap().id;
    // what a site gives the new one is known by the address that the other one had, and it stays
    let theirs = world.mail_of("clara");
    world.systems.door(&site(), Ref::new(RefKind::SiteMember, theirs.as_str(), ""), Some(&theirs), "new session");
    let (seen, lists) = (world.systems.look(&site()).unwrap(), world.ws.clone());
    assert!(new != world.who("clara"));
    assert!(!world.ws.access.recheck(&|p, at| lists.person_who(p).is_some_and(|p| plan::wanted(&lists, &lists.access, &p.id, at, TODAY)), &|p| lists.person_who(p).is_some(), &site(), &seen, world.now));
    assert!(world.systems.opens(&site(), "new session"));
}

/// Somebody without a mail address is taken away where an administrator noted what is theirs, and nothing without an address is.
#[test]
fn a_person_without_mail_leaves_too_and_takes_nothing_of_nobodys_along() {
    let mut world = World::new();
    let clara = world.who("clara");
    world.ws.people.iter_mut().find(|p| p.id == clara).unwrap().mail = None;
    world.systems.door(&mail(), Ref::new(RefKind::MailApp, "app", "app"), Some(""), "an app without a contact");
    world.remove("clara").unwrap().unwrap();
    world.settle();
    assert_eq!(world.still_in("clara"), [mail(), site()], "what only an address says is hers nobody can tell");
    assert!(world.systems.opens(&mail(), "an app without a contact"));
    assert_eq!(world.still_in("ben").len(), 7);
}

#[test]
fn a_key_found_to_be_theirs_later_goes_too_also_while_the_step_runs() {
    let mut world = World::new();
    let clara = world.who("clara");
    let second = Ref::new(RefKind::SshKey, "SHA256:second", "");
    world.systems.door(&shell(1), second.clone(), None, "clara second key");
    world.remove("clara").unwrap();
    // the workers have the steps of the keys
    world.round();
    let started = world.ws.access.next(world.now);
    world.ws.access.assign(&shell(1), second, &clara, "", "", world.now).unwrap();
    for start in started {
        if let StartWhat::Take(take) = &start.what {
            let came = Came::Take(world.systems.take(take));
            world.ws.access.finish(&start.job, start.step, came, world.now);
        }
    }
    assert!(world.systems.opens(&shell(1), "clara second key"));
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara second key"));
}

/// A task at a system that the workspace cannot read. Links to files stop on their day, whatever somebody says.
#[test]
fn a_task_outside_the_workspace_stays_open_until_a_person_did_it() {
    let mut world = World::new();
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    let (links, open): (Vec<Step>, Vec<Step>) = world.ws.access.job(&job).unwrap().open().into_iter().cloned().partition(|step| matches!(step.work, Work::Hand(Hand::FileLinks { .. })));
    assert!(!open.is_empty() && open.iter().all(Step::is_task), "the links of the rooms, at least: {open:?}");
    let done = world.ws.access.job(&job).unwrap().steps.iter().find(|s| matches!(s.work, Work::Take { .. })).unwrap().id;
    for step in links.iter().map(|step| step.id).chain([done]) {
        assert_eq!(world.ws.access.confirm(&job, step, "anna", NOW).unwrap_err().key, "azworkspace-access-not-by-hand");
    }
    for step in open {
        world.ws.access.confirm(&job, step.id, "anna", NOW).unwrap();
    }
    world.now += plan::FILE_LINK_SECONDS;
    world.settle();
    assert!(world.ws.access.job(&job).unwrap().is_done());
    assert!(world.ws.access.log.iter().any(|e| e.act == Act::SaidDone));
}

#[test]
fn links_to_files_run_out_by_themselves() {
    let mut world = World::new();
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    let state = |w: &World| w.ws.access.job(&job).unwrap().steps.iter().find(|s| matches!(s.work, Work::Hand(Hand::FileLinks { .. }))).unwrap().state.clone();
    assert_eq!(state(&world), StepState::Waiting);
    world.now += plan::FILE_LINK_SECONDS;
    world.settle();
    assert_eq!(state(&world), StepState::Done { at: world.now, proven: false });
}

#[test]
fn every_step_is_in_the_log() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    world.settle();
    let log = &world.ws.access.log;
    let taken: Vec<&Place> = log.iter().filter(|e| e.act == Act::TakenAway).filter_map(|e| e.place.as_ref()).collect();
    assert_eq!(taken.len(), world.places.len());
    assert!(log.windows(2).all(|w| w[1].seq == w[0].seq + 1));
    assert!(log.iter().filter(|e| e.act != Act::Assigned).all(|e| e.person == world.who("clara")));
}

#[test]
fn a_server_that_was_off_and_had_no_key_of_theirs_noted_is_asked_before_it_counts() {
    let mut world = World::new();
    world.ws.access.holdings.retain(|h| h.place != shell(2));
    world.systems.switch(&shell(2), false);
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    assert_eq!(world.open_places(), [shell(2)], "nobody asked the server yet");
    world.systems.switch(&shell(2), true);
    world.now = world.ws.access.due_at().unwrap();
    world.settle();
    // now it answered: the keys that belong to nobody are asked about, as if it had been there from the start
    let asked = world.ws.access.job(&job).unwrap().open().iter().any(|s| s.work == Work::Hand(Hand::Unassigned { place: shell(2), count: 2 }));
    assert!(asked, "{:?}", world.ws.access.job(&job));
    let clara = world.who("clara");
    world.ws.access.assign(&shell(2), Ref::new(RefKind::SshKey, "SHA256:clara", ""), &clara, "", "", world.now).unwrap();
    world.settle();
    assert_eq!(world.still_in("clara"), []);
}

#[test]
fn whoever_took_over_a_mailbox_loses_it_when_they_leave() {
    let mut world = World::new();
    let (anna, ben, clara) = (world.who("anna"), world.who("ben"), world.who("clara"));
    let remove = |world: &mut World, who: &str, to: &str| {
        let looks = world.looks();
        let removal = Removal { person: who.into(), successor: Some(to.into()), choice: Choice::default() };
        let c = GroupCtx { actor: &anna, today: TODAY, limits: &world.limits };
        world.ws.remove_with_access(&c, &removal, &looks, &world.places, world.now).unwrap();
    };
    remove(&mut world, &clara, &ben);
    world.settle();
    // Ben gets a password for Clara's mailbox, and looks after a shared one
    let claras = world.mail_of("clara");
    world.systems.door(&mail(), Ref::new(RefKind::Mailbox, claras.as_str(), ""), Some(&claras), "ben reads clara");
    let info = world.mail_of("info");
    let shared = Ref::new(RefKind::Mailbox, info.as_str(), "");
    world.systems.door(&mail(), shared.clone(), Some(&info), "ben reads info");
    world.ws.access.assign(&mail(), shared, &ben, "", "", world.now).unwrap();
    assert!(world.systems.opens(&mail(), "ben reads clara") && world.systems.opens(&mail(), "ben reads info"));
    remove(&mut world, &ben, &anna);
    world.settle();
    assert!(!world.systems.opens(&mail(), "ben reads clara") && !world.systems.opens(&mail(), "ben reads info"));
    for address in [&claras, &world.mail_of("ben"), &info] {
        let kept = world.ws.access.kept(address).unwrap();
        assert!(same(&kept.successor, &anna) && !kept.mark.is_empty(), "{kept:?}");
    }
}

#[test]
fn two_steps_never_work_at_one_place_at_the_same_time() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    world.remove("ben").unwrap();
    for _ in 0..50 {
        let started = world.ws.access.next(world.now);
        let running: Vec<Place> = world.ws.access.jobs.iter().flat_map(|j| &j.steps).filter(|s| s.state == StepState::Running).filter_map(|s| s.work.place()).map(bench).collect();
        for (n, place) in running.iter().enumerate() {
            assert!(!running[..n].contains(place), "{running:?}");
        }
        if started.is_empty() && running.is_empty() {
            break;
        }
        // one answer at a time, the others go on running
        let first = started.into_iter().next();
        if let Some(start) = first {
            if let StartWhat::Take(take) = &start.what {
                let came = Came::Take(world.systems.take(take));
                world.ws.finish_access(&start.job, start.step, came, world.now);
            }
        } else {
            world.ws.heal_access();
        }
    }
    world.ws.heal_access();
    world.settle();
    assert_eq!((world.still_in("clara"), world.still_in("ben")), (vec![], vec![]));
}

#[test]
fn a_new_app_password_with_an_old_id_is_not_something_that_came_back() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    world.settle();
    let clara = world.mail_of("clara");
    // the successor makes one, and the server gives it the id of one that went
    world.systems.door(&mail(), Ref::new(RefKind::AppPassword, "clara/1", "tablet"), Some(&clara), "successor app password");
    let seen = world.systems.look(&mail()).unwrap();
    assert!(!world.ws.access.recheck(&|_, _| false, &|_| false, &mail(), &seen, world.now));
    assert!(world.systems.opens(&mail(), "successor app password"));
}

#[test]
fn a_thing_of_somebody_who_is_here_that_comes_back_is_asked_about() {
    let mut world = World::new();
    let (anna, clara) = (world.who("anna"), world.who("clara"));
    let old = world.systems.copy(&shell(1));
    let limits = world.limits.clone();
    let c = GroupCtx { actor: &anna, today: TODAY, limits: &limits };
    world.ws.lose_device(&c, &clara, "Laptop", world.now).unwrap();
    world.settle();
    world.systems.bring_back(&shell(1), old);
    // the look of the app: it compares first
    let look = |world: &mut World| {
        let (seen, ws) = (world.systems.look(&shell(1)).unwrap(), world.ws.clone());
        world.ws.access.recheck(&|p, at| ws.person_who(p).is_some_and(|p| plan::wanted(&ws, &ws.access, &p.id, at, TODAY)), &|p| ws.person_who(p).is_some(), &shell(1), &seen, world.now)
    };
    assert!(look(&mut world), "the key of a lost laptop, whoever may be there");
    assert!(!look(&mut world), "asked once");
    world.settle();
    assert!(world.systems.opens(&shell(1), "clara key"), "nothing goes without an answer");
    // the first answer: remove
    let job = world.ws.access.jobs.last().unwrap().id.clone();
    world.ws.take_foreign(&job, 1);
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara key"));
    // the laptop is found, the key is put back, and the answer is: allowed. From then on it stays.
    world.systems.door(&shell(1), Ref::new(RefKind::SshKey, "SHA256:clara", ""), None, "clara key");
    assert!(look(&mut world));
    let job = world.ws.access.jobs.last().unwrap().id.clone();
    world.ws.access.confirm(&job, 1, &anna, world.now).unwrap();
    for _ in 0..3 {
        assert!(!look(&mut world));
        world.settle();
    }
    assert!(world.systems.opens(&shell(1), "clara key"));
}

#[test]
fn a_shared_key_that_went_with_somebody_can_be_allowed_again() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    world.settle();
    let back = |world: &mut World| {
        world.systems.door(&shell(1), Ref::new(RefKind::SshKey, "SHA256:clara", ""), None, "clara key");
        let seen = world.systems.look(&shell(1)).unwrap();
        let opened = world.ws.access.recheck(&|_, _| false, &|_| false, &shell(1), &seen, world.now);
        world.settle();
        opened
    };
    assert!(back(&mut world) && !world.systems.opens(&shell(1), "clara key"), "she left: it goes by itself");
    let job = world.ws.access.jobs.last().unwrap().id.clone();
    world.ws.access.allow(&job, "anna", world.now);
    assert!(!back(&mut world) && world.systems.opens(&shell(1), "clara key"));
}

#[test]
fn a_clock_that_was_ahead_once_does_not_stop_the_days_and_the_tries() {
    let mut world = World::new();
    world.ws.access.day = TODAY + 200;
    assert!(world.ws.follow_days(&Looks::new(), &[], TODAY, world.now).unwrap());
    assert_eq!(world.ws.access.day, TODAY);
    world.systems.switch(&shell(2), false);
    world.remove("clara").unwrap();
    let right = world.now;
    world.now += 200 * 86_400;
    world.settle();
    world.now = right;
    world.systems.switch(&shell(2), true);
    world.settle();
    assert_eq!(world.still_in("clara"), []);
}

#[test]
fn who_is_at_a_place_of_a_group_without_being_in_it_is_named_and_goes_only_when_asked() {
    let mut world = World::new();
    let anna = world.who("anna");
    let limits = world.limits.clone();
    let c = GroupCtx { actor: &anna, today: TODAY, limits: &limits };
    world.systems.set(&site(), Some(168), None, false);
    let looks = world.looks();
    assert!(world.ws.enforce(&looks, TODAY, world.now).unwrap(), "the length of the sign-in is a rule");
    assert!(!world.ws.enforce(&looks, TODAY, world.now).unwrap(), "once");
    world.settle();
    let empty = world.ws.create_group(&c, "Empty", crate::groups::GroupKind::Team, None).unwrap().id;
    for place in [site(), drive()] {
        world.ws.access.bindings.push(crate::access::model::Binding { place, group: empty.clone() });
    }
    let looks = world.looks();
    let named = plan::strangers(&world.ws, &world.ws.access, &looks, TODAY);
    assert_eq!(named.len(), 4, "Ben and Clara, at two places: {named:?}");
    assert!(world.systems.opens(&site(), "clara session"), "nobody loses anything without a question");
    let clara = world.who("clara");
    let job = world.ws.take_stranger(&clara, &drive(), &looks, &anna, TODAY, world.now).unwrap().unwrap();
    assert!(world.ws.access.job(&job).unwrap().steps.iter().any(|s| matches!(s.work, Work::Hand(Hand::DriveKey { .. }))));
    world.settle();
    assert!(!world.systems.opens(&drive(), "clara device") && world.systems.opens(&drive(), "ben device") && world.systems.opens(&site(), "clara session"));
    // without the group the places are for everybody again
    world.ws.delete_group(&c, &empty).unwrap();
    assert!(world.ws.access.bindings.is_empty() && plan::strangers(&world.ws, &world.ws.access, &looks, TODAY).is_empty());
    world.ws.access.bindings.push(crate::access::model::Binding { place: site(), group: "grp-gone".into() });
    assert!(plan::strangers(&world.ws, &world.ws.access, &looks, TODAY).is_empty() && plan::wanted(&world.ws, &world.ws.access, &clara, &site(), TODAY));
}

#[test]
fn a_mailbox_counts_as_being_locked_until_every_job_that_locks_it_is_done() {
    let mut world = World::new();
    let (anna, ben, clara) = (world.who("anna"), world.who("ben"), world.who("clara"));
    let shared = Ref::new(RefKind::Mailbox, world.mail_of("info"), "");
    world.systems.door(&mail(), shared.clone(), Some(&shared.id), "info password");
    world.ws.access.assign(&mail(), shared.clone(), &ben, "", "", world.now).unwrap();
    world.systems.switch(&mail(), false);
    let looks = world.looks();
    let removal = Removal { person: ben, successor: Some(clara), choice: Choice::default() };
    let limits = world.limits.clone();
    world.ws.remove_with_access(&GroupCtx { actor: &anna, today: TODAY, limits: &limits }, &removal, &looks, &world.places, world.now).unwrap();
    world.settle();
    assert!(world.ws.access.is_locking(&shared.id));
    world.ws.access.release(&shared.id, "", world.now);
    assert!(world.ws.address_held(&shared.id).is_some(), "not given to a new person either");
    world.systems.switch(&mail(), true);
    world.now = world.ws.access.due_at().unwrap();
    world.settle();
    assert!(!world.ws.access.is_locking(&shared.id));
}

#[test]
fn a_shared_mailbox_assigned_to_somebody_who_left_goes_to_their_successor() {
    let mut world = World::new();
    let (anna, clara) = (world.who("anna"), world.who("clara"));
    world.remove("clara").unwrap();
    let shared = Ref::new(RefKind::Mailbox, world.mail_of("info"), "");
    world.ws.access.assign(&mail(), shared.clone(), &clara, "", "", world.now).unwrap();
    assert!(same(&world.ws.access.kept(&shared.id).unwrap().successor, &anna));
}

#[test]
fn whoever_is_back_in_the_group_before_the_server_answers_stays() {
    let mut world = World::new();
    let (anna, clara) = (world.who("anna"), world.who("clara"));
    let limits = world.limits.clone();
    let c = GroupCtx { actor: &anna, today: TODAY, limits: &limits };
    let team = world.ws.create_group(&c, "Team", crate::groups::GroupKind::Team, None).unwrap().id;
    world.ws.add_member(&c, &team, &clara, crate::groups::GroupRole::Member, None).unwrap();
    world.ws.access.bindings.push(crate::access::model::Binding { place: site(), group: team.clone() });
    world.systems.switch(&site(), false);
    let (before, looks) = (world.ws.clone(), world.looks());
    world.ws.remove_member(&c, &team, &clara).unwrap();
    assert_eq!(world.ws.follow_change(&before, &anna, &looks, &world.places, TODAY, world.now).unwrap(), 1);
    world.settle();
    world.ws.add_member(&c, &team, &clara, crate::groups::GroupRole::Member, None).unwrap();
    world.systems.switch(&site(), true);
    world.now = world.ws.access.due_at().unwrap();
    world.settle();
    assert!(world.systems.opens(&site(), "clara session"));
}

#[test]
fn the_saved_file_stays_below_its_limit_whatever_is_open() {
    let mut book = Book::default();
    let limits = Limits::default();
    let item = |n: usize| Ref::new(RefKind::SiteMember, format!("somebody-with-a-long-name-{n}@a-long-domain.example"), "Somebody With A Long Name");
    let place = |n: usize| Place::Site { host: format!("site-{}.a-long-domain.example", n % 5), network: "network".into() };
    let mut refused = false;
    for person in 0..4_000 {
        let works = (0..5).map(|n| Work::Take { place: place(n), items: vec![item(person)], whole: true }).collect();
        refused |= book.add_job(Cause::Changed, &Who { id: item(person).id, address: None }, "Somebody With A Long Name", false, None, "anna@a-long-domain.example", works, NOW).is_err();
        book.remember_gone(&place(person), vec![item(person)], &Who { id: item(person).id, address: None }, "Somebody With A Long Name", false);
    }
    assert!(refused, "more than fits is refused and said");
    for job in &mut book.jobs {
        job.steps.iter_mut().for_each(|step| step.state = StepState::Done { at: NOW, proven: true });
        job.reading = Reading::Clean { at: NOW };
    }
    let full = serde_json::to_vec_pretty(&book).unwrap().len();
    assert!(full * 5 < limits.saved_file_bytes * 4, "{full}: room for the rest of the workspace");
    book.add_job(Cause::Removed, &Who { id: "a@b.example".into(), address: None }, "A", false, None, "", vec![Work::Hand(Hand::Rooms)], NOW).unwrap();
    assert!(book.jobs.len() <= MAX_FINISHED + 1);
}

/// Clara's own account ended on two servers when she left.
fn clara_left() -> World {
    let mut world = World::new();
    for n in [1, 2] {
        world.systems.program(&shell(n), "clara", "site.service");
    }
    let everything = Ref::new(RefKind::ServerAccount, "clara", "");
    let who = world.who("clara");
    let works = [1, 2].map(|n| Work::Take { place: shell(n), items: vec![everything.clone()], whole: false });
    world.ws.access.add_job(Cause::Removed, &Who { id: who, address: None }, "Clara", false, None, "anna", works.into(), NOW).unwrap();
    world
}

#[test]
fn what_stopped_with_an_account_starts_again_when_somebody_says_so() {
    let mut world = clara_left();
    world.settle();
    assert_eq!(world.systems.programs(&shell(1), "clara"), [""; 0]);
    let offered: Vec<(&str, &str)> = world.ws.access.may_start().iter().map(|one| (one.server.as_str(), one.account.as_str())).collect();
    assert_eq!(offered, [("srv-1", "clara"), ("srv-2", "clara")]);
    let said = world.ws.access.log.iter().find(|e| e.act == Act::TakenAway).unwrap();
    assert_eq!(said.why, Some(Words::new("azworkspace-access-stopped").arg("names", "site.service")));

    world.ws.access.start_again("srv-1", "clara").unwrap();
    assert!(world.ws.access.start_again("srv-1", "clara").is_err(), "once is enough");
    let came = world.systems.start_again("srv-1", "clara");
    world.ws.access.started_again("srv-1", "clara", came, "anna", NOW);
    assert_eq!(world.systems.programs(&shell(1), "clara"), ["site.service"]);
    assert_eq!(world.ws.access.stopped.iter().map(|one| one.server.as_str()).collect::<Vec<_>>(), ["srv-2"]);
    let last = world.ws.access.log.last().unwrap();
    assert_eq!((last.act, last.by.as_str(), &last.place, &last.why), (Act::StartedAgain, "anna", &Some(shell(1)), &None));
    assert_eq!(last.person, world.who("clara"));
}

#[test]
fn what_did_not_start_can_be_started_again() {
    let mut world = clara_left();
    world.settle();
    let book = &mut world.ws.access;
    book.start_again("srv-1", "clara").unwrap();
    let logged = book.log.len();
    book.started_again("srv-1", "clara", Err(Off::unreachable(Words::new("azworkspace-ssh-unreachable"))), "anna", NOW);
    assert_eq!((book.log.len(), book.stopped.len()), (logged, 2), "the server did nothing");
    book.start_again("srv-1", "clara").unwrap();
    book.started_again("srv-1", "clara", Ok(vec!["site.timer".to_string()]), "anna", NOW);
    assert_eq!(book.log.last().unwrap().why, Some(Words::new("azworkspace-access-start-left").arg("names", "site.timer")));
    assert_eq!((&book.stopped[0].programs, book.stopped[0].state), (&Names::Of(vec!["site.timer".to_string()]), StoppedState::Rests));
    book.start_again("srv-1", "clara").unwrap();
}

/// The step would stop at once what was started.
#[test]
fn nothing_starts_where_access_is_still_open() {
    let mut world = clara_left();
    world.settle();
    let ben = Who { id: world.who("ben"), address: None };
    let work = Work::Take { place: shell(1), items: vec![Ref::new(RefKind::SshKey, "SHA256:ben", "")], whole: false };
    world.ws.access.add_job(Cause::Removed, &ben, "Ben", false, None, "anna", vec![work], NOW).unwrap();
    let offered: Vec<&str> = world.ws.access.may_start().iter().map(|one| one.server.as_str()).collect();
    assert_eq!(offered, ["srv-2"]);
    assert_eq!(world.ws.access.start_again("srv-1", "clara").unwrap_err().key, "azworkspace-access-start-not-now");
    world.settle();
    assert_eq!(world.ws.access.may_start().len(), 2);
}

/// Two orders at one server at the same time: the answers may come in another order than the server did the work.
#[test]
fn a_step_waits_while_something_starts_at_its_server() {
    let mut world = clara_left();
    world.settle();
    world.ws.access.start_again("srv-1", "clara").unwrap();
    let ben = Who { id: world.who("ben"), address: None };
    let works = [1, 2].map(|n| Work::Take { place: shell(n), items: vec![Ref::new(RefKind::SshKey, "SHA256:ben", "")], whole: false });
    world.ws.access.add_job(Cause::Removed, &ben, "Ben", false, None, "anna", works.into(), NOW).unwrap();
    let place_of = |start: &Start| if let StartWhat::Take(take) = &start.what { take.place.clone() } else { panic!("a look: {start:?}") };
    let started = world.ws.access.next(NOW);
    assert_eq!(started.iter().map(place_of).collect::<Vec<_>>(), [shell(2)]);
    world.ws.access.started_again("srv-1", "clara", Ok(Vec::new()), "anna", NOW);
    let started = world.ws.access.next(NOW);
    assert_eq!(started.iter().map(place_of).collect::<Vec<_>>(), [shell(1)]);
}

#[test]
fn a_server_that_leaves_the_workspace_takes_its_stopped_programs_along() {
    let mut world = clara_left();
    world.settle();
    assert!(world.ws.remove_server("srv-1"));
    assert_eq!(world.ws.access.stopped.iter().map(|one| one.server.as_str()).collect::<Vec<_>>(), ["srv-2"]);
}

/// Nobody can ask a server that is not in the workspace any more. Its steps end, and the log says that access there was not taken away.
#[test]
fn a_server_that_left_the_workspace_ends_its_steps_and_the_log_says_that_access_stayed() {
    let mut world = World::new();
    world.systems.switch(&shell(1), false);
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    assert_eq!(world.open_places(), [shell(1)]);
    assert!(world.ws.remove_server("srv-1"));
    world.settle();
    assert_eq!(world.open_places(), []);
    let found = world.ws.access.job(&job).unwrap();
    let step = found.steps.iter().find(|step| step.work.place() == Some(&shell(1))).unwrap();
    assert!(matches!(step.state, StepState::Done { proven: false, .. }) && matches!(found.reading, Reading::Clean { .. }), "{found:?}");
    let said = world.ws.access.log.iter().rfind(|entry| entry.act == Act::StillOpen).unwrap();
    assert_eq!((said.place.clone(), said.why.clone().map(|why| why.key)), (Some(shell(1)), Some("azworkspace-access-server-gone".to_string())));
}

#[test]
fn pages_do_not_go_live_by_themselves_after_a_removal_a_lost_device_or_a_lost_role() {
    // one server of the pages is off: the step stays open with its name until it took the change
    let mut world = World::new();
    world.systems.behind(&Place::Pages, "web2", true);
    world.remove("clara").unwrap().unwrap();
    world.settle();
    assert_eq!(world.open_places(), [Place::Pages]);
    world.systems.behind(&Place::Pages, "web2", false);
    world.now += 3 * 3_600;
    world.settle();
    assert_eq!(world.open_places(), []);
    // one that comes back goes again by itself
    let clara = world.who("clara");
    world.systems.door(&Place::Pages, Ref::new(RefKind::PageSender, "clara-pc", ""), None, "clara device");
    let seen = world.systems.look(&Place::Pages).unwrap();
    let lists = world.ws.clone();
    assert!(world.ws.access.recheck(&|person, at| lists.person_who(person).is_some_and(|p| plan::wanted(&lists, &lists.access, &p.id, at, TODAY)), &|person| lists.person_who(person).is_some(), &Place::Pages, &seen, world.now));
    world.settle();
    assert!(!world.systems.opens(&Place::Pages, "clara device") && world.ws.person(&clara).is_none());

    let mut world = World::new();
    let (anna, ben) = (world.who("anna"), world.who("ben"));
    let limits = world.limits.clone();
    world.ws.lose_device(&GroupCtx { actor: &anna, today: TODAY, limits: &limits }, &ben, "Laptop", NOW).unwrap().unwrap();
    world.settle();
    assert!(!world.systems.opens(&Place::Pages, "ben device"));

    let mut world = World::new();
    let (before, looks, clara) = (world.ws.clone(), world.looks(), world.who("clara"));
    world.ws.set_role(&clara, Role::Guest).unwrap();
    let places = world.places.clone();
    world.ws.follow_change(&before, "", &looks, &places, TODAY, NOW).unwrap();
    world.settle();
    assert!(!world.systems.opens(&Place::Pages, "clara device") && world.systems.opens(&Place::Pages, "ben device"), "a guest sends no pages");
}

#[test]
fn a_day_far_ahead_is_a_question_when_somebody_would_lose_access_and_none_when_nobody_does() {
    let mut ws = sample_with_groups();
    let emil = ws.person("emil@example.org").map(|p| p.id.clone()).unwrap();
    let release = ws.groups.groups.iter().find(|g| g.name == "Release 2.0").unwrap().id.clone();
    let end = ws.groups.membership(&release, &emil).unwrap().expires_on.unwrap();
    let place = Place::Site { host: "r.example".into(), network: "n".into() };
    ws.access.bindings.push(crate::access::model::Binding { place: place.clone(), group: release });
    let places = [place];
    ws.access.day = end - 1;
    assert_eq!(ws.day_step(&Looks::new(), &places, end), DayStep::Follow, "the next day is no jump");
    assert_eq!(ws.day_step(&Looks::new(), &places, end - 1 + DAYS_UNASKED), DayStep::Follow, "a month away is none either");
    assert!(matches!(ws.day_step(&Looks::new(), &places, end + DAYS_UNASKED), DayStep::Ask { before, .. } if before == end - 1), "emil at least would lose the site");
    assert_eq!(ws.day_step(&Looks::new(), &[], end + DAYS_UNASKED), DayStep::Follow, "nobody loses anything");
    ws.access.day = 0;
    assert_eq!(ws.day_step(&Looks::new(), &places, end + DAYS_UNASKED), DayStep::Follow, "the first comparison ever");
}

fn deploy() -> Account {
    Account { name: "deploy".into(), usage: crate::access::model::AccountUse::Shared, keys: vec!["SHA256:clara".into()], stops: crate::access::model::Stops::default() }
}

/// Clara may give orders to a server, and a program there writes her SSH key back into its file. The server does not take her out of the list of those who
/// give orders, so one answer has both. The step says both, it goes on trying, and nobody can say by hand that she is out.
#[test]
fn a_key_for_orders_that_stays_is_said_beside_a_key_that_is_written_back() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    let start = world.until(|what| matches!(what, StartWhat::Take(take) if take.place == shell(1)));
    let owner = Words::new("azworkspace-orders-only-owner").arg("host", "x");
    let mut taken = Taken { left: vec![Ref::new(RefKind::SshKey, "SHA256:clara", "deploy: Clara")], back: vec![deploy()], ..Taken::default() };
    taken.stuck_with([Ref::new(RefKind::OrderKey, "0c1a", "Clara, laptop")], Off::unreachable(owner.clone()));
    world.ws.finish_access(&start.job, start.step, Came::Take(Ok(taken)), world.now);
    let step = |world: &World| world.ws.access.job(&start.job).unwrap().steps.iter().find(|step| step.id == start.step).unwrap().clone();
    let found = step(&world);
    let StepState::Open { why, also, next_at, back } = &found.state else { panic!("{found:?}") };
    assert_eq!((why.key.as_str(), also.contains(&owner), back.len()), ("azworkspace-access-hand-wrote-back", true, 1), "{found:?}");
    assert!(*next_at > world.now, "it goes on by itself");
    assert!(world.ws.access.confirm(&start.job, start.step, "anna", world.now).is_err());
    // the next try still has the key for orders, also when somebody chose to end the programs of the account
    let asked = |world: &mut World| {
        let start = world.until(|what| matches!(what, StartWhat::Take(take) if take.place == shell(1)));
        let StartWhat::Take(take) = start.what else { unreachable!() };
        take.items
    };
    world.ws.take_foreign(&start.job, start.step);
    let items = asked(&mut world);
    assert!(items.iter().any(|item| item.kind == RefKind::SshKey) && items.iter().any(|item| item.kind == RefKind::ServerAccount && item.id == "deploy"), "{items:?}");
}

#[test]
fn a_key_that_is_written_back_is_tried_again_and_a_person_may_end_the_whole_account() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    let start = world.until(|what| matches!(what, StartWhat::Take(take) if take.place == shell(1)));
    let StartWhat::Take(take) = &start.what else { unreachable!() };
    let taken = Taken { gone: take.items.clone(), back: vec![deploy()], ..Taken::default() };
    world.ws.finish_access(&start.job, start.step, Came::Take(Ok(taken)), world.now);
    let step = |world: &World| world.ws.access.job(&start.job).unwrap().steps.iter().find(|s| s.id == start.step).unwrap().clone();
    assert!(matches!(step(&world), Step { work: Work::Take { .. }, state: StepState::Open { next_at, .. }, .. } if next_at > world.now), "no success: {:?}", step(&world));
    world.ws.take_foreign(&start.job, start.step);
    let Work::Take { items, .. } = step(&world).work else { panic!("{:?}", step(&world)) };
    let ends: Vec<_> = items.iter().filter_map(crate::access::model::Ends::of).collect();
    assert_eq!(ends, [crate::access::model::Ends::SessionsOfKey, crate::access::model::Ends::EverythingOf("deploy".into())]);
    assert_eq!(step(&world).state, StepState::Waiting);
}

/// Each way in is put back once after everything was taken away and before the places are read: by a program, by a backup, by somebody at the server. The
/// person is not out then.
#[test]
fn a_key_that_comes_back_keeps_the_removal_open() {
    for place in [mail(), shell(1), shell(2), site(), Place::Mesh, drive(), Place::Pages] {
        let mut world = World::new();
        let (orders, clara) = (Ref::new(RefKind::OrderKey, "0c1a", "Clara, laptop"), world.who("clara"));
        world.systems.door(&shell(1), orders.clone(), None, "clara signs orders");
        world.ws.access.hold(&shell(1), orders, &clara);
        let old = world.systems.copy(&place);
        let job = world.remove("clara").unwrap().unwrap();
        let reading = world.until_the_reading();
        assert_eq!(world.still_in("clara"), [], "{place:?}: every step is done");
        world.systems.bring_back(&place, old);
        world.work(&reading);
        let found = world.ws.access.job(&job).unwrap();
        assert!(!found.is_read() && !found.is_done(), "{place:?}: {found:?}");
        if place == Place::Mesh {
            // another machine may have the name now: it is asked about
            let asks = found.open().into_iter().find(|step| matches!(step.work, Work::Hand(Hand::Back { .. }))).unwrap().id;
            world.settle();
            assert_eq!(world.still_in("clara"), [Place::Mesh]);
            assert!(!world.ws.access.job(&job).unwrap().is_read());
            world.ws.take_foreign(&job, asks);
        } else {
            assert_eq!(world.open_places(), [place.clone()], "it is open where it came back");
        }
        let back = world.ws.access.log.iter().find(|entry| entry.act == Act::CameBack).unwrap();
        assert_eq!(back.place, Some(place.clone()));
        if place == shell(1) {
            assert_eq!(back.items.iter().map(|item| item.kind).collect::<BTreeSet<_>>(), [RefKind::SshKey, RefKind::OrderKey].into());
        }
        world.settle();
        assert_eq!(world.still_in("clara"), [], "{place:?}: it goes again by itself");
        assert!(!world.systems.opens(&shell(1), "clara signs orders"));
        assert!(matches!(world.ws.access.job(&job).unwrap().reading, Reading::Clean { .. }));
        assert_eq!(world.ws.access.log.iter().filter(|entry| entry.act == Act::Out).count(), 1, "the person is out once");
        assert_eq!(world.still_in("ben").len(), 7, "{place:?}: nothing of Ben was touched");
    }
}

/// A program that writes the key back each minute does not keep the workers busy, and the removal is not over by it.
#[test]
fn a_key_that_comes_back_each_time_is_taken_away_with_growing_waits() {
    let mut world = World::new();
    let job = world.remove("clara").unwrap().unwrap();
    for _ in 0..6 {
        let reading = world.until_the_reading();
        world.systems.door(&shell(1), Ref::new(RefKind::SshKey, "SHA256:clara", ""), None, "clara key");
        world.work(&reading);
        assert!(!world.ws.access.job(&job).unwrap().is_read());
        world.now = world.now.max(world.ws.access.due_at().unwrap());
    }
    assert!(world.now >= NOW + 60 + 300 + 900 + 3_600, "{}", world.now - NOW);
}

#[test]
fn a_place_that_cannot_be_read_at_the_end_counts_as_open() {
    let mut world = World::new();
    let job = world.remove("clara").unwrap().unwrap();
    let reading = world.until_the_reading();
    world.systems.switch(&site(), false);
    world.work(&reading);
    let unread = |world: &World| world.ws.access.job(&job).unwrap().unread().iter().map(|one| one.place.clone()).collect::<Vec<_>>();
    assert_eq!((unread(&world), world.ws.access.job(&job).unwrap().is_read()), (vec![site()], false));
    assert_eq!(world.ws.address_held(&world.mail_of("clara")).map(|why| why.key), Some("azworkspace-access-address-kept".to_string()));
    // a server that has older settings than the others, and a list that is not whole
    world.systems.switch(&site(), true);
    world.systems.behind(&site(), "web2", true);
    world.ws.access.again(&job);
    world.settle();
    assert_eq!(unread(&world), [site()]);
    world.systems.behind(&site(), "web2", false);
    world.ws.access.again(&job);
    let reading = world.until_the_reading();
    let StartWhat::Read { number, places } = &reading.what else { unreachable!() };
    let seen = places.iter().map(|place| (place.clone(), world.systems.look(place).map(|seen| Seen { cut: *place == shell(2), ..seen }))).collect();
    world.ws.finish_access(&job, reading.step, Came::Read { number: *number, seen }, world.now);
    assert_eq!(unread(&world), [shell(2)]);
    world.ws.access.again(&job);
    world.settle();
    assert!(world.ws.access.job(&job).unwrap().is_read());
}

/// Somebody says of a second key that it was Clara's, while the places are read. The reading began before that key was taken away: it proves nothing.
#[test]
fn a_reading_counts_only_when_it_began_after_the_last_thing_was_taken_away() {
    let mut world = World::new();
    let clara = world.who("clara");
    let second = Ref::new(RefKind::SshKey, "SHA256:second", "");
    world.systems.door(&shell(1), second.clone(), None, "clara second key");
    let job = world.remove("clara").unwrap().unwrap();
    let reading = world.until_the_reading();
    world.ws.access.assign(&shell(1), second, &clara, "", "", world.now).unwrap();
    let take = world.until(|what| matches!(what, StartWhat::Take(_)));
    world.work(&take);
    // the answer of the first one comes late
    world.work(&reading);
    assert!(!world.ws.access.job(&job).unwrap().is_read());
    world.settle();
    let found = world.ws.access.job(&job).unwrap();
    assert!(found.is_read() && found.readings == 2 && !world.systems.opens(&shell(1), "clara second key"), "{found:?}");
}

/// An administrator who leaves may know a password of the server. The server says when it takes only keys, and until then nobody can close it.
#[test]
fn a_server_that_takes_passwords_stays_open_until_it_takes_only_keys() {
    let mut world = World::new();
    let clara = world.who("clara");
    world.ws.set_role(&clara, Role::Admin).unwrap();
    world.systems.set(&shell(1), None, None, true);
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    let step = |world: &World| world.ws.access.job(&job).unwrap().steps.iter().find(|step| matches!(&step.work, Work::Hand(Hand::ServerPassword { server }) if server == "srv-1")).unwrap().clone();
    assert!(!step(&world).is_done() && !world.ws.access.job(&job).unwrap().is_read());
    assert_eq!(world.ws.access.confirm(&job, step(&world).id, "anna", world.now).unwrap_err().key, "azworkspace-access-not-by-hand");
    world.systems.set(&shell(1), None, None, false);
    world.ws.access.again(&job);
    world.settle();
    assert!(matches!(step(&world).state, StepState::Done { proven: true, .. }) && world.ws.access.job(&job).unwrap().is_read());
}

/// The successor reads the mailbox while another server is off. What the successor made in it is not Clara's.
#[test]
fn what_the_successor_makes_in_a_kept_mailbox_stays() {
    let mut world = World::new();
    world.systems.switch(&shell(2), false);
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    let clara = world.mail_of("clara");
    world.ws.access.handed_over(&clara, "anna", world.now);
    world.systems.door(&mail(), Ref::new(RefKind::AppPassword, "clara/1", "tablet"), Some(&clara), "successor app password");
    world.systems.switch(&shell(2), true);
    world.ws.access.again(&job);
    world.settle();
    assert!(world.ws.access.job(&job).unwrap().is_read() && world.systems.opens(&mail(), "successor app password"));
}

#[test]
fn a_new_password_closes_the_mailbox_on_a_lost_device() {
    let mut world = World::new();
    let (anna, clara) = (world.who("anna"), world.who("clara"));
    let limits = world.limits.clone();
    let job = world.ws.lose_device(&GroupCtx { actor: &anna, today: TODAY, limits: &limits }, &clara, "Fridge", world.now).unwrap().unwrap();
    let step = world.ws.access.job(&job).unwrap().steps[0].clone();
    assert!(world.ws.access.confirm(&job, step.id, &anna, world.now).is_err(), "whoever has the device reads the mail until then");
    world.ws.access.sign_ins_ended(&world.mail_of("ben"), &anna, world.now);
    assert!(!world.ws.access.job(&job).unwrap().is_done());
    world.ws.access.sign_ins_ended(&world.mail_of("clara"), &anna, world.now);
    assert!(world.ws.access.job(&job).unwrap().is_done());
}
