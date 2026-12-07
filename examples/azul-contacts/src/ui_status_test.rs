//! When the footer speaks.

use super::*;

#[test]
fn a_phone_has_no_standing_status_line_and_speaks_only_for_a_notice() {
    assert!(is_silent(true, ""));
    assert!(!is_silent(true, "Exported to exports/Anna.vcf"));
    assert!(!is_silent(false, ""), "a desktop keeps its status line");
    assert!(!is_silent(false, "Exported"));
}
