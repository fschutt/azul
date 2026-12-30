use super::*;

#[test]
fn only_a_mail_that_was_found_is_an_ok_line() {
    for (tried, level, key, seconds) in [
        (Tried::Arrived { seconds: 4 }, Level::Ok, "azworkspace-test-mail-ok", Some("4")),
        (Tried::Late { seconds: 30 }, Level::Warn, "azworkspace-test-mail-late", Some("30")),
        (Tried::NotTaken, Level::Fail, "azworkspace-test-mail-not-sent", None),
        (Tried::NotLetIn, Level::Fail, "azworkspace-test-mail-not-let-in", None),
    ] {
        let check = check_of(&TestMail { address: "anna@example.org".to_string(), tried });
        assert_eq!((check.id.as_str(), check.level, check.words.key.as_str()), ("test-mail", level, key));
        assert_eq!((check.words.get("address"), check.words.get("seconds")), (Some("anna@example.org"), seconds));
    }
}
