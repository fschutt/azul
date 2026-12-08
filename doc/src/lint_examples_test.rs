use super::*;

#[test]
fn the_programs_of_the_sync_sdk_page_are_not_judged_by_the_bindings_of_azul() {
    for file in ["examples/sync-sdk/c/sync-folder.c", "examples/sync-sdk/pascal/sync-folder.pas"] {
        assert!(is_not_azul_surface(file), "{file}");
    }
}

#[test]
fn the_internals_of_the_guide_stay_left_out_and_the_other_examples_stay_in() {
    assert!(is_not_azul_surface("doc/guide/en/internals/layout.md"));
    for file in ["examples/c/hello-world.c", "examples/azul-calendar/src/main.rs", "doc/guide/en/hello-world.md", "tests/e2e/x.json"] {
        assert!(!is_not_azul_surface(file), "{file}");
    }
}
