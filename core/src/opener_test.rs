//! What the opener takes, what it refuses, and what it starts.

use super::*;

#[test]
fn a_link_of_a_text_is_web_mail_phone_or_one_of_ours() {
    for (address, kind) in [
        ("https://example.com/a?b=1&c=2", LinkKind::Web),
        ("HTTP://example.com", LinkKind::Web),
        (
            "mailto:anna@example.org?subject=Hello%20Anna&body=a%0Ab",
            LinkKind::Mail,
        ),
        ("tel:+4970710000", LinkKind::Phone),
        ("azlin://meet/room", LinkKind::OwnApp),
    ] {
        assert_eq!(link_kind(address), Some(kind), "{address}");
    }
}

/// Up to December 2026 a link in a shared note was handed to the system whatever it was.
#[test]
fn a_link_that_starts_a_program_or_leaves_for_a_server_is_refused() {
    for address in [
        "file://server/share/x.exe",
        "file:///Applications/Calculator.app",
        "smb://server/share",
        "ms-msdt:/id",
        "search-ms:query=x",
        "javascript:alert(1)",
        "x-apple.systempreferences:com.apple.preference",
        "azul-settings:app",
        "C:\\Windows\\System32\\calc.exe",
        "\\\\server\\share\\x.exe",
        "/bin/sh",
        "-a Calculator",
        "https:example.com",
        "https:",
        "",
        " https://example.com",
        "https://example.com/\nfile:///x",
        "mailto:a@example.org?subject=x&attach=/etc/passwd",
        "mailto:a@example.org?Attachment=/etc/passwd",
        "mailto:a@example.org?%61ttach=/etc/passwd",
    ] {
        assert_eq!(link_kind(address), None, "{address}");
    }
    #[cfg(feature = "std")]
    {
        let refused = open_link("file://server/share/x.exe").unwrap_err();
        assert!(
            refused.to_string().contains("only web, mail and phone"),
            "{refused}"
        );
    }
}

#[test]
fn a_file_is_on_this_computer() {
    for path in ["/home/me/12:30.pdf", "/tmp"] {
        assert!(is_local_path(path, false), "{path}");
    }
    for path in ["a.pdf", "", "-a", "file:///tmp", "~/a", "/tmp/a\0b"] {
        assert!(!is_local_path(path, false), "{path}");
    }
    for path in ["C:\\Users\\me\\a, b & c.pdf", "d:/a"] {
        assert!(is_local_path(path, true), "{path}");
    }
    for path in [
        "\\\\server\\share\\x.exe",
        "//server/share",
        "\\\\?\\C:\\a",
        "\\??\\C:\\a",
        "C:a",
        "C:\\a.txt:hidden",
        "/tmp",
        "/\\server\\share\\x.exe",
        "\\/?/UNC/server/share/x.exe",
        "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
        "",
    ] {
        assert!(!is_local_path(path, true), "{path}");
    }
}

#[cfg(feature = "std")]
mod starting {
    use std::ffi::OsString;

    use super::*;
    use crate::run_mode::TestHooks;

    fn hooks(pairs: &'static [(&'static str, &'static str)]) -> TestHooks {
        TestHooks::from_env(&|name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| OsString::from(*value))
        })
    }

    /// Opens `target` with an opener that answers `answer`, and says what was started.
    fn opened(
        hooks: &TestHooks,
        target: Target<'_>,
        system: &str,
        answer: bool,
    ) -> (Result<(), NotOpened>, Vec<(Opener, String)>) {
        let mut asked = Vec::new();
        let result = start(hooks, target, system, &mut |opener, text| {
            asked.push((opener, text.to_string()));
            answer
        });
        (result, asked)
    }

    const PAGE: &str = "https://example.com/search?q=a&lang=en";

    #[test]
    fn each_system_gets_the_whole_target_as_one_text() {
        let none = TestHooks::NONE;
        for (system, target, opener) in [
            ("macos", Target::Address(PAGE), Opener::Program("open")),
            ("linux", Target::Address(PAGE), Opener::Program("xdg-open")),
            (
                "freebsd",
                Target::Path("/tmp/a b"),
                Opener::Program("xdg-open"),
            ),
            ("windows", Target::Address(PAGE), Opener::Windows),
            ("windows", Target::Path("C:\\a, b & c.pdf"), Opener::Windows),
            ("ios", Target::Address("app-settings:"), Opener::Phone),
            (
                "android",
                Target::Address("android-settings:app-details"),
                Opener::Phone,
            ),
        ] {
            let (Target::Address(text) | Target::Path(text)) = target;
            assert_eq!(
                opened(&none, target, system, true),
                (Ok(()), vec![(opener, text.to_string())]),
                "{system}"
            );
        }
    }

    #[test]
    fn a_system_without_an_opener_says_so() {
        for (system, target) in [
            ("plan9", Target::Address(PAGE)),
            ("ios", Target::Path("/a.pdf")),
            ("android", Target::Path("/a.pdf")),
        ] {
            let (result, asked) = opened(&TestHooks::NONE, target, system, true);
            assert!(matches!(result, Err(NotOpened::NoProgram(_))), "{system}");
            assert!(asked.is_empty(), "{system}");
        }
        let (result, asked) = opened(&TestHooks::NONE, Target::Address(PAGE), "linux", false);
        assert!(
            result.is_err(),
            "an opener that did not start is no success"
        );
        assert_eq!(asked.len(), 1);
    }

    #[test]
    fn a_run_of_tests_starts_no_opener_and_counts_as_opened() {
        for pairs in [
            &[("AZ_BACKEND", "headless")][..],
            &[("AZ_E2E_TEST", "/tmp/scenario.json")][..],
        ] {
            let (result, asked) = opened(&hooks(pairs), Target::Address(PAGE), "macos", false);
            assert!(result.is_ok() && asked.is_empty(), "{asked:?}");
        }
        let (_, asked) = opened(
            &hooks(&[("AZ_BACKEND", "metal")]),
            Target::Address(PAGE),
            "macos",
            true,
        );
        assert_eq!(asked.len(), 1);
    }

    #[test]
    fn a_missing_file_and_a_place_elsewhere_are_two_answers() {
        assert!(matches!(
            open_file("relative/a.pdf"),
            Err(NotOpened::NotOnThisComputer(_))
        ));
        let gone = std::env::current_exe()
            .unwrap()
            .with_file_name("azul-opener-is-not-there");
        if !crate::run_mode::test_hooks().open_nothing {
            assert!(matches!(
                open_file(&gone.to_string_lossy()),
                Err(NotOpened::Missing(_))
            ));
        }
    }

    #[test]
    fn a_program_that_is_not_there_is_not_opened() {
        assert!(!run_program("azul-no-such-opener", PAGE));
    }
}
