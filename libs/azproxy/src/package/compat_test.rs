use super::*;

#[test]
fn the_start_file_is_valid_for_each_part() {
    assert!(!Start::default().is_needed());
    let start = Start { server_vars: vec!["APP_ENV".into()], lines: "$a = 1;\n".into(), folders: vec!["/data/it's".into()], then: Some("/app/old.php".into()) };
    let text = start_php(&start);
    assert!(start.is_needed());
    for part in ["foreach (['APP_ENV'] as $azName)", "$a = 1;\n", "'/data/it\\'s'", "unset($azName);\nrequire '/app/old.php';\n"] {
        assert!(text.contains(part), "{part} in {text}");
    }
}
