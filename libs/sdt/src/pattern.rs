//! The path patterns of `sdt.toml` (design 2.3): an exact path, a prefix ending in `*`, a suffix starting with `*`, or a path with
//! `:name` for one segment (and a `*` at the end for the rest). No regular expression. The same matcher is read by the packager,
//! which refuses a pattern it cannot read and a chain of redirects that loops, and by the edge, which answers with it.

use crate::path::fold;

/// The longest pattern, in bytes.
pub const MAX_PATTERN_BYTES: usize = 2048;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Shape {
    Exact(String),
    /// `/guide/*`: the text before the star.
    Prefix(String),
    /// `*.html`: the text after the star.
    Suffix(String),
    /// `/blog/:slug` or `/docs/:lang/*`: segments, and whether a star ends it.
    Params { segments: Vec<Segment>, rest: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Segment {
    Literal(String),
    Param(String),
}

/// A pattern that was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern {
    source: String,
    shape: Shape,
}

/// What a pattern took out of a path: the text under the star and the segments under the `:name`s.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Captures {
    pub star: Option<String>,
    pub params: Vec<(String, String)>,
}

fn param_name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 32 && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

impl Pattern {
    /// Reads a pattern.
    ///
    /// # Errors
    ///
    /// One sentence that names the pattern and the form that is read.
    pub fn parse(text: &str) -> Result<Pattern, String> {
        let say = |why: &str| format!("the pattern {text:?} {why}");
        if text.is_empty() || text.len() > MAX_PATTERN_BYTES {
            return Err(say(&format!("is empty or longer than {MAX_PATTERN_BYTES} bytes")));
        }
        if text.chars().any(char::is_control) {
            return Err(say("holds a control character"));
        }
        let stars = text.matches('*').count();
        if stars > 1 {
            return Err(say("has more than one star: write /prefix/* (a prefix) or *.ext (a suffix)"));
        }
        if stars == 1 && !text.starts_with('*') && !text.ends_with('*') {
            return Err(say("has a star in the middle: write /prefix/* (a prefix) or *.ext (a suffix)"));
        }
        if !text.starts_with('/') && !text.starts_with('*') {
            return Err(say("starts with neither / nor *: a pattern is a path (/guide), a prefix (/guide/*) or a suffix (*.html)"));
        }
        let has_param = text.split('/').any(|segment| segment.starts_with(':'));
        let shape = if has_param {
            if text.starts_with('*') {
                return Err(say("mixes a suffix and a :name: a :name belongs in a path that starts with /"));
            }
            let (body, rest) = match text.strip_suffix("/*") {
                Some(body) => (body, true),
                None if text.ends_with('*') => return Err(say("has a star that does not follow a /: write /docs/:lang/*")),
                None => (text, false),
            };
            let mut segments = Vec::new();
            let mut names: Vec<&str> = Vec::new();
            for segment in body.split('/').skip(1) {
                if let Some(name) = segment.strip_prefix(':') {
                    if !param_name_ok(name) {
                        return Err(say(&format!("has the name :{name}, and a name is 1 to 32 characters a-z, 0-9 or _, starting with a letter")));
                    }
                    if names.contains(&name) {
                        return Err(say(&format!("has the name :{name} twice")));
                    }
                    names.push(name);
                    segments.push(Segment::Param(name.to_string()));
                } else {
                    segments.push(Segment::Literal(segment.to_string()));
                }
            }
            Shape::Params { segments, rest }
        } else if let Some(prefix) = text.strip_suffix('*') {
            Shape::Prefix(prefix.to_string())
        } else if let Some(suffix) = text.strip_prefix('*') {
            Shape::Suffix(suffix.to_string())
        } else {
            Shape::Exact(text.to_string())
        };
        Ok(Pattern { source: text.to_string(), shape })
    }

    /// The text of the pattern.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.source
    }

    /// Whether the pattern has a star.
    #[must_use]
    pub fn has_star(&self) -> bool {
        matches!(self.shape, Shape::Prefix(_) | Shape::Suffix(_) | Shape::Params { rest: true, .. })
    }

    /// The names of the `:name` segments.
    #[must_use]
    pub fn param_names(&self) -> Vec<&str> {
        match &self.shape {
            Shape::Params { segments, .. } => segments.iter().filter_map(|segment| if let Segment::Param(name) = segment { Some(name.as_str()) } else { None }).collect(),
            _ => Vec::new(),
        }
    }

    /// The captures when the pattern matches `path`.
    #[must_use]
    pub fn matches(&self, path: &str) -> Option<Captures> {
        match &self.shape {
            Shape::Exact(exact) => (exact == path).then(Captures::default),
            Shape::Prefix(prefix) => path.strip_prefix(prefix.as_str()).map(|rest| Captures { star: Some(rest.to_string()), params: Vec::new() }),
            Shape::Suffix(suffix) => path.strip_suffix(suffix.as_str()).map(|rest| Captures { star: Some(rest.to_string()), params: Vec::new() }),
            Shape::Params { segments, rest } => {
                let mut parts = path.strip_prefix('/')?.split('/');
                let mut params = Vec::new();
                for segment in segments {
                    let part = parts.next()?;
                    match segment {
                        Segment::Literal(literal) if literal == part => {}
                        Segment::Literal(_) => return None,
                        Segment::Param(name) if !part.is_empty() => params.push((name.clone(), part.to_string())),
                        Segment::Param(_) => return None,
                    }
                }
                if *rest {
                    Some(Captures { star: Some(parts.collect::<Vec<_>>().join("/")), params })
                } else {
                    // Only whether something is left matters: a rule is asked about many beginnings of one long path.
                    parts.next().is_none().then_some(Captures { star: None, params })
                }
            }
        }
    }

    /// Whether the pattern matches `path` once case is folded: the check that two rules do not take one path on a disk that folds case.
    #[must_use]
    pub fn matches_folded(&self, path: &str) -> bool {
        self.matches(&fold(path)).is_some()
    }
}

/// The target of a rule with the star and the `:name`s filled in from `captures`.
#[must_use]
pub fn expand(to: &str, captures: &Captures) -> String {
    let mut out = String::with_capacity(to.len());
    let mut rest = to;
    while let Some(at) = rest.find(['*', ':']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if let Some(after) = tail.strip_prefix('*') {
            out.push_str(captures.star.as_deref().unwrap_or(""));
            rest = after;
        } else {
            let name_len = tail[1..].bytes().take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_').count();
            let name = &tail[1..=name_len];
            if let Some((_, value)) = captures.params.iter().find(|(known, _)| known == name) {
                out.push_str(value);
                rest = &tail[1 + name_len..];
            } else {
                out.push(':');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
#[path = "pattern_test.rs"]
mod tests;
