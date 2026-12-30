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

/// The key was written through `identity.tmp`: a link with that name sent it into another file.
#[cfg(unix)]
#[test]
fn a_link_beside_the_identity_file_gets_no_key() {
    let folder = azul_storage::testing::TempDir::new("azmeet-identity-link");
    let other = folder.path().join("other");
    std::fs::write(&other, b"mine").unwrap();
    std::os::unix::fs::symlink(&other, folder.path().join("identity.tmp")).unwrap();
    load_or_create(&folder.path().join("identity.json")).unwrap();
    assert_eq!(std::fs::read(&other).unwrap(), b"mine");
}
