use super::*;
use crate::{git::tests::plain_git, scratch::Scratch};

const REPO: &str = "alice/shop";

/// A folder with the clone `repo` of [`REPO`]: `main` with the commits "one" and "two", and `offer` with a file that was never published.
struct Bed {
    base: Scratch,
    repo: PathBuf,
}

impl Bed {
    fn new(name: &str) -> Bed {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-own-commit-{name}-{}", std::process::id()));
        // drop: what a test before this one left; without it the next line says so
        let _ = fs::remove_dir_all(&base);
        private::make_folder(&base).unwrap();
        let base = Scratch::new(base.canonicalize().unwrap());
        let repo = base.join("repo");
        fs::create_dir(&repo).unwrap();
        plain_git(&repo, &["init", "-q", "-b", "main"]);
        let bed = Bed { base, repo };
        bed.commit("text", "one");
        bed.commit("text", "two");
        plain_git(&bed.repo, &["checkout", "-q", "-b", "offer"]);
        bed.commit("offer", "the price for acme");
        plain_git(&bed.repo, &["checkout", "-q", "main"]);
        bed
    }

    fn commit(&self, file: &str, text: &str) {
        fs::write(self.repo.join(file), text).unwrap();
        plain_git(&self.repo, &["add", "-A"]);
        plain_git(&self.repo, &["commit", "-q", "-m", text]);
    }

    fn id(&self, name: &str) -> String {
        plain_git(&self.repo, &["rev-parse", name]).trim().to_string()
    }

    fn copied(&self, sha: &str, history: History) -> Result<Copied, String> {
        Copied::of(&self.base, REPO, &git::Source::here(&self.repo).unwrap(), sha, history, &mut |_| {})
    }
}

/// All objects that git finds in a repository, by their ids.
fn objects_in(repository: &Path) -> Vec<String> {
    git::line(git::own(repository, None).args(["cat-file", "--batch-all-objects", "--batch-check=%(objectname)"])).unwrap().lines().map(str::to_string).collect()
}

#[test]
fn a_job_gets_its_commit_and_no_object_of_a_branch_that_was_never_published() {
    let bed = Bed::new("hidden");
    let (one, two, offer) = (bed.id("main~1"), bed.id("main"), bed.id("offer"));
    let (price, text, before) = (bed.id("offer:offer"), bed.id("main:text"), bed.id("main~1:text"));

    let copied = bed.copied(&two, History::OneCommit).unwrap();
    let there = objects_in(copied.repository());
    assert!(there.contains(&two) && there.contains(&text), "{there:?}");
    for (name, id) in [("the other branch", &offer), ("its file", &price), ("the commit before", &one), ("a file that was replaced", &before)] {
        assert!(!there.contains(id), "{name} is in the copy");
    }
    // nothing leads back to the clone
    assert!(fs::symlink_metadata(copied.repository().join("objects/info/alternates")).is_err());

    // act: the job asks for the history, as `fetch-depth: 0` does; the other branch is no part of it
    let whole = bed.copied(&two, History::Whole).unwrap();
    let there = objects_in(whole.repository());
    assert!([&one, &two, &text, &before].iter().all(|id| there.contains(id)), "{there:?}");
    assert!(!there.contains(&offer) && !there.contains(&price), "{there:?}");
    assert_ne!(whole.repository(), copied.repository());
}

#[test]
fn a_clone_with_a_cut_history_gives_what_it_has() {
    let bed = Bed::new("cut");
    let cut = bed.base.join("cut");
    let from = format!("file://{}", bed.repo.display());
    plain_git(&bed.base, &["clone", "-q", "--depth=1", "--branch", "main", &from, cut.to_str().unwrap()]);
    let two = bed.id("main");
    let whole = Copied::of(&bed.base, REPO, &git::Source::here(&cut).unwrap(), &two, History::Whole, &mut |_| {}).unwrap();
    assert_eq!(fs::read_to_string(whole.repository().join("shallow")).unwrap().trim(), two);
}

#[test]
fn one_copy_serves_all_jobs_of_a_commit_and_the_oldest_go_but_for_those_that_a_job_reads() {
    let bed = Bed::new("many");
    let mut said = Vec::new();
    let two = bed.id("main");
    let clone = git::Source::here(&bed.repo).unwrap();
    let first = Copied::of(&bed.base, REPO, &clone, &two, History::OneCommit, &mut |line| said.push(line.to_string())).unwrap();
    let second = Copied::of(&bed.base, REPO, &clone, &two, History::OneCommit, &mut |line| said.push(line.to_string())).unwrap();
    assert_eq!((first.repository(), said.len()), (second.repository(), 1), "{said:?}");
    drop(second);

    let unused = bed.copied(&bed.id("main~1"), History::OneCommit).unwrap().repository().to_path_buf();
    // what is left when azci ends in the middle of a copy
    let half = bed.base.join(COMMITS).join(format!("{REPO}{HALF}").replace('/', "--"));
    fs::create_dir(&half).unwrap();
    for number in 0..=MOST_COPIES {
        bed.commit("text", &format!("more {number}"));
        drop(bed.copied(&bed.id("main"), History::OneCommit).unwrap());
    }
    assert!(!half.exists());
    assert!(first.repository().join("HEAD").is_file(), "a job reads it");
    // a program that another test starts has the open lock until its exec: the copy goes with a later job
    let until = Instant::now() + Duration::from_secs(20);
    for number in 0.. {
        if !unused.exists() {
            break;
        }
        assert!(Instant::now() < until, "a copy that nobody reads stays");
        bed.commit("text", &format!("again {number}"));
        drop(bed.copied(&bed.id("main"), History::OneCommit).unwrap());
    }
}

#[test]
fn a_commit_that_the_clone_does_not_have_leaves_no_copy() {
    let bed = Bed::new("none");
    let none = "1".repeat(40);
    assert!(bed.copied(&none, History::OneCommit).unwrap_err().contains("is not copied out of the clone"));
    assert!(bed.copied(&none, History::OneCommit).is_err(), "nor the second time");
}
