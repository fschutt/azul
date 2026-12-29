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

    /// Opens `target` with a system that answers `answer`, and says what the system was asked.
    fn opened(
        hooks: &TestHooks,
        target: Target<'static>,
        answer: bool,
    ) -> (Result<(), NotOpened>, Vec<String>) {
        let mut asked = Vec::new();
        let result = start(hooks, target, &mut |target| {
            asked.push(format!("{target:?}"));
            answer
        });
        (result, asked)
    }

    const PAGE: &str = "https://example.com/search?q=a&lang=en";

    #[test]
    fn the_system_gets_the_whole_target_and_says_whether_a_program_took_it() {
        let whole = vec![format!("Address({PAGE:?})")];
        assert_eq!(
            opened(&TestHooks::NONE, Target::Address(PAGE), true),
            (Ok(()), whole.clone())
        );
        let (result, asked) = opened(&TestHooks::NONE, Target::Address(PAGE), false);
        assert_eq!(result, Err(NotOpened::NoProgram(PAGE.to_string())));
        assert_eq!(asked, whole);
    }

    #[test]
    fn a_run_of_tests_asks_no_system_and_counts_as_opened() {
        for pairs in [
            &[("AZ_BACKEND", "headless")][..],
            &[("AZ_E2E_TEST", "/tmp/scenario.json")][..],
        ] {
            let (result, asked) = opened(&hooks(pairs), Target::Address(PAGE), false);
            assert!(result.is_ok() && asked.is_empty(), "{asked:?}");
        }
        let (_, asked) = opened(
            &hooks(&[("AZ_BACKEND", "metal")]),
            Target::Path("/tmp/a b"),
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
        let gone = std::env::temp_dir().join("azul-opener-is-not-there");
        if !crate::run_mode::test_hooks().open_nothing {
            assert!(matches!(
                open_file(&gone.to_string_lossy()),
                Err(NotOpened::Missing(_))
            ));
        }
    }
}
