#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use super::*;

use azul_testroom::Room;

use crate::cli::ProcessSpawner;
use crate::fold::fold;
use crate::ops::{seal, EntityKind, Op, Pack, Sealed};
use crate::store::{ShardKind, ShardStore};
use crate::testkit::{FakeHasher, ScriptedSpawner};

const OID_A: &str = "1111111111111111111111111111111111111111";
const OID_B: &str = "2222222222222222222222222222222222222222";
const OID_C: &str = "3333333333333333333333333333333333333333";
const REF: &str = "refs/azlin/meta/issues/ab";

fn scripted() -> (GitRepo, Arc<ScriptedSpawner>) {
    let spawner = Arc::new(ScriptedSpawner::new());
    let dynamic: Arc<dyn Spawner> = spawner.clone();
    let repo = GitRepo::told("/work/repo", dynamic, Before::default()).with_fixed_time(1_700_000_000);
    (repo, spawner)
}

fn args_of(job: &CliJob) -> Vec<&str> {
    job.args.iter().map(String::as_str).collect()
}

fn has_run(args: &[&str], run: &[&str]) -> bool {
    args.windows(run.len()).any(|w| w == run)
}

// ---------------------------------------------------------------- names and scrubbing

#[test]
fn only_plain_refs_under_the_own_namespace_are_valid() {
    for good in [
        "refs/azlin/meta/issues/ab",
        "refs/azlin/meta/pulls/05",
        "refs/azlin/tmp/123-4",
        "refs/azlin/numbers",
        "refs/azlin/meta",
    ] {
        assert!(valid_ref(good), "{good}");
    }
    for bad in [
        "",
        "refs/azlin/",
        "refs/heads/main",
        "HEAD",
        "--upload-pack=x",
        "refs/azlin/a b",
        "refs/azlin/../x",
        "refs/azlin/x.lock",
        "refs/azlin//x",
        "refs/azlin/x/",
        "refs/azlin/.hidden",
        "refs/azlin/x\ny",
        "refs/azlin/a:b",
        "refs/azlin/a*b",
    ] {
        assert!(!valid_ref(bad), "{bad:?}");
    }
    assert!(!valid_ref(&format!("refs/azlin/{}", "a".repeat(300))));
    // The tracking copies of a remote's refs are read, never written or pushed.
    assert!(valid_read_ref("refs/azlin-remote/origin/meta/issues/ab"));
    assert!(valid_read_ref("refs/azlin/numbers"));
    assert!(!valid_ref("refs/azlin-remote/origin/meta/issues/ab"));
    assert!(!valid_read_ref("refs/heads/main"));
    assert!(!valid_read_ref("refs/azlin-remote/"));
    assert!(!valid_read_ref("refs/azlin-remote/../x"));
}

#[test]
fn a_remote_is_one_plain_word_and_an_oid_is_hex() {
    assert!(valid_remote("origin"));
    assert!(valid_remote("my-fork.2"));
    for bad in [
        "",
        "-oFoo",
        "a/b",
        "a:b",
        "../x",
        ".hidden",
        "a b",
        "https://x",
    ] {
        assert!(!valid_remote(bad), "{bad:?}");
    }
    assert!(valid_oid(OID_A));
    assert!(valid_oid(&"a".repeat(64)));
    for bad in ["", "abc", &"A".repeat(40), &"g".repeat(40), &"1".repeat(41)] {
        assert!(!valid_oid(bad), "{bad:?}");
    }
}

#[test]
fn a_password_in_a_url_never_reaches_a_message() {
    let said = "fatal: unable to access 'https://alice:s3cret@example.com/x.git/': The requested URL returned error: 403";
    let cut = strip_userinfo(said);
    assert!(!cut.contains("s3cret"), "{cut}");
    assert!(!cut.contains("alice"), "{cut}");
    assert!(cut.contains("https://example.com/x.git/"));
    assert_eq!(strip_userinfo("ssh://git@host/x"), "ssh://host/x");
    assert_eq!(strip_userinfo("nothing to cut: a@b"), "nothing to cut: a@b");
    assert_eq!(strip_userinfo("https://host/a@b"), "https://host/a@b");
}

#[test]
fn an_identity_has_no_angle_brackets_or_line_breaks() {
    let repo = GitRepo::told("/x", Arc::new(ScriptedSpawner::new()), Before::default())
        .with_identity("Eve <evil>\nHEAD", "a@b\n>");
    assert_eq!(repo.name, "Eve evilHEAD");
    assert_eq!(repo.email, "a@b");
    let blank = GitRepo::told("/x", Arc::new(ScriptedSpawner::new()), Before::default()).with_identity("\n", "<>");
    assert_eq!(
        (blank.name.as_str(), blank.email.as_str()),
        ("azlin", "azlin")
    );
}

// ---------------------------------------------------------------- what git prints

#[test]
fn a_tree_listing_keeps_the_blobs_and_nothing_else() {
    let text = format!(
        "100644 blob {OID_A}\t33.ab/33.cd.cbor\0160000 commit {OID_B}\tsub\0100644 blob {OID_C}\tname with space/x.cbor\0"
    );
    let files = parse_tree(text.as_bytes()).unwrap();
    assert_eq!(
        files,
        vec![
            FileEntry {
                path: String::from("33.ab/33.cd.cbor"),
                blob: String::from(OID_A)
            },
            FileEntry {
                path: String::from("name with space/x.cbor"),
                blob: String::from(OID_C)
            },
        ]
    );
    assert!(parse_tree(b"").unwrap().is_empty());
    assert!(parse_tree(b"no tab here\0").is_err());
    assert!(parse_tree(b"100644 blob nothex\tp\0").is_err());
}

#[test]
fn a_blob_answer_is_cut_by_its_sizes_not_by_its_line_breaks() {
    let asked = vec![String::from(OID_A), String::from(OID_B)];
    let mut out = Vec::new();
    out.extend_from_slice(format!("{OID_A} blob 5\n").as_bytes());
    out.extend_from_slice(b"a\nb\n\0");
    out.push(b'\n');
    out.extend_from_slice(format!("{OID_B} blob 0\n").as_bytes());
    out.push(b'\n');
    let blobs = parse_batch(&out, &asked).unwrap();
    assert_eq!(blobs, vec![b"a\nb\n\0".to_vec(), Vec::new()]);

    let missing = format!("{OID_A} missing\n");
    assert_eq!(
        parse_batch(missing.as_bytes(), &asked[..1]),
        Err(StoreError::Missing(format!("blob {OID_A}")))
    );
    let tree = format!("{OID_A} tree 3\nabc\n");
    assert!(matches!(
        parse_batch(tree.as_bytes(), &asked[..1]),
        Err(StoreError::Backend(_))
    ));
    // Cut short: the size promises more than there is.
    let torn = format!("{OID_A} blob 99\nabc\n");
    assert!(matches!(
        parse_batch(torn.as_bytes(), &asked[..1]),
        Err(StoreError::Backend(_))
    ));
    assert!(matches!(
        parse_batch(b"", &asked[..1]),
        Err(StoreError::Backend(_))
    ));
    // A size too big to add up is no panic either.
    let huge = format!("{OID_A} blob {}\n", usize::MAX);
    assert!(matches!(
        parse_batch(huge.as_bytes(), &asked[..1]),
        Err(StoreError::Backend(_))
    ));
}

#[test]
fn a_push_answer_names_the_refs_the_remote_would_not_take() {
    let said = format!(
        "To github.com:x/y.git\n*\t{REF}:{REF}\t[new reference]\n!\t{a}:{a}\t[rejected] (fetch first)\nDone\n",
        a = "refs/azlin/meta/issues/cd"
    );
    assert_eq!(
        parse_push(said.as_bytes()).unwrap(),
        vec![String::from("refs/azlin/meta/issues/cd")]
    );
    let hard = format!("To x\n!\t{REF}:{REF}\t[remote rejected] (protected ref)\nDone\n");
    match parse_push(hard.as_bytes()) {
        Err(StoreError::Backend(why)) => {
            assert!(why.contains("remote refused"), "{why}");
            assert!(why.contains("protected ref"), "{why}");
        }
        other => panic!("{other:?}"),
    }
    assert!(parse_push(b"To x\nDone\n").unwrap().is_empty());
}

// ---------------------------------------------------------------- the commands, scripted

#[test]
fn a_ref_is_read_with_rev_parse_and_a_missing_one_is_none() {
    let (repo, spawner) = scripted();
    spawner.push_output(0, &format!("{OID_A}\n"), "");
    spawner.push_output(1, "", "");
    spawner.push_output(128, "", "fatal: not a git repository\n");
    assert_eq!(repo.ref_tip(REF).unwrap(), Some(String::from(OID_A)));
    assert_eq!(repo.ref_tip(REF).unwrap(), None);
    match repo.ref_tip(REF) {
        Err(StoreError::Backend(why)) => assert!(why.contains("not a git repository"), "{why}"),
        other => panic!("{other:?}"),
    }
    let jobs = spawner.jobs();
    let first = args_of(&jobs[0]);
    assert_eq!(jobs[0].program, "git");
    assert_eq!(&first[..2], &["-C", "/work/repo"]);
    assert!(has_run(&first, &["gc.auto=0"]));
    assert!(has_run(
        &first,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "refs/azlin/meta/issues/ab^{commit}"
        ]
    ));
    assert!(jobs[0]
        .env
        .contains(&(String::from("GIT_TERMINAL_PROMPT"), String::from("0"))));
    assert!(jobs[0]
        .env
        .contains(&(String::from("LC_ALL"), String::from("C"))));
}

#[test]
fn nothing_odd_reaches_a_command_line() {
    let (mut repo, spawner) = scripted();
    let tip = String::from(OID_A);
    assert!(repo.ref_tip("refs/heads/main").is_err());
    assert!(repo.ref_tip("--upload-pack=x").is_err());
    assert!(repo.list_refs("refs/heads").is_err());
    assert!(repo.list(&String::from("--all")).is_err());
    assert!(repo.read_blobs(&[String::from("-p")]).is_err());
    assert!(repo.is_ancestor(&tip, &String::from("HEAD")).is_err());
    assert!(repo.set_ref("refs/tags/x", None, &tip).is_err());
    assert!(repo
        .set_ref(REF, Some(&String::from("main")), &tip)
        .is_err());
    assert!(repo
        .commit_add("refs/heads/x", None, &[], &[], "m")
        .is_err());
    assert!(repo
        .commit_add(REF, None, &[String::from("--x")], &[], "m")
        .is_err());
    let odd_path = vec![(String::from("../escape"), Vec::new())];
    assert!(repo.commit_add(REF, None, &[], &odd_path, "m").is_err());
    let newline = vec![(String::from("a\nb"), Vec::new())];
    assert!(repo.commit_add(REF, None, &[], &newline, "m").is_err());
    assert!(repo.fetch("-oProxyCommand=x").is_err());
    assert!(repo.fetch("https://example.com/x").is_err());
    assert!(repo.push("a/b", &[String::from(REF)]).is_err());
    assert!(repo
        .push("origin", &[String::from("refs/heads/main")])
        .is_err());
    assert!(spawner.jobs().is_empty(), "no process was started");
}

#[test]
fn a_listing_of_refs_asks_for_the_prefix_without_its_slash() {
    let (repo, spawner) = scripted();
    spawner.push_output(
        0,
        &format!("{OID_B} refs/azlin/meta/pulls/01\n{OID_A} refs/azlin/meta/issues/ab\n"),
        "",
    );
    let refs = repo.list_refs("refs/azlin/meta/").unwrap();
    assert_eq!(
        refs,
        vec![
            (
                String::from("refs/azlin/meta/issues/ab"),
                String::from(OID_A)
            ),
            (
                String::from("refs/azlin/meta/pulls/01"),
                String::from(OID_B)
            ),
        ],
        "sorted by name"
    );
    let jobs = spawner.jobs();
    let args = args_of(&jobs[0]);
    assert_eq!(args.last(), Some(&"refs/azlin/meta"));
    assert!(has_run(&args, &["for-each-ref"]));

    // The whole namespace is a prefix too; a prefix outside it is not.
    spawner.push_output(0, "", "");
    assert!(repo.list_refs("refs/azlin/").unwrap().is_empty());
    assert_eq!(args_of(&spawner.jobs()[1]).last(), Some(&"refs/azlin"));
    assert!(repo.list_refs("refs/").is_err());
    assert!(repo.list_refs("refs/azlin/../heads").is_err());
}

#[test]
fn a_commit_the_repository_lacks_is_missing_not_broken() {
    let (repo, spawner) = scripted();
    spawner.push_output(128, "", "fatal: Not a valid object name\n");
    spawner.push_output(1, "", "");
    assert_eq!(
        repo.list(&String::from(OID_A)),
        Err(StoreError::Missing(format!("commit {OID_A}")))
    );
    spawner.push_output(128, "", "fatal: Not a valid commit name\n");
    spawner.push_output(1, "", "");
    assert_eq!(
        repo.is_ancestor(&String::from(OID_A), &String::from(OID_B)),
        Err(StoreError::Missing(format!("commit {OID_A}")))
    );
    spawner.push_output(1, "", "");
    assert_eq!(
        repo.is_ancestor(&String::from(OID_A), &String::from(OID_B)),
        Ok(false)
    );
    let jobs = spawner.jobs();
    assert!(has_run(
        &args_of(&jobs[1]),
        &["cat-file", "-e", &format!("{OID_A}^{{commit}}")]
    ));
}

#[test]
fn blobs_are_asked_for_on_stdin_and_the_ask_is_halved_when_the_answer_is_too_big() {
    let (repo, spawner) = scripted();
    let ids = vec![String::from(OID_A), String::from(OID_B)];
    // First try: too much came. Then one blob each.
    spawner.push(Ok(CliOutput::silent(End::TooMuch)));
    spawner.push_output(0, &format!("{OID_A} blob 1\nx\n"), "");
    spawner.push_output(0, &format!("{OID_B} blob 2\nyz\n"), "");
    let blobs = repo.read_blobs(&ids).unwrap();
    assert_eq!(blobs, vec![b"x".to_vec(), b"yz".to_vec()]);
    let jobs = spawner.jobs();
    assert_eq!(jobs.len(), 3);
    assert_eq!(
        String::from_utf8_lossy(&jobs[0].stdin),
        format!("{OID_A}\n{OID_B}\n")
    );
    assert_eq!(
        String::from_utf8_lossy(&jobs[1].stdin),
        format!("{OID_A}\n")
    );
    assert_eq!(
        String::from_utf8_lossy(&jobs[2].stdin),
        format!("{OID_B}\n")
    );

    // One blob that is too big alone is an error, not a loop.
    let (repo, spawner) = scripted();
    spawner.push(Ok(CliOutput::silent(End::TooMuch)));
    assert!(matches!(
        repo.read_blobs(&ids[..1]),
        Err(StoreError::Backend(_))
    ));
    assert_eq!(spawner.jobs().len(), 1);
    assert_eq!(repo.read_blobs(&[]).unwrap(), Vec::<Vec<u8>>::new());
}

#[test]
fn a_commit_is_one_fast_import_a_compare_and_swap_and_the_private_ref_going() {
    let (mut repo, spawner) = scripted();
    spawner.push_output(0, "", "");
    spawner.push_output(0, &format!("{OID_C}\n"), "");
    spawner.push_output(0, "", "");
    spawner.push_output(0, "", "");
    let add = vec![(String::from("33.ab/33.cd.cbor"), b"abcd".to_vec())];
    let made = repo
        .commit_add(
            REF,
            Some(&String::from(OID_A)),
            &[String::from(OID_B), String::from(OID_A)],
            &add,
            "first",
        )
        .unwrap();
    assert_eq!(made, OID_C);
    let jobs = spawner.jobs();
    assert_eq!(jobs.len(), 4);
    let tmp = format!("refs/azlin/tmp/{}-1", std::process::id());
    let expected = format!(
        "commit {tmp}\ncommitter azlin <noreply@azlin.invalid> 1700000000 +0000\ndata 6\nfirst\nfrom {OID_A}\nmerge {OID_B}\nM 100644 inline 33.ab/33.cd.cbor\ndata 4\nabcd\ndone\n"
    );
    assert_eq!(String::from_utf8_lossy(&jobs[0].stdin), expected);
    assert!(has_run(
        &args_of(&jobs[0]),
        &["fast-import", "--quiet", "--done", "--force"]
    ));
    assert!(has_run(&args_of(&jobs[1]), &["rev-parse", "--verify"]));
    assert!(has_run(
        &args_of(&jobs[2]),
        &["update-ref", REF, OID_C, OID_A]
    ));
    assert!(has_run(&args_of(&jobs[3]), &["update-ref", "-d", &tmp]));
}

#[test]
fn a_commit_that_makes_a_new_ref_expects_it_to_be_absent() {
    let (mut repo, spawner) = scripted();
    for _ in 0..4 {
        spawner.push_output(0, &format!("{OID_C}\n"), "");
    }
    repo.commit_add(REF, None, &[], &[], "m").unwrap();
    let jobs = spawner.jobs();
    let stream = String::from_utf8_lossy(&jobs[0].stdin).into_owned();
    assert!(!stream.contains("\nfrom "), "{stream}");
    assert!(!stream.contains("deleteall"), "{stream}");
    let zero = "0".repeat(40);
    assert!(has_run(
        &args_of(&jobs[2]),
        &["update-ref", REF, OID_C, &zero]
    ));
}

#[test]
fn a_new_ref_with_parents_starts_from_an_empty_tree() {
    let (mut repo, spawner) = scripted();
    for _ in 0..4 {
        spawner.push_output(0, &format!("{OID_C}\n"), "");
    }
    repo.commit_add(
        REF,
        None,
        &[String::from(OID_A), String::from(OID_B)],
        &[],
        "m",
    )
    .unwrap();
    let jobs = spawner.jobs();
    let stream = String::from_utf8_lossy(&jobs[0].stdin).into_owned();
    assert!(
        stream.contains(&format!("from {OID_A}\nmerge {OID_B}\ndeleteall\n")),
        "{stream}"
    );
}

#[test]
fn a_ref_that_moved_is_moved_and_a_failing_git_is_not() {
    // Moved: update-ref refused, and the ref is somewhere else now.
    let (mut repo, spawner) = scripted();
    spawner.push_output(0, "", "");
    spawner.push_output(0, &format!("{OID_C}\n"), "");
    spawner.push_output(128, "", "fatal: cannot lock ref: is at B but expected A\n");
    spawner.push_output(0, &format!("{OID_B}\n"), "");
    spawner.push_output(0, "", "");
    assert_eq!(
        repo.commit_add(REF, Some(&String::from(OID_A)), &[], &[], "m"),
        Err(StoreError::Moved)
    );
    let jobs = spawner.jobs();
    assert!(
        has_run(&args_of(&jobs[4]), &["update-ref", "-d"]),
        "the private ref goes even then"
    );

    // Not moved: the ref is where it was, the commit is there: git itself failed.
    let (mut repo, spawner) = scripted();
    spawner.push_output(0, "", "");
    spawner.push_output(0, &format!("{OID_C}\n"), "");
    spawner.push_output(
        128,
        "",
        "fatal: Unable to create '.git/refs/azlin/x.lock': Permission denied\n",
    );
    spawner.push_output(0, &format!("{OID_A}\n"), "");
    spawner.push_output(0, "", "");
    spawner.push_output(0, "", "");
    match repo.commit_add(REF, Some(&String::from(OID_A)), &[], &[], "m") {
        Err(StoreError::Backend(why)) => assert!(why.contains("Permission denied"), "{why}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_parent_the_repository_lacks_is_missing() {
    let (mut repo, spawner) = scripted();
    spawner.push_output(128, "", "fatal: Not a valid commit\n");
    spawner.push_output(1, "", "");
    assert_eq!(
        repo.commit_add(REF, Some(&String::from(OID_A)), &[], &[], "m"),
        Err(StoreError::Missing(format!("commit {OID_A}")))
    );
}

#[test]
fn a_ref_is_set_with_the_old_value_and_a_missing_commit_says_so() {
    let (mut repo, spawner) = scripted();
    spawner.push_output(0, "", "");
    repo.set_ref(REF, Some(&String::from(OID_A)), &String::from(OID_B))
        .unwrap();
    let jobs = spawner.jobs();
    assert!(has_run(
        &args_of(&jobs[0]),
        &["update-ref", REF, OID_B, OID_A]
    ));

    spawner.push_output(
        128,
        "",
        "fatal: trying to write ref with nonexistent object\n",
    );
    spawner.push_output(1, "", "");
    spawner.push_output(1, "", "");
    assert_eq!(
        repo.set_ref(REF, None, &String::from(OID_B)),
        Err(StoreError::Missing(format!("commit {OID_B}")))
    );
}

#[test]
fn a_fetch_names_the_tips_as_local_shard_refs_and_asks_only_for_those_that_moved() {
    let (mut repo, spawner) = scripted();
    let theirs = |refs: &[(&str, &str)]| refs.iter().map(|(o, n)| format!("{o}\trefs/azlin/{n}\n")).collect::<String>();
    spawner.push_output(
        0,
        &theirs(&[
            (OID_A, "files/00"),
            (OID_B, "files/01"),
            (OID_C, "files/index"),
            (OID_A, "meta/issues/ab"),
            (OID_B, "meta/pulls/00"),
            (OID_C, "bad..name"),
        ]),
        "",
    );
    spawner.push_output(
        0,
        &format!("{OID_A} refs/azlin-remote/origin/files/00\n{OID_A} refs/azlin-remote/origin/meta/issues/ab\n"),
        "",
    );
    spawner.push_output(0, "", "");
    // The blocks do not come: the list that names them is not asked for either.
    spawner.push_output(128, "", "fatal: the remote end hung up\n");
    spawner.push_output(
        0,
        &format!("{OID_A} refs/azlin-remote/origin/meta/issues/ab\n{OID_B} refs/azlin-remote/origin/meta/pulls/00\n"),
        "",
    );
    let tips = repo.fetch("origin").unwrap();
    assert_eq!(
        tips,
        vec![
            (String::from("refs/azlin/meta/issues/ab"), String::from(OID_A)),
            (String::from("refs/azlin/meta/pulls/00"), String::from(OID_B)),
        ]
    );
    assert!(matches!(repo.shortfall(), Some(StoreError::Backend(_))), "the files that are missing are said");
    let jobs = spawner.jobs();
    assert!(has_run(&args_of(&jobs[0]), &["ls-remote", "origin", "refs/azlin/*"]));
    assert_eq!(args_of(&jobs[1]).last(), Some(&"refs/azlin-remote/origin"));
    let args = args_of(&jobs[2]);
    assert!(has_run(&args, &["fetch", "--quiet", "--no-tags"]));
    assert!(has_run(&args, &["origin", "+refs/azlin/meta/pulls/00:refs/azlin-remote/origin/meta/pulls/00"]));
    assert_eq!(args.last(), Some(&"+refs/azlin/meta/pulls/00:refs/azlin-remote/origin/meta/pulls/00"));
    assert_eq!(jobs[2].timeout, Duration::from_secs(NETWORK_TIMEOUT_SECS));
    assert_eq!(args_of(&jobs[3]).last(), Some(&"+refs/azlin/files/01:refs/azlin-remote/origin/files/01"));
    assert_eq!(jobs[3].timeout, Duration::from_secs(FILES_TIMEOUT_SECS));
    assert_eq!(jobs.len(), 5, "the index was not fetched without its blocks");
}

#[test]
fn a_push_sends_the_issues_first_and_the_list_of_the_files_last() {
    let (mut repo, spawner) = scripted();
    for _ in 0..3 {
        spawner.push_output(0, "To x\nDone\n", "");
    }
    let refs = ["refs/azlin/files/00", "refs/azlin/files/index", "refs/azlin/sources/gitlab.com/group+sub/x"].map(String::from);
    assert!(repo.push("origin", &refs).unwrap().is_empty());
    let last: Vec<String> = spawner.jobs().iter().filter_map(|j| j.args.last().cloned()).collect();
    assert_eq!(last, [&refs[2], &refs[0], &refs[1]].map(|r| format!("{r}:{r}")));
}

#[test]
fn a_push_hands_over_ref_pairs_without_hooks_and_reports_the_refused() {
    let (mut repo, spawner) = scripted();
    let a = String::from(REF);
    let b = String::from("refs/azlin/meta/issues/cd");
    spawner.push_output(
        1,
        &format!("To x\n!\t{b}:{b}\t[rejected] (fetch first)\nDone\n"),
        "error: failed to push some refs\n",
    );
    let refused = repo.push("origin", &[a.clone(), b.clone()]).unwrap();
    assert_eq!(refused, vec![b.clone()]);
    let jobs = spawner.jobs();
    let args = args_of(&jobs[0]);
    assert!(has_run(
        &args,
        &[
            "push",
            "--porcelain",
            "--no-verify",
            "--no-recurse-submodules",
            "origin"
        ]
    ));
    assert!(args.contains(&format!("{a}:{a}").as_str()));
    assert!(args.contains(&format!("{b}:{b}").as_str()));

    // Nothing printed and a failing exit: the push could not be tried.
    spawner.push_output(
        128,
        "",
        "fatal: unable to access 'https://bob:hunter2@example.com/r.git/': Could not resolve host\n",
    );
    match repo.push("origin", &[a]) {
        Err(StoreError::Backend(why)) => {
            assert!(why.contains("Could not resolve host"), "{why}");
            assert!(!why.contains("hunter2"), "{why}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_long_push_is_split_into_commands_of_a_limited_size() {
    let (mut repo, spawner) = scripted();
    let refs: Vec<String> = (0..PUSH_CHUNK * 2 + 1)
        .map(|i| format!("refs/azlin/meta/issues/{i:02x}"))
        .collect();
    for _ in 0..3 {
        spawner.push_output(0, "To x\nDone\n", "");
    }
    assert!(repo.push("origin", &refs).unwrap().is_empty());
    let jobs = spawner.jobs();
    assert_eq!(jobs.len(), 3);
    assert!(jobs.iter().all(|j| j.args.len() < PUSH_CHUNK + 20));
}

#[test]
fn a_missing_git_and_a_slow_git_are_said_plainly() {
    let (repo, spawner) = scripted();
    spawner.push(Err(SpawnError::NotFound));
    match repo.ref_tip(REF) {
        Err(StoreError::Backend(why)) => assert!(why.contains("not installed"), "{why}"),
        other => panic!("{other:?}"),
    }
    spawner.push(Ok(CliOutput::silent(End::OverTime(Duration::from_secs(1)))));
    match repo.ref_tip(REF) {
        Err(StoreError::Backend(why)) => assert!(why.contains("too long"), "{why}"),
        other => panic!("{other:?}"),
    }
    spawner.push(Ok(CliOutput::silent(End::TooMuch)));
    assert!(matches!(repo.ref_tip(REF), Err(StoreError::Backend(_))));
    spawner.push_output(0, "not an oid\n", "");
    assert!(matches!(repo.ref_tip(REF), Err(StoreError::Backend(_))));
}

// ---------------------------------------------------------------- the real git

fn real() -> Arc<dyn Spawner> {
    Arc::new(ProcessSpawner::default())
}

/// `git <args>` in `dir`, for the set-up of a test; `None` when git is not installed.
fn git(dir: &std::path::Path, args: &[&str]) -> Option<CliOutput> {
    let mut all = vec![String::from("-C"), dir.display().to_string()];
    all.extend(args.iter().map(|a| (*a).to_string()));
    let job = CliJob {
        program: String::from("git"),
        args: all,
        ours: GIT_OURS,
        env: Vec::new(),
        stdin: Vec::new(),
        timeout: Duration::from_secs(30),
        max_stdout: MAX_SMALL_STDOUT,
        max_stderr: MAX_STDERR,
    };
    let done = ProcessSpawner::default().run(&job);
    if let Err(why) = &done {
        leave_out(Needs::Git, &format!("{why:?}"));
    }
    done.ok()
}

fn bare(name: &str) -> Option<(Room, GitRepo)> {
    let dir = Room::new(name);
    let init = git(&dir, &["init", "--quiet", "--bare"])?;
    assert_eq!(
        init.end,
        End::Code(0),
        "{:?}",
        String::from_utf8_lossy(&init.stderr)
    );
    let repo = GitRepo::open(&dir.display().to_string(), real()).expect("the new repository").with_fixed_time(1_700_000_000);
    Some((dir, repo))
}

#[test]
fn real_git_writes_reads_swaps_and_cleans_up() {
    let Some((_dir, mut repo)) = bare("write") else {
        return;
    };
    assert_eq!(repo.ref_tip(REF).unwrap(), None);
    assert!(repo.list_refs("refs/azlin/meta/").unwrap().is_empty());

    let binary = vec![0u8, 1, 2, b'\n', 255, b'\n'];
    let first_files = vec![
        (String::from("33.ab/33.cd.cbor"), binary.clone()),
        (String::from("33.ab/33.ef.cbor"), b"x".to_vec()),
    ];
    let c1 = repo
        .commit_add(REF, None, &[], &first_files, "first")
        .unwrap();
    assert_eq!(repo.ref_tip(REF).unwrap(), Some(c1.clone()));
    let listed = repo.list(&c1).unwrap();
    let paths: Vec<&str> = listed.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, vec!["33.ab/33.cd.cbor", "33.ab/33.ef.cbor"]);
    let blobs: Vec<String> = listed.iter().map(|f| f.blob.clone()).collect();
    assert_eq!(
        repo.read_blobs(&blobs).unwrap(),
        vec![binary.clone(), b"x".to_vec()]
    );

    // The second commit keeps the old files and adds one; the old commit is unchanged.
    let more = vec![(String::from("33.ab/33.99.cbor"), b"z".to_vec())];
    let c2 = repo
        .commit_add(REF, Some(&c1), &[], &more, "second")
        .unwrap();
    assert_eq!(repo.list(&c2).unwrap().len(), 3);
    assert_eq!(repo.list(&c1).unwrap().len(), 2);
    assert!(repo.is_ancestor(&c1, &c2).unwrap());
    assert!(!repo.is_ancestor(&c2, &c1).unwrap());

    // Compare and swap: a stale expectation and a "create" over an existing ref are Moved.
    assert_eq!(
        repo.commit_add(REF, Some(&c1), &[], &more, "stale"),
        Err(StoreError::Moved)
    );
    assert_eq!(
        repo.commit_add(REF, None, &[], &more, "again"),
        Err(StoreError::Moved)
    );
    assert_eq!(repo.ref_tip(REF).unwrap(), Some(c2.clone()));

    // set_ref: create, then refuse a second create, and a commit that is not there.
    let other = "refs/azlin/meta/issues/cd";
    repo.set_ref(other, None, &c2).unwrap();
    assert_eq!(repo.set_ref(other, None, &c2), Err(StoreError::Moved));
    assert_eq!(
        repo.set_ref("refs/azlin/meta/issues/ef", None, &"7".repeat(40)),
        Err(StoreError::Missing(format!("commit {}", "7".repeat(40))))
    );
    assert_eq!(
        repo.list_refs("refs/azlin/meta/")
            .unwrap()
            .iter()
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>(),
        vec![REF, other]
    );

    // A merge commit has both parents and the union of both trees is built by the caller.
    let side = repo
        .commit_add(
            "refs/azlin/meta/issues/ee",
            None,
            &[],
            &[(String::from("33.ab/33.77.cbor"), b"s".to_vec())],
            "side",
        )
        .unwrap();
    let merged = repo
        .commit_add(
            REF,
            Some(&c2),
            std::slice::from_ref(&side),
            &[(String::from("33.ab/33.77.cbor"), b"s".to_vec())],
            "merge",
        )
        .unwrap();
    assert!(repo.is_ancestor(&c2, &merged).unwrap());
    assert!(repo.is_ancestor(&side, &merged).unwrap());
    assert_eq!(repo.list(&merged).unwrap().len(), 4);

    // The private refs of the writes are gone.
    assert!(repo.list_refs("refs/azlin/tmp").unwrap().is_empty());

    // A commit that is not there.
    assert_eq!(
        repo.list(&"7".repeat(40)),
        Err(StoreError::Missing(format!("commit {}", "7".repeat(40))))
    );
    assert!(matches!(
        repo.read_blobs(&["7".repeat(40)]),
        Err(StoreError::Missing(_))
    ));
}

#[test]
fn real_git_makes_the_same_commit_from_the_same_input_on_two_machines() {
    let (Some((_a, mut one)), Some((_b, mut two))) = (bare("det-a"), bare("det-b")) else {
        return;
    };
    let files = vec![(String::from("33.ab/33.cd.cbor"), b"abcd".to_vec())];
    let a = one.commit_add(REF, None, &[], &files, "same").unwrap();
    let b = two.commit_add(REF, None, &[], &files, "same").unwrap();
    assert_eq!(a, b);
}

/// The folder of the copy can lie in a shared drive, and its settings can name programs.
#[cfg(unix)]
#[test]
fn a_repository_whose_settings_name_a_program_is_not_opened() {
    use azlin_foreign_folder::hostile;
    let bed = hostile::Bed::new();
    for act in hostile::repositories(&bed) {
        act.set();
        if let Ok(repo) = GitRepo::open(&act.folder.display().to_string(), real()) {
            let _ = repo.list_refs("refs/heads/");
            if let Ok(Some(tip)) = repo.ref_tip("refs/heads/main") {
                let _ = repo.list(&tip);
            }
        }
        assert!(!act.started(), "{}", act.name);
    }
}

#[test]
fn real_git_without_the_program_says_so() {
    let repo = GitRepo::told("/nowhere", real(), Before::default()).with_program("azlin-no-such-git-program");
    match repo.ref_tip(REF) {
        Err(StoreError::Backend(why)) => assert!(why.contains("not installed"), "{why}"),
        other => panic!("{other:?}"),
    }
}

fn issue_pack(text: &str) -> Sealed {
    seal(
        Pack {
            kind: EntityKind::Issue,
            entity: None,
            author: String::from("alice"),
            lamport: 1000,
            parents: Vec::new(),
            ops: vec![Op::Create {
                title: text.to_string(),
                body: String::new(),
                number: None,
                nonce: text.as_bytes().to_vec(),
                pull: None,
            }],
            source: None,
        },
        &FakeHasher::new(),
        None,
    )
    .expect("a pack")
}

fn comment_pack(entity: &Sealed, lamport: u64, author: &str, text: &str) -> Sealed {
    seal(
        Pack {
            kind: EntityKind::Issue,
            entity: Some(entity.id.clone()),
            author: author.to_string(),
            lamport,
            parents: vec![entity.id.clone()],
            ops: vec![Op::Comment {
                body: text.to_string(),
                reply_to: None,
            }],
            source: None,
        },
        &FakeHasher::new(),
        None,
    )
    .expect("a pack")
}

fn comment_texts(store: &ShardStore<GitRepo>, entity: &Sealed) -> Vec<String> {
    let loaded = store
        .load(&FakeHasher::new(), &[ShardKind::Issues])
        .expect("a load");
    assert!(loaded.skipped.is_empty(), "{:?}", loaded.skipped);
    let e = fold(&loaded.set, &entity.id).expect("the entity");
    assert!(e.problems.is_empty(), "{:?}", e.problems);
    let mut texts: Vec<String> = e.comments.iter().map(|c| c.body.clone()).collect();
    texts.sort();
    texts
}

#[test]
fn real_git_two_clones_meet_in_a_bare_remote_and_a_race_ends_in_a_merge() {
    let remote = Room::new("remote");
    if git(&remote, &["init", "--quiet", "--bare"]).is_none() {
        return;
    }
    let Some((dir_a, repo_a)) = bare("clone-a") else {
        return;
    };
    let Some((dir_b, repo_b)) = bare("clone-b") else {
        return;
    };
    for dir in [&dir_a, &dir_b] {
        let added = git(
            dir,
            &["remote", "add", "origin", &remote.display().to_string()],
        );
        assert_eq!(added.map(|o| o.end), Some(End::Code(0)));
    }
    let mut a = ShardStore::new(repo_a);
    let mut b = ShardStore::new(repo_b);

    // A writes an issue and one comment, and pushes.
    let issue = issue_pack("The first issue");
    let c1 = comment_pack(&issue, 2000, "alice", "one");
    a.append(&[issue.clone(), c1]).unwrap();
    let first = a.sync("origin").unwrap();
    assert!(first.pushed >= 1, "{first:?}");

    // B has nothing and gets it.
    let got = b.sync("origin").unwrap();
    assert!(got.files_in >= 2, "{got:?}");
    assert_eq!(comment_texts(&b, &issue), vec!["one"]);

    // Both write at the same time into the same shard; A is first to the remote.
    let ca = comment_pack(&issue, 3000, "alice", "from a");
    let cb = comment_pack(&issue, 3000, "bob", "from b");
    a.append(&[ca]).unwrap();
    b.append(&[cb]).unwrap();
    a.sync("origin").unwrap();
    let raced = b.sync("origin").unwrap();
    assert!(raced.merged >= 1, "B met A's tip and merged: {raced:?}");
    a.sync("origin").unwrap();

    let expected = vec!["from a", "from b", "one"];
    assert_eq!(comment_texts(&a, &issue), expected);
    assert_eq!(comment_texts(&b, &issue), expected);

    // Syncing again changes nothing.
    let again = a.sync("origin").unwrap();
    assert_eq!(
        (again.merged, again.fast_forwarded, again.files_in),
        (0, 0, 0)
    );
    assert_eq!(
        a.repo
            .ref_tip(&ShardKind::Issues.ref_name(crate::ops::shard_of(&issue.id)))
            .unwrap(),
        b.repo
            .ref_tip(&ShardKind::Issues.ref_name(crate::ops::shard_of(&issue.id)))
            .unwrap()
    );
}

#[test]
fn real_git_push_to_a_missing_remote_is_an_error_with_git_s_words() {
    let Some((_dir, mut repo)) = bare("no-remote") else {
        return;
    };
    let c = repo.commit_add(REF, None, &[], &[], "x").unwrap();
    assert!(!c.is_empty());
    match repo.push("origin", &[String::from(REF)]) {
        Err(StoreError::Backend(why)) => assert!(!why.is_empty()),
        other => panic!("{other:?}"),
    }
    assert!(matches!(repo.fetch("origin"), Err(StoreError::Backend(_))));
}
