//! The folders that asked for a password on the old server (`AuthType`, `Require valid-user` in an `.htaccess`), as `access` of `azproxy.json`: only
//! who has signed in gets them. The accounts of the old server do not come along, so the owner invites the people. What cannot be said that way
//! is refused: a folder that was closed is never packaged open without a word.

use std::collections::BTreeSet;

use azlin_sdt::{
    access::{Mode, MAX_PATTERN, MAX_REQUIRE, WHOLE_SITE},
    pattern::Pattern,
    sitemeta::SiteMeta,
};

use super::{htaccess::Front, Refusal};

/// How a visitor signs in where the old server asked for a password: with no provider, no list and no table to name first.
pub const MODE: Mode = Mode::Passkeys;

/// What a line says of the password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Says {
    /// Who may (`Require valid-user`).
    May(String),
    /// Which accounts there are (`AuthUserFile`).
    Accounts(String),
    /// How it looks (`AuthName`, `AuthType`).
    Form,
}

/// One such line: its place, and the regular expression of the `<Files>` it stands in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub place: String,
    pub files: Option<String>,
    pub says: Says,
}

/// The paths behind a password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Paths {
    These(Vec<String>),
    /// There is no pattern for them.
    Unread,
}

/// A folder, or the files of a `<Files>`, that asked for a password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Password {
    /// Its first line: `PATH:LINE`.
    pub place: String,
    /// The folder of the `.htaccess` (`/kasse/`).
    pub dir: String,
    pub paths: Paths,
    /// The lines that say who gets in, without their order.
    pub who: BTreeSet<String>,
}

impl Password {
    /// What was closed, for a person.
    fn shown(&self) -> String {
        match &self.paths {
            Paths::These(patterns) => patterns.join(", "),
            Paths::Unread => format!("files in {}", self.dir),
        }
    }
}

/// The patterns of a `<Files>` in the folder `dir`. A pattern without a folder is for the whole site, so only the top one has any, and a file that
/// answers for its folder has other addresses than its name.
fn patterns_of(regex: &str, dir: &str) -> Paths {
    let Some(body) = regex.trim_start_matches('^').strip_suffix('$').filter(|_| dir == "/") else { return Paths::Unread };
    let plain = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    let (start, list) = match body.strip_prefix("\\.") {
        Some(endings) => ("*.", endings.trim_start_matches('(').trim_start_matches("?:").trim_end_matches(')')),
        // Without its first sign it is for every name that ends so.
        None if !regex.starts_with('^') => return Paths::Unread,
        None => ("*/", body.trim_start_matches('(').trim_start_matches("?:").trim_end_matches(')')),
    };
    // `^a|b$` is every name that begins with a or ends with b.
    let grouped = !list.contains('|') || body.trim_start_matches("\\.").starts_with('(') && body.ends_with(')');
    let names: Vec<String> = list.split('|').map(|name| name.replace("\\.", ".").replace("\\-", "-")).collect();
    let is_index = |name: &str| ["index.", "default."].iter().any(|index| name.to_ascii_lowercase().starts_with(index)) || ["php", "phtml", "html", "htm", "shtml"].iter().any(|ending| name.eq_ignore_ascii_case(ending));
    // A dot without its backslash stands for any sign: the pattern would close less.
    let exact = !list.replace("\\.", "").contains('.');
    if exact && grouped && names.iter().all(|name| plain(name) && !is_index(name)) {
        Paths::These(names.iter().map(|name| format!("{start}{name}")).collect())
    } else {
        Paths::Unread
    }
}

/// The rows of one `.htaccess` in the folder `dir`. Lines that name accounts and say nowhere who may (the server had the rest in its own settings)
/// close the folder.
#[must_use]
pub fn of_lines(dir: &str, lines: &[Line]) -> Vec<Password> {
    let mut scopes: Vec<Option<&String>> = Vec::new();
    for line in lines.iter().filter(|line| matches!(line.says, Says::May(_))) {
        if !scopes.contains(&line.files.as_ref()) {
            scopes.push(line.files.as_ref());
        }
    }
    if scopes.is_empty() && !lines.is_empty() {
        scopes.push(None);
    }
    scopes
        .into_iter()
        .filter_map(|scope| {
            let of_scope = || lines.iter().filter(move |line| line.files.is_none() || line.files.as_ref() == scope);
            let who = of_scope().filter_map(|line| match &line.says {
                Says::May(text) | Says::Accounts(text) => Some(text.clone()),
                Says::Form => None,
            });
            let paths = scope.map_or_else(|| Paths::These(vec![format!("{dir}*")]), |regex| patterns_of(regex, dir));
            Some(Password { place: of_scope().next()?.place.clone(), dir: dir.to_string(), paths, who: who.collect() })
        })
        .collect()
}

/// The other addresses of what `require` closes: Apache asked for the password of the file that it answered with in the end, and the proxy looks at the
/// address of the visitor. `pages` are an address and its script, `fronts` a folder and the script for all that is no file in it.
fn add_ways(require: &mut Vec<String>, pages: &[(String, String)], fronts: &[Front]) {
    let closed: Vec<Pattern> = require.iter().filter_map(|text| Pattern::parse(text).ok()).collect();
    let is_closed = |script: &str| closed.iter().any(|pattern| pattern.matches(script).is_some());
    let of_pages = pages.iter().filter(|(_, script)| is_closed(script)).map(|(path, _)| path.clone());
    let of_fronts = fronts.iter().filter(|front| is_closed(&front.script)).map(|front| format!("{}*", front.dir));
    for way in of_pages.chain(of_fronts).filter(|way| !is_closed(way)) {
        if !require.contains(&way) {
            require.push(way);
        }
    }
}

/// The patterns for `require` of all rows together, with every address that leads to what they close.
///
/// # Errors
///
/// Files that no pattern names, and folders that let different people in: a site has one list, so who may into the one would get into the other.
pub fn settle(rows: &[Password], pages: &[(String, String)], fronts: &[Front]) -> Result<Vec<String>, Refusal> {
    let refuse = |place: &str, why: String| Refusal {
        code: "pkg-password",
        text: format!("{place}: {why}"),
        fix: "close the paths yourself, \"access\": { \"mode\": \"passkeys\", \"require\": [\"/PATH/*\"] } in .azproxy/azproxy.json, and package with --overlay DIR, a folder beside the repository with a copy of that .htaccess without the lines about the password".to_string(),
    };
    let mut require: Vec<String> = Vec::new();
    for row in rows {
        match &row.paths {
            Paths::Unread => return Err(refuse(&row.place, format!("this asks for a password for {}, and azproxy has no pattern for them", row.shown()))),
            Paths::These(patterns) => patterns.iter().for_each(|pattern| {
                if !require.contains(pattern) {
                    require.push(pattern.clone());
                }
            }),
        }
        if let Some(other) = rows.first().filter(|first| first.who != row.who) {
            return Err(refuse(&row.place, format!("this lets other people in at {} than {} does at {}, and azproxy has one list of people for a site", row.shown(), other.place, other.shown())));
        }
    }
    add_ways(&mut require, pages, fronts);
    if require.iter().any(|pattern| pattern == WHOLE_SITE) {
        return Ok(vec![WHOLE_SITE.to_string()]);
    }
    if let Some(row) = rows.first().filter(|_| require.len() > MAX_REQUIRE || require.iter().any(|pattern| pattern.len() > MAX_PATTERN || Pattern::parse(pattern).is_err())) {
        return Err(refuse(&row.place, format!("{} folders and files ask for a password, and access takes {MAX_REQUIRE} paths of at most {MAX_PATTERN} characters", require.len())));
    }
    Ok(require)
}

/// Whether the version keeps everybody from all that `pattern` names who has not signed in or holds no preview link.
#[must_use]
pub fn is_closed(meta: &SiteMeta, pattern: &str) -> bool {
    let closes = |text: &String| text == WHOLE_SITE || text == pattern || Pattern::parse(text).is_ok_and(|_| text.strip_suffix('*').is_some_and(|start| !start.contains([':', '*']) && pattern.starts_with(start)));
    meta.routes.deny.iter().chain(&meta.routes.preview_only).chain(meta.access.iter().flat_map(|access| &access.require)).any(closes)
}

/// The passwords of `before` that the version does not have: the overlay has a copy of the `.htaccess` without the lines, and nothing else closes the
/// paths. A sentence for each, which nobody may miss.
#[must_use]
pub fn left_open(before: &[Password], meta: &SiteMeta) -> Vec<String> {
    let is_open = |row: &&Password| match &row.paths {
        Paths::These(patterns) => patterns.iter().any(|pattern| !is_closed(meta, pattern)),
        Paths::Unread => !is_closed(meta, &format!("{}*", row.dir)),
    };
    let line = |row: &Password| {
        format!(
            "{} asks for a password, and the copy in the overlay does not: EVERYBODY gets {} now. To close it, write \"access\": {{ \"mode\": \"{}\", \"require\": [\"{}*\"] }} into .azproxy/azproxy.json",
            row.place,
            row.shown(),
            MODE.word(),
            row.dir
        )
    };
    before.iter().filter(is_open).map(line).collect()
}

#[cfg(test)]
#[path = "passwords_test.rs"]
mod tests;
