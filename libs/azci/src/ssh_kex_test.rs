//! The key exchanges ssh offers a node: the post-quantum ones only, the flag that adds the classical default after them, and the
//! lines that say what happened.

use super::*;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_string()).collect()
}

#[test]
fn the_post_quantum_exchanges_come_in_the_order_of_azlin_crypto_mlkem_first() {
    let all = option(&[], false).unwrap().unwrap();
    assert_eq!(all, "KexAlgorithms=mlkem768x25519-sha256,sntrup761x25519-sha512,sntrup761x25519-sha512@openssh.com");
    assert!(is_post_quantum("mlkem768x25519-sha256") && is_post_quantum("sntrup761x25519-sha512"));
    assert!(!is_post_quantum("curve25519-sha256"));
}

#[test]
fn ssh_is_offered_only_the_post_quantum_exchanges_it_knows() {
    let known = names(&["curve25519-sha256", "sntrup761x25519-sha512@openssh.com", "diffie-hellman-group14-sha256"]);
    assert_eq!(option(&known, false).unwrap().as_deref(), Some("KexAlgorithms=sntrup761x25519-sha512@openssh.com"));
    let why = option(&names(&["curve25519-sha256"]), false).unwrap_err();
    assert!(why.contains("mlkem768x25519-sha256") && why.contains(FLAG), "{why}");
}

#[test]
fn the_flag_puts_the_post_quantum_exchanges_in_front_of_the_classical_default() {
    let known = names(&["curve25519-sha256", "mlkem768x25519-sha256"]);
    assert_eq!(option(&known, true).unwrap().as_deref(), Some("KexAlgorithms=^mlkem768x25519-sha256"));
    // an ssh that knows no post-quantum exchange keeps its default with the flag
    assert_eq!(option(&names(&["curve25519-sha256"]), true).unwrap(), None);
    let kex = Kex { allow_classical: true, known: Some(names(&["curve25519-sha256"])) };
    assert_eq!(kex.ssh_option(), None);
}

#[test]
fn a_node_whose_exchanges_were_not_asked_for_is_given_every_post_quantum_name() {
    assert_eq!(Kex::default().ssh_option(), option(&[], false).unwrap());
    // a strict node on an ssh without them is given the names, and ssh refuses to start: never the classical default
    let strict = Kex { allow_classical: false, known: Some(names(&["curve25519-sha256"])) };
    assert_eq!(strict.ssh_option(), option(&[], false).unwrap());
}

#[test]
fn the_names_of_ssh_q_kex_are_read_one_per_line() {
    let read = parse_query("curve25519-sha256\nmlkem768x25519-sha256\n\nnot a name\nsntrup761x25519-sha512@openssh.com\n");
    assert_eq!(read, names(&["curve25519-sha256", "mlkem768x25519-sha256", "sntrup761x25519-sha512@openssh.com"]));
}

#[test]
fn the_exchange_used_and_the_one_line_for_a_classical_one() {
    let log = "debug1: Connecting to box port 22.\ndebug1: kex: algorithm: curve25519-sha256\ndebug1: kex: host key algorithm: ssh-ed25519\n";
    assert_eq!(negotiated(log).as_deref(), Some("curve25519-sha256"));
    let line = classical_line("box", negotiated(log).as_deref()).unwrap();
    assert!(line.contains("node box") && line.contains("curve25519-sha256") && line.contains(FLAG), "{line}");
    assert_eq!(classical_line("box", Some("mlkem768x25519-sha256")), None);
    assert_eq!(classical_line("box", None), None);
}

#[test]
fn a_node_without_a_post_quantum_exchange_is_a_sentence_with_its_offer_and_the_flag() {
    let stderr = "debug1: Connecting to 203.0.113.7 port 22.\nUnable to negotiate with 203.0.113.7 port 22: no matching key exchange method found. Their offer: curve25519-sha256,diffie-hellman-group14-sha256\n";
    let why = failure("me@box", stderr);
    assert!(why.starts_with("me@box offers no post-quantum key exchange (it offers: curve25519-sha256,diffie-hellman-group14-sha256)"), "{why}");
    assert!(why.contains(FLAG), "{why}");
    assert_eq!(failure("me@box", "debug1: a\nme@box: Permission denied (publickey).\n"), "ssh to me@box failed: me@box: Permission denied (publickey).");
    assert_eq!(failure("me@box", ""), "ssh to me@box failed");
}

#[test]
fn a_node_keeps_the_flag_in_its_file() {
    use crate::node::Node;
    let plain = Node::parse("n", "login=me@box\nport=22\nkey=/k\n").unwrap();
    assert!(!plain.kex.allow_classical && !plain.to_text().contains("kex="));
    let classical = Node { kex: Kex { allow_classical: true, known: None }, ..plain };
    let text = classical.to_text();
    assert!(text.contains("kex=classical\n"), "{text}");
    assert_eq!(Node::parse("n", &text), Some(classical));
}
