use super::*;

#[test]
fn every_ask_has_words_and_any_host_is_said() {
    let words = |group, list: &[&str], amount| ask_words(&Ask::new(group, list, amount));
    assert_eq!(words(Group::Host, &["shop.example.org"], None), "shop.example.org");
    assert_eq!(words(Group::App, &["program", "php", "8.3", "sha256-x"], None), "php 8.3");
    assert!(words(Group::App, &["memory-mb"], Some(512)).contains("512"));
    for word in ["rows", "statements", "running", "connections", "session"] {
        assert!(words(Group::Database, &["main", word], Some(77)).contains("77"), "{word}");
    }
    assert!(words(Group::App, &["concurrency"], Some(4)).contains('4'));
    assert!(words(Group::Outgoing, &["load", ANY], None).contains(&t("azworkspace-asks-any-host")));
    assert!(words(Group::Outgoing, &["script", "cdn.example.org"], None).contains("cdn.example.org"));
    assert_eq!(words(Group::Statement, &["main", "read", "", "", "0a1b"], None), "0a1b");
    assert!(words(Group::Exposed, &["secret-file", "/.env.example"], None).contains("/.env.example"));
    for mode in azlin_sdt::sitemeta_visitors::SIGN_IN {
        let said = words(Group::SignIn, &[mode], None);
        assert!(said != mode && !said.starts_with("azworkspace-"), "{mode} has words: {said}");
    }
    for group in Group::ALL {
        assert_ne!(t(group_words(group)), group_words(group), "{group:?} has words");
    }
}

#[test]
fn a_known_key_shows_the_name_that_was_compared() {
    assert_eq!(name_of(&Who::Known("Sam".to_string()), "The Boss"), "Sam");
    assert_eq!(name_of(&Who::New, "Sam"), "Sam");
    assert!(who_tag(&Who::Known(String::new())).is_none() && who_tag(&Who::TakenName).is_some());
}
