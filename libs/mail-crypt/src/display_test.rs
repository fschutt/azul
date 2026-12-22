use super::*;
use crate::fake::FakeEngine;

fn section(encrypted: bool, signature: Signature) -> Section {
    Section { content: Content::Message(crate::secret::SecretBytes::new(Vec::new())), encrypted, signature, has_fields: false, other_sender: false, names_sender: false, only_outside: Vec::new() }
}

#[test]
fn a_message_with_an_encrypted_part_switches_everything_off() {
    let off = Rules::from_outside(Look { encrypted: true, signed: false });
    assert_eq!(
        off,
        Rules {
            remote: Remote::SecondStep,
            forms: false,
            fetch_ahead: false,
            answers_by_itself: false,
            quote: Quote::Nothing,
            answer_encrypted: true,
            keep_text: false
        }
    );
    let plain = Reading { sections: vec![section(false, Signature::None)], ..Reading::default() };
    assert_eq!(Rules::of(&plain, Look { encrypted: true, signed: false }), off, "what the look saw counts although no section is encrypted");
}

#[test]
fn a_quote_needs_one_opened_section_of_the_sender() {
    let cert = FakeEngine::key(1, "Ada <ada@example.org>").cert;
    let quote = |sections| Rules::of(&Reading { sections, ..Reading::default() }, Look::default()).quote;
    assert_eq!(quote(vec![section(true, Signature::Sender(cert.clone()))]), Quote::All);
    let named = |signature: Signature| Section { names_sender: true, ..section(true, signature) };
    assert_eq!(quote(vec![named(Signature::None)]), Quote::All, "unsigned, but the sender stands inside");
    assert_eq!(quote(vec![named(Signature::UnknownKey(None))]), Quote::All);
    // Sent on as a whole by somebody who cannot read it: nothing inside says that it is his.
    assert_eq!(quote(vec![section(true, Signature::None)]), Quote::Nothing);
    assert_eq!(quote(vec![section(true, Signature::UnknownKey(None))]), Quote::Nothing);
    assert_eq!(quote(vec![named(Signature::Bad)]), Quote::Nothing);
    assert_eq!(quote(vec![section(true, Signature::Other(cert))]), Quote::Nothing);
    assert_eq!(quote(vec![section(true, Signature::Bad)]), Quote::Nothing);
    assert_eq!(quote(vec![section(true, Signature::None), section(false, Signature::None)]), Quote::Nothing);
    assert_eq!(quote(vec![Section { other_sender: true, ..section(true, Signature::None) }]), Quote::Nothing);
    assert_eq!(quote(vec![section(false, Signature::None)]), Quote::All);
}

#[test]
fn the_worst_signature_speaks_for_the_message() {
    let cert = FakeEngine::key(1, "Ada <ada@example.org>").cert;
    let own = [OwnKey { cert: cert.clone(), address: "ada@example.org".into(), saved: false }];
    let sender = Some(String::from("ada@example.org"));
    let reading = Reading {
        sections: vec![section(false, Signature::Sender(cert)), section(false, Signature::Bad)],
        sender: sender.clone(),
        ..Reading::default()
    };
    assert_eq!(bar(&reading, &KeyBook::default(), &own).unwrap().seal, Seal::NotValid);
    let good = Reading { sections: reading.sections.into_iter().take(1).collect(), sender, ..Reading::default() };
    assert_eq!(bar(&good, &KeyBook::default(), &own).unwrap().seal, Seal::Signed { address: "ada@example.org".into(), verified: true });
}

/// Mallory's key names Ada too, as every key can. It is known, compared and trusted as Mallory's.
#[test]
fn a_key_with_a_second_name_does_not_speak_for_that_name() {
    let mallory = FakeEngine::key(9, "Mallory <mallory@example.com>\nAda <ada@example.org>").cert;
    assert!(mallory.has_address("ada@example.org"));
    let limits = crate::Limits::default();
    let mut book = KeyBook::default();
    book.offer("mallory@example.com", &mallory, crate::keybook::Source::Import, 1, &FakeEngine, &limits).unwrap();
    book.verify("mallory@example.com", &mallory.fingerprint, 1);
    let said = |signature: Signature, book: &KeyBook| seal_of(&signature, Some("ada@example.org"), book, &[]);
    let id = mallory.fingerprint.key_id();
    assert_eq!(said(Signature::Sender(mallory.clone()), &book), Seal::UnknownKey(Some(id)));
    // Everything that is said names the contact the key belongs to.
    assert_eq!(said(Signature::Other(mallory.clone()), &book), Seal::Other { address: "mallory@example.com".into() });
    assert_eq!(said(Signature::Expired(mallory.clone()), &KeyBook::default()), Seal::Expired { address: id.hex() });
    let ada = FakeEngine::key(1, "Ada <ada@example.org>").cert;
    book.offer("ada@example.org", &ada, crate::keybook::Source::Import, 1, &FakeEngine, &limits).unwrap();
    assert_eq!(said(Signature::Sender(mallory.clone()), &book), Seal::KeyChanged { address: "ada@example.org".into(), key: mallory.fingerprint });
}

/// Whoever made a key wrote the addresses into it. An own key that came from a file signs for its one address only.
#[test]
fn an_own_key_does_not_sign_for_the_others_it_names() {
    let mut cert = FakeEngine::key(1, "Ada <ada@example.org>").cert;
    cert.user_ids.insert(0, "Boss <boss@example.org>".into());
    let own = [OwnKey { cert: cert.clone(), address: "ada@example.org".into(), saved: false }];
    let book = KeyBook::default();
    let said = |signature: Signature, sender: &str| seal_of(&signature, Some(sender), &book, &own);
    assert_eq!(said(Signature::Sender(cert.clone()), "ada@example.org"), Seal::Signed { address: "ada@example.org".into(), verified: true });
    assert!(matches!(said(Signature::Sender(cert.clone()), "boss@example.org"), Seal::UnknownKey(_)));
    assert_eq!(said(Signature::Other(cert), "boss@example.org"), Seal::Other { address: "ada@example.org".into() });
}
