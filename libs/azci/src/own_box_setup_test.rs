use super::*;

#[test]
fn the_profile_names_one_program_and_lets_it_make_namespaces() {
    let text = profile("azci-box-1000", "/home/ada/.local/bin/azci");
    assert!(text.contains("\nprofile azci-box-1000 /home/ada/.local/bin/azci flags=(unconfined) {\n  userns,\n}\n"), "{text}");
    assert_eq!(text.matches("userns").count(), 1);
}

#[test]
fn a_path_that_means_more_to_apparmor_is_refused() {
    assert_eq!(plain(Path::new("/home/ada/.local/bin/azci")).unwrap(), "/home/ada/.local/bin/azci");
    for wrong in ["/home/*/azci", "/home/{a,b}/azci", "/home/a b/azci", "azci", "/home/@{HOME}/azci", "/home/a/azci {\n capability,\n"] {
        assert!(plain(Path::new(wrong)).is_err(), "{wrong}");
    }
}

#[test]
fn only_the_two_words_ask_for_it() {
    let words = |text: &str| text.split(' ').map(str::to_string).collect::<Vec<_>>();
    assert!(is_asked(&words("native box")));
    assert!(!is_asked(&words("native box more")) && !is_asked(&words("native")) && !is_asked(&words("box native")));
}
