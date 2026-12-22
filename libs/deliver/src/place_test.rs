//! The path of a folder: what is written is read back, whatever the name holds.

use super::*;

fn round(names: &[&str]) -> Vec<String> {
    let steps: Vec<(&str, &str)> = names.iter().map(|n| ("", *n)).collect();
    let path = path_of(&steps).unwrap();
    assert!(
        path.split('/').all(|p| !p.is_empty() && !p.starts_with('.')),
        "the drive hides or refuses such a folder: {path}"
    );
    steps_of(&path).unwrap().into_iter().map(|(_, n)| n).collect()
}

#[test]
fn a_name_comes_back_as_it_was() {
    for name in ["Projects", "a/b", ".hidden", "100%", "100%25", "%2F", "Übersicht", "a b", "%", "..", "%zz"] {
        assert_eq!(round(&[name]), vec![name.to_string()], "{name}");
        assert_eq!(round(&["Kunden", name]), vec!["Kunden".to_string(), name.to_string()]);
    }
}

#[test]
fn a_role_has_the_name_of_the_drive_in_every_language() {
    assert_eq!(path_of(&[("sent", "Gesendete Elemente")]).as_deref(), Some("Sent"));
    assert_eq!(path_of(&[("junk", "Junk Mail")]).as_deref(), Some("Spam"));
    assert_eq!(path_of(&[("archive", "Archiv"), ("", "2026")]).as_deref(), Some("Archive/2026"));
    let steps = steps_of("Sent").unwrap();
    assert_eq!(steps, vec![(Some("sent"), "Sent".to_string())]);
    // the name of a role deeper down is a name
    assert_eq!(steps_of("Kunden/Sent").unwrap()[1], (None, "Sent".to_string()));
}

#[test]
fn a_text_that_is_no_path_is_refused() {
    assert_eq!(path_of(&[("", "")]), None);
    assert_eq!(path_of(&[("", "a\u{0}b")]), None);
    assert_eq!(steps_of(""), None);
    assert_eq!(steps_of("a//b"), None);
    assert_eq!(steps_of("a/%00"), None);
    assert_eq!(steps_of(&vec!["a"; MAX_DEPTH + 1].join("/")), None);
}
