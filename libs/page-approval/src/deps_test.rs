use super::*;

fn packages(text: &str) -> Packages {
    let mut packages = Packages::default();
    packages.read(text.as_bytes());
    packages
}

#[test]
fn both_kinds_of_lock_file_are_read_and_the_difference_is_named() {
    let old = packages(r#"{"packages":{"":{"version":"1.0.0"},"node_modules/a":{"version":"1.0.0"},"node_modules/a/node_modules/@b/c":{"version":"2.0.0"},"node_modules/gone":{"version":"3.0.0"}}}"#);
    let new = packages(r#"{"packages":{"node_modules/a":{"version":"1.1.0"},"node_modules/@b/c":{"version":"2.0.0"},"node_modules/new":{}}}"#);
    let change = |name: &str, before: &str, now: &str| Change { name: name.to_string(), before: before.to_string(), now: now.to_string() };
    assert_eq!(new.changes(&old), [change("a", "1.0.0", "1.1.0"), change("gone", "3.0.0", ""), change("new", "", "?")]);
    let composer = packages(r#"{"packages":[{"name":"x/y","version":"v1.2.3"},{"version":"1"},3]}"#);
    assert_eq!(composer.changes(&Packages::default()), [change("x/y", "", "v1.2.3")]);
    for bad in ["", "[]", "{\"packages\":3}", "not json"] {
        assert!(packages(bad).is_empty(), "{bad}");
    }
}
