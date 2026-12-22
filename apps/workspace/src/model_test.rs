//! The install tree of the manager, for this user alone (S653), and the apps that are no longer offered.

use azul_storage::testing::{mode_bits, under_umask_002};

use super::{
    model_tests::{fetching, file_with, places, release, writer, FakeEngine},
    *,
};

#[test]
fn the_install_tree_and_its_files_are_0700_and_0600_under_umask_002() {
    under_umask_002(
        module_path!(),
        "the_install_tree_and_its_files_are_0700_and_0600_under_umask_002",
        |base| {
            let p = places(base, Os::Linux);
            place(&p, writer(), &file_with(base, "v1"), &release("1.0.0"), Channel::Stable, 1).unwrap();
            let paths = p.app("azwriter");
            assert_eq!(mode_bits(&base.join(".azlin")), 0o700, "the azlin folder");
            assert_eq!(mode_bits(&p.install_dir), 0o700, "the apps folder");
            assert_eq!(mode_bits(&paths.install), 0o700, "the folder of the app");
            assert_eq!(mode_bits(&paths.current()), 0o700, "the installed version");
            assert_eq!(mode_bits(&paths.current().join("files.sha384")), 0o600, "the hashes of the files");
            assert_eq!(mode_bits(&paths.current().join("release.json")), 0o600, "the release file");
            assert_eq!(mode_bits(&paths.registry), 0o700, "the registry folder");
        },
    );
}

#[test]
fn a_retired_app_is_not_offered_and_an_installed_copy_stays_until_it_is_uninstalled() {
    let dir = azul_storage::testing::TempDir::new("workspace-retired");
    let f = fetching(dir.path());
    for app in &RETIRED_APPS {
        assert!(!APPS.iter().any(|a| a.key == app.key), "{} is not offered", app.name);
        assert!(!component_rows().iter().any(|row| row.entry == Some(app)), "{} is no row of the wizard", app.name);
        assert!(entry(app.key).is_some_and(AppEntry::is_retired), "{} is still known", app.name);
    }
    assert!(!writer().is_retired());

    let code = entry("azcode").unwrap();
    place(&f.places, code, &file_with(dir.path(), "v1"), &release("1.0.0"), Channel::Stable, 1).unwrap();
    let engine = FakeEngine::default();
    let apps = installed(&engine, &f.places, &f.updates);
    assert_eq!(apps.iter().map(|a| a.entry.key).collect::<Vec<_>>(), ["azcode"], "the copy stays in the list");

    // nobody asks a server for it, and an "Update now" of the old program is answered with words
    assert_eq!(check_installed(&engine, &f, &apps[0], 2), Status::Unchecked);
    let why = release_now(&engine, &f, &apps[0], 2).unwrap_err();
    assert!(why.contains("no longer updated"), "{why}");

    let documents = f.places.azlin_dir.join("code/session.json");
    std::fs::create_dir_all(documents.parent().unwrap()).unwrap();
    std::fs::write(&documents, "{}").unwrap();
    uninstall(&f.places, code).unwrap();
    assert!(installed(&engine, &f.places, &f.updates).is_empty());
    assert!(documents.exists(), "what the app kept stays");
}

#[test]
fn a_copy_under_the_former_name_is_uninstalled_and_does_not_come_back() {
    let dir = azul_storage::testing::TempDir::new("workspace-former");
    let f = fetching(dir.path());
    for former in &FORMER_APPS {
        let now = azul_appkit::azlin_config::current_app_key(former.key);
        assert_ne!(now, former.key, "{} is a former name", former.name);
        place(&f.places, former, &file_with(dir.path(), "old"), &release("1.0.0"), Channel::Stable, 1).unwrap();
        let program = f.places.app(former.key).current().join(former.file_name(f.places.os));
        assert!(program.exists());
        let engine = FakeEngine::default();
        let apps = installed(&engine, &f.places, &f.updates);
        assert_eq!(apps.iter().map(|a| a.entry.key).collect::<Vec<_>>(), [now]);
        uninstall(&f.places, apps[0].entry).unwrap();
        assert!(!program.exists(), "the program is gone");
        assert!(installed(&engine, &f.places, &f.updates).is_empty(), "and the list does not show it again");
    }
}
