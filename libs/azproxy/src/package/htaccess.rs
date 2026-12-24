//! `.htaccess` to `sdt.toml` (DESIGN 2.3). A closed set of directives is translated; a directive that is understood and not needed
//! (compression, types, `Options`) is dropped with a note; every other directive is refused with its file and line, so nothing that
//! the old server did is lost without a word.
//!
//! What a rule becomes:
//! - a front controller (`RewriteRule ^ index.php [L]` under `!-f`/`!-d`) and a page map (`^about/?$ about.php`) go to the router
//!   that the packager writes for the PHP built-in server (the app sees its own path, as under Apache);
//! - `Redirect`, and a `RewriteRule` with `R=3xx` and a fixed path, become `[[redirect]]`;
//! - `ExpiresByType` and `Header set Cache-Control "max-age=N"` in a `<FilesMatch>` become `[[cache]]` by file ending;
//! - `Header set` of an allowed header becomes `[[header]]`;
//! - `Order`, `Allow`, `Deny`, `Require all ...` of a folder or of a `<Files>`/`<FilesMatch>` become [`Access`] rows with their own regular
//!   expression: the router asks them in the order of Apache. What a pattern of the proxy can say is in `[routes] deny` as well;
//! - a `RewriteRule` that only forbids (`[F]`) goes to the router with its regular expression;
//! - `php_value` and `php_flag` become lines of the PHP settings file;
//! - `DirectoryIndex` and `ErrorDocument 404` become `[routes]`;
//! - the lines about a password (`AuthType`, `Require valid-user`) become `[access]` (`passwords.rs`).

use azlin_sdt::sitemeta::{HEADER_ALLOW, YEAR_SECONDS};

use super::{
    passwords::{self, Line, Password, Says},
    quotes,
    startfile::{self, Reach, Value, When},
};

/// The words after `Require` that are for people of a list.
static PEOPLE: [&str; 8] = ["valid-user", "user", "group", "file-owner", "file-group", "dbm-group", "dbd-group", "dbd-login"];

/// A line of a note: the place and what was done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub place: String,
    pub text: String,
}

/// The front controller: the script that answers a path that is no file, and the query parameter that gets the path (`?url=$1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Front {
    /// The folder it is for (`/` or `/blog/`).
    pub dir: String,
    pub script: String,
    pub param: Option<String>,
}

/// What the `.htaccess` files of a site say, translated.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rules {
    pub fronts: Vec<Front>,
    /// A path and the script that answers it.
    pub pages: Vec<(String, String)>,
    pub redirects: Vec<(String, String, u16)>,
    /// A pattern and its seconds.
    pub cache: Vec<(String, u64)>,
    /// A pattern, a header and its value.
    pub headers: Vec<(String, String, String)>,
    pub deny: Vec<String>,
    pub index: Vec<String>,
    pub not_found: Option<String>,
    /// PHP settings.
    pub ini: Vec<(String, String)>,
    /// The lines about quotes, of every file and in every folder and `<Files>`.
    pub quotes: Vec<quotes::Line>,
    /// The lines about the files that run before and after each script, the same.
    pub starts: Vec<startfile::Line>,
    /// Who may read or run what, folder by folder.
    pub access: Vec<Access>,
    /// `RewriteRule ... [F]`.
    pub forbid: Vec<Forbid>,
    /// Texts of the stock `.htaccess` of the framework that its row covers, whole (`frameworks.rs`).
    pub known: Vec<&'static str>,
    pub dropped: Vec<Note>,
    pub refused: Vec<Note>,
    /// The lines that ask for a password: Apache asked for it in every folder below as well.
    pub sign_ins: Vec<Note>,
    /// What they close, and for whom.
    pub passwords: Vec<Password>,
    /// The paths that need a sign-in for them ([`passwords::settle`]).
    pub require: Vec<String>,
    /// `Satisfy any`: whoever is let in by another line needs no password.
    pub any_way_in: Vec<Note>,
}

/// A rule that only forbids.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Forbid {
    /// The folder of the `.htaccess`: the rule is for the paths in it.
    pub dir: String,
    pub regex: String,
    /// The rule is for every path that the expression does not fit (`!^index\.php$`).
    pub except: bool,
    /// The expression is for the whole path (`%{REQUEST_URI}`, `/private/a.txt`) and not for the one inside the folder.
    pub whole: bool,
}

/// What a row of [`Access`] does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Deny,
    Allow,
    /// Scripts are not run (`SetHandler none`, `php_flag engine off`).
    NoScripts,
}

/// One row: the folder of the `.htaccess`, the files it is for, and what happens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Access {
    pub dir: String,
    /// A regular expression (PCRE, without delimiters) for the name of the file, at any depth under the folder; `None`: every file.
    pub files: Option<String>,
    pub effect: Effect,
}

/// What the lines of a folder or of a `<Files>` say about access, until its end.
#[derive(Clone, Debug, Default)]
struct Scope {
    files: Option<String>,
    /// `Order allow,deny`: what nobody allows is denied.
    closed: bool,
    allow_all: bool,
    deny_all: bool,
    granted: bool,
    denied: bool,
    no_scripts: bool,
}

impl Scope {
    /// The lines of Apache 2.2 (`Order`, `Allow`, `Deny`) and of 2.4 (`Require`) say the same in most files; when they differ, the
    /// stricter ones count.
    fn effect(&self) -> Option<Effect> {
        let old_deny = if self.closed { self.deny_all || !self.allow_all } else { self.deny_all && !self.allow_all };
        if self.denied || old_deny {
            return Some(Effect::Deny);
        }
        (self.granted || self.allow_all).then_some(Effect::Allow)
    }
}

/// The regular expression of `<Files name>`, with the signs `*`, `?` and `[...]` of a shell; every other sign is itself.
fn glob_regex(glob: &str) -> String {
    let mut out = String::from("^");
    let chars: Vec<char> = glob.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        match chars[at] {
            '*' => out.push_str(".*"),
            '?' => out.push('.'),
            // `[Tt]`, `[!0-9]`: a set of signs, when it has its end.
            '[' => {
                let first = at + 1 + usize::from(matches!(chars.get(at + 1), Some('!' | '^')));
                let end = (first + 1..chars.len()).find(|&next| chars[next] == ']');
                let Some(end) = end else {
                    out.push_str("\\[");
                    at += 1;
                    continue;
                };
                out.push_str(if first > at + 1 { "[^" } else { "[" });
                for c in &chars[first..end] {
                    if matches!(c, '\\' | '[' | ']' | '^') {
                        out.push('\\');
                    }
                    out.push(*c);
                }
                out.push(']');
                at = end;
            }
            c if c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii() => out.push(c),
            c => {
                out.push('\\');
                out.push(c);
            }
        }
        at += 1;
    }
    out + "$"
}

/// The longest regular expression that goes to the router.
const MAX_REGEX_BYTES: usize = 4_096;

#[derive(Clone, Debug)]
enum Container {
    IfModule,
    /// `<IfModule !mod_rewrite.c>` and the like: the old server had the module, so the lines inside did nothing.
    Off,
    /// A `<Files>` or `<FilesMatch>`: the patterns of the proxy for its files (a cache rule or a header needs them; `None` when there are
    /// none for its regular expression), its place, and its scope.
    Files { patterns: Option<Vec<String>>, place: String, scope: Scope },
}

/// The words of a line, with double or single quotes holding spaces.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for c in line.chars() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), c) => current.push(c),
            (None, '"' | '\'') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            (None, c) => {
                current.push(c);
                started = true;
            }
        }
    }
    if started {
        out.push(current);
    }
    out
}

/// The file endings of a MIME type, for a cache rule by ending.
#[must_use]
pub fn endings_of(mime: &str) -> &'static [&'static str] {
    match mime.to_ascii_lowercase().as_str() {
        "text/css" => &["css"],
        "application/javascript" | "text/javascript" | "application/x-javascript" => &["js", "mjs"],
        "image/png" => &["png"],
        "image/jpeg" | "image/jpg" => &["jpg", "jpeg"],
        "image/gif" => &["gif"],
        "image/svg+xml" => &["svg"],
        "image/webp" => &["webp"],
        "image/avif" => &["avif"],
        "image/x-icon" | "image/vnd.microsoft.icon" => &["ico"],
        "font/woff" | "application/font-woff" | "application/x-font-woff" => &["woff"],
        "font/woff2" | "application/font-woff2" => &["woff2"],
        "font/ttf" | "font/truetype" | "application/x-font-ttf" => &["ttf"],
        "font/otf" | "font/opentype" => &["otf"],
        "application/vnd.ms-fontobject" => &["eot"],
        "video/mp4" => &["mp4"],
        "video/webm" => &["webm"],
        "video/ogg" | "audio/ogg" => &["ogg", "ogv", "oga"],
        "application/pdf" => &["pdf"],
        "text/x-component" => &["htc"],
        _ => &[],
    }
}

/// `access plus 1 month 2 days` or `A2592000`, in seconds, at most a year.
#[must_use]
pub fn expires_seconds(words: &[String]) -> Option<u64> {
    if let [one] = words {
        let number = one.strip_prefix('A').or_else(|| one.strip_prefix('M')).filter(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()));
        if let Some(number) = number {
            return number.parse::<u64>().ok().map(|seconds| seconds.min(YEAR_SECONDS));
        }
        if !one.contains(' ') {
            return None;
        }
        return expires_seconds(&one.split_whitespace().map(str::to_string).collect::<Vec<_>>());
    }
    let base = words.first()?.to_ascii_lowercase();
    if !["access", "now", "modification"].contains(&base.as_str()) || words.get(1).map(|word| word.to_ascii_lowercase()) != Some("plus".to_string()) {
        return None;
    }
    let mut total: u64 = 0;
    let rest = &words[2..];
    if rest.is_empty() || rest.len() % 2 != 0 {
        return None;
    }
    for pair in rest.chunks(2) {
        let count: u64 = pair[0].parse().ok()?;
        let unit = pair[1].to_ascii_lowercase();
        let seconds = match unit.trim_end_matches('s') {
            "year" => YEAR_SECONDS,
            "month" => 30 * 86_400,
            "week" => 7 * 86_400,
            "day" => 86_400,
            "hour" => 3600,
            "minute" => 60,
            "second" => 1,
            _ => return None,
        };
        total = total.saturating_add(count.saturating_mul(seconds));
    }
    Some(total.min(YEAR_SECONDS))
}

/// The duration text of `sdt.toml` for seconds: `30d`, `1h`, `90s`.
#[must_use]
pub fn ttl_text(seconds: u64) -> String {
    match seconds {
        0 => "0".to_string(),
        s if s % 86_400 == 0 => format!("{}d", s / 86_400),
        s if s % 3600 == 0 => format!("{}h", s / 3600),
        s if s % 60 == 0 => format!("{}m", s / 60),
        s => format!("{s}s"),
    }
}

/// The patterns of a `<FilesMatch>` regex: `\.(css|js)$` is `*.css`, `*.js`; `^(a|b)\.ini$` is `*/a.ini`... only the ending forms
/// are taken.
fn files_match(regex: &str, dir: &str) -> Option<Vec<String>> {
    let body = regex.trim_start_matches('^').strip_suffix('$')?;
    if let Some(endings) = body.strip_prefix("\\.") {
        let endings = endings.trim_start_matches('(').trim_start_matches("?:").trim_end_matches(')');
        let list: Vec<&str> = endings.split('|').collect();
        if list.iter().all(|ending| !ending.is_empty() && ending.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')) {
            return Some(list.iter().map(|ending| format!("*.{}", ending.to_ascii_lowercase())).collect());
        }
        return None;
    }
    // `^(config|settings)\.php$` or `^\.env`: names in the folder.
    let names = body.trim_start_matches('(').trim_end_matches(')');
    let list: Vec<String> = names.split('|').map(|name| name.replace("\\.", ".")).collect();
    list.iter().all(|name| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))).then(|| list.iter().map(|name| format!("{dir}{name}")).collect())
}

/// Whether a PHP setting from `php_value` holds a credential (`mysql.default_password`, `mysqli.default_pw`, `*.secret`, `*_key`).
/// Such a value would go into the public settings file of the build, so it is refused and never shown.
#[must_use]
pub fn secret_setting(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    ["password", "passwd", "_pw", ".pw", "secret", "token", "apikey", "api_key", "private"].iter().any(|word| key.contains(word)) || key.ends_with("_key") || key.ends_with(".key")
}

/// The folder of `dir` joined with a script target (`index.php`, `/index.php`).
fn resolve(dir: &str, target: &str) -> String {
    if target.starts_with('/') {
        target.to_string()
    } else {
        format!("{dir}{target}")
    }
}

/// Whether a rewrite pattern matches every path.
fn matches_all(pattern: &str) -> bool {
    ["^", "^(.*)$", ".*", "^.*$", ".", "^(.+)$", "(.*)", "^(.*)", "(.+)", "^/?(.*)$"].contains(&pattern)
}

/// A pattern that is one fixed path: `^about/?$` is `about`.
fn fixed_path(pattern: &str) -> Option<String> {
    let body = pattern.strip_prefix('^')?.strip_suffix('$')?;
    let body = body.strip_suffix("/?").unwrap_or(body);
    let body = body.strip_prefix("/?").unwrap_or(body);
    let path = body.replace("\\.", ".");
    (!path.is_empty() && path.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))).then_some(path)
}

/// The flags of a `RewriteRule`: `[L,QSA,R=301]`.
fn flags(word: Option<&String>) -> Vec<String> {
    word.map(|word| word.trim_start_matches('[').trim_end_matches(']').split(',').map(|flag| flag.trim().to_ascii_uppercase()).collect()).unwrap_or_default()
}

fn redirect_status(flags: &[String]) -> Option<u16> {
    flags.iter().find_map(|flag| match flag.as_str() {
        "R" => Some(302),
        _ => flag.strip_prefix("R=").and_then(|code| code.parse().ok()),
    })
}

/// The regular expressions that stand for hidden files only. The router refuses those anyway, and a folder with one is never sent by the
/// proxy itself.
static HIDDEN_FILES: [&str; 5] = ["/\\.|^\\.(?!well-known/)", "(^|/)\\.(?!well-known)", "(^|/)\\.(?!well-known/)", "(^|/)\\.", "(^\\.|/\\.)"];

/// Whether a type is one that the page of a script has (`text/html; charset=UTF-8`), or none: a script with it is still run.
fn is_type_of_a_page(kind: &str) -> bool {
    let kind = kind.split(';').next().unwrap_or(kind).trim();
    ["none", "text/html", "application/xhtml+xml"].iter().any(|page| kind.eq_ignore_ascii_case(page))
}

/// Whether a type is one that a file is shown or saved with as it is: a script with it is not run.
fn is_type_of_a_download(kind: &str) -> bool {
    let kind = kind.split(';').next().unwrap_or(kind).trim();
    ["text/plain", "application/octet-stream"].iter().any(|download| kind.eq_ignore_ascii_case(download))
}

/// Whether the innermost `<Files>` names scripts: `<Files "feed.php">`.
fn names_scripts(files: Option<&Option<Vec<String>>>) -> bool {
    matches!(files, Some(Some(patterns)) if patterns.iter().any(|pattern| pattern.rsplit('.').next().is_some_and(is_php_ending)))
}

/// Whether an ending is one that PHP runs.
fn is_php_ending(ending: &str) -> bool {
    ["php", "phtml", "pht", "php3", "php4", "php5", "php6", "php7", "php8"].contains(&ending.trim_start_matches('.').to_ascii_lowercase().as_str())
}

impl Forbid {
    /// `!` in front of a pattern is no part of the regular expression: the rule is for all other paths.
    fn of(dir: &str, pattern: &str, any_case: bool, whole: bool) -> Forbid {
        let (regex, except) = pattern.strip_prefix('!').map_or((pattern, false), |regex| (regex, true));
        Forbid { dir: dir.to_string(), regex: if any_case { format!("(?i){regex}") } else { regex.to_string() }, except, whole }
    }
}

/// Whether a target or a pattern is about files that are compressed beside the original (`$1\.css\.gz`).
fn is_compressed(text: &str) -> bool {
    let plain = text.replace('\\', "");
    let plain = plain.trim_end_matches(['$', ')']);
    plain.ends_with(".gz") || plain.ends_with(".br")
}

impl Rules {
    fn drop(&mut self, place: &str, text: impl Into<String>) {
        self.dropped.push(Note { place: place.to_string(), text: text.into() });
    }

    fn refuse(&mut self, place: &str, text: impl Into<String>) {
        self.refused.push(Note { place: place.to_string(), text: text.into() });
    }

    fn sign_in(&mut self, place: &str, text: impl Into<String>) {
        let note = Note { place: place.to_string(), text: text.into() };
        self.sign_ins.push(note.clone());
        self.refused.push(note);
    }

    /// A line about a password that `access` of `azproxy.json` takes the place of.
    fn password(&mut self, place: &str, line: &str, files: Option<String>, says: Says, asked: &mut Vec<Line>) {
        self.sign_ins.push(Note { place: place.to_string(), text: format!("{line}: a visitor signs in at the proxy") });
        asked.push(Line { place: place.to_string(), files, says });
    }

    fn is_known(&self, argument: &str) -> bool {
        self.known.contains(&argument)
    }

    /// Ends a scope: its rows.
    fn close(&mut self, dir: &str, scope: &Scope) {
        for effect in scope.effect().into_iter().chain(scope.no_scripts.then_some(Effect::NoScripts)) {
            let row = Access { dir: dir.to_string(), files: scope.files.clone(), effect };
            if !self.access.contains(&row) {
                self.access.push(row);
            }
        }
    }

    /// Adds the patterns of `[routes] deny` that say the same as the rows, for the proxy: it answers before the app does. A row that
    /// another one makes an exception of has no pattern; the router knows both.
    pub fn finish(&mut self) {
        let mut patterns = Vec::new();
        for row in self.access.iter().filter(|row| row.effect == Effect::Deny) {
            let opened = self.access.iter().any(|other| other.effect == Effect::Allow && (other.dir.starts_with(&row.dir) || row.dir.starts_with(&other.dir)) && (other.files.is_some() || other.dir.len() > row.dir.len()));
            if opened {
                continue;
            }
            match &row.files {
                None => patterns.push(format!("{}*", row.dir)),
                // `*.sql` is for the whole site: only a row of the top folder is.
                Some(regex) => patterns.extend(files_match(regex, &row.dir).unwrap_or_default().into_iter().filter(|pattern| row.dir == "/" || pattern.starts_with('/'))),
            }
        }
        for pattern in patterns {
            if !self.deny.contains(&pattern) {
                self.deny.push(pattern);
            }
        }
    }

    /// Whether the proxy may send the files of the folder `dir` (`/img/`) itself, without the router; `names` are the names of its files.
    /// Not when a rule is for a folder in it, and not when a rule from above may be for one of its files.
    #[must_use]
    pub fn leaves_alone(&self, dir: &str, names: &[&str]) -> bool {
        let is_for = |regex: &str| files_match(regex, "/").map_or(true, |patterns| patterns.iter().any(|pattern| names.iter().any(|name| name.to_ascii_lowercase().ends_with(&pattern.trim_start_matches(['*', '/']).to_ascii_lowercase()))));
        let from_above = |row: &Access| match (&row.files, row.effect) {
            (_, Effect::Allow | Effect::NoScripts) => false,
            (None, Effect::Deny) => true,
            (Some(regex), Effect::Deny) => !self.is_known(regex) && is_for(regex),
        };
        !self.access.iter().any(|row| row.dir.starts_with(dir) || (dir.starts_with(&row.dir) && from_above(row)))
            && !self.forbid.iter().any(|rule| rule.dir.starts_with(dir) || (dir.starts_with(rule.dir.as_str()) && (rule.except || !HIDDEN_FILES.contains(&rule.regex.as_str()))))
    }

    fn add_cache(&mut self, pattern: String, seconds: u64) {
        self.cache.retain(|(known, _)| *known != pattern);
        self.cache.push((pattern, seconds));
    }

    /// Translates the `.htaccess` at `path` (for the notes) of the folder `dir` of the site (`/` or `/php/`).
    pub fn read(&mut self, path: &str, dir: &str, text: &str) {
        let mut stack: Vec<Container> = Vec::new();
        let mut conds: Vec<Vec<String>> = Vec::new();
        let mut folder = Scope::default();
        let mut asked: Vec<Line> = Vec::new();
        for (at, raw) in text.lines().enumerate() {
            let place = format!("{path}:{}", at + 1);
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let words = words(line);
            let Some(first) = words.first() else { continue };
            let name = first.to_ascii_lowercase();
            let args = &words[1..];
            if stack.iter().any(|container| matches!(container, Container::Off)) && !name.starts_with('<') {
                continue;
            }
            // The innermost `<Files>`: the patterns for a cache rule or a header, `Some(None)` when the proxy has none for it.
            let files: Option<Option<Vec<String>>> = stack.iter().rev().find_map(|container| if let Container::Files { patterns, .. } = container { Some(patterns.clone()) } else { None });
            let scope = stack.iter_mut().rev().find_map(|container| if let Container::Files { scope, .. } = container { Some(scope) } else { None }).unwrap_or(&mut folder);
            match name.as_str() {
                "<ifmodule" if args.first().is_some_and(|word| ["!mod_rewrite", "!mod_headers", "!mod_alias", "!mod_expires"].iter().any(|module| word.to_ascii_lowercase().starts_with(module))) => {
                    stack.push(Container::Off);
                }
                "<ifmodule" | "<ifdefine" | "<ifversion" => stack.push(Container::IfModule),
                "</ifmodule>" | "</ifdefine>" | "</ifversion>" | "</files>" | "</filesmatch>" => {
                    if let Some(Container::Files { scope, .. }) = stack.pop() {
                        self.close(dir, &scope);
                    }
                }
                "<files" | "<filesmatch" => {
                    // `<Files ~ "regex">` is the old form of `<FilesMatch "regex">`.
                    let by_regex = name == "<filesmatch" || args.first().is_some_and(|word| word == "~");
                    let target = args.iter().find(|word| *word != "~").map(|word| word.trim_end_matches('>').to_string()).unwrap_or_default();
                    if target.is_empty() || target.len() > MAX_REGEX_BYTES || target.contains('\0') {
                        self.refuse(&place, format!("{first} without a name of files, or with one of more than {MAX_REGEX_BYTES} bytes"));
                    }
                    let regex = if by_regex { target } else { glob_regex(&target) };
                    stack.push(Container::Files { patterns: files_match(&regex, dir), place: place.clone(), scope: Scope { files: Some(regex), ..Scope::default() } });
                }
                "adddefaultcharset" => match args {
                    [name] if name.eq_ignore_ascii_case("off") => {}
                    // PHP says the set of every page itself.
                    [name] if self.ini.iter().all(|(key, _)| !key.eq_ignore_ascii_case("default_charset")) => self.ini.push(("default_charset".to_string(), name.clone())),
                    _ => self.drop(&place, format!("{first}: default_charset of PHP is set already")),
                },
                "order" => match args.concat().to_ascii_lowercase().as_str() {
                    "allow,deny" | "mutual-failure" => scope.closed = true,
                    "deny,allow" => scope.closed = false,
                    _ => self.refuse(&place, "Order is not translated: write allow,deny or deny,allow"),
                },
                "addtype" | "addhandler" if args.first().is_some_and(|word| word.to_ascii_lowercase().contains("php")) => {
                    if args.iter().skip(1).any(|ending| !is_php_ending(ending)) {
                        self.refuse(&place, format!("{first}: files that do not end in .php are run as PHP there, and their source would be sent here. Give them the ending .php"));
                    }
                }
                // `<Files blog>` and a script without an ending: it has no place in the build where it would run.
                "forcetype" if args.first().is_some_and(|word| word.to_ascii_lowercase().contains("php")) => {
                    if !matches!(&files, Some(Some(patterns)) if patterns.iter().all(|pattern| pattern.rsplit('.').next().is_some_and(is_php_ending))) {
                        self.refuse(&place, format!("{first}: files that do not end in .php are run as PHP there, and their source would be sent here. Give them the ending .php"));
                    }
                }
                // `ForceType text/plain` in a folder of uploads, or for the scripts in it: none is run there. For other files it is a type,
                // `text/html` is the type of what a script writes, and so is any other one of a script by its name (`<Files feed.php>`).
                "forcetype" if args.first().is_some_and(|word| is_type_of_a_download(word) || !is_type_of_a_page(word) && !names_scripts(files.as_ref())) => {
                    scope.no_scripts = true;
                    self.drop(&place, format!("{first}: no script of these files is run; the proxy sets the types itself"));
                }
                // `AddType text/plain .php`, `AddType application/octet-stream .php` in a folder of uploads: no script there is run.
                "addtype" if args.first().is_some_and(|word| is_type_of_a_download(word)) && args.iter().skip(1).any(|ending| is_php_ending(ending)) => scope.no_scripts = true,
                "cachelookup" | "cachekeymodify" | "cachedisable" | "cacheenable" => self.drop(&place, format!("{first}: a setting for the cache of another server")),
                "limitrequestbody" => self.drop(&place, format!("{first}: the proxy has a limit of its own for what a visitor sends")),
                "satisfy" if args.first().is_some_and(|word| word.eq_ignore_ascii_case("any")) => self.any_way_in.push(Note { place, text: first.clone() }),
                "rewriteengine" | "options" | "expiresactive" | "satisfy" | "fileetag" | "addtype" | "addcharset" | "defaultlanguage"
                | "serversignature" | "addoutputfilterbytype" | "setoutputfilter" | "browsermatch" | "setenvifnocase" | "setenvif" | "addencoding" | "indexignore" | "forcetype" => {
                    if !matches!(name.as_str(), "rewriteengine" | "expiresactive") {
                        self.drop(&place, format!("{first}: the proxy sets the types, the compression and the listing itself"));
                    }
                }
                "allow" | "deny" => {
                    let all = args.iter().any(|word| word.eq_ignore_ascii_case("all"));
                    match (name.as_str(), all) {
                        ("allow", true) => scope.allow_all = true,
                        ("deny", true) => scope.deny_all = true,
                        ("allow", false) => self.drop(&place, format!("{first}: the proxy has no exceptions by address; what is closed stays closed for everybody")),
                        _ => self.drop(&place, format!("{first}: the proxy has no rules by address; this one is NOT kept out")),
                    }
                }
                "require" => {
                    let words: Vec<String> = args.iter().map(|word| word.to_ascii_lowercase()).collect();
                    match words.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                        ["all", "granted"] => scope.granted = true,
                        ["all", "denied"] | ["local"] | ["ip" | "host" | "forward-dns", ..] => scope.denied = true,
                        // `Require not ip 1.2.3.4` keeps somebody out and asks nobody for a password.
                        ["not", ..] => self.refuse(&place, format!("{first} not is not translated: the proxy has no rules by address")),
                        [who, ..] if PEOPLE.contains(who) || who.starts_with("ldap-") => {
                            // The names of people are written as they are: `anna` and `Anna` are two.
                            let people = std::iter::once((*who).to_string()).chain(args.iter().skip(1).cloned()).collect::<Vec<_>>().join(" ");
                            self.password(&place, first, scope.files.clone(), Says::May(people), &mut asked);
                        }
                        _ => {
                            self.sign_in(&place, format!("{first} is not translated: the proxy has no such check"));
                            // Without its words: an expression may hold a secret.
                            asked.push(Line { place: place.clone(), files: scope.files.clone(), says: Says::May("a check of the old server".to_string()) });
                        }
                    }
                }
                // Drupal writes a handler that does not exist into its upload folder, so that no script there is run.
                "sethandler" if args.first().is_some_and(|word| ["none", "default-handler"].contains(&word.to_ascii_lowercase().as_str()) || word.starts_with("Drupal_Security")) => scope.no_scripts = true,
                "rewritebase" => {
                    if args.first().map(String::as_str) != Some("/") && args.first().map(String::as_str) != Some(dir) {
                        self.refuse(&place, format!("{first} is not translated: the rules are read from the folder {dir}"));
                    }
                }
                "requestheader" if args.first().is_some_and(|word| word.eq_ignore_ascii_case("unset")) => self.drop(&place, format!("{line}: PHP gives a request header no name that a program reads as its proxy")),
                "fallbackresource" => match args {
                    [script] if script.ends_with(".php") => self.fronts.push(Front { dir: dir.to_string(), script: resolve(dir, script), param: None }),
                    _ => self.refuse(&place, format!("{first} is not translated: name one script")),
                },
                "rewritecond" => conds.push(args.to_vec()),
                "rewriterule" => {
                    let taken = std::mem::take(&mut conds);
                    self.rewrite_rule(&place, dir, args, &taken);
                }
                "redirect" | "redirectpermanent" | "redirecttemp" => {
                    let (status, rest) = match (name.as_str(), args.first().map(|word| word.to_ascii_lowercase())) {
                        ("redirectpermanent", _) => (301, args),
                        ("redirecttemp", _) => (302, args),
                        (_, Some(word)) if word == "permanent" => (301, &args[1..]),
                        (_, Some(word)) if word == "temp" => (302, &args[1..]),
                        (_, Some(word)) if word == "seeother" => (303, &args[1..]),
                        (_, Some(word)) if word.parse::<u16>().is_ok() => (word.parse().unwrap_or(302), &args[1..]),
                        _ => (302, args),
                    };
                    match rest {
                        [from, to] if from.starts_with('/') && (to.starts_with('/') || to.starts_with("https://")) && [301, 302, 303, 307, 308].contains(&status) => {
                            self.redirects.push((from.clone(), to.clone(), status));
                        }
                        _ => self.refuse(&place, format!("{first} is not translated: write a [[redirect]] with from, to and status")),
                    }
                }
                "errordocument" => match args {
                    [code, page] if code == "404" && page.starts_with('/') => self.not_found = Some(page.clone()),
                    _ => self.drop(&place, format!("{first}: the proxy answers its own error pages; [routes] error_403, error_500 name a page")),
                },
                "directoryindex" => {
                    for page in args {
                        if !self.index.contains(page) {
                            self.index.push(page.clone());
                        }
                    }
                }
                "expiresdefault" => self.drop(&place, "ExpiresDefault would cache the pages of the app too: the rules by type are taken, this one is not"),
                "expiresbytype" => match (args.first(), expires_seconds(args.get(1..).unwrap_or(&[]))) {
                    (Some(mime), Some(seconds)) => {
                        let endings = endings_of(mime);
                        if seconds == 0 {
                            continue;
                        }
                        if endings.is_empty() {
                            self.drop(&place, format!("ExpiresByType {mime}: a type without a file ending of its own"));
                        }
                        for ending in endings {
                            self.add_cache(format!("*.{ending}"), seconds);
                        }
                    }
                    _ => self.refuse(&place, format!("{first} is not translated: write a [[cache]] rule")),
                },
                "header" => match files {
                    Some(None) => self.header_unread(&place, args),
                    Some(Some(patterns)) => self.header(&place, dir, args, Some(&patterns)),
                    None => self.header(&place, dir, args, None),
                },
                "php_value" | "php_flag" | "php_admin_value" | "php_admin_flag" => match args {
                    [key, _] if secret_setting(key) => self.refuse(&place, format!("{first} {key}: a secret is not taken into the settings file (the build is public); give it with azproxy secret set")),
                    [key, value] if key.eq_ignore_ascii_case("engine") => scope.no_scripts |= value.eq_ignore_ascii_case("off") || value == "0",
                    [key, value] => {
                        // `none` is Apache's word for an empty value.
                        let known: &str = if value.eq_ignore_ascii_case("none") { "" } else { value };
                        if let Some(when) = When::of(key) {
                            let reach = if dir == "/" && files.is_none() { Reach::Site } else { Reach::Part };
                            self.starts.push(startfile::Line { path: path.to_string(), line: at + 1, when, value: Value::of(known), reach });
                        } else if let Some(said) = quotes::Line::read(path, at + 1, key, value) {
                            self.quotes.push(said);
                        } else {
                            self.ini.push((key.clone(), known.to_string()));
                        }
                    }
                    _ => self.refuse(&place, format!("{first} is not translated: one setting and one value")),
                },
                "authtype" if args.first().is_some_and(|word| word.eq_ignore_ascii_case("none")) => self.drop(&place, format!("{first}: no password is asked for here")),
                "authname" | "authtype" => self.password(&place, first, scope.files.clone(), Says::Form, &mut asked),
                _ if name.starts_with("auth") => {
                    let accounts = std::iter::once(name.clone()).chain(args.iter().cloned()).collect::<Vec<_>>().join(" ");
                    self.password(&place, first, scope.files.clone(), Says::Accounts(accounts), &mut asked);
                }
                _ => self.refuse(&place, format!("{first} is not translated: write the rule in sdt.toml, or remove it")),
            }
        }
        for container in stack {
            if let Container::Files { place, .. } = container {
                self.refuse(&place, "a <Files> or <FilesMatch> without its end");
            }
        }
        self.close(dir, &folder);
        self.passwords.extend(passwords::of_lines(dir, &asked));
        if !conds.is_empty() {
            self.refuse(&format!("{path}:{}", text.lines().count()), "a RewriteCond without a RewriteRule after it");
        }
    }

    /// A header for files that the proxy has no pattern for: only one that the proxy sets anyway can go.
    fn header_unread(&mut self, place: &str, args: &[String]) {
        if args.iter().any(|word| ["content-encoding", "vary", "etag", "unset"].contains(&word.to_ascii_lowercase().as_str())) {
            self.drop(place, "Header: the proxy sets it");
        } else {
            self.refuse(place, "Header for files whose <FilesMatch> is not read: write the files as \\.(ext|ext)$ or ^(name|name)$");
        }
    }

    fn header(&mut self, place: &str, dir: &str, args: &[String], files: Option<&[String]>) {
        let args: Vec<&String> = args.iter().filter(|word| !word.eq_ignore_ascii_case("always") && !word.eq_ignore_ascii_case("onsuccess")).collect();
        let action = args.first().map(|word| word.to_ascii_lowercase()).unwrap_or_default();
        let Some(header) = args.get(1) else {
            self.refuse(place, "Header without a name is not translated");
            return;
        };
        if action == "unset" || header.eq_ignore_ascii_case("ETag") || header.eq_ignore_ascii_case("Content-Encoding") || header.eq_ignore_ascii_case("Vary") || header.eq_ignore_ascii_case("Pragma") || header.eq_ignore_ascii_case("X-UA-Compatible") || action == "append" && header.eq_ignore_ascii_case("Cache-Control") {
            self.drop(place, format!("Header {action} {header}: the proxy sets it"));
            return;
        }
        let value = args.get(2).map(|value| (*value).clone()).unwrap_or_default();
        if action != "set" && action != "add" {
            self.refuse(place, format!("Header {action} {header} is not translated: write a [[header]] rule"));
            return;
        }
        if header.eq_ignore_ascii_case("Cache-Control") {
            let max_age = value.split(',').find_map(|part| part.trim().strip_prefix("max-age=").and_then(|number| number.parse::<u64>().ok()));
            match (max_age, files) {
                (Some(seconds), Some(patterns)) => {
                    for pattern in patterns {
                        self.add_cache(pattern.clone(), seconds.min(YEAR_SECONDS));
                    }
                }
                _ => self.drop(place, format!("Header set Cache-Control {value:?} for the whole folder: the proxy sets it from the [[cache]] rules")),
            }
            return;
        }
        let Some(known) = HEADER_ALLOW.iter().find(|known| known.eq_ignore_ascii_case(header)) else {
            self.refuse(place, format!("Header {header} is not one the proxy lets a site set"));
            return;
        };
        let patterns = files.map_or_else(|| vec![format!("{dir}*")], <[String]>::to_vec);
        for pattern in patterns {
            self.headers.push((pattern, (*known).to_string(), value.clone()));
        }
    }

    fn rewrite_rule(&mut self, place: &str, dir: &str, args: &[String], conds: &[Vec<String>]) {
        let (Some(pattern), Some(target)) = (args.first(), args.get(1)) else {
            self.refuse(place, "a RewriteRule without a pattern and a target");
            return;
        };
        let flags = flags(args.get(2));
        // Rules of the stock file, by their whole text. Drupal names scripts of its own as exceptions, one for each version.
        let stock = |text: &str| self.is_known(text) || text.starts_with("!/core/") && self.known.contains(&"!core");
        let named = self.is_known(pattern) || conds.iter().any(|cond| cond.get(1).is_some_and(|tested| self.is_known(tested)));
        if named && conds.iter().all(|cond| cond.get(1).is_some_and(|tested| stock(tested))) {
            self.drop(place, "a rule of the framework that the build has in its router, or that guards against an old attack in the query text");
            return;
        }
        let forbids = flags.iter().any(|flag| ["F", "FORBIDDEN", "R=403", "R=404"].contains(&flag.as_str()));
        if forbids && conds.is_empty() && pattern.len() <= MAX_REGEX_BYTES {
            self.forbid.push(Forbid::of(dir, pattern, flags.iter().any(|flag| flag == "NC" || flag == "NOCASE"), false));
            if let Some(path) = fixed_path(pattern) {
                self.deny.push(format!("{dir}{path}"));
            }
            return;
        }
        // `RewriteCond %{REQUEST_URI} ^/private/` and `RewriteRule .* - [F]`: the condition says it, and for the whole path.
        if let (true, [cond], true) = (forbids, conds, matches_all(pattern)) {
            if let [tested, regex, rest @ ..] = &cond[..] {
                // `=text` and `<text` compare, and `-f` asks about a file.
                let is_regex = !regex.trim_start_matches('!').starts_with(['=', '<', '>', '-']);
                if tested == "%{REQUEST_URI}" && is_regex && regex.len() <= MAX_REGEX_BYTES && rest.iter().all(|flag| flag.eq_ignore_ascii_case("[NC]")) {
                    self.forbid.push(Forbid::of(dir, regex, !rest.is_empty(), true));
                    return;
                }
            }
        }
        // `RewriteRule ^index\.php$ - [L]`: the path as it is, and no more rules. A file that is there is sent as it is anyway.
        if target == "-" && conds.is_empty() && !flags.is_empty() && flags.iter().all(|flag| ["L", "LAST", "END", "NC", "QSA"].contains(&flag.as_str()) || flag.starts_with("S=")) {
            self.drop(place, "the path stays as it is: a file is sent as it is anyway, and a missing one goes to the start page of the site");
            return;
        }
        if target == "-" && !forbids && !flags.is_empty() && flags.iter().all(|flag| ["E=", "T=", "ENV=", "TYPE="].iter().any(|start| flag.starts_with(start))) {
            self.drop(place, "a variable or a type for the old server; the Authorization header reaches PHP without it");
            return;
        }
        if !forbids && is_compressed(target) {
            self.drop(place, "a copy of a file that is compressed already: the proxy compresses the files itself");
            return;
        }
        // `!=/favicon.ico` and `!^/index\.php` change nothing here: a missing icon and the script itself end at the same script.
        let harmless = |cond: &&Vec<String>| {
            cond.first().map(String::as_str) == Some("%{REQUEST_URI}")
                && cond.get(1).is_some_and(|tested| tested == "!=/favicon.ico" || tested.strip_prefix("!^").is_some_and(|script| script.trim_end_matches('$').replace("\\.", ".") == resolve(dir, target)))
        };
        let conds: Vec<Vec<String>> = conds.iter().filter(|cond| !harmless(cond)).cloned().collect();
        // `^/api/` before the tests for a missing file: the front controller of a folder.
        let folder = conds.first().filter(|cond| conds.len() > 1 && cond.first().map(String::as_str) == Some("%{REQUEST_URI}")).and_then(|cond| {
            let path = cond.get(1)?.strip_prefix('^')?;
            (path.starts_with(dir) && path.ends_with('/') && path.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_'))).then(|| path.to_string())
        });
        let conds = if folder.is_some() { conds[1..].to_vec() } else { conds };
        let missing_only = !conds.is_empty()
            && conds.iter().all(|cond| cond.first().map(String::as_str) == Some("%{REQUEST_FILENAME}") && ["!-f", "!-d", "!-l"].contains(&cond.get(1).map_or("", String::as_str)));
        let cond_is = |test: &str| conds.len() == 1 && conds[0].first().is_some_and(|word| word.eq_ignore_ascii_case(test));
        if target == "-" && cond_is("%{HTTP:Authorization}") {
            self.drop(place, "the Authorization header reaches PHP without this rule");
            return;
        }
        if (cond_is("%{HTTPS}") || cond_is("%{SERVER_PORT}") || cond_is("%{HTTP:X-Forwarded-Proto}") || cond_is("%{REQUEST_SCHEME}")) && target.starts_with("https://") {
            self.drop(place, "the proxy sends plain HTTP to HTTPS itself");
            return;
        }
        let slash_tested = target == "%1" && conds.iter().any(|cond| cond.first().map(String::as_str) == Some("%{REQUEST_URI}") && cond.get(1).is_some_and(|tested| tested == "(.+)/$"));
        if (pattern == "^(.*)/$" && target == "/$1" || slash_tested) && redirect_status(&flags).is_some() {
            self.drop(place, "the redirect of a trailing slash: the app gets the path as the visitor wrote it");
            return;
        }
        if !conds.is_empty() && !missing_only {
            let shown: Vec<String> = conds.iter().map(|cond| cond.join(" ")).collect();
            self.refuse(place, format!("RewriteRule {pattern} {target} under RewriteCond {} is not translated: write the rule in sdt.toml, or remove it", shown.join("; ")));
            return;
        }
        let allowed = flags.iter().all(|flag| ["L", "QSA", "NC", "END", "PT"].contains(&flag.as_str()) || flag.starts_with("R"));
        if !allowed {
            self.refuse(place, format!("RewriteRule {pattern} {target} [{}] is not translated: a flag that the proxy has no rule for", flags.join(",")));
            return;
        }
        if let Some(status) = redirect_status(&flags) {
            match fixed_path(pattern) {
                Some(path) if !target.contains('$') && [301, 302, 303, 307, 308].contains(&status) => self.redirects.push((format!("{dir}{path}"), resolve(dir, target), status)),
                _ => self.refuse(place, format!("RewriteRule {pattern} {target} is not translated: write a [[redirect]]")),
            }
            return;
        }
        let (script, query) = target.split_once('?').map_or((target.as_str(), None), |(script, query)| (script, Some(query)));
        let script = script.trim_end_matches("/$1");
        if !script.ends_with(".php") || script.contains('$') {
            self.refuse(place, format!("RewriteRule {pattern} {target} is not translated: write the rule in sdt.toml, or remove it"));
            return;
        }
        if matches_all(pattern) {
            if !missing_only {
                self.refuse(place, format!("RewriteRule {pattern} {target} sends every path to {script}, files too: add RewriteCond %{{REQUEST_FILENAME}} !-f, or remove it"));
                return;
            }
            let param = match query {
                None => None,
                Some(query) => match query.split_once('=') {
                    Some((name, "$1" | "$0")) if name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') => Some(name.to_string()),
                    _ => {
                        self.refuse(place, format!("RewriteRule {pattern} {target} is not translated: the query {query} is not one parameter with the path"));
                        return;
                    }
                },
            };
            self.fronts.push(Front { dir: folder.unwrap_or_else(|| dir.to_string()), script: resolve(dir, script), param });
            return;
        }
        match (fixed_path(pattern), query) {
            (Some(path), None) if folder.is_none() => self.pages.push((format!("{dir}{path}"), resolve(dir, script))),
            _ => self.refuse(place, format!("RewriteRule {pattern} {target} is not translated: write the rule in sdt.toml, or remove it")),
        }
    }
}

#[cfg(test)]
#[path = "htaccess_test.rs"]
mod tests;
