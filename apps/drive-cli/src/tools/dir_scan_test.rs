use super::*;

fn hit(pattern: &str, path: &str, folder: bool) -> bool {
    Pattern::parse(pattern).unwrap().matches(&Name(path.as_bytes().to_vec()), folder)
}

#[test]
fn a_pattern_leaves_out_what_it_says() {
    let cases: &[(&str, &str, bool, bool)] = &[
        ("*.tmp", "a.tmp", false, true),
        ("*.tmp", "x/y/a.tmp", false, true),
        ("*.tmp", "a.tmp.txt", false, false),
        ("node_modules/", "x/node_modules", true, true),
        ("node_modules/", "x/node_modules", false, false),
        ("/cache", "cache", true, true),
        ("/cache", "x/cache", true, false),
        ("var/log", "var/log", true, true),
        ("var/log", "x/var/log", true, false),
        ("**/log", "x/y/log", true, true),
        ("**/log", "log", true, true),
        ("a/**/z", "a/b/c/z", false, true),
        ("a/**/z", "a/z", false, true),
        ("a/*/z", "a/b/c/z", false, false),
        ("conf/**", "conf/a/b", false, true),
        ("conf/**", "conf", true, false),
        ("???.bin", "\u{e4}bc.bin", false, true),
        ("*a*a*b", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaac", false, false),
        ("[x]", "[x]", false, true),
    ];
    for (pattern, path, folder, wanted) in cases {
        assert_eq!(hit(pattern, path, *folder), *wanted, "{pattern} on {path}");
    }
    for bad in ["", "/", "//", ".", "a\nb"] {
        assert!(Pattern::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_names_of_accounts_are_read_by_number() {
    let dir = crate::testdir::TestDir::new("accounts");
    fs::write(dir.join("passwd"), "root:x:0:0:root:/root:/bin/sh\ntoor:x:0:0::/:/bin/sh\nbroken\nwww-data:x:33:33::/:\n").unwrap();
    assert_eq!(accounts(&dir.join("passwd")), BTreeMap::from([(0, "root".to_string()), (33, "www-data".to_string())]));
    assert!(accounts(&dir.join("none")).is_empty());
}
