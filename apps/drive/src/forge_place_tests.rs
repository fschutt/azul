//! The repository's page: why there is no place, what a scenario reads of the page, where the account index is.
//! The views themselves are azlin-forge-ui's (their tests are there); no window here.

use std::path::Path;

use super::*;

#[test]
fn a_folder_that_is_not_on_this_computer_says_so_first() {
    assert_eq!(why_none(false, false, None), Some(Why::NoFolder));
    assert_eq!(why_none(false, true, Some("https://github.com/acme/widgets.git")), Some(Why::NoFolder));
}

#[test]
fn a_folder_outside_a_repository_and_a_repository_without_a_remote_say_which() {
    assert_eq!(why_none(true, false, None), Some(Why::NoRepository));
    assert_eq!(why_none(true, true, None), Some(Why::NoRemote));
}

#[test]
fn a_remote_that_is_no_address_on_a_git_host_is_not_a_forge() {
    assert_eq!(why_none(true, true, Some("not an address")), Some(Why::NotAForge));
    assert_eq!(why_none(true, true, Some("/srv/git/widgets.git")), Some(Why::NotAForge), "a path on this computer");
}

#[test]
fn a_remote_on_github_or_gitlab_has_a_place_over_https_and_ssh() {
    for url in [
        "https://github.com/acme/widgets.git",
        "git@github.com:acme/widgets.git",
        "ssh://git@gitlab.com/group/sub/widgets.git",
    ] {
        assert_eq!(why_none(true, true, Some(url)), None, "{url}");
    }
}

#[test]
fn every_reason_has_its_own_sentence_and_name() {
    let all = [Why::NoFolder, Why::NoRepository, Why::NoRemote, Why::NotAForge];
    let keys: std::collections::BTreeSet<&str> = all.iter().map(|w| w.key()).collect();
    let names: std::collections::BTreeSet<&str> = all.iter().map(|w| w.name()).collect();
    assert_eq!((keys.len(), names.len()), (4, 4));
    assert!(keys.iter().all(|k| k.starts_with("azdrive-forge-why-")));
}

#[test]
fn a_file_that_the_forge_names_opens_only_from_the_working_tree() {
    let tmp = azul_storage::testing::TempDir::new("azdrive-forge-file");
    let root = tmp.path().join("widgets");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/lib.rs"), "x").unwrap();
    std::fs::write(tmp.path().join("private.txt"), "x").unwrap();
    assert_eq!(local_file(&root, "src/lib.rs"), Some(root.join("src/lib.rs")));
    let outside = tmp.path().join("private.txt");
    for name in ["../private.txt", "src/../../private.txt", outside.to_str().unwrap(), "src", "none.txt", ""] {
        assert_eq!(local_file(&root, name), None, "{name}");
    }
}

#[test]
fn the_page_says_what_it_shows_for_a_scenario() {
    let mut view = ForgeView::default();
    assert_eq!(view.status(), "none", "not in front");
    view.shown = true;
    view.why = Some(Why::NoRemote);
    assert_eq!(view.status(), "why:no-remote");
    view.why = None;
    assert_eq!(view.status(), "none", "in front with no place and no reason");
    let remote = remote_url::parse("https://github.com/acme/widgets.git").expect("an address");
    view.place = Some(ForgePlace::new(remote));
    assert_eq!(view.status(), "loaded");
    view.jobs = 1;
    assert_eq!(view.status(), "loading", "a load under way");
    view.jobs = 0;
    view.on_accounts = true;
    assert_eq!(view.status(), "accounts");
}

#[test]
fn the_account_index_is_the_shared_one_of_the_azlin_apps_or_the_data_folders_own() {
    let data = Path::new("/data/azdrive");
    let home = Path::new("/home/mia");
    assert_eq!(
        index_location(None, Some(home), data),
        Path::new("/home/mia/.azlin/forge/accounts.json")
    );
    assert_eq!(
        index_location(Some("/etc/azlin/config.json"), Some(home), data),
        Path::new("/etc/azlin/forge/accounts.json")
    );
    assert_eq!(
        index_location(Some("off"), Some(home), data),
        Path::new("/data/azdrive/forge/accounts.json"),
        "the shared config is switched off: the folder of the app"
    );
    assert_eq!(index_location(None, None, data), Path::new("/data/azdrive/forge/accounts.json"));
}

#[test]
fn a_check_out_in_a_folder_without_a_repository_is_refused_before_git_runs() {
    let dir = std::env::temp_dir().join(format!("azdrive-checkout-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a scratch folder");
    let result = ui_git::checkout_pull(&dir, &[], azul_forge::model::ForgeKind::Github, 7);
    assert!(matches!(result, Err(ui_git::NoCheckout::Forge(azul_forge::error::ForgeError::Limit(_)))), "{result:?}");
}

