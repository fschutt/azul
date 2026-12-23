//! `_redirects` and `_headers` of a finished folder, the files that Cloudflare Pages and Netlify read, as rules of `azproxy.json`.
//!
//! A line that has an equal among our rules is translated. A line that has none is a [`Left`]: the file, the line, what it is about and the
//! reason ([`Why`]). No line is passed over without a word.
//!
//! What is not the same here, and is translated all the same:
//! - A rule with the status 200 (`/app/* /app/index.html 200`) answers when no file is there. Netlify does the same; Cloudflare asks the rule
//!   first, and then the files of the folder are gone behind it.
//! - Two header rules that both fit an address are joined with a comma there; here the later one replaces the earlier one. A later rule that
//!   lies wholly inside an earlier one gets the joined value, any other pair is a [`Left`]. `Cache-Control` is not joined: the later rule wins.
//!
//! A `Cache-Control` that keeps a file for good is not taken for an address that is a page: whoever has the page would not see the next version.

use azlin_sdt::{
    pattern::Pattern,
    sitemeta::{follow_redirects, Redirect, HEADER_ALLOW, MAX_RULES},
};

/// The longest line of either file, as at the hosts that read them.
const MAX_REDIRECT_CHARS: usize = 1000;
const MAX_HEADER_CHARS: usize = 2000;
/// The most bytes of one of the files; what is behind them is one [`Left`].
pub const MAX_FILE_BYTES: usize = 1024 * 1024;
/// The most lines that are looked at.
const MAX_LINES: usize = 20_000;
/// The most header rules.
const MAX_HEADER_RULES: usize = 256;
/// The longest value of a header.
const MAX_VALUE_BYTES: usize = 4096;
/// A page that a browser keeps for this long without asking is kept for good, for whoever has it.
const FOR_GOOD_SECONDS: u64 = 30 * 86_400;

/// One of the two files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostFile {
    Redirects,
    Headers,
}

impl HostFile {
    /// The name of the file.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            HostFile::Redirects => "_redirects",
            HostFile::Headers => "_headers",
        }
    }
}

/// A line that is not translated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Left {
    pub file: HostFile,
    pub line: usize,
    /// The address or the name of the header. Never the value: it can be a password.
    pub what: String,
    pub why: Why,
}

/// Why a line is not translated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// It is no rule of the file.
    NotARule,
    TooLong,
    /// The proxy takes no more rules than these.
    TooMany,
    /// It is for another host than the one of the site.
    OtherHost,
    /// It looks at the query of the address.
    Query,
    /// It looks at the visitor: the country, the language, a cookie, a role.
    Visitor,
    /// A status that a rule cannot give.
    Status(u16),
    /// It hands the request on to another server.
    Proxy,
    /// A star that is not at the end, a second star, or a placeholder that is only a part of a name.
    Pattern,
    /// The target or the value uses a text that the address does not take out.
    Placeholder,
    /// The target is neither a path nor a web address.
    Target,
    /// The proxy or the app sets this header, not a rule.
    HeaderName,
    /// The value is longer than a header may be, or not plain ASCII.
    HeaderValue,
    /// It takes a header away. A rule here can only set one.
    Detach,
    /// Another rule sets the header for some of the same addresses, and there the values would be joined.
    Overlap,
    /// It would keep this page for good in every browser that has it.
    PageKept(String),
    /// With it, the redirects lead in a circle.
    Circle,
    /// The page that it names is not in the folder.
    NoPage(String),
}

impl Why {
    /// The words of azproxy.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Why::NotARule => "this is no rule of the file".to_string(),
            Why::TooLong => "the line is too long".to_string(),
            Why::TooMany => "there are more rules than a site can have".to_string(),
            Why::OtherHost => "it is for another host".to_string(),
            Why::Query => "a rule does not look at the query of an address".to_string(),
            Why::Visitor => "a rule does not look at the country, the language, the cookies or the role of a visitor".to_string(),
            Why::Status(status) => format!("a rule cannot give the status {status}"),
            Why::Proxy => "a rule cannot hand a request on to another server".to_string(),
            Why::Pattern => "an address has one star, at its end or before a file ending, and :name is a whole part between two slashes".to_string(),
            Why::Placeholder => "the target uses a text that the address does not take out".to_string(),
            Why::Target => "the target is neither a path nor a web address".to_string(),
            Why::HeaderName => format!("the headers of a rule are {}", HEADER_ALLOW.join(", ")),
            Why::HeaderValue => format!("a value is plain ASCII of at most {MAX_VALUE_BYTES} bytes"),
            Why::Detach => "a rule cannot take a header away".to_string(),
            Why::Overlap => "another rule sets the header for some of the same addresses: write one value for them".to_string(),
            Why::PageKept(page) => format!("it would keep the page {page} for good in every browser that has it"),
            Why::Circle => "with it, the redirects lead in a circle".to_string(),
            Why::NoPage(page) => format!("there is no page {page}"),
        }
    }
}

impl Left {
    /// The sentence for the person: `_redirects line 4 (/shop): a rule does not look at the query of an address`.
    #[must_use]
    pub fn text(&self) -> String {
        format!("{} line {} ({}) is not used: {}", self.file.name(), self.line, self.what, self.why.text())
    }
}

/// What the two files say, in our rules.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HostRules {
    pub redirects: Vec<Redirect>,
    /// The rules with the status 200, from and to.
    pub rewrites: Vec<(String, String)>,
    /// A pattern with its headers, in the order of the file.
    pub headers: Vec<(String, Vec<(String, String)>)>,
    /// The page for a missing address, when a rule names one for the whole site.
    pub not_found: Option<String>,
    pub left: Vec<Left>,
}

/// A short form of what a line is about, for the message.
fn shown(word: &str) -> String {
    let short: String = word.chars().filter(|c| !c.is_control()).take(80).collect();
    if short.chars().count() < word.chars().count() {
        format!("{short}...")
    } else {
        short
    }
}

/// The lines with their numbers from 1. A text over the caps ends with the line that is left out.
fn lines_of(text: &str, file: HostFile, left: &mut Vec<Left>) -> Vec<(usize, String)> {
    let mut end = text.len().min(MAX_FILE_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut lines: Vec<(usize, String)> = text[..end].lines().take(MAX_LINES + 1).enumerate().map(|(at, line)| (at + 1, line.to_string())).collect();
    if end < text.len() || lines.len() > MAX_LINES {
        let last = lines.len();
        lines.pop();
        left.push(Left { file, line: last, what: "the rest of the file".to_string(), why: Why::TooMany });
    }
    lines
}

/// The path of the first word of a rule: a path, or a web address of `host`.
fn path_of(word: &str, host: &str) -> Result<String, Why> {
    let path = match word.split_once("://") {
        Some((scheme, rest)) if matches!(scheme, "http" | "https") => {
            let (named, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            if !named.eq_ignore_ascii_case(host) {
                return Err(Why::OtherHost);
            }
            if path.is_empty() { "/" } else { path }
        }
        Some(_) => return Err(Why::NotARule),
        None if word.starts_with('/') => word,
        // `example.org/old`: a rule for a host.
        None if word.contains(['.', '/']) => return Err(Why::OtherHost),
        None => return Err(Why::NotARule),
    };
    // The browser keeps what is behind the #.
    Ok(path.split('#').next().unwrap_or(path).to_string())
}

/// The text with `%XX` as the character it stands for, when that is readable text.
fn unescaped(path: &str) -> Result<String, Why> {
    if !path.contains('%') {
        return Ok(path.to_string());
    }
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%').then(|| path.get(at + 1..at + 3)).flatten().and_then(|two| u8::from_str_radix(two, 16).ok());
        match code {
            Some(code) => {
                out.push(code);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    // A slash, a star or a colon that was written as %XX is meant as the sign itself, and a pattern cannot say that.
    let text = String::from_utf8(out).map_err(|_| Why::Pattern)?;
    if text.matches(['/', '*', ':']).count() != path.matches(['/', '*', ':']).count() || text.chars().any(char::is_control) {
        return Err(Why::Pattern);
    }
    Ok(text)
}

/// An address of the files as one of our patterns, and the names that it takes out (as they were written).
fn pattern_of(path: &str) -> Result<(String, Vec<String>), Why> {
    if path.contains('?') {
        return Err(Why::Query);
    }
    let path = unescaped(path)?;
    // `/*.jpg` is every file with the ending, in every folder.
    if let Some(ending) = path.strip_prefix("/*").filter(|ending| ending.starts_with('.') && !ending.contains(['*', '/', ':'])) {
        return Ok((format!("*{ending}"), Vec::new()));
    }
    let mut names = Vec::new();
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part.strip_prefix(':') {
            // A name of theirs can have capitals; ours has none.
            Some(name) if name.starts_with(|c: char| c.is_ascii_alphabetic()) => {
                names.push(name.to_string());
                parts.push(format!(":{}", name.to_ascii_lowercase()));
            }
            Some(_) => return Err(Why::Pattern),
            None if part.contains(':') => return Err(Why::Pattern),
            None => parts.push(part.to_string()),
        }
    }
    let text = parts.join("/");
    Pattern::parse(&text).map_err(|_| Why::Pattern)?;
    Ok((text, names))
}

/// A character that is not ASCII, as it is sent.
fn escaped(text: &str) -> String {
    text.chars().map(|c| if c.is_ascii() { c.to_string() } else { c.to_string().bytes().map(|b| format!("%{b:02X}")).collect() }).collect()
}

/// The target of a rule with the texts of the address in our form.
fn target_of(to: &str, pattern: &str, names: &[String]) -> Result<String, Why> {
    let scheme = ["https://", "http://"].into_iter().find(|scheme| to.starts_with(scheme)).unwrap_or_default();
    if scheme.is_empty() && (!to.starts_with('/') || to.starts_with("//") || to.starts_with("/\\")) {
        return Err(Why::Target);
    }
    // A star of a target is a plain sign there, and would be the text of the star here.
    if to.contains('*') {
        return Err(Why::Placeholder);
    }
    let mut out = scheme.to_string();
    let mut rest = &to[scheme.len()..];
    while let Some(at) = rest.find(':') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        let len = tail.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count();
        let name = &tail[..len];
        if name == "splat" && pattern.contains('*') {
            out.push('*');
        } else if names.iter().any(|known| known == name) {
            out.push(':');
            out.push_str(&name.to_ascii_lowercase());
        } else if name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return Err(Why::Placeholder);
        } else {
            // A port, or a plain colon.
            out.push(':');
            out.push_str(name);
        }
        rest = &tail[len..];
    }
    out.push_str(rest);
    let out = escaped(&out);
    if out.len() > 2048 || out.chars().any(char::is_control) {
        return Err(Why::Target);
    }
    Ok(out)
}

/// One rule of `_redirects`.
enum Rule {
    Redirect(Redirect),
    Rewrite(String, String),
    NotFound(String),
}

fn redirect_rule(words: &[&str], host: &str) -> Result<Rule, Why> {
    let [from, to, more @ ..] = words else { return Err(Why::NotARule) };
    let path = path_of(from, host)?;
    // `/shop id=:id /blog/:id 301`: the words between the address and the target are the query.
    if !to.starts_with('/') && !to.contains("://") && to.contains('=') {
        return Err(Why::Query);
    }
    let status = match more.first() {
        None => 302,
        Some(word) => match word.trim_end_matches('!').parse::<u16>() {
            Ok(status) => status,
            Err(_) if word.contains('=') => return Err(Why::Visitor),
            Err(_) => return Err(Why::NotARule),
        },
    };
    if more.len() > 1 {
        return Err(if more[1].contains('=') { Why::Visitor } else { Why::NotARule });
    }
    let (pattern, names) = pattern_of(&path)?;
    match status {
        301 | 302 | 303 | 307 | 308 => Ok(Rule::Redirect(Redirect { from: pattern.clone(), to: target_of(to, &pattern, &names)?, status })),
        200 if to.contains("://") => Err(Why::Proxy),
        200 if to.contains(['?', '#']) => Err(Why::Query),
        200 => {
            let to = target_of(to, &pattern, &names)?;
            Ok(Rule::Rewrite(pattern, to))
        }
        404 if pattern == "/*" && to.starts_with('/') && !to.contains([':', '*', '?']) => Ok(Rule::NotFound((*to).to_string())),
        other => Err(Why::Status(other)),
    }
}

/// Reads `_redirects` for the site `host`. `most` is how many rules the site can still take.
fn read_redirects(text: &str, host: &str, pages: &[String], most: usize, rules: &mut HostRules) {
    let file = HostFile::Redirects;
    // The line of each redirect that was taken.
    let mut places: Vec<(usize, String)> = Vec::new();
    for (line, text) in lines_of(text, file, &mut rules.left) {
        let words: Vec<&str> = text.split_whitespace().collect();
        let Some(first) = words.first().filter(|word| !word.starts_with('#')) else { continue };
        // Behind the address and the target a # begins a comment.
        let end = words.iter().skip(2).position(|word| word.starts_with('#')).map_or(words.len(), |at| at + 2);
        let made = if text.chars().count() > MAX_REDIRECT_CHARS {
            Err(Why::TooLong)
        } else if text.contains(char::REPLACEMENT_CHARACTER) {
            // Bytes that are no UTF-8 text.
            Err(Why::NotARule)
        } else {
            redirect_rule(&words[..end], host)
        };
        let full = rules.redirects.len() + rules.rewrites.len() >= most;
        match made {
            Ok(Rule::NotFound(page)) if !pages.contains(&page) => rules.left.push(Left { file, line, what: shown(first), why: Why::NoPage(page) }),
            Ok(Rule::NotFound(page)) => {
                rules.not_found.get_or_insert(page);
            }
            Ok(Rule::Redirect(_) | Rule::Rewrite(..)) if full => rules.left.push(Left { file, line, what: shown(first), why: Why::TooMany }),
            Ok(Rule::Redirect(rule)) => {
                rules.redirects.push(rule);
                places.push((line, shown(first)));
            }
            Ok(Rule::Rewrite(from, to)) => rules.rewrites.push((from, to)),
            Err(why) => rules.left.push(Left { file, line, what: shown(first), why }),
        }
    }
    // The packager refuses a site whose redirects do not end: the rule goes, and the site comes.
    while let Err(chain) = follow_redirects(&rules.redirects) {
        rules.redirects.remove(chain.at);
        let (line, what) = places.remove(chain.at);
        rules.left.push(Left { file, line, what, why: Why::Circle });
    }
    rules.left.sort_by_key(|one| one.line);
}

/// How the addresses of two patterns lie to each other. `Covered`: every address of the second one is one of the first.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Overlap {
    Apart,
    Covered,
    Partly,
}

fn overlap(first: &str, second: &str) -> Overlap {
    if first == second {
        return Overlap::Covered;
    }
    let head = |pattern: &str| pattern[..pattern.find(['*', ':']).unwrap_or(pattern.len())].to_string();
    let (one, two) = (head(first), head(second));
    let exact = |pattern: &str| !pattern.contains(['*', ':']);
    if exact(second) {
        // A plain address lies in the first pattern or it does not.
        return if Pattern::parse(first).is_ok_and(|pattern| pattern.matches(second).is_some()) { Overlap::Covered } else { Overlap::Apart };
    }
    if exact(first) {
        return if Pattern::parse(second).is_ok_and(|pattern| pattern.matches(first).is_some()) { Overlap::Partly } else { Overlap::Apart };
    }
    // `/docs/*` holds whatever starts with `/docs/`; every address starts with a slash.
    if first == "/*" || (first.strip_suffix('*') == Some(one.as_str()) && !one.is_empty() && two.starts_with(&one)) {
        return Overlap::Covered;
    }
    match (first.strip_prefix('*'), second.strip_prefix('*')) {
        (Some(a), Some(b)) if b.ends_with(a) => Overlap::Covered,
        (Some(a), Some(b)) if !a.ends_with(b) => Overlap::Apart,
        (None, None) if !one.starts_with(&two) && !two.starts_with(&one) => Overlap::Apart,
        _ => Overlap::Partly,
    }
}

/// The addresses a page of the folder answers: `/about.html` is `/about` too, and `/docs/index.html` is `/docs/` and `/docs`.
fn addresses_of(page: &str) -> Vec<String> {
    let mut all = vec![page.to_string()];
    let ending = [".html", ".htm"].into_iter().find_map(|ending| page.strip_suffix(ending));
    if let Some(bare) = ending {
        all.push(bare.to_string());
        if let Some(folder) = bare.strip_suffix("index") {
            all.push(folder.to_string());
            all.push(folder.trim_end_matches('/').to_string());
        }
    }
    all
}

/// Whether a `Cache-Control` keeps a file for good.
fn keeps_for_good(value: &str) -> bool {
    value.split(',').map(|word| word.trim().to_ascii_lowercase()).any(|word| word == "immutable" || word.strip_prefix("max-age=").is_some_and(|seconds| seconds.trim_matches('"').parse::<u64>().map_or(true, |seconds| seconds >= FOR_GOOD_SECONDS)))
}

/// A header that a rule sets, in the order of the file.
struct Set {
    pattern: String,
    name: &'static str,
    value: String,
}

fn header_of(name: &str, value: &str, names: &[String], pattern: &str, pages: &[String], detached: bool, before: &[Set]) -> Result<Set, Why> {
    let Some(name) = HEADER_ALLOW.iter().find(|known| known.eq_ignore_ascii_case(name)).copied() else { return Err(Why::HeaderName) };
    if names.iter().any(|known| value.contains(&format!(":{known}"))) || (pattern.contains('*') && value.contains(":splat")) {
        return Err(Why::Placeholder);
    }
    let cache = name == "Cache-Control";
    let mut value = value.to_string();
    for earlier in before.iter().rev().filter(|set| set.name == name && !cache && !detached) {
        match overlap(&earlier.pattern, pattern) {
            Overlap::Apart => {}
            // The nearest one before holds the values of the ones before it.
            Overlap::Covered => {
                value = format!("{}, {value}", earlier.value);
                break;
            }
            Overlap::Partly => return Err(Why::Overlap),
        }
    }
    if value.is_empty() || value.len() > MAX_VALUE_BYTES || value.chars().any(|c| c.is_control() || !c.is_ascii()) {
        return Err(Why::HeaderValue);
    }
    if cache && keeps_for_good(&value) {
        let page = Pattern::parse(pattern).ok().and_then(|pattern| pages.iter().find(|page| addresses_of(page).iter().any(|address| pattern.matches(address).is_some())));
        // The whole site has pages, whether one lies there now or not.
        if let Some(page) = page.cloned().or_else(|| ["/*", "*.html", "*.htm"].contains(&pattern).then(|| pattern.to_string())) {
            return Err(Why::PageKept(page));
        }
    }
    Ok(Set { pattern: pattern.to_string(), name, value })
}

/// Reads `_headers` for the site `host`; `pages` are the HTML files of the folder, from its top with a slash.
fn read_headers(text: &str, host: &str, pages: &[String], rules: &mut HostRules) {
    let file = HostFile::Headers;
    let mut sets: Vec<Set> = Vec::new();
    // The block that the lines belong to: its pattern and its names, or why it is not used.
    let mut block: Option<Result<(String, Vec<String>), Why>> = None;
    let mut detached: Vec<(usize, String)> = Vec::new();
    let lines = lines_of(text, file, &mut rules.left);
    let mut left: Vec<Left> = Vec::new();
    let forget = |detached: &mut Vec<(usize, String)>, left: &mut Vec<Left>| left.extend(detached.drain(..).map(|(line, name)| Left { file, line, what: shown(&name), why: Why::Detach }));
    for (line, text) in lines {
        let long = text.chars().count() > MAX_HEADER_CHARS;
        let text = text.trim();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        if ["/", "https://", "http://"].iter().any(|start| text.starts_with(start)) {
            forget(&mut detached, &mut left);
            let found = if long { Err(Why::TooLong) } else { path_of(text, host).and_then(|path| pattern_of(&path)) };
            if let Err(why) = &found {
                left.push(Left { file, line, what: shown(text), why: why.clone() });
            }
            block = Some(found);
            continue;
        }
        let Some(block) = &block else {
            left.push(Left { file, line, what: shown(text.split(':').next().unwrap_or(text)), why: Why::NotARule });
            continue;
        };
        if let Some(name) = text.strip_prefix("! ") {
            detached.push((line, name.trim().to_string()));
            continue;
        }
        let Some((name, value)) = text.split_once(':') else {
            left.push(Left { file, line, what: shown(text), why: Why::NotARule });
            continue;
        };
        let (name, value) = (name.trim(), value.trim());
        let made = match block {
            Err(why) => Err(why.clone()),
            Ok(_) if long => Err(Why::TooLong),
            Ok(_) if sets.len() >= MAX_HEADER_RULES => Err(Why::TooMany),
            Ok((pattern, names)) => {
                let again = detached.iter().position(|(_, one)| one.eq_ignore_ascii_case(name));
                let made = header_of(name, value, names, pattern, pages, again.is_some(), &sets);
                // Taken away and set again is one step here: the later rule replaces the earlier one.
                if let (Some(at), Ok(_)) = (again, &made) {
                    detached.remove(at);
                }
                made
            }
        };
        match made {
            Ok(set) => sets.push(set),
            Err(why) => left.push(Left { file, line, what: shown(name), why }),
        }
    }
    forget(&mut detached, &mut left);
    left.sort_by_key(|one| one.line);
    rules.left.extend(left);
    for set in sets {
        match rules.headers.last_mut().filter(|(pattern, _)| *pattern == set.pattern) {
            Some((_, headers)) => match headers.iter_mut().find(|(name, _)| name == set.name) {
                Some((_, value)) => *value = set.value,
                None => headers.push((set.name.to_string(), set.value)),
            },
            None => rules.headers.push((set.pattern, vec![(set.name.to_string(), set.value)])),
        }
    }
}

/// The rules of both files. `pages` are the HTML files of the finished folder (`/docs/index.html`), `own` how many redirects and rewrites the
/// site has without them.
#[must_use]
pub fn read(redirects: Option<&str>, headers: Option<&str>, host: &str, pages: &[String], own: usize) -> HostRules {
    let mut rules = HostRules::default();
    if let Some(text) = redirects {
        read_redirects(text, host, pages, MAX_RULES.saturating_sub(own), &mut rules);
    }
    if let Some(text) = headers {
        read_headers(text, host, pages, &mut rules);
    }
    rules
}

#[cfg(test)]
#[path = "hostfiles_test.rs"]
mod tests;
