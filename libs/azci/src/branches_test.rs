use std::{fs, process::Command};

use super::*;
use crate::scratch::Scratch;

/// The ci.yml of the repository: an azci.json names jobs that are there, `build` and `lint`.
pub(crate) static WORKFLOW: &str = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps: [{run: make}]\n  lint:\n    runs-on: ubuntu-latest\n    steps: [{run: make lint}]\n";

/// A server (a repository in a folder), a clone of it and the store of azci.
pub(crate) struct Bed {
    pub(crate) root: Scratch,
}

fn git(at: &Path, words: &[&str]) -> String {
    let out = Command::new("git").arg("-C").arg(at).args(["-c", "user.name=Ann", "-c", "user.email=ann@example.com", "-c", "commit.gpgsign=false"]).args(words).output().unwrap();
    assert!(out.status.success(), "{words:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

impl Bed {
    pub(crate) fn new(name: &str) -> Bed {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-branches-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("server")).unwrap();
        let bed = Bed { root: Scratch::new(path.canonicalize().unwrap()) };
        bed.server(&["init", "-q", "-b", "main"]);
        bed.workflow(WORKFLOW);
        // as the servers of the world have it
        ["uploadpack.allowFilter", "uploadpack.allowAnySHA1InWant"].iter().for_each(|name| drop(bed.server(&["config", name, "true"])));
        bed
    }

    pub(crate) fn store(&self) -> PathBuf {
        self.root.join("store")
    }

    /// The folder of the clone.
    pub(crate) fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    pub(crate) fn address(&self) -> String {
        self.root.join("server").display().to_string()
    }

    pub(crate) fn server(&self, words: &[&str]) -> String {
        git(&self.root.join("server"), words)
    }

    pub(crate) fn clone_it(&self) {
        git(&self.root, &["clone", "-q", &self.address(), "work"]);
    }

    /// A clone with an option that leaves something out.
    pub(crate) fn clone_by(&self, how: &str) {
        git(&self.root, &["clone", "-q", how, &format!("file://{}", self.address()), "work"]);
    }

    pub(crate) fn in_work(&self, words: &[&str]) -> String {
        git(&self.work(), words)
    }

    /// The next commit at the server has this ci.yml.
    pub(crate) fn workflow(&self, text: &str) {
        let folder = self.root.join("server/.github/workflows");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("ci.yml"), text).unwrap();
    }

    /// A commit on the branch that the server has checked out. `json` is its azci.json.
    pub(crate) fn commit(&self, json: Option<&str>) -> String {
        let (server, before) = (self.root.join("server"), fs::read_to_string(self.root.join("server/count")).unwrap_or_default());
        fs::write(server.join("count"), before + "one\n").unwrap();
        match json {
            Some(text) => fs::write(server.join(azci_json::NAME), text).unwrap(),
            None => drop(fs::remove_file(server.join(azci_json::NAME))),
        }
        self.server(&["add", "-A"]);
        self.server(&["commit", "-q", "-m", "one more"]);
        self.server(&["rev-parse", "HEAD"])
    }

    pub(crate) fn branches(&self) -> Branches {
        Branches::of_clone(&self.store(), &self.work()).unwrap()
    }

    /// The branches after a fetch of `main` and of those that `more` names.
    pub(crate) fn fetched(&self, more: &[&str]) -> Branches {
        let mut branches = self.branches();
        assert_eq!(branches.refresh(None, "main", &strings(more)), Ok("main".to_string()));
        branches
    }
}

pub(crate) fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|one| (*one).to_string()).collect()
}

/// An azci.json that opens these hosts for the job `build`.
pub(crate) use crate::azci_json::tests::opening as json;

fn side(names: &[&str]) -> Result<Stands, String> {
    Ok(Stands::Side(strings(names)))
}

#[test]
fn a_commit_is_where_the_server_has_it_and_no_name_in_the_clone_changes_that() {
    let bed = Bed::new("names");
    let first = bed.commit(None);
    bed.clone_it();
    assert_eq!(bed.branches().main_there(), Ok("main".to_string()));
    assert_eq!(bed.branches().stands(&first, "main", &[]), side(&["main"]), "nothing was fetched yet");
    assert_eq!(bed.fetched(&[]).stands(&first, "main", &[]), Ok(Stands::Main));
    // a commit that only the clone has, under every name that a job or a fork could give it
    bed.in_work(&["commit", "-q", "--allow-empty", "-m", "own"]);
    let own = bed.in_work(&["rev-parse", "HEAD"]);
    bed.in_work(&["update-ref", "refs/remotes/origin/main", &own]);
    bed.in_work(&["update-ref", "refs/remotes/origin/release/1", &own]);
    bed.in_work(&["branch", "release/1", &own]);
    bed.in_work(&["tag", "main", &own]);
    assert_eq!(bed.fetched(&["release/*"]).stands(&own, "main", &strings(&["release/*"])), side(&["main", "release/*"]));
    assert_eq!(bed.branches().stands("not-a-commit", "main", &[]), side(&["main"]));
}

#[test]
fn a_branch_that_a_line_names_gives_secrets_and_one_beside_it_does_not() {
    let bed = Bed::new("named");
    bed.commit(None);
    bed.server(&["checkout", "-q", "-b", "release/1"]);
    let released = bed.commit(None);
    bed.server(&["checkout", "-q", "-b", "topic"]);
    let topic = bed.commit(None);
    bed.server(&["checkout", "-q", "main"]);
    bed.clone_it();
    let more = strings(&["release/*"]);
    let branches = bed.fetched(&["release/*"]);
    assert_eq!(branches.stands(&released, "main", &more), Ok(Stands::Named("release/1".to_string())));
    assert_eq!(branches.stands(&topic, "main", &more), side(&["main", "release/*"]));
    // the line is gone: what was fetched for it goes too
    let branches = bed.fetched(&[]);
    assert_eq!((branches.tip("release/1"), branches.stands(&released, "main", &more)), (Ok(None), side(&["main", "release/*"])));
}

#[test]
fn whoever_pushes_branches_does_not_take_the_secrets_of_the_main_one_away() {
    let bed = Bed::new("many");
    let first = bed.commit(None);
    bed.server(&["checkout", "-q", "-b", "release/1"]);
    let released = bed.commit(None);
    bed.server(&["branch", &format!("release/{}", "n".repeat(LONGEST_NAME)), &first]);
    bed.server(&["checkout", "-q", "main"]);
    bed.clone_it();
    let more = strings(&["release/*"]);
    let stands = || {
        let branches = bed.fetched(&["release/*"]);
        (branches.stands(&first, "main", &more).unwrap(), branches.stands(&released, "main", &more).unwrap())
    };
    assert_eq!(stands(), (Stands::Main, Stands::Named("release/1".to_string())), "a name that is too long for a file is left out");
    for n in 0..MOST_BRANCHES {
        bed.server(&["update-ref", &format!("refs/heads/release/x{n}"), &released]);
    }
    assert_eq!(stands(), (Stands::Main, Stands::NotKnown(Unseen::TooMany(MOST_BRANCHES + 1))));
}

#[test]
fn a_commit_that_was_taken_off_the_branch_is_not_on_it() {
    let bed = Bed::new("rewritten");
    let first = bed.commit(None);
    let second = bed.commit(None);
    bed.clone_it();
    assert_eq!(bed.fetched(&[]).stands(&second, "main", &[]), Ok(Stands::Main));
    bed.server(&["reset", "-q", "--hard", &first]);
    let branches = bed.fetched(&[]);
    assert_eq!((branches.stands(&second, "main", &[]), branches.stands(&first, "main", &[])), (side(&["main"]), Ok(Stands::Main)));
}

#[test]
fn a_server_that_does_not_answer_is_said_and_what_was_fetched_stays() {
    let bed = Bed::new("silent");
    let first = bed.commit(None);
    bed.clone_it();
    assert_eq!(bed.branches().refresh(None, "trunk", &[]), Err(Unseen::NoMain("trunk".to_string())));
    let tip = |branches: &Branches| branches.tip("main").unwrap();
    let mut never = bed.branches();
    fs::rename(bed.root.join("server"), bed.root.join("gone")).unwrap();
    assert!(matches!(never.refresh(None, "main", &[]), Err(Unseen::NoWay(_))) && never.main_there().is_err() && tip(&never).is_none());
    // for an approval the last fetch of the person will do
    assert_eq!((never.last_fetched(), tip(&never)), (Ok("main".to_string()), Some(first)));
}

#[test]
fn each_change_of_azci_json_is_seen_also_on_the_side_of_a_merge() {
    let bed = Bed::new("changes");
    let first = bed.commit(Some(&json(&["a.example", "b.example"])));
    bed.server(&["checkout", "-q", "-b", "topic"]);
    bed.commit(Some(&json(&["a.example"])));
    bed.server(&["checkout", "-q", "main"]);
    // the merge takes the file of main as it was
    bed.server(&["merge", "-q", "--no-ff", "-s", "ours", "-m", "merge", "topic"]);
    bed.clone_it();
    let branches = bed.fetched(&[]);
    let tip = branches.tip("main").unwrap().unwrap();
    let changes = branches.changes(&first, &tip).unwrap();
    let hosts = |file: &Option<File>| file.as_ref().unwrap().asks.len();
    assert!(changes.iter().any(|(before, after)| (hosts(before), hosts(after)) == (2, 1)), "{changes:?}");
    assert_eq!(hosts(&branches.file_at(&tip).unwrap()), 2);
    assert_eq!(branches.changed_by(&tip).unwrap().unwrap().1, "Ann");
    assert!(branches.changes(&tip, &tip).unwrap().is_empty());
}

#[test]
fn a_file_that_cannot_be_read_and_one_that_is_not_there_are_told_apart() {
    let bed = Bed::new("unread");
    let none = bed.commit(None);
    let broken = bed.commit(Some("{"));
    bed.server(&["rm", "-q", azci_json::NAME]);
    std::os::unix::fs::symlink("count", bed.root.join("server").join(azci_json::NAME)).unwrap();
    bed.server(&["add", "-A"]);
    bed.server(&["commit", "-q", "-m", "a link"]);
    let link = bed.server(&["rev-parse", "HEAD"]);
    bed.clone_it();
    let branches = bed.fetched(&[]);
    assert_eq!(branches.file_at(&none), Ok(Some(File::default())));
    assert_eq!((branches.file_at(&broken), branches.file_at(&link)), (Ok(None), Ok(None)));
    assert_eq!(branches.changes(&none, &link).unwrap(), [(Some(File::default()), None), (None, None)]);
}

#[test]
fn a_machine_without_a_clone_fetches_the_same_and_knows_the_files_of_a_commit() {
    let bed = Bed::new("alone");
    let first = bed.commit(Some(&json(&["a.example"])));
    std::os::unix::fs::symlink("count", bed.root.join("server/link")).unwrap();
    fs::create_dir_all(bed.root.join("server/folder")).unwrap();
    fs::write(bed.root.join("server/folder/x"), "x").unwrap();
    let tip = bed.commit(Some(&json(&["b.example"])));
    bed.clone_it();
    let address = bed.address();
    let of_address = || Branches::of_address(&bed.store(), "github.com/acme/site", &tip).unwrap();
    let mut alone = of_address();
    assert_eq!(alone.refresh(None, "main", &[]), Err(Unseen::NoAddress));
    assert_eq!(alone.refresh(Some(&address), "main", &[]), Ok("main".to_string()));
    alone.ready_to_count(Some(&address), &first, "main").unwrap();
    let alone = of_address();
    assert_eq!((alone.stands(&first, "main", &[]), alone.stands(&"0".repeat(40), "main", &[])), (Ok(Stands::Main), side(&["main"])));
    assert_eq!(alone.changes(&first, &tip), bed.fetched(&[]).changes(&first, &tip));

    let job = bed.root.join("job");
    bed.in_work(&["checkout-index", "-a", &format!("--prefix={}/", job.display())]);
    let is_whole = || alone.has_files_of(Some(&address), &job, &tip).unwrap();
    assert!(is_whole());
    assert!(!alone.has_files_of(Some(&address), &job, &first).unwrap(), "the files of another commit");
    fs::write(job.join("more"), "x").unwrap();
    assert!(!is_whole(), "one file too many");
    fs::remove_file(job.join("more")).unwrap();
    fs::write(job.join("folder/x"), "y").unwrap();
    assert!(!is_whole(), "another text of the same length");
    fs::write(job.join("folder/x"), "x").unwrap();
    fs::remove_file(job.join("link")).unwrap();
    assert!(!is_whole(), "one file is missing");
    std::os::unix::fs::symlink("folder", job.join("link")).unwrap();
    assert!(!is_whole(), "a link to somewhere else");
}

#[test]
fn the_files_of_a_submodule_are_compared_and_no_program_of_it_starts() {
    let bed = Bed::new("submodule");
    let part = bed.root.join("part");
    fs::create_dir_all(&part).unwrap();
    git(&part, &["init", "-q", "-b", "main"]);
    fs::write(part.join("x"), "one\n").unwrap();
    fs::write(part.join(".gitattributes"), "* filter=x\n").unwrap();
    git(&part, &["add", "-A"]);
    git(&part, &["commit", "-q", "-m", "part"]);
    bed.commit(None);
    let allowed = ["-c", "protocol.file.allow=always", "submodule", "--quiet"];
    bed.server(&[&allowed[..], &["add", part.to_str().unwrap(), "part"]].concat());
    let tip = bed.commit(None);
    bed.clone_it();
    let branches = bed.fetched(&[]);
    let is_whole = || branches.keeps_files_of(&bed.work(), &tip);
    assert_eq!(is_whole(), Ok(true), "a submodule that was not fetched");
    bed.in_work(&[&allowed[..], &["update", "--init"]].concat());
    assert_eq!(is_whole(), Ok(true));
    // the settings of the submodule name a program, and git would ask it about a file that has another time
    let (inner, marker) = (bed.work().join("part"), bed.root.join("started"));
    git(&inner, &["config", "filter.x.clean", &format!("touch '{}'; cat", marker.display())]);
    let later = std::time::SystemTime::now() + Duration::from_secs(60);
    fs::File::options().write(true).open(inner.join("x")).unwrap().set_modified(later).unwrap();
    assert_eq!(is_whole(), Ok(true));
    assert!(!marker.exists());
    fs::write(inner.join("x"), "two\n").unwrap();
    assert_eq!(is_whole(), Ok(false), "a file of the submodule is another one");
    // the index of the submodule can say that it is the same
    git(&inner, &["update-index", "--assume-unchanged", "x"]);
    assert_eq!(is_whole(), Ok(false));
    fs::write(inner.join("x"), "one\n").unwrap();
    assert_eq!(is_whole(), Ok(true));
    fs::rename(inner.join(".git"), bed.root.join("taken")).unwrap();
    assert_eq!(is_whole(), Ok(false), "files that belong to no commit");
}

#[test]
fn a_repository_from_nowhere_has_its_own_branches() {
    let bed = Bed::new("own");
    let first = bed.commit(None);
    let mut branches = Branches::of_clone(&bed.store(), &bed.root.join("server")).unwrap();
    assert_eq!((branches.main_there(), branches.refresh(None, "main", &[])), (Ok("main".to_string()), Ok("main".to_string())));
    assert_eq!(branches.stands(&first, "main", &[]), Ok(Stands::Main));
    bed.server(&["checkout", "-q", "-b", "topic"]);
    let topic = bed.commit(None);
    assert_eq!(Branches::of_clone(&bed.store(), &bed.root.join("server")).unwrap().stands(&topic, "main", &[]), side(&["main"]));
}

#[test]
fn the_name_of_a_branch_comes_back_out_of_its_ref() {
    for name in ["main", "release/1", "a%2Fb", "a%b/c"] {
        let full = ref_of(Kept::InClone, name);
        assert_eq!((full.matches('/').count(), name_of(&full)), (3, Some(name.to_string())), "{full}");
    }
}

#[test]
fn only_two_places_give_secrets() {
    let gives = |stands: Stands| stands.gives_secrets();
    assert!(gives(Stands::Main) && gives(Stands::Named("release/1".to_string())));
    for stands in [Stands::Side(Vec::new()), Stands::Pull, Stands::Files, Stands::Shut(Shut::NoRecord), Stands::NotKnown(Unseen::NoAddress)] {
        assert!(!gives(stands.clone()), "{stands}");
    }
}
