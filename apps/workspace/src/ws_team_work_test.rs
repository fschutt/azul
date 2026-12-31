use azlin_space_kit::{LinkDesk, LinkSettings, SharedLink, Visitor};
use azul_storage::{keyring::MemoryKeyring, testing::TempDir};
use azworkspace_core::{
    admin_model::{self, Workspace},
    groups::{GroupCtx, GroupKind},
    limits::Limits,
};

use super::*;

/// A computer with its own keyring and its own folder.
struct Computer {
    keys: Arc<MemoryKeyring>,
    dir: TempDir,
}

impl Computer {
    fn new() -> Computer {
        Computer { keys: Arc::new(MemoryKeyring::new()), dir: TempDir::new("team-work") }
    }

    fn job(&self, place: &TempDir, call: Call, file: Option<TeamFile>, send: Vec<Change>, now: u64) -> Job {
        Job { call, place: Place::Folder(place.path().display().to_string()), file, send, service: None, azlin: None, keyring: self.keys.clone(), dir: self.dir.path().to_path_buf(), drives: None, now, shows_log: false }
    }
}

/// The example workspace, shared by Anna, its owner.
fn shared(computer: &Computer, place: &TempDir) -> (Workspace, Found) {
    let mut workspace = admin_model::sample();
    let person = workspace.people[0].id.clone();
    let send = Team::default().changes(&workspace);
    let job = computer.job(place, Call::Share { person, account: "anna-key".to_string() }, None, send.clone(), 1_000);
    let found = work(&job).unwrap();
    assert!(found.undone.is_empty() && found.problem.is_none(), "{:?} {:?}", found.undone, found.problem);
    Team::default().merge(&found.file.state, &send, &mut workspace);
    (workspace, found)
}

#[test]
fn the_one_who_shares_is_in_the_list_first() {
    let (computer, place) = (Computer::new(), TempDir::new("team-place"));
    let (workspace, found) = shared(&computer, &place);
    assert_eq!(found.file.me(), Some((workspace.people[0].id.clone(), Role::Owner)));
    assert_eq!((workspace.people[0].member.as_deref(), workspace.people[0].account.as_deref()), (Some(found.file.member.as_str()), Some("anna-key")));
    assert!(found.file.state.changes(&workspace).is_empty(), "nothing is left to say");
    // once more: the same space, and nothing new
    let again = work(&computer.job(&place, Call::Look, Some(found.file.clone()), Vec::new(), 1_001)).unwrap();
    assert_eq!((again.file.state.read, again.computers.len()), (found.file.state.read, 1));
    // another computer finds the place taken
    let other = Computer::new();
    let job = other.job(&place, Call::Share { person: "carla@example.org".to_string(), account: String::new() }, None, Vec::new(), 1_002);
    assert_eq!(work(&job).map(|_| ()).unwrap_err(), Stop::Taken);
    let gone = Job { place: Place::Folder("/azworkspace-test-no-such-folder".to_string()), ..job };
    assert_eq!(work(&gone).map(|_| ()).unwrap_err(), Stop::NoFolder("/azworkspace-test-no-such-folder".to_string()));
    // and a computer whose keyring lost the keys says that, and nothing else
    let empty = Computer::new().job(&place, Call::Look, Some(found.file), Vec::new(), 1_003);
    assert_eq!(work(&empty).map(|_| ()).unwrap_err(), Stop::NoKeys);
}

/// Two accounts of one computer have the same keyring and a folder each: neither one acts with the keys of the other.
#[test]
fn two_accounts_of_one_computer_are_two_members() {
    let (computer, place, second) = (Computer::new(), TempDir::new("team-place"), TempDir::new("team-second-account"));
    let (workspace, found) = shared(&computer, &place);
    let invite = Call::Invite { person: workspace.people[1].id.clone() };
    let code = work(&computer.job(&place, invite, Some(found.file.clone()), Vec::new(), 1_001)).unwrap().code.unwrap().code;
    let join = computer.job(&place, Call::Join { code, account: "ben-key".to_string() }, None, Vec::new(), 1_002);
    let his = work(&Job { dir: second.path().to_path_buf(), ..join }).unwrap();
    assert!(his.waits && his.file.member != found.file.member);
    let hers = work(&computer.job(&place, Call::Look, Some(found.file.clone()), Vec::new(), 1_003)).unwrap();
    assert_eq!((hers.file.me(), hers.arrivals.len()), (found.file.me(), 1));
}

/// Anna has a second computer and made a link on it, over which customers send files. She has a new computer instead: the customers go on. It was
/// stolen: whoever has it gets no file over a link of it any more, and a file that a customer sent before waits for an owner.
#[test]
fn the_links_of_a_computer_go_on_when_it_is_replaced_and_end_when_it_is_lost() {
    for leaves in [Leaves::Replaced, Leaves::Lost] {
        let (here, second, place) = (Computer::new(), Computer::new(), TempDir::new("team-place"));
        let (_, found) = shared(&here, &place);
        let code = work(&here.job(&place, Call::AddComputer, Some(found.file.clone()), Vec::new(), 1_001)).unwrap().code.unwrap().code;
        let there = work(&second.job(&place, Call::Join { code, account: "anna-key".to_string() }, None, Vec::new(), 1_002)).unwrap();
        let space = there.service.own_drive().unwrap().space("orders", true).unwrap();
        space.drive().unwrap().put("in/form.txt", b"form").unwrap();
        let link = space.create_link("in/", &LinkSettings { write: true, ..LinkSettings::default() }).unwrap();
        let send = |name: &str| {
            let root = std::fs::canonicalize(place.path()).unwrap().join(FOLDER);
            let visitor = Visitor { device: [1; 16], ..Visitor::default() };
            SharedLink::open(LinkDesk::new(Arc::new(ServiceFolder::new(root))), &link.url, &visitor)?.upload(name, b"an order")
        };
        send("before.txt").unwrap();

        let look = work(&here.job(&place, Call::Look, Some(found.file.clone()), Vec::new(), 1_003)).unwrap();
        let device = look.computers.iter().find(|computer| !computer.own).unwrap().id.clone();
        let after = work(&here.job(&place, Call::RemoveComputer { device, leaves }, Some(found.file.clone()), Vec::new(), 1_004)).unwrap();
        assert_eq!((after.problem.clone(), after.computers.len()), (None, 1), "{leaves:?}");
        let old = work(&second.job(&place, Call::Look, Some(there.file.clone()), Vec::new(), 1_005)).unwrap();
        assert_eq!(old.file.standing, Standing::Out, "{leaves:?}");

        let goes_on = send("after.txt").is_ok();
        let has = after.service.own_drive().unwrap().space("orders", false).unwrap().drive().unwrap().get("in/after.txt").is_ok();
        let expected = match leaves {
            Leaves::Replaced => true,
            Leaves::Lost => false,
        };
        assert_eq!((goes_on, has), (expected, expected), "{leaves:?}");

        // What came before stays. Whoever has a stolen computer can send files over its links and date them back, so there an owner decides about the
        // file: it waits, with the link it came through, and is whole when it is taken in.
        let orders = after.service.own_drive().unwrap().space("orders", false).unwrap();
        let waiting = orders.held_files().unwrap();
        let named: Vec<_> = waiting.iter().map(|file| (file.path.as_str(), file.link.as_deref())).collect();
        match leaves {
            Leaves::Replaced => assert!(named.is_empty(), "{named:?}"),
            Leaves::Lost => {
                assert_eq!(named, [("in/before.txt", Some(link.id.as_str()))]);
                assert!(orders.drive().unwrap().get("in/before.txt").is_err(), "nobody has decided yet");
                assert_eq!(orders.take_held(&waiting[0].id).unwrap(), "in/before.txt");
            }
        }
        assert_eq!(orders.drive().unwrap().get("in/before.txt").unwrap(), b"an order", "{leaves:?}");
    }
}

/// He set his clock back, or she was away for longer than the code worked: her own clock says that it is over, and somebody has to press.
#[test]
fn whoever_comes_after_the_last_day_waits_for_a_press() {
    let (computer, place) = (Computer::new(), TempDir::new("team-place"));
    let (workspace, found) = shared(&computer, &place);
    let ben = workspace.people[1].id.clone();
    let made = work(&computer.job(&place, Call::Invite { person: ben }, Some(found.file.clone()), Vec::new(), 1_001)).unwrap().code.unwrap();
    work(&Computer::new().job(&place, Call::Join { code: made.code.clone(), account: "ben-key".to_string() }, None, Vec::new(), 1_002)).unwrap();
    for (now, vouched) in [(made.until, Vouched::Yes), (made.until + 1, Vouched::No)] {
        let look = work(&computer.job(&place, Call::Look, Some(found.file.clone()), Vec::new(), now)).unwrap();
        assert_eq!(look.arrivals.iter().map(|one| one.vouched).collect::<Vec<_>>(), [vouched], "{now}");
    }
}

/// A group below one that somebody removed meanwhile cannot be. The rest of what the person here did holds.
#[test]
fn one_change_that_cannot_be_is_undone_alone() {
    let (computer, place) = (Computer::new(), TempDir::new("team-place"));
    let (workspace, found) = shared(&computer, &place);
    let (mut other, limits, actor) = (workspace.clone(), Limits::default(), workspace.people[0].id.clone());
    other.servers[0].name = "Website".to_string();
    let c = GroupCtx { actor: &actor, today: 1, limits: &limits };
    let sales = other.create_group(&c, "Sales", GroupKind::Team, None).unwrap().id;
    let north = other.create_group(&c, "North", GroupKind::Team, Some(&sales)).unwrap().id;
    let is_of_sales = |change: &Change| change.id == sales || change.id.starts_with(&format!("{sales}|"));
    let send: Vec<Change> = found.file.state.changes(&other).into_iter().filter(|change| !is_of_sales(change)).collect();
    let after = work(&computer.job(&place, Call::Look, Some(found.file), send.clone(), 1_001)).unwrap();
    assert_eq!((after.problem.clone(), after.sent.len()), (None, send.len()));
    assert!(after.undone.iter().any(|one| one.key == (team::Kind::Group, north.clone()) && one.name == "North"));
    assert!(after.undone.iter().all(|one| one.why == Words::new("azworkspace-team-gone")), "{:?}", after.undone);
    assert_eq!(after.file.state.name_of(&(team::Kind::Server, workspace.servers[0].id.clone())), "Website");
    assert!(after.file.state.refused.is_empty(), "nothing was signed that does not count");
}

/// One code, one person: the one of before ends, and nobody is invited who is not in the list or is in already.
#[test]
fn a_code_is_for_a_person_of_the_list() {
    let (computer, place) = (Computer::new(), TempDir::new("team-place"));
    let (workspace, found) = shared(&computer, &place);
    let ben = workspace.people[1].id.clone();
    let invite = |person: &str| work(&computer.job(&place, Call::Invite { person: person.to_string() }, Some(found.file.clone()), Vec::new(), 1_001)).unwrap();
    let first = invite(&ben);
    assert!(first.code.is_some() && first.codes.len() == 1);
    let second = invite(&ben);
    assert_eq!((second.codes.len(), second.problem.clone()), (1, None));
    let join = |made: &Made| Computer::new().job(&place, Call::Join { code: made.code.clone(), account: "ben-key".to_string() }, None, Vec::new(), 1_002);
    let why = work(&join(&first.code.unwrap())).map(|_| ()).unwrap_err();
    assert!(matches!(&why, Stop::Code { state: CodeState::TakenBack, .. }), "{why:?}");
    assert!(work(&join(&second.code.unwrap())).unwrap().waits);
    for person in ["person-90", workspace.people[0].id.as_str()] {
        assert_eq!(invite(person).problem, Some(Stop::NotExpected(person.to_string())));
    }
    let third = invite(&ben);
    assert_eq!(third.arrivals.len(), 1);
}
