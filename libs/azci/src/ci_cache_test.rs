use std::process::Command;

use super::*;
use crate::scratch::Scratch;
use crate::standing::KeptFor;
use crate::{ci_run::{CacheUse, Fate, Final}, end::{Agreed, Cause, HadBegun, Left, Silent}};

fn c(n: u64) -> Code {
    Code::from_value(n).unwrap()
}

fn scratch(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-ci-cache-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path)
}

fn put(root: &Path, name: &str, text: &str) {
    let file = root.join(name);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, text).unwrap();
}

fn entry(id: &str, needs: &[&str]) -> Entry {
    Entry {
        file: PathBuf::from("/r/.github/workflows/a.yml"),
        key: id.to_string(),
        cell: id.to_string(),
        stays: None,
        id: id.to_string(),
        needs: needs.iter().map(ToString::to_string).collect(),
        always: false,
        fate: Fate::Run,
        tools: Vec::new(),
        tool_marks: vec!["jq 1.7 patched".to_string()],
        caches: Vec::new(),
        cacheable: true,
        reads: Reads::Whole,
        print: None,
        secrets: Vec::new(),
        targets: Vec::new(),
        pages: None,
    }
}

fn files(list: &[(&str, &str)]) -> BTreeMap<String, String> {
    list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

fn tree() -> Tree {
    Tree::of(files(&[("src/main.rs", "b:1"), ("Cargo.lock", "b:2"), (".github/workflows/a.yml", "b:3"), (".github/workflows/b.yml", "b:4")]))
}

// ---------------------------------------------------------------------------------------------------------------
// the print

#[test]
fn a_job_reads_its_own_workflow_file_and_not_the_others() {
    let base = tree();
    let other = Tree::of(files(&[("src/main.rs", "b:1"), ("Cargo.lock", "b:2"), (".github/workflows/a.yml", "b:3"), (".github/workflows/b.yml", "b:CHANGED")]));
    assert_eq!(base.digest_for(".github/workflows/a.yml", &Reads::Whole), other.digest_for(".github/workflows/a.yml", &Reads::Whole));
    assert_ne!(base.digest_for(".github/workflows/b.yml", &Reads::Whole), other.digest_for(".github/workflows/b.yml", &Reads::Whole));
    let source = Tree::of(files(&[("src/main.rs", "b:CHANGED"), ("Cargo.lock", "b:2"), (".github/workflows/a.yml", "b:3"), (".github/workflows/b.yml", "b:4")]));
    assert_ne!(base.digest_for(".github/workflows/a.yml", &Reads::Whole), source.digest_for(".github/workflows/a.yml", &Reads::Whole));
    assert_eq!(base.digest_for("x.yml", &Reads::Whole).len(), 64);
}

#[test]
fn a_workflow_name_is_the_path_below_the_checkout() {
    assert_eq!(workflow_name(Path::new("/r/.github/workflows/a.yml"), Path::new("/r")), ".github/workflows/a.yml");
    assert_eq!(workflow_name(Path::new("./.github/workflows/a.yml"), Path::new("/r")), ".github/workflows/a.yml");
    assert_eq!(workflow_name(Path::new("/elsewhere/a.yml"), Path::new("/r")), "/elsewhere/a.yml");
}

fn print_of(entries: &[Entry], at: usize, tree: &Tree, engine: &str) -> Option<String> {
    prints(entries, tree, Path::new("/r"), engine, &|_| "push --as refs/heads/main".to_string()).remove(at)
}

#[test]
fn the_print_changes_with_the_files_the_tools_the_engine_and_the_jobs_it_needs() {
    let entries = vec![entry("build", &[]), entry("test", &["build"])];
    let base = prints(&entries, &tree(), Path::new("/r"), "azci 1 wasmer 6", &|_| "push --as refs/heads/main".to_string());
    assert!(base.iter().all(Option::is_some));
    assert_eq!(base, prints(&entries, &tree(), Path::new("/r"), "azci 1 wasmer 6", &|_| "push --as refs/heads/main".to_string()), "the same input, the same print");
    assert_ne!(base[0], base[1]);
    // the engine
    assert_ne!(print_of(&entries, 0, &tree(), "azci 2 wasmer 6"), base[0]);
    // the files
    let changed = Tree::of(files(&[("src/main.rs", "b:9"), ("Cargo.lock", "b:2"), (".github/workflows/a.yml", "b:3")]));
    assert_ne!(print_of(&entries, 0, &changed, "azci 1 wasmer 6"), base[0]);
    // a tool of another version or state
    let mut tooled = entries.clone();
    tooled[0].tool_marks = vec!["jq 1.8 patched".to_string()];
    let after = prints(&tooled, &tree(), Path::new("/r"), "azci 1 wasmer 6", &|_| "push --as refs/heads/main".to_string());
    assert_ne!(after[0], base[0]);
    assert_ne!(after[1], base[1], "a job that needs a changed job is changed too");
    // the jobs of the same file that are not needed do not matter
    let mut more = entries.clone();
    more.push(entry("lint", &[]));
    assert_eq!(prints(&more, &tree(), Path::new("/r"), "azci 1 wasmer 6", &|_| "push --as refs/heads/main".to_string())[..2], base[..]);
}

#[test]
fn a_job_that_passed_for_a_branch_is_another_job_for_a_tag_and_for_another_event() {
    let entries = vec![entry("build", &[])];
    let of = |event: Option<&str>, at: Option<RunRef>| prints(&entries, &tree(), Path::new("/r"), "e", &|_| about(event, at.as_ref())).remove(0).unwrap();
    let at = |full: &str| Some(RunRef::parse(full).unwrap());
    let pull = |base: &str| Some(at("refs/pull/7/merge").unwrap().between(Some(base), Some("topic")).unwrap());
    let all = [
        of(Some("push"), at("refs/heads/topic")),
        of(Some("push"), at("refs/heads/master")),
        of(Some("push"), at("refs/tags/master")),
        of(Some("workflow_dispatch"), at("refs/heads/master")),
        of(Some("push"), None),
        of(None, None),
        of(Some("pull_request"), pull("master")),
        of(Some("pull_request"), pull("other")),
    ];
    assert_eq!(all.iter().collect::<std::collections::BTreeSet<_>>().len(), all.len());
    assert_eq!(all[1], of(Some("push"), at("refs/heads/master")), "the same commit on the same branch is the same job");
}

#[test]
fn a_pass_of_another_build_of_the_shell_or_the_engine_is_not_remembered() {
    let mark = mark_of(Some("sha384:aaaaaaaaaaaaaaaaaaaa"), &["sha384:bbbbbbbbbbbbbbbbbbbb", "sha384:cccccccccccccccccccc"], "file");
    assert_ne!(mark, mark_of(Some("sha384:aaaaaaaaaaaaaaaa0000"), &["sha384:bbbbbbbbbbbbbbb0bbbb", "sha384:cccccccccccccccccccc"], "file"), "the shell");
    assert_ne!(mark, mark_of(Some("sha384:aaaaaaaaaaaaaaa0aaaa"), &["sha384:bbbbbbbbbbbbbbbbbbbb", "sha384:cccccccccccccccccccc"], "file"), "the engine");
    assert_ne!(mark, mark_of(None, &["sha384:bbbbbbbbbbbbbbbbbbbb", "sha384:cccccccccccccccccccc"], "file"), "no engine is pinned");
    // a Wasmer of one's own: another file or another build is another engine, and one that is not there is never the same
    let dir = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-own-engine-{}", std::process::id())));
    fs::create_dir_all(&dir).unwrap();
    let (one, two) = (dir.join("one"), dir.join("two"));
    fs::write(&one, "a build").unwrap();
    fs::write(&two, "a build").unwrap();
    let before = own_engine(&one);
    assert_eq!(before, own_engine(&one));
    assert_ne!(before, own_engine(&two));
    fs::write(&one, "another build").unwrap();
    assert_ne!(before, own_engine(&one));
    assert_ne!(own_engine(&dir.join("none")), own_engine(&dir.join("none")));
    // what a job runs with is in the mark of this program
    for base in &crate::tool_use::BASE {
        assert!(engine_mark().contains(&base.digest["sha384:".len()..][..16]), "{}", engine_mark());
    }
}

#[test]
fn a_job_that_may_not_be_left_out_has_no_print_and_neither_has_a_job_that_needs_it() {
    let mut publish = entry("publish", &[]);
    publish.cacheable = false;
    let entries = vec![publish, entry("after", &["publish"]), entry("test", &[])];
    let out = prints(&entries, &tree(), Path::new("/r"), "e", &|_| "push --as refs/heads/main".to_string());
    assert_eq!((out[0].is_some(), out[1].is_some(), out[2].is_some()), (false, false, true));
    // a job that does not run has none
    let mut skipped = entry("s", &[]);
    skipped.fate = Fate::Skip("it publishes".to_string());
    assert!(prints(&[skipped], &tree(), Path::new("/r"), "e", &|_| "push --as refs/heads/main".to_string())[0].is_none());
    // a job that needs one that is not in the run has none
    assert!(prints(&[entry("t", &["missing"])], &tree(), Path::new("/r"), "e", &|_| "push --as refs/heads/main".to_string())[0].is_none());
}

#[test]
fn the_print_of_a_job_after_an_unread_call_is_absent() {
    let mut call = entry("call", &[]);
    call.fate = Fate::Block("it calls x.yml, whose jobs are not in this run: that file is not read".to_string());
    let entries = vec![call, entry("after", &["call"])];
    let out = prints(&entries, &tree(), Path::new("/r"), "e", &|_| "push --as refs/heads/main".to_string());
    assert!(out[0].is_none() && out[1].is_none());
}

#[test]
fn the_files_of_a_checkout_are_known_by_their_content() {
    let root = scratch("tree");
    let git = |args: &[&str]| {
        let out = Command::new("git").arg("-C").arg(&root).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    };
    git(&["init", "-q"]);
    put(&root, "src/main.rs", "fn main() {}");
    put(&root, ".github/workflows/a.yml", "jobs: {}");
    put(&root, ".github/workflows/b.yml", "jobs: {}");
    git(&["add", "-A"]);
    let flow = ".github/workflows/a.yml";
    let first = Tree::read(&root).unwrap();
    assert_eq!(first, Tree::read(&root).unwrap());
    // a file that is changed and not added
    put(&root, "src/main.rs", "fn main() { 1; }");
    let edited = Tree::read(&root).unwrap();
    assert_ne!(edited.digest_for(flow, &Reads::Whole), first.digest_for(flow, &Reads::Whole));
    // a file that is not tracked, and one that is ignored
    put(&root, "src/new.rs", "x");
    let added = Tree::read(&root).unwrap();
    assert_ne!(added.digest_for(flow, &Reads::Whole), edited.digest_for(flow, &Reads::Whole));
    put(&root, ".gitignore", "ignored.txt\n");
    let with_ignore = Tree::read(&root).unwrap();
    put(&root, "ignored.txt", "x");
    assert_eq!(Tree::read(&root).unwrap(), with_ignore, "an ignored file is not read by a job");
    // the other workflow file
    put(&root, ".github/workflows/b.yml", "jobs: {x: 1}");
    let other = Tree::read(&root).unwrap();
    assert_eq!(other.digest_for(flow, &Reads::Whole), with_ignore.digest_for(flow, &Reads::Whole));
    assert_ne!(other.digest_for(".github/workflows/b.yml", &Reads::Whole), with_ignore.digest_for(".github/workflows/b.yml", &Reads::Whole));
    // a file that was removed from the folder
    fs::remove_file(root.join("src/new.rs")).unwrap();
    assert_ne!(Tree::read(&root).unwrap().digest_for(flow, &Reads::Whole), other.digest_for(flow, &Reads::Whole));
}

/// A pass is remembered under the files that the job had. Each change here gives a job other files, and the length or the bytes alone do not show it.
#[test]
fn a_change_that_the_length_or_the_bytes_do_not_show_is_a_change() {
    let root = scratch("quiet-change");
    let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&root).args(args).status().unwrap().success(), "git {args:?}");
    let print = || Tree::read(&root).unwrap().digest_for(".github/workflows/a.yml", &Reads::Whole);
    git(&["init", "-q"]);
    put(&root, "build.sh", "true");
    git(&["add", "-A"]);

    // a file that is too long to be read each time
    let long = |first: &str, second: u64| {
        put(&root, "long.bin", first);
        let file = fs::OpenOptions::new().write(true).open(root.join("long.bin")).unwrap();
        file.set_len(MOST_FILE_BYTES + 1).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(second)).unwrap();
        print()
    };
    let before = long("a", 1_700_000_000);
    assert_eq!(before, print());
    assert_ne!(before, long("b", 1_700_000_001), "the same length and other bytes");
    fs::remove_file(root.join("long.bin")).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let mode = |bits: u32| fs::set_permissions(root.join("build.sh"), fs::Permissions::from_mode(bits)).unwrap();
        let plain = print();
        mode(0o755);
        let may_run = print();
        assert_ne!(plain, may_run, "a script that may be run now, not added");
        git(&["add", "-A"]);
        let added = print();
        assert_ne!(plain, added, "a script that may be run now, added");
        mode(0o644);
        assert_ne!(added, print(), "a script that may not be run any more");
        mode(0o755);

        // two files with the same bytes, and a link that leads to the one and then to the other
        put(&root, "a/text", "same");
        put(&root, "b/text", "same");
        symlink("a/text", root.join("link")).unwrap();
        let first = print();
        fs::remove_file(root.join("link")).unwrap();
        symlink("b/text", root.join("link")).unwrap();
        assert_ne!(first, print(), "a link that leads to another file");
    }
}

/// Each change of such a file would look like the one before, and the job would be left out as unchanged.
#[cfg(unix)]
#[test]
fn a_changed_file_that_cannot_be_read_is_told_and_no_job_is_left_out() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("unreadable");
    assert!(Command::new("git").args(["init", "-q"]).arg(&root).status().unwrap().success());
    put(&root, "closed.txt", "x");
    fs::set_permissions(root.join("closed.txt"), fs::Permissions::from_mode(0o000)).unwrap();
    // SAFETY: only asks for a number. The administrator reads every file, and then the file has a print like any other.
    match (Tree::read(&root), unsafe { libc::geteuid() }) {
        (read, 0) => assert!(read.is_ok()),
        (read, _) => {
            let why = read.unwrap_err();
            assert!(why.contains("closed.txt"), "{why}");
        }
    }
}

/// Both files would have the name with the stand-in, and a change in the first would leave out the job as unchanged.
#[cfg(target_os = "linux")]
#[test]
fn two_names_that_are_not_utf_8_are_no_reason_to_leave_out_a_job() {
    let root = scratch("odd-bytes");
    let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&root).args(args).status().unwrap().success(), "git {args:?}");
    git(&["init", "-q"]);
    for name in [b"\xfe.txt", b"\xff.txt"] {
        fs::write(root.join(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(name)), "x").unwrap();
    }
    assert!(Tree::read(&root).unwrap_err().contains("\\xfe.txt"), "not known to git");
    git(&["add", "-A"]);
    assert!(Tree::read(&root).unwrap_err().contains("\\xfe.txt"), "known to git");
}

#[test]
fn a_folder_that_is_not_a_checkout_says_so() {
    let root = scratch("nogit");
    let why = Tree::read(&root.join("missing")).unwrap_err();
    assert!(why.ends_with("missing is in no git repository"), "{why}");
}

// ---------------------------------------------------------------------------------------------------------------
// the memory on disk

fn shelf_in(root: &Path) -> Shelf {
    Shelf::of(root, None, "github.com/acme/site", &KeptFor::Main)
}

fn files_in(name: &str) -> (Files, Scratch) {
    let root = scratch(name);
    let files = Files { dir: root.join("memory"), run: Some(c(10)), run_dir: root.join("run"), dircache: shelf_in(&root), here: "here".to_string(), at_start: None };
    for id in ["build", "lint"] {
        put(&root, &format!("{}/logs/{id}.log", c(10)), "it passed");
    }
    (files, root)
}

fn passed(job: u64, art: Option<PathBuf>) -> Done {
    Done { seconds: 12, job: Some(c(job)), node: "here".to_string(), art, ..Done::without_running(Final::Passed) }
}

fn printed(id: &str) -> Entry {
    Entry { print: Some(format!("print-of-{id}")), ..entry(id, &[]) }
}

#[test]
fn a_job_that_passed_is_recalled_on_the_node_that_ran_it() {
    let (memory, _root) = files_in("recall");
    let build = printed("build");
    assert_eq!(memory.recall("here", &build), None);
    memory.remember("here", &build, &passed(11, None));
    let recalled = memory.recall("here", &build).unwrap();
    assert_eq!((recalled.run, recalled.job, recalled.seconds, recalled.art.clone()), (c(10), Some(c(11)), 12, None));
    assert_eq!(memory.recall("box", &build), None, "another node has not run it");
    assert_eq!(memory.recall("here", &printed("test")), None, "another print is another job");
    assert_eq!(memory.recall("here", &entry("build", &[])), None, "a job without a print is never recalled");
    // what the pass rested on is remembered with it
    for basis in [Basis::default(), Basis { approximated: true, ..Basis::default() }, Basis { assumed: true, ..Basis::default() }] {
        memory.remember("here", &build, &Done { basis, ..passed(11, None) });
        assert_eq!(memory.recall("here", &build).unwrap().basis, basis);
    }
    // a record that does not say it is none
    let record = fs::read_dir(memory.of_node("here")).unwrap().flatten().map(|entry| entry.path()).find(|path| path.file_name().unwrap().to_string_lossy().starts_with("print-")).unwrap();
    let text = fs::read_to_string(&record).unwrap();
    fs::write(&record, text.lines().filter(|line| !line.starts_with("approximated=")).map(|line| format!("{line}\n")).collect::<String>()).unwrap();
    assert_eq!(memory.recall("here", &build), None);
}

#[test]
fn a_job_that_failed_or_has_no_print_is_not_remembered() {
    let (memory, _root) = files_in("forget");
    let build = printed("build");
    let left = vec![Left { number: Some(4), step: "Publish".to_string(), cause: Cause::Publishes, what: "npm publish".to_string(), agreed: Agreed::No }];
    // every end but a pass: a second run would call what never ran unchanged
    for end in [
        Final::Partly(left),
        Final::Failed("step 1".to_string()),
        Final::TimedOut("5 minutes".to_string()),
        Final::Cancelled,
        Final::Lost("box".to_string()),
        Final::StoppedAnswering(Silent { machine: "box".to_string(), last_ms: None, began: HadBegun::NotKnown, why: "no answer".to_string() }),
        Final::Skipped("its if".to_string()),
        Final::LeftOut(Cause::OnlyOnGitHub, "a service".to_string()),
        Final::Blocked("no machine".to_string()),
    ] {
        let word = end.word();
        memory.remember("here", &build, &Done { end, ..passed(11, None) });
        assert_eq!(memory.recall("here", &build), None, "{word}");
    }
    memory.remember("here", &entry("lint", &[]), &passed(12, None));
    assert_eq!(memory.last_node(&entry("lint", &[])), None);
    let (none, _root) = files_in("forget-plan");
    let plan_only = Files { run: None, ..none };
    plan_only.remember("here", &build, &passed(11, None));
    assert_eq!(plan_only.recall("here", &build), None, "a plan that is only shown remembers no job");
}

#[test]
fn what_a_job_uploaded_must_still_be_there_to_be_recalled_and_is_linked_into_the_run() {
    let (memory, root) = files_in("art");
    let art = root.join("old-run/art/build");
    put(&art, "bin/tool", "program");
    let build = printed("build");
    memory.remember("here", &build, &passed(11, Some(art.clone())));
    let recalled = memory.recall("here", &build).unwrap();
    assert_eq!(recalled.art, Some(art.clone()));
    memory.adopt(&build, &recalled).unwrap();
    assert_eq!(fs::read_to_string(memory.run_dir.join("art/build/bin/tool")).unwrap(), "program");
    memory.adopt(&build, &recalled).unwrap();
    // a job that uploaded no file has no folder to link
    let lint = printed("lint");
    memory.remember("here", &lint, &passed(12, None));
    let recalled = memory.recall("here", &lint).unwrap();
    memory.adopt(&lint, &recalled).unwrap();
    assert!(!memory.run_dir.join("art/lint").exists());
    // the log comes along at once
    assert_eq!(fs::read_to_string(memory.run_dir.join("logs/lint.log")).unwrap(), "it passed");
    // the folder is gone: the job is run again
    fs::remove_dir_all(&art).unwrap();
    assert_eq!(memory.recall("here", &build), None);
    // so is one whose log was cleaned up
    fs::remove_file(root.join(format!("{}/logs/lint.log", c(10)))).unwrap();
    assert_eq!(memory.recall("here", &lint), None);
    // and one whose log goes between the two calls
    fs::remove_file(memory.run_dir.join("logs/lint.log")).unwrap();
    assert!(memory.adopt(&lint, &recalled).unwrap_err().contains("is gone"));
}

#[test]
fn the_node_that_ran_a_job_last_is_known_by_its_file_and_id() {
    let (memory, _root) = files_in("last");
    let build = printed("build");
    assert_eq!(memory.last_node(&build), None);
    memory.remember("box", &build, &passed(11, None));
    assert_eq!(memory.last_node(&build), Some("box".to_string()));
    std::thread::sleep(std::time::Duration::from_millis(30));
    memory.remember("here", &build, &passed(12, None));
    assert_eq!(memory.last_node(&build), Some("here".to_string()));
    assert_eq!(memory.last_node(&printed("test")), None);
    let mut other_file = build.clone();
    other_file.file = PathBuf::from("/r/.github/workflows/b.yml");
    assert_eq!(memory.last_node(&other_file), None, "the same id in another file is another job");
}

#[test]
fn the_oldest_records_of_a_node_go_when_there_are_too_many() {
    let (memory, _root) = files_in("trim");
    let dir = memory.of_node("here");
    fs::create_dir_all(&dir).unwrap();
    for n in 0..MOST_RECORDS + 3 {
        fs::write(dir.join(format!("print-{n}")), "run=x\n").unwrap();
    }
    memory.remember("here", &printed("build"), &passed(11, None));
    let left = fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("print-")).count();
    assert_eq!(left, MOST_RECORDS);
    assert!(memory.recall("here", &printed("build")).is_some(), "the newest record stays");
}

#[test]
fn the_directory_caches_of_a_job_are_looked_up_on_the_node_that_has_them() {
    let (memory, root) = files_in("hits");
    let work = root.join("work");
    put(&work, "deps/a", "x");
    memory.dircache.save(&Ok(crate::file_worker::Worker::locked()), "deps-1", &["deps".to_string()], &work, 1 << 20).unwrap();
    let mut build = printed("build");
    build.caches = vec![
        CacheUse { key: "deps-1".to_string(), restore_keys: Vec::new(), paths: vec!["deps".to_string()] },
        CacheUse { key: "deps-2".to_string(), restore_keys: vec!["deps-".to_string()], paths: vec!["deps".to_string()] },
        CacheUse { key: "other".to_string(), restore_keys: Vec::new(), paths: vec!["deps".to_string()] },
    ];
    let hits = memory.dir_hits("here", &build);
    assert_eq!(hits, vec![("deps-1".to_string(), Hit::Exact), ("deps-2".to_string(), Hit::Prefix("deps-1".to_string())), ("other".to_string(), Hit::Miss)]);
    assert!(memory.dir_hits("box", &build).is_empty(), "the directory cache of another node is not looked into");
}

// ---------------------------------------------------------------------------------------------------------------
// where a job goes

#[derive(Default)]
struct Fake {
    last: Option<String>,
    hits: BTreeMap<String, Vec<(String, Hit)>>,
}

impl Memory for Fake {
    fn recall(&self, _: &str, _: &Entry) -> Option<Recalled> {
        None
    }

    fn adopt(&self, _: &Entry, _: &Recalled) -> Result<(), String> {
        Ok(())
    }

    fn remember(&self, _: &str, _: &Entry, _: &Done) {}

    fn last_node(&self, _: &Entry) -> Option<String> {
        self.last.clone()
    }

    fn dir_hits(&self, node: &str, _: &Entry) -> Vec<(String, Hit)> {
        self.hits.get(node).cloned().unwrap_or_default()
    }
}

#[test]
fn a_node_with_the_cache_of_a_job_knows_it_better_than_the_one_that_ran_it_last() {
    let build = entry("build", &[]);
    let mut memory = Fake::default();
    let known = |memory: &Fake| ["a", "b", "c"].map(|node| knows(memory, &build, node));
    assert_eq!(known(&memory), [0, 0, 0]);
    memory.last = Some("c".to_string());
    assert_eq!(known(&memory), [0, 0, 1], "the node that ran it last");
    memory.hits.insert("b".to_string(), vec![("k".to_string(), Hit::Prefix("k0".to_string()))]);
    assert_eq!(known(&memory), [0, 2, 1], "a restore key beats the last run");
    memory.hits.insert("a".to_string(), vec![("k".to_string(), Hit::Exact)]);
    assert_eq!(known(&memory), [4, 2, 1], "an exact key beats a restore key");
    memory.hits.insert("a".to_string(), vec![("k".to_string(), Hit::Miss)]);
    assert_eq!(known(&memory), [0, 2, 1], "a miss is no cache");
}

#[test]
fn the_words_for_the_caches_a_job_would_find() {
    assert_eq!(hits_word(&[]), "");
    assert_eq!(hits_word(&[("a".to_string(), Hit::Exact)]), "dir cache hit");
    assert_eq!(hits_word(&[("a".to_string(), Hit::Prefix("b".to_string()))]), "dir cache: restore key");
    assert_eq!(hits_word(&[("a".to_string(), Hit::Miss), ("b".to_string(), Hit::Miss)]), "dir cache miss");
    assert_eq!(hits_word(&[("a".to_string(), Hit::Exact), ("b".to_string(), Hit::Miss)]), "dir cache hit, dir cache miss");
}

// ---------------------------------------------------------------------------------------------------------------
// what a job line says

#[test]
fn the_caches_of_a_job_are_told_from_its_log_and_its_report() {
    let log = "tools: copied jq 1.7\ntools: this run uses jq 1.7\ntools: this run uses curl 8\n\
               jq:main: the cache of Wasmer has it\ncurl:main: the compiled module for x86_64 (cpu) is in the cache of Wasmer\n\
               curl:other: the store has no compiled module for x86_64: the engine compiles it when it first starts\n\
               coreutils: the store has no compiled module for x86_64, for 101 of its 102 programs: the engine compiles each when it first starts\n\
               curl:other: the engine compiled it\nsomething else\n";
    let report = serde_json::json!({"caches": [{"key": "deps-1", "what": "hit: 5 bytes restored"}, {"key": "t", "what": "miss; saved 7 bytes"}]});
    assert_eq!(
        cache_note(log, &report),
        "tools 2, 1 fetched; modules 1 cached, 1 from the store, 1 compiled; dir cache deps-1: hit: 5 bytes restored; dir cache t: miss; saved 7 bytes"
    );
    let long = serde_json::json!({"caches": [{"key": "deps-0123456789abcdef0123456789abcdef", "what": "miss"}]});
    assert_eq!(cache_note("", &long), "dir cache deps-0123456789abcdef012...: miss");
    assert_eq!(cache_note("", &serde_json::Value::Null), "");
    assert_eq!(cache_note("a line\n", &serde_json::json!({"caches": []})), "");
}

// ---------------------------------------------------------------------------------------------------------------
// the files a job reads

#[test]
fn a_job_that_takes_no_checkout_does_not_read_the_files() {
    let flow = ".github/workflows/a.yml";
    let base = tree();
    let changed = Tree::of(files(&[("src/main.rs", "b:CHANGED"), ("Cargo.lock", "b:2"), (".github/workflows/a.yml", "b:3"), (".github/workflows/b.yml", "b:4")]));
    assert_eq!(base.digest_for(flow, &Reads::NoFile), changed.digest_for(flow, &Reads::NoFile));
    assert_ne!(base.digest_for(flow, &Reads::NoFile), base.digest_for(flow, &Reads::Whole));
    // its own workflow file still counts
    let own = Tree::of(files(&[("src/main.rs", "b:1"), ("Cargo.lock", "b:2"), (".github/workflows/a.yml", "b:CHANGED")]));
    assert_ne!(base.digest_for(flow, &Reads::NoFile), own.digest_for(flow, &Reads::NoFile));
}

#[test]
fn a_sparse_checkout_reads_its_paths_and_the_files_of_the_top_folder() {
    let flow = ".github/workflows/a.yml";
    let make = |main: &str, doc: &str, root: &str| {
        Tree::of(files(&[("src/main.rs", main), ("docs/guide/a.md", doc), ("Cargo.lock", root), (".github/workflows/a.yml", "b:3")]))
    };
    let reads = Reads::Paths(vec!["src".to_string(), "docs/guide/".to_string()]);
    let base = make("b:1", "b:1", "b:1");
    assert_eq!(base.digest_for(flow, &reads), make("b:1", "b:1", "b:1").digest_for(flow, &reads));
    assert_ne!(base.digest_for(flow, &reads), make("b:2", "b:1", "b:1").digest_for(flow, &reads), "a file below a named folder");
    assert_ne!(base.digest_for(flow, &reads), make("b:1", "b:2", "b:1").digest_for(flow, &reads), "a folder with a trailing slash");
    assert_ne!(base.digest_for(flow, &reads), make("b:1", "b:1", "b:2").digest_for(flow, &reads), "a file of the top folder");
    let other = Tree::of(files(&[("src/main.rs", "b:1"), ("docs/guide/a.md", "b:1"), ("docs/other.md", "b:9"), ("Cargo.lock", "b:1"), (".github/workflows/a.yml", "b:3")]));
    assert_eq!(base.digest_for(flow, &reads), other.digest_for(flow, &reads), "a file elsewhere");
    // a folder name is not a prefix of another name
    let near = Tree::of(files(&[("src/main.rs", "b:1"), ("docs/guide/a.md", "b:1"), ("srcx/lib.rs", "b:9"), ("Cargo.lock", "b:1"), (".github/workflows/a.yml", "b:3")]));
    assert_eq!(base.digest_for(flow, &reads), near.digest_for(flow, &reads));
}

#[test]
fn the_print_of_a_job_follows_the_files_it_reads() {
    let mut build = entry("build", &[]);
    let mut aggregate = entry("gate", &[]);
    aggregate.reads = Reads::NoFile;
    build.reads = Reads::Whole;
    let entries = vec![build, aggregate];
    let before = prints(&entries, &tree(), Path::new("/r"), "e", &|_| "push --as refs/heads/main".to_string());
    let changed = Tree::of(files(&[("src/main.rs", "b:CHANGED"), ("Cargo.lock", "b:2"), (".github/workflows/a.yml", "b:3"), (".github/workflows/b.yml", "b:4")]));
    let after = prints(&entries, &changed, Path::new("/r"), "e", &|_| "push --as refs/heads/main".to_string());
    assert_ne!(before[0], after[0], "the job that reads the checkout is changed");
    assert_eq!(before[1], after[1], "the job that reads no file is not");
}

#[test]
fn a_pass_is_not_remembered_when_the_files_were_edited_during_the_run() {
    let root = crate::scratch::Scratch::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-edited-{}", std::process::id())));
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| assert!(Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap().status.success(), "git {args:?}");
    git(&["init", "-q"]);
    fs::write(repo.join("a.txt"), "broken").unwrap();
    git(&["add", "a.txt"]);
    let at_start = Some((repo.clone(), Tree::read(&repo).unwrap()));
    let files = Files { dir: root.join("memory"), run: Some(Code::from_value(10).unwrap()), run_dir: root.join("run"), dircache: shelf_in(&root), here: "here".to_string(), at_start };
    put(&root, &format!("{}/logs/build.log", c(10)), "it passed");
    let build = printed("build");
    let passed = Done::without_running(Final::Passed);
    // the person repairs the file while the run goes on, and the job passes with it
    fs::write(repo.join("a.txt"), "repaired").unwrap();
    files.remember("here", &build, &passed);
    assert_eq!(files.recall("here", &build), None, "the print is the one of the broken file");
    fs::write(repo.join("a.txt"), "broken").unwrap();
    files.remember("here", &build, &passed);
    assert!(files.recall("here", &build).is_some());
}

#[test]
fn the_mark_of_a_build_is_the_same_on_every_system() {
    let pins = crate::runtime::pins();
    assert_eq!(pins.split(' ').count(), 3, "{pins}");
    assert!(pins.split(' ').all(|pin| pin.starts_with("sha384:")), "{pins}");
    assert!(engine_mark().contains(env!("CARGO_PKG_VERSION")));
}
