//! Which files have a name that changes with their content (`[optimize] hashed_names`, design section 2.1). The edge sends such a file
//! with `public, max-age=31536000, immutable`, and the packager allows an `immutable` cache rule only for such files, so the one place
//! that decides is here.
//!
//! A name is hashed when its last part before the extension, or the part between two dots, is a token of 8 to 40 letters and digits
//! that holds a digit and a letter, set off from the rest by `.`, `-` or `_`: `app.3f9c1e2a.js`, `_astro/x.4b8d1c7e.css`,
//! `index-B3xK9aZq.js`, `chunk-0123456789abcdef.js`. A token of letters only (a word) or of digits only (a date) does not count, so a
//! file whose hash is made of letters only is served with revalidation instead of for a year.

use crate::{pattern::Pattern, sitemeta::Hashed};

/// The fewest characters of a hash token.
const TOKEN_MIN: usize = 8;
/// The most characters of a hash token.
const TOKEN_MAX: usize = 40;

/// Whether the file name in `path` carries a content hash.
#[must_use]
pub fn is_hashed_name(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let Some((stem, extension)) = name.rsplit_once('.') else { return false };
    if stem.is_empty() || extension.is_empty() || extension.len() > 12 {
        return false;
    }
    // `app.3f9c1e2a.js.map` and `app.3f9c1e2a.min.js`: the hash lies before the last extension or before a second one.
    let mut parts: Vec<&str> = stem.split(['.', '-', '_']).collect();
    parts.reverse();
    // The first part after the base name: not the base name itself (`3f9c1e2a.js` is a name, not a name and a hash).
    let count = parts.len();
    parts.iter().take(3).enumerate().any(|(at, part)| at + 1 < count && is_hash_token(part))
}

fn is_hash_token(token: &str) -> bool {
    if !(TOKEN_MIN..=TOKEN_MAX).contains(&token.len()) || !token.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return false;
    }
    token.bytes().any(|byte| byte.is_ascii_digit()) && token.bytes().any(|byte| byte.is_ascii_alphabetic())
}

/// Whether the file at `path` counts as hashed under `rule`.
#[must_use]
pub fn is_hashed(path: &str, rule: &Hashed) -> bool {
    match rule {
        Hashed::Detect => is_hashed_name(path),
        Hashed::Off => false,
        Hashed::Patterns(patterns) => patterns.iter().filter_map(|text| Pattern::parse(text).ok()).any(|pattern| pattern.matches(path).is_some()),
    }
}

#[cfg(test)]
#[path = "hashed_test.rs"]
mod tests;
