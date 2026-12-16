use super::*;

#[test]
fn the_short_help_names_the_window_word_and_says_why_none_opens() {
    let with = short_help(true);
    assert!(with.lines().any(|l| l == "azci gui opens the window."), "{with}");
    assert!(!with.contains("DISPLAY"), "{with}");
    let without = short_help(false);
    assert!(without.ends_with(azlin_start_mode::NO_DISPLAY), "{without}");
    for word in ["azci run", "azci status", "azci wait", "azci logs", "azci check", "azci help"] {
        assert!(with.contains(word), "{word}");
    }
    assert!(with.lines().all(|l| l.len() <= 80));
    assert!(with.is_ascii());
}
