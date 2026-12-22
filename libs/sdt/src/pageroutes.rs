//! The patterns of `pages[].match` and the one rule that says which of them takes a path. It is the matching of Azul's
//! `AppConfig::add_route` (`match_route_for_path` in core/src/resources.rs), so a desktop app that becomes a site answers an address with the
//! same route as before. Azul's function and this one are held to the same table of cases, `pageroutes_cases.txt`.
//!
//! - A pattern and a path are cut at `/`; empty parts do not count, so `/about`, `/about/` and `//about` are one path.
//! - `:name` takes one part. `*` as the last part takes the rest, also nothing: `/admin/*` takes `/admin`, `/admin/` and `/admin/a/b`.
//!   (Azul has no `*`; a table without one gives the same answer in both.)
//! - The pattern with the most literal parts wins. On a tie one without a star wins against one with a star, then the first in the list.
//!
//! This says which route shows an address. How long a page is kept is asked in the order of the file ([`crate::sitemeta_web::PagePlans::of`]).
//!
//! The rules of `cache`, `headers`, `redirects` and the like keep the older patterns of `pattern.rs` (first match, `*.ext`).

/// The longest pattern, in bytes, and the most parts of one.
pub const MAX_ROUTE_BYTES: usize = 2048;
pub const MAX_ROUTE_PARTS: usize = 64;

/// The cases that this file, Azul and the script in the browser are held to. A line is `PATTERN PATTERN ... | PATH | the pattern that takes it`
/// (`-` for none); `#` starts a comment.
pub static CASES: &str = include_str!("pageroutes_cases.txt");

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Literal(String),
    Name(String),
}

/// A pattern that was read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoutePattern {
    text: String,
    parts: Vec<Part>,
    /// It ends in `*`.
    rest: bool,
}

fn parts_of(path: &str) -> impl Iterator<Item = &str> {
    path.split('/').filter(|part| !part.is_empty())
}

impl RoutePattern {
    /// Reads a pattern.
    ///
    /// # Errors
    ///
    /// One sentence that names the pattern and the form that is read.
    pub fn parse(text: &str) -> Result<RoutePattern, String> {
        let say = |why: &str| format!("the pattern {text:?} {why}");
        if text.len() > MAX_ROUTE_BYTES {
            return Err(say(&format!("is longer than {MAX_ROUTE_BYTES} bytes")));
        }
        if !text.starts_with('/') {
            return Err(say("does not start with /: write a page (/about), /blog/* or /user/:id"));
        }
        if let Some(c) = text.chars().find(|c| c.is_control() || matches!(c, '?' | '#' | '\\' | ' ')) {
            return Err(say(&format!("holds {c:?}, which is no part of a path")));
        }
        let all: Vec<&str> = parts_of(text).collect();
        if all.len() > MAX_ROUTE_PARTS {
            return Err(say(&format!("has {} parts and the most is {MAX_ROUTE_PARTS}", all.len())));
        }
        let rest = all.last() == Some(&"*");
        let mut parts: Vec<Part> = Vec::with_capacity(all.len());
        for part in &all[..all.len() - usize::from(rest)] {
            if part.contains('*') {
                return Err(say("has a star that is not its whole last part: write /blog/* for everything below /blog"));
            }
            match part.strip_prefix(':') {
                None => parts.push(Part::Literal((*part).to_string())),
                Some(name) => {
                    if name.is_empty() || name.len() > 32 || !name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) {
                        return Err(say(&format!("has the name {part:?}: a name is 1 to 32 letters, digits, _ or -, starting with a letter")));
                    }
                    if parts.contains(&Part::Name(name.to_string())) {
                        return Err(say(&format!("has the name {part} twice")));
                    }
                    parts.push(Part::Name(name.to_string()));
                }
            }
        }
        Ok(RoutePattern { text: text.to_string(), parts, rest })
    }

    /// The pattern as it is written.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether the pattern takes `path`. It allocates nothing.
    #[must_use]
    pub fn takes(&self, path: &str) -> bool {
        let mut parts = parts_of(path);
        for part in &self.parts {
            match (part, parts.next()) {
                (_, None) => return false,
                (Part::Literal(literal), Some(have)) if literal != have => return false,
                _ => {}
            }
        }
        self.rest || parts.next().is_none()
    }

    /// The names of the pattern and what `path` has in their places; `None` when it does not take the path.
    #[must_use]
    pub fn names<'a>(&'a self, path: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
        self.takes(path).then(|| self.parts.iter().zip(parts_of(path)).filter_map(|(part, have)| if let Part::Name(name) = part { Some((name.as_str(), have)) } else { None }).collect())
    }

    /// Whether the pattern is one page: no `:name` and no star.
    #[must_use]
    pub fn is_one_page(&self) -> bool {
        !self.rest && self.parts.iter().all(|part| matches!(part, Part::Literal(_)))
    }

    /// Whether every path that `other` takes is one that this pattern takes.
    #[must_use]
    pub fn covers(&self, other: &RoutePattern) -> bool {
        let long_enough = if self.rest { self.parts.len() <= other.parts.len() } else { !other.rest && self.parts.len() == other.parts.len() };
        long_enough && self.parts.iter().zip(&other.parts).all(|(part, theirs)| matches!(part, Part::Name(_)) || part == theirs)
    }

    /// The order of two patterns that take the same path: the larger one wins.
    fn rank(&self) -> (usize, bool) {
        (self.parts.iter().filter(|part| matches!(part, Part::Literal(_))).count(), !self.rest)
    }
}

/// The place of the pattern that takes `path`.
#[must_use]
pub fn best<'a>(patterns: impl IntoIterator<Item = &'a RoutePattern>, path: &str) -> Option<usize> {
    let mut best: Option<(usize, (usize, bool))> = None;
    for (at, pattern) in patterns.into_iter().enumerate() {
        let rank = pattern.rank();
        if best.is_none_or(|(_, have)| rank > have) && pattern.takes(path) {
            best = Some((at, rank));
        }
    }
    best.map(|(at, _)| at)
}

#[cfg(test)]
#[path = "pageroutes_test.rs"]
mod tests;
