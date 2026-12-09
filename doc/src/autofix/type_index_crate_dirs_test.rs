//! Which files of a crate the index reads. The crate of the Sync SDK is a workspace member under
//! `examples/`: its sources count, its tests do not.

use std::path::Path;

use super::{skipped_in_crate, CRATE_DIRS};

const SDK_SRC: &str = "/work/azul/examples/azul-storage-sdk/src";

#[test]
fn a_crate_below_the_examples_folder_is_read() {
    let dir = Path::new(SDK_SRC);
    assert!(!skipped_in_crate(dir, &dir.join("space.rs")));
    assert!(!skipped_in_crate(dir, &dir.join("types.rs")));
}

#[test]
fn the_tests_of_such_a_crate_are_not_read() {
    let dir = Path::new(SDK_SRC);
    assert!(skipped_in_crate(dir, &dir.join("tests/layout.rs")));
}

#[test]
fn the_other_crates_are_read_as_before() {
    let dir = Path::new("/work/azul/layout/src");
    assert!(!skipped_in_crate(dir, &dir.join("widgets/sidebar.rs")));
    assert!(skipped_in_crate(dir, &dir.join("tests/x.rs")));
    assert!(skipped_in_crate(dir, &dir.join("examples/demo.rs")));
    assert!(skipped_in_crate(dir, &dir.join("benches/b.rs")));
}

#[test]
fn the_sdk_crate_is_one_of_the_indexed_crates() {
    assert!(CRATE_DIRS.contains(&("azul_storage_sdk", "examples/azul-storage-sdk/src")));
}
