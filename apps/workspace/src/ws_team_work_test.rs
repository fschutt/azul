use azul_storage::{keyring::MemoryKeyring, testing::TempDir};
use azworkspace_core::admin_model::{self, Workspace};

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
    assert_eq!(work(&job).map(|_| ()).unwrap_err().key, "azworkspace-team-place-taken");
    let gone = Job { place: Place::Folder("/azworkspace-test-no-such-folder".to_string()), ..job };
    assert_eq!(work(&gone).map(|_| ()).unwrap_err().key, "azworkspace-team-no-folder");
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
    assert_eq!(work(&join(&first.code.unwrap())).map(|_| ()).unwrap_err().key, "azworkspace-team-code-bad");
    assert!(work(&join(&second.code.unwrap())).unwrap().waits);
    for address in ["nobody@example.org", workspace.people[0].address().as_str()] {
        assert_eq!(invite(address).problem.map(|words| words.key).as_deref(), Some("azworkspace-team-not-expected"), "{address}");
    }
    let third = invite(&ben);
    assert_eq!(third.arrivals.len(), 1);
}
