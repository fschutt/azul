use super::*;
use crate::mesh::net::keys::Identity;

/// What a joiner would send to the member `member_id`, signed with its own key.
fn asking_of(joiner: &Identity, member_id: [u8; 32], name: &str) -> Asking {
    let (nonce_j, nonce_m) = (nonce().unwrap(), nonce().unwrap());
    let transcript = Transcript { joiner_id: *joiner.id().as_bytes(), member_id, joiner_keys: joiner.verify.to_bytes(), nonce_j, nonce_m };
    let sig = keys::sign(joiner, DOMAIN_JOIN, &transcript.bytes()).unwrap();
    Asking {
        about: About::this_machine(name),
        suite: joiner.verify.suite.0,
        keys: joiner.verify.to_bytes(),
        joiner_id: transcript.joiner_id,
        member_id,
        nonce_j,
        nonce_m,
        sig,
    }
}

#[test]
fn what_a_machine_says_about_itself_is_cleaned_and_capped() {
    let about = About::from_json(&json!({"name": "mac\u{1b}[31m book", "os": "x".repeat(500), "arch": "a\nb", "azci": 7}));
    assert!(about.name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)), "{:?}", about.name);
    assert_eq!(about.os.len(), MAX_ABOUT);
    assert_eq!(about.arch, "ab");
    assert_eq!(about.azci, "?", "a field that is no text is a question mark");
    assert_eq!(About::from_json(&json!({})).name, "machine");
}

#[test]
fn the_digits_and_the_fingerprint_have_their_shape_and_follow_the_data() {
    let transcript = Transcript { joiner_id: [1; 32], member_id: [2; 32], joiner_keys: vec![3; 40], nonce_j: [4; 16], nonce_m: [5; 16] };
    let digits = transcript.digits();
    assert_eq!(digits.len(), 6);
    assert!(digits.chars().all(|c| c.is_ascii_digit()));
    assert_eq!(digits, transcript.clone().digits(), "the same transcript, the same digits");
    let mut other = transcript.clone();
    other.nonce_m = [6; 16];
    assert_ne!(transcript.bytes(), other.bytes());
    assert_eq!(show_digits("123456"), "123 456");
    let fp = fingerprint(&[1; 32], &[3; 40]);
    assert_eq!(fp.split('-').count(), 5);
    assert!(fp.split('-').all(|g| g.len() == 4 && g.chars().all(|c| c.is_ascii_hexdigit())));
    assert_ne!(fp, fingerprint(&[2; 32], &[3; 40]));
    assert_ne!(fp, fingerprint(&[1; 32], &[4; 40]));
    assert_ne!(owner_fingerprint(&"ab".repeat(20)), owner_fingerprint(&"ac".repeat(20)));
}

#[test]
fn the_commitment_binds_the_nonce() {
    let (a, b) = (nonce().unwrap(), nonce().unwrap());
    assert_ne!(a, b);
    assert_eq!(commit_of(&a), commit_of(&a));
    assert_ne!(commit_of(&a), commit_of(&b));
}

#[test]
fn a_request_is_signed_by_the_keys_it_names() {
    let (joiner, member) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let asking = asking_of(&joiner, *member.id().as_bytes(), "mac");
    asking.verify().unwrap();
    assert_eq!(asking.fingerprint(), fingerprint(&asking.joiner_id, &asking.keys));
    assert_eq!(asking.device().id, joiner.id_hex());
    assert_eq!(asking.device().role, ROLE_MEMBER);
    let mut changed = asking.clone();
    changed.nonce_m = nonce().unwrap();
    assert!(changed.verify().is_err(), "a changed nonce is not what was signed");
    let mut other_member = asking.clone();
    other_member.member_id = [9; 32];
    assert!(other_member.verify().is_err(), "the request was made to another machine");
    let again = Asking::from_json(&asking.to_json()).unwrap();
    again.verify().unwrap();
    assert_eq!(again.code(), asking.code());
}

#[test]
fn the_founder_reads_a_relay_again_and_finds_what_was_altered() {
    let (joiner, member) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let member_id = *member.id().as_bytes();
    let asking = asking_of(&joiner, member_id, "mac");
    let message = relay_message(&asking);
    let read = read_relay(&message, &member_id).unwrap();
    assert_eq!((read.code(), read.fingerprint()), (asking.code(), asking.fingerprint()), "forwarded unchanged: the same two");

    // the relay says another machine forwarded it than the one that was asked
    assert!(read_relay(&message, &[7; 32]).unwrap_err().contains("another machine"));

    // the relay changes the code or the fingerprint it names
    let mut altered = message.clone();
    altered["code"] = json!("000 000");
    assert!(read_relay(&altered, &member_id).unwrap_err().contains("altered"));
    let mut altered = message.clone();
    altered["fp"] = json!("0000-0000-0000-0000-0000");
    assert!(read_relay(&altered, &member_id).unwrap_err().contains("altered"));

    // the relay puts its own keys in the request: the joiner's signature does not cover them
    let thief = Identity::generate().unwrap();
    let mut swapped = message.clone();
    swapped["ask"]["keys"] = json!(hex(&thief.verify.to_bytes()));
    assert!(read_relay(&swapped, &member_id).is_err());

    // the relay swaps the whole joiner for a machine of its own and signs for it: that passes every check the founder can
    // make, and shows the founder another fingerprint than the one on the screen of the real joiner
    let forged = relay_message(&asking_of(&thief, member_id, "mac"));
    let shown = read_relay(&forged, &member_id).unwrap();
    assert_ne!(shown.fingerprint(), asking.fingerprint());
}

#[test]
fn a_joined_list_must_have_this_machine_and_the_one_that_was_asked() {
    let owner = keys::Owner::generate().unwrap();
    let (founder, me) = (Identity::generate().unwrap(), Identity::generate().unwrap());
    let mut list = super::super::devices::List::new(&owner, &founder, "pc");
    assert!(check_joined(&list, &me, &founder.id_hex()).is_err(), "this machine is not in it");
    list.add(Device::of(&me, "mac", ROLE_MEMBER)).unwrap();
    check_joined(&list, &me, &founder.id_hex()).unwrap();
    assert!(check_joined(&list, &me, &"00".repeat(32)).is_err(), "the machine that was asked is not in it");
}
