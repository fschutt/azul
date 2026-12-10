use std::sync::Arc;

use azul_forge::{
    github::GithubProvider,
    http::Session,
    model::{Approvals, BranchEnd},
    standin::StandIn,
    time::parse_iso8601_ms,
    transport::ApiRoot,
};

use super::*;
use crate::l10n::in_english;

fn now() -> i64 {
    parse_iso8601_ms("2026-12-09T12:00:00Z").unwrap_or(0)
}

fn provider() -> GithubProvider {
    let standin = Arc::new(StandIn::payments_api(now()));
    GithubProvider::new(Session::new(Box::new(standin), ApiRoot::github_com()), "github.com")
}

fn ask(kind: ItemKind, number: u64) -> PageRequest {
    PageRequest {
        repo: RepoPath::new("acme", "payments-api"),
        kind,
        number,
        tab: PrTab::Conversation,
        file: None,
        viewed: Vec::new(),
        source: Source::Public { host: String::from("github.com"), quota: None },
        now_ms: now(),
    }
}

fn user(login: &str) -> Option<User> {
    Some(User { login: login.to_string(), ..User::default() })
}

fn review(by: &str, state: ReviewState, at: Option<i64>) -> Review {
    Review { id: format!("{by}-{at:?}"), author: user(by), state, submitted_at: at, ..Review::default() }
}

fn comment(id: &str, at: i64) -> Comment {
    Comment { id: id.to_string(), created_at: at, updated_at: at, ..Comment::default() }
}

fn check(name: &str, state: CheckState) -> Check {
    Check { name: name.to_string(), state, ..Check::default() }
}

fn change(merge_state: MergeState, mergeable: Option<bool>) -> ChangeInfo {
    ChangeInfo {
        base: BranchEnd { name: String::from("main"), ..BranchEnd::default() },
        merge_state,
        mergeable,
        ..ChangeInfo::default()
    }
}

#[test]
fn comments_and_reviews_are_one_list_oldest_first() {
    let comments = [comment("c1", 10), comment("c3", 30)];
    let reviews = [review("lena-w", ReviewState::Approved, Some(20))];
    let entries = timeline(&comments, &reviews);
    let ats: Vec<i64> = entries.iter().map(Entry::at).collect();
    assert_eq!(ats, vec![10, 20, 30]);
    assert!(matches!(entries[1], Entry::Review(_)));
}

#[test]
fn a_pending_review_and_one_without_a_time_are_not_in_the_conversation() {
    let reviews = [
        review("a", ReviewState::Pending, Some(5)),
        review("b", ReviewState::Approved, None),
        review("c", ReviewState::Commented, Some(7)),
    ];
    let entries = timeline(&[], &reviews);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].at(), 7);
}

#[test]
fn entries_of_the_same_moment_keep_the_order_of_the_host() {
    let comments = [comment("first", 5), comment("second", 5)];
    let ids: Vec<&str> = timeline(&comments, &[])
        .iter()
        .filter_map(|e| match e {
            Entry::Comment(c) => Some(c.id.as_str()),
            Entry::Review(_) => None,
        })
        .collect();
    assert_eq!(ids, vec!["first", "second"]);
}

#[test]
fn a_reviewer_stands_where_the_last_review_that_took_a_side_left_them() {
    let reviews = [
        review("lena-w", ReviewState::ChangesRequested, Some(1)),
        review("tom-r", ReviewState::Approved, Some(2)),
        review("lena-w", ReviewState::Commented, Some(3)),
        review("lena-w", ReviewState::Approved, Some(4)),
        review("ana-p", ReviewState::Commented, Some(5)),
        review("ana-p", ReviewState::Pending, Some(6)),
    ];
    assert_eq!(
        stances(&reviews),
        vec![
            (String::from("lena-w"), ReviewState::Approved),
            (String::from("tom-r"), ReviewState::Approved),
            (String::from("ana-p"), ReviewState::Commented),
        ]
    );
}

#[test]
fn a_comment_after_a_request_for_changes_does_not_take_it_back_but_a_dismissal_does() {
    let asked = [review("a", ReviewState::ChangesRequested, Some(1)), review("a", ReviewState::Commented, Some(2))];
    assert_eq!(stances(&asked), vec![(String::from("a"), ReviewState::ChangesRequested)]);
    let dismissed = [review("a", ReviewState::ChangesRequested, Some(1)), review("a", ReviewState::Dismissed, Some(2))];
    assert_eq!(stances(&dismissed), vec![(String::from("a"), ReviewState::Dismissed)]);
}

#[test]
fn reviews_are_read_in_time_order_not_in_the_order_given() {
    let reviews = [review("a", ReviewState::Approved, Some(9)), review("a", ReviewState::ChangesRequested, Some(3))];
    assert_eq!(stances(&reviews), vec![(String::from("a"), ReviewState::Approved)]);
}

#[test]
fn a_review_without_an_author_is_skipped() {
    let ghost = Review { state: ReviewState::Approved, submitted_at: Some(1), ..Review::default() };
    assert!(stances(&[ghost]).is_empty());
}

#[test]
fn the_merge_box_of_a_clean_approved_change() {
    let _words = in_english();
    let reviews = [review("lena-w", ReviewState::Approved, Some(1))];
    let checks = [check("build", CheckState::Success), check("lint", CheckState::Skipped)];
    let rows = merge_rows(&change(MergeState::Clean, Some(true)), &reviews, &checks);
    let said: Vec<(Light, &str, &str)> = rows.iter().map(|r| (r.light, r.title.as_str(), r.sub.as_str())).collect();
    assert_eq!(
        said,
        vec![
            (Light::Good, "1 approving review", ""),
            (Light::Good, "All checks have passed", "2 successful checks"),
            (Light::Good, "This branch has no conflicts with main", "Merging can be done automatically."),
        ]
    );
}

#[test]
fn a_required_number_of_approvals_is_said_met_or_not() {
    let _words = in_english();
    let mut info = change(MergeState::Clean, Some(true));
    info.approvals = Approvals { required: Some(2), ..Approvals::default() };
    let one = [review("a", ReviewState::Approved, Some(1))];
    let rows = merge_rows(&info, &one, &[]);
    assert_eq!((rows[0].light, rows[0].title.as_str(), rows[0].sub.as_str()), (Light::Wait, "A review is needed", "Required: 2. Not met yet."));
    let two = [review("a", ReviewState::Approved, Some(1)), review("b", ReviewState::Approved, Some(2))];
    let rows = merge_rows(&info, &two, &[]);
    assert_eq!((rows[0].light, rows[0].title.as_str(), rows[0].sub.as_str()), (Light::Good, "2 approving reviews", "Required: 2. Met."));
}

#[test]
fn no_review_waits_and_a_request_for_changes_stops() {
    let _words = in_english();
    let rows = merge_rows(&change(MergeState::Clean, Some(true)), &[], &[]);
    assert_eq!((rows[0].light, rows[0].sub.as_str()), (Light::Wait, "No approving review yet."));
    let against = [review("a", ReviewState::ChangesRequested, Some(1)), review("b", ReviewState::ChangesRequested, Some(2))];
    let rows = merge_rows(&change(MergeState::Clean, Some(true)), &against, &[]);
    assert_eq!((rows[0].light, rows[0].title.as_str(), rows[0].sub.as_str()), (Light::Bad, "Changes were asked for", "2 reviewers ask for changes."));
}

#[test]
fn the_checks_row_for_failed_running_and_missing_checks() {
    let _words = in_english();
    let info = change(MergeState::Clean, Some(true));
    let failed = [check("a", CheckState::Success), check("b", CheckState::Failure), check("c", CheckState::TimedOut)];
    let row = &merge_rows(&info, &[], &failed)[1];
    assert_eq!((row.light, row.title.as_str(), row.sub.as_str()), (Light::Bad, "Checks have failed", "2 of 3 checks failed."));
    let running = [check("a", CheckState::Success), check("b", CheckState::InProgress), check("c", CheckState::Queued)];
    let row = &merge_rows(&info, &[], &running)[1];
    assert_eq!((row.light, row.sub.as_str()), (Light::Wait, "1 of 3 have finished."));
    let row = &merge_rows(&info, &[], &[])[1];
    assert_eq!((row.light, row.title.as_str()), (Light::Wait, "No checks"));
    let one = [check("a", CheckState::Success)];
    assert_eq!(merge_rows(&info, &[], &one)[1].sub, "1 successful check");
}

#[test]
fn a_failure_wins_over_a_running_check() {
    let _words = in_english();
    let mixed = [check("a", CheckState::Failure), check("b", CheckState::InProgress)];
    assert_eq!(merge_rows(&change(MergeState::Clean, Some(true)), &[], &mixed)[1].light, Light::Bad);
}

#[test]
fn the_conflicts_row_for_each_merge_state() {
    let _words = in_english();
    let row = |state, mergeable| merge_rows(&change(state, mergeable), &[], &[]).remove(2);
    let conflicts = row(MergeState::Conflicts, Some(false));
    assert_eq!((conflicts.light, conflicts.title.as_str()), (Light::Bad, "This branch has conflicts with main"));
    assert_eq!(row(MergeState::Unknown, Some(false)).light, Light::Bad);
    let behind = row(MergeState::Behind, Some(true));
    assert_eq!((behind.light, behind.title.as_str()), (Light::Wait, "This branch is out of date with main"));
    assert_eq!(row(MergeState::Behind, Some(false)).light, Light::Wait, "behind is not a conflict");
    assert_eq!(row(MergeState::Unknown, None).light, Light::Wait);
    assert_eq!(row(MergeState::Clean, None).light, Light::Good);
    assert_eq!(row(MergeState::Blocked, Some(true)).light, Light::Good);
    assert_eq!(row(MergeState::ChecksFailing, Some(true)).light, Light::Good, "the checks row speaks of that");
    let mut draft = change(MergeState::Clean, Some(true));
    draft.draft = true;
    let row = merge_rows(&draft, &[], &[]).remove(2);
    assert_eq!((row.light, row.title.as_str()), (Light::Wait, "This is a draft"));
}

#[test]
fn the_german_merge_box() {
    let _words = in_english();
    let _language = azul_appkit::l10n::set_locale("de-DE");
    let reviews = [review("lena-w", ReviewState::Approved, Some(1))];
    let rows = merge_rows(&change(MergeState::Clean, Some(true)), &reviews, &[check("a", CheckState::Success)]);
    assert_eq!(rows[0].title, "1 Genehmigung");
    assert_eq!(rows[1].title, "Alle Prüfläufe waren erfolgreich");
    assert_eq!(rows[2].title, "Dieser Zweig hat keine Konflikte mit main");
}

#[test]
fn the_issue_of_the_pictures_with_its_conversation() {
    let view = load_page(&mut provider(), &ask(ItemKind::Issue, 412));
    assert!(view.error.is_none(), "{:?}", view.error);
    let item = view.item.as_ref().expect("item");
    assert_eq!(item.title, "Retry storms when ledger returns 503");
    let who: Vec<&str> = view.comments.iter().filter_map(|c| c.author.as_ref()).map(|u| u.login.as_str()).collect();
    assert_eq!(who, vec!["tom-r", "mia-k", "lena-w"]);
    assert!(view.reviews.is_empty() && view.checks.is_empty(), "an issue has neither");
    assert!(!view.comments_cut);
}

#[test]
fn the_pull_request_of_the_pictures_with_reviews_and_checks() {
    let view = load_page(&mut provider(), &ask(ItemKind::Change, 431));
    assert!(view.error.is_none(), "{:?}", view.error);
    let item = view.item.as_ref().expect("item");
    assert_eq!(item.change.as_ref().and_then(|c| c.commits), Some(3));
    assert_eq!(view.comments.len(), 2);
    assert_eq!(view.reviews.len(), 1);
    assert_eq!(view.reviews[0].state, ReviewState::Approved);
    assert_eq!(view.checks.len(), 6);
    let _words = in_english();
    let rows = merge_rows(item.change.as_ref().expect("change"), &view.reviews, &view.checks);
    assert!(rows.iter().all(|r| r.light == Light::Good), "{rows:?}");
}

#[test]
fn a_pull_request_with_a_running_check_a_stale_branch_or_a_draft_waits() {
    let _words = in_english();
    for number in [427, 430] {
        let view = load_page(&mut provider(), &ask(ItemKind::Change, number));
        let item = view.item.as_ref().expect("item");
        let rows = merge_rows(item.change.as_ref().expect("change"), &view.reviews, &view.checks);
        assert!(rows.iter().any(|r| r.light == Light::Wait), "#{number}: {rows:?}");
    }
}

#[test]
fn a_missing_item_is_the_whole_answer() {
    let view = load_page(&mut provider(), &ask(ItemKind::Issue, 99_999));
    assert_eq!(view.error, Some(ForgeError::NotFound));
    assert!(view.item.is_none() && view.comments.is_empty());
}

#[test]
fn the_strip_of_a_live_page_gets_the_time() {
    let mut asked = ask(ItemKind::Issue, 412);
    asked.source = Source::Live {
        host: String::from("github.com"),
        login: String::from("acme-dev"),
        via_cli: true,
        loaded_ms: 0,
        quota: None,
    };
    let view = load_page(&mut provider(), &asked);
    assert!(matches!(view.source, Source::Live { loaded_ms, via_cli: true, .. } if loaded_ms == now()));
}

#[test]
fn the_icons_are_material_icons() {
    let names: Vec<&str> = material_icons::ALL_ICONS.iter().map(material_icons::icon_to_html_name).collect();
    for icon in icons::ALL {
        assert!(names.contains(&icon), "{icon} is no Material icon");
    }
    assert!(light_icon(Light::Good).0 != light_icon(Light::Bad).0);
}

#[test]
fn the_source_draws_icons_from_the_icons_module() {
    let source = include_str!("page.rs");
    let code = source.split("#[cfg(test)]").next().unwrap_or(source);
    assert!(!code.contains("create_icon(AzString::from(\""), "draw an icon of the icons module");
}

fn ask_tab(number: u64, tab: PrTab) -> PageRequest {
    PageRequest { tab, ..ask(ItemKind::Change, number) }
}

#[test]
fn the_conversation_tab_loads_neither_commits_nor_files() {
    let view = load_page(&mut provider(), &ask_tab(431, PrTab::Conversation));
    assert!(view.parts.commits.is_empty() && view.parts.files.is_empty() && view.parts.threads.is_empty());
}

#[test]
fn the_commits_tab_loads_the_three_commits_of_the_pull_request() {
    let view = load_page(&mut provider(), &ask_tab(431, PrTab::Commits));
    assert!(view.error.is_none(), "{:?}", view.error);
    assert_eq!(view.tab, PrTab::Commits);
    let subjects: Vec<&str> = view.parts.commits.iter().map(|c| c.message.as_str()).collect();
    assert_eq!(
        subjects,
        vec!["feat: exponential backoff with full jitter", "test: the cap of 30 s", "docs: rename the retry page"]
    );
    assert!(view.parts.files.is_empty(), "only what the tab shows");
}

#[test]
fn the_files_tab_loads_the_files_and_the_threads() {
    let view = load_page(&mut provider(), &ask_tab(431, PrTab::Files));
    assert!(view.error.is_none(), "{:?}", view.error);
    assert_eq!(view.parts.files.len(), 5);
    assert_eq!(view.parts.threads.len(), 2, "three comments make two threads: one with a reply, one outdated");
    assert!(!view.parts.files_cut);
}

#[test]
fn an_issue_ignores_the_tab_it_is_asked_for() {
    let mut request = ask(ItemKind::Issue, 412);
    request.tab = PrTab::Files;
    let view = load_page(&mut provider(), &request);
    assert_eq!(view.tab, PrTab::Conversation);
    assert!(view.parts.files.is_empty());
}

#[test]
fn the_picked_file_and_the_viewed_marks_come_back_unchanged() {
    let mut request = ask_tab(431, PrTab::Files);
    request.file = Some(String::from("go.mod"));
    request.viewed = vec![String::from("internal/client.go")];
    let view = load_page(&mut provider(), &request);
    assert_eq!(view.file.as_deref(), Some("go.mod"));
    assert_eq!(view.viewed, vec![String::from("internal/client.go")]);
}
