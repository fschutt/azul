//! What a desktop without `xdg-open` answers.

use super::*;

#[test]
fn a_program_that_is_not_installed_opens_no_page() {
    assert!(!start("azul-no-such-opener", "https://example.com/"));
    assert!(start("true", "https://example.com/"));
}
