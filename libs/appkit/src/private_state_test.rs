//! S653: the state an Azlin app makes on its first start is for this user alone, whatever the
//! umask of the user is (a user of Ubuntu or Linux Mint has 002).

use azul_storage::testing::{mode_bits, under_umask_002};

#[cfg(unix)]
#[test]
fn the_registration_of_an_app_is_0600_in_folders_of_0700_under_umask_002() {
    under_umask_002(
        module_path!(),
        "the_registration_of_an_app_is_0600_in_folders_of_0700_under_umask_002",
        |base| {
            let apps = base.join("azlin").join("apps").join("azwriter");
            let registration = apps.join("current.json");
            crate::update::write_json(&registration, &serde_json::json!({"version": "1"})).unwrap();
            assert_eq!(mode_bits(&registration), 0o600, "the registration");
            assert_eq!(mode_bits(&apps), 0o700, "the folder of the app");
            assert_eq!(mode_bits(apps.parent().unwrap()), 0o700, "the apps folder");
            assert_eq!(
                mode_bits(apps.parent().unwrap().parent().unwrap()),
                0o700,
                "the azlin folder"
            );

            let marks = apps.join("marks").join("rollback.bin");
            crate::update::write_bytes(&marks, b"marks").unwrap();
            assert_eq!(mode_bits(&marks), 0o600, "the rollback marks");
            assert_eq!(
                mode_bits(marks.parent().unwrap()),
                0o700,
                "the folder of the marks"
            );
        },
    );
}

#[cfg(unix)]
#[test]
fn the_place_of_a_window_is_0600_in_folders_of_0700_under_umask_002() {
    under_umask_002(
        module_path!(),
        "the_place_of_a_window_is_0600_in_folders_of_0700_under_umask_002",
        |base| {
            let path = base.join("azlin").join("windows").join("drive.json");
            let place =
                crate::window_place::WindowPlace::parse(r#"{"version": 1, "width": 1100.0, "height": 720.0}"#)
                    .expect("a place");
            crate::window_place::save(&path, &place).unwrap();
            assert_eq!(mode_bits(&path), 0o600, "the place");
            assert_eq!(
                mode_bits(path.parent().unwrap()),
                0o700,
                "the windows folder"
            );
            assert_eq!(
                mode_bits(path.parent().unwrap().parent().unwrap()),
                0o700,
                "the azlin folder"
            );
        },
    );
}

#[cfg(unix)]
#[test]
fn a_legacy_folder_moves_into_a_data_root_and_an_app_folder_of_0700_under_umask_002() {
    under_umask_002(
        module_path!(),
        "a_legacy_folder_moves_into_a_data_root_and_an_app_folder_of_0700_under_umask_002",
        |base| {
            let os = base.join("share");
            let legacy = os.join("azul").join("show").join("deck1");
            std::fs::create_dir_all(&legacy).unwrap();
            std::fs::write(legacy.join("deck.json"), b"{}").unwrap();
            let root = os.join("Azlin");
            let done = crate::migrate::migrate_app_data(&os, &root, "show");
            assert_eq!(done.moved, ["show/deck1/deck.json"]);
            for folder in [
                root.clone(),
                root.join("show"),
                root.join("show").join("deck1"),
            ] {
                assert_eq!(mode_bits(&folder), 0o700, "{}", folder.display());
            }
        },
    );
}

#[cfg(all(unix, feature = "azul"))]
#[test]
fn the_data_root_and_the_model_folder_are_0700_under_umask_002() {
    under_umask_002(
        module_path!(),
        "the_data_root_and_the_model_folder_are_0700_under_umask_002",
        |base| {
            let root = base.join("share").join("Azlin");
            crate::ui::make_data_root(&root).unwrap();
            assert_eq!(mode_bits(&root), 0o700, "the data root");
            assert_eq!(
                mode_bits(root.parent().unwrap()),
                0o700,
                "the folder above it"
            );

            let models = root.join("ai").join("models");
            crate::ai_page::make_store_root(&models).unwrap();
            assert_eq!(mode_bits(&models), 0o700, "the model folder");
            assert_eq!(
                mode_bits(models.parent().unwrap()),
                0o700,
                "the folder above it"
            );

            std::fs::set_permissions(&root, std::os::unix::fs::PermissionsExt::from_mode(0o750))
                .unwrap();
            crate::ui::make_data_root(&root).unwrap();
            assert_eq!(
                mode_bits(&root),
                0o750,
                "a root that is there is left as it is"
            );
        },
    );
}

/// A folder of an earlier version is open to other users: the start closes it. A root that the user named
/// is not touched.
#[cfg(all(unix, feature = "azul"))]
#[test]
fn the_folders_of_an_earlier_version_are_closed_and_a_named_root_is_left_alone() {
    use std::os::unix::fs::PermissionsExt;
    let dir = azul_storage::testing::TempDir::new("kit-own-folders");
    let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let (os, home, named) = (dir.path().join("os"), dir.path().join("home"), dir.path().join("named"));
    for folder in [os.join("Azlin"), home.join(".azlin"), named.clone()] {
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let world = crate::ui::KitWorld { os_data_dir: Some(os.clone()), home: Some(home.clone()), ..Default::default() };
    assert_eq!(crate::ui::own_folders(&named, &world), [home.join(".azlin")]);
    for folder in crate::ui::own_folders(&os.join("Azlin"), &world) {
        azul_storage::durable::close_own_dir(&folder).unwrap();
        assert_eq!(mode(&folder), 0o700, "{}", folder.display());
    }
    assert_eq!(mode(&named), 0o755);
    assert_eq!(mode(&home), mode(&dir.path().join("os")), "the folder above is not touched");
    azul_storage::durable::close_own_dir(&dir.path().join("missing")).unwrap();
}
