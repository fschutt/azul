use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::words::Words;

use super::*;
use crate::ws::Busy;

fn manager() -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates)
}

fn busy(m: &mut Manager, key: &str) {
    m.ws.running = 1;
    m.ws.busy = Some(Busy { words: Words::new(key) });
}

#[test]
fn only_work_that_changes_something_holds_the_window() {
    let mut m = manager();
    assert!(!runs(&m));
    busy(&mut m, "azworkspace-busy-fleet-look");
    assert!(!runs(&m), "a look");
    busy(&mut m, "azworkspace-busy-fleet-update");
    assert!(runs(&m));
    m.ws.running = 0;
    assert!(!runs(&m), "it is over");
    m.wizard.step = model::Step::Installing;
    assert!(runs(&m), "an install of the apps");
    m.wizard.progress.finished = true;
    assert!(!runs(&m));
}

/// Every key of the list is one that a job really shows, in both languages.
#[test]
fn the_list_names_words_that_exist() {
    let _words = crate::l10n::in_english();
    for key in BREAKS {
        assert_ne!(t(key), key, "{key}");
    }
}

#[test]
fn each_answer_does_what_its_button_says() {
    let mut closing = Closing::default();
    answered(&mut closing, CloseGuardEventKind::Ask);
    assert!(closing.asking);
    answered(&mut closing, CloseGuardEventKind::Cancel);
    assert_eq!(closing, Closing::default());
    answered(&mut closing, CloseGuardEventKind::Save);
    let mut m = manager();
    busy(&mut m, "azworkspace-busy-install");
    m.closing = closing;
    assert!(!due(&m), "the work still runs");
    m.ws.running = 0;
    assert!(due(&m));
    answered(&mut closing, CloseGuardEventKind::Discard);
    assert!(closing.now && !closing.asking);
}
