use std::{panic::{catch_unwind, AssertUnwindSafe}, rc::Rc};

use azlin_orders::{frame, Ended, Role};

use super::{
    super::{
        fake::{archive, own, send, Mode, Newer, World, NEWER, POWER, VERSION},
        program_test::{did, look, no, set_up, stand, whole},
    },
    *,
};
use crate::{
    mail::program::{Done as ProgramDone, Order as ProgramOrder, Stand},
    server::bed::Bed,
};

/// A mail server beside which a newer version lies.
fn with_newer(name: &str) -> (Bed, Rc<World>) {
    let (bed, world) = whole(name);
    *world.says.borrow_mut() = "1.5.0\n".to_string();
    assert_eq!(send(&bed, NEWER, &archive(b"newer")), did(ProgramDone::Brought));
    (bed, world)
}

fn upgrade(bed: &Bed) -> Ended<crate::Done, crate::No> {
    own(bed, ProgramOrder::Upgrade { to: NEWER })
}

/// One whose upgrade has begun.
fn begun(name: &str, newer: Newer) -> (Bed, Rc<World>) {
    let (bed, world) = with_newer(name);
    world.newer.set(newer);
    assert_eq!(upgrade(&bed), did(ProgramDone::UpgradeBegun));
    (bed, world)
}

/// One start of the service. `None`: the power went.
fn run(bed: &Bed, world: &Rc<World>) -> Option<Went> {
    let proc = bed.owned.bed.at("/proc");
    let here = Here { server: world, system: world, place: bed.owned.bed.home.place(), proc: &proc };
    match catch_unwind(AssertUnwindSafe(|| work(here))) {
        Ok(went) => Some(went),
        Err(why) => {
            let said = why.downcast_ref::<String>().map(String::as_str).or_else(|| why.downcast_ref::<&str>().copied());
            assert_eq!(said, Some(POWER));
            None
        }
    }
}

/// What systemd does until the work is done, and what has to be true then, whatever happened on the way.
fn to_the_end(bed: &Bed, world: &Rc<World>) -> Upgrade {
    for _ in 0..4 {
        match run(bed, world) {
            Some(Went::Ended) => break,
            Some(Went::Again) => {}
            None => world.starts_anew(),
        }
    }
    let place = bed.owned.bed.home.place();
    let ended = stands(place);
    let version = match &ended {
        Upgrade::Done { to, .. } => *to,
        Upgrade::WentBack { from, .. } => *from,
        Upgrade::None | Upgrade::Works { .. } | Upgrade::NotKnown => panic!("{ended:?}"),
    };
    assert_eq!(files::program(place), Program::Is(version));
    assert_eq!(data::version(place), Read::Known(version), "the mail is from the version that runs");
    assert_eq!((world.mode.get(), world.enabled.get(), world.alone.get()), (Mode::Service, true, false), "everybody reaches it");
    let has: BTreeSet<String> = world.letters().into_iter().collect();
    assert!(world.took.borrow().iter().all(|letter| has.contains(letter)), "a letter is lost: {has:?} of {:?}", world.took.borrow());
    assert_eq!(world.named("x:Domain"), BTreeSet::from(["example.org".to_string()]));
    for file in [PLAN, COPYING, WORKER_UNIT, FOR_THE_TEST] {
        assert!(!bed.has(file), "{file} is left");
    }
    ended
}

fn went_back(ended: Upgrade) -> (BTreeSet<Trouble>, BTreeSet<Trouble>, Data) {
    match ended {
        Upgrade::WentBack { from: VERSION, to: NEWER, why, now, data } => (why, now, data),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_better_version_takes_the_place_of_the_old_one() {
    let (bed, world) = begun("mail-upgrade", Newer::Good);
    assert_eq!(look(&bed).upgrade, Upgrade::Works { from: VERSION, to: NEWER, step: Step::Copies, trouble: BTreeSet::new() });
    let Upgrade::Done { from: VERSION, to: NEWER, copy } = to_the_end(&bed, &world) else { panic!("{:?}", look(&bed).upgrade) };
    let stand = look(&bed);
    assert_eq!((stand.program, stand.differs), (Program::Is(NEWER), vec![]));
    // the data of the old version stay in a folder that only root can enter
    assert!(bed.has(&format!("{}/data/kept", copy.as_str())) && copy.as_str().starts_with(FOLDER));
    assert_eq!(fs::metadata(bed.owned.bed.at(FOLDER)).unwrap().mode() & 0o777, 0o700);
    assert_eq!(own(&bed, ProgramOrder::Restart), did(ProgramDone::Restarted));
}

/// Each upgrade leaves the data of before. Without this order the disk fills up, and the next one is refused for lack of room.
#[test]
fn old_data_are_counted_and_deleted_and_nothing_else_is() {
    for (name, newer) in [("copy", Newer::Good), ("went-back", Newer::Silent)] {
        let (bed, world) = begun(&format!("mail-old-data-{name}"), newer);
        assert_eq!(look(&bed).old_data, Seen::NotKnown, "the copy is the way back now");
        assert_eq!(own(&bed, ProgramOrder::DeleteOldData), no(ProgramNo::Upgrading));
        let folder = match to_the_end(&bed, &world) {
            Upgrade::Done { copy, .. } => copy,
            Upgrade::WentBack { data: Data::FromTheCopy { new }, .. } => new,
            other => panic!("{other:?}"),
        };
        // what a person put there, and a link with a name of ours
        let kept = [format!("{FOLDER}/1.3.0-saved/letter"), "/srv/other/letter".to_string()];
        for file in &kept {
            let file = bed.owned.bed.at(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, "a").unwrap();
        }
        std::os::unix::fs::symlink(bed.owned.bed.at("/srv/other"), bed.owned.bed.at(FOLDER).join("1.3.0-1790000000")).unwrap();

        let stand = look(&bed);
        assert_eq!(stand.old_data, Seen::Known(world.size.get() * 1024), "{name}: one folder");
        assert_eq!(own(&bed, ProgramOrder::DeleteOldData), did(ProgramDone::OldDataDeleted));
        assert!(!bed.has(folder.as_str()) && kept.iter().all(|file| bed.has(file)));
        assert_eq!(look(&bed), Stand { old_data: Seen::Known(0), ..stand }, "the mail server goes on");
        assert_eq!(own(&bed, ProgramOrder::DeleteOldData), did(ProgramDone::OldDataDeleted), "twice is no error");
    }
}

#[test]
fn only_names_that_an_upgrade_gives_are_old_data() {
    for name in ["copying", "1.3.0-1790000000", "1.4.0-1790000000-went-back"] {
        assert!(is_old(name), "{name}");
    }
    for name in ["upgrade", "upgrade-ended", "copy-before", "1.3.0", "1.3.0-", "1.3.0--went-back", "1.3-1790000000", "1.3.0-1790000000-old", "1.3.0-1790000000-went-back-went-back", "copying-1"] {
        assert!(!is_old(name), "{name}");
    }
}

#[test]
fn a_version_that_is_worse_goes_again() {
    let cases = [
        ("silent", Newer::Silent, Trouble::DoesNotAnswer),
        ("falls", Newer::Falls, Trouble::DoesNotStart),
        ("domain", Newer::ForgetsDomain, Trouble::DomainGone("example.org".into())),
        ("port", Newer::WithoutPort(993), Trouble::PortClosed(993)),
    ];
    for (name, newer, trouble) in cases {
        let (bed, world) = begun(&format!("mail-upgrade-{name}"), newer);
        let (why, now, data) = went_back(to_the_end(&bed, &world));
        assert_eq!((why, now), (BTreeSet::from([trouble]), BTreeSet::new()));
        let Data::FromTheCopy { new } = data else { panic!("{data:?}") };
        assert!(bed.has(&format!("{}/data/kept", new.as_str())), "nothing is thrown away");
    }
}

/// One that only says nothing may still be busy with the data, and gets its whole time. One that ends again and again is not waited for.
#[test]
fn a_version_that_ends_by_itself_is_given_up_early() {
    for (name, newer, looks) in [("falls-early", Newer::Falls, 1), ("silent-long", Newer::Silent, PATIENCE as usize)] {
        let (bed, world) = begun(&format!("mail-upgrade-{name}"), newer);
        went_back(to_the_end(&bed, &world));
        assert_eq!(world.called("systemctl show --property=NRestarts"), looks, "{name}");
    }
}

/// The power goes before each single call of a program, once.
#[test]
fn it_ends_well_wherever_the_power_goes() {
    for (name, newer) in [("good", Newer::Good), ("silent", Newer::Silent)] {
        let (bed, world) = begun(&format!("mail-upgrade-power-{name}"), newer);
        let before = world.calls.borrow().len();
        assert_eq!(run(&bed, &world), Some(Went::Ended));
        let calls = world.calls.borrow().len() - before;
        assert!(calls > 10, "{calls}");
        for call in 0..calls {
            let (bed, world) = begun(&format!("mail-upgrade-power-{name}-{call}"), newer);
            world.off_at.set(Some(call));
            let ended = to_the_end(&bed, &world);
            assert_eq!(matches!(ended, Upgrade::Done { .. }), newer == Newer::Good, "{call}: {ended:?}");
        }
    }
}

/// Each single call of a program ends with an error, once.
#[test]
fn it_ends_well_whatever_does_not_work() {
    for (name, newer) in [("good", Newer::Good), ("silent", Newer::Silent)] {
        let (bed, world) = begun(&format!("mail-upgrade-error-{name}"), newer);
        let before = world.calls.borrow().len();
        assert_eq!(run(&bed, &world), Some(Went::Ended));
        let calls = world.calls.borrow().len() - before;
        for call in 0..calls {
            let (bed, world) = begun(&format!("mail-upgrade-error-{name}-{call}"), newer);
            world.fails_at.set(Some(call));
            let ended = to_the_end(&bed, &world);
            assert!(newer == Newer::Good || matches!(ended, Upgrade::WentBack { .. }), "{call}: {ended:?}");
        }
    }
}

/// Without a copy the new version never sees the data.
#[test]
fn no_copy_no_upgrade() {
    let (bed, world) = begun("mail-upgrade-copy", Newer::ForgetsDomain);
    world.fails.borrow_mut().insert("cp");
    let (why, now, data) = went_back(to_the_end(&bed, &world));
    assert_eq!((why, now, data), (BTreeSet::from([Trouble::NoCopy]), BTreeSet::new(), Data::Untouched));
}

/// An error that stays is said, and the work goes on when it is gone.
#[test]
fn an_error_that_stays_is_said() {
    let (bed, world) = begun("mail-upgrade-stays", Newer::Good);
    world.fails.borrow_mut().insert("systemctl enable --quiet stalwart");
    assert_eq!(run(&bed, &world), Some(Went::Again));
    assert_eq!(look(&bed).upgrade, Upgrade::Works { from: VERSION, to: NEWER, step: Step::Opens, trouble: BTreeSet::from([Trouble::NotAtStart]) });
    world.fails.borrow_mut().clear();
    assert!(matches!(to_the_end(&bed, &world), Upgrade::Done { .. }));
}

/// Everything that is made in the new version could go again with it.
#[test]
fn nothing_else_changes_the_mail_server_meanwhile() {
    let (bed, world) = begun("mail-upgrade-orders", Newer::Good);
    for order in [ProgramOrder::Restart, ProgramOrder::TakeAway, ProgramOrder::Upgrade { to: NEWER }] {
        assert_eq!(own(&bed, order), no(ProgramNo::Upgrading));
    }
    let new = bed.owned.own(Order::Mail(crate::mail::Order::NewAdministrator));
    assert_eq!(new, no(ProgramNo::Upgrading));
    // a file that nobody can read is no yes
    bed.owned.bed.put(PLAN, "{");
    assert_eq!(own(&bed, ProgramOrder::Restart), no(ProgramNo::UpgradeNotKnown));
    assert_eq!((look(&bed).upgrade, run(&bed, &world)), (Upgrade::NotKnown, Some(Went::Again)));
}

/// systemd got the word to begin, and the answer did not come. The service may be copying the mail already.
#[test]
fn a_start_without_an_answer_leaves_the_plan() {
    let (bed, world) = with_newer("mail-upgrade-no-answer");
    world.no_answer.borrow_mut().insert("systemctl start --no-block azlin-mail-upgrade");
    assert_eq!(upgrade(&bed), did(ProgramDone::UpgradeBegun));
    assert_eq!(own(&bed, ProgramOrder::TakeAway), no(ProgramNo::Upgrading));
    assert!(matches!(to_the_end(&bed, &world), Upgrade::Done { .. }));
}

#[test]
fn what_is_in_the_way_is_said_before_the_mail_server_stops() {
    let (bed, world) = whole("mail-upgrade-no");
    let refused = |why| {
        assert_eq!(upgrade(&bed), no(why));
        assert_eq!((world.mode.get(), world.enabled.get(), bed.has(PLAN)), (Mode::Service, true, false));
    };
    refused(ProgramNo::NotBrought);
    assert_eq!(own(&bed, ProgramOrder::Upgrade { to: VERSION }), no(ProgramNo::NotNewer));
    *world.says.borrow_mut() = "1.5.0\n".to_string();
    assert_eq!(send(&bed, NEWER, &archive(b"newer")), did(ProgramDone::Brought));
    // the copy and as much again have to fit into the three gigabytes that are free
    world.size.set(1_400_000);
    refused(ProgramNo::NoRoom);
    world.size.set(1000);
    world.fails.borrow_mut().insert("du");
    refused(ProgramNo::RoomNotKnown);
    world.fails.borrow_mut().clear();
    world.fails.borrow_mut().insert("systemctl start --no-block azlin-mail-upgrade");
    refused(ProgramNo::NotAtStart);
    world.fails.borrow_mut().clear();
    let (data, other) = (bed.owned.bed.at(files::DATA), bed.owned.bed.at("/var/elsewhere"));
    fs::rename(&data, &other).unwrap();
    std::os::unix::fs::symlink(&other, &data).unwrap();
    refused(ProgramNo::DataElsewhere);
}

// ---------------------------------------------------------------------------------------------------------------
// the copy before a set-up

const NOTE: &str = "/var/lib/azlin-root/mail/data-version";
const OLDER: Version = Version { major: 1, minor: 3, patch: 0 };

/// A server whose mail server was taken away, with mail that is from 1.3.0.
fn with_older_mail(name: &str) -> (Bed, Rc<World>) {
    let (bed, world) = whole(name);
    assert_eq!(own(&bed, ProgramOrder::TakeAway), did(ProgramDone::TakenAway));
    bed.owned.bed.put(NOTE, "1.3.0\n");
    (bed, world)
}

/// The copies of that mail that are whole.
fn copies_of_it(bed: &Bed) -> Vec<String> {
    let names = fs::read_dir(bed.owned.bed.at(FOLDER)).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap());
    names.filter(|name| name.starts_with("1.3.0-")).collect()
}

/// No new version came near the mail.
fn is_as_it_was(bed: &Bed, world: &Rc<World>) {
    assert_eq!((world.mode.get(), bed.has(files::UNIT), bed.owned.bed.text(NOTE), copies_of_it(bed)), (Mode::Off, false, "1.3.0\n".to_string(), vec![]));
}

/// 1.3.0 was taken away and its mail stayed. 1.4.0 changes that mail at its first start, and after an error nobody could go back without the copy.
#[test]
fn older_mail_is_copied_before_a_newer_version_starts_on_it() {
    let (bed, world) = with_older_mail("mail-set-up-on-older");
    world.size.set(1_400_000);
    assert_eq!(set_up(&bed), no(ProgramNo::NoRoom));
    world.size.set(1000);
    // a mail server that runs without its service would change the mail under the copy
    world.listen(998, &[22, 25]);
    assert_eq!(set_up(&bed), no(ProgramNo::PortTaken(25)));
    world.listen(0, &[22]);
    assert!(!bed.has(BEFORE) && !bed.has(WORKER_UNIT));
    is_as_it_was(&bed, &world);

    assert_eq!(set_up(&bed), did(ProgramDone::CopyBegun));
    assert_eq!((world.called("cp "), look(&bed).older_mail), (0, OlderMail::Copies { of: OLDER, to: VERSION }), "the order only begins it");
    is_as_it_was(&bed, &world);
    assert_eq!(run(&bed, &world), Some(Went::Ended));
    let found = look(&bed);
    assert_eq!((found.program, found.older_mail, found.old_data), (Program::None, OlderMail::None, Seen::Known(world.size.get() * 1024)));
    assert_eq!((copies_of_it(&bed).len(), bed.owned.bed.text(NOTE).as_str()), (1, "1.4.0\n"));
    assert!(bed.has(&format!("{FOLDER}/{}/data/kept", copies_of_it(&bed)[0])));
    // the next order finds the copy, and the one after it finds mail of its own version
    for _ in 0..2 {
        assert_eq!((stand(set_up(&bed)).differs, copies_of_it(&bed).len(), bed.owned.bed.text(NOTE).as_str()), (vec![], 1, "1.4.0\n"));
    }
    assert_eq!(own(&bed, ProgramOrder::DeleteOldData), did(ProgramDone::OldDataDeleted));
    assert_eq!(copies_of_it(&bed), Vec::<String>::new());
}

/// With much mail the copy takes hours. The mail server waits for it, and nothing else does: whoever has to go goes at once.
#[test]
fn a_person_is_removed_while_old_mail_is_copied() {
    let (bed, world) = with_older_mail("mail-set-up-removes");
    let _clara = bed.owned.let_in("Clara", Role::Admin);
    assert_eq!(set_up(&bed), did(ProgramDone::CopyBegun));
    assert_eq!(bed.owned.lines().len(), 2);
    let bed = Rc::new(bed);
    let orders = {
        let bed = bed.clone();
        move || {
            let alone = bed.owned.lines()[..1].to_vec();
            assert_eq!(bed.owned.set_keys(alone), Ended::Done(frame::Done::KeysSet));
            // the orders about the mail server get their answer too, and leave the mail alone
            for order in [ProgramOrder::TakeAway, ProgramOrder::DeleteOldData, ProgramOrder::Restart] {
                assert_eq!(own(&bed, order), no(ProgramNo::Upgrading));
            }
            assert_eq!(set_up(&bed), no(ProgramNo::Upgrading));
        }
    };
    *world.during_copy.borrow_mut() = Some(Box::new(orders));
    assert_eq!(run(&bed, &world), Some(Went::Ended));
    assert!(world.during_copy.borrow().is_none(), "the orders came while the mail was copied");
    assert_eq!((bed.owned.lines().len(), copies_of_it(&bed).len()), (1, 1));
}

#[test]
fn older_mail_that_was_not_copied_stays_as_it_was_and_that_is_said() {
    let (bed, world) = with_older_mail("mail-set-up-no-copy");
    world.fails.borrow_mut().insert("cp");
    assert_eq!(set_up(&bed), did(ProgramDone::CopyBegun));
    assert_eq!(run(&bed, &world), Some(Went::Ended));
    assert_eq!((look(&bed).older_mail, bed.has(WORKER_UNIT)), (OlderMail::NotCopied { of: OLDER }, false));
    is_as_it_was(&bed, &world);
    // the next set-up begins again, and then nobody hears of it any more
    world.fails.borrow_mut().clear();
    assert_eq!(set_up(&bed), did(ProgramDone::CopyBegun));
    // a file that nobody can read is no yes
    let kept = bed.owned.bed.text(BEFORE);
    bed.owned.bed.put(BEFORE, "{");
    assert_eq!((set_up(&bed), look(&bed).older_mail, run(&bed, &world)), (no(ProgramNo::UpgradeNotKnown), OlderMail::NotKnown, Some(Went::Again)));
    is_as_it_was(&bed, &world);
    bed.owned.bed.put(BEFORE, &kept);
    assert_eq!(run(&bed, &world), Some(Went::Ended));
    let found = stand(set_up(&bed));
    assert_eq!((found.differs, found.older_mail, copies_of_it(&bed).len()), (vec![], OlderMail::None, 1));
}

/// The power goes before each single call of a program, or the call ends with an error. The copy is there, or the mail is as it was.
#[test]
fn older_mail_is_safe_whatever_happens_to_its_copy() {
    #[derive(Clone, Copy, Debug)]
    enum What {
        Power,
        Error,
    }
    let begun = |name: &str| {
        let (bed, world) = with_older_mail(name);
        assert_eq!(set_up(&bed), did(ProgramDone::CopyBegun));
        (bed, world)
    };
    let (bed, world) = begun("mail-set-up-copy");
    let before = world.calls.borrow().len();
    assert_eq!(run(&bed, &world), Some(Went::Ended));
    let calls = world.calls.borrow().len() - before;
    assert!(calls >= 3, "{calls}");
    for (call, what) in (0..calls).flat_map(|call| [(call, What::Power), (call, What::Error)]) {
        let (bed, world) = begun(&format!("mail-set-up-copy-{call}-{what:?}"));
        match what {
            What::Power => world.off_at.set(Some(call)),
            What::Error => world.fails_at.set(Some(call)),
        }
        for _ in 0..4 {
            match run(&bed, &world) {
                Some(Went::Ended) => break,
                Some(Went::Again) => {}
                None => world.starts_anew(),
            }
        }
        assert!(!bed.has(WORKER_UNIT), "{call} {what:?}");
        match look(&bed).older_mail {
            OlderMail::None => assert_eq!((copies_of_it(&bed).len(), bed.owned.bed.text(NOTE).as_str()), (1, "1.4.0\n"), "{call} {what:?}"),
            OlderMail::NotCopied { of: OLDER } => {
                is_as_it_was(&bed, &world);
                assert_eq!((set_up(&bed), run(&bed, &world)), (did(ProgramDone::CopyBegun), Some(Went::Ended)));
            }
            other => panic!("{call} {what:?}: {other:?}"),
        }
        assert_eq!(stand(set_up(&bed)).differs, vec![], "{call} {what:?}");
    }
}
