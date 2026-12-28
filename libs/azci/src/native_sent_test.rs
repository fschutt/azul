use std::{
    os::unix::fs::{symlink, MetadataExt, PermissionsExt},
    time::Duration,
};

use super::*;
use crate::{
    approval::{Approval, Shut},
    azci_approve::HasFile,
    azci_json::Ask as Line,
    refusal,
    rights::Rule,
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
        sent(&|sent| drop(sent.by_person.insert("NPM_TOKEN".to_string()))),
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
    let on = Applied { rule: Rule::default(), version: 7, native: true, ..Applied::default() };
    let with_line = |_: &str| Ok(Some(approval(BTreeSet::from([Line::Native(Limits::small())]))));
    assert_eq!(ask("make").admit(&on, "sender", &with_line), Ok(()));
    // the switch is off, which is what a machine says about which nobody decided
    let off = Applied { native: false, ..on.clone() };
    let why = ask("make").admit(&off, "sender", &with_line).unwrap_err();
    assert_eq!(why, Refusal::NativeOff { settings: 7 });
    assert_eq!(ask("make").admit(&Applied::default(), "sender", &with_line).unwrap_err(), Refusal::NativeOff { settings: 0 });
    // the repository is not approved, its approval has no such line, or it cannot be read
    let nothing = |_: &str| Ok(None);
    let no_line = |_: &str| Ok(Some(approval(BTreeSet::new())));
    let broken = |_: &str| Err(Shut::NoRecord);
    for find in [&nothing as Find, &no_line, &broken] {
        let why = ask("make").admit(&on, "sender", find).unwrap_err();
        assert!(matches!(&why, Refusal::NativeLane { repository, .. } if repository == "acme/app") && why.to_string().contains("acme/app"), "{why}");
    }
    let other = if this_arch() == Arch::X64 { Arch::Arm64 } else { Arch::X64 };
    let why = Ask { arch: other, ..ask("make") }.admit(&on, "sender", &with_line).unwrap_err();
    assert_eq!(why, Refusal::Processor { wanted: other, here: this_arch() });
    // the sender is not one of those that are ticked, and work of this kind is off
    let few = Applied { rule: Rule { senders: Some(BTreeSet::from(["other".to_string()])), ..Rule::default() }, ..on.clone() };
    assert!(ask("make").admit(&few, "sender", &with_line).is_err());
    let no_tests = Applied { rule: Rule { tests: false, ..Rule::default() }, ..on };
    assert!(ask("cargo test").admit(&no_tests, "sender", &with_line).is_err());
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
    let _ = refusal::Brings::Tools;
}

/// Two folders: what was sent, and the place.
fn beds(name: &str) -> (Scratch, PathBuf, PathBuf) {
    let keep = crate::scratch::Scratch::new(&format!("sent-{name}"));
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
    for name in ["src/main.rs", "a file", ":(top)strange", "ignored"] {
        put(&from.join(name), "x");
    }
    put(&from.join(".gitignore"), "ignored\n");
    crate::git::init(&from, crate::git::Made::ForFiles, crate::git::Format::Sha1).unwrap();
    name_files(&from).unwrap();
    let said = crate::git::out(crate::git::own(&from.join(".git"), Some(&from)).args(["-c", "core.quotePath=false", "ls-files", "-z"])).unwrap();
    let mut names: Vec<&str> = std::str::from_utf8(&said).unwrap().split('\0').filter(|name| !name.is_empty()).collect();
    names.sort_unstable();
    assert_eq!(names, [".gitignore", ":(top)strange", "a file", "ignored", "src/main.rs"]);
}
