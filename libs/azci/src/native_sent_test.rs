use std::{
    os::unix::fs::{symlink, MetadataExt, PermissionsExt},
    time::Duration,
};

use super::*;
use crate::{
    approval::{Approval, HasFile, Shut},
    azci_json::{Ask as Line, Met, Once, Rules},
    rights::{OfMembers, Rule},
    scratch::Scratch,
};

fn ask(command: &str) -> Ask {
    let asks = BTreeSet::from([Line::Native(Limits::small())]);
    let sent = Sent { repository: "github.com/acme/app".to_string(), commit: "a".repeat(40), file: Some("sha384:00".to_string()), known: HasFile::Yes, asks, by_person: BTreeSet::new() };
    Ask { arch: this_arch(), below: String::new(), command: command.to_string(), sent }
}

fn approval(asks: BTreeSet<Line>) -> Approval {
    Approval { repository: "github.com/acme/app".to_string(), main: "main".to_string(), commit: "a".repeat(40), at: 1, file: None, asks, once: Default::default() }
}

#[test]
fn a_question_comes_back_as_it_was_sent() {
    for ask in [ask("cargo test"), Ask { below: "libs/one".to_string(), ..ask("printf 'a\nb' \"$HOME\"") }] {
        let text = ask.to_command();
        assert!(is_ask(&text) && !text.contains('\n'), "{text}");
        assert_eq!(Ask::parse(&text), Ok(ask));
    }
    assert!(!is_ask("cargo test") && Ask::parse("cargo test").is_err());
}

#[test]
fn a_question_with_anything_strange_is_refused() {
    let good = ask("make");
    let sent = |change: &dyn Fn(&mut Sent)| {
        let mut new = good.clone();
        change(&mut new.sent);
        new
    };
    let mut bad = vec![
        ask(" "),
        // a question in a question, and the other words that azci takes for itself
        ask(&good.to_command()),
        ask("@linux qemu-img info disk"),
        sent(&|sent| sent.commit = "--upload-pack=x".to_string()),
        sent(&|sent| assert!(sent.by_person.insert("NPM_TOKEN".to_string()))),
    ];
    for below in ["../other", "/etc", "a/../b", "."] {
        bad.push(Ask { below: below.to_string(), ..good.clone() });
    }
    for name in ["github.com/acme", "github.com/acme/..", "github.com/acme/app/more", "github.com/Acme/app", "gitlab.com/acme/app", "/srv/app", "github.com/-x/app", "github.com/acme/a b", "github.com/acme/"] {
        bad.push(sent(&|sent| sent.repository = name.to_string()));
    }
    for ask in bad {
        assert!(Ask::parse(&ask.to_command()).is_err(), "{ask:?}");
    }
    for text in ["", "{}", "null", r#"{"v":2}"#, r#"{"v":1,"arch":"x64"}"#] {
        assert!(Ask::parse(&format!("{MARK}{text}")).is_err(), "{text}");
    }
    assert!(Ask::parse(&good.to_command().replace(arch_name(this_arch()), "vax")).is_err());
}

#[test]
fn a_native_job_runs_only_when_all_of_it_holds() {
    let on = Applied { rule: Rule::default(), native: true, version: 7, me: "me".to_string(), keeper: "owner".to_string(), agent: false };
    let with_line = |_: &str| Ok(Some(approval(BTreeSet::from([Line::Native(Limits::small())]))));
    assert_eq!(ask("make").admit(&on, OfMembers::Taken, "sender", &with_line), Ok(()));
    // the switch is off, which is what a machine says about which nobody decided
    let off = Applied { native: false, ..on.clone() };
    let why = ask("make").admit(&off, OfMembers::Taken, "sender", &with_line).unwrap_err();
    assert_eq!(why, Refusal::NativeOff { settings: 7 });
    // the person at the machine did not say yes: the last word is theirs
    assert_eq!(ask("make").admit(&on, OfMembers::NotTaken, "sender", &with_line), Err(Refusal::NativeNotHere));
    // the repository is not approved, its approval has no such line, or it cannot be read
    let nothing = |_: &str| Ok(None);
    let no_line = |_: &str| Ok(Some(approval(BTreeSet::new())));
    let broken = |_: &str| Err(Shut::NoRecord);
    for find in [&nothing as Find, &no_line, &broken] {
        let why = ask("make").admit(&on, OfMembers::Taken, "sender", find).unwrap_err();
        assert!(matches!(&why, Refusal::NativeLane { repository, .. } if repository == "acme/app") && why.to_string().contains("acme/app"), "{why}");
    }
    let other = if this_arch() == Arch::X64 { Arch::Arm64 } else { Arch::X64 };
    let why = Ask { arch: other, ..ask("make") }.admit(&on, OfMembers::Taken, "sender", &with_line).unwrap_err();
    assert_eq!(why, Refusal::Processor { wanted: other, here: this_arch() });
    // the sender is not one of those that are ticked, and work of this kind is off
    let few = Applied { rule: Rule { senders: Some(BTreeSet::from(["other".to_string()])), ..Rule::default() }, ..on.clone() };
    assert!(ask("make").admit(&few, OfMembers::Taken, "sender", &with_line).is_err());
    let no_tests = Applied { rule: Rule { tests: false, ..Rule::default() }, ..on };
    assert!(ask("cargo test").admit(&no_tests, OfMembers::Taken, "sender", &with_line).is_err());
}

#[test]
fn a_native_job_brings_no_secret_and_no_tool() {
    let spec = Spec { command: ask("make").to_command(), ..Spec::default() };
    assert_eq!(brings_nothing(&spec, &[]), Ok(()));
    for pack in [&b"TOKEN\0hush\0"[..], b"no pack"] {
        assert_eq!(brings_nothing(&spec, pack), Err(Refusal::NativeBrings { what: Brings::Secrets }));
    }
    for with in [Spec { packages: vec!["python".to_string()], ..spec.clone() }, Spec { variables: vec![("LD_PRELOAD".to_string(), "x".to_string())], ..spec }] {
        assert_eq!(brings_nothing(&with, &[]), Err(Refusal::NativeBrings { what: Brings::Tools }));
    }
}

/// Two folders: what was sent, and the place.
fn beds(name: &str) -> (Scratch, PathBuf, PathBuf) {
    let keep = Scratch::new(std::env::temp_dir().join(format!("azci-sent-{name}-{}", std::process::id())));
    let (from, to) = (keep.join("from"), keep.join("to"));
    fs::create_dir_all(&from).unwrap();
    fs::create_dir_all(&to).unwrap();
    (keep, from, to)
}

fn put(at: &Path, text: &str) {
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    fs::write(at, text).unwrap();
}

#[test]
fn a_place_keeps_what_is_the_same_and_loses_what_was_not_sent() {
    let (_keep, from, to) = beds("same");
    for (name, text) in [("same", "one"), ("changed", "old"), ("gone", "x"), ("dir/gone", "x"), ("was-file", "x"), ("was-dir/in", "x"), ("target/lib", "built"), ("runs", "x")] {
        put(&to.join(name), text);
    }
    std::thread::sleep(Duration::from_millis(20));
    for (name, text) in [("same", "one"), ("changed", "new"), ("dir/new", "x"), ("was-file/in", "x"), ("was-dir", "x"), ("runs", "x")] {
        put(&from.join(name), text);
    }
    fs::set_permissions(from.join("runs"), fs::Permissions::from_mode(0o755)).unwrap();
    let before = fs::metadata(to.join("same")).unwrap();
    let kept = settle(&from, &to, &|path| path.ends_with("target")).unwrap();
    assert_eq!(kept, ["target"]);
    let after = fs::metadata(to.join("same")).unwrap();
    assert_eq!((before.ino(), before.mtime_nsec()), (after.ino(), after.mtime_nsec()), "a build tool sees no change");
    for (name, text) in [("changed", "new"), ("dir/new", "x"), ("was-file/in", "x"), ("was-dir", "x"), ("target/lib", "built")] {
        assert_eq!(fs::read_to_string(to.join(name)).unwrap(), text, "{name}");
    }
    assert!(!to.join("gone").exists() && !to.join("dir/gone").exists());
    assert_ne!(fs::metadata(to.join("runs")).unwrap().mode() & 0o100, 0);
}

#[test]
fn a_file_that_waited_is_newer_than_what_was_built_meanwhile() {
    let (_keep, from, to) = beds("time");
    put(&to.join("lib.rs"), "old");
    put(&from.join("lib.rs"), "new");
    // the job before builds while this one waits with its files
    std::thread::sleep(Duration::from_millis(50));
    put(&to.join("target/lib"), "built from the old one");
    let built = fs::metadata(to.join("target/lib")).unwrap().modified().unwrap();
    assert!(fs::metadata(from.join("lib.rs")).unwrap().modified().unwrap() < built);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(settle(&from, &to, &|path| path.ends_with("target")).unwrap(), ["target"]);
    assert!(fs::metadata(to.join("lib.rs")).unwrap().modified().unwrap() > built, "a build tool takes it for changed");
}

#[test]
fn a_link_that_changed_takes_the_build_folders_away() {
    let (_keep, from, to) = beds("link-time");
    for at in [&from, &to] {
        put(&at.join("one"), "1");
        put(&at.join("two"), "2");
    }
    symlink("one", to.join("lib.rs")).unwrap();
    symlink("one", from.join("lib.rs")).unwrap();
    put(&to.join("target/lib"), "built from one");
    assert_eq!(settle(&from, &to, &|path| path.ends_with("target")).unwrap(), ["target"], "the same link changes nothing");
    fs::remove_file(from.join("lib.rs")).unwrap();
    symlink("two", from.join("lib.rs")).unwrap();
    // `settle` moves only what differs, and both files are still there
    assert!(settle(&from, &to, &|path| path.ends_with("target")).unwrap().is_empty());
    assert!(!to.join("target").exists());
}

#[test]
fn no_link_leads_out_of_a_place() {
    let (keep, from, to) = beds("link");
    let outside = keep.join("outside");
    put(&outside.join("file"), "mine");
    // the command before left links where files and folders come now, and one that nobody sends
    for name in ["dir", "file", "target"] {
        symlink(&outside, to.join(name)).unwrap();
    }
    symlink(outside.join("file"), to.join("text")).unwrap();
    for name in ["dir/file", "file", "text"] {
        put(&from.join(name), "sent");
    }
    // and one that is sent stays a link and is not followed
    symlink(&outside, from.join("sent-link")).unwrap();
    settle(&from, &to, &own_lane::is_marked).unwrap();
    assert_eq!(fs::read_to_string(outside.join("file")).unwrap(), "mine");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    assert!(fs::symlink_metadata(to.join("dir")).unwrap().is_dir() && !to.join("target").exists());
    assert!(fs::symlink_metadata(to.join("sent-link")).unwrap().is_symlink());
    settle(&from, &to, &own_lane::is_marked).unwrap();
}

#[test]
fn git_finds_the_files_of_a_place() {
    let (_keep, from, _) = beds("names");
    for name in ["src/main.rs", "a file", ":(top)strange", "ignored", "back\\slash"] {
        put(&from.join(name), "x");
    }
    put(&from.join(".gitignore"), "ignored\n");
    crate::git::init(&from, crate::git::Made::ForFiles, crate::git::Format::Sha1).unwrap();
    name_files(&from).unwrap();
    let said = crate::git::out(crate::git::own(&from.join(".git"), Some(&from)).args(["-c", "core.quotePath=false", "ls-files", "-z"])).unwrap();
    let mut names: Vec<&str> = std::str::from_utf8(&said).unwrap().split('\0').filter(|name| !name.is_empty()).collect();
    names.sort_unstable();
    assert_eq!(names, [".gitignore", ":(top)strange", "a file", "back\\slash", "ignored", "src/main.rs"]);
}

// ---------------------------------------------------------------------------------------------------------------
// the whole way of a command, with a stand-in for its box

/// What the machine says, and what its box saw.
#[cfg(target_os = "linux")]
struct Bed {
    says: std::cell::Cell<OfMembers>,
    approved: std::cell::RefCell<Option<Approval>>,
    /// What changes while the box is made.
    meanwhile: std::cell::Cell<Meanwhile>,
    seen: std::rc::Rc<std::cell::RefCell<Vec<Seen>>>,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Meanwhile {
    Nothing,
    TheYesIsTakenBack,
    TheApprovalIsForgotten,
}

/// What a command had in its box.
#[cfg(target_os = "linux")]
#[derive(Clone, Debug)]
struct Seen {
    files: PathBuf,
    variables: Vec<(String, String)>,
    emulates: bool,
    packages: usize,
    keeps: bool,
}

#[cfg(target_os = "linux")]
impl Here for Bed {
    fn applied(&self) -> Result<(Applied, OfMembers), Refusal> {
        Ok((Applied { rule: Rule::default(), native: true, version: 7, me: "me".to_string(), keeper: "owner".to_string(), agent: false }, self.says.get()))
    }

    fn approval(&self, _: &str) -> Result<Option<Approval>, Shut> {
        Ok(self.approved.borrow().clone())
    }

    fn loaded(&self, root: &Path, sent: &Sent) -> Result<Loaded, NotTaken> {
        let file = azci_json::of(root)?;
        let asks = self.approved.borrow().as_ref().map(|approval| approval.asks.clone()).unwrap_or_default();
        Ok(Loaded { file: HasFile::Yes, rules: Rules::of(file.as_ref(), Met { counts: asks, waiting: BTreeSet::new() }, &Once::default()), repository: sent.repository.clone(), known: HasFile::Yes, ..Loaded::default() })
    }

    fn boxes(&self) -> &dyn own_box::Boxes {
        self
    }
}

#[cfg(target_os = "linux")]
impl own_box::Boxes for Bed {
    fn possible(&self, _: &Path) -> Result<(), crate::own_end::NoBox> {
        Ok(())
    }

    fn start(&self, outside: &own_box::Outside, needs: &own_box::Needs, _: Option<&str>, _: &mut dyn FnMut(&str)) -> Result<Box<dyn own_box::Stands>, crate::own_end::NoBox> {
        match self.meanwhile.get() {
            Meanwhile::Nothing => {}
            Meanwhile::TheYesIsTakenBack => self.says.set(OfMembers::NotTaken),
            Meanwhile::TheApprovalIsForgotten => *self.approved.borrow_mut() = None,
        }
        let seen = outside.job.join("seen");
        private::make_folder(&seen).map_err(|e| io_error(&seen, &e))?;
        let had = Seen { files: outside.files.to_path_buf(), variables: Vec::new(), emulates: !needs.emulation.box_is_closed(), packages: needs.packages.len(), keeps: outside.keeps };
        Ok(Box::new(InBed { seen, had, all: self.seen.clone(), none: Default::default() }))
    }
}

#[cfg(target_os = "linux")]
struct InBed {
    seen: PathBuf,
    had: Seen,
    all: std::rc::Rc<std::cell::RefCell<Vec<Seen>>>,
    none: std::collections::BTreeMap<PathBuf, own_lane::Settings>,
}

#[cfg(target_os = "linux")]
impl own_box::Stands for InBed {
    fn seen(&self) -> &Path {
        &self.seen
    }

    fn told(&self, _: &str, _: u64) -> String {
        String::new()
    }

    fn repositories(&self) -> &std::collections::BTreeMap<PathBuf, own_lane::Settings> {
        &self.none
    }

    fn command(&self, _: &Job, _: &str, variables: &[(String, String)], _: Duration) -> Result<BoxEnd, NotStarted> {
        self.all.borrow_mut().push(Seen { variables: variables.to_vec(), ..self.had.clone() });
        Ok(BoxEnd::Passed)
    }
}

/// The azci.json of the files that are sent.
#[cfg(target_os = "linux")]
const FILE: &str = r#"{"version": 1, "native": {"cpus": 2}, "emulate": ["arm64", "x64"]}"#;

#[cfg(target_os = "linux")]
fn bed(approved_file: Option<String>) -> Bed {
    let approved = Approval { file: approved_file, ..approval(BTreeSet::from([Line::Native(Limits::small())])) };
    Bed { says: OfMembers::Taken.into(), approved: Some(approved).into(), meanwhile: Meanwhile::Nothing.into(), seen: Default::default() }
}

/// Runs a sent command in the bed: how it ended, and its log.
#[cfg(target_os = "linux")]
fn go(bed: &Bed, store: &Store, sender: &str, command: &str) -> (Result<BoxEnd, NotStarted>, String) {
    let mut asked = ask(command);
    asked.sent.file = Some(azci_json::digest_of(FILE));
    let job = store.create(&Spec { command: command.to_string(), ..Spec::default() }).unwrap();
    fs::write(job.dir.join(SENT_FILE), json!({"sender": sender, "question": asked.to_command()}).to_string()).unwrap();
    put(&job.work().join("azci.json"), FILE);
    put(&job.work().join("main.sh"), command);
    let end = run(store, &job, bed);
    let log = fs::read_to_string(job.log_path()).unwrap_or_default();
    (end, log)
}

/// A store whose machine has memory for a job of another member. A small one refuses them all, and says so.
#[cfg(target_os = "linux")]
fn store_of(name: &str) -> Option<(Scratch, Store)> {
    let keep = Scratch::new(std::env::temp_dir().join(format!("azci-sent-run-{name}-{}", std::process::id())));
    let store = Store::open_at(keep.join("store")).unwrap();
    let limits = Limits::here(Limits::small()).unwrap();
    if let Err(why) = own_limits::fits_a_member(limits) {
        let (end, _) = go(&bed(None), &store, "sender", "true");
        assert_eq!(end, Err(NotStarted::NoBox(why)));
        return None;
    }
    Some((keep, store))
}

#[cfg(target_os = "linux")]
#[test]
fn a_sent_command_runs_in_the_place_of_its_sender_and_gets_nothing_of_this_machine() {
    let Some((_keep, store)) = store_of("whole") else { return };
    let bed = bed(None);
    for sender in ["one", "other", "one"] {
        let (end, log) = go(&bed, &store, sender, "sudo apt-get install -y sl");
        assert_eq!(end, Ok(BoxEnd::Passed), "{log}");
        assert!(!log.contains("left out"), "the sender reads the log: {log}");
    }
    let seen = bed.seen.borrow();
    assert_eq!(seen.len(), 3);
    assert!(seen[0].files == seen[2].files && seen[0].files != seen[1].files, "{seen:?}");
    let allowed = ["LANG", "LANGUAGE", "TERM", "TZ", "CI", "RUSTC_WRAPPER"];
    for one in seen.iter() {
        assert!(!one.keeps && one.packages == 0 && !one.emulates, "the azci.json that came is not the approved one: {one:?}");
        for (name, _) in &one.variables {
            // what azci makes for each box: its cache and the way through its door
            let is_azcis = name.starts_with("AZCI_") && crate::environment::variables().iter().all(|(there, _)| there != name);
            let is_door = name.to_ascii_lowercase().ends_with("proxy") || name.ends_with("_CERT_FILE") || name.ends_with("_CA_BUNDLE") || name.ends_with("CERTS") || name.contains("CAINFO");
            assert!(allowed.contains(&name.as_str()) || is_azcis || is_door || std::env::var_os(name).is_none(), "{name} of this machine");
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn what_is_taken_back_while_a_sent_command_waits_stops_it() {
    let Some((_keep, store)) = store_of("back") else { return };
    for (meanwhile, says) in [(Meanwhile::TheYesIsTakenBack, Refusal::NativeNotHere.to_string()), (Meanwhile::TheApprovalIsForgotten, "acme/app runs no native jobs there".to_string())] {
        let bed = bed(None);
        bed.meanwhile.set(meanwhile);
        let (end, _) = go(&bed, &store, "sender", "true");
        let why = end.unwrap_err().to_string();
        assert!(why.contains(&says), "{meanwhile:?}: {why}");
        assert!(bed.seen.borrow().is_empty(), "nothing of it ran");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn emulation_counts_only_from_the_approved_file() {
    let Some((_keep, store)) = store_of("emulate") else { return };
    for (approved, emulates) in [(None, false), (Some(azci_json::digest_of("{}")), false), (Some(azci_json::digest_of(FILE)), true)] {
        let bed = bed(approved.clone());
        let (end, log) = go(&bed, &store, "sender", "true");
        assert_eq!(end, Ok(BoxEnd::Passed), "{log}");
        assert_eq!(bed.seen.borrow()[0].emulates, emulates, "{approved:?}");
    }
}
