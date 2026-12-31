//! The removed person against the systems: every old password, key, token and device is tried again
//! after each step, also after a server came back with old data.

use std::collections::BTreeSet;

use super::*;
use crate::{
    access::{
        fake::FakeSystems,
        model::{AccountUse, Binding, SessionBy},
        seam::AccessSystems,
    },
    groups_ops::sample_with_groups,
    limits::Limits,
};

const TODAY: u32 = 20_833;
const NOW: u64 = 1_800_000_000;
/// When the app passwords of the sample were made.
const MADE: &str = "2026-12-01T10:00:00Z";

struct World {
    ws: Workspace,
    systems: FakeSystems,
    places: Places,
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
            systems.door(&mail(), Ref::new(RefKind::AppPassword, format!("{local}/1/{MADE}"), "phone"), Some(&who), &format!("{local} app password"));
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
        let places = Places { list: vec![mail(), site(), shell(1), shell(2), Place::Mesh, drive(), Place::Pages], knows_drives: true };
        World { ws, systems, places, limits, now: NOW, people }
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
        self.places.list.iter().map(|p| (p.clone(), self.systems.look(p))).collect()
    }

    fn remove(&mut self, local: &str) -> Outcome<Option<Id>> {
        self.remove_for(local, "anna", Choice::default())
    }

    /// Anna removes `local`, and `successor` gets the mail.
    fn remove_for(&mut self, local: &str, successor: &str, choice: Choice) -> Outcome<Option<Id>> {
        let anna = self.who("anna");
        let removal = Removal { person: self.who(local), successor: Some(self.who(successor)), choice };
        let c = GroupCtx { actor: &anna, today: TODAY, limits: &self.limits };
        self.ws.remove_with_access(&c, &removal, &self.places, self.now)
    }

    fn lose(&mut self, local: &str, device: &str) -> Outcome<Option<Id>> {
        let (anna, person) = (self.who("anna"), self.who(local));
        let c = GroupCtx { actor: &anna, today: TODAY, limits: &self.limits };
        self.ws.lose_device(&c, &person, device, self.now)
    }

    fn start(&mut self) -> Vec<Start> {
        self.ws.next_access(&self.places, TODAY, self.now)
    }

    /// Does what a worker does with one start, and keeps the answer.
    fn ask(&self, start: &Start) -> Came {
        match &start.what {
            StartWhat::Take(take) => Came::Take { place: take.place.clone(), result: self.systems.take(take) },
            StartWhat::Look { place, turn, day } => Came::Look { place: place.clone(), turn: *turn, day: *day, result: self.systems.look(place) },
            StartWhat::Hours { step, place, hours } => Came::Hours { step: *step, result: self.systems.limit_hours(place, *hours) },
        }
    }

    fn work(&mut self, start: &Start) {
        let came = self.ask(start);
        self.ws.finish_access(&start.job, came, self.now);
    }

    /// One round of the workers.
    fn round(&mut self) -> usize {
        let started = self.start();
        for start in &started {
            self.work(start);
        }
        started.len()
    }

    /// Works until `is_it` starts. That one has begun, and nobody has done it yet.
    fn until(&mut self, is_it: impl Fn(&StartWhat) -> bool) -> Start {
        loop {
            let started = self.start();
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

    /// Works until something of this kind is about to be taken away at the place.
    fn until_taken(&mut self, place: &Place, kind: RefKind) -> (Id, Take) {
        let start = self.until(|what| matches!(what, StartWhat::Take(take) if take.place == *place && take.items.iter().any(|item| item.kind == kind)));
        let StartWhat::Take(take) = start.what else { unreachable!() };
        (start.job, take)
    }

    /// Works until only the last reading of every place is missing.
    fn until_the_last_reading(&mut self, job: &str) {
        while self.access(job) != Access::LastReading {
            if self.round() == 0 {
                self.wait();
            }
        }
    }

    fn settle(&mut self) {
        while self.round() > 0 {}
    }

    /// Time goes by until something is due.
    fn wait(&mut self) {
        let end = self.now + 2 * DAY;
        while !self.ws.access.is_due(self.now) {
            self.now += 60;
            assert!(self.now < end, "nothing is due");
        }
    }

    fn job(&self, job: &str) -> &Job {
        self.ws.access.job(job).unwrap()
    }

    fn access(&self, job: &str) -> Access {
        self.job(job).access()
    }

    /// The way in of a job that is this thing.
    fn way(&self, job: &str, place: &Place, id: &str) -> Way {
        self.job(job).ways.iter().find(|way| way.way.place == *place && way.way.item.id == id).cloned().unwrap_or_else(|| panic!("{id}: {:?}", self.job(job)))
    }

    /// The questions of a job.
    fn asked(&self, job: &str) -> Vec<WayIn> {
        self.job(job).questions().map(|way| way.way.clone()).collect()
    }

    fn answer(&mut self, job: &str, ways: &[WayIn], word: Word) -> Outcome<()> {
        let (anna, now) = (self.who("anna"), self.now);
        self.ws.access.answer(job, ways, word, &anna, now)
    }

    /// Somebody looks at a place outside of a job, for example because its page is open.
    fn recheck(&mut self, place: &Place) -> bool {
        let (seen, ws) = (self.systems.look(place).unwrap(), self.ws.clone());
        self.ws.access.recheck(&|who, at| plan::wanted_who(&ws, &ws.access, who, at, TODAY), place, &seen, self.now)
    }

    /// Every place that still opens for something the person has.
    fn still_in(&self, local: &str) -> Vec<Place> {
        let tries = ["password", "app password", "session", "key", "device"].map(|w| format!("{local} {w}"));
        self.places.list.iter().filter(|p| tries.iter().any(|t| self.systems.opens(p, t))).cloned().collect()
    }

    /// The places where something is open in any job.
    fn open_places(&self) -> Vec<Place> {
        let jobs = || self.ws.access.jobs.iter().filter(|job| !job.is_ended());
        let open: BTreeSet<Place> = jobs().flat_map(|job| job.open_ways().map(|way| way.way.place.clone()).chain(job.unread().map(|(place, _)| place.clone()))).collect();
        open.into_iter().collect()
    }

    fn logged(&self, act: Act) -> Vec<&Event> {
        self.ws.access.log.iter().filter(|entry| entry.act == act).collect()
    }
}

fn ssh(id: &str) -> Ref {
    Ref::new(RefKind::SshKey, id, "")
}

#[test]
fn a_removed_person_gets_in_nowhere_and_the_others_everywhere() {
    let mut world = World::new();
    assert_eq!(world.still_in("clara").len(), 7);
    world.remove("clara").unwrap().unwrap();
    assert!(world.ws.person(&world.who("clara")).is_none());
    world.settle();
    assert_eq!(world.still_in("clara"), []);
    assert_eq!(world.ws.access.jobs[0].access(), Access::Out);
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
    assert_eq!(world.round(), 0, "not before its time");
    world.wait();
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
    assert!(world.recheck(&shell(1)));
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara signs orders"));
}

/// Only an owner may change who gives orders to a server. The page says so, tries again, and nobody can say by hand that it is done.
#[test]
fn a_thing_that_stays_says_why_and_is_tried_again() {
    let mut world = World::new();
    let (orders, clara) = (Ref::new(RefKind::OrderKey, "0c1a", "Clara, laptop"), world.who("clara"));
    world.systems.door(&shell(1), orders.clone(), None, "clara signs orders");
    world.ws.access.hold(&shell(1), orders.clone(), &clara);
    world.remove("clara").unwrap();
    let (job, _) = world.until_taken(&shell(1), RefKind::OrderKey);
    let (owner, own) = (Words::new("azworkspace-orders-only-owner").arg("host", "x"), Words::new("azworkspace-access-shell-own"));
    let mut taken = Taken::default();
    // what waits for a person, and what a next try can change
    taken.stuck_with([], Off::refused(own.clone()));
    taken.stuck_with([orders.clone()], Off::unreachable(owner.clone()));
    world.ws.finish_access(&job, Came::Take { place: shell(1), result: Ok(taken) }, world.now);
    let way = world.way(&job, &shell(1), "0c1a");
    assert!(matches!(&way.state, State::Held { why, also, next: Next::At(at), .. } if *why == own && *also == [owner.clone()] && *at > world.now), "{way:?}");
    assert_eq!(world.answer(&job, &[WayIn::new(&shell(1), orders)], Word::Stays).unwrap_err().key, "azworkspace-access-not-by-hand");
    // the SSH key goes meanwhile
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara key") && world.systems.opens(&shell(1), "clara signs orders"));
    assert_eq!(world.access(&job), Access::Open);
    world.wait();
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara signs orders"));
    assert_eq!(world.access(&job), Access::Out);
}

/// What no next try can change waits until a person changed something and asks. Nobody can say that it is closed: the key is still in the file.
#[test]
fn a_refusal_waits_for_check_again_and_nobody_closes_it_by_hand() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    let (job, take) = world.until_taken(&shell(1), RefKind::SshKey);
    let mut taken = Taken::default();
    taken.stuck_with(take.items, Off::refused(Words::new("azworkspace-access-shell-own")));
    world.ws.finish_access(&job, Came::Take { place: shell(1), result: Ok(taken) }, world.now);
    assert!(matches!(world.way(&job, &shell(1), "SHA256:clara").state, State::Held { next: Next::Rests, .. }));
    assert_eq!(world.answer(&job, &[WayIn::new(&shell(1), ssh("SHA256:clara"))], Word::Stays).unwrap_err().key, "azworkspace-access-not-by-hand");
    for _ in 0..30 {
        world.settle();
        world.now += DAY;
    }
    assert!(world.systems.opens(&shell(1), "clara key"), "not by itself");
    world.ws.access.again(&job);
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara key"));
}

#[test]
fn a_server_off_for_a_week_is_tried_each_hour_and_logged_once() {
    let mut world = World::new();
    world.systems.switch(&shell(2), false);
    world.remove("clara").unwrap();
    let mut tries = 0;
    let end = world.now + 7 * DAY;
    world.settle();
    while world.now < end {
        world.now += 60;
        tries += world.round();
    }
    assert!((160..200).contains(&tries), "{tries}");
    let logged = world.ws.access.log.iter().filter(|e| e.act == Act::StillOpen).count();
    assert_eq!(logged, 1);
}

#[test]
fn a_machine_that_missed_the_change_keeps_the_removal_open() {
    let mut world = World::new();
    world.systems.behind(&site(), "web2", true);
    world.remove("clara").unwrap();
    world.settle();
    assert_eq!(world.still_in("clara"), [site()], "web2 still takes the session");
    assert_eq!(world.open_places(), [site()]);
    let job = world.ws.access.jobs[0].id.clone();
    let clara = world.mail_of("clara");
    let State::Held { why, .. } = world.way(&job, &site(), &clara).state else { panic!("{:?}", world.job(&job)) };
    assert_eq!(why.get("names"), Some("web2"));
    world.systems.behind(&site(), "web2", false);
    world.wait();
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
        assert!(world.recheck(&place), "{place:?}");
        world.settle();
        if place == Place::Mesh {
            // another machine may have the name now: it is asked about
            assert_eq!(world.still_in("clara"), [Place::Mesh]);
            let job = world.ws.access.jobs.last().unwrap().id.clone();
            let asked = world.asked(&job);
            world.answer(&job, &asked, Word::Goes).unwrap();
            world.settle();
        }
        assert_eq!(world.still_in("clara"), [], "{place:?}");
        assert!(world.ws.access.log.iter().any(|e| e.act == Act::CameBack));
        // a look that finds nothing new opens nothing
        assert!(!world.recheck(&place));
    }
}

#[test]
fn a_crash_in_the_middle_goes_on_after_the_start() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    let (job, take) = world.until_taken(&shell(1), RefKind::SshKey);
    // the app ends here: what is on the disk is read again
    let json = serde_json::to_vec(&world.ws).unwrap();
    world.ws = serde_json::from_slice(&json).unwrap();
    assert_eq!(world.way(&job, &shell(1), "SHA256:clara").state, State::Taking);
    world.ws.heal_access();
    let (_, again) = world.until_taken(&shell(1), RefKind::SshKey);
    assert_eq!(again, take);
    world.ws.heal_access();
    world.settle();
    assert_eq!((world.still_in("clara"), world.access(&job)), (vec![], Access::Out));
}

#[test]
fn the_same_order_twice_is_the_same_as_once() {
    let mut world = World::new();
    let job = world.remove("clara").unwrap().unwrap();
    for (place, kind) in [(mail(), RefKind::Mailbox), (shell(1), RefKind::SshKey)] {
        let (_, take) = world.until_taken(&place, kind);
        // done, but the answer was lost
        world.systems.take(&take).unwrap();
        world.ws.heal_access();
    }
    world.settle();
    assert_eq!((world.still_in("clara"), world.open_places(), world.access(&job)), (vec![], vec![], Access::Out));
    assert_eq!(world.still_in("ben").len(), 7);
}

/// The order arrived and only its answer did not. The place is read before anything is tried again.
#[test]
fn an_answer_that_was_lost_is_no_reason_to_give_the_order_again() {
    let mut world = World::new();
    let job = world.remove("clara").unwrap().unwrap();
    let (_, take) = world.until_taken(&mail(), RefKind::Mailbox);
    world.systems.take(&take).unwrap();
    let off = Off::unreachable(Words::new("azworkspace-ssh-unreachable").arg("host", "x"));
    world.ws.finish_access(&job, Came::Take { place: mail(), result: Err(off) }, world.now);
    world.settle();
    world.wait();
    world.settle();
    assert_eq!((world.still_in("clara"), world.access(&job)), (vec![], Access::Out));
}

#[test]
fn one_lost_device_is_closed_and_the_rest_of_the_person_goes_on() {
    let mut world = World::new();
    let clara = world.who("clara");
    for held in &mut world.ws.access.holdings {
        if held.place == shell(1) {
            held.device = "Phone".into();
        }
    }
    world.lose("clara", "Phone").unwrap().unwrap();
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara key"));
    assert!(world.systems.opens(&mail(), "clara password") && world.systems.opens(&shell(2), "clara key") && world.systems.opens(&drive(), "clara device"));
    assert!(world.ws.person(&clara).is_some());
    // the mail server does not say on which device a sign-in is: that is asked about for any device
    let job = world.lose("clara", "Fridge").unwrap().unwrap();
    assert_eq!(world.job(&job).steps[0].work, Work::Hand(Hand::DeviceMail { address: "clara@example.org".to_string() }));
    world.ws.people.iter_mut().for_each(|p| p.mail = None);
    assert_eq!(world.lose("clara", "Fridge").unwrap_err().key, "azworkspace-access-device-empty");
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
    let places = world.places.clone();
    let c = GroupCtx { actor: &anna, today: TODAY, limits: &world.limits };
    let ask = |successor: Option<&str>| Removal { person: dora.clone(), successor: successor.map(str::to_string), choice: Choice::default() };
    for (successor, key) in [(None, "successor-needed"), (Some(dora.as_str()), "successor-wrong"), (Some("nobody@x.example"), "successor-wrong")] {
        let refused = world.ws.remove_with_access(&c, &ask(successor), &places, NOW).unwrap_err();
        assert_eq!(refused.key, format!("azworkspace-access-{key}"));
        assert_eq!(world.ws, before);
    }
    let sales = world.ws.groups.groups.iter().find(|g| g.name == "Sales").unwrap().id.clone();
    world.ws.remove_with_access(&c, &ask(Some(&ben)), &places, NOW).unwrap();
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
    assert!(new != world.who("clara"));
    assert!(!world.recheck(&site()));
    assert!(world.systems.opens(&site(), "new session"));
}

/// Somebody without a mail address is taken away where an administrator noted what is theirs, and nothing without an address is.
#[test]
fn a_person_without_mail_leaves_too_and_takes_nothing_of_nobodys_along() {
    let mut world = World::new();
    let clara = world.who("clara");
    world.ws.people.iter_mut().find(|p| p.id == clara).unwrap().mail = None;
    world.systems.door(&mail(), Ref::new(RefKind::MailApp, "app", "app"), Some(""), "an app without a contact");
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    assert_eq!(world.still_in("clara"), [mail(), site()], "what only an address says is hers nobody can tell");
    assert_eq!(world.asked(&job).iter().map(|way| way.place.clone()).collect::<Vec<_>>(), [site()], "a member that is nobody of the workspace is asked about");
    assert!(world.systems.opens(&mail(), "an app without a contact"));
    assert_eq!(world.still_in("ben").len(), 7);
}

#[test]
fn a_key_found_to_be_theirs_later_goes_too_also_while_an_order_runs() {
    let mut world = World::new();
    let clara = world.who("clara");
    world.systems.door(&shell(1), ssh("SHA256:second"), None, "clara second key");
    let job = world.remove("clara").unwrap().unwrap();
    let (_, take) = world.until_taken(&shell(1), RefKind::SshKey);
    assert_eq!(world.asked(&job), [WayIn::new(&shell(1), ssh("SHA256:second"))]);
    world.ws.access.assign(&shell(1), ssh("SHA256:second"), &clara, "", "", world.now).unwrap();
    let came = Came::Take { place: shell(1), result: world.systems.take(&take) };
    world.ws.finish_access(&job, came, world.now);
    assert!(world.systems.opens(&shell(1), "clara second key"), "the order named the first one");
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara second key"));
    assert_eq!(world.access(&job), Access::Out);
}

/// A task at a system that the workspace cannot read. Links to files stop on their day, whatever somebody says.
#[test]
fn a_task_outside_the_workspace_stays_open_until_a_person_did_it() {
    let mut world = World::new();
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    let (links, open): (Vec<Step>, Vec<Step>) = world.job(&job).open_steps().cloned().partition(|step| matches!(step.work, Work::Hand(Hand::FileLinks { .. })));
    assert!(!open.is_empty() && open.iter().all(Step::is_task), "the links of the rooms, at least: {open:?}");
    for step in links {
        assert_eq!(world.ws.access.confirm(&job, step.id, "anna", NOW).unwrap_err().key, "azworkspace-access-not-by-hand");
    }
    for step in open {
        world.ws.access.confirm(&job, step.id, "anna", NOW).unwrap();
    }
    world.now += plan::FILE_LINK_SECONDS;
    world.settle();
    assert!(world.job(&job).is_done());
    assert!(!world.logged(Act::SaidDone).is_empty());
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
fn everything_that_goes_is_in_the_log() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    world.settle();
    let log = &world.ws.access.log;
    let taken: Vec<&Place> = log.iter().filter(|e| e.act == Act::TakenAway).filter_map(|e| e.place.as_ref()).collect();
    assert_eq!(taken.len(), world.places.list.len());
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
    world.wait();
    world.settle();
    // now it answered: each key that belongs to nobody is asked about by its name
    let (claras, bens) = (WayIn::new(&shell(2), ssh("SHA256:clara")), WayIn::new(&shell(2), ssh("SHA256:ben")));
    assert_eq!(world.asked(&job), [claras.clone(), bens.clone()]);
    let (clara, ben) = (world.who("clara"), world.who("ben"));
    world.ws.access.assign(&shell(2), claras.item, &clara, "", "", world.now).unwrap();
    world.settle();
    assert_eq!(world.still_in("clara"), []);
    assert_eq!((world.asked(&job), world.access(&job)), (vec![bens.clone()], Access::Open), "the other one can be hers too");
    world.ws.access.assign(&shell(2), bens.item, &ben, "", "", world.now).unwrap();
    world.settle();
    assert_eq!(world.access(&job), Access::Out);
    assert!(world.systems.opens(&shell(2), "ben key"));
}

#[test]
fn whoever_took_over_a_mailbox_loses_it_when_they_leave() {
    let mut world = World::new();
    let (anna, ben) = (world.who("anna"), world.who("ben"));
    world.remove_for("clara", "ben", Choice::default()).unwrap();
    world.settle();
    // Ben gets a password for Clara's mailbox, and looks after a shared one
    let claras = world.mail_of("clara");
    world.systems.door(&mail(), Ref::new(RefKind::Mailbox, claras.as_str(), ""), Some(&claras), "ben reads clara");
    let info = world.mail_of("info");
    let shared = Ref::new(RefKind::Mailbox, info.as_str(), "");
    world.systems.door(&mail(), shared.clone(), Some(&info), "ben reads info");
    world.ws.access.assign(&mail(), shared, &ben, "", "", world.now).unwrap();
    assert!(world.systems.opens(&mail(), "ben reads clara") && world.systems.opens(&mail(), "ben reads info"));
    world.remove("ben").unwrap();
    world.settle();
    assert!(!world.systems.opens(&mail(), "ben reads clara") && !world.systems.opens(&mail(), "ben reads info"));
    for address in [&claras, &world.mail_of("ben"), &info] {
        let kept = world.ws.access.kept(address).unwrap();
        assert!(same(&kept.successor, &anna) && world.ws.access.mark("srv-mail", address).is_some(), "{kept:?}");
    }
}

#[test]
fn two_workers_are_never_at_one_place_at_the_same_time() {
    let mut world = World::new();
    world.remove("clara").unwrap();
    world.remove("ben").unwrap();
    let mut running: Vec<Start> = Vec::new();
    for _ in 0..400 {
        running.extend(world.start());
        let places: Vec<Place> = running.iter().map(|start| bench(start.what.place())).collect();
        for (n, place) in places.iter().enumerate() {
            assert!(!places[..n].contains(place), "{places:?}");
        }
        assert!(places.len() <= MAX_RUNNING && places.len() == world.ws.access.running(), "{places:?}");
        // one answer at a time, the others go on running
        if running.is_empty() {
            break;
        }
        let start = running.remove(0);
        world.work(&start);
    }
    assert_eq!((world.still_in("clara"), world.still_in("ben")), (vec![], vec![]));
    assert!(world.ws.access.jobs.iter().all(|job| job.access() == Access::Out));
}

/// The mail server gives the number of an app password that ended to a new one. The time when it was made says which one it is.
#[test]
fn a_new_app_password_with_the_number_of_an_old_one_is_another_one() {
    let mut world = World::new();
    world.systems.switch(&shell(2), false);
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    // somebody makes one on the locked mailbox before the successor has it
    let clara = world.mail_of("clara");
    world.systems.door(&mail(), Ref::new(RefKind::AppPassword, "clara/1/2027-01-15T08:00:00Z", "tablet"), Some(&clara), "clara app password");
    world.ws.access.again(&job);
    world.settle();
    assert!(!world.systems.opens(&mail(), "clara app password"));
    // the successor has it now, and makes one with the same number
    world.ws.access.handed_over(&clara, "anna", world.now);
    world.systems.door(&mail(), Ref::new(RefKind::AppPassword, "clara/1/2027-01-16T08:00:00Z", "tablet"), Some(&clara), "successor app password");
    assert!(!world.recheck(&mail()));
    world.systems.switch(&shell(2), true);
    world.ws.access.again(&job);
    world.settle();
    assert_eq!(world.access(&job), Access::Out);
    assert!(world.systems.opens(&mail(), "successor app password"));
}

#[test]
fn a_thing_of_somebody_who_is_here_that_comes_back_is_asked_about() {
    let mut world = World::new();
    let old = world.systems.copy(&shell(1));
    world.lose("clara", "Laptop").unwrap();
    world.settle();
    world.systems.bring_back(&shell(1), old);
    assert!(world.recheck(&shell(1)), "the key of a lost laptop, whoever may be there");
    assert!(!world.recheck(&shell(1)), "asked once");
    world.settle();
    assert!(world.systems.opens(&shell(1), "clara key"), "nothing goes without an answer");
    // the first answer: remove
    let hers = [WayIn::new(&shell(1), ssh("SHA256:clara"))];
    let job = world.ws.access.jobs.last().unwrap().id.clone();
    assert_eq!(world.asked(&job), hers);
    world.answer(&job, &hers, Word::Goes).unwrap();
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara key"));
    // the laptop is found, the key is put back, and the answer is: allowed. From then on it stays.
    world.systems.door(&shell(1), ssh("SHA256:clara"), None, "clara key");
    assert!(world.recheck(&shell(1)));
    world.settle();
    let job = world.ws.access.jobs.last().unwrap().id.clone();
    world.answer(&job, &hers, Word::Stays).unwrap();
    for _ in 0..3 {
        assert!(!world.recheck(&shell(1)));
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
        world.systems.door(&shell(1), ssh("SHA256:clara"), None, "clara key");
        let opened = world.recheck(&shell(1));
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
        world.ws.access.bindings.push(Binding { place, group: empty.clone() });
    }
    let looks = world.looks();
    let named = plan::strangers(&world.ws, &world.ws.access, &looks, TODAY);
    assert_eq!(named.len(), 4, "Ben and Clara, at two places: {named:?}");
    assert!(world.systems.opens(&site(), "clara session"), "nobody loses anything without a question");
    let clara = world.who("clara");
    let job = world.ws.take_stranger(&clara, &drive(), &looks, &anna, TODAY, world.now).unwrap().unwrap();
    world.settle();
    assert!(world.job(&job).open_tasks().any(|step| matches!(step.work, Work::Hand(Hand::DriveKey { .. }))), "she had the key of the files");
    assert!(!world.systems.opens(&drive(), "clara device") && world.systems.opens(&drive(), "ben device") && world.systems.opens(&site(), "clara session"));
    // without the group the places are for everybody again
    world.ws.delete_group(&c, &empty).unwrap();
    assert!(world.ws.access.bindings.is_empty() && plan::strangers(&world.ws, &world.ws.access, &looks, TODAY).is_empty());
    world.ws.access.bindings.push(Binding { place: site(), group: "grp-gone".into() });
    assert!(plan::strangers(&world.ws, &world.ws.access, &looks, TODAY).is_empty() && plan::wanted(&world.ws, &world.ws.access, &clara, &site(), TODAY));
}

#[test]
fn a_mailbox_counts_as_being_locked_until_every_job_that_locks_it_is_done() {
    let mut world = World::new();
    let ben = world.who("ben");
    let shared = Ref::new(RefKind::Mailbox, world.mail_of("info"), "");
    world.systems.door(&mail(), shared.clone(), Some(&shared.id), "info password");
    world.ws.access.assign(&mail(), shared.clone(), &ben, "", "", world.now).unwrap();
    world.systems.switch(&mail(), false);
    world.remove_for("ben", "clara", Choice::default()).unwrap();
    world.settle();
    assert!(world.ws.access.is_locking(&shared.id));
    world.ws.access.release(&shared.id, "", world.now);
    assert!(world.ws.address_held(&shared.id).is_some(), "not given to a new person either");
    world.systems.switch(&mail(), true);
    world.wait();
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
    world.ws.access.bindings.push(Binding { place: site(), group: team.clone() });
    world.systems.switch(&site(), false);
    let (before, looks) = (world.ws.clone(), world.looks());
    world.ws.remove_member(&c, &team, &clara).unwrap();
    assert_eq!(world.ws.follow_change(&before, &anna, &looks, &world.places.list, TODAY, world.now).unwrap(), 1);
    world.settle();
    world.ws.add_member(&c, &team, &clara, crate::groups::GroupRole::Member, None).unwrap();
    world.systems.switch(&site(), true);
    world.now += DAY;
    world.settle();
    assert!(world.systems.opens(&site(), "clara session"));
    assert_eq!(world.open_places(), []);
}

#[test]
fn the_saved_file_stays_below_its_limit_whatever_is_open() {
    let mut book = Book::default();
    let limits = Limits::default();
    let item = |n: usize| Ref::new(RefKind::SiteMember, format!("somebody-with-a-long-name-{n}@a-long-domain.example"), "Somebody With A Long Name");
    let place = |n: usize| Place::Site { host: format!("site-{}.a-long-domain.example", n % 5), network: "network".into() };
    let long = Words::new("azworkspace-access-read-missed").arg("names", "web2.a-long-domain.example");
    let mut refused = false;
    for person in 0..4_000 {
        let who = Who { id: item(person).id, address: None };
        let new = New { places: vec![place(person)], ..New::of(Cause::Changed, who, "Somebody With A Long Name", "anna@a-long-domain.example") };
        let Ok(added) = book.add_job(new, NOW) else {
            refused = true;
            continue;
        };
        let id = added.unwrap();
        let ways = (0..5).map(|n| judge::Found { item: item(person * 5 + n), whose: Whose::Theirs, closes: ClosedBy::Order, ends: Vec::new() }).collect();
        book.take_in(&id, &place(person), 0, Judged { ways, ..Judged::default() }, NOW);
        for way in &mut book.job_mut(&id).unwrap().ways {
            way.state = State::Held { why: long.clone(), also: Vec::new(), next: Next::At(NOW), back: Vec::new() };
        }
    }
    assert!(refused, "more than fits is refused and said");
    assert!((MAX_OPEN - 6..=MAX_OPEN).contains(&book.count("")), "{}", book.count(""));
    for n in 0..MAX_GONE {
        book.gone.push(Gone { place: place(n), item: item(n), person: item(n).id, address: None, name: "Somebody With A Long Name".to_string(), lost: false, back: 0 });
    }
    let full = serde_json::to_vec_pretty(&book).unwrap().len();
    assert!(full * 5 < limits.saved_file_bytes * 4, "{full}: room for the rest of the workspace");
    for job in &mut book.jobs {
        (job.end, job.ways, job.places) = (End::Out { at: NOW }, Vec::new(), Vec::new());
    }
    let new = New { works: vec![Work::Hand(Hand::Rooms)], ..New::of(Cause::Removed, Who { id: "person-1".into(), address: None }, "A", "") };
    book.add_job(new, NOW).unwrap();
    assert!(book.jobs.len() <= MAX_FINISHED + 1);
}

/// A place with more things than one job may have: the job says so, and shows the next ones when these are gone.
#[test]
fn a_place_with_too_many_things_is_read_in_parts_and_never_ends_early() {
    let mut book = Book::default();
    let who = Who { id: "person-1".into(), address: None };
    let id = book.add_job(New { places: vec![mail()], ..New::of(Cause::Removed, who, "Clara", "anna") }, NOW).unwrap().unwrap();
    let found = |from: usize, to: usize| Judged {
        ways: (from..to).map(|n| judge::Found { item: Ref::new(RefKind::AppPassword, format!("c/{n}/{MADE}"), ""), whose: Whose::Nobodys, closes: ClosedBy::Order, ends: Vec::new() }).collect(),
        ..Judged::default()
    };
    book.take_in(&id, &mail(), 0, found(0, MAX_WAYS + 3), NOW);
    let job = book.job(&id).unwrap();
    assert_eq!((job.questions().count(), job.unread().count()), (MAX_WAYS, 1));
    let first = job.ways[0].way.clone();
    // the ones that are on the list stay on it, whatever the order of the next answer is
    let mut again = found(0, MAX_WAYS + 3);
    again.ways.reverse();
    book.take_in(&id, &mail(), 0, again, NOW);
    assert!(book.job(&id).unwrap().way(&mail(), &first.item).is_some());
    let all: Vec<WayIn> = book.job(&id).unwrap().questions().map(|way| way.way.clone()).collect();
    book.answer(&id, &all, Word::Stays, "anna", NOW).unwrap();
    assert_eq!(book.job(&id).unwrap().access(), Access::Open, "three that nobody saw");
}

/// Clara's own account runs a website on two servers. Anna said that all its programs end with Clara's key.
fn clara_left() -> World {
    let mut world = World::new();
    let mut choice = Choice::default();
    for n in [1, 2] {
        world.systems.account(&shell(n), "clara", AccountUse::Shared, &["SHA256:clara"]);
        world.systems.program(&shell(n), "clara", "site.service");
        choice.set(WayIn::new(&shell(n), Ref::new(RefKind::ServerAccount, "clara", "")), Word::Goes);
    }
    world.remove_for("clara", "anna", choice).unwrap().unwrap();
    world
}

#[test]
fn what_stopped_with_an_account_starts_again_when_somebody_says_so() {
    let mut world = clara_left();
    world.settle();
    assert_eq!(world.systems.programs(&shell(1), "clara"), [""; 0]);
    let offered: Vec<(&str, &str)> = world.ws.access.may_start().iter().map(|one| (one.server.as_str(), one.account.as_str())).collect();
    assert_eq!(offered, [("srv-1", "clara"), ("srv-2", "clara")]);
    let said = world.logged(Act::TakenAway).into_iter().find(|entry| entry.place == Some(shell(1))).unwrap();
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

/// The next order would stop at once what was started.
#[test]
fn nothing_starts_where_access_is_still_open() {
    let mut world = clara_left();
    world.settle();
    let ben = world.who("ben");
    for held in world.ws.access.holdings.iter_mut().filter(|held| held.person == ben && held.place == shell(1)) {
        held.device = "Phone".into();
    }
    world.lose("ben", "Phone").unwrap().unwrap();
    let offered: Vec<&str> = world.ws.access.may_start().iter().map(|one| one.server.as_str()).collect();
    assert_eq!(offered, ["srv-2"]);
    assert_eq!(world.ws.access.start_again("srv-1", "clara").unwrap_err().key, "azworkspace-access-start-not-now");
    world.settle();
    assert_eq!(world.ws.access.may_start().len(), 2);
}

/// Two orders at one server at the same time: the answers may come in another order than the server did the work.
#[test]
fn a_job_waits_while_something_starts_at_its_server() {
    let mut world = clara_left();
    world.settle();
    world.ws.access.start_again("srv-1", "clara").unwrap();
    world.lose("ben", "Laptop").unwrap().unwrap();
    let places = |started: &[Start]| started.iter().map(|start| start.what.place().clone()).collect::<Vec<_>>();
    let started = world.start();
    assert!(places(&started).contains(&shell(2)) && !places(&started).contains(&shell(1)), "{started:?}");
    started.iter().for_each(|start| world.work(start));
    world.ws.access.started_again("srv-1", "clara", Ok(Vec::new()), "anna", NOW);
    let started = world.start();
    assert!(places(&started).contains(&shell(1)), "{started:?}");
}

#[test]
fn a_server_that_leaves_the_workspace_takes_its_stopped_programs_along() {
    let mut world = clara_left();
    world.settle();
    assert!(world.ws.remove_server("srv-1"));
    assert_eq!(world.ws.access.stopped.iter().map(|one| one.server.as_str()).collect::<Vec<_>>(), ["srv-2"]);
}

/// Nobody can ask a server that is not in the workspace any more. The removal ends, and the log and the page do not say that no access is left.
#[test]
fn a_server_that_left_the_workspace_ends_the_removal_and_nobody_says_that_no_access_is_left() {
    let mut world = World::new();
    world.systems.switch(&shell(1), false);
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    assert_eq!(world.open_places(), [shell(1)]);
    let server = world.ws.server("srv-1").unwrap().clone();
    assert!(world.ws.remove_server("srv-1"));
    world.settle();
    assert_eq!((world.open_places(), world.access(&job)), (vec![], Access::OutExcept(vec![shell(1)])));
    assert!(world.logged(Act::Out).is_empty());
    assert_eq!(world.logged(Act::OutExcept)[0].why, Some(Words::new("azworkspace-access-out-except").arg("name", "Clara Example")));
    let said = world.logged(Act::StillOpen).pop().unwrap();
    assert_eq!((said.place.clone(), said.why.clone().map(|why| why.key)), (Some(shell(1)), Some("azworkspace-access-server-gone".to_string())));
    for _ in 0..3 {
        world.now += DAY;
        assert_eq!(world.round(), 0, "it does not run for ever");
    }
    // it is in the workspace again, with the key in it
    world.ws.servers.push(server);
    world.systems.switch(&shell(1), true);
    world.settle();
    assert_eq!((world.still_in("clara"), world.access(&job)), (vec![], Access::Out));
}

/// The server leaves the workspace while an order is on its way to it. What the order brings back says nothing any more.
#[test]
fn a_place_that_goes_while_an_order_runs_there_ends_the_removal_too() {
    for taken in [Ok(Taken::default()), Err(Off::unreachable(Words::new("azworkspace-ssh-unreachable")))] {
        let mut world = World::new();
        world.remove("clara").unwrap();
        let (job, _) = world.until_taken(&shell(1), RefKind::SshKey);
        assert!(world.ws.remove_server("srv-1"));
        world.settle();
        world.ws.finish_access(&job, Came::Take { place: shell(1), result: taken }, world.now);
        world.settle();
        assert_eq!(world.access(&job), Access::OutExcept(vec![shell(1)]));
    }
    // and while it is being read
    let mut world = World::new();
    world.remove("clara").unwrap();
    let look = world.until(|what| matches!(what, StartWhat::Look { place, .. } if *place == shell(1)));
    let came = world.ask(&look);
    assert!(world.ws.remove_server("srv-1"));
    world.settle();
    world.ws.finish_access(&look.job, came, world.now);
    world.settle();
    assert_eq!(world.access(&look.job), Access::OutExcept(vec![shell(1)]));
    assert!(world.job(&look.job).ways.is_empty());
}

/// Whether the old mailbox is there nobody can say. Somebody new with the address would hide it, so a person decides.
#[test]
fn the_address_stays_held_when_the_mail_server_left_before_anybody_looked() {
    let mut world = World::new();
    world.systems.switch(&mail(), false);
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    let clara = world.mail_of("clara");
    assert!(world.ws.remove_server("srv-mail"));
    world.settle();
    assert_eq!(world.access(&job), Access::OutExcept(vec![mail()]));
    assert_eq!(world.ws.address_held(&clara).map(|why| why.key), Some("azworkspace-access-address-kept".to_string()));
    // nobody keeps the mailbox, and that makes the address no freer
    world.ws.access.kept.clear();
    assert_eq!(world.ws.address_held(&clara).map(|why| why.key), Some("azworkspace-access-address-not-checked".to_string()));
    world.ws.access.release(&clara, "anna", world.now);
    assert_eq!(world.ws.address_held(&clara), None);
    // another server that left says nothing about the mail
    let mut world = World::new();
    world.systems.switch(&shell(1), false);
    let job = world.remove("clara").unwrap().unwrap();
    assert!(world.ws.remove_server("srv-1"));
    world.settle();
    assert_eq!(world.access(&job), Access::OutExcept(vec![shell(1)]));
    world.ws.access.kept.clear();
    assert_eq!(world.ws.address_held(&clara), None);
}

#[test]
fn pages_do_not_go_live_by_themselves_after_a_removal_a_lost_device_or_a_lost_role() {
    // one server of the pages is off: the removal stays open with its name until it took the change
    let mut world = World::new();
    world.systems.behind(&Place::Pages, "web2", true);
    world.remove("clara").unwrap().unwrap();
    world.settle();
    assert_eq!(world.open_places(), [Place::Pages]);
    world.systems.behind(&Place::Pages, "web2", false);
    world.wait();
    world.settle();
    assert_eq!(world.open_places(), []);
    // one that comes back goes again by itself
    let clara = world.who("clara");
    world.systems.door(&Place::Pages, Ref::new(RefKind::PageSender, "clara-pc", ""), None, "clara device");
    assert!(world.recheck(&Place::Pages));
    world.settle();
    assert!(!world.systems.opens(&Place::Pages, "clara device") && world.ws.person(&clara).is_none());

    let mut world = World::new();
    world.lose("ben", "Laptop").unwrap().unwrap();
    world.settle();
    assert!(!world.systems.opens(&Place::Pages, "ben device"));

    let mut world = World::new();
    let (before, looks, clara) = (world.ws.clone(), world.looks(), world.who("clara"));
    world.ws.set_role(&clara, Role::Guest).unwrap();
    let places = world.places.list.clone();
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
    ws.access.bindings.push(Binding { place: place.clone(), group: release });
    let places = [place];
    ws.access.day = end - 1;
    assert_eq!(ws.day_step(&Looks::new(), &places, end), DayStep::Follow, "the next day is no jump");
    assert_eq!(ws.day_step(&Looks::new(), &places, end - 1 + DAYS_UNASKED), DayStep::Follow, "a month away is none either");
    assert!(matches!(ws.day_step(&Looks::new(), &places, end + DAYS_UNASKED), DayStep::Ask { before, .. } if before == end - 1), "emil at least would lose the site");
    assert_eq!(ws.day_step(&Looks::new(), &[], end + DAYS_UNASKED), DayStep::Follow, "nobody loses anything");
    ws.access.day = 0;
    assert_eq!(ws.day_step(&Looks::new(), &places, end + DAYS_UNASKED), DayStep::Follow, "the first comparison ever");
}

/// Clara may give orders to a server, and a program there writes her SSH key back into its file. The server does not take her out of the list of those who
/// give orders. Each of the two says why it stays, both are tried again, and nobody can say by hand that she is out.
#[test]
fn a_key_for_orders_that_stays_is_said_beside_a_key_that_is_written_back() {
    let mut world = World::new();
    let (orders, clara) = (Ref::new(RefKind::OrderKey, "0c1a", "Clara, laptop"), world.who("clara"));
    world.systems.door(&shell(1), orders.clone(), None, "clara signs orders");
    world.ws.access.hold(&shell(1), orders.clone(), &clara);
    world.systems.writes_back(&shell(1), "deploy", ssh("SHA256:clara"), "clara key");
    let job = world.remove("clara").unwrap().unwrap();
    world.until_taken(&shell(1), RefKind::OrderKey);
    let owner = Words::new("azworkspace-orders-only-owner").arg("host", "x");
    let mut taken = Taken::default();
    taken.stuck_with([orders.clone()], Off::unreachable(owner.clone()));
    world.ws.finish_access(&job, Came::Take { place: shell(1), result: Ok(taken) }, world.now);
    world.settle();
    assert!(matches!(world.way(&job, &shell(1), "0c1a").state, State::Held { why, next: Next::At(_), .. } if why == owner));
    let State::Held { why, next, back, .. } = world.way(&job, &shell(1), "SHA256:clara").state else { panic!("{:?}", world.job(&job)) };
    assert_eq!((why.key.as_str(), back.len()), ("azworkspace-access-hand-wrote-back", 1));
    assert!(matches!(next, Next::At(at) if at > world.now), "it goes on by itself");
    for item in [orders, ssh("SHA256:clara")] {
        assert!(world.answer(&job, &[WayIn::new(&shell(1), item)], Word::Stays).is_err());
    }
    world.wait();
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara signs orders") && world.systems.opens(&shell(1), "clara key"));
    assert_eq!(world.access(&job), Access::Open);
}

/// Somebody may end all programs of the account, and with them the one that writes. That counts for one order.
#[test]
fn a_key_that_is_written_back_is_tried_again_and_a_person_may_end_the_whole_account() {
    let mut world = World::new();
    world.systems.program(&shell(1), "deploy", "site.service");
    world.systems.writes_back(&shell(1), "deploy", ssh("SHA256:clara"), "clara key");
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    world.wait();
    world.settle();
    let way = world.way(&job, &shell(1), "SHA256:clara");
    assert!(way.tries >= 2 && matches!(way.state, State::Held { .. }), "no success: {way:?}");
    assert_eq!(world.systems.programs(&shell(1), "deploy"), ["site.service"], "nothing ends without a word");
    let now = world.now;
    world.ws.access.end_programs(&job, &shell(1), "anna", now).unwrap();
    let (_, take) = world.until_taken(&shell(1), RefKind::SshKey);
    assert_eq!((take.items.len(), take.accounts.as_slice()), (1, ["deploy".to_string()].as_slice()));
    let came = Came::Take { place: shell(1), result: world.systems.take(&take) };
    world.ws.finish_access(&job, came, world.now);
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara key") && world.job(&job).decided.is_empty());
    assert_eq!(world.access(&job), Access::Out);
    assert!(world.ws.access.end_programs(&job, &shell(1), "anna", now).is_err(), "there is no such key any more");
}

/// Each way in is put back once after everything was taken away and before the last reading: by a program, by a backup, by somebody at the server. The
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
        world.until_the_last_reading(&job);
        assert_eq!(world.still_in("clara"), [], "{place:?}: everything was taken away");
        world.systems.bring_back(&place, old);
        while world.logged(Act::CameBack).is_empty() {
            assert!(world.round() > 0, "{place:?}: nobody saw it");
        }
        assert_eq!(world.open_places(), [place.clone()], "it is open where it came back");
        let back = world.logged(Act::CameBack)[0].clone();
        assert_eq!(back.place, Some(place.clone()));
        if place == shell(1) {
            assert_eq!(back.items.iter().map(|item| item.kind).collect::<BTreeSet<_>>(), [RefKind::SshKey, RefKind::OrderKey].into());
        }
        world.settle();
        if place == Place::Mesh {
            // another machine may have the name now: it is asked about
            assert_eq!((world.still_in("clara"), world.access(&job)), (vec![Place::Mesh], Access::Open));
            let asked = world.asked(&job);
            world.answer(&job, &asked, Word::Goes).unwrap();
            world.settle();
        }
        assert_eq!(world.still_in("clara"), [], "{place:?}: it goes again by itself");
        assert!(!world.systems.opens(&shell(1), "clara signs orders"));
        assert_eq!((world.access(&job), world.logged(Act::Out).len()), (Access::Out, 1), "{place:?}: the person is out once");
        assert_eq!(world.still_in("ben").len(), 7, "{place:?}: nothing of Ben was touched");
    }
}

/// A program that writes the key back each minute does not keep the workers busy, and the removal is not over by it.
#[test]
fn a_key_that_comes_back_each_time_is_taken_away_with_growing_waits() {
    let mut world = World::new();
    let job = world.remove("clara").unwrap().unwrap();
    for _ in 0..6 {
        world.until_the_last_reading(&job);
        world.systems.door(&shell(1), ssh("SHA256:clara"), None, "clara key");
        while world.job(&job).way(&shell(1), &ssh("SHA256:clara")).is_none() {
            assert!(world.round() > 0, "nobody saw it");
        }
        assert_eq!(world.access(&job), Access::Open);
    }
    assert!(world.now >= NOW + 60 + 300 + 900 + 3_600, "{}", world.now - NOW);
}

#[test]
fn a_place_that_cannot_be_read_at_the_end_counts_as_open() {
    let mut world = World::new();
    let job = world.remove("clara").unwrap().unwrap();
    world.until_the_last_reading(&job);
    world.systems.switch(&site(), false);
    world.settle();
    let unread = |world: &World| world.job(&job).unread().map(|(place, _)| place.clone()).collect::<Vec<_>>();
    assert_eq!((unread(&world), world.access(&job)), (vec![site()], Access::Open));
    assert_eq!(world.ws.address_held(&world.mail_of("clara")).map(|why| why.key), Some("azworkspace-access-address-kept".to_string()));
    // a server that has older settings than the others, and one that cannot say who is signed in
    world.systems.switch(&site(), true);
    world.systems.behind(&site(), "web2", true);
    world.ws.access.again(&job);
    world.settle();
    assert_eq!(unread(&world), [site()]);
    world.systems.behind(&site(), "web2", false);
    world.systems.hide_sessions(&shell(2), true);
    world.ws.access.again(&job);
    world.settle();
    assert_eq!((unread(&world), world.access(&job)), (vec![shell(2)], Access::Open));
    world.systems.hide_sessions(&shell(2), false);
    world.ws.access.again(&job);
    world.settle();
    assert_eq!(world.access(&job), Access::Out);
}

/// Somebody says of a second key that it was Clara's, while the places are read. The reading began before that key was known: it proves nothing.
#[test]
fn a_reading_counts_only_when_it_began_after_the_last_thing_was_taken_away() {
    let mut world = World::new();
    let clara = world.who("clara");
    let job = world.remove("clara").unwrap().unwrap();
    world.until_the_last_reading(&job);
    let mut late: Vec<(Id, Came)> = Vec::new();
    loop {
        let started = world.start();
        if started.is_empty() {
            break;
        }
        for start in &started {
            // every place has answered, and nobody took the answers in
            late.push((start.job.clone(), world.ask(start)));
        }
    }
    world.systems.door(&shell(1), ssh("SHA256:second"), None, "clara second key");
    world.ws.access.assign(&shell(1), ssh("SHA256:second"), &clara, "", "", world.now).unwrap();
    for (job, came) in late {
        world.ws.finish_access(&job, came, world.now);
    }
    assert_ne!(world.access(&job), Access::Out);
    assert!(world.systems.opens(&shell(1), "clara second key"));
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara second key"));
    assert_eq!((world.access(&job), world.logged(Act::Out).len()), (Access::Out, 1));
}

/// Clara ran the servers, and made an app password on Ben's mailbox after the mail server was read. Only the last reading of all places can show it.
#[test]
fn what_was_made_after_a_place_was_read_is_found_before_anybody_says_that_she_is_out() {
    let mut world = World::new();
    let (clara, ben) = (world.who("clara"), world.mail_of("ben"));
    world.ws.set_role(&clara, Role::Admin).unwrap();
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    let asked = world.asked(&job);
    assert_eq!(asked.iter().map(|way| way.item.id.clone()).collect::<Vec<_>>(), [format!("ben/1/{MADE}")]);
    world.answer(&job, &asked, Word::Stays).unwrap();
    assert_eq!(world.access(&job), Access::LastReading);
    let late = Ref::new(RefKind::AppPassword, "ben/2/2027-01-15T07:59:59Z", "Backup");
    world.systems.door(&mail(), late.clone(), Some(&ben), "clara reads ben");
    world.settle();
    assert_eq!((world.asked(&job), world.access(&job)), (vec![WayIn::new(&mail(), late.clone())], Access::Open));
    world.answer(&job, &[WayIn::new(&mail(), late)], Word::Goes).unwrap();
    world.settle();
    assert!(!world.systems.opens(&mail(), "clara reads ben") && world.systems.opens(&mail(), "ben app password"));
    assert_eq!(world.access(&job), Access::Out);
}

/// The answer "It stays" is for one thing. Another one with the same number is another question, and an answer of somebody who leaves counts no more.
#[test]
fn an_answer_counts_for_one_thing_and_as_long_as_the_one_who_gave_it_is_here() {
    let mut world = World::new();
    let (clara, ben, domain) = (world.who("clara"), world.who("ben"), world.mail_of("dora"));
    for person in [&clara, &ben] {
        world.ws.set_role(person, Role::Admin).unwrap();
    }
    let of_dora = |made: &str| Ref::new(RefKind::AppPassword, format!("dora/4/{made}"), "Backup");
    world.systems.door(&mail(), of_dora(MADE), Some(&domain), "backup of dora");
    world.systems.switch(&shell(2), false);
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    let asked = world.asked(&job);
    assert!(asked.contains(&WayIn::new(&mail(), of_dora(MADE))), "{asked:?}");
    world.ws.access.answer(&job, &asked, Word::Stays, &ben, world.now).unwrap();
    // the same number, made on another day
    world.systems.close(&mail(), &of_dora(MADE));
    world.systems.door(&mail(), of_dora("2027-01-20T00:00:00Z"), Some(&domain), "another backup of dora");
    world.ws.access.again(&job);
    world.settle();
    assert_eq!(world.asked(&job), [WayIn::new(&mail(), of_dora("2027-01-20T00:00:00Z"))]);
    let new = world.asked(&job);
    world.answer(&job, &new, Word::Stays).unwrap();
    assert_eq!(world.asked(&job), []);
    // Ben said that the app password on his mailbox stays, and now he leaves
    world.remove("ben").unwrap();
    let again: Vec<String> = world.asked(&job).into_iter().map(|way| way.item.id).collect();
    assert_eq!(again, [format!("ben/1/{MADE}")], "what Anna said still counts");
}

/// Two keys of Clara's go in one order that names both. A key that somebody added a moment ago is not touched by it.
#[test]
fn all_keys_of_one_person_at_one_server_go_in_one_order_and_nothing_beside_them() {
    let mut world = World::new();
    let clara = world.who("clara");
    world.systems.door(&shell(1), ssh("SHA256:clara-2"), None, "clara key");
    world.ws.access.assign(&shell(1), ssh("SHA256:clara-2"), &clara, "Desktop", "", NOW).unwrap();
    let job = world.remove("clara").unwrap().unwrap();
    let (_, take) = world.until_taken(&shell(1), RefKind::SshKey);
    assert_eq!(take.items.iter().map(|item| item.id.as_str()).collect::<BTreeSet<_>>(), ["SHA256:clara", "SHA256:clara-2"].into());
    world.systems.door(&shell(1), ssh("SHA256:emil"), None, "emil key");
    let came = Came::Take { place: shell(1), result: world.systems.take(&take) };
    world.ws.finish_access(&job, came, world.now);
    world.settle();
    assert!(!world.systems.opens(&shell(1), "clara key") && world.systems.opens(&shell(1), "emil key"));
    assert_eq!(world.asked(&job), [WayIn::new(&shell(1), ssh("SHA256:emil"))], "nobody said whose the new one is");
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
    let stays: Vec<WayIn> = world.asked(&job);
    world.answer(&job, &stays, Word::Stays).unwrap();
    world.settle();
    let password = world.way(&job, &shell(1), "");
    assert!(matches!(password.state, State::Held { next: Next::Rests, .. }) && password.closes == ClosedBy::APerson, "{password:?}");
    assert_eq!(world.access(&job), Access::Open);
    assert_eq!(world.answer(&job, &[password.way], Word::Stays).unwrap_err().key, "azworkspace-access-not-by-hand");
    world.systems.set(&shell(1), None, None, false);
    // it is looked at once a day, or when somebody asks
    world.now += DAY;
    world.settle();
    assert_eq!(world.access(&job), Access::Out);
}

/// Whoever has a key of the mail server reads its administrator's password. So it is made new first, and once more when her last key there is gone. A
/// third one, made by somebody else, is not hers.
#[test]
fn the_password_of_the_mail_server_is_made_new_first_and_again_after_the_last_key() {
    let mut world = World::new();
    let clara = world.who("clara");
    world.ws.set_role(&clara, Role::Admin).unwrap();
    let (admin, server) = (Place::MailAdmin { server: "srv-mail".into() }, Place::Shell { server: "srv-mail".into() });
    world.places.list.extend([admin.clone(), server.clone()]);
    world.systems.door(&admin, Ref::new(RefKind::AdminPassword, "00000000000000aa", ""), None, "administrator password");
    world.systems.door(&server, ssh("SHA256:clara"), None, "clara key");
    world.ws.access.assign(&server, ssh("SHA256:clara"), &clara, "", "", NOW).unwrap();
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    let stays = world.asked(&job);
    world.answer(&job, &stays, Word::Stays).unwrap();
    world.settle();
    let calls = world.systems.calls();
    let at = |place: &Place| calls.iter().enumerate().filter(|(_, call)| **call == format!("take {}", place.label())).map(|(at, _)| at).collect::<Vec<_>>();
    let (made, keys, mailboxes) = (at(&admin), at(&server), at(&mail()));
    assert_eq!(made.len(), 2, "{calls:?}");
    assert!(made[0] < mailboxes[0] && made[0] < keys[0], "{calls:?}");
    assert!(made[1] > *keys.last().unwrap() && made[1] > *mailboxes.last().unwrap(), "{calls:?}");
    assert!(!world.systems.opens(&admin, "administrator password"));
    assert_eq!(world.access(&job), Access::Out);
}

/// The server ends every session of an account together with her key. What is open there afterwards is hers when the server says so, and else a question.
#[test]
fn a_session_that_is_open_after_the_key_is_gone_keeps_the_removal_open() {
    let mut world = World::new();
    world.systems.account(&shell(1), "deploy", AccountUse::Shared, &["SHA256:clara", "SHA256:ben"]);
    world.systems.session(&shell(1), "deploy", "session-1", SessionBy::Key("SHA256:clara".into()), "clara sits there");
    world.systems.session(&shell(1), "deploy", "session-2", SessionBy::Password, "somebody sits there");
    let job = world.remove("clara").unwrap().unwrap();
    world.until_the_last_reading(&job);
    assert!(!world.systems.opens(&shell(1), "clara sits there") && !world.systems.opens(&shell(1), "somebody sits there"), "nobody can say who is in a session");
    world.systems.session(&shell(1), "deploy", "session-3", SessionBy::Old(vec!["SHA256:clara".into()]), "from before the change");
    world.systems.session(&shell(1), "deploy", "session-4", SessionBy::NotKnown, "who is it");
    world.systems.session(&shell(1), "deploy", "session-5", SessionBy::Key("SHA256:ben".into()), "ben sits there");
    world.settle();
    assert!(!world.systems.opens(&shell(1), "from before the change"), "it goes by itself");
    let unknown = WayIn::new(&shell(1), Ref::new(RefKind::Session, "deploy/session-4", ""));
    assert_eq!(world.asked(&job).iter().map(|way| way.item.id.as_str()).collect::<Vec<_>>(), ["deploy/session-4"]);
    assert_eq!(world.access(&job), Access::Open);
    world.answer(&job, &[unknown], Word::Goes).unwrap();
    world.settle();
    assert!(!world.systems.opens(&shell(1), "who is it") && world.systems.opens(&shell(1), "ben sits there"));
    assert_eq!(world.access(&job), Access::Out);
}

/// Whoever could sign in to `deploy` could leave a service there that lets them in again. What runs there is asked about, and one answer is for all of it.
#[test]
fn what_runs_in_an_account_that_she_used_is_one_question() {
    let mut world = World::new();
    for program in ["site.service", "tunnel.service"] {
        world.systems.program(&shell(1), "deploy", program);
    }
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    let asked = world.asked(&job);
    assert_eq!(asked.iter().map(|way| way.item.id.as_str()).collect::<Vec<_>>(), ["deploy/unit/site.service", "deploy/unit/tunnel.service"]);
    world.answer(&job, &asked[..1], Word::Goes).unwrap();
    assert_eq!(world.asked(&job), []);
    world.settle();
    assert_eq!(world.systems.programs(&shell(1), "deploy"), [""; 0]);
    assert_eq!(world.access(&job), Access::Out);
    assert_eq!(world.ws.access.may_start().len(), 1, "they can start again");
}

/// The successor reads the mailbox while another server is off. Nobody locks it a second time, and what the successor made in it is not Clara's.
#[test]
fn the_successor_works_in_a_kept_mailbox_while_the_removal_runs_on() {
    let mut world = World::new();
    world.systems.switch(&shell(2), false);
    let job = world.remove("clara").unwrap().unwrap();
    world.settle();
    let clara = world.mail_of("clara");
    let mark = world.ws.access.mark("srv-mail", &clara).unwrap().to_string();
    world.systems.door(&mail(), Ref::new(RefKind::Mailbox, clara.as_str(), mark), Some(&clara), "password of the successor");
    world.ws.access.handed_over(&clara, "anna", world.now);
    world.systems.door(&mail(), Ref::new(RefKind::AppPassword, "clara/1/2027-01-16T08:00:00Z", "tablet"), Some(&clara), "successor app password");
    for _ in 0..30 {
        world.now += 3_600;
        world.settle();
    }
    let works = |world: &World| world.systems.opens(&mail(), "password of the successor") && world.systems.opens(&mail(), "successor app password");
    assert!(works(&world));
    world.systems.switch(&shell(2), true);
    world.ws.access.again(&job);
    world.settle();
    assert!(works(&world) && world.access(&job) == Access::Out);
    let locks = world.systems.calls().iter().filter(|call| **call == format!("take {}", mail().label())).count();
    assert_eq!(locks, 1);
}

#[test]
fn a_new_password_closes_the_mailbox_on_a_lost_device() {
    let mut world = World::new();
    let anna = world.who("anna");
    let job = world.lose("clara", "Fridge").unwrap().unwrap();
    let step = world.job(&job).steps[0].clone();
    assert_eq!(world.access(&job), Access::Open, "whoever has the device reads the mail until then");
    assert!(world.ws.access.confirm(&job, step.id, &anna, world.now).is_err());
    world.ws.access.sign_ins_ended(&world.mail_of("ben"), &anna, world.now);
    assert!(!world.job(&job).is_done());
    world.ws.access.sign_ins_ended(&world.mail_of("clara"), &anna, world.now);
    assert!(world.job(&job).is_done());
}
