use super::{
    super::quotes::{Line, Setting, Turned},
    *,
};

#[test]
fn the_start_file_is_valid_for_each_part() {
    assert!(!Start::default().is_needed());
    assert!(Start { of_template: Some("azrun-shop.php"), ..Start::default() }.is_needed());
    let escaping = Escaping::Needed(Line { path: ".htaccess".into(), line: 1, setting: Setting::Gpc, turned: Turned::On });
    let start = Start { server_vars: vec!["APP_ENV".into()], lines: "$a = 1;\n".into(), folders: vec!["/data/it's".into()], library: Some(vec!["ereg".into()]), escaping, long_arrays: vec![("HTTP_GET_VARS".into(), "_GET".into())], of_template: Some("azrun-shop.php"), then: Some("/app/old.php".into()) };
    let text = start_php(&start);
    assert!(start.is_needed());
    for part in ["foreach (['APP_ENV'] as $azName)", "$a = 1;\n", "'/data/it\\'s'", "unset($azName);\ndefine('AZL_COMPAT_ESCAPES', true);\ndefine('AZL_COMPAT_OWN', ['ereg']);\nrequire __DIR__ . '/azrun-compat.php';\n$HTTP_GET_VARS = &$_GET;\nrequire __DIR__ . '/azrun-shop.php';\nrequire '/app/old.php';\n"] {
        assert!(text.contains(part), "{part} in {text}");
    }
}

#[test]
fn the_errors_of_mysqli_are_answers_only_for_code_that_knows_no_exception() {
    let lines = |code: &str| {
        let mut facts = Facts::default();
        facts.add(code.as_bytes(), true);
        let mut start = Start::default();
        start.add_legacy(&facts, false, &Escaping::Unneeded);
        start.lines
    };
    assert!(lines("<?php $l = mysqli_connect($h);").contains("mysqli_report(MYSQLI_REPORT_OFF)"));
    assert!(lines("<?php $l = new mysqli($h);").contains("mysqli_report"));
    for code in ["<?php try { new mysqli($h); } catch (mysqli_sql_exception $e) {}", "<?php mysqli_report(MYSQLI_REPORT_STRICT); new mysqli($h);", "<?php new mysqli($h); echo $a?->b;", "<?php echo 1;", "<?php split(',', $x); try { mysqli_query($l, 'x'); } catch (mysqli_sql_exception $e) {}"] {
        assert_eq!(lines(code), "", "{code}");
    }
}
