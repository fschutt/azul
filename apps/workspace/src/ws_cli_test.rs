use super::*;
use crate::has_id;

#[test]
fn the_line_has_its_box_and_a_button_that_copies_it() {
    let _words = crate::l10n::in_english();
    let dom = command(&RefAny::new(()), "a-command", "azproxy site list --network main").expect("a line");
    assert!(has_id(&dom, "a-command"));
    assert!(has_id(&dom, "a-command-copy"));
}

#[test]
fn a_phone_shows_no_command_line() {
    let _words = crate::l10n::in_english();
    let (config, _) = azul_appkit::azlin_config::AzlinConfig::parse("{}");
    let mut m = crate::Manager::for_test(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates);
    m.ws.phone = true;
    assert!(command(&RefAny::new(m), "a-command", "azproxy site list --network main").is_none());
}
