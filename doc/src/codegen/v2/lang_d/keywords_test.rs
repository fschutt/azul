//! The names the D binding escapes because D reserves them.

use super::{is_d_keyword, raw_identifier, sanitize_identifier};

/// The whole single-file `azul.d`, as `codegen all` wrote it.
fn generated() -> String {
    crate::codegen::v2::bug_classes::generated("azul.d")
}

/// `delete` is a D keyword (ldc2 1.28 refuses it as an enum member), so the members and functions that
/// api.json names `delete` get a trailing underscore.
#[test]
fn delete_is_escaped_as_a_d_keyword() {
    assert!(is_d_keyword("delete"));
    assert_eq!(sanitize_identifier("delete"), "delete_");
    assert_eq!(raw_identifier("delete"), "delete_");
}

#[test]
fn no_enum_member_of_the_binding_is_a_bare_keyword() {
    let src = generated();
    let bare: Vec<&str> = src
        .lines()
        .map(str::trim)
        .filter(|l| {
            l.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .next()
                .is_some_and(|w| w == "delete")
                && (l.contains(" = ") && l.ends_with(','))
        })
        .collect();
    assert!(bare.is_empty(), "an enum member is spelled `delete`: {bare:?}");
}
