//! The hardware and releases screen without a window: a type's state, the types a server can
//! take, a release's numbers checked, the CI build's words.

use super::*;

fn view(slug: &str, registered: bool, draft: bool, retired: bool, differs: bool) -> ProfileView {
    ProfileView {
        slug: slug.to_string(),
        registered,
        draft,
        retired_at: retired.then_some(1),
        differs,
        ..ProfileView::default()
    }
}

#[test]
fn a_types_state_says_whether_servers_can_take_it() {
    assert_eq!(profile_state(&view("a", false, false, false, false)).0, "azctl-setup-hw-unregistered");
    assert_eq!(profile_state(&view("a", true, true, false, false)).0, "azctl-setup-hw-draft");
    assert_eq!(profile_state(&view("a", true, false, false, false)).0, "azctl-setup-hw-confirmed");
    assert_eq!(profile_state(&view("a", true, false, true, false)).0, "azctl-setup-hw-retired");
    assert_eq!(profile_state(&view("a", true, false, false, true)).0, "azctl-setup-hw-differs");
    let all = vec![
        view("new", false, false, false, false),
        view("old", true, false, true, false),
        view("t640", true, false, false, false),
        view("vm", true, true, false, false),
    ];
    let slugs: Vec<&str> = usable(&all).iter().map(|p| p.slug.as_str()).collect();
    assert_eq!(slugs, ["t640", "vm"]);
}

#[test]
fn a_releases_numbers_are_checked_before_its_plan() {
    let _words = crate::l10n::in_english();
    assert!(release_refusal("", "v1", "v1", "1").is_some());
    assert!(release_refusal("v1.2.0", "", "v1", "1").is_some());
    assert!(release_refusal("v1.2.0", "v1.0.0", "", "1").is_some());
    assert!(release_refusal("v1.2.0", "v1.0.0", "v1.1.0", "0").is_some());
    assert!(release_refusal("v1.2.0", "v1.0.0", "v1.1.0", "two").is_some());
    assert_eq!(release_refusal("v1.2.0", "v1.0.0", "v1.1.0", "2"), None);
}

#[test]
fn the_ci_build_and_the_token_are_typed_calls_and_the_token_is_no_word() {
    let build = SetupCall::CiBuild { tag: "v1.2.0".to_string(), profile: String::new(), dry_run: true };
    assert_eq!(crate::setup::change_args(&build), ["setup", "ci-build", "--tag", "v1.2.0"]);
    let words = build.args();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    assert_eq!(SetupCall::of_args(&words[1..]), Some(build));
    assert_eq!(SetupCall::CiToken.args(), ["setup", "ci-token"]);
    let mut forms = crate::setup::SetupForms::default();
    forms.set("hardware.github-token", "ghp_secret");
    assert_eq!(crate::setup::vars_for(&forms, "setup ci-token")[0].1, "ghp_secret");
    let prepare = SetupCall::ReleasePrepare {
        tag: "v1.2.0".to_string(),
        floor: "v1.0.0".to_string(),
        min_from: "v1.1.0".to_string(),
        approvers_min: 2,
        dry_run: true,
    };
    let words = prepare.args();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    assert_eq!(SetupCall::of_args(&words[1..]), Some(prepare));
}
