use super::*;

#[test]
fn a_step_is_one_php_file_that_no_visitor_can_run() {
    for ready in [&WORDPRESS, &LARAVEL] {
        // What stands between the two parts would be printed before the first word.
        assert!(ready.text.starts_with("<?php\n") && ready.text.contains("\n?>\n<?php\n") && ready.text.matches("?>").count() == 1);
        let guard = ready.text.find("PHP_SAPI !== 'cli'").unwrap();
        assert!(guard < ready.text.find("const AZL_SET_UP").unwrap());
        assert!(ready.text.trim_end().ends_with("());") && ready.text.contains("\nazl_main(new Azl"));
        // Every value that the step names is read somewhere in it.
        for name in ready.values {
            assert!(ready.text.contains(&format!("'{name}'")), "{name}");
        }
    }
}
