use azlin_client::{first::App, NoLink};
use azul_appkit::l10n::t_text;

use super::*;

/// A storage of somebody else that calls itself Azlin, in any spelling, is refused before the person sees a question.
#[test]
fn a_storage_cannot_call_itself_azlin_or_like_one_that_is_here() {
    let here = ["Nordlicht Storage"];
    for name in ["Azlin", "AZLIN Storage", "Аzlin", "Az1in", "Nordlicht Storage", "nordIicht st0rage", "nilzA\u{202e}", "", " "] {
        assert!(!may_use(name, &here), "{name}");
    }
    for name in ["Müller & Söhne", "Home server", "Nordlicht"] {
        assert!(may_use(name, &here), "{name}");
    }
}

/// Each reason has words of its own in the list of texts: one without them would show its key.
#[test]
fn every_fault_has_words() {
    let faults = [
        Fault::Text(NotRead::OtherText),
        Fault::Text(NotRead::NoRoot),
        Fault::OtherApp(App::Meet),
        Fault::PosesAs("Azlin".to_string()),
        Fault::NotDone(NotDone::NoNode(NoLink::Silent)),
        Fault::NotDone(NotDone::Map(NoMap::NotSigned)),
        Fault::NotDone(NotDone::Stopped),
    ];
    for fault in &faults {
        let text = t_text(&words_of(fault));
        assert!(!text.is_empty() && !text.contains("azdrive-"), "{fault:?}: {text}");
    }
}
