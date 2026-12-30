#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};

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

/// The setup is killed at each of its statements in turn (setup/cut_test.php), and the next one finishes the site. A killed setup is what a server
/// leaves that is switched off while a site is made.
#[test]
fn a_setup_that_was_killed_at_any_statement_is_finished_by_the_next_one() {
    let has = std::process::Command::new("php").args(["-r", "exit(extension_loaded('pdo_sqlite') && function_exists('posix_kill') && defined('SIGKILL') ? 0 : 1);"]).output().is_ok_and(|output| output.status.success());
    if !has {
        leave_out(Needs::Php, "php does not start, or has no pdo_sqlite, posix or pcntl");
        return;
    }
    let output = std::process::Command::new("php").arg(concat!(env!("CARGO_MANIFEST_DIR"), "/setup/cut_test.php")).output().unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success() && said.starts_with("green: "), "{said}\n{}", String::from_utf8_lossy(&output.stderr));
}
