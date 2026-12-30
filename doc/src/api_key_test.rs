use super::*;

const KEY: &str = "sk-ant-test-secret";

#[test]
fn a_key_in_the_place_of_the_file_name_is_refused_and_not_repeated() {
    let error = KeyFrom::named(KEY).unwrap_err().to_string();
    assert!(error.contains(FLAG) && error.contains("history"), "{error}");
    assert!(
        !error.contains(KEY),
        "the key stands in the message: {error}"
    );
}

#[test]
fn a_file_and_the_standard_input_are_told_apart() {
    assert_eq!(KeyFrom::named("-").unwrap(), KeyFrom::StandardInput);
    assert_eq!(
        KeyFrom::named("a-key.txt").unwrap(),
        KeyFrom::File("a-key.txt".into())
    );
    assert!(KeyFrom::named("").is_err());
}

#[test]
fn the_text_of_a_key_is_one_word() {
    assert_eq!(key_in(format!("{KEY}\n").as_bytes()).unwrap().as_str(), KEY);
    for (text, words) in [
        ("", "no key"),
        (" \n\n", "no key"),
        ("sk-ant-one\nsk-ant-two\n", "one word"),
        ("sk-ant-ö", "one word"),
    ] {
        let error = key_in(text.as_bytes()).unwrap_err().to_string();
        assert!(error.contains(words), "{text:?}: {error}");
        assert!(
            !error.contains("sk-ant"),
            "the text stands in the message: {error}"
        );
    }
    assert!(key_in(&[0xff, 0xfe][..]).is_err());
    let long = vec![b'a'; 5000];
    assert!(key_in(&long[..])
        .unwrap_err()
        .to_string()
        .contains("longer than a key"));
}

#[test]
fn the_debug_text_does_not_show_the_key() {
    let shown = format!("{:?}", key_in(KEY.as_bytes()).unwrap());
    assert!(!shown.contains("secret"), "{shown}");
}

#[cfg(unix)]
#[test]
fn a_file_that_another_account_can_open_is_refused() {
    use std::os::unix::fs::PermissionsExt;

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("key");
    std::fs::write(&path, KEY).unwrap();
    let with = |mode| {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        KeyFrom::File(path.clone()).read()
    };
    for mode in [0o644, 0o640, 0o604, 0o620, 0o601] {
        let error = format!("{:#}", with(mode).unwrap_err());
        assert!(
            error.contains("chmod 600") && error.contains(&format!("{mode:03o}")),
            "{error}"
        );
    }
    assert_eq!(with(0o600).unwrap().as_str(), KEY);
    assert_eq!(with(0o400).unwrap().as_str(), KEY);
}
