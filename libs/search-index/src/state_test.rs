use super::*;

#[cfg(unix)]
#[path = "../../storage/src/umask_child.rs"]
mod umask_child;

#[cfg(unix)]
#[test]
fn the_state_file_is_0600_under_umask_002() {
    use umask_child::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_state_file_is_0600_under_umask_002",
        |base| {
            let path = base.join("index.state");
            write(&path, &State::default()).unwrap();
            assert_eq!(mode_bits(&path), 0o600, "the state file");
        },
    );
}
