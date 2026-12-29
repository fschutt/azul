use azul_testroom::Room;

use super::*;

const CONFIG: &str = "[core]\n\trepositoryformatversion = 0\n[remote \"upstream\"]\n\turl = https://github.com/up/stream.git\n\tfetch = +refs/heads/*:refs/remotes/upstream/*\n[remote \"origin\"]\n\turl = git@github.com:acme/widgets.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n[branch \"main\"]\n\tremote = origin\n";

/// A git folder without commits, with these settings.
fn git_dir(at: &Path, config: &str) {
    for folder in ["objects", "refs"] {
        std::fs::create_dir_all(at.join(folder)).expect("a folder");
    }
    std::fs::write(at.join("HEAD"), "ref: refs/heads/main\n").expect("HEAD");
    std::fs::write(at.join("config"), config).expect("config");
}

/// The path without links on the way: a Mac has its folder for temporary files behind one.
fn real(at: &Path) -> PathBuf {
    std::fs::canonicalize(at).expect("the folder is there")
}

#[test]
fn a_folder_inside_a_repository_finds_the_remote_of_the_repository() {
    let dir = Room::new("nested");
    git_dir(&dir.join(".git"), CONFIG);
    std::fs::create_dir_all(dir.join("src/deep")).expect("folders");
    let repo = find_repo(&dir.join("src/deep")).expect("a repository");
    assert_eq!(repo.root, real(dir.path()));
    assert_eq!(repo.git_dir, real(&dir.join(".git")));
    // `origin`, though `upstream` comes first
    assert_eq!(remote_url(&dir.join("src/deep")).as_deref(), Some("git@github.com:acme/widgets.git"));
    assert_eq!(remote_of(&dir), Some((String::from("origin"), String::from("git@github.com:acme/widgets.git"))));
}

#[test]
fn a_repository_without_origin_gives_the_first_remote_with_an_address() {
    let dir = Room::new("fork");
    for (config, url) in [
        ("[remote \"none\"]\n\turl =\n[remote \"fork\"]\n\turl = https://example.org/me/repo\n[remote \"other\"]\n\turl = https://example.org/x/y\n", Some("https://example.org/me/repo")),
        ("# a comment\n[submodule \"lib\"]\n\turl = https://example.org/not/this\n[REMOTE \"origin\"]\n\t; another\n\tURL = \"https://example.org/acme/app.git\" # trailing\n", Some("https://example.org/acme/app.git")),
        ("[core]\n\tbare = false\n", None),
        ("[remote \"origin\"]\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n", None),
        ("", None),
    ] {
        git_dir(&dir.join(".git"), config);
        assert_eq!(remote_url(&dir).as_deref(), url, "{config}");
    }
}

#[test]
fn a_folder_with_no_git_directory_is_not_the_root_of_a_repository() {
    // A parent of the temp folder may be a repository (a developer's home); the folder itself is not the root.
    let dir = Room::new("none");
    assert!(find_repo(&dir).is_none_or(|repo| repo.root != real(dir.path())));
}

#[test]
fn a_worktree_reads_the_config_of_the_main_repository() {
    let dir = Room::new("worktree");
    let main = dir.join("main");
    git_dir(&main.join(".git"), CONFIG);
    let record = main.join(".git/worktrees/wt");
    std::fs::create_dir_all(&record).expect("the record of the worktree");
    let tree = dir.join("wt");
    std::fs::create_dir_all(&tree).expect("worktree");
    for (file, text) in [
        (record.join("HEAD"), String::from("ref: refs/heads/main\n")),
        (record.join("commondir"), String::from("../..\n")),
        (record.join("gitdir"), format!("{}\n", tree.join(".git").display())),
        (tree.join(".git"), format!("gitdir: {}\n", record.display())),
    ] {
        std::fs::write(file, text).expect("a file of git");
    }
    let repo = find_repo(&tree).expect("a repository");
    assert_eq!(repo.root, real(&tree), "the working tree is the worktree's folder");
    assert_eq!(remote_url(&tree).as_deref(), Some("git@github.com:acme/widgets.git"));
}

#[test]
fn a_git_file_without_a_gitdir_line_is_no_repository() {
    let dir = Room::new("badfile");
    std::fs::write(dir.join(".git"), "nonsense\n").expect(".git file");
    assert_eq!(find_repo(&dir), None);
}

#[test]
fn github_pages_have_no_dash_and_gitlab_pages_do() {
    assert_eq!(web_url("github.com", "acme/widgets", Web::Releases), "https://github.com/acme/widgets/releases");
    assert_eq!(web_url("github.com", "acme/widgets", Web::Release("v1.2")), "https://github.com/acme/widgets/releases/tag/v1.2");
    assert_eq!(web_url("github.com", "acme/widgets", Web::NewIssue), "https://github.com/acme/widgets/issues/new");
    assert_eq!(web_url("gitlab.com", "grp/sub/app", Web::Releases), "https://gitlab.com/grp/sub/app/-/releases");
    assert_eq!(web_url("gitlab.com", "grp/sub/app", Web::Release("v1.2")), "https://gitlab.com/grp/sub/app/-/releases/v1.2");
    assert_eq!(web_url("git.corp.example", "t/r", Web::NewIssue), "https://git.corp.example/t/r/-/issues/new");
    assert_eq!(web_url("GitHub.example.org", "t/r", Web::Releases), "https://GitHub.example.org/t/r/releases", "an enterprise host named github");
}

#[test]
fn a_tag_is_encoded_for_the_address() {
    assert_eq!(web_url("github.com", "a/b", Web::Release("v1.0+rc 1#x")), "https://github.com/a/b/releases/tag/v1.0%2Brc%201%23x");
    assert_eq!(web_url("gitlab.com", "a/b", Web::Release("rel/2.0")), "https://gitlab.com/a/b/-/releases/rel/2.0", "a slash stays");
    assert_eq!(web_url("gitlab.com", "a/b", Web::Release("\u{e9}")), "https://gitlab.com/a/b/-/releases/%C3%A9", "bytes of utf-8");
}
