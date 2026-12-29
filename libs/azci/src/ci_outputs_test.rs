use super::*;
use crate::{
    ci_run::Final,
    job::Spec,
    scratch::{Held, Scratch},
};

fn store_in(name: &str) -> Held<Store> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-outputs-{name}-{}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    let root = path.canonicalize().unwrap();
    Held::new(Store { root: root.clone() }, Scratch::new(root))
}

fn run_code() -> Code {
    Code::from_value(77).unwrap()
}

fn entry(id: &str) -> Entry {
    Entry {
        file: PathBuf::from("w.yml"),
        key: id.to_string(),
        cell: id.to_string(),
        stays: None,
        id: id.to_string(),
        needs: Vec::new(),
        always: false,
        fate: crate::ci_run::Fate::Run,
        tools: Vec::new(),
        tool_marks: Vec::new(),
        caches: Vec::new(),
        cacheable: true,
        reads: crate::ci_cache::Reads::Whole,
        print: None,
        secrets: Vec::new(),
        pages: None,
        targets: Vec::new(),
    }
}

/// A run with one job `build` that wrote a log with a secret and two artifacts: `app` with two files, `many` with 150.
fn a_run(store: &Store) -> (PathBuf, Value) {
    let dir = store.root.join("ci").join(run_code().to_string());
    let art = dir.join("art/build");
    for (name, text) in [("app/bin/tool", "tool"), ("app/readme", "read me")] {
        fs::create_dir_all(art.join(name).parent().unwrap()).unwrap();
        fs::write(art.join(name), text).unwrap();
    }
    fs::create_dir_all(art.join("many")).unwrap();
    for n in 0..150 {
        fs::write(art.join(format!("many/{n}.txt")), n.to_string()).unwrap();
    }
    let job = store.create(&Spec::default()).unwrap();
    fs::write(job.log_path(), "token hush-hush here\nlast line").unwrap();
    let notes = store.root.join("notes");
    fs::write(&notes, "tools: this run uses jq\n").unwrap();
    keep_log(&dir, "build", Some(&notes), Some(&job), true);
    let done = Done { job: Some(job.code), node: "box".to_string(), art: Some(art), ..Done::without_running(Final::Passed) };
    let list = write_list(&dir, run_code(), "ci:push", &[entry("build")], &[done], &["hush-hush".to_string()]).unwrap();
    (dir, list)
}

fn fetch(store: &Store, words: &[&str]) -> Result<u8, String> {
    let args: Vec<String> = std::iter::once(run_code().to_string()).chain(words.iter().map(ToString::to_string)).collect();
    command_by(store, &args, &Voucher::Nobody)
}

#[test]
fn a_place_is_a_folder_or_a_folder_of_a_drive() {
    assert_eq!(place_of("drive:ci/logs").unwrap().name(), "drive:ci/logs");
    assert!(matches!(place_of("out").unwrap(), Folder::Disk(path) if path.is_absolute()));
    for bad in ["", "drive:", "drive:/", "drive:../x", "https://example.org/x"] {
        assert!(place_of(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_log_of_a_run_has_its_notes_and_its_steps_and_no_secret() {
    let store = store_in("log");
    let (dir, list) = a_run(&store);
    let log = fs::read_to_string(dir.join("logs/build.log")).unwrap();
    assert_eq!(log, "tools: this run uses jq\ntoken *** here\nlast line");
    assert_eq!(list["jobs"][0]["log"]["s"], log.len() as u64);
}

#[test]
fn a_log_that_was_not_kept_is_missing_for_the_place_and_for_who_asks_for_it() {
    let store = store_in("nolog");
    let (dir, _) = a_run(&store);
    let job = store.create(&Spec::default()).unwrap();
    fs::remove_file(job.log_path()).unwrap();
    keep_log(&dir, "build", None, Some(&job), true);
    assert!(!dir.join("logs/build.log").exists(), "the older copy is no log of this job");
    let done = Done { job: Some(job.code), ..Done::without_running(Final::Passed) };
    let mut list = write_list(&dir, run_code(), "ci:push", &[entry("build")], &[done], &[]).unwrap();
    let place = Folder::Disk(store.root.join("place"));
    assert_eq!(send(&store, &dir, &mut list, Some(&place), None, &Voucher::Nobody), ["the log of build: it was not kept"]);
    assert!(send(&store, &dir, &mut list, None, Some(&place), &Voucher::Nobody).is_empty(), "nobody asked for the logs");
    assert_eq!(fetch(&store, &["--logs", "--to", &store.root.join("got").display().to_string()]).unwrap(), 1);
}

#[test]
fn an_unchanged_job_has_the_log_of_the_run_that_it_passed_in() {
    let store = store_in("unchanged-log");
    let (older, _) = a_run(&store);
    let now = Code::from_value(78).unwrap();
    let dir = older.with_file_name(now.to_string());
    fs::create_dir_all(&dir).unwrap();
    let list = |dir: &Path| write_list(dir, now, "ci:push", &[entry("build")], &[Done::without_running(Final::Unchanged(run_code()))], &[]).unwrap();
    let mut whole = list(&dir);
    let place = Folder::Disk(store.root.join("place"));
    assert_eq!(send(&store, &dir, &mut whole, Some(&place), None, &Voucher::Nobody), Vec::<String>::new());
    let log = fs::read_to_string(store.root.join("place").join(now.to_string()).join("build.log")).unwrap();
    assert_eq!(log, "tools: this run uses jq\ntoken *** here\nlast line");
    assert_eq!(whole["jobs"][0]["log_of"], run_code().to_string());
    // the older run was cleaned up: who asked for the logs is told
    fs::remove_file(older.join("logs/build.log")).unwrap();
    fs::remove_file(dir.join("logs/build.log")).unwrap();
    let mut without = list(&dir);
    let missing = send(&store, &dir, &mut without, Some(&place), None, &Voucher::Nobody);
    assert_eq!(missing, [format!("the log of build: run {} made it and does not have it any more; --no-cache runs the job again", run_code())]);
}

#[test]
fn a_secret_across_the_pieces_of_a_long_line_is_blanked() {
    let store = store_in("longline");
    let (from, to) = (store.root.join("a"), store.root.join("b"));
    let mut text = "x".repeat(LINE_PIECE as usize - 4);
    text.push_str("hush-hush");
    text.push_str(&"y".repeat(50));
    fs::write(&from, &text).unwrap();
    masked_copy(&from, &to, &["hush-hush".to_string()]).unwrap();
    assert_eq!(fs::read_to_string(&to).unwrap(), text.replace("hush-hush", "***"));
}

#[test]
fn what_is_sent_to_a_place_comes_back_whole_on_a_machine_that_never_had_the_run() {
    let store = store_in("roundtrip");
    let (dir, mut list) = a_run(&store);
    let place = Folder::Disk(store.root.join("place"));
    assert_eq!(send(&store, &dir, &mut list, Some(&place), Some(&place), &Voucher::Nobody), Vec::<String>::new());
    let there = store.root.join("place").join(run_code().to_string());
    assert!(there.join("build.log").is_file() && there.join("build/app/bin/tool").is_file());
    assert!(there.join("build/many.tar").is_file() && !there.join("build/many").exists(), "150 files go as one");
    let other = store_in("roundtrip-other");
    let (from, to) = (store.root.join("place").display().to_string(), other.root.join("got"));
    assert_eq!(fetch(&other, &["--from", &from, "--unsigned", "--to", &to.display().to_string()]).unwrap(), 0);
    assert_eq!(fs::read_to_string(to.join("build/app/readme")).unwrap(), "read me");
    assert_eq!(fs::read_to_string(to.join("build/many/149.txt")).unwrap(), "149");
    assert!(!to.join("build.log").exists());
    assert_eq!(fetch(&other, &["--from", &from, "--unsigned", "--logs", "--to", &to.display().to_string()]).unwrap(), 0);
    assert!(fs::read_to_string(to.join("build.log")).unwrap().contains("token ***"));
}

#[test]
fn a_file_that_changed_or_is_gone_is_said_and_the_exit_code_is_1() {
    let store = store_in("changed");
    let (dir, mut list) = a_run(&store);
    let place = Folder::Disk(store.root.join("place"));
    assert!(send(&store, &dir, &mut list, None, Some(&place), &Voucher::Nobody).is_empty());
    let there = store.root.join("place").join(run_code().to_string());
    let to = store.root.join("got").display().to_string();
    // here the files are whole: they are taken from here
    fs::write(there.join("build/app/readme"), "changed").unwrap();
    assert_eq!(fetch(&store, &["--name", "app", "--to", &to]).unwrap(), 0);
    // gone from here, and another file there
    fs::remove_dir_all(dir.join("art")).unwrap();
    assert_eq!(fetch(&store, &["--name", "app", "--to", &to]).unwrap(), 1);
    assert_eq!(fetch(&store, &["--name", "many", "--to", &to]).unwrap(), 0, "the packed one is whole");
    fs::remove_file(there.join("build/many.tar")).unwrap();
    assert_eq!(fetch(&store, &["--name", "many", "--to", &to]).unwrap(), 1);
    assert!(fetch(&store, &["--name", "none", "--to", &to]).unwrap_err().contains("no artifact none"));
}

#[test]
fn a_place_that_cannot_be_written_is_reported_for_every_file() {
    let store = store_in("nowrite");
    let (dir, mut list) = a_run(&store);
    fs::write(store.root.join("file"), "x").unwrap();
    let missing = send(&store, &dir, &mut list, Some(&Folder::Disk(store.root.join("file/below"))), None, &Voucher::Nobody);
    assert!(missing.iter().any(|line| line.starts_with("the log of build:")), "{missing:?}");
    assert!(missing.iter().any(|line| line.starts_with("the list of the files")), "{missing:?}");
}

#[test]
fn a_list_from_elsewhere_cannot_name_a_path_outside() {
    let store = store_in("paths");
    let run = run_code().to_string();
    let place = store.root.join("place");
    let (there, got) = (place.join(&run), store.root.join("below/got"));
    fs::create_dir_all(&there).unwrap();
    let digest = {
        let file = store.root.join("bytes");
        fs::write(&file, "x").unwrap();
        sha384_of(&file).unwrap()
    };
    // each file is where the list says, with the right digest: only the look at the path can refuse it
    for (folder, name, path, stray) in [
        ("../x", "a", "f".to_string(), "below/x/a/f"),
        ("j", "../a", "f".to_string(), "below/got/a/f"),
        ("j", "a", "../../../f".to_string(), "below/f"),
        ("j", "a", "fine".to_string(), "below/got/j/a/fine"),
    ] {
        let source = there.join(folder).join(name).join(&path);
        fs::create_dir_all(there.join(folder).join(name)).unwrap();
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "x").unwrap();
        assert!(source.is_file());
        let list = json!({"v": 1, "run": run, "jobs": [{"id": "j", "folder": folder, "log": null, "artifacts": [{"name": name, "files": [{"p": path, "s": 1, "h": digest}]}]}]});
        fs::write(there.join(LIST), list.to_string()).unwrap();
        let code = fetch(&store, &["--from", &place.display().to_string(), "--unsigned", "--to", &got.display().to_string()]).unwrap();
        if path == "fine" {
            assert_eq!(code, 0, "the same list with plain names is taken");
            assert!(store.root.join(stray).is_file());
        } else {
            assert_eq!(code, 1, "{folder} {name} {path}");
            assert!(!store.root.join(stray).exists(), "{stray} was written");
        }
    }
}

#[cfg(unix)]
#[test]
fn a_run_that_goes_on_keeps_the_artifacts_of_the_run_it_took_them_from() {
    let store = store_in("inuse");
    let dir = |n: u64| store.root.join("ci").join(Code::from_value(n).unwrap().to_string());
    for n in 1..=2 {
        fs::create_dir_all(dir(n).join("art/a/x")).unwrap();
        fs::write(dir(n).join("art/a/x/f"), "x").unwrap();
        fs::write(dir(n).join("run.json"), "{\"jobs\":[]}").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    fs::create_dir_all(dir(3).join("art")).unwrap();
    std::os::unix::fs::symlink(dir(1).join("art/a"), dir(3).join("art/a")).unwrap();
    assert_eq!(sweep(&store, 14, 0, now_ms()), Kept::default(), "run 3 goes on and uses run 1, run 2 is the newest that ended");
    fs::write(dir(3).join("run.json"), "{\"jobs\":[]}").unwrap();
    assert_eq!(sweep(&store, 14, 0, now_ms()).count, 1, "nothing uses run 1 any more");
    assert!(!dir(1).join("art").exists() && dir(2).join("art").exists());
}

#[test]
fn old_runs_lose_their_files_and_keep_their_summary() {
    let store = store_in("sweep");
    for n in 1..=3u64 {
        let dir = store.root.join("ci").join(Code::from_value(n).unwrap().to_string());
        fs::create_dir_all(dir.join("art/a/x")).unwrap();
        fs::write(dir.join("art/a/x/f"), vec![0u8; 1000]).unwrap();
        fs::write(dir.join("run.json"), "{}").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let files = |n: u64| store.root.join("ci").join(Code::from_value(n).unwrap().to_string()).join("art").exists();
    assert_eq!(sweep(&store, 14, u64::MAX, now_ms()), Kept::default());
    assert_eq!(sweep(&store, 14, 2500, now_ms()), Kept { count: 1, bytes: 1000 });
    assert!(!files(1) && files(2) && files(3), "the oldest went");
    assert_eq!(sweep(&store, 14, u64::MAX, now_ms() + 15 * 86_400_000).count, 1);
    assert!(!files(2) && files(3), "the newest run keeps its files");
}

#[test]
fn an_artifact_with_two_names_that_are_one_on_this_disk_is_missing_and_not_half_there() {
    let store = store_in("two-names");
    let run = run_code().to_string();
    let (place, got) = (store.root.join("place"), store.root.join("got"));
    let from = place.join(&run).join("j/a");
    fs::create_dir_all(&from).unwrap();
    let mut files = Vec::new();
    for name in ["Read.me", "read.me"] {
        fs::write(from.join(name), "x").unwrap();
        files.push(json!({"p": name, "s": 1, "h": sha384_of(&from.join(name)).unwrap()}));
    }
    let list = json!({"v": 1, "run": run, "jobs": [{"id": "j", "folder": "j", "log": null, "artifacts": [{"name": "a", "files": files}]}]});
    fs::write(place.join(&run).join(LIST), list.to_string()).unwrap();
    let code = fetch(&store, &["--from", &place.display().to_string(), "--unsigned", "--to", &got.display().to_string()]).unwrap();
    let both_came = fs::read_dir(got.join("j/a")).unwrap().count() == 2;
    assert_eq!(code, if both_came { 0 } else { 1 });
}

/// `Logs/x.txt` and `logs/x.txt` are one file on a Mac: the second one would have written over the first, and both would have counted as brought.
#[test]
fn two_artifacts_whose_names_are_one_on_this_disk_do_not_write_over_each_other() {
    let store = store_in("two-artifacts");
    let run = run_code().to_string();
    let (place, got) = (store.root.join("place"), store.root.join("got"));
    let mut artifacts = Vec::new();
    for name in ["Logs", "logs"] {
        let from = place.join(&run).join("j").join(name);
        fs::create_dir_all(&from).unwrap();
        fs::write(from.join("x.txt"), "x").unwrap();
        artifacts.push(json!({"name": name, "files": [{"p": "x.txt", "s": 1, "h": sha384_of(&from.join("x.txt")).unwrap()}]}));
    }
    let list = json!({"v": 1, "run": run, "jobs": [{"id": "j", "folder": "j", "log": null, "artifacts": artifacts}]});
    fs::write(place.join(&run).join(LIST), list.to_string()).unwrap();
    let code = fetch(&store, &["--from", &place.display().to_string(), "--unsigned", "--to", &got.display().to_string()]).unwrap();
    let both_came = fs::read_dir(got.join("j")).unwrap().count() == 2;
    assert_eq!(code, if both_came { 0 } else { 1 });
}

/// `azci artifacts RUN --to out` in a checkout that holds the link `out/build -> ~/Library/LaunchAgents`, for a workflow whose job is called `build`.
#[cfg(unix)]
#[test]
fn the_artifacts_of_a_run_go_through_no_link_and_bring_no_git_folder() {
    let store = store_in("links");
    let (dir, _) = a_run(&store);
    let art = dir.join("art/build");
    for name in ["repo/.git/config", "repo/page.html"] {
        fs::create_dir_all(art.join(name).parent().unwrap()).unwrap();
        fs::write(art.join(name), "of the job").unwrap();
    }
    let done = Done { node: "box".to_string(), art: Some(art), ..Done::without_running(Final::Passed) };
    write_list(&dir, run_code(), "ci:push", &[entry("build")], &[done], &[]).unwrap();
    let (out, outside) = (store.root.join("out"), store.root.join("outside"));
    for folder in [&out, &outside] {
        fs::create_dir_all(folder).unwrap();
    }
    std::os::unix::fs::symlink(&outside, out.join("build")).unwrap();
    let to = out.display().to_string();
    let code = fetch(&store, &["--name", "app", "--to", &to]);
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0, "the files went through the link");
    assert_eq!(code.unwrap(), 1);
    fs::remove_file(out.join("build")).unwrap();
    assert_eq!(fetch(&store, &["--name", "repo", "--to", &to]).unwrap(), 0);
    assert_eq!(fs::read_to_string(out.join("build/repo/page.html")).unwrap(), "of the job");
    assert!(!out.join("build/repo/.git").exists());
}

/// The network of one machine, and what a reader in it says to a run in `place`.
#[cfg(feature = "mesh")]
fn network(name: &str) -> (crate::scratch::Scratch, Voucher) {
    use crate::mesh::net::{keys, members, util::Home};
    let keep = crate::mesh::net::scratch(name);
    let home = Home::at(keep.to_path_buf());
    let _ = members::found(&home, &keys::create_owner(&home).unwrap(), &keys::load_or_create(&home).unwrap(), "box", "home").unwrap();
    (keep, Voucher::At(home))
}

/// Whoever can write to the place exchanges a file and its digest in the list, takes the signature away or puts their own there.
#[cfg(feature = "mesh")]
#[test]
fn the_files_of_a_run_come_out_of_a_place_only_as_the_machine_that_ran_it_signed_them() {
    let store = store_in("signed");
    let (dir, mut list) = a_run(&store);
    let (_own, own) = network("outputs-own");
    let (_stranger, stranger) = network("outputs-stranger");
    let place = store.root.join("place");
    assert_eq!(send(&store, &dir, &mut list, None, Some(&Folder::Disk(place.clone())), &own), Vec::<String>::new());
    let there = place.join(run_code().to_string());
    let (signature, honest) = (there.join(ci_vouch::NAME), fs::read_to_string(there.join(LIST)).unwrap());
    let other = store_in("signed-other");
    let get = |name: &str, voucher: &Voucher, words: &[&str]| {
        let to = other.root.join(name);
        let args = [run_code().to_string(), "--from".to_string(), place.display().to_string(), "--name".to_string(), "app".to_string(), "--to".to_string(), to.display().to_string()];
        let args: Vec<String> = args.into_iter().chain(words.iter().map(ToString::to_string)).collect();
        (command_by(&other, &args, voucher), fs::read_to_string(to.join("build/app/bin/tool")).ok())
    };
    assert_eq!(get("honest", &own, &[]), (Ok(0), Some("tool".to_string())));
    let (outcome, file) = get("not-mine", &stranger, &[]);
    assert!(outcome.unwrap_err().contains("not in your network") && file.is_none());

    // act: another program under the name of the first, with the right digest in the list
    let before = sha384_of(&there.join("build/app/bin/tool")).unwrap();
    fs::write(there.join("build/app/bin/tool"), "evil").unwrap();
    let forged = honest.replace(&before, &sha384_of(&there.join("build/app/bin/tool")).unwrap());
    assert_ne!(forged, honest);
    fs::write(there.join(LIST), &forged).unwrap();
    let plain: &[&str] = &[];
    for words in [plain, &["--unsigned"]] {
        let (outcome, file) = get("forged", &own, words);
        assert!(outcome.unwrap_err().contains("was changed after it was signed") && file.is_none(), "{words:?}");
    }

    // the signature of somebody else over the forged list
    let Signature::Made(theirs) = stranger.sign(&forged).unwrap() else { panic!("the stranger has a network") };
    fs::write(&signature, theirs).unwrap();
    let (outcome, file) = get("theirs", &own, &[]);
    assert!(outcome.unwrap_err().contains("not in your network") && file.is_none());

    // no signature at all: a person has to say that they want the files
    fs::remove_file(&signature).unwrap();
    let (outcome, file) = get("bare", &own, &[]);
    assert!(outcome.unwrap_err().contains("is not signed") && file.is_none());
    assert_eq!(get("wanted", &own, &["--unsigned"]), (Ok(0), Some("evil".to_string())));
}
