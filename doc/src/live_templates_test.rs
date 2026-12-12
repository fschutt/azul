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
fn a_template_is_the_file_of_its_name_compiled_in() {
    assert!(!is_live());
    // a stylesheet with a marked palette is read with the list written out
    assert_eq!(template!("flora.css"), crate::css_palette::expanded(include_str!("../templates/flora.css")));
    assert_eq!(template!("api-nav.js"), include_str!("../templates/api-nav.js"));
}

#[test]
fn joined_templates_follow_each_other_in_the_order_given() {
    let joined = templates_joined!("docs-api.css", "docs-guide.css");
    assert_eq!(joined, [include_str!("../templates/docs-api.css"), include_str!("../templates/docs-guide.css")].concat());
    assert_eq!(templates_joined!("docs-guide.css"), include_str!("../templates/docs-guide.css"));
}

/// The two sites that read a template of the owner's wording through `get`, with the file name written twice. The files
/// are locked, so these two sites keep their text.
static READ_BY_HAND: [(&str, &str); 2] =
    [("docgen/mod.rs", "index.template.html"), ("dllgen/deploy.rs", "release-page.template.html")];

#[test]
fn a_template_is_read_with_the_macro_and_not_with_its_name_written_twice() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = 0;
    for entry in walkdir::WalkDir::new(&root).into_iter().filter_map(Result::ok) {
        let path = entry.path();
        let name = path.to_string_lossy().replace('\\', "/");
        if !name.ends_with(".rs") || name.ends_with("_test.rs") || name.ends_with("/live_templates.rs") {
            continue;
        }
        files += 1;
        let text = std::fs::read_to_string(path).unwrap();
        for needle in ["live_templates::join(", "live_templates::get("] {
            for (at, _) in text.match_indices(needle) {
                let rest = &text[at..text.len().min(at + 160)];
                let allowed = READ_BY_HAND.iter().any(|(file, template)| name.ends_with(file) && rest.contains(template));
                assert!(allowed && needle.ends_with("get("), "{name}: read the template with `template!` or `templates_joined!`: {rest}");
            }
        }
    }
    assert!(files > 100, "only {files} sources read");
}

#[test]
fn a_stylesheet_that_uses_a_list_twice_comes_out_with_the_list_written_out() {
    let css = "/* palette p: begin */\nx: 1;\n/* palette p: end */\na {\n  /* palette p: use */\n}\n";
    assert_eq!(get("a.css", css), "x: 1;\na {\n  x: 1;\n}\n");
    assert_eq!(get("a.js", css), css, "only a stylesheet is read for markers");
}
