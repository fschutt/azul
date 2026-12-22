use super::*;

fn rows(list: &[&[&str]]) -> Vec<Vec<String>> {
    list.iter().map(|r| r.iter().map(|c| (*c).to_string()).collect()).collect()
}

#[test]
fn the_column_that_is_new_or_gone_is_found() {
    let old = rows(&[&["a", "b", "c"], &["d", "e", "f"]]);
    assert_eq!(columns(&old, &rows(&[&["a", "x", "b", "c"], &["d", "y", "e", "f"]]), 3, 4), [Some(0), None, Some(1), Some(2)]);
    assert_eq!(columns(&old, &rows(&[&["b", "c"], &["e", "f"]]), 3, 2), [Some(1), Some(2)]);
    assert_eq!(columns(&old, &rows(&[&["a", "b", "c", ""], &["d", "e", "f", ""]]), 3, 4), [Some(0), Some(1), Some(2), None]);
}

#[test]
fn rows_are_followed() {
    let old = rows(&[&["head", "x"], &["one", "1"], &["two", "2"], &["three", "3"]]);
    let new = rows(&[&["head", "x"], &["three", "3"], &["one", "1b"], &["four", "4"], &["two", "2"]]);
    let found = row_sources(&old, &new, |_| true);
    assert_eq!(found[0], Source::Old(0));
    assert!(matches!(found[1], Source::Moved(3) | Source::Old(3)));
    assert!(matches!(found[2], Source::Old(1) | Source::Moved(1)));
    assert_eq!(found[3], Source::New);
    assert!(matches!(found[4], Source::Old(2) | Source::Moved(2)));
}

#[test]
fn a_table_that_is_not_the_one_the_editor_had_is_refused() {
    let bytes = crate::docx::write(&crate::docx::Document::default()).expect("a file");
    let mut parts = Parts::of(&bytes, crate::patch::listing(&bytes).expect("a package"), "word/document.xml");
    let xml = "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc></w:tr></w:tbl>";
    let table = |list: &[&[&str]]| Table { rows: rows(list), header: false };
    assert!(change(xml, &table(&[&["a", "b"]]), &table(&[&["a", "c"]]), &mut parts, "").is_err());
    let done = change(xml, &table(&[&["a"]]), &table(&[&["ab"]]), &mut parts, "").expect("a table");
    assert!(done.contains(">ab<"), "{done}");
}
