use super::*;

fn list(patterns: &[&str]) -> Vec<String> {
    patterns.iter().map(|pattern| pattern.to_string()).collect()
}

#[test]
fn a_filter_fits_as_the_pages_of_github_say() {
    for (pattern, yes, no) in [
        ("feature/*", &["feature/my-branch", "feature/"][..], &["feature/a/b", "feature", "xfeature/a"][..]),
        ("feature/**", &["feature/beta-a/my-branch", "feature/a"], &["features/a"]),
        ("main", &["main"], &["Main", "main2", "a/main"]),
        ("*", &["main", "releases"], &["all/the/branches"]),
        ("**", &["all/the/branches", "main"], &[]),
        ("*feature", &["mona-feature", "feature"], &["a/feature"]),
        ("v2*", &["v2", "v2.0", "v2.9"], &["v1", "a/v2"]),
        ("v[12].[0-9]+.[0-9]+", &["v1.10.1", "v2.0.0"], &["v3.1.1", "v1.1", "v1..1", "v1.1.x"]),
        ("v1?.0", &["v.0", "v1.0"], &["v11.0"]),
        ("a\\*b", &["a*b"], &["axb"]),
        ("[a-c]x", &["ax", "cx"], &["dx", "x", "-x"]),
        ("rel-+", &["rel-", "rel---"], &["rel", "rel-a"]),
        ("", &[""], &["a"]),
    ] {
        for name in yes {
            assert!(fits(pattern, name), "{pattern} {name}");
        }
        for name in no {
            assert!(!fits(pattern, name), "{pattern} {name}");
        }
    }
    // a pattern that is not understood fits nothing, and one that repeats does not take for ever
    assert!(!fits("v[1", "v1") && !fits("a\\", "a") && !fits(&"a".repeat(600), &"a".repeat(600)));
    assert!(!fits(&"**a".repeat(150), &"a".repeat(149)));
}

#[test]
fn the_last_filter_that_fits_decides() {
    let patterns = list(&["releases/**", "!releases/**-alpha", "releases/9-alpha"]);
    assert!(passes(&patterns, "releases/10"));
    assert!(!passes(&patterns, "releases/10-alpha"));
    assert!(passes(&patterns, "releases/9-alpha"));
    assert!(!passes(&patterns, "main") && !passes(&[], "main"));
}

#[test]
fn a_ref_is_taken_in_full_only() {
    for bad in ["main", "", "refs/heads", "refs/tags/", "refs/remotes/origin/main", "refs/pull/7a/merge", "refs/pull//merge", "refs/heads/a b", "refs/heads/-x/.y"] {
        assert!(RunRef::parse(bad).is_err(), "{bad}");
    }
    let of = |full: &str| RunRef::parse(full).unwrap();
    assert_eq!(of("refs/heads/v1").what(), Kind::Branch("v1"));
    assert_eq!(of("refs/tags/v1").what(), Kind::Tag("v1"));
    assert_eq!(of("refs/pull/7/merge").what(), Kind::Pull);
    assert_eq!(of("refs/merge-requests/7/head").what(), Kind::Pull);
}

#[test]
fn a_job_reads_the_ref_that_its_run_was_given() {
    let mut facts = Context::new();
    RunRef::parse("refs/heads/main").unwrap().put(&mut facts);
    let is = |facts: &Context, source: &str| crate::expr::condition(source, facts);
    use crate::expr::Tri;
    assert_eq!(is(&facts, "github.ref == 'refs/heads/main' && github.ref_name == 'main' && github.ref_type == 'branch' && github.base_ref == ''"), Tri::True);
    let mut facts = Context::new();
    let pull = RunRef::parse("refs/pull/7/merge").unwrap();
    pull.put(&mut facts);
    // a pull request has a base; that it is not known is not the same as none
    assert_eq!(is(&facts, "github.base_ref == 'main'"), Tri::Unknown);
    assert_eq!(is(&facts, "github.event.pull_request.base.ref == 'main'"), Tri::Unknown);
    let whole = pull.between(Some("main"), Some("a$(b)")).unwrap().doing("opened").unwrap();
    let mut facts = Context::new();
    whole.put(&mut facts);
    assert_eq!(is(&facts, "github.event.pull_request.base.ref == 'main' && github.event.pull_request.head.ref == 'a$(b)' && github.event.action == 'opened'"), Tri::True);
    let variables = whole.variables();
    let back = given(&|name| variables.iter().find(|(there, _)| *there == name).map(|(_, value)| value.clone())).unwrap();
    assert_eq!(back, whole);
    assert_eq!(given(&|_| None), None);
    assert_eq!(words(&whole), ["--as", "refs/pull/7/merge", "--base", "main", "--head", "a$(b)", "--action", "opened"]);
    assert!(RunRef::parse("refs/heads/main").unwrap().doing("opened").is_err() && RunRef::parse("refs/pull/7/merge").unwrap().doing("closed").is_err());
}

#[test]
fn a_push_says_its_ref_in_the_event_too_and_has_no_pull_request() {
    use crate::expr::Tri;
    let mut facts = Context::new();
    RunRef::parse("refs/heads/topic").unwrap().put(&mut facts);
    let is = |source: &str| crate::expr::condition(source, &facts);
    assert_eq!(is("github.event.ref == 'refs/heads/topic'"), Tri::True);
    assert_eq!(is("github.event.ref == 'refs/heads/master'"), Tri::False);
    assert_eq!(is("github.event.pull_request.base.ref == 'main'"), Tri::False);
    assert_eq!(is("github.event.pull_request"), Tri::False);
}

#[test]
fn a_name_that_says_the_ref_in_any_way_is_about_it() {
    for name in ["github.ref", "GitHub.Ref_Name", "github.ref_protected", "github", "github.event", "github.event.ref", "github.event.pull_request.base.ref", "github.event.repository.default_branch"] {
        assert!(about(name), "{name}");
    }
    for name in ["github.repository", "github.sha", "github.event_name", "github.event.action", "needs.a.outputs.ref", "inputs.ref", "github.event.pull_request.head.repo.full_name", "github.event.pull_request.base.sha"] {
        assert!(!about(name), "{name}");
    }
    assert!(speaks_of("${{ github.ref == 'refs/heads/main' }}") && speaks_of("$GITHUB_BASE_REF") && !speaks_of("echo ${{ github.repository }}"));
    for line in ["echo release=$([ \"$GITHUB_REF\" = refs/heads/main ] && echo true)", "BRANCH=${GITHUB_REF##*/}", "case $GITHUB_REF_NAME in", "echo \"b=$GITHUB_REF_NAME\" >> $GITHUB_OUTPUT", "${{ startsWith(github.ref, 'refs/tags/') }}", "[[ $GITHUB_BASE_REF == main ]]"] {
        assert!(works_out(line), "{line}");
    }
    for line in ["echo \"on $GITHUB_REF_NAME\"", "git diff --name-only origin/$GITHUB_BASE_REF... | grep -q x && echo r=1 >> $GITHUB_OUTPUT", "${{ github.head_ref }}", "git fetch origin ${{ github.event.pull_request.base.sha }}", "echo r=1 >> $GITHUB_OUTPUT"] {
        assert!(!works_out(line), "{line}");
    }
}

#[test]
fn a_git_file_that_names_another_computer_is_not_followed() {
    let root = std::env::temp_dir().join(format!("azci-ref-share-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    assert!(matches!(git_folder(&root), GitFolder::None));
    let long = format!("gitdir: //host/share{}\n", " ".repeat(8 << 10));
    for text in ["gitdir: //host/share\n", "gitdir: \\\\host\\share", "gitdir: /\\host/share", "gitdir: \\/host/share", "something else", &long] {
        fs::write(root.join(".git"), text).unwrap();
        assert!(matches!(git_folder(&root), GitFolder::NotFollowed), "{text}");
        assert_eq!((of_checkout(&root), crate::github::origin(&root)), (None, None), "{text}");
    }
    fs::write(root.join(".git"), "gitdir: ../other/.git/worktrees/one\n").unwrap();
    assert!(matches!(git_folder(&root), GitFolder::Here(folder) if folder == root.join("../other/.git/worktrees/one")));
    fs::remove_file(root.join(".git")).unwrap();
    fs::remove_dir(&root).unwrap();
}
