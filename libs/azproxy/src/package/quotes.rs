//! Whether the old server put a `\` before every quote of a visitor's text (`magic_quotes_gpc` of PHP 5), and which line of which file says
//! so. The review, the start file and the router of the build all take the one [`Escaping`] of a site, so none of them can say something else.
//!
//! Apache asked folder by folder. The build escapes before it knows which script will answer, so one line that turns it on counts for the
//! whole site, wherever it stands, and each line that says otherwise is in the review: a `\` too many is seen, one that is missing lets a
//! visitor write into the SQL.

use super::{
    phpscan::{lex_full, Tok},
    review::Review,
    skeleton::{before, ident, op, word},
};

/// A setting of PHP 5 that changed what a script got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Gpc,
    /// `filter.default = magic_quotes` did the same up to PHP 7.3.
    Filter,
    /// Wrote `''` and not `\'`.
    Sybase,
    /// Escaped what came from files and from the database.
    Runtime,
}

/// What a line makes of its setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turned {
    On,
    Off,
}

/// A line of `.htaccess`, `.user.ini` or `php.ini` with one of the settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// From the top of the repository.
    pub path: String,
    pub line: usize,
    pub setting: Setting,
    pub turned: Turned,
}

impl Line {
    /// The line `KEY VALUE`; `None` for another setting.
    #[must_use]
    pub fn read(path: &str, line: usize, key: &str, value: &str) -> Option<Line> {
        let value = value.trim().to_ascii_lowercase();
        let setting = match key.to_ascii_lowercase().as_str() {
            "magic_quotes_gpc" => Setting::Gpc,
            "magic_quotes_sybase" => Setting::Sybase,
            "magic_quotes_runtime" => Setting::Runtime,
            // The filter with another name does what PHP 8 does with it.
            "filter.default" if value == "magic_quotes" => Setting::Filter,
            _ => return None,
        };
        // A value that nobody knows counts as on.
        let turned = if ["off", "0", "no", "false", "none", ""].contains(&value.as_str()) { Turned::Off } else { Turned::On };
        Some(Line { path: path.to_string(), line, setting, turned })
    }

    /// The setting and what the line makes of it.
    #[must_use]
    pub fn what(&self) -> &'static str {
        match (self.setting, self.turned) {
            (Setting::Gpc, Turned::On) => "magic_quotes_gpc on",
            (Setting::Gpc, Turned::Off) => "magic_quotes_gpc off, and the build escapes here too",
            (Setting::Filter, Turned::On | Turned::Off) => "filter.default magic_quotes",
            (Setting::Sybase, Turned::On) => "magic_quotes_sybase on",
            (Setting::Sybase, Turned::Off) => "magic_quotes_sybase off",
            (Setting::Runtime, Turned::On) => "magic_quotes_runtime on",
            (Setting::Runtime, Turned::Off) => "magic_quotes_runtime off",
        }
    }

    fn escapes(&self) -> bool {
        match (self.setting, self.turned) {
            (Setting::Gpc | Setting::Filter, Turned::On) => true,
            (Setting::Gpc | Setting::Filter, Turned::Off) | (Setting::Sybase | Setting::Runtime, _) => false,
        }
    }
}

/// Whether the build escapes what a visitor sends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Escaping {
    /// No file of the site asks for it.
    #[default]
    Unneeded,
    /// This line does.
    Needed(Line),
}

impl Escaping {
    /// What the lines of all files of the site say together.
    #[must_use]
    pub fn of(lines: &[Line]) -> Escaping {
        lines.iter().find(|line| line.escapes()).map_or(Escaping::Unneeded, |line| Escaping::Needed(line.clone()))
    }

    #[must_use]
    pub fn is_needed(&self) -> bool {
        match self {
            Escaping::Unneeded => false,
            Escaping::Needed(_) => true,
        }
    }

    /// The line that asks for it, for the router of the build: its place and its setting.
    #[must_use]
    pub fn why(&self) -> Option<String> {
        match self {
            Escaping::Unneeded => None,
            Escaping::Needed(line) => Some(format!("{}:{} {}", line.path.replace(char::is_control, "?"), line.line, line.what())),
        }
    }
}

impl Review {
    /// The lines of the old server about quotes: the one that counts, the ones that say otherwise, and the ones that the build does not follow.
    pub(super) fn quotes(&mut self, lines: &[Line], escaping: &Escaping) {
        match escaping {
            Escaping::Unneeded => {}
            Escaping::Needed(line) => self.add("magic-quotes", &line.path, line.line, line.what()),
        }
        for line in lines {
            match (line.setting, line.turned) {
                (Setting::Gpc, Turned::Off) if escaping.is_needed() => self.add("magic-quotes", &line.path, line.line, line.what()),
                (Setting::Sybase | Setting::Runtime, Turned::On) => self.add("magic-quotes-other", &line.path, line.line, line.what()),
                (Setting::Gpc | Setting::Filter, _) | (Setting::Sybase | Setting::Runtime, Turned::Off) => {}
            }
        }
    }
}

/// The functions that read a query string and escaped it as well. The build of a site with [`Escaping::Needed`] calls `azl_parse_str` and
/// `azl_mb_parse_str` of `compat/azl-compat.php` for them (`legacy.rs`).
pub static PARSERS: [&str; 2] = ["parse_str", "mb_parse_str"];

fn names_one(text: &[u8]) -> bool {
    // The longer name has the shorter one in it.
    text.windows(PARSERS[0].len()).any(|part| part.eq_ignore_ascii_case(PARSERS[0].as_bytes()))
}

/// The places of a PHP file where one of [`PARSERS`] may still run without the escaping, with the line of each: its name in a text
/// (`call_user_func('parse_str', ...)`, `eval`), under another name, or in a file that is too large to be changed.
#[must_use]
pub fn unescaped(source: &[u8]) -> Vec<(usize, &'static str)> {
    if !names_one(source) {
        return Vec::new();
    }
    let lexed = lex_full(source, true);
    if lexed.capped {
        return vec![(1, "parse_str in a file that is too large to be changed")];
    }
    let tokens = &lexed.tokens;
    let is_parser = |at: usize| ident(tokens, at).is_some_and(|name| PARSERS.iter().any(|parser| name.eq_ignore_ascii_case(parser)));
    let mut out = Vec::new();
    for (at, token) in tokens.iter().enumerate() {
        let what = match &token.tok {
            Tok::Str(_) if names_one(&source[token.start..token.end]) => {
                let only_asks = op(tokens, before(at, 1), "(") && ["function_exists", "is_callable"].iter().any(|asks| word(tokens, before(at, 2), asks));
                if only_asks {
                    continue;
                }
                "parse_str in a text"
            }
            // `use function parse_str as read;`
            Tok::Ident(_) if is_parser(at) && word(tokens, at + 1, "as") => "parse_str under another name",
            _ => continue,
        };
        out.push((token.line, what));
    }
    out
}

#[cfg(test)]
#[path = "quotes_test.rs"]
mod tests;
