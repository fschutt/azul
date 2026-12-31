use super::*;

/// An app that keeps one order and remembers what it was told.
#[derive(Default)]
struct Fake {
    ask: Option<Ask>,
}

impl PasskeyHost for Fake {
    fn passkey_ask(&mut self) -> Option<&mut Ask> {
        self.ask.as_mut()
    }

    fn confirmed(&mut self, _: &mut CallbackInfo, _: &RefAny, _: PasskeyAnswer) -> Update {
        Update::RefreshDom
    }

    fn without_passkey(&mut self, _: &mut CallbackInfo, _: &RefAny) -> Update {
        Update::RefreshDom
    }

    fn show_again(&mut self, _: &mut CallbackInfo, _: &RefAny) -> Update {
        Update::RefreshDom
    }

    fn cancelled(&mut self, _: &mut CallbackInfo, _: &RefAny) -> Update {
        self.ask = None;
        Update::RefreshDom
    }
}

/// Every end that azul knows.
const ENDS: [PasskeyStatus; 12] = [
    PasskeyStatus::Ok,
    PasskeyStatus::NotAllowed,
    PasskeyStatus::Abort,
    PasskeyStatus::InvalidState,
    PasskeyStatus::NotSupported,
    PasskeyStatus::Security,
    PasskeyStatus::Constraint,
    PasskeyStatus::Type,
    PasskeyStatus::Unknown,
    PasskeyStatus::NotAvailable,
    PasskeyStatus::NoPasskey,
    PasskeyStatus::TimedOut,
];

fn every_reason() -> [NotConfirmed; 7] {
    [
        NotConfirmed::SaidNo,
        NotConfirmed::TimedOut,
        NotConfirmed::NoneHere,
        NotConfirmed::HasOne,
        NotConfirmed::CannotAsk,
        NotConfirmed::NotLetThrough,
        NotConfirmed::Failed("E_FAIL".to_string()),
    ]
}

const EVERY_CHANGE: [AskAgain; 4] = [AskAgain::SomebodyElse, AskAgain::TooOld, AskAgain::CameBack, AskAgain::TooLate];

fn question(challenge: u8) -> PasskeyQuestion {
    PasskeyQuestion { party: "azlin.io".to_string(), challenge: vec![challenge; 32], may_answer: vec![vec![1; 16]] }
}

fn answer() -> PasskeyAnswer {
    PasskeyAnswer { passkey: vec![1; 16], client_data: vec![2], auth_data: vec![3], signature: vec![4] }
}

/// Bob becomes an admin. Without a passkey that counts from tomorrow.
fn can_wait() -> Ask {
    Ask::new(vec!["Bob Weber becomes an admin".to_string()], question(7), Some("tomorrow, 14:00".to_string()))
}

/// Anna deletes her account. The servers do not take that without a passkey.
fn cannot_wait() -> Ask {
    Ask::new(vec!["Your account is deleted".to_string()], question(7), None)
}

/// The same order while the system shows its dialog. The number belongs to no request, so no dialog is there and none is closed.
fn with_the_system(mut ask: Ask) -> Ask {
    ask.stands = Stands::WithTheSystem(Running(RequestId { id: 0 }));
    ask
}

fn has_id(dom: &Dom, id: &str) -> bool {
    dom.root.has_id(AzString::from(id)) || dom.children.as_ref().iter().any(|child| has_id(child, id))
}

/// Which buttons stand below the order, in the order in which they are named here.
fn buttons(ask: &Ask) -> Vec<&'static str> {
    let app = RefAny::new(Fake::default());
    let dom = piece::<Fake>(ask, &app);
    [CANCEL_ID, WITHOUT_ID, CONFIRM_ID, AGAIN_ID].into_iter().filter(|id| has_id(&dom, id)).collect()
}

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(text) = dom.root.node_type.get_text().into_option() {
        out.push(text.as_str().to_string());
    }
    for child in dom.children.as_ref() {
        texts(child, out);
    }
}

fn shown(ask: &Ask) -> Vec<String> {
    let app = RefAny::new(Fake::default());
    let mut out = Vec::new();
    texts(&piece::<Fake>(ask, &app), &mut out);
    out
}

#[test]
fn the_person_said_no_and_no_passkey_here_and_no_passkeys_at_all_are_three_answers() {
    assert_eq!(asked(PasskeyStatus::NotAllowed, ""), Some(Err(NotConfirmed::SaidNo)));
    assert_eq!(asked(PasskeyStatus::NoPasskey, ""), Some(Err(NotConfirmed::NoneHere)));
    assert_eq!(asked(PasskeyStatus::NotAvailable, ""), Some(Err(NotConfirmed::CannotAsk)));
}

#[test]
fn only_an_answer_of_the_system_is_a_yes() {
    for end in ENDS {
        for said in [asked(end, "x"), asked_for_a_new_one(end, "x")] {
            assert_eq!(said == Some(Ok(())), end == PasskeyStatus::Ok, "{end:?}");
        }
    }
}

#[test]
fn a_system_that_does_not_let_the_app_through_says_so() {
    assert_eq!(asked(PasskeyStatus::Security, "not associated"), Some(Err(NotConfirmed::NotLetThrough)));
    assert_eq!(asked_for_a_new_one(PasskeyStatus::Security, "not associated"), Some(Err(NotConfirmed::NotLetThrough)));
}

#[test]
fn a_dialog_that_the_app_has_closed_gives_no_answer() {
    assert_eq!(asked(PasskeyStatus::Abort, ""), None);
    assert_eq!(asked_for_a_new_one(PasskeyStatus::Abort, ""), None);
}

#[test]
fn for_a_new_passkey_nothing_that_can_make_one_is_not_a_missing_passkey() {
    assert_eq!(asked_for_a_new_one(PasskeyStatus::NoPasskey, ""), Some(Err(NotConfirmed::CannotAsk)));
    assert_eq!(asked_for_a_new_one(PasskeyStatus::InvalidState, ""), Some(Err(NotConfirmed::HasOne)));
}

#[test]
fn each_id_stands_behind_its_length() {
    assert_eq!(byte_list(&[vec![9, 8, 7], vec![6]]), vec![0, 3, 9, 8, 7, 0, 1, 6]);
    assert_eq!(byte_list(&[vec![5; 258]])[..3], [1, 2, 5]);
    assert_eq!(byte_list(&[]), Vec::<u8>::new());
}

#[test]
fn the_window_shows_every_line_of_what_is_confirmed() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let _language = crate::l10n::set_locale("en-US");
    let rules = ["New rules", "Links end after 30 days at the latest", "Only admins invite guests"].map(String::from);
    let said = shown(&Ask::new(rules.to_vec(), question(7), None));
    assert_eq!(said.get(..3), Some(rules.as_slice()), "{said:?}");
}

#[test]
fn an_order_that_can_wait_says_from_when_it_counts_and_has_a_button_for_that() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let _language = crate::l10n::set_locale("en-US");
    let said = shown(&can_wait());
    assert!(said.iter().any(|t| t.contains("tomorrow, 14:00")), "{said:?}");
    assert_eq!(buttons(&can_wait()), [CANCEL_ID, WITHOUT_ID, CONFIRM_ID]);
}

#[test]
fn an_order_that_cannot_wait_has_no_way_without_a_passkey() {
    assert_eq!(buttons(&cannot_wait()), [CANCEL_ID, CONFIRM_ID]);
    for why in every_reason() {
        let mut ask = cannot_wait();
        ask.stands = Stands::Not(why.clone());
        assert!(!buttons(&ask).contains(&WITHOUT_ID), "{why:?}");
    }
}

#[test]
fn while_the_system_asks_or_the_app_sends_there_is_only_cancel() {
    assert_eq!(buttons(&with_the_system(can_wait())), [CANCEL_ID]);
    let mut sent = can_wait();
    sent.stands = Stands::Sent;
    assert_eq!(buttons(&sent), [CANCEL_ID]);
}

#[test]
fn a_computer_that_cannot_ask_offers_no_second_try_and_the_order_can_still_wait() {
    for why in [NotConfirmed::CannotAsk, NotConfirmed::NotLetThrough] {
        let mut ask = can_wait();
        ask.stands = Stands::Not(why.clone());
        assert_eq!(buttons(&ask), [CANCEL_ID, WITHOUT_ID], "{why:?}");
    }
}

#[test]
fn after_a_no_she_can_try_again() {
    for why in [NotConfirmed::SaidNo, NotConfirmed::TimedOut, NotConfirmed::NoneHere] {
        let mut ask = with_the_system(can_wait());
        assert_eq!(ask.hears(&[7; 32], Err(why.clone())), Heard::No);
        assert_eq!(buttons(&ask), [CANCEL_ID, WITHOUT_ID, CONFIRM_ID], "{why:?}");
        assert_eq!(ask.confirm_key(), Some("kit-passkey-try-again"));
    }
}

#[test]
fn an_answer_that_came_too_late_is_never_sent_without_showing_the_order_again() {
    for why in EVERY_CHANGE {
        let mut ask = can_wait();
        ask.over(why);
        assert_eq!(buttons(&ask), [CANCEL_ID, AGAIN_ID], "{why:?}");
    }
}

#[test]
fn a_yes_goes_to_the_app_once() {
    let mut ask = with_the_system(can_wait());
    assert_eq!(ask.hears(&[7; 32], Ok(answer())), Heard::Yes(answer()));
    assert_eq!(ask.hears(&[7; 32], Ok(answer())), Heard::ForAnother);
}

#[test]
fn a_yes_to_one_order_does_not_confirm_another_one() {
    let mut ask = with_the_system(can_wait());
    assert_eq!(ask.hears(&[8; 32], Ok(answer())), Heard::ForAnother);
    assert!(matches!(ask.stands, Stands::WithTheSystem(_)), "the order still waits for its own answer");
}

#[test]
fn a_yes_that_nobody_has_asked_for_confirms_nothing() {
    assert_eq!(can_wait().hears(&[7; 32], Ok(answer())), Heard::ForAnother);
}

#[test]
fn a_passkey_of_another_account_can_be_changed_for_the_right_one() {
    let mut ask = can_wait();
    ask.stands = Stands::Sent;
    ask.another_passkey();
    assert_eq!(buttons(&ask), [CANCEL_ID, WITHOUT_ID, CONFIRM_ID]);
}

#[test]
fn every_answer_has_words_of_its_own_in_both_languages() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let mut said = Vec::new();
    for locale in ["en-US", "de-DE"] {
        let _language = crate::l10n::set_locale(locale);
        said.extend(every_reason().iter().map(not_confirmed));
        said.extend(EVERY_CHANGE.map(ask_again));
        said.extend(["kit-passkey-another", "kit-passkey-waits", "kit-passkey-confirm", "kit-passkey-try-again"].map(t));
        said.extend(["kit-passkey-without", "kit-passkey-show-again"].map(t));
        said.push(t_args("kit-passkey-without-when", &[("when", Arg::from("14:00"))]));
    }
    assert!(!said.iter().any(|words| words.contains("kit-passkey")), "a key without words: {said:?}");
    let all = said.len();
    said.sort();
    said.dedup();
    assert_eq!(said.len(), all, "two answers have the same words: {said:?}");
}

#[test]
fn the_text_of_the_system_does_not_stand_in_the_window() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let _language = crate::l10n::set_locale("en-US");
    let mut ask = with_the_system(can_wait());
    assert_eq!(ask.hears(&[7; 32], Err(NotConfirmed::Failed("ASAuthorizationError 1004".to_string()))), Heard::No);
    assert!(!shown(&ask).iter().any(|t| t.contains("1004")));
}
