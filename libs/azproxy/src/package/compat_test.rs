use super::*;

#[test]
fn the_start_file_is_valid_for_each_part() {
    assert!(!Start::default().is_needed());
    let start = Start { server_vars: vec!["APP_ENV".into()], lines: "$a = 1;\n".into(), folders: vec!["/data/it's".into()], library: Some(vec!["ereg".into()]), long_arrays: vec![("HTTP_GET_VARS".into(), "_GET".into())], then: Some("/app/old.php".into()) };
    let text = start_php(&start);
    assert!(start.is_needed());
    for part in ["foreach (['APP_ENV'] as $azName)", "$a = 1;\n", "'/data/it\\'s'", "unset($azName);\ndefine('AZL_COMPAT_OWN', ['ereg']);\nrequire __DIR__ . '/azrun-compat.php';\n$HTTP_GET_VARS = &$_GET;\nrequire '/app/old.php';\n"] {
        assert!(text.contains(part), "{part} in {text}");
    }
}
