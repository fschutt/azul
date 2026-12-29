use super::*;

struct Pair {
    machine: Identity,
    sender: Identity,
}

fn pair() -> Pair {
    Pair { machine: Identity::generate().unwrap(), sender: Identity::generate().unwrap() }
}

/// The key and the signature of an answer.
fn parts(answer: &Said) -> (String, String) {
    match answer {
        Said::SealKey { key, sig } => (key.clone(), sig.clone()),
        other => panic!("{other:?}"),
    }
}

const NONCE: &str = "00112233445566778899aabbccddeeff";
const PACK: &[u8] = b"TOKEN\0very-secret-value\0";

/// A key of the machine for the sender, checked, and the secrets sealed to it.
fn sealed(p: &Pair, keys: &mut Keys) -> (Sealed, Vec<u8>) {
    let (key, sig) = parts(&keys.offer(&p.machine, &p.sender.id_text(), NONCE).unwrap());
    let public = check_key(&key, &sig, &p.sender.id_text(), &p.machine.id_text(), NONCE, &p.machine.verify).unwrap();
    seal_for(&public, &p.sender.id_text(), &p.machine.id_text(), "tree", "spec", PACK).unwrap()
}

#[test]
fn the_machine_opens_the_secrets_once() {
    let (p, mut keys) = (pair(), Keys::default());
    let (what, bytes) = sealed(&p, &mut keys);
    assert!(!bytes.windows(6).any(|w| w == b"secret"), "sealed");
    let open = |keys: &mut Keys| keys.open(&p.machine.id_text(), &p.sender.id_text(), &what, &bytes, "tree", "spec");
    assert_eq!(&open(&mut keys).unwrap()[..], PACK);
    assert!(open(&mut keys).unwrap_err().contains("used once"));
}

#[test]
fn the_secrets_open_for_this_job_and_this_sender_only() {
    let p = pair();
    let other = Identity::generate().unwrap().id_text();
    let (me, machine) = (p.sender.id_text(), p.machine.id_text());
    for (sender, tree, spec) in [(&me, "tree", "other spec"), (&me, "other tree", "spec"), (&other, "tree", "spec")] {
        let mut keys = Keys::default();
        let (what, bytes) = sealed(&p, &mut keys);
        assert!(keys.open(&machine, sender, &what, &bytes, tree, spec).is_err(), "{tree} {spec}");
    }
    let mut keys = Keys::default();
    let (what, mut bytes) = sealed(&p, &mut keys);
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    assert!(keys.open(&machine, &me, &what, &bytes, "tree", "spec").unwrap_err().contains("not the ones"));
}

#[test]
fn a_key_counts_only_when_the_machine_signed_it_for_this_sender_and_nonce() {
    let (p, mut keys) = (pair(), Keys::default());
    let (me, machine) = (p.sender.id_text(), p.machine.id_text());
    let (key, sig) = parts(&keys.offer(&p.machine, &me, NONCE).unwrap());
    assert!(check_key(&key, &sig, &me, &machine, NONCE, &p.machine.verify).is_ok());
    assert!(check_key(&key, &sig, &me, &machine, "ffff2233445566778899aabbccddeeff", &p.machine.verify).is_err(), "another nonce");
    assert!(check_key(&key, &sig, &machine, &machine, NONCE, &p.machine.verify).is_err(), "another sender");
    assert!(check_key(&key, &sig, &me, &machine, NONCE, &p.sender.verify).is_err(), "signed by another machine");
    // a key in the middle: the public key is swapped, the signature stays
    let (other, _) = parts(&keys.offer(&p.machine, &me, NONCE).unwrap());
    assert!(check_key(&other, &sig, &me, &machine, NONCE, &p.machine.verify).is_err());
}

/// The machine that signs and the one that checks each write this text. An azci with the window had another order, and no secret went to a server.
#[test]
fn what_a_machine_signs_about_its_key_is_the_same_text_in_every_build() {
    let public = KemPublic { suite: SUITE, bytes: vec![1, 0xab] };
    let text = format!(r#"{{"key":"01ab","machine":"m","nonce":"n","sender":"s","suite":{},"v":1}}"#, SUITE.0);
    assert_eq!(String::from_utf8(statement("m", "s", "n", &public)).unwrap(), text);
}

#[test]
fn one_sender_holds_a_limited_number_of_keys() {
    let (p, mut keys) = (pair(), Keys::default());
    for _ in 0..MAX_KEYS_PER_MEMBER {
        let _ = parts(&keys.offer(&p.machine, "a", NONCE).unwrap());
    }
    assert!(keys.offer(&p.machine, "a", NONCE).is_err());
    assert!(keys.offer(&p.machine, "b", NONCE).is_ok());
    assert!(keys.offer(&p.machine, "b", "no hex").is_err());
}
