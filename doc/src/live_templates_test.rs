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

#[derive(serde::Deserialize)]
struct Numbers {
    #[serde(default)]
    numbers: Vec<i32>,
}

fn no_negative(n: &Numbers) -> Vec<String> {
    n.numbers.iter().filter(|v| **v < 0).map(|v| format!("{v} is negative")).collect()
}

#[test]
fn a_data_file_that_is_valid_gives_the_part_the_caller_asks_for() {
    let sum = parse_checked("numbers = [1, 2, 3]", no_negative, |n: Numbers| n.numbers.iter().sum::<i32>());
    assert_eq!(sum, Ok(6));
}

#[test]
fn a_data_file_that_is_no_toml_of_the_shape_is_one_problem() {
    let problems = parse_checked("numbers = \"many\"", no_negative, |n: Numbers| n.numbers).unwrap_err();
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("not readable: "), "{problems:?}");
}

#[test]
fn a_data_file_that_is_wrong_lists_every_problem_of_the_check() {
    let problems = parse_checked("numbers = [-1, 2, -3]", no_negative, |n: Numbers| n.numbers).unwrap_err();
    assert_eq!(problems, vec!["-1 is negative".to_string(), "-3 is negative".to_string()]);
}

#[test]
fn a_compiled_in_data_file_is_loaded_through_the_parser_and_a_wrong_one_stops_with_its_name_and_problems() {
    let numbers = load_data("n.toml", "numbers = [4, 5]", |text| parse_checked(text, no_negative, |n: Numbers| n.numbers));
    assert_eq!(numbers, vec![4, 5]);
    let caught = std::panic::catch_unwind(|| {
        load_data("n.toml", "numbers = [-4]", |text| parse_checked(text, no_negative, |n: Numbers| n.numbers))
    })
    .unwrap_err();
    let message = caught.downcast_ref::<String>().cloned().unwrap_or_default();
    assert_eq!(message, "doc/n.toml is not valid:\n  -4 is negative");
}

#[test]
fn a_stylesheet_that_uses_a_list_twice_comes_out_with_the_list_written_out() {
    let css = "/* palette p: begin */\nx: 1;\n/* palette p: end */\na {\n  /* palette p: use */\n}\n";
    assert_eq!(get("a.css", css), "x: 1;\na {\n  x: 1;\n}\n");
    assert_eq!(get("a.js", css), css, "only a stylesheet is read for markers");
}
