//! The rules every write shares: a text over the cap is refused and never cut, names and ids that
//! go in a path are checked, an empty edit is refused.

use super::*;

fn long(n: usize) -> String {
    "x".repeat(n)
}

fn limit(result: Result<(), ForgeError>) -> String {
    match result {
        Err(ForgeError::Limit(why)) => why,
        other => panic!("expected a limit, got {other:?}"),
    }
}

#[test]
fn a_title_is_required_and_capped_never_cut() {
    assert!(check_text("the title", "A title", MAX_WRITE_TITLE, true).is_ok());
    assert!(limit(check_text("the title", "   ", MAX_WRITE_TITLE, true)).contains("empty"));
    assert!(check_text("the text", "", MAX_WRITE_BODY, false).is_ok());
    let why = limit(check_text("the title", &long(MAX_WRITE_TITLE + 1), MAX_WRITE_TITLE, true));
    assert!(why.contains("256"), "{why}");
    assert!(check_text("the title", &long(MAX_WRITE_TITLE), MAX_WRITE_TITLE, true).is_ok());
}

#[test]
fn the_cap_counts_characters_not_bytes() {
    let wide = "\u{00e4}".repeat(MAX_WRITE_TITLE);
    assert!(check_text("the title", &wide, MAX_WRITE_TITLE, true).is_ok());
}

#[test]
fn names_are_checked_for_count_length_and_control_characters() {
    let ok = vec![String::from("bug"), String::from("good first issue")];
    assert!(check_names("labels", &ok, MAX_NAME_LEN).is_ok());
    let many: Vec<String> = (0..=MAX_NAMES).map(|n| format!("l{n}")).collect();
    assert!(limit(check_names("labels", &many, MAX_NAME_LEN)).contains("100"));
    assert!(check_names("labels", &[String::new()], MAX_NAME_LEN).is_err());
    assert!(check_names("labels", &[String::from("a\nb")], MAX_NAME_LEN).is_err());
    assert!(check_names("labels", &[long(MAX_NAME_LEN + 1)], MAX_NAME_LEN).is_err());
}

#[test]
fn an_id_in_a_path_is_digits_only() {
    assert!(check_numeric_id("the run id", "123456789").is_ok());
    assert!(check_numeric_id("the run id", "").is_err());
    assert!(check_numeric_id("the run id", "12/../3").is_err());
    assert!(check_numeric_id("the run id", "12a").is_err());
    assert!(check_numeric_id("the run id", &long(21)).is_err());
}

#[test]
fn a_branch_in_a_path_cannot_climb_or_hold_a_space() {
    assert!(check_branch("feature/login-page").is_ok());
    for bad in ["", "a..b", "/a", "a/", "a b", "a\nb", &long(MAX_NAME_LEN + 1)] {
        assert!(check_branch(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_commit_id_is_hex_of_a_sane_length() {
    assert!(check_sha("a1b2c3d").is_ok());
    assert!(check_sha(&"f".repeat(40)).is_ok());
    assert!(check_sha("a1b2c3").is_err());
    assert!(check_sha("zzzzzzz").is_err());
    assert!(check_sha(&"f".repeat(65)).is_err());
}

#[test]
fn a_new_issue_needs_a_title_and_keeps_its_names_in_bounds() {
    let mut issue = NewIssue {
        title: String::from("Crash on start"),
        ..NewIssue::default()
    };
    assert!(issue.validate().is_ok());
    issue.body = long(MAX_WRITE_BODY + 1);
    assert!(issue.validate().is_err());
    issue.body.clear();
    issue.labels = vec![String::new()];
    assert!(issue.validate().is_err());
    issue.labels.clear();
    issue.title.clear();
    assert!(issue.validate().is_err());
}

#[test]
fn a_new_change_names_two_different_branches() {
    let change = NewChange {
        title: String::from("Add login"),
        head: String::from("login"),
        base: String::from("main"),
        ..NewChange::default()
    };
    assert!(change.validate().is_ok());
    let fork = NewChange {
        head: String::from("someone:login"),
        ..change.clone()
    };
    assert!(fork.validate().is_ok());
    let same = NewChange {
        head: String::from("main"),
        ..change.clone()
    };
    assert!(same.validate().is_err());
    let climbing = NewChange {
        head: String::from("a/../b"),
        ..change
    };
    assert!(climbing.validate().is_err());
}

#[test]
fn an_empty_edit_is_refused_and_a_milestone_removal_is_an_edit() {
    assert!(ItemEdit::default().validate().is_err());
    let removal = ItemEdit {
        milestone: Some(None),
        ..ItemEdit::default()
    };
    assert!(!removal.is_empty());
    assert!(removal.validate().is_ok());
    let long_title = ItemEdit {
        title: Some(long(MAX_WRITE_TITLE + 1)),
        ..ItemEdit::default()
    };
    assert!(long_title.validate().is_err());
}

fn comment_on_code(path: &str, line: u32, start: Option<u32>) -> ReviewComment {
    ReviewComment {
        path: path.to_string(),
        line,
        start_line: start,
        side: Side::New,
        body: String::from("Why not a slice here?"),
    }
}

#[test]
fn a_review_that_says_nothing_is_refused_but_an_approval_may_be_bare() {
    let bare = |verdict| NewReview {
        verdict,
        body: String::new(),
        commit_sha: None,
        comments: Vec::new(),
    };
    assert!(bare(ReviewState::Approved).validate().is_ok());
    assert!(bare(ReviewState::Commented).validate().is_err());
    assert!(bare(ReviewState::ChangesRequested).validate().is_err());
    assert!(bare(ReviewState::Dismissed).validate().is_err());
    assert!(bare(ReviewState::Pending).validate().is_err());
}

#[test]
fn comments_on_code_need_a_file_and_a_line_and_a_sane_range() {
    let review = |comments| NewReview {
        verdict: ReviewState::Commented,
        body: String::new(),
        commit_sha: None,
        comments,
    };
    assert!(review(vec![comment_on_code("src/lib.rs", 10, None)]).validate().is_ok());
    assert!(review(vec![comment_on_code("src/lib.rs", 10, Some(8))]).validate().is_ok());
    assert!(review(vec![comment_on_code("", 10, None)]).validate().is_err());
    assert!(review(vec![comment_on_code("src/lib.rs", 0, None)]).validate().is_err());
    assert!(review(vec![comment_on_code("src/lib.rs", 10, Some(11))]).validate().is_err());
    assert!(review(vec![comment_on_code("src/lib.rs", 10, Some(0))]).validate().is_err());
    let too_many: Vec<ReviewComment> = (0..=MAX_REVIEW_COMMENTS)
        .map(|n| comment_on_code("a.rs", u32::try_from(n + 1).unwrap_or(1), None))
        .collect();
    assert!(review(too_many).validate().is_err());
    let bad_sha = NewReview {
        commit_sha: Some(String::from("nothex!")),
        ..review(vec![comment_on_code("a.rs", 1, None)])
    };
    assert!(bad_sha.validate().is_err());
}

#[test]
fn a_merge_request_checks_its_texts_and_the_expected_head() {
    assert!(MergeRequest::default().validate().is_ok());
    let long_title = MergeRequest {
        title: Some(long(MAX_WRITE_TITLE + 1)),
        ..MergeRequest::default()
    };
    assert!(long_title.validate().is_err());
    let bad_head = MergeRequest {
        expected_head: Some(String::from("main")),
        ..MergeRequest::default()
    };
    assert!(bad_head.validate().is_err());
}

#[test]
fn a_request_with_a_body_carries_the_json_and_a_bare_one_none() {
    let with = json_request(ApiMethod::Post, "repos/o/n/issues", &serde_json::json!({"title": "t"})).expect("request");
    assert_eq!(with.method, ApiMethod::Post);
    assert_eq!(with.body.as_deref(), Some(br#"{"title":"t"}"#.as_slice()));
    let bare = bare_request(ApiMethod::Delete, "repos/o/n/git/refs/heads/x");
    assert_eq!((bare.method, bare.body), (ApiMethod::Delete, None));
}
