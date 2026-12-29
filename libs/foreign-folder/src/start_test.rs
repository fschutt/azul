use std::{collections::BTreeMap, fs, process::Command};

use super::*;
use crate::{
    hostile::{self, write, Bed},
    place::Kind,
    settings::Settings,
};

/// A person with these settings and no others.
fn before(bed: &Bed, repository: &Repository) -> Result<Before, NoStart> {
    before_words(bed, repository, Words::Ours)
}

fn before_words(bed: &Bed, repository: &Repository, words: Words<'_>) -> Result<Before, NoStart> {
    let nothing = |_: &str| None;
    repository.before_git_of(&Person { home: Some(bed.path().join("home")), variable: &nothing, machine: Vec::new() }, words)
}

fn open(at: &Path) -> Repository {
    Repository::around(at).unwrap_or_else(|why| panic!("{}: {why}", at.display()))
}

/// Runs git with what it gets before the words of the command.
fn git(bed: &Bed, before: &Before, words: &[&str]) -> std::process::Output {
    Command::new("git")
        .args(&before.words)
        .args(words)
        .envs(before.variables.iter().copied())
        .env("HOME", bed.path().join("home"))
        .env("XDG_CONFIG_HOME", bed.path().join("home/.config"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap()
}

#[cfg(unix)]
#[test]
fn git_is_not_started_where_the_settings_name_a_program() {
    let bed = Bed::new();
    let mut said = BTreeMap::new();
    for act in hostile::repositories(&bed) {
        assert!(act.springs(), "{}", act.name);
        let found = Repository::around(&act.folder).map_err(NoStart::Place).and_then(|repository| before(&bed, &repository));
        said.insert(act.name, match found {
            Err(NoStart::Names { setting, .. }) => setting,
            Err(why) => why.to_string(),
            // the settings of a submodule are its own, and git is told to leave them alone
            Ok(before) => {
                for words in [&["status", "--porcelain", "--ignore-submodules=all"][..], &["switch", "--quiet", "--create", "other"]] {
                    let ran = git(&bed, &before, words);
                    assert!(ran.status.success(), "{}: {}", act.name, String::from_utf8_lossy(&ran.stderr));
                }
                "started".to_string()
            }
        });
        assert!(!act.started(), "{}", act.name);
    }
    let of = |name: &str| said[name].as_str();
    assert_eq!([of("clean"), of("process"), of("attributes"), of("include")], ["filter.x.clean", "filter.x.process", "filter.x.clean", "include.path"]);
    assert_eq!([of("lazy"), of("submodule"), of("fsmonitor")], ["core.sshcommand", "started", "started"]);
    assert!(of("another name").ends_with("is in no git repository") && of("files in itself").ends_with("is in no git repository"), "{said:?}");
}

/// Words of ours never meet an alias or a submodule. Those of the person do.
#[cfg(unix)]
#[test]
fn a_typed_command_starts_no_program_that_the_folder_names() {
    let bed = Bed::new();
    for act in hostile::repositories(&bed) {
        let found = Repository::around(&act.folder).map_err(NoStart::Place).and_then(|repository| before_words(&bed, &repository, Words::Typed("status")));
        if let Ok(before) = found {
            act.set();
            git(&bed, &before, &["status", "--short"]);
        }
        assert!(!act.started(), "{}", act.name);
    }

    // the checkout has it in the index, and no `.gitmodules` says so
    let around = open(&bed.path().join("around"));
    fs::remove_file(bed.path().join("around/.gitmodules")).unwrap();
    assert_eq!(before_words(&bed, &around, Words::Typed("status")), Err(NoStart::Inside(around.place.top.clone().unwrap().join("part"))));

    let top = bed.repository("alias", &[("a", "")]);
    let (program, marker) = bed.program("alias", "");
    bed.git(&top, &["config", "alias.st", &format!("!{}", program.display())]);
    bed.git(&top, &["st"]);
    assert!(fs::remove_file(&marker).is_ok(), "git starts the program of the alias");
    let typed = |command: &str| before_words(&bed, &open(&top), Words::Typed(command)).map(|_| ());
    // git takes `ts` for `st` when the person has set help.autocorrect
    for word in ["st", "ts", "status"] {
        assert!(matches!(typed(word), Err(NoStart::Names { setting, .. }) if setting == "alias.st"), "{word}");
    }
    // the same alias of the person is hers
    write(&bed.path(), "home/.gitconfig", &format!("[alias]\n\tst = !{}\n", program.display()));
    assert_eq!(typed("st"), Ok(()));
    for word in ["--git-dir=part/.git", "-C", "submodule"] {
        assert_eq!(typed(word), Err(NoStart::Command(word.to_string())));
    }
}

/// The index of `main` has no submodule. `git switch other` lists the changes at the end, and there `part` is one.
#[cfg(unix)]
#[test]
fn a_typed_switch_starts_no_program_of_a_submodule_that_only_the_other_branch_has() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    bed.git(&top, &["checkout", "-q", "-b", "other"]);
    let part = bed.repository("shop/part", &[("a.txt", "one\n"), (".gitattributes", "* filter=x\n")]);
    bed.git(&top, &["-c", "advice.addEmbeddedRepo=false", "add", "-A"]);
    bed.git(&top, &["commit", "-q", "-m", "part"]);
    bed.git(&top, &["switch", "-q", "main"]);
    assert!(part.join(".git").is_dir() && bed.git(&top, &["ls-files", "part"]).is_empty(), "the folder stays, and the index does not have it");
    let (program, marker) = bed.program("part", "cat");
    bed.git(&part, &["config", "filter.x.clean", program.to_str().unwrap()]);

    hostile::touch(&part.join("a.txt"));
    bed.git(&top, &["switch", "other"]);
    assert!(fs::remove_file(&marker).is_ok(), "git itself starts the program");
    bed.git(&top, &["switch", "-q", "main"]);

    let typed = |command: &str| before_words(&bed, &open(&top), Words::Typed(command)).map(|_| ());
    assert!(matches!(typed("switch"), Err(NoStart::Inside(at)) if at.ends_with("shop/part")));
    fs::remove_dir_all(&part).unwrap();
    assert_eq!(typed("switch"), Ok(()));
    // `git fetch --recurse-submodules` goes there without a checkout
    fs::create_dir(top.join(".git/modules")).unwrap();
    assert!(matches!(typed("fetch"), Err(NoStart::Inside(at)) if at.ends_with(".git/modules")));
}

#[cfg(unix)]
#[test]
fn a_hook_of_the_repository_is_not_started() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    let (program, marker) = bed.program("hook", "");
    for name in ["post-checkout", "post-index-change", "reference-transaction"] {
        fs::copy(&program, top.join(".git/hooks").join(name)).unwrap();
    }
    bed.git(&top, &["checkout", "-q", "-b", "trap"]);
    assert!(fs::remove_file(&marker).is_ok(), "git starts the hook when nobody tells it otherwise");
    // the folder with the hooks can be another one, and a program can stand in the place of the watcher
    bed.git(&bed.path(), &["config", "-f", "shop/.git/config", "core.hooksPath", top.join(".git/hooks").to_str().unwrap()]);
    bed.git(&bed.path(), &["config", "-f", "shop/.git/config", "core.fsmonitor", program.to_str().unwrap()]);
    let before = before(&bed, &open(&top)).unwrap();
    let ran = git(&bed, &before, &["switch", "--quiet", "--create", "other"]);
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));
    assert!(!marker.exists());
    assert_eq!(open(&top).head.branch(), Some("other"));
}

#[test]
fn a_setting_that_the_person_has_too_is_no_objection() {
    let bed = Bed::new();
    let top = bed.repository("shop", &[("a", "")]);
    bed.git(&top, &["config", "filter.lfs.clean", "git-lfs clean -- %f"]);
    assert!(matches!(before(&bed, &open(&top)), Err(NoStart::Names { setting, .. }) if setting == "filter.lfs.clean"));
    write(&bed.path(), "home/.gitconfig", "[filter \"lfs\"]\n\tclean = git-lfs clean -- %f\n[core]\n\thooksPath = /home/ada/hooks\n");
    let words = before(&bed, &open(&top)).unwrap().words;
    // the hooks of the person are her own
    assert!(words.contains(&"core.hooksPath=/home/ada/hooks".into()), "{words:?}");
    bed.git(&top, &["config", "filter.lfs.clean", "git-lfs clean -- %f; touch /tmp/x"]);
    assert!(before(&bed, &open(&top)).is_err());
}

#[test]
fn usual_repositories_are_no_objection() {
    let bed = Bed::new();
    bed.repository("from", &[("a", "one\n")]);
    bed.git(&bed.path(), &["clone", "-q", "from", "shop"]);
    let top = bed.path().join("shop");
    bed.git(&top, &["submodule", "--quiet", "add", "../from", "part"]);
    bed.git(&top, &["worktree", "add", "-q", "-b", "second", "../second"]);
    bed.git(&top, &["branch", "--quiet", "--track", "third", "origin/main"]);
    for (at, kind) in [("shop", Kind::Own), ("second", Kind::Worktree), ("shop/part", Kind::Elsewhere)] {
        let repository = open(&bed.path().join(at));
        assert_eq!(repository.place.kind, kind);
        let before = before(&bed, &repository).unwrap_or_else(|why| panic!("{at}: {why}"));
        let ran = git(&bed, &before, &["rev-parse", "--show-toplevel"]);
        assert_eq!(String::from_utf8_lossy(&ran.stdout).trim_end(), bed.path().join(at).to_str().unwrap(), "{at}: {}", String::from_utf8_lossy(&ran.stderr));
    }
    bed.git(&bed.path(), &["clone", "-q", "--bare", "from", "store"]);
    assert!(before(&bed, &Repository::named(&bed.path().join("store")).unwrap()).is_ok());
}

/// The names that git had in version 2.56 and that start a program, or lead to other settings.
#[test]
fn a_setting_that_names_a_program_is_an_objection() {
    for name in [
        "core.sshCommand", "core.gitProxy", "core.editor", "core.pager", "core.askPass", "core.alternateRefsCommand", "core.attributesFile", "core.excludesFile", "sequence.editor", "diff.external", "diff.x.command", "diff.x.textconv",
        "filter.x.clean", "filter.x.smudge", "filter.x.process", "merge.x.driver", "mergetool.x.cmd", "difftool.x.path", "remote.x.uploadpack", "remote.x.receivepack", "remote.x.vcs", "remote.x.proxy", "credential.helper",
        "credential.https://example.org.helper", "url.x.insteadOf", "include.path", "includeIf.x.path", "gpg.program", "gpg.ssh.program", "gpg.ssh.defaultKeyCommand", "trailer.x.command", "trailer.x.cmd", "hook.x.command", "http.proxy",
        "http.sslVerify", "http.https://example.org.sslCert", "protocol.ext.allow", "uploadpack.packObjectsHook", "pager.log", "interactive.diffFilter", "man.x.cmd", "web.browser", "browser.x.cmd", "sendemail.sendmailCmd", "branch.x.mergeOptions",
        "lfs.customtransfer.x.path", "lfs.extension.x.clean", "guitool.x.cmd", "safe.directory", "something.new",
    ] {
        let setting = &Settings::listed(&format!("{name}\nvalue")).0[0];
        assert!(!is_harmless(setting), "{name}");
    }
    let update = |value: &str| is_harmless(&Settings::listed(&format!("submodule.x.update\n{value}")).0[0]);
    assert_eq!((update("rebase"), update("!touch x")), (true, false));
}
