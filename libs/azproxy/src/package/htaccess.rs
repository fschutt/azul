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
//! - `Deny from all`, `Require all denied`, `Require local` become `[routes] deny`, for the folder or for the files of a `<Files>`;
//! - `php_value` and `php_flag` become lines of the PHP settings file;
//! - `DirectoryIndex` and `ErrorDocument 404` become `[routes]`.

use azlin_sdt::sitemeta::{HEADER_ALLOW, YEAR_SECONDS};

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
    /// A rule refuses hidden files (`/\.git/config`): the router does it.
    pub hidden: bool,
    /// Folders whose scripts are not run (`/sites/default/files/`): the router answers 403.
    pub quiet: Vec<String>,
    /// The starts of the arguments that the framework of the site covers itself (`frameworks.rs`).
    pub known: &'static [&'static str],
    pub dropped: Vec<Note>,
    pub refused: Vec<Note>,
}

#[derive(Clone, Debug)]
enum Container {
    IfModule,
    /// `<IfModule !mod_rewrite.c>` and the like: the old server had the module, so the lines inside did nothing.
    Off,
    /// The patterns of the files of a `<Files>` or `<FilesMatch>`.
    Files(Vec<String>),
    /// A `<FilesMatch>` that is not translated, with its place: refused when a line inside does more than allow the files.
    Unread { place: String, regex: String },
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

/// The patterns that stand for hidden files at any depth, with or without `/.well-known/`.
static HIDDEN_FILES: [&str; 5] = ["/\\.|^\\.(?!well-known/)", "(^|/)\\.(?!well-known)", "(^|/)\\.(?!well-known/)", "(^|/)\\.", "(^\\.|/\\.)"];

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

    fn is_known(&self, argument: &str) -> bool {
        self.known.iter().any(|start| argument.starts_with(start))
    }

    fn add_cache(&mut self, pattern: String, seconds: u64) {
        self.cache.retain(|(known, _)| *known != pattern);
        self.cache.push((pattern, seconds));
    }

    /// Translates the `.htaccess` at `path` (for the notes) of the folder `dir` of the site (`/` or `/php/`).
    pub fn read(&mut self, path: &str, dir: &str, text: &str) {
        let mut stack: Vec<Container> = Vec::new();
        let mut conds: Vec<Vec<String>> = Vec::new();
        // Whether some files of a folder that is denied are allowed again.
        let mut excepted = false;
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
            let files: Option<Vec<String>> = stack.iter().rev().find_map(|container| match container {
                Container::Files(patterns) => Some(patterns.clone()),
                Container::Unread { .. } => Some(Vec::new()),
                Container::IfModule | Container::Off => None,
            });
            let off = stack.iter().any(|container| matches!(container, Container::Off));
            if off && !name.starts_with('<') {
                continue;
            }
            let grants = args.iter().any(|word| word.eq_ignore_ascii_case("granted") || word.eq_ignore_ascii_case("all")) && !args.iter().any(|word| word.eq_ignore_ascii_case("denied"));
            if let (false, Some(at)) = (name.starts_with('<'), stack.iter().position(|container| matches!(container, Container::Unread { .. }))) {
                match name.as_str() {
                    "order" | "satisfy" | "expiresactive" => {}
                    "allow" | "require" if grants => excepted = true,
                    _ => {
                        if let Container::Unread { place, regex } = std::mem::replace(&mut stack[at], Container::Files(Vec::new())) {
                            self.refuse(&place, format!("<FilesMatch {regex}> is not translated: write the files as \\.(ext|ext)$ or ^(name|name)$"));
                        }
                    }
                }
                continue;
            }
            match name.as_str() {
                "<ifmodule" if args.first().is_some_and(|word| ["!mod_rewrite", "!mod_headers", "!mod_alias", "!mod_expires"].iter().any(|module| word.to_ascii_lowercase().starts_with(module))) => {
                    stack.push(Container::Off);
                }
                "<ifmodule" | "<ifdefine" | "<ifversion" => stack.push(Container::IfModule),
                "</ifmodule>" | "</ifdefine>" | "</ifversion>" | "</files>" | "</filesmatch>" => {
                    stack.pop();
                }
                "<files" => {
                    let target = args.first().map(|word| word.trim_end_matches('>').to_string()).unwrap_or_default();
                    stack.push(Container::Files(vec![format!("{dir}{target}")]));
                }
                "<filesmatch" => {
                    let regex = args.first().map(|word| word.trim_end_matches('>').to_string()).unwrap_or_default();
                    match files_match(&regex, dir) {
                        Some(patterns) => stack.push(Container::Files(patterns)),
                        None if self.is_known(&regex) => {
                            self.drop(&place, "<FilesMatch>: the files of the framework that are never served are in [routes] deny");
                            stack.push(Container::Files(Vec::new()));
                        }
                        None if is_compressed(&regex) => {
                            self.drop(&place, "<FilesMatch>: the proxy compresses the files itself");
                            stack.push(Container::Files(Vec::new()));
                        }
                        None => stack.push(Container::Unread { place: place.clone(), regex }),
                    }
                }
                "rewriteengine" | "options" | "expiresactive" | "order" | "satisfy" | "fileetag" | "addtype" | "adddefaultcharset" | "addcharset" | "defaultlanguage"
                | "serversignature" | "addoutputfilterbytype" | "setoutputfilter" | "browsermatch" | "setenvifnocase" | "setenvif" | "addencoding" | "indexignore" => {
                    if !matches!(name.as_str(), "rewriteengine" | "order" | "expiresactive") {
                        self.drop(&place, format!("{first}: the proxy sets the types, the compression and the listing itself"));
                    }
                }
                "allow" | "require" if grants => {}
                // Drupal writes a handler that does not exist into its upload folder, so that no script there is run.
                "sethandler" if args.first().is_some_and(|word| ["none", "default-handler"].contains(&word.to_ascii_lowercase().as_str()) || word.starts_with("Drupal_Security")) => {
                    if files.is_none() && !self.quiet.iter().any(|known| known == dir) {
                        self.quiet.push(dir.to_string());
                    }
                }
                "allow" => self.drop(&place, format!("{first}: the proxy has no exceptions by address; the folder stays denied")),
                "deny" | "require" => {
                    let denied = name == "deny" || args.iter().any(|word| ["denied", "local", "ip", "host"].contains(&word.to_ascii_lowercase().as_str()));
                    if !denied {
                        self.refuse(&place, format!("{first} is not translated: an account check of Apache (use a preview link of the proxy, or remove it)"));
                        continue;
                    }
                    let patterns = files.unwrap_or_else(|| vec![format!("{dir}*")]);
                    for pattern in patterns {
                        if !self.deny.contains(&pattern) {
                            self.deny.push(pattern);
                        }
                    }
                }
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
                "header" => self.header(&place, dir, args, files.as_deref()),
                "php_value" | "php_flag" | "php_admin_value" | "php_admin_flag" => match args {
                    [key, _] if secret_setting(key) => self.refuse(&place, format!("{first} {key}: a secret is not taken into the settings file (the build is public); give it with azproxy secret set")),
                    [key, value] if key.eq_ignore_ascii_case("engine") => {
                        if value.eq_ignore_ascii_case("off") || value == "0" {
                            self.quiet.push(dir.to_string());
                        }
                    }
                    [key, value] => self.ini.push((key.clone(), value.clone())),
                    _ => self.refuse(&place, format!("{first} is not translated: one setting and one value")),
                },
                _ => self.refuse(&place, format!("{first} is not translated: write the rule in sdt.toml, or remove it")),
            }
        }
        let folder = format!("{dir}*");
        if excepted && self.deny.contains(&folder) {
            self.deny.retain(|pattern| *pattern != folder);
            self.quiet.push(dir.to_string());
            self.drop(path, "the folder is denied but for some files: the build denies its scripts and serves the other files");
        }
        if !conds.is_empty() {
            self.refuse(&format!("{path}:{}", text.lines().count()), "a RewriteCond without a RewriteRule after it");
        }
    }

    fn header(&mut self, place: &str, dir: &str, args: &[String], files: Option<&[String]>) {
        let args: Vec<&String> = args.iter().filter(|word| !word.eq_ignore_ascii_case("always") && !word.eq_ignore_ascii_case("onsuccess")).collect();
        let action = args.first().map(|word| word.to_ascii_lowercase()).unwrap_or_default();
        let Some(header) = args.get(1) else {
            self.refuse(place, "Header without a name is not translated");
            return;
        };
        if action == "unset" || header.eq_ignore_ascii_case("ETag") || header.eq_ignore_ascii_case("Content-Encoding") || header.eq_ignore_ascii_case("Vary") || action == "append" && header.eq_ignore_ascii_case("Cache-Control") {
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
        if self.is_known(pattern) || conds.iter().any(|cond| cond.get(1).is_some_and(|tested| self.is_known(tested))) {
            self.drop(place, "a rule of the framework that the build has in its router, or that guards against an old attack in the query text");
            return;
        }
        let forbids = flags.iter().any(|flag| flag == "F" || flag == "FORBIDDEN");
        if target == "-" && !forbids && !flags.is_empty() && flags.iter().all(|flag| ["E=", "T=", "ENV=", "TYPE="].iter().any(|start| flag.starts_with(start))) {
            self.drop(place, "a variable or a type for the old server; the Authorization header reaches PHP without it");
            return;
        }
        if is_compressed(target) || is_compressed(pattern) {
            self.drop(place, "a copy of a file that is compressed already: the proxy compresses the files itself");
            return;
        }
        if forbids && conds.is_empty() {
            if HIDDEN_FILES.contains(&pattern.as_str()) {
                self.hidden = true;
                return;
            }
            if let Some(path) = fixed_path(pattern) {
                self.deny.push(format!("{dir}{path}"));
                return;
            }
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
        if (cond_is("%{HTTPS}") || cond_is("%{SERVER_PORT}")) && target.starts_with("https://") {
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
