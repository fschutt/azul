//! The key exchange rule: which names are offered, in which order, what an exception changes, and
//! how the answer of a server and the log of ssh are read.

use crate::{
    limits::Limits,
    policy::{choose_kex, classical_line, cli_kex, is_strong, negotiated_kex, parse_kex_query, their_offer, peer_rule, used_words, KexList, RULE_SECONDS, STRONG_KEX},
};

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| (*n).to_string()).collect()
}

#[test]
fn the_strong_list_starts_with_the_hybrid_of_mlkem_and_ends_with_the_old_sntrup_name() {
    assert_eq!(STRONG_KEX[0], "mlkem768x25519-sha256");
    assert_eq!(STRONG_KEX.last().copied(), Some("sntrup761x25519-sha512@openssh.com"));
    assert!(STRONG_KEX.iter().all(|n| is_strong(n)));
    assert!(!is_strong("curve25519-sha256"));
}

#[test]
fn the_offer_is_the_strong_names_this_ssh_knows_in_the_order_of_the_list() {
    let local = names(&["curve25519-sha256", "sntrup761x25519-sha512@openssh.com", "mlkem768x25519-sha256"]);
    let list = choose_kex(&local, None, 0).unwrap();
    assert_eq!(list.names, names(&["mlkem768x25519-sha256", "sntrup761x25519-sha512@openssh.com"]));
    assert!(!list.then_default);
    assert_eq!(list.option().as_deref(), Some("KexAlgorithms=mlkem768x25519-sha256,sntrup761x25519-sha512@openssh.com"));
}

#[test]
fn when_ssh_cannot_say_what_it_knows_every_strong_name_is_offered() {
    let list = choose_kex(&[], None, 0).unwrap();
    assert_eq!(list.names.len(), STRONG_KEX.len());
}

#[test]
fn an_ssh_that_knows_no_strong_exchange_is_refused_unless_an_exception_holds() {
    let old = names(&["curve25519-sha256", "diffie-hellman-group14-sha256"]);
    assert_eq!(choose_kex(&old, None, 0).unwrap_err().key, "azworkspace-ssh-local-no-pq-kex");
    let rule = peer_rule("mail.example.org", &[], "an old appliance", "anna", 100, &Limits::default()).unwrap();
    let list = choose_kex(&old, Some(&rule), 101).unwrap();
    assert!(list.names.is_empty() && list.then_default);
    assert_eq!(list.option(), None, "ssh uses its own default list");
}

#[test]
fn an_exception_puts_the_strong_names_first_and_then_what_it_allows() {
    let local = names(&["curve25519-sha256", "mlkem768x25519-sha256"]);
    let named = peer_rule("mail.example.org", &names(&["curve25519-sha256"]), "the provider's box", "anna", 0, &Limits::default()).unwrap();
    let list = choose_kex(&local, Some(&named), 1).unwrap();
    assert_eq!(list.option().as_deref(), Some("KexAlgorithms=mlkem768x25519-sha256,curve25519-sha256"));
    // a name this ssh does not know is not offered
    let unknown = peer_rule("mail.example.org", &names(&["diffie-hellman-group1-sha1"]), "very old", "anna", 0, &Limits::default()).unwrap();
    assert_eq!(choose_kex(&local, Some(&unknown), 1).unwrap().option().as_deref(), Some("KexAlgorithms=mlkem768x25519-sha256"));
    // with no names the default list follows the strong ones: the `^` form of ssh
    let open = peer_rule("mail.example.org", &[], "unknown box", "anna", 0, &Limits::default()).unwrap();
    assert_eq!(choose_kex(&local, Some(&open), 1).unwrap().option().as_deref(), Some("KexAlgorithms=^mlkem768x25519-sha256"));
}

#[test]
fn an_exception_ends_after_ninety_days_and_then_the_server_is_refused_again() {
    let old = names(&["curve25519-sha256"]);
    let rule = peer_rule("mail.example.org", &[], "old box", "anna", 1_000, &Limits::default()).unwrap();
    assert_eq!(rule.expires_at, 1_000 + RULE_SECONDS);
    assert_eq!(RULE_SECONDS, 90 * 24 * 3600);
    assert!(rule.active(1_000 + RULE_SECONDS - 1));
    assert!(!rule.active(1_000 + RULE_SECONDS));
    assert!(choose_kex(&old, Some(&rule), 1_000 + RULE_SECONDS - 1).is_ok());
    assert_eq!(choose_kex(&old, Some(&rule), 1_000 + RULE_SECONDS).unwrap_err().key, "azworkspace-ssh-local-no-pq-kex");
}

#[test]
fn an_exception_needs_a_reason_and_real_names() {
    let limits = Limits::default();
    assert_eq!(peer_rule("mail.example.org", &[], "   ", "anna", 0, &limits).unwrap_err().key, "azworkspace-rule-reason");
    let words = peer_rule("mail.example.org", &names(&["bad name,other"]), "why", "anna", 0, &limits).unwrap_err();
    assert_eq!((words.key.as_str(), words.get("name")), ("azworkspace-rule-name", Some("bad name,other")));
    let rule = peer_rule("mail.example.org", &[], "  because  ", "  anna ", 5, &limits).unwrap();
    assert_eq!((rule.reason.as_str(), rule.set_by.as_str(), rule.set_at), ("because", "anna", 5));
}

#[test]
fn an_exception_is_the_rule_of_azul_crypto_for_that_server_and_is_kept_in_the_form_of_the_old_files() {
    let rule = peer_rule("mail.example.org", &names(&["curve25519-sha256"]), "old box", "anna", 7, &Limits::default()).unwrap();
    assert_eq!((rule.peer.as_str(), rule.names.as_slice()), ("mail.example.org", names(&["curve25519-sha256"]).as_slice()));
    let json = serde_json::to_value(&rule).unwrap();
    assert_eq!(json["allow"], serde_json::json!(["curve25519-sha256"]), "the member is still called allow");
    // a file written before the rule had a server name reads with an empty one
    let old = r#"{"allow":[],"reason":"old box","set_by":"anna","set_at":1,"expires_at":2}"#;
    let read: crate::policy::PeerRule = serde_json::from_str(old).unwrap();
    assert!(read.peer.is_empty() && read.names.is_empty() && read.active(1) && !read.active(2));
    assert_eq!(peer_rule("  ", &[], "why", "anna", 0, &Limits::default()).unwrap_err().key, "azworkspace-rule-peer");
}

#[test]
fn a_long_reason_in_wide_letters_is_cut_to_what_the_rule_takes() {
    let reason = "\u{00e4}".repeat(300);
    let rule = peer_rule("mail.example.org", &[], &reason, "anna", 0, &Limits::default()).unwrap();
    assert!(rule.reason.len() <= crate::policy::MAX_REASON_BYTES && !rule.reason.is_empty());
}

#[test]
fn every_use_of_an_exception_has_a_line_for_the_log_with_who_and_why() {
    let rule = peer_rule("mail.example.org", &[], "old box", "anna", 0, &Limits::default()).unwrap();
    let line = used_words(&rule, "mail.example.org", "curve25519-sha256").to_string();
    assert!(line.contains("azworkspace-ssh-weaker-kex-used") && line.contains("curve25519-sha256") && line.contains("anna") && line.contains("old box"), "{line}");
}

#[test]
fn the_list_of_ssh_dash_q_kex_is_read_line_by_line_and_junk_is_left_out() {
    let text = "curve25519-sha256\nmlkem768x25519-sha256\n\nnot a name\n";
    assert_eq!(parse_kex_query(text), names(&["curve25519-sha256", "mlkem768x25519-sha256"]));
}

#[test]
fn what_a_server_offered_is_read_from_the_message_of_ssh() {
    let message = "Unable to negotiate with 203.0.113.7 port 22: no matching key exchange method found. Their offer: diffie-hellman-group14-sha1, curve25519-sha256@libssh.org\n";
    assert_eq!(their_offer(message), names(&["diffie-hellman-group14-sha1", "curve25519-sha256@libssh.org"]));
    assert!(their_offer("something else").is_empty());
}

#[test]
fn the_exchange_that_was_used_is_read_from_the_log_of_ssh() {
    let log = "debug1: Connecting to host\ndebug1: kex: algorithm: mlkem768x25519-sha256\ndebug1: kex: host key algorithm: ssh-ed25519\n";
    assert_eq!(negotiated_kex(log).as_deref(), Some("mlkem768x25519-sha256"));
    assert_eq!(negotiated_kex("debug1: nothing\n"), None);
}

#[test]
fn an_empty_list_has_no_option() {
    assert_eq!(KexList { names: Vec::new(), then_default: false }.option(), None);
}

#[test]
fn a_command_line_tool_offers_only_the_strong_exchanges_without_the_flag() {
    let list = cli_kex(&names(&["curve25519-sha256", "sntrup761x25519-sha512", "mlkem768x25519-sha256"]), false).unwrap();
    assert_eq!(list.names, names(&["mlkem768x25519-sha256", "sntrup761x25519-sha512"]));
    assert_eq!(list.option().as_deref(), Some("KexAlgorithms=mlkem768x25519-sha256,sntrup761x25519-sha512"));
    assert_eq!(cli_kex(&names(&["curve25519-sha256"]), false).unwrap_err().key, "azworkspace-ssh-local-no-pq-kex");
}

#[test]
fn the_flag_puts_the_strong_exchanges_first_and_then_the_default_of_ssh() {
    let list = cli_kex(&names(&["curve25519-sha256", "sntrup761x25519-sha512@openssh.com"]), true).unwrap();
    assert_eq!(list.option().as_deref(), Some("KexAlgorithms=^sntrup761x25519-sha512@openssh.com"));
    // an ssh that knows no strong exchange keeps its own default with the flag, and the option is left out
    let old = cli_kex(&names(&["curve25519-sha256"]), true).unwrap();
    assert!(old.names.is_empty() && old.then_default);
    assert_eq!(old.option(), None);
}

#[test]
fn only_a_classical_exchange_that_was_used_gives_the_one_line() {
    let line = classical_line("box.example", Some("curve25519-sha256")).unwrap();
    assert!(line.contains("box.example") && line.contains("curve25519-sha256") && line.contains("--allow-classical-kex"), "{line}");
    assert_eq!(classical_line("box.example", Some("mlkem768x25519-sha256")), None);
    assert_eq!(classical_line("box.example", Some("sntrup761x25519-sha512")), None);
    assert_eq!(classical_line("box.example", None), None);
}
