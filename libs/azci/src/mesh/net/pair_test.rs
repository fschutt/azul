use super::*;
use crate::mesh::net::keys::Identity;

/// What a joiner would send to `member`, signed with its own key.
fn asking_of(joiner: &Identity, member: &Identity, name: &str) -> Asking {
    let mut asking = Asking {
        about: About::this_machine(name),
        keys: joiner.verify.clone(),
        joiner_dial: joiner.dial(),
        member_id: member.id(),
        member_dial: member.dial(),
        bind: [7; 32],
        nonce_j: nonce().unwrap(),
        nonce_m: nonce().unwrap(),
        sig: Vec::new(),
    };
    asking.sig = keys::sign(joiner, DOMAIN_JOIN, &asking.transcript().bytes()).unwrap();
    asking
}

fn machine() -> Identity {
    Identity::generate().unwrap()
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
    let (joiner, member, other) = (machine(), machine(), machine());
    let transcript = asking_of(&joiner, &member, "mac").transcript();
    let digits = transcript.digits();
    assert_eq!(digits.len(), 6);
    assert!(digits.chars().all(|c| c.is_ascii_digit()));
    assert_eq!(digits, transcript.clone().digits(), "the same transcript, the same digits");
    // every part of it is covered
    let changes: [&dyn Fn(&mut Transcript); 7] = [
        &|t| t.joiner_id = other.id(),
        &|t| t.member_id = other.id(),
        &|t| t.joiner_dial = other.dial(),
        &|t| t.member_dial = other.dial(),
        &|t| t.bind[31] ^= 1,
        &|t| t.nonce_j[0] ^= 1,
        &|t| t.nonce_m[15] ^= 1,
    ];
    for (at, change) in changes.iter().enumerate() {
        let mut changed = transcript.clone();
        change(&mut changed);
        assert_ne!(transcript.bytes(), changed.bytes(), "{at}");
    }
    assert_eq!(show_digits("123456"), "123 456");
    let fp = fingerprint(&joiner.id());
    assert_eq!(fp.split('-').count(), 5);
    assert!(fp.split('-').all(|g| g.len() == 4 && g.chars().all(|c| c.is_ascii_hexdigit())));
    assert_ne!(fp, fingerprint(&other.id()));
    assert_ne!(owner_fingerprint(&joiner.verify), owner_fingerprint(&other.verify));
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
    let (joiner, member) = (machine(), machine());
    let asking = asking_of(&joiner, &member, "mac");
    asking.verify().unwrap();
    assert_eq!(asking.fingerprint(), fingerprint(&joiner.id()));
    let as_member = asking.member();
    assert_eq!((as_member.id, as_member.role, as_member.dial), (joiner.id(), Role::Member, Some(joiner.dial())));
    let mut changed = asking.clone();
    changed.nonce_m = nonce().unwrap();
    assert!(changed.verify().is_err(), "a changed nonce is not what was signed");
    let mut other_member = asking.clone();
    other_member.member_id = machine().id();
    assert!(other_member.verify().is_err(), "the request was made to another machine");
    let mut other_link = asking.clone();
    other_link.bind = [8; 32];
    assert!(other_link.verify().is_err(), "the request was made on another connection");
    let mut elsewhere = asking.clone();
    elsewhere.joiner_dial = machine().dial();
    assert!(elsewhere.verify().is_err(), "nobody makes the others dial another place");
    let again = Asking::from_json(&asking.to_json()).unwrap();
    again.verify().unwrap();
    assert_eq!(again.code(), asking.code());
}

#[test]
fn the_founder_reads_a_relay_again_and_finds_what_was_altered() {
    let (joiner, member) = (machine(), machine());
    let sender = Member::of(&member, "box", Role::Member);
    let asking = asking_of(&joiner, &member, "mac");
    let (ask, code, fp) = (asking.to_json(), asking.code(), asking.fingerprint());
    let read = read_relay(&ask, &code, &fp, &sender).unwrap();
    assert_eq!((read.code(), read.fingerprint()), (code.clone(), fp.clone()), "forwarded unchanged: the same two");

    // the relay says another machine forwarded it than the one that was asked, or the list has that one at another place
    let other = Member::of(&machine(), "box", Role::Member);
    assert!(read_relay(&ask, &code, &fp, &other).unwrap_err().contains("another machine"));
    assert!(read_relay(&ask, &code, &fp, &Member { dial: other.dial, ..sender.clone() }).unwrap_err().contains("another machine"));

    // the relay changes the code or the fingerprint it names
    assert!(read_relay(&ask, "000 0000", &fp, &sender).unwrap_err().contains("altered"));
    assert!(read_relay(&ask, &code, "0000-0000-0000-0000-0000", &sender).unwrap_err().contains("altered"));

    // the relay puts its own keys in the request: the joiner's signature does not verify with them
    let thief = machine();
    let mut swapped = ask.clone();
    swapped["keys"] = json!(thief.keys_hex());
    assert!(read_relay(&swapped, &code, &fp, &sender).is_err());

    // the relay swaps the whole joiner for a machine of its own and signs for it: that passes every check the founder can
    // make, and shows the founder another fingerprint than the one on the screen of the real joiner
    let forged = asking_of(&thief, &member, "mac");
    let shown = read_relay(&forged.to_json(), &forged.code(), &forged.fingerprint(), &sender).unwrap();
    assert_ne!(shown.fingerprint(), asking.fingerprint());
}

#[test]
fn a_joined_list_must_have_this_machine_and_the_one_that_was_asked() {
    use crate::mesh::net::{members, scratch, util::Home};
    let keep = scratch("pair-joined");
    let home = Home::at(keep.to_path_buf());
    let owner = keys::Owner::generate().unwrap();
    let (founder, me, other) = (machine(), machine(), machine());
    let (network, alone) = members::found(&home, &owner, &founder, "pc", "home").unwrap();
    assert!(check_joined(&alone, &me, &founder.id(), founder.dial()).is_err(), "this machine is not in it");
    let (_, view) = network.add(&owner, &Member::of(&me, "mac", Role::Member)).unwrap();
    check_joined(&view, &me, &founder.id(), founder.dial()).unwrap();
    assert!(check_joined(&view, &me, &other.id(), founder.dial()).is_err(), "the machine that was asked is not in the list");
    assert!(check_joined(&view, &me, &founder.id(), other.dial()).is_err(), "the list has it at another place");
}
