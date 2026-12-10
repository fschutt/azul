use super::*;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azforge-origin-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    dir
}

const CONFIG: &str = "[core]\n\trepositoryformatversion = 0\n[remote \"upstream\"]\n\turl = https://github.com/up/stream.git\n\tfetch = +refs/heads/*:refs/remotes/upstream/*\n[remote \"origin\"]\n\turl = git@github.com:acme/widgets.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n[branch \"main\"]\n\tremote = origin\n";

#[test]
fn the_url_of_origin_is_read_from_a_config() {
    assert_eq!(url_in(CONFIG).as_deref(), Some("git@github.com:acme/widgets.git"), "origin, though upstream comes first");
}

#[test]
fn the_remote_comes_with_its_name_for_a_fetch() {
    assert_eq!(
        remote_in(CONFIG),
        Some((String::from("origin"), String::from("git@github.com:acme/widgets.git")))
    );
    let config = "[remote \"fork\"]\n\turl = https://example.org/me/repo\n";
    assert_eq!(remote_in(config), Some((String::from("fork"), String::from("https://example.org/me/repo"))));
    assert_eq!(remote_in("[core]\n\tbare = false\n"), None);
}

#[test]
fn a_config_without_origin_gives_the_first_remote() {
    let config = "[remote \"fork\"]\n\turl = https://example.org/me/repo\n[remote \"other\"]\n\turl = https://example.org/x/y\n";
    assert_eq!(url_in(config).as_deref(), Some("https://example.org/me/repo"));
}

#[test]
fn a_config_with_no_remote_or_no_url_gives_none() {
    assert_eq!(url_in("[core]\n\tbare = false\n"), None);
    assert_eq!(url_in("[remote \"origin\"]\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n"), None);
    assert_eq!(url_in("[remote \"origin\"]\n\turl =\n"), None, "an empty url is none");
    assert_eq!(url_in(""), None);
}

#[test]
fn comments_quotes_and_other_sections_with_a_url_key_are_read_right() {
    let config = "# a comment\n[submodule \"lib\"]\n\turl = https://example.org/not/this\n[REMOTE \"origin\"]\n\t; another\n\tURL = \"https://example.org/acme/app.git\" # trailing\n";
    assert_eq!(url_in(config).as_deref(), Some("https://example.org/acme/app.git"));
}

#[test]
fn a_folder_inside_a_repository_finds_the_remote_of_the_repository() {
    let dir = scratch("nested");
    std::fs::create_dir_all(dir.join(".git")).expect("git dir");
    std::fs::create_dir_all(dir.join("src/deep")).expect("folders");
    std::fs::write(dir.join(".git/config"), CONFIG).expect("config");
    let repo = find_repo(&dir.join("src/deep")).expect("a repository");
    assert_eq!(repo.root, dir);
    assert_eq!(repo.git_dir, dir.join(".git"));
    assert_eq!(remote_url(&dir.join("src/deep")).as_deref(), Some("git@github.com:acme/widgets.git"));
    let _cleanup = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_folder_with_no_git_directory_is_not_the_root_of_a_repository() {
    // A parent of the temp folder may be a repository (a developer's home); the folder itself is not the root.
    let dir = scratch("none");
    assert!(find_repo(&dir).is_none_or(|repo| repo.root != dir));
    let _cleanup = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_worktree_reads_the_config_of_the_main_repository() {
    let dir = scratch("worktree");
    let main = dir.join("main");
    std::fs::create_dir_all(main.join(".git/worktrees/wt")).expect("main git dir");
    std::fs::write(main.join(".git/config"), CONFIG).expect("config");
    std::fs::write(main.join(".git/worktrees/wt/commondir"), "../../../examples\n").expect("commondir");
    let tree = dir.join("wt");
    std::fs::create_dir_all(&tree).expect("worktree");
    std::fs::write(tree.join(".git"), format!("gitdir: {}\n", main.join(".git/worktrees/wt").display())).expect(".git file");
    let repo = find_repo(&tree).expect("a repository");
    assert_eq!(repo.root, tree, "the working tree is the worktree's folder");
    assert_eq!(remote_url(&tree).as_deref(), Some("git@github.com:acme/widgets.git"));
    let _cleanup = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_git_file_without_a_gitdir_line_is_no_repository() {
    let dir = scratch("badfile");
    std::fs::write(dir.join(".git"), "nonsense\n").expect(".git file");
    assert_eq!(find_repo(&dir), None);
    let _cleanup = std::fs::remove_dir_all(&dir);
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
