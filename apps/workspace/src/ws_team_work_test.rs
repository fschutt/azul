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
        Job { call, place: Place::Folder(place.path().display().to_string()), file, send, service: None, keyring: self.keys.clone(), dir: self.dir.path().to_path_buf(), drives: None, now }
    }
}

/// The example workspace, shared by Anna, its owner.
fn shared(computer: &Computer, place: &TempDir) -> (Workspace, Found) {
    let mut workspace = admin_model::sample();
    workspace.runners.settings.push(azworkspace_core::runners::RunnerSetting::new(&workspace.servers[0].id.clone()));
    let name = workspace.people[0].address();
    let send = Team::default().changes(&workspace);
    let job = computer.job(place, Call::Share { name, account: "anna-key".to_string() }, None, send.clone(), 1_000);
    let found = work(&job).unwrap();
    assert!(found.undone.is_empty() && found.problem.is_none(), "{:?} {:?}", found.undone, found.problem);
    Team::default().merge(&found.file.state, &send, &mut workspace);
    (workspace, found)
}

#[test]
fn the_one_who_shares_is_in_the_list_first() {
    let (computer, place) = (Computer::new(), TempDir::new("team-place"));
    let (workspace, found) = shared(&computer, &place);
    assert_eq!(found.file.me(), Some((workspace.people[0].address(), Role::Owner)));
    assert_eq!((workspace.people[0].member.as_deref(), workspace.people[0].account.as_deref()), (Some(found.file.member.as_str()), Some("anna-key")));
    assert!(found.file.state.changes(&workspace).is_empty(), "nothing is left to say");
    // once more: the same space, and nothing new
    let again = work(&computer.job(&place, Call::Look, Some(found.file.clone()), Vec::new(), 1_001)).unwrap();
    assert_eq!((again.file.state.read, again.computers.len()), (found.file.state.read, 1));
    // another computer finds the place taken
    let other = Computer::new();
    let job = other.job(&place, Call::Share { name: "carla@example.org".to_string(), account: String::new() }, None, Vec::new(), 1_002);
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
    let invite = Call::Invite { address: workspace.people[1].address() };
    let code = work(&computer.job(&place, invite, Some(found.file.clone()), Vec::new(), 1_001)).unwrap().code.unwrap();
    let join = computer.job(&place, Call::Join { code, account: "ben-key".to_string() }, None, Vec::new(), 1_002);
    let his = work(&Job { dir: second.path().to_path_buf(), ..join }).unwrap();
    assert!(his.waits && his.file.member != found.file.member);
    let hers = work(&computer.job(&place, Call::Look, Some(found.file.clone()), Vec::new(), 1_003)).unwrap();
    assert_eq!((hers.file.me(), hers.arrivals.len()), (found.file.me(), 1));
}

/// A group below one that somebody removed meanwhile cannot be. The rest of what the person here did holds.
#[test]
fn one_change_that_cannot_be_is_undone_alone() {
    let (computer, place) = (Computer::new(), TempDir::new("team-place"));
    let (workspace, found) = shared(&computer, &place);
    let (mut other, limits, actor) = (workspace.clone(), Limits::default(), workspace.people[0].address());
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

/// `ci-secrets` on a computer: what somebody wrote into its file does not count, and an old list does not either.
#[test]
fn a_secret_goes_only_where_the_signed_list_says_so_today() {
    let (computer, place) = (Computer::new(), TempDir::new("team-place"));
    let (workspace, found) = shared(&computer, &place);
    let mut ticked = workspace.clone();
    ticked.runners.settings[0].secrets.push("sec-1".to_string());
    let ask = |file: &TeamFile, now: u64| signed_with(computer.dir.path(), file.clone(), &ticked, computer.keys.clone(), now);
    assert!(ask(&found.file, 2_000).unwrap().runners.settings[0].secrets.is_empty());
    // the place does not answer
    let away = place.path().with_extension("away");
    std::fs::rename(place.path(), &away).unwrap();
    assert!(ask(&found.file, 1_000 + LIST_HOLDS_SECS).is_ok());
    assert_eq!(ask(&found.file, 1_001 + LIST_HOLDS_SECS).unwrap_err().key, "azworkspace-team-too-old");
    std::fs::rename(&away, place.path()).unwrap();
    let out = TeamFile { member: "ff".repeat(16), ..found.file };
    assert_eq!(ask(&out, 2_000).unwrap_err().key, "azworkspace-team-not-yours");
}

/// One code, one person: the one of before ends, and nobody is invited who is not in the list or is in already.
#[test]
fn a_code_is_for_a_person_of_the_list() {
    let (computer, place) = (Computer::new(), TempDir::new("team-place"));
    let (workspace, found) = shared(&computer, &place);
    let ben = workspace.people[1].address();
    let invite = |address: &str| work(&computer.job(&place, Call::Invite { address: address.to_string() }, Some(found.file.clone()), Vec::new(), 1_001)).unwrap();
    let first = invite(&ben);
    assert!(first.code.is_some() && first.codes.len() == 1);
    let second = invite(&ben);
    assert_eq!((second.codes.len(), second.problem.clone()), (1, None));
    let join = |code: &Zeroizing<String>| Computer::new().job(&place, Call::Join { code: code.clone(), account: "ben-key".to_string() }, None, Vec::new(), 1_002);
    let why = work(&join(&first.code.unwrap())).map(|_| ()).unwrap_err();
    assert!(matches!(&why, Stop::Said(words) if words.key == "azworkspace-team-code-bad"), "{why:?}");
    assert!(work(&join(&second.code.unwrap())).unwrap().waits);
    for address in ["nobody@example.org", workspace.people[0].address().as_str()] {
        assert_eq!(invite(address).problem.map(|words| words.key).as_deref(), Some("azworkspace-team-not-expected"), "{address}");
    }
    let third = invite(&ben);
    assert_eq!(third.arrivals.len(), 1);
}
