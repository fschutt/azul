//! The caps: the defaults are the realistic ones, and a cut text is cut on a character.

use crate::limits::{cap_bytes, cap_text, Limits};

#[test]
fn the_defaults_are_the_documented_realistic_caps() {
    let limits = Limits::default();
    assert_eq!(limits.domain_chars, 253);
    assert_eq!(limits.label_chars, 63);
    assert_eq!(limits.user_chars, 32);
    assert_eq!(limits.address_chars, 254);
    assert_eq!(limits.local_part_chars, 64);
    // A 16384-bit RSA private key is about 13 KB: it still fits.
    assert!(limits.key_bytes >= 13 * 1024);
    assert_eq!(limits.command_output_bytes, 1024 * 1024);
}

#[test]
fn the_caps_of_networks_follow_what_azproxy_takes() {
    let limits = Limits::default();
    assert_eq!((limits.network_vms, limits.page_previews, limits.networks), (15, 8, 32));
}

#[test]
fn no_cap_is_zero() {
    let limits = Limits::default();
    for cap in [
        limits.domain_chars,
        limits.label_chars,
        limits.host_chars,
        limits.user_chars,
        limits.name_chars,
        limits.address_chars,
        limits.local_part_chars,
        limits.key_bytes,
        limits.command_output_bytes,
        limits.dns_records_per_answer,
        limits.dns_txt_bytes,
        limits.web_answer_bytes,
        limits.servers,
        limits.domains,
        limits.pages,
        limits.runners,
        limits.users,
        limits.teams,
        limits.grants,
        limits.saved_file_bytes,
        limits.networks,
        limits.network_vms,
        limits.page_networks,
        limits.page_previews,
        limits.rollout_history,
        limits.machines,
        limits.join_requests,
        limits.databases,
        limits.database_address_chars,
    ] {
        assert!(cap > 0);
    }
    assert!(limits.command_seconds > 0);
}

#[test]
fn a_text_within_its_cap_is_kept_and_says_nothing() {
    let (text, said) = cap_text("mail.example.org", 253, "azworkspace-limit-domain");
    assert_eq!(text, "mail.example.org");
    assert!(said.is_none());
}

#[test]
fn a_text_over_its_cap_is_cut_and_says_so_with_the_cap() {
    let (text, said) = cap_text("abcdefghij", 4, "azworkspace-limit-name");
    assert_eq!(text, "abcd");
    let said = said.expect("a diagnostic");
    assert_eq!(said.key, "azworkspace-limit-name");
    assert_eq!(said.get("max"), Some("4"));
}

#[test]
fn a_text_is_cut_on_a_character_never_inside_one() {
    // Each of these is two bytes: a cut by bytes would split one.
    let (text, said) = cap_text("äöüß", 3, "azworkspace-limit-name");
    assert_eq!(text, "äöü");
    assert!(said.is_some());
}

#[test]
fn bytes_are_cut_at_the_cap_and_the_cut_is_reported() {
    let (kept, cut) = cap_bytes(&[1, 2, 3, 4, 5], 3);
    assert_eq!(kept, &[1, 2, 3]);
    assert!(cut);
    let (kept, cut) = cap_bytes(&[1, 2, 3], 3);
    assert_eq!(kept, &[1, 2, 3]);
    assert!(!cut);
}
