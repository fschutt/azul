//! The file that PHP ran before each script of the old site (`auto_prepend_file`) and the one after it (`auto_append_file`). Such a file is
//! often the sign-in of a folder. The build has one of each for all its scripts, so a line is taken only when it is for the whole site and
//! names the place of a file in the build (`/app/inc/start.php`). For every other one there is no package, and a sentence that says what to
//! do: a site without its sign-in is worse than none.

use super::{detect::Refusal, sdtwrite::is_plain};

/// The folder of the site in the app runner.
const APP: &str = "/app/";

/// The two settings.
pub static ALL: [When; 2] = [When::Before, When::After];

/// Where a person writes the new line. The old server may still take its files from this repository, and it has no `/app/`.
const COPY: &str = "in a copy of this settings file in a folder DIR beside the repository, and package with --overlay DIR (or in the file itself, when the old server never gets this change: PHP would stop there)";

/// When PHP runs the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    Before,
    After,
}

impl When {
    /// The setting `key`, when it is one of the two.
    #[must_use]
    pub fn of(key: &str) -> Option<When> {
        ALL.into_iter().find(|when| key.eq_ignore_ascii_case(when.key()))
    }

    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            When::Before => "auto_prepend_file",
            When::After => "auto_append_file",
        }
    }
}

/// For which scripts a line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Site,
    /// A folder, the files of a `<Files>`, some addresses.
    Part,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    /// `none`: no file runs.
    Nothing,
    File(String),
    /// The line is there, and what it says cannot be read.
    Unread,
}

impl Value {
    /// A value of which the reader of the file has taken the word `none` away already.
    #[must_use]
    pub fn of(text: &str) -> Value {
        if text.is_empty() {
            Value::Nothing
        } else {
            Value::File(text.to_string())
        }
    }
}

/// One line of a settings file of the old server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub path: String,
    pub line: usize,
    pub when: When,
    pub value: Value,
    pub reach: Reach,
}

impl Line {
    fn text(&self) -> String {
        let value = match &self.value {
            Value::Nothing => "none".to_string(),
            Value::File(name) => shown(name),
            Value::Unread => "something that cannot be read".to_string(),
        };
        let part = match self.reach {
            Reach::Site => "",
            Reach::Part => ", for a part of the site",
        };
        format!("{}:{} says {value}{part}", self.path, self.line)
    }
}

/// A name for a message: no signs that a terminal obeys.
fn shown(name: &str) -> String {
    name.chars().filter(|sign| !sign.is_control()).take(300).collect()
}

/// The files that can be meant.
pub struct Site<'a> {
    /// Whether the repository (or the overlay) has a file.
    pub has: &'a dyn Fn(&str) -> bool,
    /// The folder of the app and the served folder, each with a `/` at its end, or nothing for the top of the repository.
    pub app: &'a str,
    pub served: &'a str,
}

impl Site<'_> {
    /// The path in the app folder of a value that names a place in the build and nothing else.
    fn at<'v>(&self, value: &'v str) -> Option<&'v str> {
        value.strip_prefix(APP).filter(|inside| is_plain(inside) && inside.split('/').all(|part| !matches!(part, "" | "." | "..")) && (self.has)(&format!("{}{inside}", self.app)))
    }

    /// The file whose path ends most like the one of the old machine: a guess, for the person who knows.
    fn guess(&self, value: &str) -> Option<String> {
        let parts: Vec<&str> = value.split(['/', '\\']).filter(|part| !matches!(*part, "" | "." | "..")).collect();
        (0..parts.len()).find_map(|from| {
            let end = parts[from..].join("/");
            [self.served, self.app].iter().map(|dir| format!("{dir}{end}")).find(|path| (self.has)(path))?.strip_prefix(self.app).filter(|inside| is_plain(inside)).map(str::to_string)
        })
    }
}

/// The file for `when` that all of `lines` agree on, as the build has it.
///
/// # Errors
/// What a person has to do first, when the lines are not one file for the whole site or do not name it by its place in the build.
pub fn settle(lines: &[Line], when: When, site: &Site<'_>) -> Result<Option<String>, Refusal> {
    let key = when.key();
    let refusal = |text: String, fix: String| Refusal { code: "pkg-start-file", text, fix };
    let mut lines = lines.iter().filter(|line| line.when == when).collect::<Vec<_>>();
    if lines.iter().all(|line| line.value == Value::Nothing) {
        return Ok(None);
    }
    lines.dedup_by(|one, before| one.value == before.value && one.reach == Reach::Site && before.reach == Reach::Site);
    let [Line { path, line, value, reach: Reach::Site, .. }] = lines[..] else {
        let all: Vec<String> = lines.iter().map(|line| line.text()).collect();
        return Err(refusal(
            format!("{key} is not one file for the whole site, and the package has one for all its scripts: {}", all.join("; ")),
            "package with --overlay DIR, a folder beside the repository with copies of these settings files without the lines and of the scripts that need the file, with a require of it at their top (or change them here, when the old server never gets this change)".to_string(),
        ));
    };
    match value {
        Value::Nothing => Ok(None),
        Value::Unread => Err(refusal(format!("{path}:{line} says something of {key} that cannot be read"), format!("write the line as {key} = {APP} and the path of the file in the site {COPY}"))),
        Value::File(name) => match site.at(name) {
            Some(inside) => Ok(Some(format!("{APP}{inside}"))),
            None => Err(refusal(
                format!("{path}:{line}: {key} is {}, and this is no place of a file in the package", shown(name)),
                site.guess(name).map_or_else(
                    || format!("put the file into the repository, and name it by {APP} and its path {COPY}"),
                    |inside| format!("if {}{inside} is that file, write {APP}{inside} {COPY}; if not, put the right one into the repository first", site.app),
                ),
            )),
        },
    }
}

#[cfg(test)]
#[path = "startfile_test.rs"]
mod tests;
