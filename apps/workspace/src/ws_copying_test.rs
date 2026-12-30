//! What the window says about a copy, and when.

use azul::dom::CopyRefusal;
use azul_appkit::azlin_config::UpdatesSection;

use super::*;

const REFUSED: CopyAnswer = CopyAnswer::Refused(CopyRefusal::System);

fn manager() -> Manager {
    Manager::for_test(std::path::PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), UpdatesSection::default())
}

fn notice(m: &Manager) -> Option<&str> {
    m.ws.notice.as_ref().map(|words| words.key.as_str())
}

#[test]
fn a_notice_says_copied_only_when_the_clipboard_has_it() {
    let effect = Effect::CopySays("the ticket".to_string(), Words::new("azworkspace-port25-copied"));
    for (answer, says) in [
        (CopyAnswer::Accepted, "azworkspace-port25-copied"),
        (CopyAnswer::AcceptedUnmarked, "kit-clip-unmarked"),
        (REFUSED, "kit-clip-refused"),
        (CopyAnswer::Refused(CopyRefusal::Content), "kit-clip-cannot"),
        (CopyAnswer::NotKnown, "kit-clip-not-known"),
    ] {
        let mut m = manager();
        m.ws.notice = None;
        let what = copy_of(&effect).expect("a copy");
        m.copies(what.clone());
        assert_eq!(notice(&m), None);
        m.copy_answered(what, answer);
        assert_eq!(notice(&m), Some(says));
    }
}

#[test]
fn a_copy_without_words_of_its_own_is_heard_of_only_when_it_went_wrong() {
    let mut m = manager();
    m.ws.notice = None;
    let what = copy_of(&Effect::Copy("a row".to_string())).expect("a copy");
    m.copy_answered(what.clone(), CopyAnswer::Accepted);
    assert_eq!(notice(&m), None);
    m.copy_answered(what, REFUSED);
    assert_eq!(notice(&m), Some("kit-clip-refused"));
    assert_eq!(copy_of(&Effect::Save), None);
}

#[test]
fn the_page_of_the_package_manager_keeps_the_answer_until_the_next_copy() {
    let mut m = manager();
    m.copy_answered(Copied::Command, REFUSED);
    assert_eq!((m.wizard.copied, m.ws.copy_answer), (Some(REFUSED), Some(REFUSED)));
    m.copies(Copied::Quietly);
    assert_eq!(m.ws.copy_answer, None, "a sheet does not show the answer to the copy before");
}
