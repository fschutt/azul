use super::*;
use crate::{
    mail_setup::mail_setup_test::{files, spec, Server, FILE},
    mail_setup_fake::{Newer, SampleMail, OLD},
    server_orders::program::{Program, Runs},
    timing::CountingPace,
};

const NEW: Version = Version { major: 1, minor: 4, patch: 0 };

type Marks = Vec<(UpStep, Mark)>;

fn upgrade(server: &Server, pace: &CountingPace) -> (Result<Finish, Not>, Marks) {
    let mut marks = Vec::new();
    let result = MailServer { orders: server, http: &files(|_| Some(FILE)), spec: &spec() }.upgrade(NEW, pace, &mut |step, mark| marks.push((step, mark)));
    (result, marks)
}

fn keys(words: &[Words]) -> Vec<&str> {
    words.iter().map(|words| words.key.as_str()).collect()
}

fn failed() -> Mark {
    Mark::Failed(Words::new("azworkspace-upgrade-step-worse"))
}

#[test]
fn an_upgrade_is_begun_once_and_watched_until_it_ended() {
    let server = Server::new(SampleMail::running(OLD, "example.org"));
    let (result, marks) = upgrade(&server, &CountingPace::at(1000));
    let finish = result.unwrap();
    assert_eq!(finish, Finish::Upgraded { to: NEW, copy: "/var/lib/azlin-root/mail/1.2.4-1800000000".to_string() });
    assert_eq!(keys(&finish.lines()), ["azworkspace-upgrade-done", "azworkspace-upgrade-backup-kept"]);
    let expected: Marks = WELL.iter().flat_map(|step| [(*step, Mark::Running), (*step, Mark::Done)]).collect();
    assert_eq!(marks, expected);
    let changing: Vec<&str> = server.mail.orders().iter().filter(|order| !matches!(order, Order::Look { .. } | Order::LookAtMachine)).map(Order::word).collect();
    assert_eq!(changing, ["mail-bring", "mail-upgrade"]);
    server.mail.change(|stand| assert_eq!(stand.program, Program::Is(NEW)));
}

#[test]
fn a_new_version_that_is_worse_makes_room_for_the_old_one() {
    let server = Server::new(SampleMail::running(OLD, "example.org"));
    let why = [Trouble::DoesNotStart, Trouble::PortClosed(993), Trouble::DomainGone("example.org".into()), Trouble::KeyGone("v1".into())];
    server.mail.turns_out(Newer::Worse(why.into()));
    let (result, marks) = upgrade(&server, &CountingPace::at(1000));
    let finish = result.unwrap();
    assert_eq!(keys(&finish.lines()), ["azworkspace-upgrade-rolled-back", "azworkspace-upgrade-kept-data"]);
    assert_eq!(
        keys(&finish.why()),
        ["azworkspace-upgrade-trouble-start", "azworkspace-upgrade-differs-port", "azworkspace-upgrade-differs-domain", "azworkspace-upgrade-differs-key"]
    );
    assert!(finish.worse().is_empty());
    assert_eq!(marks[marks.len() - 3..], [(UpStep::Tests, failed()), (UpStep::GoesBack, Mark::Running), (UpStep::GoesBack, Mark::Done)]);
    server.mail.change(|stand| assert_eq!(stand.program, Program::Is(OLD)));
}

#[test]
fn an_upgrade_that_did_not_begin_changed_nothing() {
    let server = Server::new(SampleMail::running(NEW, "example.org"));
    let (result, marks) = upgrade(&server, &CountingPace::at(1000));
    let Err(Not::Begun(words)) = result else { panic!("{result:?}") };
    assert_eq!((words.key.as_str(), words.get("reason")), ("azworkspace-orders-refused", Some("NotNewer")));
    assert_eq!(marks, [(UpStep::Fetch, Mark::Running), (UpStep::Fetch, Mark::Failed(words))]);
}

/// Breaks the connection when an upgrade runs.
struct Breaks(Server);

impl crate::mail_setup::MailOrders for Breaks {
    fn mail(&self, order: Order, file: &[u8]) -> Outcome<Done> {
        let is_begun = matches!(order, Order::Upgrade { .. });
        let done = self.0.mail(order, file);
        if is_begun {
            self.0.mail.refuse(Some(Words::new("azworkspace-ssh-timeout")));
        }
        done
    }

    fn around(&self) -> Outcome<crate::server_orders::Around> {
        self.0.around()
    }

    fn open(&self, ports: &BTreeSet<crate::server_orders::Port>) -> Outcome<crate::server_orders::Opened> {
        self.0.open(ports)
    }
}

#[test]
fn a_connection_that_is_lost_ends_the_watching_and_not_the_upgrade() {
    let server = Breaks(Server::new(SampleMail::running(OLD, "example.org")));
    let pace = CountingPace::at(1000);
    let (files, spec) = (files(|_| Some(FILE)), spec());
    let mail = MailServer { orders: &server, http: &files, spec: &spec };
    assert_eq!(mail.upgrade(NEW, &pace, &mut |_, _| {}), Err(Not::Watched(Words::new("azworkspace-ssh-timeout"))));
    assert!((600..700).contains(&pace.slept()), "{}", pace.slept());

    // the next look finds it
    server.0.mail.refuse(None);
    assert_eq!(Last::of(&mail.look().unwrap()), Last::Works);
    let mut marks = Vec::new();
    assert!(mail.watch_upgrade(&pace, &mut |step, mark| marks.push((step, mark))).is_ok());
    // what was done before the first look counts as done
    assert_eq!(marks.first(), Some(&(UpStep::Copies, Mark::Done)));
}

#[test]
fn a_step_that_is_tried_again_says_why() {
    let server = Server::new(SampleMail::running(OLD, "example.org"));
    server.mail.change(|stand| {
        stand.runs = Seen::Known(Runs::No);
        stand.upgrade = Upgrade::Works { from: OLD, to: NEW, step: Step::Copies, trouble: BTreeSet::from([Trouble::NoCopy]) };
    });
    let mut marks: Marks = Vec::new();
    let mail = MailServer { orders: &server, http: &files(|_| None), spec: &spec() };
    assert!(mail.watch_upgrade(&CountingPace::at(1000), &mut |step, mark| marks.push((step, mark))).is_ok());
    assert_eq!(marks[..2], [(UpStep::Copies, Mark::Again(Words::new("azworkspace-upgrade-trouble-copy"))), (UpStep::Copies, Mark::Done)]);
}
