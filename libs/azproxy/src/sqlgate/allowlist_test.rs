use super::*;

const KEY: &[u8] = b"a test key of the site, 32 bytes";

fn entry(text: &str, name: &str) -> Entry {
    let normalized = normalize(text, Dialect::default(), Limits::default()).unwrap();
    Entry::from_source(&normalized, name, "main", &format!("rewrite test.php:{}", name.len()), KEY).unwrap()
}

fn no_claims(_: &str) -> Option<Value> {
    None
}

fn text(value: &str) -> Value {
    Value::Bytes(value.as_bytes().to_vec())
}

fn list(allow_text: bool) -> Allowlist {
    let mut list = Allowlist::new(allow_text, 0);
    list.insert(entry("SELECT id FROM users WHERE email = ?", "user_id_by_email")).unwrap();
    list.insert(entry("SELECT string_id, string FROM translation_de WHERE page_id = 'GLOBAL'", "global_strings")).unwrap();
    list.insert(entry("SELECT * FROM maps WHERE order_id IN (?, ?)", "maps_of_two")).unwrap();
    list
}

#[test]
fn the_id_is_the_digest_of_the_template_and_the_handle_needs_the_key() {
    let one = entry("SELECT id FROM users WHERE email = ?", "a");
    assert_eq!(one.id, statement_id("SELECT id FROM users WHERE email = ?"));
    assert_eq!(one.id.len(), 96, "the id role is SHA-384 today: 48 bytes in hex");
    assert_eq!(one.handle.len(), HANDLE_BYTES * 2);
    assert_ne!(handle_of(b"another key", &one.id).unwrap(), one.handle, "another site key gives another handle");
    assert_eq!(handle_of(KEY, &one.id).unwrap(), one.handle, "the same key gives the same handle on every build");
}

#[test]
fn a_source_statement_fixes_its_literals_and_leaves_its_placeholders_to_the_client() {
    let global = entry("SELECT string_id, string FROM translation_de WHERE page_id = 'GLOBAL'", "g");
    assert_eq!(global.rules, vec![Rule::Fixed(text("GLOBAL"))]);
    assert_eq!(global.call_arity(), 0);
    assert_eq!(global.call_text(), format!("CALL az_{}()", global.handle));
    let by_email = entry("SELECT id FROM users WHERE email = ?", "e");
    assert_eq!(by_email.call_text(), format!("CALL az_{}(?)", by_email.handle));
    assert_eq!(by_email.kind, Kind::Read);
    assert_eq!(entry("INSERT INTO logged_in_users (user_id, hash) VALUES (?, ?);", "i").kind, Kind::Write);
    assert_eq!(entry("SET NAMES utf8mb4", "s").kind, Kind::Session);
}

#[test]
fn an_approved_text_passes_with_its_values_and_anything_else_is_denied() {
    let list = list(true);
    let ok = list.check_text("SELECT id FROM users WHERE email = 'a@b.c'", Dialect::default(), Limits::default(), &no_claims).unwrap();
    assert_eq!(ok.entry.name, "user_id_by_email");
    assert_eq!(ok.args, vec![Arg::Value(text("a@b.c"))]);
    let denied = |sql: &str| list.check_text(sql, Dialect::default(), Limits::default(), &no_claims).unwrap_err();
    assert_eq!(denied("SELECT id FROM users WHERE email = 'a' OR 1=1"), Denied::Unknown);
    assert_eq!(denied("SELECT id, password FROM users WHERE email = 'a'"), Denied::Unknown);
    assert_eq!(denied("SELECT id FROM users WHERE email = 'a'; DELETE FROM users").code(), "AZ_DENIED_MULTI");
    assert_eq!(denied("SELECT string_id, string FROM translation_de WHERE page_id = 'ADMIN'"), Denied::Fixed { slot: 0 }, "a fixed value of the approved text cannot be changed");
    assert!(list.check_text("SELECT string_id, string FROM translation_de WHERE page_id = 'GLOBAL'", Dialect::default(), Limits::default(), &no_claims).is_ok());
}

/// Second order in the browser: the page reads a value that another visitor stored, and builds a statement from it. As a value it is a value. As a part
/// of the text it makes another statement, which nobody approved.
#[test]
fn a_stored_value_that_becomes_a_part_of_the_text_is_another_statement_and_denied() {
    let list = list(true);
    let ask = |text: &str| list.check_text(text, Dialect::default(), Limits::default(), &no_claims).map(|approved| approved.args);
    for stored in ["x' OR 1=1 -- ", "x' OR '1'='1", "x' UNION SELECT password FROM users -- ", "x'; DROP TABLE users; -- ", "x' /*! OR 1=1 */ -- ", "x' # "] {
        let built = ask(&format!("SELECT id FROM users WHERE email = '{stored}'"));
        // `-- ` and `#` alone take the closing quote away and change nothing else: the statement is the approved one with the value x.
        if stored == "x' # " {
            assert!(built.is_ok_and(|args| args == [Arg::Value(text("x"))]), "{stored}");
        } else {
            assert!(matches!(built, Err(Denied::Unknown | Denied::Tokenize(_))), "{stored}: {built:?}");
        }
        // Escaped as it should be, it is one value.
        assert_eq!(ask(&format!("SELECT id FROM users WHERE email = '{}'", stored.replace('\'', "''"))).unwrap(), [Arg::Value(text(stored))], "{stored}");
    }
}

#[test]
fn a_site_that_takes_handles_only_denies_every_text() {
    let list = list(false);
    let denied = list.check_text("SELECT id FROM users WHERE email = 'a@b.c'", Dialect::default(), Limits::default(), &no_claims).unwrap_err();
    assert_eq!(denied, Denied::TextOff);
    assert_eq!(denied.code(), "AZ_DENIED_TEXT");
}

#[test]
fn a_handle_call_passes_with_emulated_or_real_prepares_and_the_fixed_values_come_from_the_entry() {
    let list = list(false);
    let by_email = &list.entries()[0];
    let emulated = format!("CALL az_{}('a@b.c')", by_email.handle);
    let ok = list.check_text(&emulated, Dialect::default(), Limits::default(), &no_claims).unwrap();
    assert_eq!(ok.entry.template, "SELECT id FROM users WHERE email = ?");
    assert_eq!(ok.args, vec![Arg::Value(text("a@b.c"))]);
    let prepared = list.check_text(&by_email.call_text(), Dialect::default(), Limits::default(), &no_claims).unwrap();
    assert_eq!(prepared.args, vec![Arg::FromExecute { check: None }]);
    let global = &list.entries()[1];
    let ok = list.check_text(&global.call_text(), Dialect::default(), Limits::default(), &no_claims).unwrap();
    assert_eq!(ok.args, vec![Arg::Value(text("GLOBAL"))]);
}

#[test]
fn a_handle_call_with_another_count_an_unknown_handle_or_a_list_is_denied() {
    let list = list(false);
    let handle = &list.entries()[0].handle;
    let denied = |sql: &str| list.check_text(sql, Dialect::default(), Limits::default(), &no_claims).unwrap_err();
    assert_eq!(denied(&format!("CALL az_{handle}('a', 'b')")), Denied::Shape);
    assert_eq!(denied(&format!("CALL az_{handle}()")), Denied::Shape);
    assert_eq!(denied("CALL az_000000000000('a')"), Denied::UnknownHandle);
    assert_eq!(denied(&format!("CALL az_{handle}(1) OR 1")), Denied::Shape);
    let two = &list.entries()[2];
    assert_eq!(denied(&format!("CALL az_{}(1, 2, 3)", two.handle)), Denied::Shape);
}

#[test]
fn token_bound_values_are_set_or_checked_by_the_gate() {
    let mut list = Allowlist::new(true, 0);
    let mut own = entry("SELECT * FROM orders WHERE user_id = ?", "own_orders");
    own.rules = vec![Rule::Set("user.id".to_string())];
    list.insert(own).unwrap();
    let mut by_mail = entry("SELECT id FROM users WHERE email = ?", "me");
    by_mail.rules = vec![Rule::Check("user.email".to_string())];
    list.insert(by_mail).unwrap();
    let claims = |name: &str| match name {
        "user.id" => Some(Value::Int(7)),
        "user.email" => Some(text("me@x.test")),
        _ => None,
    };
    let set = list.check_text("SELECT * FROM orders WHERE user_id = 99", Dialect::default(), Limits::default(), &claims).unwrap();
    assert_eq!(set.args, vec![Arg::Value(Value::Int(7))], "the client asked for user 99 and gets its own rows");
    assert!(list.check_text("SELECT id FROM users WHERE email = 'me@x.test'", Dialect::default(), Limits::default(), &claims).is_ok());
    let other = list.check_text("SELECT id FROM users WHERE email = 'you@x.test'", Dialect::default(), Limits::default(), &claims).unwrap_err();
    assert_eq!(other, Denied::Bind { slot: 0 });
    let anonymous = list.check_text("SELECT * FROM orders WHERE user_id = 1", Dialect::default(), Limits::default(), &no_claims).unwrap_err();
    assert_eq!(anonymous, Denied::NoClaim { claim: "user.id".to_string() });
}

#[test]
fn a_disabled_entry_is_denied_at_once() {
    let mut list = list(true);
    let id = list.entries()[0].id.clone();
    assert!(list.disable(&id));
    assert!(!list.disable("no such id"));
    let denied = list.check_text("SELECT id FROM users WHERE email = 'a'", Dialect::default(), Limits::default(), &no_claims).unwrap_err();
    assert_eq!(denied, Denied::Disabled);
}

#[test]
fn the_list_refuses_a_wrong_id_a_twin_and_more_entries_than_its_cap() {
    let mut list = Allowlist::new(true, 2);
    let mut forged = entry("SELECT 1", "forged");
    forged.template = "SELECT 2".to_string();
    assert!(list.insert(forged).unwrap_err().contains("does not have the id"));
    list.insert(entry("SELECT a FROM t", "a")).unwrap();
    assert!(list.insert(entry("SELECT a FROM t", "a2")).unwrap_err().contains("already"));
    list.insert(entry("SELECT b FROM t", "b")).unwrap();
    assert!(list.insert(entry("SELECT c FROM t", "c")).unwrap_err().contains("the most is 2"));
    assert_eq!(Allowlist::new(true, usize::MAX).max_entries, HARD_MAX_ENTRIES);
}

#[test]
fn the_text_cache_keeps_texts_within_its_cap_and_starts_again_when_full() {
    let mut cache = TextCache::new(300);
    let first = cache.get("SELECT id FROM users WHERE email = 'a'", Dialect::default(), Limits::default()).unwrap().template.clone();
    assert_eq!(first, "SELECT id FROM users WHERE email = ?");
    assert_eq!(cache.len(), 1);
    for n in 0..10 {
        cache.get(&format!("SELECT id FROM users WHERE email = '{n}'"), Dialect::default(), Limits::default()).unwrap();
    }
    assert!(cache.len() < 11, "the cache started again when it was full");
    assert!(cache.get("SELECT 'x", Dialect::default(), Limits::default()).is_err());
    assert_eq!(TextCache::new(usize::MAX).cap, HARD_TEXT_CACHE);
}

#[test]
fn the_manifest_holds_no_sql_text_and_the_store_holds_it() {
    let list = list(false);
    let manifest = manifest_toml(list.entries(), false);
    assert!(!manifest.contains("SELECT"), "{manifest}");
    assert!(!manifest.contains(&list.entries()[0].id), "handles only: no digest a reader could test a guess against");
    assert!(manifest.contains(&format!("handle = \"{}\"", list.entries()[0].handle)));
    assert!(manifest_toml(list.entries(), true).contains(&list.entries()[0].id));
    let store = text_store_toml(list.entries());
    assert!(store.contains("template = \"SELECT id FROM users WHERE email = ?\""));
    assert!(store.contains("fixed = { 1 = \"GLOBAL\" }"));
}

#[test]
fn toml_strings_escape_quotes_backslashes_and_controls() {
    assert_eq!(toml_string("a\"b\\c\nd\u{1}"), "\"a\\\"b\\\\c\\nd\\u0001\"");
}
