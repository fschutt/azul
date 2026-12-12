//! The one piece of the update module that the anchors need: which version text can be a part of
//! a file's name. The rest of the update module is in azlin-appkit, which re-exports this.

/// Whether `version` can be a part of a file's name: 1 to 64 letters, digits, `.`, `-`, `_` or
/// `+`, not starting with a dot. A version comes from a manifest or from a file another process
/// wrote; it never reaches a path otherwise.
#[must_use]
pub fn safe_version(version: &str) -> bool {
    (1..=64).contains(&version.len())
        && !version.starts_with('.')
        && version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
}
