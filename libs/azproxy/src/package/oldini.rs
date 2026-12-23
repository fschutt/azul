//! The settings files that PHP itself read on the old server: `.user.ini` (PHP as CGI or FPM), `php.ini`, `php5.ini` and `php53.ini` in the
//! folders of the site. PHP in the app runner reads none of them, so the build has to say what they say: a setting of the served folder that is about the
//! site goes into `azrun.ini` like a `php_value` of `.htaccess`, and each line that does not is in the review, by its name alone. The files
//! that run before and after each script are for [`startfile`] to settle, wherever they are named.

use super::{
    htaccess::Rules,
    quotes, review,
    review::Review,
    sdtwrite::is_plain,
    startfile::{self, Reach, Value, When},
};

/// Whether `name` is the one of such a file: `php.ini` with or without the version of the PHP that a host had several of.
#[must_use]
pub fn is_name(name: &str) -> bool {
    name == ".user.ini" || name.strip_prefix("php").and_then(|rest| rest.strip_suffix(".ini")).is_some_and(|version| version.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.'))
}

/// Settings about the site. The others are about the machine (`extension`, `session.save_path`, `error_log`) or may hold a password.
static TAKEN: [&str; 26] = [
    "allow_url_fopen", "arg_separator.input", "arg_separator.output", "auto_detect_line_endings", "date.timezone", "default_charset", "default_mimetype", "default_socket_timeout", "error_reporting", "max_execution_time",
    "max_file_uploads", "max_input_nesting_level", "max_input_time", "max_input_vars", "memory_limit", "output_buffering", "post_max_size", "precision", "request_order", "serialize_precision", "short_open_tag", "upload_max_filesize", "user_agent",
    "variables_order", "pcre.backtrack_limit", "pcre.recursion_limit",
];
/// The same for all settings that start like this.
static TAKEN_STARTS: [&str; 5] = ["mbstring.", "session.cookie_", "session.gc_", "session.use_", "session.name"];

fn is_taken(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    TAKEN.contains(&key.as_str()) || TAKEN_STARTS.iter().any(|start| key.starts_with(start))
}

/// Where a file stands, seen from the served folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// In it: its lines are for the whole site.
    Served,
    /// In a folder of it: they are for that folder, and the app has one settings file.
    Below,
    /// In a folder that holds it.
    Above,
    Elsewhere,
}

impl Place {
    /// `served` is the served folder with a `/` at its end, or nothing for the top of the repository.
    #[must_use]
    pub fn of(path: &str, served: &str) -> Place {
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let dir = if dir.is_empty() { String::new() } else { format!("{dir}/") };
        if dir == served {
            Place::Served
        } else if dir.starts_with(served) {
            Place::Below
        } else if served.starts_with(&dir) {
            Place::Above
        } else {
            Place::Elsewhere
        }
    }
}

/// A line of a settings file, as PHP reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Setting { line: usize, key: String, value: String, part: Part },
    /// PHP or this program makes nothing of it. `start` is there when it is about one of the files that run around each script.
    Unread { line: usize, start: Option<When> },
}

/// Whether a section stands above a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Whole,
    /// `[HOST=...]`, `[PATH=...]`: for some addresses only.
    Section,
}

/// The value behind the `=`; `None` for one that goes on in the next line.
fn value_of(raw: &str) -> Option<String> {
    let raw = raw.trim();
    for quote in ['"', '\''] {
        if let Some(rest) = raw.strip_prefix(quote) {
            let (value, after) = rest.split_once(quote)?;
            let after = after.trim_start();
            return (after.is_empty() || after.starts_with(';')).then(|| value.to_string());
        }
    }
    let value = raw.split(';').next().unwrap_or_default().trim();
    let is_nothing = ["none", "null"].iter().any(|word| value.eq_ignore_ascii_case(word));
    Some(if is_nothing { String::new() } else { value.to_string() })
}

/// The lines of a file that say something.
#[must_use]
pub fn read(text: &str) -> Vec<Line> {
    let mut part = Part::Whole;
    let mut out = Vec::new();
    // PHP ends a line at a lone `\r` as well.
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
    for (at, raw) in text.lines().enumerate() {
        let line = at + 1;
        let raw = raw.trim();
        if raw.is_empty() || raw.starts_with(';') || raw.starts_with('#') {
            continue;
        }
        if let Some(name) = raw.strip_prefix('[') {
            let name = name.trim_start().to_ascii_lowercase();
            part = if name.starts_with("host") || name.starts_with("path") { Part::Section } else { Part::Whole };
            continue;
        }
        let setting = raw.split_once('=').and_then(|(key, value)| {
            let key = key.trim();
            let is_name = !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
            is_name.then(|| value_of(value)).flatten().map(|value| (key.to_string(), value))
        });
        let unread = || Line::Unread { line, start: When::of(raw.split(['=', ' ', '\t']).next().unwrap_or_default()) };
        out.push(setting.map_or_else(unread, |(key, value)| Line::Setting { line, key, value, part }));
    }
    out
}

/// The settings that wait for the rules of `.htaccess`, which win: the path and the line, the setting and its value.
pub type Waiting = Vec<(String, usize, String, String)>;

/// Takes the file at `path`: what it says of quotes goes into `rules`, a setting for the build into `waiting`, and all else into the review.
pub fn take(rules: &mut Rules, waiting: &mut Waiting, review: &mut Review, path: &str, place: Place, text: &str) {
    let mut start = |line: usize, when: When, value: Value, part: Part| {
        let reach = match (place, part) {
            (Place::Below, _) | (_, Part::Section) => Reach::Part,
            (Place::Served | Place::Above | Place::Elsewhere, Part::Whole) => Reach::Site,
        };
        rules.starts.push(startfile::Line { path: path.to_string(), line, when, value, reach });
    };
    for found in read(text) {
        let (line, key, value, part) = match found {
            Line::Unread { line, start: Some(when) } => {
                start(line, when, Value::Unread, Part::Whole);
                continue;
            }
            Line::Unread { line, start: None } => {
                review.add("old-settings", path, line, "this line is not read");
                continue;
            }
            Line::Setting { line, key, value, part } => (line, key, value, part),
        };
        if let Some(when) = When::of(&key) {
            start(line, when, Value::of(&value), part);
        } else if let Some(said) = quotes::Line::read(path, line, &key, &value) {
            rules.quotes.push(said);
        } else if review::is_gone(&key) {
            review.gone(path, line, &key, &value);
        } else if place == Place::Served && part == Part::Whole && is_taken(&key) && (value.is_empty() || is_plain(&value)) {
            waiting.push((path.to_string(), line, key, value));
        } else {
            review.add("old-settings", path, line, key);
        }
    }
}

/// Puts the settings that waited behind the ones of `.htaccess`. Where two files say different things, the later one is in the review.
pub fn settle(rules: &mut Rules, waiting: Waiting, review: &mut Review) {
    for (path, line, key, value) in waiting {
        match rules.ini.iter().rev().find(|(known, _)| known.eq_ignore_ascii_case(&key)) {
            Some((_, said)) if said.eq_ignore_ascii_case(&value) => {}
            Some(_) => review.add("old-settings", &path, line, format!("{key}, and another file says otherwise")),
            None => rules.ini.push((key, value)),
        }
    }
}

#[cfg(test)]
#[path = "oldini_test.rs"]
mod tests;
