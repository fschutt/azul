use super::*;

#[test]
fn a_file_that_can_be_read_wins_over_the_compiled_in_copy() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.toml"), "from the checkout").unwrap();
    assert_eq!(read_from(dir.path(), "a.toml", "compiled in"), "from the checkout");
}

#[test]
fn a_file_in_a_folder_of_doc_is_found_by_its_path() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("storage_pages")).unwrap();
    std::fs::write(dir.path().join("storage_pages/s.toml"), "nested").unwrap();
    assert_eq!(read_from(dir.path(), "storage_pages/s.toml", "compiled in"), "nested");
}

#[test]
fn a_file_that_is_missing_gives_the_compiled_in_copy() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_from(dir.path(), "gone.toml", "compiled in"), "compiled in");
}

#[test]
fn outside_live_mode_the_compiled_in_copy_is_used_without_looking_at_the_disk() {
    // The tests never switch to live mode, so this holds for every test of the crate.
    assert!(!is_live());
    assert_eq!(get("flora.css", "compiled in"), "compiled in");
    assert_eq!(data("site_map.toml", "compiled in"), "compiled in");
}

#[test]
fn a_stylesheet_that_uses_a_list_twice_comes_out_with_the_list_written_out() {
    let css = "/* palette p: begin */\nx: 1;\n/* palette p: end */\na {\n  /* palette p: use */\n}\n";
    assert_eq!(get("a.css", css), "x: 1;\na {\n  x: 1;\n}\n");
    assert_eq!(get("a.js", css), css, "only a stylesheet is read for markers");
}
