use super::*;

#[test]
fn a_good_name_is_lower_cased_and_kept() {
    for (given, kept) in [("home", "home"), ("Office", "office"), ("lab-2", "lab-2"), ("a.b.c", "a.b.c"), ("0", "0"), ("HOME-NET", "home-net")] {
        assert_eq!(check(given).as_deref(), Ok(kept), "{given}");
    }
}

#[test]
fn each_refusal_says_what_is_wrong_and_none_is_a_crash() {
    let long = "a".repeat(MAX_LEN + 1);
    let huge = "b".repeat(100_000);
    let cases: [(&str, &str); 14] = [
        ("", "at least one character"),
        (&long, "33 characters"),
        (&huge, "100000 characters"),
        (".", "is a path"),
        ("..", "is a path"),
        ("a/b", "is a path"),
        ("a\\b", "is a path"),
        ("-home", "starts or ends"),
        ("home.", "starts or ends"),
        ("a..b", "two dots"),
        ("ho me", "' '"),
        ("h\u{e4}me", "'\u{e4}'"),
        ("con", "device in Windows"),
        ("Lpt9.txt", "device in Windows"),
    ];
    for (name, says) in cases {
        let why = check(name).unwrap_err();
        assert!(why.contains(says), "{name:?}: {why}");
        assert!(why.len() < 400, "a refusal repeats the name only in part: {} bytes", why.len());
    }
}

#[test]
fn the_longest_name_and_a_name_that_only_starts_like_a_device_pass() {
    assert!(check(&"a".repeat(MAX_LEN)).is_ok());
    for name in ["console", "com10", "lpt0", "auxiliary", "nul-1", "home.con"] {
        assert_eq!(check(name).as_deref(), Ok(name), "{name}");
    }
    for name in ["com1", "COM9", "lpt1", "Prn", "aux", "NUL", "con.log"] {
        assert!(check(name).is_err(), "{name}");
    }
}

#[test]
fn the_hosted_names_are_refused_in_every_spelling_with_one_line() {
    for name in ["ci.azlin.io", "CI.AZLIN.IO", "Ci.Azlin.Io", "x.azlin.io", "a.b.azlin.io", "AZLIN.IO.azlin.io"] {
        assert!(is_hosted(name), "{name}");
        assert_eq!(check(name), Err(HOSTED_LINE.to_string()), "{name}");
    }
    for name in ["azlin.io", "ci.azlin.io.example", "myazlin.io", "azlin"] {
        assert!(!is_hosted(name), "{name}");
    }
}

#[test]
fn two_spellings_of_one_name_are_one_name() {
    assert_eq!(check("Home").unwrap(), check("hOME").unwrap());
}
