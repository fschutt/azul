use super::*;

#[test]
fn a_key_in_the_key_store_is_a_reference_and_a_file_is_not() {
    let key = store_key("azlin-workspace-ssh-main-3f9a");
    assert_eq!(key.to_str(), Some("store:azlin-workspace-ssh-main-3f9a"));
    assert_eq!(store_name(&key), Some("azlin-workspace-ssh-main-3f9a"));
    assert_eq!(store_name(Path::new("/home/me/.ssh/id_ed25519")), None);
    assert_eq!(store_name(Path::new("./store:odd")), None, "a file with that name is written with its folder");
}

#[test]
fn the_name_of_a_key_in_the_store_is_plain_text_of_a_sensible_length() {
    for good in ["a", "azlin-workspace-ssh-main-3f9a", "k.1_2-3"] {
        assert!(valid_store_name(good), "{good}");
    }
    let long = "a".repeat(STORE_NAME_MAX + 1);
    for bad in ["", "has space", "a/b", "a:b", "line\nbreak", long.as_str()] {
        assert!(!valid_store_name(bad), "{bad:?}");
    }
    assert!(valid_store_name(&"a".repeat(STORE_NAME_MAX)));
}
