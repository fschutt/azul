use std::{
    fs::Permissions,
    os::unix::fs::{MetadataExt as _, PermissionsExt as _},
    time::Duration,
};

use azlin_orders::{frame, testing::HOSTILE, Ended, Role};

use super::{
    fake::{archive, bed, name, own, send, Mode, World, PASSWD, VERSION},
    *,
};
use crate::{
    mail::program::{Certificate, Domain, KeyKind, Listener, PublicKey, Upgrade, Waiting},
    server::bed::Bed,
    No as RootNo, Order as RootOrder,
};

const UNIT: &str = "/etc/systemd/system/stalwart.service";
const CLI: &str = "/etc/stalwart/cli.env";
const PROGRAM: &str = "/opt/stalwart/1.4.0/stalwart";

pub type Own = Ended<crate::Done, RootNo>;

pub fn did(done: ProgramDone) -> Own {
    Ended::Done(crate::Done::Mail(Done::Program(done)))
}

pub fn no(no: ProgramNo) -> Own {
    Ended::No(RootNo::Mail(No::Program(no)))
}

fn lock_down(bed: &Bed) {
    assert!(matches!(bed.owned.own(RootOrder::LockDown { open: BTreeSet::new() }), Ended::Done(_)));
    let of = bed.owned.now();
    bed.owned.bed.later(Duration::from_secs(5));
    assert_eq!(bed.owned.frame(frame::Order::Keep { of }), Ended::Done(frame::Done::Kept));
}

fn set_up(bed: &Bed) -> Own {
    own(bed, Order::SetUp { version: VERSION, domain: name("example.org"), host: name("mail.example.org") })
}

fn stand(ended: Own) -> Stand {
    match ended {
        Ended::Done(crate::Done::Mail(Done::Program(ProgramDone::SetUp(stand) | ProgramDone::Looked(stand)))) => stand,
        other => panic!("{other:?}"),
    }
}

pub fn look(bed: &Bed) -> Stand {
    stand(own(bed, Order::Look { domain: name("example.org"), host: name("mail.example.org") }))
}

/// A server that is locked down and has the program.
fn ready(name: &str) -> (Bed, std::rc::Rc<World>) {
    let (bed, world) = bed(name);
    lock_down(&bed);
    assert_eq!(send(&bed, VERSION, &archive(b"program")), did(ProgramDone::Brought));
    (bed, world)
}

/// One that has a mail server too.
pub fn whole(name: &str) -> (Bed, std::rc::Rc<World>) {
    let (bed, world) = ready(name);
    assert_eq!(stand(set_up(&bed)).differs, vec![]);
    (bed, world)
}

#[test]
fn the_program_lies_beside_and_does_not_run() {
    let (bed, world) = bed("mail-bring");
    assert_eq!(send(&bed, VERSION, &archive(b"program")), did(ProgramDone::Brought));
    assert_eq!(bed.owned.bed.text(PROGRAM), "program");
    let about = fs::metadata(bed.owned.bed.at(PROGRAM)).unwrap();
    assert_eq!((about.mode() & 0o7777, about.uid()), (0o755, azlin_orders::server::kernel::user()));
    let stand = look(&bed);
    assert_eq!((stand.program, stand.brought, stand.runs), (Program::None, Seen::Known(BTreeSet::from([VERSION])), Seen::Known(Runs::No)));
    assert_eq!(world.called("systemctl restart"), 0);
}

#[test]
fn a_program_that_is_not_what_the_order_says_goes_again() {
    let (bed, world) = bed("mail-bring-other");
    assert_eq!(send(&bed, VERSION, b"no archive"), no(ProgramNo::Archive));
    *world.says.borrow_mut() = "1.3.2\n".to_string();
    assert_eq!(send(&bed, VERSION, &archive(b"old")), no(ProgramNo::OtherVersion));
    world.fails.borrow_mut().insert("/");
    assert_eq!(send(&bed, VERSION, &archive(b"for another processor")), no(ProgramNo::DoesNotStart));
    assert_eq!(fs::read_dir(bed.owned.bed.at("/opt/stalwart/1.4.0")).unwrap().count(), 0, "nothing is left");
    assert_eq!(set_up(&bed), no(ProgramNo::NotBrought));
}

/// Somebody who can write in the folder could put another program in the place of the one that was looked at.
#[test]
fn a_folder_that_others_can_write_in_is_not_used() {
    let (bed, _) = bed("mail-bring-folder");
    let folder = bed.owned.bed.at("/opt");
    fs::create_dir_all(&folder).unwrap();
    fs::set_permissions(&folder, Permissions::from_mode(0o777)).unwrap();
    assert_eq!(send(&bed, VERSION, &archive(b"program")), no(ProgramNo::NotWritten));
}

/// The owner of the server closed `/opt`. The folder stays as it is, and the person hears why the mail server cannot run there.
#[test]
fn the_mode_of_opt_is_a_choice_of_the_owner() {
    let (bed, _) = bed("mail-bring-closed");
    let folder = bed.owned.bed.at("/opt");
    fs::create_dir_all(&folder).unwrap();
    for (mode, ended) in [(0o750, no(ProgramNo::FolderClosed)), (0o711, did(ProgramDone::Brought))] {
        fs::set_permissions(&folder, Permissions::from_mode(mode)).unwrap();
        assert_eq!(send(&bed, VERSION, &archive(b"program")), ended);
        assert_eq!(fs::metadata(&folder).unwrap().mode() & 0o7777, mode, "nobody opens it");
    }
}

#[test]
fn a_new_mail_server_gets_everything_and_the_second_order_changes_nothing() {
    let (bed, world) = ready("mail-set-up");
    let found = stand(set_up(&bed));
    assert_eq!(
        found,
        Stand {
            program: Program::Is(VERSION),
            brought: Seen::Known(BTreeSet::from([VERSION])),
            runs: Seen::Known(Runs::Yes),
            answers: Answers::Yes,
            ports: Seen::Known(PORTS.into_iter().collect()),
            differs: vec![],
            used: Seen::Known(25),
            certificate: Seen::Known(Certificate::Own),
            domains: Seen::Known(vec![Domain {
                name: "example.org".into(),
                keys: vec![PublicKey { selector: "v1-rsa".into(), kind: KeyKind::Rsa, key: "QUJD".to_string() }],
            }]),
            upgrade: Upgrade::None,
            old_data: Seen::Known(0),
        }
    );
    assert_eq!(world.mode.get(), Mode::Service);
    // the pages of its administration are off before it runs as a service, so it never fetches them
    assert_eq!(world.kept.borrow()["x:Application"]["w"]["enable"], false);
    assert_eq!(world.kept.borrow()["x:SystemSettings"]["singleton"]["defaultHostname"], "mail.example.org");
    assert_eq!(world.kept.borrow()["x:Http"]["singleton"]["allowedEndpoints"]["else"], "404");
    assert!(world.enabled.get());

    let (password, changes, starts) = (bed.owned.bed.text(CLI), world.changes.borrow().len(), world.called("systemctl restart"));
    assert_eq!(stand(set_up(&bed)), found);
    assert_eq!((bed.owned.bed.text(CLI), world.changes.borrow().len(), world.called("systemctl restart")), (password, changes, starts));
}

/// The mail and the settings of a mail server that is there stay as they are, and only what is missing comes back.
#[test]
fn a_part_that_is_missing_comes_back_without_the_first_start() {
    let (bed, world) = whole("mail-set-up-part");
    let recoveries = || world.called("systemctl stop stalwart-recovery.service");
    let before = recoveries();
    world.kept.borrow_mut().get_mut("x:NetworkListener").unwrap().retain(|_, one| one["name"] != "imaps");
    world.kept.borrow_mut().get_mut("x:Application").unwrap().get_mut("w").unwrap()["enable"] = true.into();
    let pages = Difference { part: Part::Pages, is: Is::Different };
    assert_eq!(look(&bed).differs, [pages, Difference { part: Part::Listener(Listener::Imaps), is: Is::Missing }]);
    let found = stand(set_up(&bed));
    assert_eq!((found.differs, found.ports), (vec![], Seen::Known(PORTS.into_iter().collect())));
    assert_eq!(recoveries(), before, "it ran, so it was asked as it ran");
    assert_eq!(world.kept.borrow()["x:Application"]["w"]["enable"], false, "a mail server of an earlier version of the app fetches them");
}

/// A mail server without settings lets everybody at its administration when it starts as a service, also with the machine.
#[test]
fn it_does_not_run_before_it_has_settings() {
    let (bed, world) = ready("mail-set-up-early");
    world.refuses.set(Some("x:Domain"));
    assert!(matches!(set_up(&bed), Ended::Stopped { .. }));
    world.starts_anew();
    assert_eq!((world.mode.get(), world.called("systemctl restart"), world.ids("x:NetworkListener").len()), (Mode::Off, 0, 0));
    world.refuses.set(None);
    assert_eq!(stand(set_up(&bed)).differs, vec![]);
    assert_eq!(world.ids("x:NetworkListener").len(), 7);
}

/// The server lost its power after the files and before the first settings.
#[test]
fn a_set_up_that_was_cut_off_goes_on() {
    let (bed, world) = whole("mail-set-up-again");
    world.kept.borrow_mut().remove("x:NetworkListener");
    let password = bed.owned.bed.text(CLI);
    let found = stand(set_up(&bed));
    assert_eq!((found.answers, found.differs, bed.owned.bed.text(CLI)), (Answers::Yes, vec![], password));
}

#[test]
fn what_is_in_the_way_is_said_before_anything_changes() {
    let (bed, world) = bed("mail-set-up-no");
    let is_new = || !bed.has(UNIT) && !bed.has(CLI) && !bed.owned.bed.text(PASSWD).contains("stalwart");
    assert_eq!(set_up(&bed), no(ProgramNo::NotBrought));
    assert_eq!(send(&bed, VERSION, &archive(b"program")), did(ProgramDone::Brought));
    assert_eq!(set_up(&bed), no(ProgramNo::NotLockedDown));
    lock_down(&bed);
    world.listen(33, &[22, 80]);
    assert_eq!(set_up(&bed), no(ProgramNo::PortTaken(80)));
    // another program at the port of the administration would be asked with the password
    world.listen(33, &[8080]);
    assert_eq!(set_up(&bed), no(ProgramNo::PortTaken(8080)));
    fs::write(bed.owned.bed.at("/proc/net/tcp"), "head\nnonsense\n").unwrap();
    assert_eq!(set_up(&bed), no(ProgramNo::PortsNotKnown));
    assert!(is_new());
    world.listen(0, &[22]);
    bed.owned.bed.put(UNIT, "[Service]\nExecStart=/usr/bin/stalwart\n");
    assert_eq!(set_up(&bed), no(ProgramNo::OtherService));
    assert_eq!(own(&bed, Order::TakeAway), no(ProgramNo::OtherService));
    assert_eq!(bed.owned.bed.text(UNIT), "[Service]\nExecStart=/usr/bin/stalwart\n");
}

/// Its data are the ones of the version that runs, and going back from a newer one is a work of its own.
#[test]
fn another_version_does_not_come_by_the_way() {
    let (bed, world) = whole("mail-set-up-version");
    let newer = Version { major: 1, minor: 5, patch: 0 };
    *world.says.borrow_mut() = "1.5.0\n".to_string();
    assert_eq!(send(&bed, newer, &archive(b"newer")), did(ProgramDone::Brought));
    assert_eq!(own(&bed, Order::SetUp { version: newer, domain: name("example.org"), host: name("mail.example.org") }), no(ProgramNo::OtherRuns(VERSION)));
    assert_eq!(look(&bed).program, Program::Is(VERSION));
    assert_eq!(bed.owned.bed.text(PROGRAM), "program");
}

#[test]
fn an_error_in_the_middle_leaves_no_second_mail_server() {
    let (bed, world) = ready("mail-set-up-half");
    let half = |why| Ended::Stopped { why: RootNo::Mail(why), left: Left::Changed };
    world.refuses.set(Some("x:Domain"));
    assert_eq!(set_up(&bed), half(No::Program(ProgramNo::Setting(Part::Domain))));
    assert_ne!(world.mode.get(), Mode::Recovery);
    world.refuses.set(None);
    world.silent.set(Some("x:Http"));
    assert!(matches!(set_up(&bed), Ended::NotKnown(_)), "nobody knows whether the rule is there");
    assert_ne!(world.mode.get(), Mode::Recovery);
    world.silent.set(None);
    assert_eq!(stand(set_up(&bed)).differs, vec![]);
    // the domain and each listener are there once
    assert_eq!((world.ids("x:Domain").len(), world.ids("x:NetworkListener").len(), world.ids("x:Account").len()), (1, 7, 1));
}

#[test]
fn a_service_that_does_not_come_up_is_no_success() {
    let (bed, world) = ready("mail-set-up-start");
    world.fails.borrow_mut().insert("systemctl enable");
    assert_eq!(set_up(&bed), Ended::Stopped { why: RootNo::Mail(No::Program(ProgramNo::NotAtStart)), left: Left::Changed });
    world.fails.borrow_mut().clear();
    world.fails.borrow_mut().insert("useradd");
    bed.owned.bed.put(PASSWD, "root:x:0:0:root:/root:/bin/bash\n");
    assert_eq!(set_up(&bed), no(ProgramNo::NoAccount));
}

#[test]
fn the_domain_gets_its_certificate_from_one_authority() {
    let (bed, world) = whole("mail-certificate");
    let contact = crate::mail::Address::try_from("anna@example.org".to_string()).unwrap();
    let ask = |domain: &str| own(&bed, Order::GetCertificate { domain: name(domain), contact: contact.clone() });
    assert_eq!(ask("example.org"), did(ProgramDone::CertificateAsked));
    assert_eq!(ask("example.org"), did(ProgramDone::CertificateAsked));
    let kept = world.kept.borrow();
    let authorities = &kept["x:AcmeProvider"];
    assert_eq!((authorities.len(), &authorities["n0"]["contact"]["anna@example.org"]), (1, &true.into()));
    assert_eq!(kept["x:Domain"]["n0"]["certificateManagement"]["acmeProviderId"], "n0");
    drop(kept);
    assert_eq!(ask("other.example"), no(ProgramNo::NoDomain));
    // it is stored, and the running mail server did not take it up
    world.refuses.set(Some("x:Action"));
    assert_eq!(ask("example.org"), Ended::Stopped { why: RootNo::Mail(No::NotReloaded), left: Left::Changed });
}

#[test]
fn the_mail_stays_when_the_mail_server_goes() {
    let (bed, world) = whole("mail-take-away");
    let password = bed.owned.bed.text(CLI);
    assert_eq!(own(&bed, Order::TakeAway), did(ProgramDone::TakenAway));
    assert!(!bed.has(UNIT) && bed.has("/var/lib/stalwart/data") && world.mode.get() == Mode::Off);
    assert_eq!(own(&bed, Order::TakeAway), did(ProgramDone::TakenAway), "twice is no error");
    // and it comes back with its password
    assert_eq!(stand(set_up(&bed)).differs, vec![]);
    assert_eq!(bed.owned.bed.text(CLI), password);
}

/// The program for orders was killed while the mail server had its first settings to get. That one has the mail, and it goes too.
#[test]
fn the_mail_server_of_a_set_up_that_was_cut_off_goes_too() {
    let (bed, world) = whole("mail-take-away-recovery");
    world.mode.set(Mode::Recovery);
    let before = world.called("systemctl stop stalwart-recovery.service");
    world.fails.borrow_mut().insert("systemctl stop stalwart-recovery");
    assert!(matches!(own(&bed, Order::TakeAway), Ended::Stopped { .. }));
    assert!(bed.has(UNIT));
    world.fails.borrow_mut().clear();
    assert_eq!(own(&bed, Order::TakeAway), did(ProgramDone::TakenAway));
    assert_eq!((world.called("systemctl stop stalwart-recovery.service") - before, world.mode.get(), bed.has(UNIT)), (2, Mode::Off, false));
}

/// 1.5.0 changed the mail when it started and was taken away. An older AzWorkspace knows only 1.4.0, which cannot read that mail.
#[test]
fn an_older_version_does_not_start_on_the_mail_of_a_newer_one() {
    const NOTE: &str = "/var/lib/azlin-root/mail/data-version";
    let (bed, world) = whole("mail-set-up-older");
    // a mail server that was set up before the version was noted
    bed.owned.bed.home.place().remove(Path::new(NOTE)).unwrap();
    assert_eq!(own(&bed, Order::TakeAway), did(ProgramDone::TakenAway));
    assert_eq!(bed.owned.bed.text(NOTE), "1.4.0\n");
    bed.owned.bed.put(NOTE, "1.5.0\n");
    assert_eq!(set_up(&bed), no(ProgramNo::OlderThanData(Version { major: 1, minor: 5, patch: 0 })));
    // nobody knows the version: a file that is not whole, and mail from before the file
    bed.owned.bed.put(NOTE, "1.5\n");
    assert_eq!(set_up(&bed), no(ProgramNo::DataNotKnown));
    bed.owned.bed.home.place().remove(Path::new(NOTE)).unwrap();
    assert_eq!(set_up(&bed), no(ProgramNo::DataNotKnown));
    assert!(!bed.has(UNIT) && world.mode.get() == Mode::Off);
    // a newer one starts on a copy of older mail (below), and without mail there is nothing to break
    bed.owned.bed.put(NOTE, "1.3.0\n");
    assert_eq!(stand(set_up(&bed)).differs, vec![]);
    assert_eq!(bed.owned.bed.text(NOTE), "1.4.0\n");
    assert_eq!(own(&bed, Order::TakeAway), did(ProgramDone::TakenAway));
    fs::remove_dir_all(bed.owned.bed.at("/var/lib/stalwart")).unwrap();
    bed.owned.bed.put(NOTE, "1.5.0\n");
    assert_eq!(stand(set_up(&bed)).differs, vec![]);
    assert_eq!(bed.owned.bed.text(NOTE), "1.4.0\n", "a note about mail that is gone does not count");
}

/// 1.3.0 was taken away and its mail stayed. 1.4.0 changes that mail at its first start, and after an error nobody could go back without the copy.
#[test]
fn older_mail_is_copied_before_a_newer_version_starts_on_it() {
    const NOTE: &str = "/var/lib/azlin-root/mail/data-version";
    let (bed, world) = whole("mail-set-up-on-older");
    let copies = |bed: &Bed| -> Vec<String> {
        let names = fs::read_dir(bed.owned.bed.at("/var/lib/azlin-root/mail")).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap());
        names.filter(|name| name.starts_with("1.3.0-")).collect()
    };
    assert_eq!(own(&bed, Order::TakeAway), did(ProgramDone::TakenAway));
    bed.owned.bed.put(NOTE, "1.3.0\n");
    // what is in the way of the copy: nothing starts, and the note stays
    let refused = |why: Own| {
        assert_eq!(set_up(&bed), why);
        assert_eq!((world.mode.get(), bed.has(UNIT), bed.owned.bed.text(NOTE), copies(&bed)), (Mode::Off, false, "1.3.0\n".to_string(), vec![]));
    };
    world.size.set(1_400_000);
    refused(no(ProgramNo::NoRoom));
    world.size.set(1000);
    world.fails.borrow_mut().insert("cp");
    refused(Ended::No(RootNo::Mail(No::NotWritten)));
    world.fails.borrow_mut().clear();
    // a mail server that runs without its service would change the mail under the copy
    world.listen(998, &[22, 25]);
    refused(no(ProgramNo::PortTaken(25)));
    world.listen(0, &[22]);

    let found = stand(set_up(&bed));
    assert_eq!((found.differs, found.old_data, copies(&bed).len()), (vec![], Seen::Known(world.size.get() * 1024), 1));
    assert!(bed.has(&format!("/var/lib/azlin-root/mail/{}/data/kept", copies(&bed)[0])));
    assert_eq!(bed.owned.bed.text(NOTE), "1.4.0\n");
    // the second order finds mail of its own version
    assert_eq!((stand(set_up(&bed)).differs, copies(&bed).len()), (vec![], 1));
    assert_eq!(own(&bed, Order::DeleteOldData), did(ProgramDone::OldDataDeleted));
    assert_eq!(copies(&bed), Vec::<String>::new());
}

#[test]
fn only_an_owner_sees_the_password_or_brings_a_program() {
    let (bed, _) = whole("mail-show");
    let Ended::Done(crate::Done::Mail(Done::Program(ProgramDone::Administrator { user, password }))) = own(&bed, Order::ShowAdministrator) else { panic!("no password") };
    assert_eq!(user, "admin");
    assert!(bed.owned.bed.text(CLI).contains(password.expose()));
    let admin = bed.owned.let_in("Bert", Role::Admin);
    let order = azlin_orders::Act::Own(RootOrder::Mail(crate::mail::Order::Program(Order::ShowAdministrator)));
    let bytes = azlin_orders::seal(&admin, bed.owned.server, bed.owned.now().next().unwrap(), &order, &mut azlin_orders::OsRng).unwrap();
    let ended: Own = azlin_orders::testing::read(&bed.owned.take(&bytes));
    assert_eq!(ended, Ended::Refused(azlin_orders::Refusal::NotAllowed { needs: Role::Owner }));
}

#[test]
fn the_machine_says_what_it_is_made_of() {
    let (bed, _) = bed("mail-machine");
    let machine = || match own(&bed, Order::LookAtMachine) {
        Ended::Done(crate::Done::Mail(Done::Program(ProgramDone::Machine(machine)))) => machine,
        other => panic!("{other:?}"),
    };
    let found = machine();
    assert_eq!((found.system, found.memory, found.free), (Seen::NotKnown, Seen::NotKnown, Seen::Known(3_000_000 * 1024)));
    assert_eq!((found.address, found.openssh), (Seen::Known(std::net::Ipv4Addr::new(192, 0, 2, 7)), Seen::Known("1:10.0p1-7".into())));
    // without the lists of its packages it would say that none is waiting
    assert_eq!((found.waiting, found.program), (Seen::NotKnown, Program::None));
    fs::create_dir_all(bed.owned.bed.at("/var/lib/apt/lists")).unwrap();
    bed.owned.bed.put("/var/lib/apt/lists/deb.debian.org_debian_dists_stable_InRelease", "");
    fs::write(bed.owned.bed.at("/proc/meminfo"), "MemTotal:        2030412 kB\nMemFree:          100000 kB\n").unwrap();
    fs::create_dir_all(bed.owned.bed.at("/usr/lib")).unwrap();
    bed.owned.bed.put("/usr/lib/os-release", "NAME=\"Debian\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n");
    let found = machine();
    assert_eq!((found.system, found.memory), (Seen::Known("Debian GNU/Linux 13 (trixie)".into()), Seen::Known(2_030_412 * 1024)));
    assert_eq!(found.waiting, Seen::Known(Waiting { all: 2, security: 1 }));
}

/// No name of an order becomes a word of a command, except the version, which is numbers and dots.
#[test]
fn no_name_of_an_order_reaches_a_program() {
    let (_bed, world) = whole("mail-words");
    for call in world.calls.borrow().iter() {
        assert!(!call.contains("example.org") && HOSTILE.iter().filter(|hostile| !hostile.is_empty()).all(|hostile| !call.contains(hostile)), "{call}");
    }
}
