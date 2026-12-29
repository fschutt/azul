//! The pages that a deploy renders when the publisher names none, and the files that a page loads: read from the finished pages of the site,
//! with a reader that knows tags and attributes and nothing more.

use std::collections::HashSet;

use super::rules::name_in_letters;
use crate::numbers::people;

/// The most links that are read from one page, and the most bytes of an address.
const MOST_LINKS: usize = 2_000;
const MOST_ADDRESS: usize = 1_024;
/// The ends of names that are files and no pages.
static FILES: [&str; 46] = [
    ".css", ".js", ".mjs", ".map", ".json", ".xml", ".txt", ".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".svg", ".ico", ".bmp", ".woff", ".woff2", ".ttf", ".otf", ".eot", ".mp3", ".mp4", ".webm", ".ogg", ".wav", ".mov", ".pdf", ".zip", ".gz", ".tar", ".7z", ".rar", ".exe",
    ".dmg", ".apk", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".csv", ".ics", ".vcf", ".wasm",
];
/// Parts of an address that do something, or lead behind a login, in the words that most sites have. The ones of one app stand in its template (`bypass`).
static NOT_FOR_A_LOOK: [&str; 9] = ["/logout", "/login", "/signin", "/signout", "/admin", "/cart", "/checkout", "/_azl/", "/cgi-bin"];
/// Whole parts of a path that name a deed: a link to `/item/5/delete` or `/like/17` is followed by nobody but a person.
static DEEDS: [&str; 32] = [
    "add", "remove", "delete", "edit", "like", "unlike", "vote", "upvote", "downvote", "follow", "unfollow", "subscribe", "unsubscribe", "confirm", "activate", "approve", "cancel", "flag", "toggle", "mark", "reset",
    "verify", "invite", "join", "optin", "opt-in", "optout", "opt-out", "abmelden", "abbestellen", "bestaetigen", "loeschen",
];

/// What a path says about itself, before anybody asked for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Looks {
    Page,
    /// A part of it is a key, a long number or the address of a mail: what it answers may be for one person, and may work once.
    OfOne,
    /// It names a deed and what the deed is done to: `/like/17`, `/item/5/delete`, `/newsletter/confirm/KEY`.
    Deed,
}

/// What `path` looks like. A deed alone (`/join`) is the page with the form for it, and a file with a hash in its name (`/chunks/4f9a21c07be3.js`) is one
/// for everybody.
#[must_use]
pub fn looks(path: &str) -> Looks {
    let parts = || path.split('/').filter(|part| !part.is_empty());
    let is_file = || {
        let path = path.to_ascii_lowercase();
        FILES.iter().any(|end| path.ends_with(end))
    };
    let is_deed = parts().nth(1).is_some() && parts().any(|part| DEEDS.iter().any(|deed| part.eq_ignore_ascii_case(deed)));
    // Every page that is asked for comes by here, and nothing shorter is a key or a number of a person.
    let is_of_one = || parts().any(|part| (part.len() >= 9 || part.contains('@')) && people::is_personal(part));
    match (is_deed, is_deed || is_of_one()) {
        (_, false) => Looks::Page,
        (_, true) if is_file() => Looks::Page,
        (true, true) => Looks::Deed,
        (false, true) => Looks::OfOne,
    }
}

/// Where a page was found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum By {
    /// The publisher names it.
    Listed,
    Front,
    /// A link inside the menu of the front page.
    Menu,
    /// Any other link of the front page: the newest posts stand there.
    Link,
    Sitemap,
    Feed,
    /// Visitors ask for it more than for others ([`super::crowd`]).
    Visitors,
}

impl By {
    /// The word in the report.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            By::Listed => "listed",
            By::Front => "front",
            By::Menu => "menu",
            By::Link => "link",
            By::Sitemap => "sitemap",
            By::Feed => "feed",
            By::Visitors => "visitors",
        }
    }
}

/// What a page points to on its own host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Links {
    /// Links to pages, those in `<nav>` and `<header>` first, each once.
    pub pages: Vec<(By, String)>,
    /// The scripts, styles, fonts and pictures that the page loads.
    pub files: Vec<String>,
    /// The addresses that crawlers are told to leave alone (`rel="nofollow"`), those with a query.
    pub left_alone: Vec<String>,
}

/// A tag: its name in small letters and its attributes as text.
struct Tag<'a> {
    name: String,
    closes: bool,
    attributes: &'a str,
}

/// The tags of a text of HTML. Comments, scripts and styles are passed by: what they hold is no tag.
struct Tags<'a> {
    rest: &'a str,
}

impl<'a> Iterator for Tags<'a> {
    type Item = Tag<'a>;

    fn next(&mut self) -> Option<Tag<'a>> {
        loop {
            let at = self.rest.find('<')?;
            self.rest = &self.rest[at + 1..];
            if let Some(comment) = self.rest.strip_prefix("!--") {
                self.rest = comment.split_once("-->").map_or("", |(_, after)| after);
                continue;
            }
            let (closes, text) = self.rest.strip_prefix('/').map_or((false, self.rest), |text| (true, text));
            let name: String = text.chars().take_while(char::is_ascii_alphanumeric).take(16).collect::<String>().to_ascii_lowercase();
            if name.is_empty() {
                continue;
            }
            let inside = &text[name.len()..];
            let end = end_of_tag(inside)?;
            self.rest = &inside[end + 1..];
            if !closes && matches!(name.as_str(), "script" | "style") {
                // Up to its end tag: `<` in a script begins no tag.
                let close = format!("</{name}");
                let skip = self.rest.as_bytes().windows(close.len()).position(|window| window.eq_ignore_ascii_case(close.as_bytes())).unwrap_or(self.rest.len());
                self.rest = &self.rest[skip..];
            }
            return Some(Tag { name, closes, attributes: &inside[..end] });
        }
    }
}

/// The place of the `>` that ends a tag: one inside quotes does not.
fn end_of_tag(text: &str) -> Option<usize> {
    let mut quote = None;
    for (at, byte) in text.bytes().enumerate() {
        match (quote, byte) {
            (Some(open), byte) if byte == open => quote = None,
            (None, b'"' | b'\'') => quote = Some(byte),
            (None, b'>') => return Some(at),
            _ => {}
        }
    }
    None
}

impl Tag<'_> {
    /// The value of an attribute, with its character references written out.
    fn value(&self, wanted: &str) -> Option<String> {
        let mut rest = self.attributes;
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
            let len = rest.find(|c: char| c.is_whitespace() || c == '=' || c == '/').unwrap_or(rest.len());
            if len == 0 {
                return None;
            }
            let name = &rest[..len];
            rest = rest[len..].trim_start();
            let value = if let Some(after) = rest.strip_prefix('=') {
                let after = after.trim_start();
                let (value, left) = match after.chars().next() {
                    Some(quote @ ('"' | '\'')) => after[1..].split_once(quote).unwrap_or((&after[1..], "")),
                    _ => after.split_at(after.find(char::is_whitespace).unwrap_or(after.len())),
                };
                rest = left;
                value
            } else {
                ""
            };
            if name.eq_ignore_ascii_case(wanted) {
                return Some(plain(value));
            }
        }
    }
}

/// The character references that stand in addresses, written out.
fn plain(text: &str) -> String {
    let mut out = text.trim().to_string();
    for (reference, letter) in [("&#038;", "&"), ("&#38;", "&"), ("&#x26;", "&"), ("&#039;", "'"), ("&#39;", "'"), ("&quot;", "\""), ("&amp;", "&")] {
        if out.contains(reference) {
            out = out.replace(reference, letter);
        }
    }
    out
}

/// The address of `link`, found on the page `on` (a path with its query) of `host`, as a path with its query on the same host; `None` for
/// one that leads elsewhere or is none.
#[must_use]
pub fn resolve(host: &str, on: &str, link: &str) -> Option<String> {
    let link = link.split('#').next().unwrap_or("").trim();
    if link.is_empty() || link.len() > MOST_ADDRESS {
        return None;
    }
    let after_scheme = ["https:", "http:"].iter().find_map(|scheme| link.get(..scheme.len()).filter(|start| start.eq_ignore_ascii_case(scheme)).map(|_| &link[scheme.len()..]));
    let of_host = after_scheme.or(Some(link)).and_then(|rest| rest.strip_prefix("//"));
    let local = match (of_host, after_scheme) {
        (Some(rest), _) => {
            let end = rest.find(['/', '?']).unwrap_or(rest.len());
            let name = rest[..end].split(':').next().unwrap_or("");
            if !name.eq_ignore_ascii_case(host) {
                return None;
            }
            if rest[end..].starts_with('/') { rest[end..].to_string() } else { format!("/{}", &rest[end..]) }
        }
        // `https:page` is nothing that anybody writes.
        (None, Some(_)) => return None,
        (None, None) if link.starts_with('/') => link.to_string(),
        (None, None) if link.starts_with('?') => format!("{}{link}", on.split('?').next().unwrap_or("/")),
        // `mailto:`, `tel:`, `javascript:`, `data:`.
        (None, None) if link.split(['/', '?']).next().is_some_and(|first| first.contains(':')) => return None,
        (None, None) => {
            let path = on.split('?').next().unwrap_or("/");
            format!("{}{link}", &path[..path.rfind('/').map_or(0, |at| at + 1)])
        }
    };
    let (path, query) = local.split_once('?').map_or((local.as_str(), None), |(path, query)| (path, Some(query)));
    let mut parts: Vec<&str> = Vec::new();
    let last = path.split('/').count() - 1;
    for (at, part) in path.split('/').enumerate().skip(1) {
        match part {
            "." | ".." => {
                if part == ".." {
                    parts.pop();
                }
                if at == last {
                    parts.push("");
                }
            }
            "" if at != last => {}
            part => parts.push(part),
        }
    }
    let mut out = String::new();
    for byte in format!("/{}{}", parts.join("/"), query.map_or_else(String::new, |query| format!("?{query}"))).bytes() {
        // What a browser would encode as well.
        if byte.is_ascii_graphic() && !matches!(byte, b'"' | b'<' | b'>' | b'\\' | b'^' | b'`' | b'{' | b'|' | b'}') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    Some(out)
}

/// Whether an address is one that a person would open to read it: no file, nothing that does something, nothing behind a login.
#[must_use]
pub fn is_a_page(address: &str) -> bool {
    let path = address.split('?').next().unwrap_or("").to_ascii_lowercase();
    !FILES.iter().any(|end| path.ends_with(end)) && !NOT_FOR_A_LOOK.iter().any(|part| path.contains(part)) && !path.split('/').any(|part| DEEDS.contains(&part))
}

/// `link` with the parts of its query that it does not repeat from the page it stands on, whose query is `own`; `None` when it adds none. Many an app
/// writes the address of the page into its own links (to the form below it, to the next page), and so does everything that a visitor put into it.
#[must_use]
pub fn adds(own: &str, link: &str) -> Option<String> {
    let (path, query) = link.split_once('?')?;
    let own: Vec<(&str, Option<String>)> = own.split('&').filter(|part| !part.is_empty()).map(|part| (part, name_in_letters(part))).collect();
    let is_own = |part: &str| {
        let letters = name_in_letters(part);
        own.iter().any(|(have, read)| *have == part || (read.is_some() && *read == letters))
    };
    let more: Vec<&str> = query.split('&').filter(|part| !part.is_empty() && !is_own(part)).collect();
    (!more.is_empty()).then(|| format!("{path}?{}", more.join("&")))
}

/// What the page `on` of `host` points to.
#[must_use]
pub fn links(host: &str, on: &str, html: &str) -> Links {
    let mut found = Links::default();
    let (mut seen, mut rest) = (HashSet::new(), Vec::new());
    let mut menus = 0usize;
    for tag in (Tags { rest: html }) {
        if seen.len() >= MOST_LINKS {
            break;
        }
        match (tag.name.as_str(), tag.closes) {
            ("nav" | "header", false) => menus += 1,
            ("nav" | "header", true) => menus = menus.saturating_sub(1),
            ("a" | "area", false) => {
                let rel = tag.value("rel").unwrap_or_default().to_ascii_lowercase();
                let nofollow = rel.contains("nofollow") || rel.contains("ugc");
                let Some(address) = tag.value("href").and_then(|link| resolve(host, on, &link)) else { continue };
                if nofollow {
                    // What visitors wrote (`ugc`: a comment) says nothing about the names of the site.
                    if address.contains('?') && !rel.contains("ugc") && found.left_alone.len() < MOST_LINKS {
                        found.left_alone.push(address);
                    }
                    continue;
                }
                if !is_a_page(&address) {
                    continue;
                }
                if seen.insert(address.clone()) {
                    if menus > 0 { found.pages.push((By::Menu, address)) } else { rest.push((By::Link, address)) }
                }
            }
            ("link", false) => {
                let rel = tag.value("rel").unwrap_or_default().to_ascii_lowercase();
                let Some(address) = tag.value("href").and_then(|link| resolve(host, on, &link)) else { continue };
                if rel.split_whitespace().any(|word| matches!(word, "stylesheet" | "icon" | "preload" | "modulepreload" | "manifest" | "apple-touch-icon")) {
                    if seen.insert(address.clone()) {
                        found.files.push(address);
                    }
                } else if rel.contains("alternate") && tag.value("type").is_some_and(|kind| kind.contains("rss") || kind.contains("atom")) && seen.insert(address.clone()) {
                    rest.push((By::Feed, address));
                }
            }
            ("script" | "img" | "source", false) => {
                if let Some(address) = tag.value("src").and_then(|link| resolve(host, on, &link)) {
                    if seen.insert(address.clone()) {
                        found.files.push(address);
                    }
                }
            }
            _ => {}
        }
    }
    found.pages.extend(rest);
    found
}

/// The lists of pages that a `robots.txt` names, on the same host.
#[must_use]
pub fn sitemaps(host: &str, robots: &str) -> Vec<String> {
    let named = robots.lines().filter_map(|line| line.split_once(':')).filter(|(word, _)| word.trim().eq_ignore_ascii_case("sitemap"));
    named.filter_map(|(_, address)| resolve(host, "/", address)).collect()
}

/// The pages and the further lists of a sitemap: `(address, date)`, the newest first, and the addresses of other sitemaps.
#[must_use]
pub fn sitemap(host: &str, xml: &str) -> (Vec<String>, Vec<String>) {
    let inside = |text: &str, tag: &str| -> Option<String> {
        let (_, after) = text.split_once(&format!("<{tag}>"))?;
        Some(plain(after.split_once(&format!("</{tag}>"))?.0))
    };
    let of = |item: &str| -> Vec<(String, String)> {
        let mut found: Vec<(String, String)> = xml
            .split(&format!("<{item}>"))
            .skip(1)
            .take(MOST_LINKS)
            .filter_map(|part| {
                let part = part.split(&format!("</{item}>")).next()?;
                Some((inside(part, "lastmod").unwrap_or_default(), resolve(host, "/", &inside(part, "loc")?)?))
            })
            .collect();
        // The dates are written so that their texts are in order.
        found.sort_by(|a, b| b.0.cmp(&a.0));
        found
    };
    let addresses = |list: Vec<(String, String)>| list.into_iter().map(|(_, address)| address).collect::<Vec<_>>();
    (addresses(of("url")).into_iter().filter(|address| is_a_page(address)).collect(), addresses(of("sitemap")))
}

#[cfg(test)]
#[path = "pick_test.rs"]
mod tests;
