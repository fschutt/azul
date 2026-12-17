use super::*;

use azul_storage::testing::{mode_bits, under_umask_002};

#[cfg(unix)]
#[test]
fn an_identity_file_is_0600_in_folders_of_0700_under_umask_002() {
    under_umask_002(
        module_path!(),
        "an_identity_file_is_0600_in_folders_of_0700_under_umask_002",
        |base| {
            let path = base.join("share").join("meet").join("identity.json");
            load_or_create(&path).unwrap();
            assert_eq!(mode_bits(&path), 0o600, "the identity file");
            assert_eq!(mode_bits(path.parent().unwrap()), 0o700, "its folder");
            assert_eq!(
                mode_bits(path.parent().unwrap().parent().unwrap()),
                0o700,
                "the folder above it"
            );
        },
    );
}
