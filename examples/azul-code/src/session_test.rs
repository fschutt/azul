use super::*;

fn entry(path: &str, line: usize, column: usize) -> Entry {
    Entry { path: path.to_string(), line, column }
}

#[test]
fn a_session_is_kept_and_read_back_as_it_was() {
    let session = Session {
        folder: Some("/home/me/azul".to_string()),
        files: vec![entry("/home/me/azul/src/lib.rs", 120, 4), entry("/home/me/notes.txt", 0, 0)],
        active: 1,
    };
    assert_eq!(Session::from_json(&session.to_json()), Some(session));
}

#[test]
fn nothing_open_is_an_empty_session() {
    assert!(Session::default().is_empty());
    let back = Session::from_json(&Session::default().to_json()).unwrap();
    assert!(back.is_empty());
    assert_eq!(back.folder, None);
}

#[test]
fn text_that_is_no_session_is_refused() {
    assert_eq!(Session::from_json(""), None);
    assert_eq!(Session::from_json("[1, 2]"), None);
    assert_eq!(Session::from_json("{ not json"), None);
}

#[test]
fn entries_without_a_path_are_left_out_and_the_tab_in_front_stays_inside_the_list() {
    let text = r#"{"folder": "", "files": [{"path": "/a.rs", "line": 3}, {"line": 9}, {"path": ""}, {"path": "/b.rs", "line": -1}], "active": 40}"#;
    let session = Session::from_json(text).unwrap();
    assert_eq!(session.folder, None, "an empty folder is no folder");
    assert_eq!(session.files, vec![entry("/a.rs", 3, 0), entry("/b.rs", 0, 0)], "a place that is not a number is the start");
    assert_eq!(session.active, 1);
}

#[test]
fn a_session_of_a_thousand_files_keeps_the_first_ones() {
    let files: Vec<String> = (0..1000).map(|i| format!("{{\"path\": \"/f{i}.rs\"}}")).collect();
    let text = format!("{{\"files\": [{}]}}", files.join(","));
    let session = Session::from_json(&text).unwrap();
    assert_eq!(session.files.len(), MAX_FILES);
    assert_eq!(session.files[0].path, "/f0.rs");
    let kept = Session { files: session.files.clone(), ..Session::default() };
    assert_eq!(Session::from_json(&kept.to_json()).unwrap().files.len(), MAX_FILES);
}
