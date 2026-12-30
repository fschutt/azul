//! The window with systems that check who signs in: a change is asked about, written, carried out.

use azul_storage::testing::TempDir;
use azworkspace_core::{
    access::{Cause, RefKind, Work},
    admin_model::{self, Lock, Mailbox, Role, TakesOrders},
    groups::day_of,
    groups_ops::sample_with_groups,
    limits::Limits,
    server_orders::{Known, Number, ServerId},
};

use super::*;
use crate::{
    ws::Services,
    ws_actions,
    ws_groups::PeopleAct,
    ws_orders::{Met, Whose},
};

const NOW: u64 = 1_800_000_000;

struct Window {
    ws: Ws,
    dir: TempDir,
    world: Arc<FakeSystems>,
    /// The jobs in the order they ran.
    ran: Vec<&'static str>,
}

fn shell() -> Place {
    Place::Shell { server: "srv-x".into() }
}

fn ben_key() -> Ref {
    Ref::new(RefKind::SshKey, "SHA256:ben", "")
}

impl Window {
    fn new(name: &str) -> Window {
        let dir = TempDir::new(name);
        let mut workspace = sample_with_groups();
        let mut server = workspace.servers[0].clone();
        server.id = "srv-x".into();
        workspace.servers = vec![server];
        for domain in &mut workspace.domains {
            domain.mail_server = None;
        }
        workspace.onboarding.server = None;
        workspace.servers[0].roles.clear();
        let mut ws = Ws::with(dir.path().into(), workspace, Limits::default(), Services::sample(), None);
        ws.groups_ui.today = Some(day_of(NOW));
        ws.access_ui.now = Some(NOW);
        let world = Arc::new(FakeSystems::new());
        world.door(&shell(), ben_key(), None, "ben key");
        ws.access_ui.stand_in = Some(world.clone());
        let mut window = Window { ws, dir, world, ran: Vec::new() };
        let ben = window.who("ben");
        window.ws.workspace.set_role(&ben, Role::Admin).expect("an admin");
        window.ws.workspace.access.assign(&shell(), ben_key(), &ben, "Laptop", "", NOW).expect("assigned");
        window
    }

    fn who(&self, local: &str) -> String {
        self.ws.workspace.people.iter().find(|p| p.mail.as_ref().is_some_and(|mail| mail.local_part == local)).map(|p| p.id.clone()).expect("a person")
    }

    /// Presses a button and does what the workers would, as the window does it: one write at a time.
    fn press(&mut self, act: Act) {
        let effects = ws_actions::reduce(&mut self.ws, act);
        let mut queue: Vec<WsJob> = Vec::new();
        let save = effects.contains(&Effect::Save);
        queue.extend(effects.into_iter().filter_map(|e| if let Effect::Job(job) = e { Some(*job) } else { None }));
        if save {
            queue.extend(self.ws.take_save());
        }
        while !queue.is_empty() {
            let job = queue.remove(0);
            match &job {
                WsJob::Save { .. } => self.ran.push("write"),
                WsJob::Access(job) => self.ran.push(match **job {
                    Job::Look { .. } => "look",
                    Job::Step { .. } => "step",
                    Job::StartAgain { .. } => "start",
                    Job::Log { .. } => "log",
                    Job::ReadLog { .. } => "read",
                }),
                _ => {}
            }
            let mut heard = Vec::new();
            let last = ws_jobs::run_with(job, &Limits::default(), &mut |a| heard.push(a));
            for answer in heard.into_iter().chain([last]) {
                let next = ws_jobs::apply(&mut self.ws, answer);
                queue.extend(next.jobs);
                if next.save {
                    queue.extend(self.ws.take_save());
                }
            }
        }
        self.ws.running = 0;
    }
}

/// Without it the next order would be one that the server has seen already.
#[test]
fn the_number_that_a_server_counts_from_is_kept_and_written() {
    let mut w = Window::new("access-number");
    let server = &w.ws.workspace.servers[0];
    let of = Whose { server: server.id.clone(), host: server.host.clone(), port: server.port, was: server.orders };
    let orders = |last| TakesOrders::Yes { known: Known { server: ServerId([5; 32]), last: Number::new(last), changed: Number::NONE }, lock: Lock::Open, opens: azworkspace_core::admin_model::KeyOpens::Shell };
    let told = |last| Told { of: of.clone(), orders: orders(last), met: Met::Not };
    let next = apply(&mut w.ws, Answer::Heard(vec![told(8), told(7)]));
    assert!(next.save);
    assert_eq!(w.ws.workspace.servers[0].orders, orders(8));
    // the address is another one now, so it is another machine
    w.ws.workspace.servers[0].host = "203.0.113.99".to_string();
    let _next = apply(&mut w.ws, Answer::Heard(vec![told(9)]));
    assert_eq!(w.ws.workspace.servers[0].orders, orders(8));
}

#[test]
fn a_role_that_takes_a_key_away_is_asked_about_and_nothing_happens_before() {
    let mut w = Window::new("access-role");
    let ben = w.who("ben");
    w.press(Act::People(PeopleAct::OpenPerson(ben.clone())));
    w.press(Act::People(PeopleAct::AskRole { person: ben.clone(), role: Role::Member }));
    w.press(Act::People(PeopleAct::ConfirmRole));
    assert_eq!(w.ws.sheet, Sheet::Groups(GroupSheet::Change));
    assert_eq!(w.ws.workspace.person(&ben).map(|p| p.role), Some(Role::Admin), "not yet");
    assert!(w.world.opens(&shell(), "ben key"));
    w.press(Act::Access(AccessAct::GoOn));
    assert_eq!(w.ws.workspace.person(&ben).map(|p| p.role), Some(Role::Member));
    assert!(!w.world.opens(&shell(), "ben key"));
    assert_eq!(w.ws.workspace.access.jobs[0].cause, Cause::Changed);
    assert!(!w.ws.access_ui.confirmed, "the next change is asked about again");
}

#[test]
fn a_question_that_is_left_changes_nothing_and_does_not_come_back_with_another_button() {
    let mut w = Window::new("access-cancel");
    let ben = w.who("ben");
    w.press(Act::People(PeopleAct::OpenPerson(ben.clone())));
    w.press(Act::People(PeopleAct::AskRole { person: ben.clone(), role: Role::Member }));
    w.press(Act::People(PeopleAct::ConfirmRole));
    w.press(Act::CloseSheet);
    assert_eq!(w.ws.workspace.person(&ben).map(|p| p.role), Some(Role::Admin));
    assert!(w.world.opens(&shell(), "ben key") && w.ws.workspace.access.jobs.is_empty());
}

#[test]
fn a_change_that_takes_nothing_away_is_made_at_once() {
    let mut w = Window::new("access-harmless");
    let docs = w.ws.workspace.groups.groups.iter().find(|g| g.name == "Docs team").expect("a group").id.clone();
    let ben = w.who("ben");
    w.press(Act::People(PeopleAct::RemoveMember { group: docs.clone(), person: ben.clone() }));
    assert!(w.ws.workspace.groups.membership(&docs, &ben).is_none());
    assert!(w.ws.workspace.access.jobs.is_empty());
}

#[test]
fn a_place_for_a_group_ends_for_who_leaves_it() {
    let mut w = Window::new("access-place");
    let docs = w.ws.workspace.groups.groups.iter().find(|g| g.name == "Docs team").expect("a group").id.clone();
    let ben = w.who("ben");
    w.press(Act::People(PeopleAct::PlaceOfGroup { place: shell(), group: docs.clone(), on: true }));
    assert_eq!(w.ws.workspace.access.group_of(&shell()), Some(docs.as_str()), "Ben is in the team: nothing to ask");
    w.press(Act::People(PeopleAct::RemoveMember { group: docs, person: ben }));
    assert_eq!(w.ws.sheet, Sheet::Groups(GroupSheet::Change));
    w.press(Act::Access(AccessAct::GoOn));
    assert!(!w.world.opens(&shell(), "ben key"));
}

#[test]
fn the_decision_is_on_the_disk_before_the_first_step_runs() {
    let mut w = Window::new("access-disk");
    let (ben, anna) = (w.who("ben"), w.who("anna"));
    w.press(Act::Access(AccessAct::Successor(anna)));
    w.press(Act::Access(AccessAct::Remove(ben.clone())));
    let first = |what: &str| w.ran.iter().position(|r| *r == what).unwrap_or(usize::MAX);
    assert!(first("write") < first("step"), "{:?}", w.ran);
    let saved = admin_model::load(w.dir.path(), &Limits::default()).expect("the file").workspace;
    assert!(saved.person(&ben).is_none());
    assert!(saved.access.jobs[0].steps.iter().any(|s| matches!(&s.work, Work::Take { place, .. } if *place == shell()) && s.is_done()));
}

#[test]
fn when_the_disk_is_full_nothing_is_taken_away() {
    let mut w = Window::new("access-full");
    let ben = w.who("ben");
    // a file stands where the folder should be
    let blocked = w.dir.path().join("a-file");
    std::fs::write(&blocked, "x").expect("a file");
    w.ws.dir = blocked;
    let anna = w.who("anna");
    w.press(Act::Access(AccessAct::Successor(anna)));
    w.press(Act::Access(AccessAct::Remove(ben)));
    assert!(w.world.opens(&shell(), "ben key"));
    assert!(matches!(&w.ws.access_ui.last_save, LastSave::Failed { why, .. } if why.key == "azworkspace-model-save-failed"));
    // the timer writes first, and starts nothing while that fails
    for _ in 0..3 {
        w.press(Act::Access(AccessAct::Tick));
        assert!(w.world.opens(&shell(), "ben key") && !w.ran.contains(&"step"), "{:?}", w.ran);
    }
    // there is room again
    w.ws.dir = w.dir.path().into();
    w.press(Act::Access(AccessAct::Tick));
    assert!(!w.world.opens(&shell(), "ben key"));
}

#[test]
fn what_may_have_been_made_for_others_is_asked_and_never_assumed() {
    let mut w = Window::new("access-decide");
    w.ws.workspace.servers[0].roles.push(admin_model::ServerRole::Mail);
    let (ben, anna, clara) = (w.who("ben"), w.who("anna"), w.who("clara"));
    let mail = Place::Mail { server: "srv-x".into() };
    w.world.door(&mail, Ref::new(RefKind::AppPassword, "c/1", "scanner"), Some(&clara), "scanner");
    w.press(Act::Access(AccessAct::Look));
    w.press(Act::Access(AccessAct::Successor(anna)));
    w.press(Act::Access(AccessAct::Remove(ben.clone())));
    assert_eq!(w.ws.notice.as_ref().map(|n| n.key.as_str()), Some("azworkspace-access-foreign-decide"));
    assert!(w.ws.workspace.person(&ben).is_some());
    w.press(Act::Access(AccessAct::Choose { items: vec![Ref::new(RefKind::AppPassword, "c/1", "")], stay: true }));
    w.press(Act::Access(AccessAct::Remove(ben.clone())));
    assert!(w.ws.workspace.person(&ben).is_none() && w.world.opens(&mail, "scanner"));
}

#[test]
fn a_step_waits_for_the_newest_state_and_none_starts_after_a_sign_out() {
    let mut w = Window::new("access-newest");
    let (ben, anna) = (w.who("ben"), w.who("anna"));
    // a write of before is still on its way when Ben is removed
    assert!(w.ws.take_save().is_some());
    reduce(&mut w.ws, AccessAct::Successor(anna), &mut Vec::new());
    let mut out = Vec::new();
    reduce(&mut w.ws, AccessAct::Remove(ben), &mut out);
    assert!(out.contains(&Effect::Save) && w.ws.take_save().is_none());
    let next = ws_jobs::apply(&mut w.ws, ws_jobs::WsResult::Saved(Ok(())));
    assert!(next.save && next.jobs.is_empty(), "the older state says nothing about Ben");
    assert!(w.ws.take_save().is_some());
    let next = ws_jobs::apply(&mut w.ws, ws_jobs::WsResult::Saved(Ok(())));
    assert!(!next.save && next.jobs.iter().any(|j| matches!(j, WsJob::Access(_))), "now it is on the disk");
}

#[test]
fn a_mailbox_that_is_still_open_is_not_handed_over() {
    let mut w = Window::new("access-handover");
    w.ws.workspace.servers[0].roles.push(admin_model::ServerRole::Mail);
    let (ben, anna) = (w.who("ben"), w.who("anna"));
    for person in &mut w.ws.workspace.people {
        person.mail.as_mut().expect("mail").mailbox = Mailbox::Yes;
    }
    let mailbox = w.ws.workspace.person(&ben).and_then(admin_model::Person::address).expect("an address");
    w.world.door(&Place::Mail { server: "srv-x".into() }, Ref::new(RefKind::Mailbox, mailbox.as_str(), ""), Some(&mailbox), "ben password");
    w.world.switch(&Place::Mail { server: "srv-x".into() }, false);
    w.press(Act::Access(AccessAct::Successor(anna)));
    w.press(Act::Access(AccessAct::Remove(ben)));
    let mut out = Vec::new();
    reduce(&mut w.ws, AccessAct::NewPassword(mailbox), &mut out);
    assert_eq!(w.ws.notice.as_ref().map(|n| n.key.as_str()), Some("azworkspace-access-mailbox-open"));
    assert!(out.is_empty() && !w.ws.password_runs, "no new password is made: with one, Anna would read the mailbox");
}

/// Ben leaves, and with him everything ends that runs on the server for the account he signed in as.
#[test]
fn programs_that_stopped_with_an_account_start_again_with_a_button() {
    let mut w = Window::new("access-start-again");
    let (ben, anna) = (w.who("ben"), w.who("anna"));
    w.world.program(&shell(), "deploy", "site.service");
    w.press(Act::Access(AccessAct::Look));
    w.press(Act::Access(AccessAct::Successor(anna.clone())));
    let account = Ref::new(RefKind::ServerAccount, "deploy", "");
    w.press(Act::Access(AccessAct::EndsAt { place: shell(), account, ends: Ends::EverythingOf("deploy".to_string()) }));
    w.press(Act::Access(AccessAct::Remove(ben)));
    assert_eq!((w.world.programs(&shell(), "deploy"), w.world.opens(&shell(), "ben key")), (Vec::new(), false), "{:?}", w.ws.notice);
    let start = || Act::Access(AccessAct::StartAgain { server: "srv-x".to_string(), account: "deploy".to_string() });

    // the server is off: they can be started later
    w.world.switch(&shell(), false);
    w.press(start());
    assert_eq!(w.ws.notice.take().map(|n| n.key), Some("azworkspace-ssh-unreachable".to_string()));
    assert_eq!(w.ws.workspace.access.may_start().len(), 1);

    w.world.switch(&shell(), true);
    w.ran.clear();
    w.press(start());
    assert_eq!(w.world.programs(&shell(), "deploy"), ["site.service"]);
    assert_eq!((w.ran.as_slice(), w.ws.workspace.access.stopped.len()), (&["start", "write"][..], 0));
    // one of them can write the key back: the next tick looks at the server, also a moment after the last look
    assert_eq!(w.ws.access_ui.looked_at, 0);
    let answer = Answer::StartedAgain { server: "srv-x".to_string(), account: "deploy".to_string(), came: Ok(vec!["site.service".to_string()]) };
    let _next = apply(&mut w.ws, answer);
    assert_eq!(w.ws.notice.as_ref().map(|n| n.key.as_str()), Some("azworkspace-access-start-left"));
}

#[test]
fn a_sample_run_does_nothing_by_itself() {
    let w = Window::new("access-timer");
    assert!(!due(&w.ws, NOW + 10 * 86_400));
}

/// A mail server with much mail is upgraded for hours, and the window watches it. A removal that is not finished goes on beside it.
#[test]
fn what_is_due_does_not_wait_for_an_upgrade_that_is_watched() {
    let mut w = Window::new("access-beside-upgrade");
    w.ws.services.sample_dns = None;
    let is_due = |ws: &Ws| due(ws, NOW + 10 * 86_400);
    assert!(is_due(&w.ws));
    w.ws.running = 1;
    assert!(!is_due(&w.ws));
    w.ws.upgrade.step = crate::ws_upgrade::Step::Running;
    assert!(is_due(&w.ws));
    w.ws.running = 2;
    assert!(!is_due(&w.ws), "other work comes first");
}

/// The second try waited for an open keyring, which a save does not need: a change of the morning was not on the disk in the evening.
#[test]
fn a_failed_save_is_tried_again_without_the_keyring_and_beside_other_work() {
    let mut w = Window::new("access-again");
    w.ws.services.sample_dns = None;
    w.ws.services.gate = azul_storage::keyring::KeyringGate::closed();
    w.ws.running = 1;
    let next = saved(&mut w.ws, Err(Words::new("azworkspace-model-save-failed")), false);
    assert!(!next.save && !save_due(&w.ws, NOW) && save_due(&w.ws, NOW + WRITE_AGAIN_SECS));
    assert_eq!(w.ws.notice, None, "what the window says of something else stays");
    // it opens no keyring by itself: what was decided about access waits for the person
    w.ws.running = 0;
    let effects = ws_actions::reduce(&mut w.ws, Act::Access(AccessAct::Tick));
    assert_eq!(effects, [Effect::Save]);
    assert!(saved(&mut w.ws, Ok(()), false).jobs.is_empty());
    assert_eq!((w.ws.notice.clone(), w.ws.access_ui.last_save.clone()), (None, LastSave::Kept));
}

#[test]
fn a_clock_far_ahead_takes_nothing_away_until_somebody_says_the_date_is_right() {
    let mut w = Window::new("access-day");
    let emil = w.who("emil");
    let release = w.ws.workspace.groups.groups.iter().find(|g| g.name == "Release 2.0").expect("the project").id.clone();
    let end = w.ws.workspace.groups.membership(&release, &emil).and_then(|m| m.expires_on).expect("a last day");
    w.ws.workspace.access.bindings.push(azworkspace_core::access::model::Binding { place: shell(), group: release });
    let key = Ref::new(RefKind::SshKey, "SHA256:emil", "");
    w.world.door(&shell(), key.clone(), None, "emil key");
    w.ws.workspace.access.assign(&shell(), key, &emil, "Laptop", "", NOW).expect("assigned");
    w.ws.workspace.access.day = end - 1;
    w.ws.groups_ui.today = Some(end + 400);
    w.press(Act::Access(AccessAct::Tick));
    assert!(w.world.opens(&shell(), "emil key"), "the clock may be wrong");
    assert_eq!(w.ws.workspace.access.day, end - 1);
    assert!(asked_day(&w.ws).is_some_and(|jump| jump.people > 0));
    assert!(lines(&w.ws).iter().any(|line| line.id == "access:day"));
    // the clock is set right: the question is gone, and nothing was taken away
    w.ws.groups_ui.today = Some(end - 1);
    assert_eq!(asked_day(&w.ws), None);
    w.ws.groups_ui.today = Some(end + 400);
    w.press(Act::Access(AccessAct::DayIsRight));
    assert!(!w.world.opens(&shell(), "emil key"));
    assert_eq!((w.ws.workspace.access.day, asked_day(&w.ws)), (end + 400, None));
}
