use azul_storage::testing::{mode_bits, under_umask_002};

use super::*;

#[cfg(unix)]
#[test]
fn the_adoption_lock_is_0600_in_a_state_folder_of_0700_under_umask_002() {
    under_umask_002(
        module_path!(),
        "the_adoption_lock_is_0600_in_a_state_folder_of_0700_under_umask_002",
        |base| {
            let store = Store::new(base.join("site"));
            store.ensure().unwrap();
            let lock = lock_adoption(&store).unwrap();
            drop(lock);
            assert_eq!(
                mode_bits(&store.state_dir().join("adopt.lock")),
                0o600,
                "the adoption lock"
            );
            assert_eq!(mode_bits(&store.state_dir()), 0o700, "the state folder");
        },
    );
}
