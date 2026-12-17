use super::*;

#[cfg(unix)]
#[path = "../../storage/src/umask_child.rs"]
mod umask_child;

#[cfg(unix)]
#[test]
fn a_cache_file_is_0600_in_folders_of_0700_under_umask_002() {
    use umask_child::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "a_cache_file_is_0600_in_folders_of_0700_under_umask_002",
        |base| {
            let file = base.join("routing").join("tiles").join("12.bin");
            write(&file, b"tile").unwrap();
            assert_eq!(std::fs::read(&file).unwrap(), b"tile");
            assert_eq!(mode_bits(&file), 0o600, "the cache file");
            assert_eq!(mode_bits(file.parent().unwrap()), 0o700, "the tiles folder");
            assert_eq!(
                mode_bits(file.parent().unwrap().parent().unwrap()),
                0o700,
                "the routing folder"
            );
        },
    );
}

#[cfg(unix)]
#[test]
fn the_offline_pin_is_0600_and_a_second_write_replaces_it_under_umask_002() {
    use umask_child::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_offline_pin_is_0600_and_a_second_write_replaces_it_under_umask_002",
        |base| {
            let pin = base.join("areas").join("pin");
            write(&pin, b"a longer first text").unwrap();
            write(&pin, b"second").unwrap();
            assert_eq!(std::fs::read(&pin).unwrap(), b"second");
            assert_eq!(mode_bits(&pin), 0o600, "the pin file");
        },
    );
}
