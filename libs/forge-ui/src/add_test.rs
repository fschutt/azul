use super::*;
use crate::l10n::in_english;

#[test]
fn the_doors_in_order_with_their_forges() {
    let forges: Vec<ForgeKind> = DOORS.iter().map(|c| c.forge()).collect();
    assert_eq!(forges, vec![ForgeKind::Github, ForgeKind::Github, ForgeKind::Gitlab, ForgeKind::Gitlab, ForgeKind::Forgejo, ForgeKind::Forgejo]);
}

#[test]
fn a_fixed_door_ignores_what_was_typed_and_the_others_clean_it() {
    assert_eq!(Choice::Github.host_for("evil.example"), "github.com");
    assert_eq!(Choice::Gitlab.host_for(""), "gitlab.com");
    assert_eq!(Choice::GithubEnterprise.host_for("  GHE.Corp.Example \n"), "ghe.corp.example");
    assert_eq!(Choice::GitlabSelfHosted.host_for(""), "");
    assert_eq!(Choice::Codeberg.host_for("evil.example"), "codeberg.org");
    assert_eq!(Choice::Forgejo.host_for(" Git.Example "), "git.example");
}

#[test]
fn only_the_company_doors_ask_for_a_host() {
    let asks: Vec<bool> = DOORS.iter().map(|c| c.fixed_host().is_none()).collect();
    assert_eq!(asks, vec![false, true, false, true, false, true]);
}

#[test]
fn a_found_login_names_its_cli() {
    let gh = Found { forge: ForgeKind::Github, host: String::from("github.com"), login: String::from("acme-dev") };
    let glab = Found { forge: ForgeKind::Gitlab, host: String::from("gitlab.com"), login: String::from("felix") };
    assert_eq!((gh.tool(), glab.tool()), ("gh", "glab"));
}

#[test]
fn the_dialog_starts_at_the_doors_with_what_the_cli_found() {
    let view = AddView::new(vec![Found { forge: ForgeKind::Github, host: String::from("github.com"), login: String::from("acme-dev") }]);
    assert_eq!(view.step, Step::Choose);
    assert_eq!(view.found.len(), 1);
}

#[test]
fn the_view_holds_no_token() {
    // The step names the door and an error; the typed text lives in the app as a Secret.
    let view = AddView {
        step: Step::Paste { choice: Choice::Github, error: Some(ForgeError::Unauthorized) },
        found: Vec::new(),
    };
    let shown = format!("{view:?}");
    assert!(shown.contains("Unauthorized") && !shown.contains("ghp_"));
}

#[test]
fn the_list_title_follows_the_forge() {
    let _words = in_english();
    assert_eq!(found_title(ForgeKind::Github), "Organizations found");
    assert_eq!(found_title(ForgeKind::Gitlab), "Groups found");
}

#[test]
fn the_words_of_the_doors_and_the_notice_that_the_browser_is_not_ready() {
    let _words = in_english();
    assert_eq!(t(Choice::Github.title_key()), "GitHub");
    assert_eq!(t(Choice::GitlabSelfHosted.title_key()), "GitLab, self-hosted");
    assert_eq!(t(Choice::GithubEnterprise.sub_key()), "A company server or ghe.com");
    // Plain words, no "error", no "failed": it is a fact, not a fault.
    let note = t("azforge-add-browser-later");
    assert_eq!(note, "Signing in with the browser is not set up yet. Use a token for now.");
    assert!(!note.to_lowercase().contains("error") && !note.to_lowercase().contains("fail"));
}

#[test]
fn the_text_of_a_found_login_and_of_the_result() {
    let _words = in_english();
    let args = [("tool", Arg::from("gh")), ("login", Arg::from("acme-dev")), ("host", Arg::from("github.com"))];
    assert_eq!(t_args("azforge-add-found", &args), "Found: gh is signed in as acme-dev (github.com)");
    assert_eq!(
        t_args("azforge-add-clones", &[("matched", Arg::from(38_u32)), ("total", Arg::from(40_u32))]),
        "38 of 40 clones matched this account by their remote URL."
    );
}

#[test]
fn the_badges_are_short() {
    for door in DOORS.iter() {
        assert!(door.badge().chars().count() <= 2);
    }
}

#[test]
fn what_to_give_the_token_names_the_forge() {
    let _words = in_english();
    assert!(t(Choice::Github.what_key()).contains("pull requests"));
    assert!(t(Choice::GitlabSelfHosted.what_key()).contains("read_api"));
}
