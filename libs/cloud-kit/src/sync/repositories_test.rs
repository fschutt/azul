use azul_storage::testing::TempDir;

use super::*;

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn keys(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(ToString::to_string).collect()
}

fn drive(names: &[&str]) -> RemoteIndex {
    RemoteIndex { files: names.iter().map(|name| (name.to_string(), RemoteFile::default())).collect(), ..RemoteIndex::empty() }
}

fn down(key: &str) -> Action {
    Action::Download { key: key.to_string() }
}

fn up(key: &str) -> Action {
    Action::Upload { key: key.to_string() }
}

/// A computer and a drive before a pass.
struct Bed {
    folder: TempDir,
    here: BTreeSet<String>,
    there: RemoteIndex,
    base: BTreeMap<String, BaseEntry>,
    /// The `config` that the drive answers.
    config: &'static str,
}

impl Bed {
    fn new(here: &[&str], there: &[&str]) -> Bed {
        Bed { folder: TempDir::new("azcloud-repositories"), here: keys(here), there: drive(there), base: BTreeMap::new(), config: "[core]\n\tbare = true\n" }
    }

    /// Lays our `config` into the folder.
    fn with_ours(self, folder: &str) -> Bed {
        self.with_config(folder, &Layout::default().text())
    }

    fn with_config(self, folder: &str, text: &str) -> Bed {
        std::fs::create_dir_all(self.folder.path().join(folder)).unwrap();
        std::fs::write(self.folder.path().join(folder).join("config"), text).unwrap();
        self
    }

    fn knows(mut self, names: &[&str]) -> Bed {
        self.base = names.iter().map(|name| (name.to_string(), BaseEntry::default())).collect();
        self
    }

    /// What stays in the plan, and the rows of the report.
    fn held(&self, mut files: Vec<Action>, mut folders: Vec<FolderAction>) -> (Vec<Action>, Vec<FolderAction>, Vec<(Code, String)>) {
        let tree = Root::open(self.folder.path()).unwrap();
        let fetch = |_: &str, _: &RemoteFile| Ok(self.config.as_bytes().to_vec());
        let mut report = SyncReport::default();
        let mut places = Places::new(&tree, self.here.clone(), &self.there, &fetch);
        places.hold_files(&mut files, &self.base, true, &mut report);
        places.hold_folders(&mut folders, &mut report);
        (files, folders, report.problems.into_iter().map(|problem| (problem.code, problem.key)).collect())
    }

    fn files(&self, files: Vec<Action>) -> (Vec<Action>, Vec<(Code, String)>) {
        let (files, _, told) = self.held(files, Vec::new());
        (files, told)
    }
}

fn told(code: Code, key: &str) -> Vec<(Code, String)> {
    vec![(code, key.to_string())]
}

#[test]
fn of_a_repository_under_another_name_only_the_data_comes() {
    let pack = format!("a/b/objects/pack/pack-{COMMIT}.pack");
    let names = ["a/b/HEAD", "a/b/config", "a/b/hooks/update", "a/b/info/attributes", "a/b/objects/info/alternates", pack.as_str(), "a/b/refs/heads/main", "a/c.txt", "HEAD"];
    let (stay, rows) = Bed::new(&[], &names).files(names.iter().map(|name| down(name)).collect());
    assert_eq!(stay, [down("a/b/HEAD"), down(&pack), down("a/b/refs/heads/main"), down("a/c.txt"), down("HEAD")]);
    assert_eq!(rows, told(Code::RepositorySettings, "a/b"));
}

#[test]
fn a_repository_that_needs_an_unknown_extension_stays_on_the_drive() {
    let names = ["p/HEAD", "p/config", "p/objects/x", "p/refs/heads/main"];
    let bed = Bed { config: "[extensions]\n\trefstorage = reftable\n", ..Bed::new(&[], &names) };
    assert_eq!(bed.files(names.iter().map(|name| down(name)).collect()), (Vec::new(), told(Code::RepositoryHeld, "p")));
}

/// The folder came as one with ordinary files. Then the drive brings what makes it a repository.
#[test]
fn settings_that_lie_here_already_get_no_data() {
    for here in [["b", "b/hooks", "b/hooks/post-update"].as_slice(), &["b", "b/config"], &["b/objects", "b/objects/info/alternates"], &["b/objects/x", "b/refs/y"]] {
        let (stay, rows) = Bed::new(here, &["b/HEAD", "b/objects/x", "b/refs/heads/main"]).files(vec![down("b/HEAD"), down("b/refs/heads/main"), down("c.txt")]);
        assert_eq!((stay, rows), (vec![down("c.txt")], told(Code::RepositoryHeld, "b")), "{here:?}");
    }
}

/// A pass that was stopped has written our `config`. Every other one came as an ordinary file, also one with our first line.
#[test]
fn only_our_whole_config_lets_the_data_come() {
    let ours = Layout::default().text();
    let foreign = format!("{ours}\tfsmonitor = touch started\n");
    for (config, comes) in [(&ours, true), (&foreign, false)] {
        // without `objects` the folder is no repository, and nothing in it is held
        let bed = Bed::new(&["b", "b/config"], &["b/HEAD", "b/objects/x", "b/refs/heads/main"]).with_config("b", config).knows(&["b/objects/x", "b/refs/heads/main"]);
        let (stay, rows) = bed.files(vec![down("b/HEAD")]);
        let want = if comes { (vec![down("b/HEAD")], Vec::new()) } else { (Vec::new(), told(Code::RepositoryHeld, "b")) };
        assert_eq!((stay, rows), want, "{config}");
        // the same for one file that is opened from the cloud
        let tree = Root::open(bed.folder.path()).unwrap();
        let fetch = |_: &str, _: &RemoteFile| Ok(bed.config.as_bytes().to_vec());
        let mut places = Places::new(&tree, bed.here.clone(), &bed.there, &fetch);
        let opened = places.open_one("b/HEAD", &names::Policy::here(names::Volume::default()), &bed.base);
        assert_eq!(opened.is_ok(), comes, "{config}: {opened:?}");
        assert_eq!(&std::fs::read_to_string(bed.folder.path().join("b/config")).unwrap(), config);
    }
}

/// The settings are what somebody else would change in a repository of the person.
#[test]
fn an_own_repository_goes_up_as_a_whole_and_takes_only_data() {
    let own = ["p.git/HEAD", "p.git/config", "p.git/hooks/update", "p.git/objects/x", "p.git/refs/heads/main"];
    let goes = vec![up("p.git/config"), up("p.git/hooks/update"), down("p.git/refs/heads/next")];
    let copy = Action::Conflict { key: "p.git/HEAD".to_string(), copy: "p.git/HEAD (2)".to_string() };
    let mut plan = goes.clone();
    plan.extend([down("p.git/hooks/post-update"), copy]);
    let (stay, rows) = Bed::new(&own, &own).files(plan);
    assert_eq!(stay, goes);
    assert_eq!(rows, [(Code::RepositoryHeld, "p.git/HEAD".to_string()), (Code::RepositorySettings, "p.git".to_string())]);
}

/// Our `config` never goes up over the original one.
#[test]
fn of_a_repository_that_came_here_only_the_data_goes_up() {
    let here = ["p.git", "p.git/HEAD", "p.git/config", "p.git/hooks/update", "p.git/objects/x", "p.git/refs/heads/main"];
    let config = Action::Conflict { key: "p.git/config".to_string(), copy: "p.git/config (2)".to_string() };
    let removed = Action::DeleteRemote { key: "p.git/hooks/post-update".to_string() };
    let bed = Bed::new(&here, &["p.git/HEAD", "p.git/config"]).with_ours("p.git");
    let (stay, rows) = bed.files(vec![config, up("p.git/hooks/update"), up("p.git/config"), removed, up("p.git/refs/heads/main")]);
    assert_eq!(stay, [up("p.git/refs/heads/main")]);
    assert_eq!(rows, told(Code::RepositorySettings, "p.git"));
}

#[test]
fn a_copy_of_such_a_repository_goes_up_with_our_config() {
    let here = ["p2", "p2/HEAD", "p2/config", "p2/objects/x", "p2/refs/heads/main"];
    let bed = Bed::new(&here, &[]).with_ours("p2");
    assert_eq!(bed.files(vec![up("p2/HEAD"), up("p2/config")]), (vec![up("p2/HEAD"), up("p2/config")], Vec::new()));
}

#[test]
fn our_config_goes_with_a_repository_that_was_deleted_on_the_drive() {
    let here = ["p", "p/HEAD", "p/config", "p/objects/x", "p/refs/heads/main"];
    let bed = Bed::new(&here, &[]).with_ours("p").knows(&["p/HEAD", "p/refs/heads/main"]);
    let gone = |key: &str| Action::DeleteLocal { key: key.to_string() };
    let (stay, _) = bed.files(vec![gone("p/HEAD"), up("p/config"), gone("p/refs/heads/main")]);
    assert_eq!(stay, [gone("p/HEAD"), gone("p/config"), gone("p/refs/heads/main")]);
}

/// Without it `config` and `hooks` would come here as ordinary files one pass later.
#[test]
fn a_repository_that_the_person_deletes_here_goes_from_the_drive_as_a_whole() {
    let names = ["p/HEAD", "p/config", "p/hooks/update", "p/objects/x", "p/refs/heads/main"];
    let bed = Bed::new(&["other.txt"], &names).knows(&["p/HEAD", "p/refs/heads/main"]);
    let gone = |key: &str| Action::DeleteRemote { key: key.to_string() };
    let plan = vec![gone("p/HEAD"), down("p/config"), down("p/hooks/update"), gone("p/refs/heads/main")];
    let all = vec![gone("p/HEAD"), gone("p/config"), gone("p/hooks/update"), gone("p/refs/heads/main")];
    assert_eq!(bed.files(plan.clone()), (all, Vec::new()));
    // one file less is no deleted folder
    let part = Bed::new(&["p/objects/x"], &names).knows(&["p/HEAD"]).files(plan).0;
    assert_eq!(part, [gone("p/HEAD"), gone("p/refs/heads/main")]);
}

#[test]
fn folders_come_with_the_data_and_no_others() {
    let make = |key: &str| FolderAction::Make { key: key.to_string(), id: String::new() };
    let bed = Bed::new(&["c"], &["b/HEAD", "b/objects/x", "b/refs/heads/main"]);
    let (_, stay, rows) = bed.held(Vec::new(), vec![make("b"), make("b/hooks"), make("b/objects/pack"), make("b/objects/info"), make("b/refs/tags"), make("c/hooks")]);
    assert_eq!(stay, [make("b"), make("b/objects/pack"), make("b/refs/tags"), make("c/hooks")]);
    assert_eq!(rows, told(Code::RepositorySettings, "b"));
    // An empty `refs` would complete the one that lies here.
    let bed = Bed::new(&["b/HEAD", "b/objects"], &["b/refs/heads/main"]);
    let (files, stay, rows) = bed.held(vec![down("b/refs/heads/main")], vec![make("b/refs"), make("b")]);
    assert_eq!((files, stay, rows), (Vec::new(), vec![make("b")], told(Code::RepositoryHeld, "b")));
}

/// Somebody writes to the drive while a pass runs, or this disk takes another name for the one of the repository: what lies in the folder now counts, and not
/// what the scan found.
#[test]
fn a_repository_gets_no_head_beside_what_came_since_the_scan() {
    let object = format!("p/objects/ab/{}", &COMMIT[..38]);
    for late in ["hooks/pre-receive", "commondir", "config.worktree", "info/attributes", "objects/info/alternates", "HEAD"] {
        let bed = Bed::new(&["p"], &["p/HEAD", "p/config", object.as_str(), "p/refs/heads/main"]).knows(&[object.as_str(), "p/refs/heads/main"]);
        let path = bed.folder.path().join("p").join(late);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "of somebody else").unwrap();
        let tree = Root::open(bed.folder.path()).unwrap();
        let fetch = |_: &str, _: &RemoteFile| Ok(bed.config.as_bytes().to_vec());
        let mut places = Places::new(&tree, bed.here.clone(), &bed.there, &fetch);
        let opened = places.open_one("p/HEAD", &names::Policy::here(names::Volume::default()), &bed.base);
        assert!(opened.is_err(), "{late}");
        assert!(!bed.folder.path().join("p/refs").exists() && !bed.folder.path().join("p/config").exists(), "{late}: nothing was begun");
    }
}

/// A branch without its objects, and a `HEAD` without its branches, wait for the next pass.
#[test]
fn head_comes_last() {
    let object = format!("p/objects/ab/{}", &COMMIT[..38]);
    let mut bed = Bed::new(&["p"], &["p/HEAD", "p/config", object.as_str(), "p/refs/heads/main"]);
    let tree = Root::open(bed.folder.path()).unwrap();
    let policy = names::Policy::here(names::Volume::default());
    let fetch = |_: &str, _: &RemoteFile| Ok(b"[core]\n\tfsmonitor = x\n".to_vec());
    for (known, refs, head) in [(Vec::new(), false, false), (vec![object.as_str()], true, false), (vec![object.as_str(), "p/refs/heads/main"], true, true)] {
        bed = bed.knows(&known);
        let mut places = Places::new(&tree, bed.here.clone(), &bed.there, &fetch);
        assert_eq!(places.open_one("p/refs/heads/main", &policy, &bed.base).is_ok(), refs, "{known:?}");
        assert_eq!(places.open_one("p/HEAD", &policy, &bed.base).is_ok(), head, "{known:?}");
        assert!(places.open_one("p/config", &policy, &bed.base).is_err());
        assert_eq!(bed.folder.path().join("p/config").exists(), head, "our config comes right before HEAD");
    }
    assert_eq!(std::fs::read_to_string(bed.folder.path().join("p/config")).unwrap(), Layout::default().text());
    assert!(bed.folder.path().join("p/refs").is_dir());
}
