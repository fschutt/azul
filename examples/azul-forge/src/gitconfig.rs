//! The git configuration lines that make git ask `git-credential-azlin`: what is set now, what we
//! would add, and a block that can be added and removed again without touching anything else.
//!
//! Pure text in, text out. The caller reads `~/.gitconfig`, shows [`detect`] and [`proposal`] to
//! the user, and writes the result of [`apply`] only after a click. We do not fight other helpers
//! (`gh auth setup-git` writes an empty `helper =` and `!gh auth git-credential`; Git Credential
//! Manager sets its own): our lines are per URL (`[credential "https://github.com"]`), they come
//! after the existing ones, and they carry no empty reset. Files that this file includes are not
//! followed; the dialog says so.

/// The text that opens and closes the block we manage.
pub const BEGIN: &str = "# azlin credential helper: begin (managed by Azlin; remove this block to undo)";
pub const END: &str = "# azlin credential helper: end";

/// One `helper` line found in a configuration file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperLine {
    /// The URL of the `[credential "<url>"]` section; `None` for a plain `[credential]`.
    pub url: Option<String>,
    /// The value (`azlin`, `!gh auth git-credential`, `osxkeychain`, or empty: a reset).
    pub value: String,
    /// 1-based line number.
    pub line: usize,
}

/// What a file says about credentials.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Found {
    pub helpers: Vec<HelperLine>,
    /// `useHttpPath` per section (`None` url = global), as set.
    pub use_http_path: Vec<(Option<String>, bool)>,
    /// Whether the file includes another file (`[include]` / `[includeIf ...]`), which is not read.
    pub has_includes: bool,
    /// Whether our managed block is in the file.
    pub has_our_block: bool,
}

impl Found {
    /// Whether an `azlin` helper is set for `url` or globally.
    #[must_use]
    pub fn azlin_for(&self, url: &str) -> bool {
        self.helpers
            .iter()
            .any(|h| h.value == "azlin" && h.url.as_deref().is_none_or(|u| u.eq_ignore_ascii_case(url)))
    }

    /// Whether a helper that is not ours is set for `url` or globally.
    #[must_use]
    pub fn others_for(&self, url: &str) -> Vec<&HelperLine> {
        self.helpers
            .iter()
            .filter(|h| {
                h.value != "azlin"
                    && !h.value.is_empty()
                    && h.url.as_deref().is_none_or(|u| u.eq_ignore_ascii_case(url))
            })
            .collect()
    }
}

/// Reads the credential sections of a git configuration file.
#[must_use]
pub fn detect(text: &str) -> Found {
    let mut found = Found::default();
    // `None`: outside a credential section.
    let mut section: Option<Option<String>> = None;
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.contains(BEGIN) {
            found.has_our_block = true;
        }
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[') {
            let header = header.split(']').next().unwrap_or_default().trim();
            let lower = header.to_ascii_lowercase();
            if lower == "include" || lower.starts_with("includeif") {
                found.has_includes = true;
            }
            section = credential_section(header);
            continue;
        }
        let Some(url) = &section else { continue };
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = unquote(value.trim());
        match key.as_str() {
            "helper" => found.helpers.push(HelperLine {
                url: url.clone(),
                value,
                line: n + 1,
            }),
            "usehttppath" => found
                .use_http_path
                .push((url.clone(), matches!(value.to_ascii_lowercase().as_str(), "true" | "yes" | "on" | "1"))),
            _ => {}
        }
    }
    found
}

/// `credential` or `credential "url"` as a section header: `Some(None)` for the plain one,
/// `Some(Some(url))` for the URL form, `None` for another section.
fn credential_section(header: &str) -> Option<Option<String>> {
    let (name, rest) = match header.split_once(char::is_whitespace) {
        Some((name, rest)) => (name, Some(rest.trim())),
        None => (header, None),
    };
    if !name.eq_ignore_ascii_case("credential") {
        return None;
    }
    match rest {
        None => Some(None),
        Some(quoted) => Some(Some(unquote(quoted))),
    }
}

fn unquote(value: &str) -> String {
    let value = value.split(" #").next().unwrap_or(value).trim();
    value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(value)
        .to_string()
}

/// The block we would add for `urls` (`https://github.com`, `https://gitlab.com`). With
/// `use_http_path` git sends the repository path too, so two accounts of one host can be told
/// apart; without it only the host is known.
#[must_use]
pub fn proposal(urls: &[&str], use_http_path: bool) -> String {
    let mut out = String::new();
    out.push_str(BEGIN);
    out.push('\n');
    for url in urls {
        out.push_str(&format!("[credential \"{url}\"]\n"));
        out.push_str("\thelper = azlin\n");
        if use_http_path {
            out.push_str("\tuseHttpPath = true\n");
        }
    }
    out.push_str(END);
    out.push('\n');
    out
}

/// The text of `existing` with our block set to `block` (added at the end, or replaced in place).
/// Everything outside the block stays byte for byte.
#[must_use]
pub fn apply(existing: &str, block: &str) -> String {
    let (before, after) = split_block(existing);
    let mut out = String::from(before);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(block);
    if !block.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(after);
    out
}

/// `existing` without our block.
#[must_use]
pub fn remove(existing: &str) -> String {
    let (before, after) = split_block(existing);
    format!("{before}{after}")
}

/// The text before our block and after it; the whole text and `""` when there is no complete
/// block. The block is the last `begin` before the first `end`, so a half block that someone left
/// behind (a `begin` with no `end`) is never taken for ours, and what is in it is never cut.
fn split_block(text: &str) -> (&str, &str) {
    let Some(end_at) = text.find(END) else {
        return (text, "");
    };
    let Some(begin_at) = text.get(..end_at).and_then(|t| t.rfind(BEGIN)) else {
        return (text, "");
    };
    // The block starts at the beginning of its line and ends after the end of its last line.
    let start = text
        .get(..begin_at)
        .and_then(|t| t.rfind('\n'))
        .map_or(0, |i| i + 1);
    let after_end = end_at + END.len();
    let after_end = text.get(after_end..).map_or(text.len(), |rest| {
        after_end + rest.find('\n').map_or(rest.len(), |i| i + 1)
    });
    (
        text.get(..start).unwrap_or_default(),
        text.get(after_end..).unwrap_or_default(),
    )
}

#[cfg(test)]
#[path = "gitconfig_test.rs"]
mod gitconfig_test;
