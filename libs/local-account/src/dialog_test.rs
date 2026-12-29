use super::*;

#[test]
fn no_error_of_the_system_is_a_yes() {
    for code in (-1100..1100).map(Some).chain([None]) {
        assert_ne!(of_error(code), Said::Yes, "{code:?}");
    }
    assert_eq!((of_error(Some(-2)), of_error(Some(-1)), of_error(Some(-1004)), of_error(Some(-5))), (Said::No, Said::NotHim, Said::NotAsked, Said::NotAsked));
}

#[cfg(not(target_os = "macos"))]
#[test]
fn a_system_without_a_dialog_says_yes_to_nobody() {
    assert_eq!(ask(&Pages::of("test").unwrap(), Duration::from_secs(1)), Said::NotAsked);
}
