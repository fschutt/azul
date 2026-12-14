//! The table of templates: within its caps, with plain paths, the first one a page the packager takes whole.

use super::*;

#[test]
fn the_table_is_within_its_caps_and_every_row_passes_the_check() {
    assert!(!TEMPLATES.is_empty() && TEMPLATES.len() <= MAX_TEMPLATES);
    for (index, row) in TEMPLATES.iter().enumerate() {
        assert!(template(index).is_ok(), "template {index}");
        assert!(!row.files.is_empty() && row.files.len() <= MAX_FILES, "template {index}");
        assert!(row.name_key.starts_with("azdrive-template-") && row.folder_key.starts_with("azdrive-template-"), "template {index}");
    }
}

#[test]
fn the_first_template_is_blank_with_a_front_page_and_the_style_it_names() {
    let blank = template(0).unwrap();
    assert_eq!(blank.name_key, "azdrive-template-blank");
    let paths: Vec<&str> = blank.files.iter().map(|file| file.path).collect();
    assert_eq!(paths, ["index.html", "style.css"]);
    assert!(blank.files[0].text.contains("href=\"style.css\""), "the front page names the style file");
    assert!(blank.files.iter().all(|file| !file.text.is_empty() && file.text.ends_with('\n')));
}

#[test]
fn a_number_that_is_no_template_is_refused_with_the_number() {
    assert_eq!(template(TEMPLATES.len()).err(), Some(Refused::Unknown(TEMPLATES.len())));
    assert_eq!(template(usize::MAX).err(), Some(Refused::Unknown(usize::MAX)));
}

#[test]
fn a_row_over_a_cap_or_with_a_path_a_page_cannot_hold_is_refused() {
    assert!(check(&[TemplateFile { path: "a.txt", text: "" }]).is_ok());
    assert!(check(&[TemplateFile { path: "docs/a.txt", text: "x" }]).is_ok());
    for bad in ["", "/a", "a/", "a//b", "../a", "a/./b", ".env", "a/.git"] {
        assert!(matches!(check(&[TemplateFile { path: bad, text: "x" }]), Err(Refused::Malformed(_))), "{bad:?}");
    }
    assert!(check_file("a.txt", MAX_FILE_BYTES).is_ok());
    assert!(matches!(check_file("a.txt", MAX_FILE_BYTES + 1), Err(Refused::Malformed(_))));
    let many: Vec<TemplateFile> = (0..=MAX_FILES).map(|_| TemplateFile { path: "a.txt", text: "x" }).collect();
    assert!(matches!(check(&many), Err(Refused::Malformed(_))));
    let at_the_cap: Vec<TemplateFile> = (0..MAX_FILES).map(|_| TemplateFile { path: "a.txt", text: "x" }).collect();
    assert!(check(&at_the_cap).is_ok());
}
