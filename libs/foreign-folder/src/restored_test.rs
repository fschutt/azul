use super::*;
use crate::carried::CONFIG_BYTES;

/// The new names, by the old ones.
fn moved<'w>(ways: &[&'w str]) -> Vec<(&'w str, String)> {
    let found = aside(ways.iter().map(|way| way.as_bytes()));
    found.into_iter().map(|one| (ways[one.at], one.name)).collect()
}

fn pairs(all: &[(&'static str, &str)]) -> Vec<(&'static str, String)> {
    all.iter().map(|(was, is)| (*was, (*is).to_string())).collect()
}

#[test]
fn hooks_and_settings_of_every_repository_get_a_name_that_git_does_not_read() {
    let bare = moved(&["a", "a/HEAD", "a/objects", "a/refs", "a/config", "a/hooks", "a/hooks/post-update", "a/description"]);
    assert_eq!(bare, pairs(&[("a/config", "config.restored"), ("a/hooks", "hooks.restored")]));
    // the folder that is restored is a repository itself
    assert_eq!(moved(&["", "HEAD", "objects", "refs", "hooks"]), pairs(&[("hooks", "hooks.restored")]));
    // a checkout, a module of it, and another checkout of the same repository
    let found = moved(&[
        "s/.git",
        "s/.git/config",
        "s/.git/modules/m/HEAD",
        "s/.git/modules/m/hooks",
        "s/.git/modules/m/objects",
        "s/.git/modules/m/refs",
        "s/.git/worktrees/w/HEAD",
        "s/.git/worktrees/w/commondir",
        "s/.git/worktrees/w/config.worktree",
    ]);
    assert_eq!(
        found,
        pairs(&[
            ("s/.git/config", "config.restored"),
            ("s/.git/modules/m/hooks", "hooks.restored"),
            ("s/.git/worktrees/w/config.worktree", "config.worktree.restored"),
        ])
    );
}

/// git starts the commands of a rebase when the person goes on with it, and the merge strategy that a rebase or a cherry-pick names is a program too.
#[test]
fn a_rebase_under_way_gets_a_name_that_git_does_not_read() {
    let found = moved(&[
        "s/.git",
        "s/.git/rebase-merge",
        "s/.git/rebase-merge/git-rebase-todo",
        "s/.git/rebase-merge/strategy",
        "s/.git/rebase-apply",
        "s/.git/sequencer",
        "s/.git/worktrees/w/HEAD",
        "s/.git/worktrees/w/commondir",
        "s/.git/worktrees/w/Rebase-Merge",
        "docs/sequencer",
    ]);
    assert_eq!(
        found,
        pairs(&[
            ("s/.git/rebase-merge", "rebase-merge.restored"),
            ("s/.git/rebase-apply", "rebase-apply.restored"),
            ("s/.git/sequencer", "sequencer.restored"),
            ("s/.git/worktrees/w/Rebase-Merge", "rebase-merge.restored"),
        ])
    );
}

/// `a/HEAD` with `a/commondir` makes a repository of two folders, and git takes the hooks of the second one.
#[test]
fn a_repository_in_two_folders_is_one_too() {
    let found = moved(&["a/HEAD", "a/commondir", "b/objects", "b/refs", "b/hooks"]);
    assert_eq!(found, pairs(&[("b/hooks", "hooks.restored")]));
}

#[test]
fn a_disk_that_ignores_upper_and_lower_case_finds_none_of_them() {
    let found = moved(&["a/HEAD", "a/Objects", "a/refs", "a/HOOKS", "a/con\u{fb01}g", "s/.GIT/config"]);
    assert_eq!(found, pairs(&[("a/HOOKS", "hooks.restored"), ("a/con\u{fb01}g", "config.restored"), ("s/.GIT/config", "config.restored")]));
}

#[test]
fn a_folder_that_is_no_repository_keeps_its_names() {
    let found = moved(&["etc/config", "etc/hooks", "etc/HEAD", "etc/refs", "app/objects", "app/hooks"]);
    assert!(found.is_empty(), "{found:?}");
}

/// The folder was restored and backed up before.
#[test]
fn a_name_that_is_taken_stays_with_its_owner() {
    let found = moved(&["a/HEAD", "a/objects", "a/refs", "a/hooks", "a/Hooks.Restored", "a/hooks.restored-2"]);
    assert_eq!(found, pairs(&[("a/hooks", "hooks.restored-3")]));
}

#[test]
fn a_name_that_is_no_text_changes_no_answer() {
    let ways: [&[u8]; 4] = [b"\xff/objects", b"\xff/refs", b"\xff/hooks", b"\xfe/hooks"];
    let found = aside(ways.into_iter());
    assert_eq!(found.iter().map(|one| (one.at, one.folder)).collect::<Vec<_>>(), [(2, &b"\xff"[..])]);
}

/// What a hostile `config` can start, beside the settings that the data needs.
#[test]
fn our_settings_say_only_how_the_data_is_kept() {
    let theirs = "[core]\n\trepositoryformatversion = 1\n\tbare = false\n\tfilemode = off\n\tsymlinks = maybe\n\tsshCommand = /tmp/x\n\tfsmonitor = /tmp/x\n\
                  \thooksPath = /tmp\n\tworktree = /home\n[extensions]\n\tobjectFormat = sha256\n\trefStorage = reftable\n\tpreciousObjects\n\tworktreeConfig = true\n\
                  [include]\n\tpath = /tmp/more\n[filter \"x\"]\n\tclean = /tmp/x\n[remote \"origin\"]\n\turl = ext::/tmp/x\n[alias]\n\tst = !/tmp/x\n";
    let ours = settings(theirs.as_bytes()).unwrap();
    let all: Vec<(String, String, String)> =
        Settings::read(&ours).unwrap().0.into_iter().map(|one| (one.section.to_string(), one.name, one.value.unwrap())).collect();
    let line = |section: &str, name: &str, value: &str| (section.to_string(), name.to_string(), value.to_string());
    assert_eq!(
        all,
        [
            line("core", "repositoryformatversion", "1"),
            line("core", "bare", "false"),
            line("core", "filemode", "false"),
            line("extensions", "objectformat", "sha256"),
            line("extensions", "refstorage", "reftable"),
            line("extensions", "preciousobjects", "true"),
        ]
    );
}

/// `git gc` must not remove what a setting protects that nobody here knows. So git opens such a repository only with its own settings.
#[test]
fn a_repository_that_is_kept_in_an_unknown_way_is_closed() {
    let large = "#".repeat(CONFIG_BYTES + 1);
    let unknown = [
        "[core]\n\trepositoryformatversion = 1\n[extensions]\n\tpartialClone = origin\n",
        "[core]\n\trepositoryformatversion = 2\n",
        "[extensions]\n\trefStorage = reftable:///etc\n",
        "[extensions]\n\tpreciousObjects = perhaps\n",
        "bare = true\n",
        large.as_str(),
    ];
    for theirs in unknown {
        assert!(settings(theirs.as_bytes()).is_err(), "{}", &theirs[..60.min(theirs.len())]);
    }
    assert!(settings(b"\xff").is_err());
    let closed = Settings::read(CLOSED).unwrap();
    assert_eq!(closed.last("core", None, "repositoryformatversion"), Some("1"), "with 0 git reads no extension");
    assert!(closed.0.iter().any(|one| one.section == "extensions"));
}
