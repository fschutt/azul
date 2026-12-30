//! What a sync takes and what it never takes: name and path globs, the base rules, the Azlin
//! tree's, a folder's `.azcloudignore`.

use std::fs;

use azul_storage::testing::TempDir;

use crate::sync::rules::{
    match_name, IgnoreFile, Rules, BOOKKEEPING, CACHE, IGNORED, IGNORE_FILE, IGNORE_FILE_MAX, INSTALL, LOG, OS,
    STATE, TEMP, VCS,
};

#[test]
fn a_name_glob_takes_stars_and_question_marks() {
    assert!(match_name("*.tmp", "a.tmp"));
    assert!(match_name("*.tmp", ".tmp"));
    assert!(!match_name("*.tmp", "a.tmpx"));
    assert!(match_name("id_rsa*", "id_rsa.pub"));
    assert!(match_name(".~lock.*#", ".~lock.Book1.xlsx#"));
    assert!(match_name("a?c", "abc"));
    assert!(!match_name("a?c", "ac"));
    assert!(match_name("*", ""));
    assert!(match_name("*-wal", "notes.db-wal"));
    assert!(match_name("**", "anything"));
}

/// The matcher that copies nothing says what the definition says: every short pattern on every short name.
#[test]
fn the_glob_matcher_follows_its_definition() {
    fn defined(glob: &[char], name: &[char]) -> bool {
        match (glob.split_first(), name.split_first()) {
            (None, None) => true,
            (Some(('*', rest)), _) => (0..=name.len()).any(|i| defined(rest, &name[i..])),
            (Some((want, rest)), Some((is, more))) => (*want == '?' || want == is) && defined(rest, more),
            _ => false,
        }
    }
    let words = |letters: &[char], longest: u32| -> Vec<String> {
        (0..=longest)
            .flat_map(|len| (0..letters.len().pow(len)).map(move |n| (len, n)))
            .map(|(len, n)| (0..len).map(|i| letters[n / letters.len().pow(i) % letters.len()]).collect())
            .collect()
    };
    // A name may hold a star itself, and letters of more than one byte.
    let names = words(&['a', '\u{e4}', '*'], 5);
    for glob in words(&['a', '\u{e4}', '*', '?'], 4) {
        let chars: Vec<char> = glob.chars().collect();
        for name in &names {
            let want = defined(&chars, &name.chars().collect::<Vec<_>>());
            assert_eq!(match_name(&glob, name), want, "{glob} on {name}");
        }
    }
}

#[test]
fn a_name_rule_takes_any_depth_and_a_path_rule_starts_at_the_root() {
    let mut rules = Rules::none();
    rules.add("*.tmp", TEMP);
    rules.add("/.azlin/", BOOKKEEPING);
    rules.add("meet/*/cache/", CACHE);
    rules.add("logs/", LOG);
    rules.add("docs/**/draft.md", "drafts");
    assert_eq!(rules.excluded("a/b/c.tmp"), Some(TEMP));
    assert_eq!(rules.excluded(".azlin/cache"), Some(BOOKKEEPING));
    assert_eq!(
        rules.excluded("notes/.azlin/cache"),
        None,
        "only at the root"
    );
    assert_eq!(rules.excluded("meet/ab1/cache/x.bin"), Some(CACHE));
    assert_eq!(rules.excluded("meet/cache/x.bin"), None);
    assert_eq!(rules.excluded("music/logs/a.txt"), Some(LOG));
    assert_eq!(
        rules.excluded("music/logs"),
        None,
        "a folder rule never takes a file of that name"
    );
    assert_eq!(rules.excluded("docs/draft.md"), Some("drafts"));
    assert_eq!(rules.excluded("docs/a/b/draft.md"), Some("drafts"));
    assert_eq!(rules.excluded_dir("music/logs"), Some(LOG));
    assert_eq!(rules.excluded_dir("music"), None);
}

#[test]
fn the_base_rules_keep_temporary_lock_os_journal_and_repository_files_out() {
    let rules = Rules::base();
    for key in [
        ".azlin/cache",
        "notes/.a.md.azul-storage-12-0.tmp",
        "notes/.config.json.azcloud-9-1.tmp",
        "sheets/.~lock.Book1.xlsx#",
        ".DS_Store",
        "photos/._IMG_1.jpg",
        "db/app.sqlite-wal",
        "code/proj/.git/HEAD",
        "dl/movie.mkv.part",
    ] {
        assert!(rules.excluded(key).is_some(), "{key}");
    }
    for key in [
        "notes/Notes/a.md",
        "code/proj/Cargo.lock",
        "calculator/history.jsonl",
        "notes/.history/4b07.json",
        "keys/vaults/abc.azkv",
        ".azcloudignore",
    ] {
        assert_eq!(rules.excluded(key), None, "{key}");
    }
}

/// X-DELTA-AZDRIVE-FILES-9. The rule was directory-only (`.git/`): a FILE or a link named `.git`
/// (the pointer file of a submodule or a linked worktree, `gitdir: ../.e`) synced as an ordinary
/// file and redirected git to a repository another participant syncs. It is left out like the
/// folder, at any depth (the other spellings are the name table's).
#[test]
fn x_delta_azdrive_files_9_a_file_or_link_named_like_a_repository_is_left_out_like_the_folder() {
    let rules = Rules::base();
    for key in [
        ".git",
        "proj/.git",
        "a/b/.hg",
        "x/.svn",
        "proj/.git/HEAD",
        "proj/sub/.git/hooks/pre-commit",
    ] {
        assert_eq!(rules.excluded(key), Some(VCS), "{key}");
    }
    assert_eq!(rules.excluded_dir("proj/.git"), Some(VCS));
    for key in [
        "proj/.gitignore",
        "proj/.gitattributes",
        "proj/my.git",
        "gits/readme.md",
        ".hgignore",
        "proj/.svnignore",
    ] {
        assert_eq!(rules.excluded(key), None, "{key}");
    }
}

#[test]
fn the_azlin_tree_also_keeps_caches_logs_locks_and_secret_shaped_files_out() {
    let rules = Rules::azlin_data();
    for key in [
        "music/cache/cover.jpg",
        "reader/books/x/.cache/page1.png",
        "term/session.log",
        "mail/acct/logs/sync.txt",
        "app/state.lock",
        "mail/dkim.pem",
        "code/.env",
        "x/id_ed25519",
        "drive/credentials.json",
    ] {
        assert!(rules.excluded(key).is_some(), "{key}");
    }
    assert_eq!(rules.excluded("music/library.json"), None);
    assert_eq!(rules.excluded("contacts/ab.vcf"), None);
    let home = Rules::azlin_home();
    assert_eq!(home.excluded("azcloud/secrets.json"), Some(STATE));
    assert_eq!(home.excluded("config.json"), None);
}

#[test]
fn an_ignore_file_adds_its_lines_and_skips_comments() {
    let mut rules = Rules::base();
    rules.add_ignore_file("# exports are rebuilt\nsheets/exports/\n\n*.bak\n");
    assert_eq!(rules.excluded("sheets/exports/Book1.pdf"), Some(IGNORED));
    assert_eq!(rules.excluded("a/b.bak"), Some(IGNORED));
    assert_eq!(rules.excluded("sheets/b.xlsx"), None);
    assert!(!rules.add("# just a comment", IGNORED));
    assert!(!rules.add("/", IGNORED));
}

/// P11 names a Linux volume's trash (`.Trash-<uid>`) and fsck's `lost+found` among the
/// systems' bookkeeping, and the base rules had neither: a pairing rooted at a volume sent
/// both up (KDRIVE-007).
#[test]
fn a_linux_volume_trash_and_lost_and_found_never_sync() {
    let rules = Rules::base();
    assert_eq!(rules.excluded(".Trash-1000/files/old.txt"), Some(OS));
    assert_eq!(rules.excluded("disk/.Trash-0/info/a.trashinfo"), Some(OS));
    assert_eq!(rules.excluded("lost+found/#123"), Some(OS));
    assert_eq!(rules.excluded_dir("lost+found"), Some(OS));
    // Only the folders: a file of such a name is a user's.
    assert_eq!(rules.excluded(".Trash-notes.txt"), None);
    assert_eq!(rules.excluded("lost+found"), None);
}

/// A `!` line took nothing back: `!keep/node_modules/` was read as a folder named
/// "!keep", so the re-included subtree never synced (FILEN-022). The last rule that
/// matches decides, as in `.gitignore`.
#[test]
fn a_negated_rule_takes_back_what_the_rules_before_it_excluded() {
    let mut rules = Rules::base();
    rules.add_ignore_file("node_modules/\n!keep/node_modules/\n");
    assert_eq!(rules.excluded("node_modules/x.js"), Some(IGNORED));
    assert_eq!(rules.excluded("app/node_modules/x.js"), Some(IGNORED));
    assert_eq!(rules.excluded("keep/node_modules/y.js"), None);
    assert_eq!(rules.excluded_dir("keep/node_modules"), None);
    // A rule after the `!` excludes again.
    rules.add_ignore_file("keep/node_modules/*.map\n");
    assert_eq!(rules.excluded("keep/node_modules/y.js.map"), Some(IGNORED));
    // A base rule is taken back too ...
    let mut logs = Rules::azlin_data();
    logs.add_ignore_file("!keep.log\n");
    assert_eq!(logs.excluded("keep.log"), None);
    assert_eq!(logs.excluded("other.log"), Some(LOG));
}

/// ... but never the folder's own bookkeeping, and a file inside an excluded folder
/// stays excluded (the folder is not walked).
#[test]
fn no_negated_rule_takes_back_the_bookkeeping_or_a_file_in_an_excluded_folder() {
    let mut rules = Rules::base();
    rules.add_ignore_file("!/.azlin/\n!.azlin/index.json\nbuild/\n!build/keep.txt\n");
    assert_eq!(rules.excluded(".azlin/index.json"), Some(BOOKKEEPING));
    assert_eq!(rules.excluded_dir(".azlin"), Some(BOOKKEEPING));
    assert_eq!(rules.excluded("build/keep.txt"), Some(IGNORED));
    let mut home = Rules::azlin_home();
    home.add_ignore_file("!azcloud/\n");
    assert_eq!(home.excluded("azcloud/secrets.json"), Some(STATE));
}

/// The ignore file comes with a shared drive. A line of another member sent the `.git` of a project, with the token in the address of its remote, and
/// keys that lay in the folder.
#[test]
fn no_line_of_an_ignore_file_sends_a_repository_or_a_secret() {
    let mut rules = Rules::azlin_data();
    rules.add_ignore_file("!.git\n!.git/\n!**/.git\n!*.pem\n!.env\n!*\n");
    for key in ["shop/.git/config", ".git", "shop/.hg/hgrc", "keys/server.pem", "shop/.env", "id_ed25519"] {
        assert!(rules.excluded(key).is_some(), "{key}");
    }
    assert!(rules.excluded_dir("shop/.git").is_some());
    assert_eq!(rules.excluded("a.log"), None, "other rules can be taken back");
}

#[test]
fn a_line_that_names_a_repository_or_a_secret_in_vain_is_known() {
    let mut rules = Rules::azlin_data();
    rules.add_ignore_file("!.git\n!site/*.pem\n!old/.env\nold/.env\n!*/\n");
    let line = |key: &str, is_dir: bool| rules.line_in_vain(key, is_dir).map(|rule| (rule.pattern.as_str(), rule.has_a_name()));
    assert_eq!(line("shop/.git", false), Some(("!.git", true)));
    assert_eq!(line("site/server.pem", false), Some(("!site/*.pem", true)));
    assert_eq!(line("shop/.svn/entries", false), Some(("!*/", false)), "it means every folder");
    // No line takes them in, the last line leaves it out again, or it syncs.
    for key in ["server.pem", "old/.env", "notes.txt", "cache/x"] {
        assert_eq!(line(key, false), None, "{key}");
    }
}

/// `\!` is a literal `!` at a pattern's start, not a negation.
#[test]
fn an_escaped_bang_is_a_name_that_starts_with_it() {
    let mut rules = Rules::none();
    rules.add_ignore_file("\\!important.txt\n");
    assert_eq!(rules.excluded("!important.txt"), Some(IGNORED));
    assert_eq!(rules.excluded("important.txt"), None);
}

/// AZ-Y5. The `.azlin` folder holds the installed programs (`apps/<app>/current/..`, the
/// `staged.json` and `request.json` of an update) and the links to them (`bin/`). A synced file
/// there is run at the next start with no signature chain involved: the folder's sync leaves them
/// out, on both sides, and no `!` rule takes them back.
#[test]
fn az_y5_the_install_tree_of_the_azlin_folder_is_never_synced() {
    let home = Rules::azlin_home();
    for key in [
        "apps/azdrive/current/AzDrive",
        "apps/azdrive/staged.json",
        "apps/azmail/request.json",
        "apps/azmail/current.json",
        "bin/azdrive",
        "bin/git",
    ] {
        assert!(home.excluded(key).is_some(), "{key}");
    }
    assert_eq!(
        home.excluded("apps/azdrive/current/AzDrive"),
        Some(crate::sync::rules::INSTALL)
    );
    // The rest of the folder syncs, and a folder of that name deeper down is the user's.
    for key in [
        "config.json",
        "notes/apps/x.md",
        "docs/bin/tool",
        "appsy/x",
        "binders/x",
        "roots/company.pem.txt",
    ] {
        assert_eq!(home.excluded(key), None, "{key}");
    }
    // Not the data root's: a data root's `apps/` is somebody's folder.
    for key in ["apps/x/y", "bin/z"] {
        assert_eq!(Rules::azlin_data().excluded(key), None, "{key}");
        assert_eq!(Rules::base().excluded(key), None, "{key}");
    }
    // A rule that takes back is never taken for the install tree's.
    let mut home = Rules::azlin_home();
    home.add("!/apps/", "back");
    home.add("!apps/azdrive/current/AzDrive", "back");
    home.add_ignore_file("!bin/\n!apps/\n");
    assert!(home.excluded("apps/azdrive/current/AzDrive").is_some());
    assert!(home.excluded("bin/azdrive").is_some());
}

/// X-DELTA-AZDRIVE-FILES-32 (g): `Apps/` is `apps/` on APFS and NTFS: the engine's own folders (the
/// bookkeeping, the state, the install tree) are left out in whatever case a disk reads them, and a
/// synced file there is run with no signature chain. Other rules stay as exact as they were.
#[test]
fn x_delta_azdrive_files_32_the_engines_own_folders_are_left_out_in_any_case() {
    let home = Rules::azlin_home();
    for key in [
        "Apps/azdrive/current/AzDrive",
        "APPS/azmail/request.json",
        "BIN/azdrive",
        "Bin/git",
        "Azcloud/secrets.json",
        "AZCLOUD/x",
    ] {
        assert!(home.excluded(key).is_some(), "{key}");
    }
    assert_eq!(home.excluded("Apps/x"), Some(INSTALL));
    assert_eq!(home.excluded("Azcloud/x"), Some(STATE));
    let base = Rules::base();
    assert_eq!(base.excluded(".AZLIN/index.json"), Some(BOOKKEEPING));
    assert_eq!(base.excluded_dir(".Azlin"), Some(BOOKKEEPING));
    // The anchored rules are about the root: a user's `docs/Apps/` is hers.
    assert_eq!(home.excluded("docs/Apps/x"), None);
    assert_eq!(home.excluded("docs/apps/x"), None);
    // An ordinary rule is as exact as before.
    assert_eq!(base.excluded("a.TMP"), None);
    assert_eq!(base.excluded("a.tmp"), Some(TEMP));
}

/// The rules of a folder whose ignore file has these bytes.
fn read_from(bytes: &[u8]) -> Rules {
    let folder = TempDir::new("azcloud-ignore-file");
    fs::write(folder.path().join(IGNORE_FILE), bytes).unwrap();
    let mut rules = Rules::base();
    rules.read_ignore_file(folder.path());
    rules
}

/// `echo private/ > .azcloudignore` in the PowerShell of Windows writes UTF-16, the Editor may put a mark
/// before UTF-8: both were read as no ignore file or as another first line, and the folder went up.
#[test]
fn an_ignore_file_as_windows_writes_it_leaves_out_what_it_names() {
    let text = "private/\r\n*.log\r\n";
    let units = |mark: &[u8], bytes: fn(u16) -> [u8; 2]| {
        let mut all = mark.to_vec();
        all.extend(text.encode_utf16().flat_map(bytes));
        all
    };
    for bytes in [
        text.as_bytes().to_vec(),
        [b"\xEF\xBB\xBF".as_slice(), text.as_bytes()].concat(),
        units(b"\xFF\xFE", u16::to_le_bytes),
        units(b"\xFE\xFF", u16::to_be_bytes),
    ] {
        let rules = read_from(&bytes);
        assert_eq!(*rules.ignore_file(), IgnoreFile::Known, "{bytes:?}");
        assert_eq!(rules.excluded("private/diary.txt"), Some(IGNORED), "{bytes:?}");
        assert_eq!(rules.excluded("a.log"), Some(IGNORED), "{bytes:?}");
        assert_eq!(rules.excluded("a.txt"), None, "{bytes:?}");
    }
}

#[test]
fn an_ignore_file_that_cannot_be_read_is_not_a_folder_without_one() {
    let unreadable = |rules: &Rules| matches!(rules.ignore_file(), IgnoreFile::Unreadable(_));
    assert!(unreadable(&read_from(b"B\xFCcher/\n")), "neither UTF-8 nor UTF-16");
    assert!(unreadable(&read_from(b"\xFF\xFEa")), "half a character");
    let large = usize::try_from(IGNORE_FILE_MAX).unwrap() + 1;
    assert!(unreadable(&read_from(&vec![b'#'; large])), "over the limit");

    let folder = TempDir::new("azcloud-ignore-none");
    let read = || {
        let mut rules = Rules::base();
        rules.read_ignore_file(folder.path());
        rules
    };
    assert_eq!(read(), Rules::base(), "no file: the base rules, and known");
    #[cfg(unix)]
    {
        let at = folder.path().join(IGNORE_FILE);
        std::os::unix::fs::symlink(folder.path().join("gone"), &at).unwrap();
        assert!(unreadable(&read()), "a link to nothing");
        fs::remove_file(&at).unwrap();
    }
    fs::create_dir(folder.path().join(IGNORE_FILE)).unwrap();
    assert!(unreadable(&read()), "a folder of that name");
}
