use super::*;

#[test]
fn an_address_is_lowered_and_checked() {
    assert_eq!(normal(" Ada.L+x@Example.ORG ").as_deref(), Some("ada.l+x@example.org"));
    assert_eq!(normal("postmaster@localhost").as_deref(), Some("postmaster@localhost"));
    assert!(same("Ada@Example.org", "ada@example.ORG"));
    for bad in ["", "ada", "@b", "a@", "a b@c", "a@b@c", "a@b..c", ".a@b", "a@-b", "a\"b@c", "<a@b>", "a@b\u{202e}c", "a@[127.0.0.1]", "mar\u{212a}@example.org"] {
        assert_eq!(normal(bad), None, "{bad}");
        assert!(!same(bad, bad), "{bad}");
    }
}

#[test]
fn a_from_field_names_one_mailbox_or_none() {
    for (value, address) in [
        ("Ada Lovelace <ada@example.org>", "ada@example.org"),
        ("ada@example.org", "ada@example.org"),
        ("ada@example.org (Ada, the (first))", "ada@example.org"),
        ("\"Lovelace, Ada \\\" <x@y.org>\" <ada@example.org>", "ada@example.org"),
        ("ceo@company.org <mallory@evil.org>", "mallory@evil.org"),
        ("=?utf-8?q?ceo=40company.org?= <mallory@evil.org>", "mallory@evil.org"),
    ] {
        assert_eq!(single(value).as_deref(), Some(address), "{value}");
    }
    for value in ["a@b.org, c@d.org", "<a@b.org> <c@d.org>", "Team: a@b.org;", "\"open <a@b.org>", "a@b.org>", "<a@b.org", "", "(a@b.org"] {
        assert_eq!(single(value), None, "{value}");
    }
}

#[test]
fn the_address_of_a_user_id_is_the_one_in_the_last_brackets() {
    assert_eq!(of_user_id("Ada <ada@example.org>").as_deref(), Some("ada@example.org"));
    assert_eq!(of_user_id("ada@example.org").as_deref(), Some("ada@example.org"));
    assert_eq!(of_user_id("ceo@company.org <mallory@evil.org>").as_deref(), Some("mallory@evil.org"));
    assert_eq!(of_user_id("<ceo@company.org> Mallory"), None);
    assert_eq!(of_user_id("Ada Lovelace"), None);
}
