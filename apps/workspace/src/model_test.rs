//! The install tree of the manager, for this user alone (S653).

use azul_storage::testing::{mode_bits, under_umask_002};

use super::{
    model_tests::{file_with, places, release, writer},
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
