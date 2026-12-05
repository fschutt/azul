use super::*;

/// A codec that waits for its own thread is not opened before the Android context exists: the
/// library's constructor (where every Android app starts) holds the dynamic linker's lock, the codec
/// thread and the platform's code under it wait behind that lock, and the opener waits for them. The
/// refusal says what to do instead.
#[test]
fn a_codec_is_refused_before_the_context_exists_and_the_refusal_says_what_to_do() {
    let why = open_refusal(false).expect("refused");
    assert!(why.contains("Android context is not ready"), "{why}");
    assert!(why.contains("constructor"), "{why}");
    assert!(why.contains("callback"), "{why}");
}

#[test]
fn a_codec_is_not_refused_once_the_context_exists() {
    assert_eq!(open_refusal(true), None);
}

/// Off Android there is no constructor start and no context to wait for: nothing is refused.
#[cfg(not(target_os = "android"))]
#[test]
fn a_platform_that_starts_in_main_is_never_refused() {
    assert!(context_ready());
    assert_eq!(require_context(), Ok(()));
}
